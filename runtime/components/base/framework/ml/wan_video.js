/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

// FastWan2.2-TI2V-5B, mode `video` (plans/archive/Image-Generation.md): `generate_video(model, prompt, {width, height, frames, steps,
// seed}, on_part)`, text to a short silent video of 24 frames a second. Ported from diffusers' WanTransformer3DModel and taehv.
//
// - Three parts. The text encoder is UMT5-XXL's (lib/umt5.js). The transformer turns noise into a latent in three steps.
//   The decoder turns the latent into frames.
// - A latent is its frames, `(frames, 48, h, w)`, a sixteenth of the video's sides: one for the first frame of the video and
//   one for each four after it, so a video has 4n + 1 frames.
// - The transformer, 3072 wide with 24 heads, reads patches of 2 by 2 of each latent frame. Each of its 30 blocks is attention
//   over every token of the video, attention over the prompt, and an MLP. It is distilled (DMD): no guidance, and each step
//   gives the clean video, which is made noisy again for the next step's time.
// - The decoder is taew2_2, Wan's own made small: a hundredth of the work, and hard to tell from it. Its causal blocks look
//   one frame back, so it works through one latent frame at a time, and each is given away before the next is made.
//
// `on_part` gets `{step, steps, stage}` after the prompt is encoded (step 0) and after each step, then the frames as they are
// decoded, `{pixels, frames, width, height}` (`pixels` RGB bytes, frame by frame, row by row); false stops. generate_video
// gives `{width, height, frames, fps, seed, steps, tokens, truncated, stopped}` and timings in milliseconds (`encode_ms`,
// `steps_ms`, `decode_ms`, `total_ms`). A `seed` makes a run reproducible on one device.
//
// A test's options, from a script that requires this one: `noises` (a tensor for each step in place of the seed's) and
// `on_tensor(name, tensor)`, which sees `text` (the encoder's state), each step's `velocity<i>` and `latent`; a tensor it
// gives for `text` or a velocity is taken in its place.
//
// Settings (the catalog's `settings`, a call's options over them): `width` and `height` (1280 by 704; multiples of 32), `frames`
// (121), `max_pixels` (of one frame: 1280 by 704) and `max_frames` (121), `max_text_tokens` (512, the reference's; a longer
// prompt is cut), `encoder_device` (`cpu` keeps the encoder off the GPU).
;(() => {
    const D = ec.ml.require("lib/diffusion.js")
    const T = ec.ml.require("lib/umt5.js")
    const I = ec.ml.require("lib/image_model.js")("wan_video")
    const F = ec.ml.F
    const nn = ec.ml.nn
    // the times its steps were distilled for
    const TIMES = [1000, 757, 522]
    const TEXT = 512
    const FPS = 24
    const END = 1

    // `fn(at, n)` of `count` rows in pieces of `most`, joined along `dim`.
    function pieces(count, most, dim, fn) {
        if (count <= most) return ec.ml.scope(() => fn(0, count))
        const out = []
        for (let at = 0; at < count; at += most) out.push(ec.ml.scope(() => fn(at, Math.min(most, count - at))))
        const all = ec.ml.cat(out, dim)
        ec.ml.dispose(out)
        return all
    }

    function load_transformer(sd) {
        const linear = name => new nn.Linear(sd, name)
        const attention = p => ({
            q: linear(p + "q"), k: linear(p + "k"), v: linear(p + "v"), o: linear(p + "o"),
            q_norm: sd.get(p + "norm_q.weight").float(), k_norm: sd.get(p + "norm_k.weight").float()
        })
        const blocks = []
        for (let i = 0; sd.has(`blocks.${i}.self_attn.q.weight`); i++) {
            const p = `blocks.${i}.`
            blocks.push({
                self: attention(p + "self_attn."), cross: attention(p + "cross_attn."),
                norm: [sd.get(p + "norm3.weight").float(), sd.get(p + "norm3.bias").float()],
                up: linear(p + "ffn.0"), down: linear(p + "ffn.2"), modulation: sd.get(p + "modulation").float().reshape(1, 6, -1)
            })
        }
        const dim = blocks[0].modulation.shape[2]
        return {
            dim, heads: dim / 128, blocks,
            patch: sd.get("patch_embedding.weight").float().reshape(dim, -1, 2, 2), patch_bias: sd.get("patch_embedding.bias").float(),
            time: [linear("time_embedding.0"), linear("time_embedding.2"), linear("time_projection.1")],
            text: [linear("text_embedding.0"), linear("text_embedding.2")],
            out: linear("head.head"), modulation: sd.get("head.modulation").float().reshape(1, 2, -1)
        }
    }

    function attend(m, l, x, context, rope) {
        const [b, t] = x.shape
        const split = y => y.reshape(b, y.shape[1], m.heads, -1).transpose(1, 2)
        const normed = (linear, y, norm) => split(F.rms_norm(linear.forward(y).float(), [m.dim], norm, 1e-6))
        const turned = y => (rope ? F.rope(y, rope.cos, rope.sin, {style: "interleaved", layout: "pairs"}) : y.contiguous())
        const part = fn => ec.ml.scope(fn)
        const q = part(() => turned(normed(l.q, x, l.q_norm)))
        const k = part(() => turned(normed(l.k, context, l.k_norm)))
        const v = part(() => split(l.v.forward(context).float()).contiguous())
        const o = F.scaled_dot_product_attention(q, k, v, null, {half: true})
        ec.ml.dispose([q, k, v])
        return l.o.forward(o.transpose(1, 2).reshape(b, t, m.dim)).float()
    }

    function block_forward(m, l, x, text, time, rope) {
        const parts = l.modulation.add(time)
        const part = i => parts.narrow(1, i, 1)
        const moved = (y, i) => F.layer_norm(y, [m.dim], null, null, 1e-6).mul(part(i + 1).add(1)).add(part(i))
        const a = ec.ml.scope(() => {
            const y = ec.ml.scope(() => moved(x, 0))
            return x.add(ec.ml.scope(() => attend(m, l.self, y, y, rope)).mul(part(2)))
        })
        const c = ec.ml.scope(() => a.add(attend(m, l.cross, F.layer_norm(a, [m.dim], l.norm[0], l.norm[1], 1e-6), text, null)))
        a.dispose()
        return pieces(c.shape[1], 4096, 1, (at, n) => {
            const own = c.narrow(1, at, n).contiguous()
            const up = l.up.forward(moved(own, 3)).float()
            return own.add(l.down.forward(F.gelu(up, {approximate: "tanh"})).float().mul(part(5)))
        })
    }

    // The prompt's tokens and the rotary tables, which every step shares.
    function prepare(m, state, [frames, , h, w]) {
        return ec.ml.scope(() => {
            const missing = TEXT - state.shape[0]
            const text = ec.ml.cat([state.float(), ec.ml.zeros(missing, state.shape[1], {device: state.device})], 0).unsqueeze(0)
            const tokens = m.text[1].forward(F.gelu(m.text[0].forward(text).float(), {approximate: "tanh"})).float()
            const [rows, cols] = [h / 2, w / 2]
            const axes = [44, 42, 42].map(dim => ({dim, positions: new Float64Array(frames * rows * cols)}))
            for (let f = 0, i = 0; f < frames; f++) for (let r = 0; r < rows; r++) for (let c = 0; c < cols; c++, i++) {
                axes[0].positions[i] = f
                axes[1].positions[i] = r
                axes[2].positions[i] = c
            }
            return {text: tokens, rope: D.rope_axes(axes, {theta: 10000, device: tokens.device})}
        })
    }

    function velocity(m, x, shared, t) {
        const [frames, channels, h, w] = x.shape
        return ec.ml.scope(() => {
            const time = m.time[1].forward(F.silu(m.time[0].forward(D.timestep_embedding(t, 256)).float())).float()
            const parts = m.time[2].forward(F.silu(time)).float().reshape(1, 6, m.dim)
            let y = F.conv2d(x, m.patch, m.patch_bias, 2).flatten(2).transpose(1, 2).reshape(1, -1, m.dim).contiguous()
            for (const l of m.blocks) {
                const next = ec.ml.scope(() => block_forward(m, l, y, shared.text, parts, shared.rope))
                y.dispose()
                y = next
            }
            const last = m.modulation.add(time.unsqueeze(1))
            const o = F.layer_norm(y, [m.dim], null, null, 1e-6).mul(last.narrow(1, 1, 1).add(1)).add(last.narrow(1, 0, 1))
            return m.out.forward(o).float().reshape(frames, h / 2, w / 2, 2, 2, channels).permute(0, 5, 1, 3, 2, 4).reshape(frames, channels, h, w)
        })
    }

    function load_decoder(sd) {
        const get = name => ({w: sd.get(`decoder.${name}.weight`), b: sd.has(`decoder.${name}.bias`) ? sd.get(`decoder.${name}.bias`) : null})
        const blocks = [0, 1, 2].map(i => ({
            mem: [0, 1, 2].map(j => [1, 2, 3].map(k => get(`blocks.${i}.mem_blocks.${j}.conv${k}`))),
            grow: get(`blocks.${i}.time_grow`), out: get(`blocks.${i}.conv_out`)
        }))
        return {blocks, conv_in: get("conv_in"), conv_out: get("conv_out")}
    }

    function decode_frame(m, z, cache, first) {
        const c = (l, x) => F.conv2d(x, l.w, l.b, 1, l.w.shape[2] === 3 ? 1 : 0)
        return ec.ml.scope(() => {
            let y = F.relu(c(m.conv_in, z.div(3).tanh().mul(3).to(m.conv_in.w.dtype)))
            m.blocks.forEach((l, i) => {
                l.mem.forEach((convs, j) => {
                    y = ec.ml.scope(() => {
                        const n = y.shape[0]
                        const name = `${i}.${j}`
                        const all = ec.ml.cat([cache[name] || y.narrow(0, 0, 1).mul(0), y], 0)
                        if (cache[name]) cache[name].dispose()
                        cache[name] = ec.ml.keep(all.narrow(0, n, 1).clone())
                        const o = F.relu(c(convs[1], F.relu(c(convs[0], ec.ml.cat([y, all.narrow(0, 0, n)], 1)))))
                        return F.relu(c(convs[2], o).add(y))
                    })
                })
                y = ec.ml.scope(() => {
                    const large = F.interpolate(y, {scale_factor: 2, mode: "nearest"})
                    const [n, k, h, w] = large.shape
                    const grown = c(l.grow, large)
                    return c(l.out, grown.reshape((n * grown.shape[1]) / k, k, h, w))
                })
            })
            y = c(m.conv_out, F.relu(y)).float()
            const [n, , h, w] = y.shape
            const o = y.reshape(n, 3, 2, 2, h, w).permute(0, 1, 4, 2, 5, 3).reshape(n, 3, h * 2, w * 2).clamp(0, 1).mul(2).sub(1)
            return first ? o.narrow(0, 3, 1).contiguous() : o
        })
    }

    // The size of a video asked for, `{width, height, frames}`, held to the model's settings.
    function asked(o) {
        const side = name => {
            const n = I.whole(name, I.pick(o[name], name === "width" ? 1280 : 704), 256, 1280)
            if (n % 32) throw new Error(`wan_video: ${name} ${n} is not a multiple of 32`)
            return n
        }
        const [width, height] = [side("width"), side("height")]
        const most = I.pick(o.max_pixels, 1280 * 704)
        if (width * height > most) throw new Error(`wan_video: ${width} by ${height} is more than the ${most} pixels a frame has`)
        const frames = I.whole("frames", I.pick(o.frames, 121), 5, I.pick(o.max_frames, 121))
        if (frames % 4 !== 1) throw new Error(`wan_video: ${frames} frames are not 4n + 1`)
        return {width, height, frames}
    }

    return {
        load(weights, conf) {
            const c = conf || {}
            const {device, encoder_device} = I.devices(c)
            const file = (setting, fallback) => I.file(weights, c, setting, fallback)
            return {
                conf: c,
                device,
                tok: ec.ml.tokenizer(file("tokenizer_file", "tokenizer/tokenizer.json")),
                encoder: T.load(ec.ml.load(file("encoder_file", "umt5-xxl-encoder-Q4_K_M.gguf"), {device: encoder_device})),
                transformer: load_transformer(ec.ml.load(file("transformer_file", "FastWan2.2-TI2V-5B-q8_0.gguf"))),
                decoder: load_decoder(ec.ml.load(file("decoder_file", "diffusion_pytorch_model.safetensors"),
                    {dtype: device === "cpu" ? "float32" : "float16", only: "decoder."}))
            }
        },

        generate_video(model, prompt, opts, on_part) {
            const o = Object.assign({}, model.conf, opts || {})
            const m = model.transformer
            const {width, height, frames} = asked(o)
            const steps = I.whole("steps", I.pick(o.steps, TIMES.length), TIMES.length, TIMES.length)
            const seed = o.seed === undefined || o.seed === null ? Math.floor(Math.random() * 4294967296) : I.whole("seed", o.seed, 0, 4294967295)
            const shape = [(frames - 1) / 4 + 1, 48, height / 16, width / 16]
            const all = Array.from(model.tok.encode(String(prompt), {add_special_tokens: false, split_special_tokens: true}))
            const room = Math.min(TEXT, I.pick(o.max_text_tokens, TEXT)) - 1
            const ids = [...all.slice(0, room), END]
            const started = Date.now()
            const clock = {encode_ms: 0, steps_ms: 0, decode_ms: 0}
            const result = stopped => Object.assign({
                width, height, frames, fps: FPS, seed, steps, tokens: ids.length, truncated: all.length > room, stopped
            }, clock, {total_ms: Date.now() - started})
            const go_on = part => !on_part || on_part(part) !== false
            const told = (step, stage) => go_on({step, steps, stage})
            const seen = (what, x) => o.on_tensor && o.on_tensor(what, x)
            // each step's own noise, which no run with a seed next to this one has
            const noise = i => (o.noises ? o.noises[i] : ec.ml.randn(shape, {seed: (seed + i * 2654435761) % 4294967296}))
            return ec.ml.scope(() => {
                const state = ec.ml.scope(() => T.encode(model.encoder, ids).to(model.device))
                const shared = prepare(m, seen("text", state) || state, shape)
                clock.encode_ms = Date.now() - started
                if (!told(0, "encoded")) return result(true)
                let x = noise(0)
                for (let i = 0; i < steps; i++) {
                    const next = ec.ml.scope(() => {
                        const own = velocity(m, x, shared, TIMES[i])
                        const clean = x.sub((seen(`velocity${i}`, own) || own).mul(TIMES[i] / 1000))
                        const to = (TIMES[i + 1] || 0) / 1000
                        return to ? clean.mul(1 - to).add(noise(i + 1).mul(to)) : clean
                    })
                    if (!o.noises) x.dispose()
                    x = next
                    // the step's work is queued until something reads it
                    x.select(3, 0).select(2, 0).select(1, 0).select(0, 0).item()
                    clock.steps_ms = Date.now() - started - clock.encode_ms
                    if (!told(i + 1, "step")) return result(true)
                }
                seen("latent", x)
                const cache = {}
                for (let i = 0; i < shape[0]; i++) {
                    const part = ec.ml.scope(() => {
                        const y = decode_frame(model.decoder, x.narrow(0, i, 1), cache, i === 0)
                        const bytes = y.add(1).mul(127.5).round().clamp(0, 255).to("uint8").permute(0, 2, 3, 1).contiguous().to("cpu")
                        return {pixels: bytes.reshape(-1).to_array(), frames: bytes.shape[0], width, height}
                    })
                    clock.decode_ms = Date.now() - started - clock.encode_ms - clock.steps_ms
                    if (!go_on(part)) {
                        ec.ml.dispose(Object.values(cache))
                        return result(true)
                    }
                }
                ec.ml.dispose(Object.values(cache))
                return result(false)
            })
        }
    }
})()
