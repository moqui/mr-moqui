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

// The decoder and the encoder of diffusers' AutoencoderKL, an image model's latents to pixels and back (plans/archive/Image-Generation.md):
// `const V = ec.ml.require('lib/autoencoder_kl.js')`.
//
// - `load(sd, config, {prefix})`: the decoder from a state dict by diffusers' names (`decoder.up_blocks.0...`) and its
//   `config.json` (`block_out_channels`, `layers_per_block`, `norm_num_groups`, `latent_channels`).
// - `decode(vae, z, {tile, overlap, on_tile})`: `z (1, latent_channels, h, w)`, already unscaled, to
//   `(1, 3, 8h, 8w)` about -1 to 1. With `tile`, a size in latent rows and columns, a larger latent is decoded in tiles
//   of that size that overlap by `overlap` (a fourth of it) and are blended across the overlap, so memory follows the
//   tile and not the image; each tile's group norms see only the tile, so the result differs a little from the whole's.
//   `on_tile(done, of)` is called after each; false stops, and `decode` gives null.
// - `load_encoder(sd, config, {prefix, quant})`: the encoder (`encoder.down_blocks.0...`), and `encode(encoder, x)`: pixels
//   `(1, 3, h, w)` of -1 to 1 to the latent they most likely have, `(1, latent_channels, h/8, w/8)`, unscaled.
// - A model with convolutions between the latents and its two halves (`post_quant_conv`, `quant_conv`: FLUX.2's) has
//   them applied.
// - `pixels(x)`: `(1, 3, h, w)` of -1 to 1 as RGB bytes, row by row.
//
// The wiring follows diffusers' Decoder: conv_in, a middle block (residual, attention over all positions with one head,
// residual), up blocks of `layers_per_block + 1` residuals each with a nearest upsampling and a convolution but for the
// last, then a group norm, SiLU and conv_out. The encoder is the same turned round, its downsampling a convolution of
// stride 2 over a row and a column of zeros added at the end. Each block runs in its own `ec.ml.scope`.
;(() => {
    const F = ec.ml.F

    // What makes the parts both halves have, of the tensors under `prefix`.
    function parts(sd, config, prefix) {
        const nn = ec.ml.nn
        const groups = {num_groups: config.norm_num_groups || 32, eps: 1e-6}
        const conv = (name, padding, stride) => new nn.Conv2d(sd, name, {padding, stride: stride || 1})
        const residual = name => ({
            norm1: new nn.GroupNorm(sd, name + ".norm1", groups),
            conv1: conv(name + ".conv1", 1),
            norm2: new nn.GroupNorm(sd, name + ".norm2", groups),
            conv2: conv(name + ".conv2", 1),
            shortcut: sd.has(name + ".conv_shortcut.weight") ? conv(name + ".conv_shortcut", 0) : null
        })
        const mid = prefix + "mid_block."
        const attention = mid + "attentions.0"
        return {
            conv,
            residual,
            ends: () => ({
                conv_in: conv(prefix + "conv_in", 1),
                first: residual(mid + "resnets.0"),
                attention: {
                    norm: new nn.GroupNorm(sd, attention + ".group_norm", groups),
                    q: new nn.Linear(sd, attention + ".to_q"),
                    k: new nn.Linear(sd, attention + ".to_k"),
                    v: new nn.Linear(sd, attention + ".to_v"),
                    out: new nn.Linear(sd, attention + ".to_out.0")
                },
                second: residual(mid + "resnets.1"),
                norm_out: new nn.GroupNorm(sd, prefix + "conv_norm_out", groups),
                conv_out: conv(prefix + "conv_out", 1)
            })
        }
    }

    function load(sd, config, opts) {
        const prefix = (opts && opts.prefix) || "decoder."
        const {conv, residual, ends} = parts(sd, config, prefix)
        const blocks = []
        for (let i = 0; i < config.block_out_channels.length; i++) {
            const at = `${prefix}up_blocks.${i}.`
            const residuals = []
            for (let j = 0; j <= (config.layers_per_block || 2); j++) residuals.push(residual(`${at}resnets.${j}`))
            const up = `${at}upsamplers.0.conv`
            blocks.push({residuals, up: sd.has(up + ".weight") ? conv(up, 1) : null})
        }
        return Object.assign(ends(), {
            scale: Math.pow(2, blocks.filter(b => b.up).length),
            blocks,
            quant: sd.has("post_quant_conv.weight") ? conv("post_quant_conv", 0) : null
        })
    }

    function load_encoder(sd, config, opts) {
        const prefix = (opts && opts.prefix) || "encoder."
        const {conv, residual, ends} = parts(sd, config, prefix)
        const blocks = []
        for (let i = 0; i < config.block_out_channels.length; i++) {
            const at = `${prefix}down_blocks.${i}.`
            const residuals = []
            for (let j = 0; j < (config.layers_per_block || 2); j++) residuals.push(residual(`${at}resnets.${j}`))
            const down = `${at}downsamplers.0.conv`
            blocks.push({residuals, down: sd.has(down + ".weight") ? conv(down, 0, 2) : null})
        }
        return Object.assign(ends(), {
            scale: Math.pow(2, blocks.filter(b => b.down).length),
            channels: config.latent_channels,
            blocks,
            quant: sd.has("quant_conv.weight") ? conv("quant_conv", 0) : null
        })
    }

    function residual_forward(r, x) {
        const h = ec.ml.scope(() => r.conv1.forward(F.silu(r.norm1.forward(x))))
        const y = ec.ml.scope(() => r.conv2.forward(F.silu(r.norm2.forward(h))))
        h.dispose()
        return (r.shortcut ? r.shortcut.forward(x) : x).add(y)
    }

    function attention_forward(a, x) {
        const [b, c, h, w] = x.shape
        const y = a.norm
            .forward(x)
            .reshape(b, c, h * w)
            .transpose(1, 2)
        // in f32 also where the decoder is f16: the scores pass its most
        const heads = l => l.forward(y).unsqueeze(1).float()
        const o = F.scaled_dot_product_attention(heads(a.q), heads(a.k), heads(a.v))
        return x.add(
            a.out
                .forward(o.squeeze(1).to(y.dtype))
                .transpose(1, 2)
                .reshape(b, c, h, w)
        )
    }

    function middle(half, step) {
        step(x => residual_forward(half.first, x))
        step(x => attention_forward(half.attention, x))
        step(x => residual_forward(half.second, x))
    }

    function encode(encoder, x) {
        return ec.ml.scope(() => {
            let h = encoder.conv_in.forward(x)
            const step = fn => {
                const next = ec.ml.scope(() => fn(h))
                h.dispose()
                h = next
            }
            for (const block of encoder.blocks) {
                for (const r of block.residuals) step(y => residual_forward(r, y))
                if (block.down) step(y => block.down.forward(F.pad(y, [0, 1, 0, 1])))
            }
            middle(encoder, step)
            step(y => encoder.conv_out.forward(F.silu(encoder.norm_out.forward(y))))
            if (encoder.quant) step(y => encoder.quant.forward(y))
            // the mean, the first half of its channels; the other is how sure of it the encoder is
            return h.narrow(1, 0, encoder.channels).contiguous()
        })
    }

    function decode_whole(vae, z) {
        return ec.ml.scope(() => {
            let h = vae.conv_in.forward(vae.quant ? vae.quant.forward(z) : z)
            const step = fn => {
                const next = ec.ml.scope(() => fn(h))
                h.dispose()
                h = next
            }
            middle(vae, step)
            for (const block of vae.blocks) {
                for (const r of block.residuals) step(x => residual_forward(r, x))
                if (block.up) step(x => block.up.forward(F.interpolate(x, {scale_factor: 2, mode: "nearest"})))
            }
            step(x => vae.conv_out.forward(F.silu(vae.norm_out.forward(x))))
            return h
        })
    }

    // Where the tiles of `size` over `length` start: `stride` apart, the last one ending at the end.
    function starts(length, size, stride) {
        if (length <= size) return [0]
        const out = []
        for (let at = 0; at + size < length; at += stride) out.push(at)
        out.push(length - size)
        return out
    }

    // How much each of a tile's `n` rows (or columns) of pixels counts: rising over the overlap with the tile before it
    // and falling over the one with the tile after.
    function ramp(n, before, after) {
        const out = new Float32Array(n).fill(1)
        for (let i = 0; i < before; i++) out[i] = (i + 0.5) / before
        for (let i = 0; i < after; i++) out[n - 1 - i] = Math.min(out[n - 1 - i], (i + 0.5) / after)
        return out
    }

    function decode(vae, z, opts) {
        const o = opts || {}
        const [, , h, w] = z.shape
        const tile = o.tile || 0
        if (!tile || (h <= tile && w <= tile)) return decode_whole(vae, z)
        const overlap = o.overlap || Math.floor(tile / 4)
        const s = vae.scale
        const rows = starts(h, tile, tile - overlap)
        const cols = starts(w, tile, tile - overlap)
        // the tile before `i` ends this many latents into it
        const shared = (list, i) => (i > 0 && i < list.length ? list[i - 1] + tile - list[i] : 0)
        const nh = Math.min(tile, h)
        const nw = Math.min(tile, w)
        const cpu = {device: "cpu"}
        // summed on the CPU, so the GPU holds one tile
        let sum = ec.ml.zeros([1, 3, h * s, w * s], cpu)
        let weight = ec.ml.zeros([1, 1, h * s, w * s], cpu)
        let done = 0
        for (let i = 0; i < rows.length; i++) {
            for (let j = 0; j < cols.length; j++) {
                const added = ec.ml.scope(() => {
                    const part = z.narrow(2, rows[i], nh).narrow(3, cols[j], nw)
                    const x = decode_whole(vae, part.contiguous()).float().to("cpu")
                    const down = ramp(nh * s, shared(rows, i) * s, shared(rows, i + 1) * s)
                    const across = ramp(nw * s, shared(cols, j) * s, shared(cols, j + 1) * s)
                    const mask = ec.ml
                        .tensor(down, {device: "cpu", shape: [1, 1, nh * s, 1]})
                        .mul(ec.ml.tensor(across, {device: "cpu", shape: [1, 1, 1, nw * s]}))
                    const pads = [cols[j] * s, (w - cols[j] - nw) * s, rows[i] * s, (h - rows[i] - nh) * s]
                    return {sum: sum.add(F.pad(x.mul(mask), pads)), weight: weight.add(F.pad(mask, pads))}
                })
                sum.dispose()
                weight.dispose()
                sum = added.sum
                weight = added.weight
                if (o.on_tile && o.on_tile(++done, rows.length * cols.length) === false) return null
            }
        }
        return sum.div(weight)
    }

    function pixels(x) {
        return ec.ml.scope(() =>
            x
                .float()
                .clamp(-1, 1)
                .add(1)
                .mul(127.5)
                .round()
                .to("uint8")
                .squeeze(0)
                .permute(1, 2, 0)
                .contiguous()
                .to_array()
        )
    }

    return {load, decode, load_encoder, encode, pixels}
})()
