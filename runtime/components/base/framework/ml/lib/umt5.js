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

// UMT5's encoder (transformers' UMT5EncoderModel), from a GGUF with llama.cpp's names: the text encoder of Wan's video models
// (wan_video.js).
//
// - `load(sd)`, and `encode(m, ids)`: the last state, `(tokens, dim)` in f32 on the encoder's device, over the prompt's tokens
//   alone: nothing is filled up or masked.
// - Attention adds a bias for the distance from one token to another, in 32 buckets; each layer has its own table.
;(() => {
    const F = ec.ml.F
    const nn = ec.ml.nn

    function load(sd) {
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

    function encode(m, ids) {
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

    return {load, encode}
})()
