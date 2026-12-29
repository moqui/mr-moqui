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

// FLUX.2 klein, mode `image` (plans/archive/Image-Generation.md): `generate_image(model, prompt, {width, height, steps, seed,
// images}, on_step)`, text to an image, or an edit of the images given. Ported from diffusers' Flux2KleinPipeline and
// Flux2Transformer2DModel. What it gives and tells is z_image.js's (lib/image_model.js has the loop).
//
// - The text encoder is Qwen3-4B, as Z-Image's, here its states after layers 9, 18 and 27 side by side (7680 wide), of
//   the prompt as the user's turn with thinking closed. The prompt is always filled to 512 tokens, and the fill's
//   states take part: the model was made with them.
// - The transformer, 3072 wide with 24 heads, reads the latent with each 2 by 2 as one token of 128, for 16 by 16 pixels.
//   Five blocks keep the prompt's tokens and the image's apart but for one attention over both, then 20 take them as
//   one, with the attention and the MLP side by side. Every block of a kind has the same shift, scale and gate from the
//   time. Rotary positions have four axes: which image, row, column, and the place in the prompt.
// - An image to edit is encoded to a latent and its tokens follow the image's own, at 10, 20, ... on the first axis. At
//   most `max_images`, each brought to at most 1024 by 1024 pixels' area.
// - The 4B is distilled: no guidance and no negative prompt, and 4 steps are what it was made for.
// - The weights are a GGUF with the original names (`double_blocks`, `single_blocks`); the hidden state is f32.
//
// A test's or a tool's options besides z_image.js's `noise`, `text` and `on_tensor`: an image of `images` may be a tensor
// `(1, 3, h, w)` of -1 to 1 in place of a file's bytes. `on_tensor` sees `reference<i>` too, each image's latent.
//
// Settings: z_image.js's, with `steps` 4, and `max_images`, at most 4: a model without it is given no images to edit.
;(() => {
    const T = ec.ml.require("lib/transformer.js")
    const D = ec.ml.require("lib/diffusion.js")
    const V = ec.ml.require("lib/autoencoder_kl.js")
    const I = ec.ml.require("lib/image_model.js")("flux2_klein")
    const F = ec.ml.F

    const TOKENS = 512
    const FILL = "<|endoftext|>"
    const STATES = [9, 18, 27]
    const AREA = 1024 * 1024
    // As z_image.js's: the MLP's last layer has no bias and takes its input divided by this, and gives it back after.
    const ROOM = 128
    // The tokens a layer that widens them takes at once, as a single block's first makes nine times the hidden state's
    // width: fewer where there are many, for the memory.
    const piece = count => (count > 12000 ? 2048 : 4096)

    function load_transformer(sd) {
        const nn = ec.ml.nn
        const count = prefix => {
            let n = 0
            while (sd.has(`${prefix}.${n}.${prefix === "double_blocks" ? "img_attn.qkv" : "linear1"}.weight`)) n++
            return n
        }
        const [dim, channels] = sd.shape("img_in.weight")
        const s = {head_dim: sd.shape("double_blocks.0.img_attn.norm.query_norm.scale")[0], dim, channels}
        s.heads = s.dim / s.head_dim
        s.axes = [s.head_dim / 4, s.head_dim / 4, s.head_dim / 4, s.head_dim / 4]
        s.theta = 2000
        const linear = name => new nn.Linear(sd, name)
        const norms = at => {
            const rms = name => sd.get(`${at}.${name}.scale`).float()
            return {q: rms("query_norm"), k: rms("key_norm")}
        }
        const half = (at, part) => ({
            qkv: linear(`${at}.${part}_attn.qkv`),
            norm: norms(`${at}.${part}_attn.norm`),
            out: linear(`${at}.${part}_attn.proj`),
            up: linear(`${at}.${part}_mlp.0`),
            down: linear(`${at}.${part}_mlp.2`)
        })
        return {
            s,
            time1: linear("time_in.in_layer"),
            time2: linear("time_in.out_layer"),
            text_in: linear("txt_in"),
            image_in: linear("img_in"),
            image_time: linear("double_stream_modulation_img.lin"),
            text_time: linear("double_stream_modulation_txt.lin"),
            single_time: linear("single_stream_modulation.lin"),
            double: Array.from({length: count("double_blocks")}, (_, i) => ({
                image: half(`double_blocks.${i}`, "img"),
                text: half(`double_blocks.${i}`, "txt")
            })),
            single: Array.from({length: count("single_blocks")}, (_, i) => ({
                all: linear(`single_blocks.${i}.linear1`),
                norm: norms(`single_blocks.${i}.norm`),
                out: linear(`single_blocks.${i}.linear2`)
            })),
            out_time: linear("final_layer.adaLN_modulation.1"),
            out: linear("final_layer.linear")
        }
    }

    // A shift, a scale and a gate for each part of a block, from the layer's `n` of them in one row.
    function modulation(layer, time, dim, n) {
        const y = layer.forward(time).float().unsqueeze(1)
        return Array.from({length: n}, (_, i) => ({
            shift: y.narrow(2, 3 * i * dim, dim),
            scale: y.narrow(2, (3 * i + 1) * dim, dim).add(1),
            gate: y.narrow(2, (3 * i + 2) * dim, dim)
        }))
    }

    const normed = (s, x) => F.layer_norm(x, [s.dim], null, null, 1e-6)
    const moved = (s, x, m) => normed(s, x).mul(m.scale).add(m.shift)

    // `fn(at, n, which)` of each piece of `count` tokens, in a scope of its own.
    function pieces(count, fn) {
        const out = []
        const most = piece(count)
        for (let at = 0; at < count; at += most) {
            out.push(ec.ml.scope(() => fn(at, Math.min(most, count - at), out.length)))
        }
        return out
    }

    const joined = (parts, dim) => (parts.length > 1 ? ec.ml.scope(() => ec.ml.cat(parts, dim)) : parts[0])
    const some = (x, at, n) => x.narrow(1, at, n).contiguous()

    // Queries, keys and values, the first two normed, of `y`, whose first 3 * dim they are. Each has a storage of its own,
    // as a view would keep all of `y`, and is made in a scope of its own, as each view counts as all of it.
    function heads(s, norm, y) {
        const [b, t] = y.shape
        const head = (i, fn) =>
            ec.ml.scope(() => fn(y.narrow(2, i * s.dim, s.dim).reshape(b, t, s.heads, s.head_dim).contiguous()))
        const rms = n => x => F.rms_norm(x, [s.head_dim], n, 1e-6).transpose(1, 2)
        return {q: head(0, rms(norm.q)), k: head(1, rms(norm.k)), v: head(2, x => x.transpose(1, 2).contiguous())}
    }

    // Those of each of `parts` as one, the parts' own freed.
    function whole(parts) {
        if (parts.length === 1) return {q: parts[0].q, k: parts[0].k, v: parts[0].v}
        return ec.ml.scope(() => {
            const all = {}
            for (const name of ["q", "k", "v"]) {
                const own = parts.map(p => p[name])
                all[name] = ec.ml.cat(own, 2)
                ec.ml.dispose(own)
            }
            return all
        })
    }

    function attend(s, {q, k, v}, rope) {
        const [b, , t] = q.shape
        const opts = {style: "interleaved", layout: "pairs"}
        const turned = x => F.rope(x, rope.cos, rope.sin, opts)
        const o = F.scaled_dot_product_attention(turned(q), turned(k), v, null, {half: true})
        return o.transpose(1, 2).reshape(b, t, s.dim)
    }

    // The two halves of `(..., 2 * n)`, the first the gate, over ROOM.
    function gated(y) {
        const n = y.shape[2] / 2
        return F.silu_mul(y.narrow(2, 0, n).contiguous(), y.narrow(2, n, n).div(ROOM))
    }

    function mlp(s, l, x, m) {
        const fed = pieces(x.shape[1], (at, n) =>
            l.down.forward(gated(l.up.forward(moved(s, some(x, at, n), m)).float())).float())
        return x.add(joined(fed, 1).mul(m.gate.mul(ROOM)))
    }

    function double_forward(s, l, x, text, rope, times) {
        const [xm, tm] = times
        const nt = text.shape[1]
        const o = ec.ml.scope(() => {
            const of = (half, y, m) =>
                pieces(y.shape[1], (at, n) => heads(s, half.norm, half.qkv.forward(moved(s, some(y, at, n), m)).float()))
            return attend(s, whole([...of(l.text, text, tm[0]), ...of(l.image, x, xm[0])]), rope)
        })
        const part = (layer, y, at, m) =>
            ec.ml.scope(() => y.add(layer.out.forward(some(o, at, y.shape[1])).float().mul(m.gate)))
        const text1 = part(l.text, text, 0, tm[0])
        const x1 = part(l.image, x, nt, xm[0])
        o.dispose()
        return {text: ec.ml.scope(() => mlp(s, l.text, text1, tm[1])), x: ec.ml.scope(() => mlp(s, l.image, x1, xm[1]))}
    }

    function single_forward(s, l, x, rope, m) {
        const count = x.shape[1]
        const parts = pieces(count, (at, n) => {
            const y = l.all.forward(moved(s, some(x, at, n), m)).float()
            const fed = ec.ml.scope(() => gated(y.narrow(2, 3 * s.dim, y.shape[2] - 3 * s.dim)))
            return Object.assign(heads(s, l.norm, y), {fed})
        })
        const all = whole(parts)
        const attended = ec.ml.scope(() => attend(s, all, rope))
        ec.ml.dispose(all)
        const o = pieces(count, (at, n, i) => {
            const y = l.out.forward(ec.ml.cat([some(attended, at, n).div(ROOM), parts[i].fed], 2)).float()
            parts[i].fed.dispose()
            return y
        })
        attended.dispose()
        return x.add(joined(o, 1).mul(m.gate.mul(ROOM)))
    }

    // A latent `(1, 128, h, w)` as its tokens, row by row.
    const packed = x => x.flatten(2).transpose(1, 2)

    // What every step shares: the prompt's tokens and the other images', and the rotary tables, for a latent of h by w.
    function prepare(m, text, references, h, w) {
        const s = m.s
        return ec.ml.scope(() => {
            const tokens = m.text_in.forward(text.float()).float()
            const nt = tokens.shape[1]
            const places = [[0, h, w], ...references.map((z, i) => [10 * (i + 1), z.shape[2], z.shape[3]])]
            const total = places.reduce((n, [, r, c]) => n + r * c, nt)
            const at = Array.from({length: 4}, () => new Float64Array(total))
            for (let i = 0; i < nt; i++) at[3][i] = i
            let n = nt
            for (const [which, rows, cols] of places) {
                for (let i = 0; i < rows * cols; i++, n++) {
                    at[0][n] = which
                    at[1][n] = Math.floor(i / cols)
                    at[2][n] = i % cols
                }
            }
            const rope = D.rope_axes(
                s.axes.map((dim, i) => ({dim, positions: at[i]})),
                {theta: s.theta, device: tokens.device}
            )
            return {rope, text: tokens, extra: references.length ? ec.ml.cat(references.map(z => packed(z.float())), 1) : null}
        })
    }

    // The velocity at `sigma` for the latent `x (1, 128, h, w)`.
    function velocity(m, x, shared, sigma) {
        const s = m.s
        return ec.ml.scope(() => {
            const [, c, h, w] = x.shape
            const time = F.silu(m.time2.forward(F.silu(m.time1.forward(D.timestep_embedding(sigma * 1000, 256)).float())).float())
            const own = packed(x)
            let y = m.image_in.forward(shared.extra ? ec.ml.cat([own, shared.extra], 1) : own.contiguous()).float()
            let text = shared.text
            const times = [modulation(m.image_time, time, s.dim, 2), modulation(m.text_time, time, s.dim, 2)]
            for (const l of m.double) {
                const next = ec.ml.scope(() => double_forward(s, l, y, text, shared.rope, times))
                y.dispose()
                if (text !== shared.text) text.dispose()
                y = next.x
                text = next.text
            }
            const nt = text.shape[1]
            y = ec.ml.cat([text, y], 1)
            const [one] = modulation(m.single_time, time, s.dim, 1)
            for (const l of m.single) {
                const next = ec.ml.scope(() => single_forward(s, l, y, shared.rope, one))
                y.dispose()
                y = next
            }
            const last = m.out_time.forward(time).float().unsqueeze(1)
            const out = normed(s, y.narrow(1, nt, h * w).contiguous())
                .mul(last.narrow(2, s.dim, s.dim).add(1))
                .add(last.narrow(2, 0, s.dim))
            return m.out.forward(out).float().transpose(1, 2).reshape(1, c, h, w)
        })
    }

    // How far the transformer's latents lie, by the autoencoder's batch norm, `(1, 128, 1, 1)` each.
    function spread(sd, config, device) {
        const at = name => sd.get("bn." + name).float().reshape(1, -1, 1, 1).to(device)
        return {mean: at("running_mean"), std: at("running_var").add(config.batch_norm_eps).sqrt()}
    }

    // The autoencoder's latent of an image, each 2 by 2 of it one place, as the transformer reads it.
    function reference(model, x) {
        return ec.ml.scope(() => {
            const z = V.encode(model.encoder_half(), x.to(model.device).to(model.vae_dtype)).float()
            const [b, c, h, w] = z.shape
            const y = z
                .reshape(b, c, h / 2, 2, w / 2, 2)
                .permute(0, 1, 3, 5, 2, 4)
                .reshape(b, 4 * c, h / 2, w / 2)
            return y.sub(model.spread.mean).div(model.spread.std)
        })
    }

    return {
        load(weights, conf) {
            const c = conf || {}
            const {device, encoder_device, vae_dtype} = I.devices(c)
            const text_sd = ec.ml.load(I.file(weights, c, "encoder_file", "Qwen3-4B-Q4_K_M.gguf"), {device: encoder_device})
            const encoder_config = () => ec.ml.read_json(I.file(weights, c, "encoder_config", "text_encoder/config.json"))
            const settings = T.config(text_sd.config() || encoder_config())
            const vae_config = ec.ml.read_json(I.file(weights, c, "vae_config", "vae/config.json"))
            const vae_file = I.file(weights, c, "vae_file", "vae/diffusion_pytorch_model.safetensors")
            const vae_sd = ec.ml.load(vae_file, {dtype: vae_dtype})
            let encoder_half = null
            return {
                conf: c,
                device,
                encoder_device,
                vae_dtype,
                tok: ec.ml.tokenizer(text_sd.format === "gguf" ? text_sd : "."),
                encoder: T.load(text_sd, settings),
                transformer: load_transformer(ec.ml.load(I.file(weights, c, "transformer_file", "flux-2-klein-4b-Q8_0.gguf"))),
                vae: V.load(vae_sd, vae_config),
                spread: spread(vae_sd, vae_config, device),
                // loaded with the first image to edit
                encoder_half: () => (encoder_half = encoder_half || V.load_encoder(vae_sd, vae_config))
            }
        },

        generate_image(model, prompt, opts, on_step) {
            const o = Object.assign({}, model.conf, opts || {})
            const m = model.transformer
            // the pixels of a token's side: 16
            const token = 2 * model.vae.scale
            const files = Array.from(o.images || [])
            const most = I.pick(o.max_images, 4)
            if (files.length > most) throw new Error(`flux2_klein: ${files.length} images to edit, more than ${most}`)
            // on the CPU until each is encoded
            const on = {max_area: AREA, multiple: 16, device: "cpu"}
            const images = files.map(image => (image.shape ? image : ec.ml.read_image(image, on)))
            const {ids, truncated} = I.prompt_ids(model.tok, prompt, TOKENS, "<think>\n\n</think>\n\n")
            return I.run(o, on_step, {
                steps: 4,
                // what it reads: the prompt's and the images'
                tokens: ids.length + images.reduce((sum, x) => sum + (x.shape[2] * x.shape[3]) / (token * token), 0),
                truncated,
                like: images.length ? images[0].shape.slice(2) : null,
                encode: () =>
                    ec.ml.scope(() => {
                        const fill = new Uint32Array(TOKENS).fill(model.tok.token_to_id(FILL))
                        fill.set(ids)
                        const mask = new Uint32Array(TOKENS).fill(1, 0, ids.length)
                        const on = {device: model.encoder_device, shape: [1, TOKENS]}
                        const given = ec.ml.tensor(fill, on)
                        const states = T.forward(model.encoder, given, {
                            attention_mask: ec.ml.tensor(mask, on),
                            // the fill's places go on from the prompt's
                            positions: ec.ml.tensor(Uint32Array.from(fill, (_, i) => i), on),
                            hidden_layers: STATES
                        }).hidden_layers
                        return ec.ml.cat(states.map(h => h.float()), 2).to(model.device)
                    }),
                prepare: (text, h, w) => {
                    const references = images.map((image, i) => {
                        const z = reference(model, image)
                        if (o.on_tensor) o.on_tensor(`reference${i}`, z)
                        return z
                    })
                    return prepare(m, text, references, h / token, w / token)
                },
                noise: (h, w) => [1, m.s.channels, h / token, w / token],
                sigmas: (steps, h, w) => D.flow_sigmas(steps, {mu: shift((h / token) * (w / token), steps)}),
                velocity: (x, shared, sigma) => velocity(m, x, shared, sigma),
                decode: (x, on_tile) => {
                    const [b, c, h, w] = x.shape
                    const z = x
                        .mul(model.spread.std)
                        .add(model.spread.mean)
                        .reshape(b, c / 4, 2, 2, h, w)
                        .permute(0, 1, 4, 2, 5, 3)
                        .reshape(b, c / 4, 2 * h, 2 * w)
                    const tile = Math.floor(I.pick(o.vae_tile, 0) / model.vae.scale)
                    return V.decode(model.vae, z.to(model.vae_dtype), {tile, on_tile})
                }
            })
        }
    }

    // How far the noise levels are moved for an image of `tokens` in `steps` (the reference's compute_empirical_mu).
    function shift(tokens, steps) {
        const at200 = 0.00016927 * tokens + 0.45666666
        if (tokens > 4300) return at200
        const at10 = 8.73809524e-5 * tokens + 1.89833333
        const slope = (at200 - at10) / 190
        return slope * steps + at200 - 200 * slope
    }
})()
