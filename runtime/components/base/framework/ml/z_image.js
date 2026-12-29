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

// Z-Image-Turbo, mode `image` (plans/archive/Image-Generation.md): `generate_image(model, prompt, {width, height, steps, seed},
// on_step)`, text to an image. Ported from diffusers' ZImagePipeline and ZImageTransformer2DModel.
//
// - Three parts. The text encoder is Qwen3-4B (lib/transformer.js), whose state before its last layer describes the
//   prompt, in the chat template as the user's turn. The transformer turns noise into a latent over `steps` steps. The
//   autoencoder's decoder (lib/autoencoder_kl.js) turns that latent, an eighth of the image's size, into pixels.
// - The transformer, 3840 wide with 30 heads, reads the latent as patches of 2 by 2, a token for 16 by 16 pixels: two
//   blocks over the image's tokens, two over the prompt's, then 30 over both, the image's first. Each block is
//   attention and a SiLU-gated MLP with an RMSNorm before and after each, and (not the prompt's two) a scale and a gate
//   from the time. Rotary positions have three axes: the prompt's tokens go along the first from 1, and the image's
//   are at the place after them, by row and column. Both parts are filled to a multiple of 32 with learned tokens,
//   which take part in the attention (the reference masks nothing for one image).
// - Turbo is distilled: no guidance and no negative prompt, and 8 steps are what it was made for. The model gives the
//   velocity from the image to the noise with its sign turned.
// - The weights are a GGUF with the original names (`attention.qkv`, `attention.out`); its hidden state is f32, and its
//   linear layers multiply as the file has them.
//
// generate_image gives `{width, height, pixels, seed, steps, tokens, truncated, stopped}` (`pixels` RGB bytes, row by
// row; absent when stopped) and timings in milliseconds (`encode_ms`, `steps_ms`, `decode_ms`, `total_ms`).
// `on_step({step, steps, stage})` is called after the prompt is encoded (step 0) and after each step; false stops.
// A `seed` makes a run reproducible on one device; without one a random seed is taken and given back.
//
// A test's or a tool's options, from a script that requires this one: `noise` and `text` (tensors in place of the seed's
// noise and the encoder's state) and `on_tensor(name, tensor)`, which sees `text`, each step's `velocity<i>`, `latent`
// and `image`.
//
// Settings (the catalog's `settings`, a call's options over them): `width` and `height` (1024; multiples of 16, at most
// `max_side`), `steps` (8), `max_side` (2048), `max_text_tokens` (512, the reference's; a longer prompt is cut),
// `encoder_device` (the session's, or `gpu`; `cpu` keeps the encoder's weights off the GPU), `vae_tile` (0: the decoder's tile in
// pixels, for a GPU without room for the whole), `vae_dtype` (float16 on a GPU, float32 on a CPU).
// In float16 the decoder takes a third of the time, and no pixel differs by more than one level of 255.
;(() => {
    const T = ec.ml.require("lib/transformer.js")
    const D = ec.ml.require("lib/diffusion.js")
    const V = ec.ml.require("lib/autoencoder_kl.js")
    const I = ec.ml.require("lib/image_model.js")("z_image")
    const F = ec.ml.F

    const PATCH = 2
    const FILL = 32
    // The MLP's gated values pass 65504, f16's most, and the GPUs' quantized products take their input in f16 parts (its
    // blocks' scales on CUDA, itself on Vulkan). Its last layer has no bias, so it takes them divided by this, a power
    // of two. The norm after it takes the scale out again, its epsilon divided to match.
    const ROOM = 128

    function block(sd, p, s) {
        const nn = ec.ml.nn
        const eps = {eps: s.eps}
        return {
            qkv: new nn.Linear(sd, p + "attention.qkv"),
            out: new nn.Linear(sd, p + "attention.out"),
            q_norm: new nn.RMSNorm(sd, p + "attention.q_norm", {eps: 1e-5}),
            k_norm: new nn.RMSNorm(sd, p + "attention.k_norm", {eps: 1e-5}),
            attention_norm1: new nn.RMSNorm(sd, p + "attention_norm1", eps),
            attention_norm2: new nn.RMSNorm(sd, p + "attention_norm2", eps),
            ffn_norm1: new nn.RMSNorm(sd, p + "ffn_norm1", eps),
            ffn_norm2: new nn.RMSNorm(sd, p + "ffn_norm2", {eps: s.eps / (ROOM * ROOM)}),
            w1: new nn.Linear(sd, p + "feed_forward.w1"),
            w2: new nn.Linear(sd, p + "feed_forward.w2"),
            w3: new nn.Linear(sd, p + "feed_forward.w3"),
            modulation: sd.has(p + "adaLN_modulation.0.weight") ? new nn.Linear(sd, p + "adaLN_modulation.0") : null
        }
    }

    function load_transformer(sd) {
        const nn = ec.ml.nn
        const count = prefix => {
            let n = 0
            while (sd.has(`${prefix}.${n}.attention.qkv.weight`)) n++
            return n
        }
        const s = {eps: 1e-5, head_dim: sd.shape("layers.0.attention.q_norm.weight")[0], dim: sd.shape("x_pad_token")[1]}
        s.heads = s.dim / s.head_dim
        // 32, 48 and 48 of the head's 128
        s.axes = [s.head_dim / 4, (s.head_dim * 3) / 8, (s.head_dim * 3) / 8]
        s.theta = 256
        const blocks = prefix => Array.from({length: count(prefix)}, (_, i) => block(sd, `${prefix}.${i}.`, s))
        return {
            s,
            time1: new nn.Linear(sd, "t_embedder.mlp.0"),
            time2: new nn.Linear(sd, "t_embedder.mlp.2"),
            text_norm: new nn.RMSNorm(sd, "cap_embedder.0", {eps: s.eps}),
            text_in: new nn.Linear(sd, "cap_embedder.1"),
            image_in: new nn.Linear(sd, "x_embedder"),
            text_fill: sd.get("cap_pad_token").float(),
            image_fill: sd.get("x_pad_token").float(),
            image_blocks: blocks("noise_refiner"),
            text_blocks: blocks("context_refiner"),
            blocks: blocks("layers"),
            out_scale: new nn.Linear(sd, "final_layer.adaLN_modulation.1"),
            out: new nn.Linear(sd, "final_layer.linear")
        }
    }

    // One block over `x (1, t, dim)`, `time (1, 256)` or null.
    function block_forward(s, l, x, rope, time) {
        const [b, t] = x.shape
        const parts = l.modulation && time ? l.modulation.forward(time).float().unsqueeze(1) : null
        const part = i => parts.narrow(2, i * s.dim, s.dim)
        const scaled = (y, i) => (parts ? y.mul(part(i).add(1)) : y)
        const gated = (y, i) => (parts ? y.mul(part(i).tanh()) : y)
        const attended = ec.ml.scope(() => {
            const qkv = l.qkv.forward(scaled(l.attention_norm1.forward(x), 0)).float()
            const width = s.heads * s.head_dim
            const head = i => qkv.narrow(2, i * width, width).reshape(b, t, s.heads, s.head_dim)
            const opts = {style: "interleaved", layout: "pairs"}
            const q = F.rope(l.q_norm.forward(head(0)).transpose(1, 2), rope.cos, rope.sin, opts)
            const k = F.rope(l.k_norm.forward(head(1)).transpose(1, 2), rope.cos, rope.sin, opts)
            const o = F.scaled_dot_product_attention(q, k, head(2).transpose(1, 2), null, {half: true})
            return l.out.forward(o.transpose(1, 2).reshape(b, t, width)).float()
        })
        const a = x.add(gated(l.attention_norm2.forward(attended), 1))
        attended.dispose()
        const fed = ec.ml.scope(() => {
            const y = scaled(l.ffn_norm1.forward(a), 2)
            const gate = F.silu_mul(l.w1.forward(y).float(), l.w3.forward(y.div(ROOM)).float())
            return l.w2.forward(gate).float()
        })
        return a.add(gated(l.ffn_norm2.forward(fed), 3))
    }

    // Tokens `x (1, n, dim)` filled to a multiple of FILL with `token (1, dim)`.
    function filled(x, token) {
        const missing = (FILL - (x.shape[1] % FILL)) % FILL
        return missing ? ec.ml.cat([x, token.unsqueeze(0).expand(1, missing, token.shape[1])], 1) : x
    }

    // What every step shares: the rotary tables, and the prompt's tokens after their own blocks.
    function prepare(m, text, h, w) {
        const s = m.s
        return ec.ml.scope(() => {
            const tokens = filled(m.text_in.forward(m.text_norm.forward(text.float())).float(), m.text_fill)
            const nt = tokens.shape[1]
            const rows = h / PATCH
            const cols = w / PATCH
            const image = rows * cols
            const ni = image + ((FILL - (image % FILL)) % FILL)
            const at = [new Float64Array(ni + nt), new Float64Array(ni + nt), new Float64Array(ni + nt)]
            // the fill's place is 0, 0, 0
            for (let i = 0; i < image; i++) {
                at[0][i] = nt + 1
                at[1][i] = Math.floor(i / cols)
                at[2][i] = i % cols
            }
            for (let i = 0; i < nt; i++) at[0][ni + i] = i + 1
            const both = D.rope_axes(
                s.axes.map((dim, i) => ({dim, positions: at[i]})),
                {theta: s.theta, device: tokens.device}
            )
            const cut = (start, n) => ({
                cos: both.cos.narrow(0, start, n).contiguous(),
                sin: both.sin.narrow(0, start, n).contiguous()
            })
            const rope = {both, image: cut(0, ni), text: cut(ni, nt)}
            let y = tokens
            for (const l of m.text_blocks) y = ec.ml.scope(() => block_forward(s, l, y, rope.text, null))
            return {rope, text: y, image}
        })
    }

    // The velocity at `sigma` for the latent `x (1, 16, h, w)`.
    function velocity(m, x, shared, sigma) {
        const s = m.s
        return ec.ml.scope(() => {
            const [, , h, w] = x.shape
            const embedded = D.timestep_embedding((1 - sigma) * 1000, 256)
            const time = m.time2.forward(F.silu(m.time1.forward(embedded).float())).float()
            let y = filled(m.image_in.forward(D.patchify(x, PATCH)).float(), m.image_fill)
            const run = (l, rope) => {
                const next = ec.ml.scope(() => block_forward(s, l, y, rope, time))
                y.dispose()
                y = next
            }
            for (const l of m.image_blocks) run(l, shared.rope.image)
            y = ec.ml.cat([y, shared.text], 1)
            for (const l of m.blocks) run(l, shared.rope.both)
            const scale = m.out_scale.forward(F.silu(time)).float().unsqueeze(1).add(1)
            const out = F.layer_norm(y.narrow(1, 0, shared.image).contiguous(), [s.dim], null, null, 1e-6).mul(scale)
            return D.unpatchify(m.out.forward(out).float(), h, w, PATCH).neg()
        })
    }

    // The encoder's state before its last layer, (1, tokens, 2560), on the transformer's device.
    function encode_prompt(model, ids) {
        const e = model.encoder
        return ec.ml.scope(() => {
            const input = ec.ml.tensor(Uint32Array.from(ids), {device: model.encoder_device, shape: [1, ids.length]})
            const [h] = T.forward(e, input, {hidden_layers: [e.layers.length - 1]}).hidden_layers
            return h.float().to(model.device)
        })
    }

    return {
        load(weights, conf) {
            const c = conf || {}
            const {device, encoder_device, vae_dtype} = I.devices(c)
            const text_sd = ec.ml.load(I.file(weights, c, "encoder_file", "Qwen3-4B-Q4_K_M.gguf"), {device: encoder_device})
            const settings = T.config(text_sd.config() || ec.ml.read_json(I.file(weights, c, "encoder_config", "text_encoder/config.json")))
            const vae_config = ec.ml.read_json(I.file(weights, c, "vae_config", "vae/config.json"))
            const vae_file = I.file(weights, c, "vae_file", "vae/diffusion_pytorch_model.safetensors")
            return {
                conf: c,
                device,
                encoder_device,
                vae_dtype,
                tok: ec.ml.tokenizer(text_sd.format === "gguf" ? text_sd : "."),
                encoder: T.load(text_sd, settings),
                transformer: load_transformer(ec.ml.load(I.file(weights, c, "transformer_file", "z-image-turbo-Q8_0.gguf"))),
                vae: V.load(ec.ml.load(vae_file, {dtype: vae_dtype, only: "decoder."}), vae_config),
                vae_scale: vae_config.scaling_factor,
                vae_shift: vae_config.shift_factor,
                channels: vae_config.latent_channels
            }
        },

        generate_image(model, prompt, opts, on_step) {
            const o = Object.assign({}, model.conf, opts || {})
            const m = model.transformer
            const scale = model.vae.scale
            // thinking is left open, as the reference has it
            const {ids, truncated} = I.prompt_ids(model.tok, prompt, I.pick(o.max_text_tokens, 512))
            return I.run(o, on_step, {
                steps: 8,
                tokens: ids.length,
                truncated,
                encode: () => encode_prompt(model, ids),
                prepare: (text, h, w) => prepare(m, text, h / scale, w / scale),
                noise: (h, w) => [1, model.channels, h / scale, w / scale],
                sigmas: steps => D.flow_sigmas(steps, {shift: 3}),
                velocity: (x, shared, sigma) => velocity(m, x, shared, sigma),
                decode: (x, on_tile) => {
                    const z = x.div(model.vae_scale).add(model.vae_shift)
                    const tile = Math.floor(I.pick(o.vae_tile, 0) / scale)
                    return V.decode(model.vae, z.to(model.vae_dtype), {tile, on_tile})
                }
            })
        }
    }
})()
