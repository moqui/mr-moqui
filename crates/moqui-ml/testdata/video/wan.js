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

// FastWan2.2-TI2V-5B, text to a short video: the spike of plans/Image-Generation.md, phase 6, for tests/video_spike.rs alone.
// Ported from diffusers' WanTransformer3DModel and AutoencoderKLWan, transformers' UMT5EncoderModel, and taehv.
//
// - A latent is its frames, `(frames, 48, h, w)`, a sixteenth of the video's sides, one for the first frame of the video and one
//   for each four after it. Decoders give `(frames, 3, height, width)` of -1 to 1.
// - The text encoder is UMT5-XXL's, over the prompt's tokens alone: what the reference masks is left out here.
// - The transformer, 3072 wide with 24 heads, reads patches of 2 by 2 of each latent frame. Each of its 30 blocks is attention
//   over every token of the video, attention over the prompt, and an MLP. Three steps, no guidance (DMD): each gives
//   the clean video, which is made noisy again for the next step's time.
// - A causal 3D convolution over frames is one conv2d of each frame with the two before it as more channels, so the
//   decoder needs no conv3d. It works through one latent frame at a time and keeps the two last frames of each
//   convolution's input. `tiny` is the same for taew2_2, whose blocks look one frame back.
;(() => {
    const D = ec.ml.require("lib/diffusion.js")
    const F = ec.ml.F
    const nn = ec.ml.nn
    const TIMES = [1000, 757, 522]
    const TEXT = 512

    // `fn(at, n)` of `count` rows in pieces of `most`, joined along `dim`.
    function pieces(count, most, dim, fn) {
        if (count <= most) return ec.ml.scope(() => fn(0, count))
        const out = []
        for (let at = 0; at < count; at += most) out.push(ec.ml.scope(() => fn(at, Math.min(most, count - at))))
        const all = ec.ml.cat(out, dim)
        ec.ml.dispose(out)
        return all
    }

    // ---- the text encoder

    function load_text(sd) {
        const layers = []
        for (let i = 0; sd.has(`enc.blk.${i}.attn_q.weight`); i++) {
            const p = `enc.blk.${i}.`
            const l = {norm: sd.get(p + "attn_norm.weight"), ffn_norm: sd.get(p + "ffn_norm.weight"), bias: sd.get(p + "attn_rel_b.weight").float()}
            for (const n of ["attn_q", "attn_k", "attn_v", "attn_o", "ffn_gate", "ffn_up", "ffn_down"]) l[n] = new nn.Linear(sd, p + n)
            layers.push(l)
        }
        return {layers, table: new nn.Embedding(sd, "token_embd"), norm: sd.get("enc.output_norm.weight"), heads: layers[0].bias.shape[1]}
    }

    // T5's bucket of the distance from a query to a key, in both directions.
    function bucket(distance) {
        const half = 16
        const exact = half / 2
        const far = Math.abs(distance)
        const at = far < exact ? far : Math.min(half - 1, exact + Math.floor((Math.log(far / exact) / Math.log(128 / exact)) * (half - exact)))
        return at + (distance > 0 ? half : 0)
    }

    function encode_text(m, ids) {
        const t = ids.length
        const dim = m.norm.shape[0]
        const head = dim / m.heads
        return ec.ml.scope(() => {
            const device = m.norm.device
            const buckets = new Uint32Array(t * t)
            for (let q = 0; q < t; q++) for (let k = 0; k < t; k++) buckets[q * t + k] = bucket(k - q)
            const at = ec.ml.tensor(buckets, {device})
            let h = m.table.forward(ec.ml.tensor(Uint32Array.from(ids), {device, shape: [1, t]})).float()
            for (const l of m.layers) {
                h = ec.ml.scope(() => {
                    const bias = F.embedding(at, l.bias).reshape(t, t, m.heads).permute(2, 0, 1).unsqueeze(0).contiguous()
                    const x = F.rms_norm(h, [dim], l.norm, 1e-6)
                    const split = y => y.float().reshape(1, t, m.heads, head).transpose(1, 2).contiguous()
                    const scores = split(l.attn_q.forward(x)).matmul(split(l.attn_k.forward(x)).transpose(2, 3).contiguous()).add(bias)
                    const o = F.softmax(scores, -1).matmul(split(l.attn_v.forward(x)))
                    const a = h.add(l.attn_o.forward(o.transpose(1, 2).reshape(1, t, dim)).float())
                    const y = F.rms_norm(a, [dim], l.ffn_norm, 1e-6)
                    const fed = F.gelu(l.ffn_gate.forward(y).float(), {approximate: "tanh"}).mul(l.ffn_up.forward(y).float())
                    return a.add(l.ffn_down.forward(fed).float())
                })
            }
            return F.rms_norm(h, [dim], m.norm, 1e-6).squeeze(0)
        })
    }

    // ---- the transformer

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

    // ---- the decoder

    // A causal convolution over frames, one at a time, each after `pre`; `cache[name]` is the two frames before `x`, none at the
    // start.
    function conv(m, name, x, cache, pre) {
        const l = m.convs[name]
        if (l.k === 1) return F.conv2d(x, l.w, l.b)
        const n = x.shape[0]
        const out = []
        for (let i = 0; i < n; i++) {
            out.push(ec.ml.scope(() => {
                const raw = n > 1 ? x.narrow(0, i, 1).contiguous() : x
                const own = pre ? pre(raw) : raw.clone()
                const before = cache[name] || [own.mul(0), own.mul(0)]
                const y = F.conv2d(ec.ml.cat([...before, own], 1), l.w, l.b, 1, l.pad)
                before[0].dispose()
                cache[name] = ec.ml.keep([before[1], own])
                return y
            }))
        }
        if (n === 1) return out[0]
        const all = ec.ml.cat(out, 0)
        ec.ml.dispose(out)
        return all
    }

    function load_decoder(sd, config) {
        const convs = {}
        for (const key of sd.keys()) {
            if (!(key.startsWith("decoder.") || key.startsWith("post_quant")) || !key.endsWith(".weight")) continue
            const shape = sd.shape(key)
            const name = key.replace(/^decoder\./, "").replace(/\.weight$/, "")
            const b = sd.get(key.replace(/weight$/, "bias"))
            if (shape.length === 4) convs[name] = {w: sd.get(key), b, k: 0, pad: shape[3] === 3 ? 1 : 0}
            else {
                const [out, inner, k, h, w] = shape
                convs[name] = {w: sd.get(key).permute(0, 2, 1, 3, 4).reshape(out, k * inner, h, w).contiguous(), b, k, pad: h === 3 ? 1 : 0}
            }
        }
        const gammas = {}
        for (const key of sd.keys()) if (key.startsWith("decoder.") && key.endsWith(".gamma")) gammas[key.slice(8, -6)] = sd.get(key).float().reshape(1, -1, 1, 1)
        const norm = values => ec.ml.tensor(Float32Array.from(values), {shape: [1, values.length, 1, 1]})
        return {convs, gammas, mean: norm(config.latents_mean), std: norm(config.latents_std), dtype: convs.conv_in.w.dtype}
    }

    // Over the channels, each pixel by its own root mean square.
    const normed = (m, name, x) =>
        ec.ml.scope(() => x.mul(x.float().square().mean(1, true).add(1e-12).rsqrt().mul(m.gammas[name]).to(x.dtype)))

    function resnet(m, p, x, cache) {
        return ec.ml.scope(() => {
            const a = conv(m, p + ".conv1", x, cache, y => F.silu(normed(m, p + ".norm1", y)))
            const b = conv(m, p + ".conv2", a, cache, y => F.silu(normed(m, p + ".norm2", y)))
            a.dispose()
            return b.add(m.convs[p + ".conv_shortcut"] ? conv(m, p + ".conv_shortcut", x, cache) : x)
        })
    }

    // The input made larger with no weights: each output channel, frame, row and column takes a channel of the input.
    function repeated(x, out, frames, first) {
        const [n, c, h, w] = x.shape
        const repeats = (out * frames * 4) / c
        const y = x.unsqueeze(2).expand(n, c, repeats, h, w).reshape(n, out, frames, 2, 2, h, w)
            .permute(0, 2, 1, 5, 3, 6, 4).reshape(n * frames, out, h * 2, w * 2)
        return first ? y.narrow(0, frames - 1, n * frames - (frames - 1)) : y
    }

    function up_block(m, i, x, cache, first) {
        return ec.ml.scope(() => {
            let y = x
            for (let j = 0; j < 3; j++) {
                const next = resnet(m, `up_blocks.${i}.resnets.${j}`, y, cache)
                if (y !== x) y.dispose()
                y = next
            }
            const up = `up_blocks.${i}.upsampler.`
            if (!m.convs[up + "resample.1"]) return y
            const timed = !!m.convs[up + "time_conv"]
            if (timed && !first) {
                // twice the channels are twice the frames
                const [n, c, h, w] = y.shape
                y = conv(m, up + "time_conv", y, cache).reshape(n, 2, c, h, w).reshape(n * 2, c, h, w)
            }
            const l = m.convs[up + "resample.1"]
            const large = ec.ml.scope(() => F.conv2d(F.interpolate(y, {scale_factor: 2, mode: "nearest"}), l.w, l.b, 1, 1))
            return large.add(repeated(x, large.shape[1], timed ? 2 : 1, first))
        })
    }

    // The frames of one latent frame `z (1, 48, h, w)`: one for the first, then four each.
    function decode_frame(m, z, cache, first) {
        return ec.ml.scope(() => {
            let y = conv(m, "conv_in", conv(m, "post_quant_conv", z.mul(m.std).add(m.mean).to(m.dtype), cache), cache)
            y = resnet(m, "mid_block.resnets.0", y, cache)
            y = ec.ml.scope(() => {
                const [n, c, h, w] = y.shape
                const p = "mid_block.attentions.0"
                const qkv = conv2(m, p + ".to_qkv", normed(m, p + ".norm", y)).float().reshape(n, 1, 3 * c, h * w)
                const head = i => qkv.narrow(2, i * c, c).transpose(2, 3).contiguous()
                const o = F.scaled_dot_product_attention(head(0), head(1), head(2))
                return y.add(conv2(m, p + ".proj", o.transpose(2, 3).reshape(n, c, h, w).to(y.dtype)))
            })
            y = resnet(m, "mid_block.resnets.1", y, cache)
            for (let i = 0; i < 4; i++) {
                const next = up_block(m, i, y, cache, first)
                y.dispose()
                y = next
            }
            y = conv(m, "conv_out", y, cache, x => F.silu(normed(m, "norm_out", x))).float()
            const [n, , h, w] = y.shape
            return y.reshape(n, 3, 2, 2, h, w).permute(0, 1, 4, 3, 5, 2).reshape(n, 3, h * 2, w * 2).clamp(-1, 1)
        })
    }

    const conv2 = (m, name, x) => F.conv2d(x, m.convs[name].w, m.convs[name].b)

    // ---- the tiny decoder

    function load_tiny(sd) {
        const get = name => ({w: sd.get(`decoder.${name}.weight`), b: sd.has(`decoder.${name}.bias`) ? sd.get(`decoder.${name}.bias`) : null})
        const blocks = [0, 1, 2].map(i => ({
            mem: [0, 1, 2].map(j => [1, 2, 3].map(k => get(`blocks.${i}.mem_blocks.${j}.conv${k}`))),
            grow: get(`blocks.${i}.time_grow`), out: get(`blocks.${i}.conv_out`)
        }))
        return {blocks, conv_in: get("conv_in"), conv_out: get("conv_out")}
    }

    function tiny_frame(m, z, cache, first) {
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

    // The clean latent from the text's state. `noises` in place of the seed's; `on_tensor(name, tensor)` sees each velocity, and
    // what it gives, if anything, is taken in its place.
    function sample(m, state, shape, {seed, noises, on_tensor, on_step} = {}) {
        const noise = i => (noises ? noises[i] : ec.ml.randn(...shape, {seed: seed + i}))
        return ec.ml.scope(() => {
            const shared = prepare(m, state, shape)
            let x = noise(0)
            for (let i = 0; i < TIMES.length; i++) {
                const own = velocity(m, x, shared, TIMES[i])
                const v = (on_tensor && on_tensor(`velocity${i}`, own)) || own
                const clean = x.sub(v.mul(TIMES[i] / 1000))
                const next = (TIMES[i + 1] || 0) / 1000
                x = next ? clean.mul(1 - next).add(noise(i + 1).mul(next)) : clean
                if (on_step) on_step(i, x)
            }
            return x
        })
    }

    return {load_text, encode_text, load_transformer, sample, load_decoder, decode_frame, load_tiny, tiny_frame}
})()
