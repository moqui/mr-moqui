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

// A decoder-only transformer with settings (plans/archive/Machine-Learning.md §2.1.3, "Shared libraries"): Qwen3 first,
// and Llama-like models (Qwen2, Llama, Mistral) and Qwen3.5 by the same settings. A model script requires it,
// `const T = ec.ml.require('lib/transformer.js')`, and calls:
//
// - `config(json, overrides)`: the settings from a checkpoint's `config.json` (Hugging Face's names, transformers v4's
//   `rope_theta` and `rope_scaling` or v5's `rope_parameters`), or a GGUF's (`sd.config()`, the same names from its
//   metadata), with the script's overrides on top. Sliding-window attention and rope scaling other than linear and
//   Llama 3's are refused rather than run wrong. `prefix` (the weight names'
//   prefix), `embed` (the token embeddings' name under it, `embed_tokens`; `null` for a model fed only embeddings),
//   `attention_chunk` and `fused` come only from the overrides.
// - `load(sd, settings)`: the layers from a state dict, by the checkpoint's own weight names, with or without the
//   `model.` prefix (Qwen3-Embedding has none, Qwen3-Reranker and the causal LMs have it). The output head is an
//   `nn.Linear` of `lm_head.weight`, or of the token embeddings when `tie_word_embeddings`; `null` when neither is there.
//   A quantizing load (`quantize`) holds the head at 8 bits and the token embeddings at the file's dtype; a GGUF's
//   quantized head and embeddings stay as its publisher quantized them (the embeddings' rows dequantized as looked
//   up, the head's rows for `vocab_rows` copied quantized), and its `rope_freqs.weight` (Llama 3's scaling as
//   llama.cpp writes it) divides the rotary frequencies.
// - `pad(rows, {pad_id, side})`: token id rows (`Int32Array`s) as one `(batch, seq)` uint32 id tensor and its uint32
//   attention mask (1 for a token, 0 for padding), left or right padded.
// - `forward(model, ids, {inputs_embeds, attention_mask, positions, cache, logits_at, vocab_rows, hidden})`: a prefill
//   or a decode step, of token ids or of `inputs_embeds` `(batch, seq, hidden_size)` in their place (ids `null`).
//   `attention_mask` covers the cache and the new tokens, `(batch, past + seq)`; positions follow from it (each row
//   counts from its first token), or from the cache length. `logits_at` picks the positions to compute logits for,
//   `'last'` (left padding) or a `(batch,)` index tensor (right padding: `last_index(mask)`), and `vocab_rows` limits
//   the logits to those token ids: full-vocabulary logits are never computed for every position. `hidden_at` picks
//   positions the same way for `hidden_at`, the final norm's output there, `(batch, hidden_size)`. Gives
//   `{hidden, hidden_at, logits}`; `hidden` is the final norm's output at every position, `(batch, seq, hidden_size)`,
//   unless `hidden: false`. `hidden_layers`, a list of layer counts, asks instead for the states between the layers,
//   as transformers' `output_hidden_states` numbers them: 0 the embeddings, `i` what layer `i` of `num_hidden_layers`
//   gives, before the final norm. It gives `{hidden_layers}` alone, in the order asked, and runs no layer past the
//   last of them (an image model's text encoder).
// - `new_cache(model, max_len)`: a key/value cache per layer for decode steps; `forward` appends to it.
// - `last_index(mask)`, `pick(hidden, at)`, `logits(model, x, rows)`.
//
// Each layer runs in its own `ec.ml.scope` and the hidden state it replaces is disposed, so a forward pass holds one
// layer's intermediates at a time; a caller wraps each call in a scope of its own. A long prefill attends in chunks of
// `attention_chunk` queries, so the attention scores stay `(batch, heads, chunk, keys)`.
//
// A layer is one `ec.ml.nn.DecoderLayer` call (plans/archive/Machine-Learning.md §2.1.3, "When a script is too slow"):
// the same operations in the same order as `layer_forward` below, without the thirty-odd calls and their tensors
// crossing into the script. `fused: false` in the overrides (a model's `transformer` setting, which the framework's
// scripts pass on) runs each layer as those separate calls instead, for comparison.
//
// The wiring follows the Hugging Face transformers Qwen3 model (Qwen3DecoderLayer): pre-norm residual blocks of
// RMSNorm, attention (grouped-query heads, RMSNorm on each head's queries and keys when the checkpoint has
// `q_norm`/`k_norm`, rotary positions in the half style), and a SwiGLU MLP, `down(silu(gate(x)) * up(x))`.
//
// Qwen3.5 (`qwen3_5_text`) differs in three things. Its norms' weights are held less one. Its full attention has a gate
// beside each head's query and turns only `partial_rotary_factor` of each head. And three layers in four, by
// `layer_types`, have linear attention instead, a Gated DeltaNet: `ec.ml.nn.DeltaLayer`, which carries an
// `ec.ml.DeltaState` in the place of a key/value cache. It has no positions, so such a cache cannot be shortened, takes
// one sequence at a time and no padding.

function num(value, fallback) {
    return value === undefined || value === null ? fallback : value
}

// The head size when config.json does not give it, by model type: transformers' Qwen3 config defaults to 128, the
// Llama-like ones to hidden_size / num_attention_heads.
const HEAD_DIM = {qwen3: 128, qwen3_moe: 128}

// The settings, from a config.json's names.
function config(json, overrides) {
    const o = overrides || {}
    const c = Object.assign({}, json || {}, o)
    const hidden = c.hidden_size
    const heads = c.num_attention_heads
    if (!hidden || !heads || !c.num_hidden_layers || !c.intermediate_size) {
        throw new Error(
            "transformer.config: hidden_size, num_attention_heads, num_hidden_layers and intermediate_size are required"
        )
    }
    if (c.use_sliding_window === true || (c.use_sliding_window === undefined && typeof c.sliding_window === "number")) {
        throw new Error("transformer.config: sliding-window attention is not supported")
    }
    // transformers v5 keeps theta and the scaling in rope_parameters
    const params = c.rope_parameters || {}
    const theta = num(c.rope_theta, num(params.rope_theta, 10000))
    let scaling = c.rope_scaling || null
    if (!scaling && params.rope_type && params.rope_type !== "default") scaling = params
    let rope_factor = 1
    let rope_llama3 = null
    if (scaling) {
        const kind = scaling.rope_type || scaling.type
        if (kind === "linear") rope_factor = scaling.factor || 1
        else if (kind === "llama3") {
            rope_llama3 = {
                factor: num(scaling.factor, 8),
                low: num(scaling.low_freq_factor, 1),
                high: num(scaling.high_freq_factor, 4),
                original: num(scaling.original_max_position_embeddings, 8192)
            }
        } else if (kind !== "default") throw new Error(`transformer.config: rope scaling '${kind}' is not supported`)
    }
    const qwen35 = c.model_type === "qwen3_5_text"
    const kinds = c.layer_types || []
    const linear = kinds.map(kind => kind === "linear_attention")
    const other = kinds.find(kind => kind !== "full_attention" && kind !== "linear_attention")
    if (other || (linear.includes(true) && !qwen35)) {
        throw new Error(`transformer.config: '${other || "linear_attention"}' layers of a ${c.model_type} are not supported`)
    }
    if (qwen35 && kinds.length !== c.num_hidden_layers) {
        throw new Error(`transformer.config: layer_types names ${kinds.length} of ${c.num_hidden_layers} layers`)
    }
    const act = c.hidden_act || "silu"
    if (act !== "silu") throw new Error(`transformer.config: activation '${act}' is not supported (silu)`)
    return {
        hidden_size: hidden,
        num_hidden_layers: c.num_hidden_layers,
        num_attention_heads: heads,
        num_key_value_heads: num(c.num_key_value_heads, heads),
        head_dim: num(c.head_dim, num(HEAD_DIM[c.model_type], hidden / heads)),
        intermediate_size: c.intermediate_size,
        rms_norm_eps: num(c.rms_norm_eps, 1e-6),
        // what a norm's weight is held less, and whether each head's query comes with a gate
        norm_offset: qwen35 ? 1 : 0,
        gated: qwen35,
        // for each layer whether its attention is linear, and those layers' heads
        linear: linear.includes(true) ? linear : null,
        delta: qwen35 ? {k_heads: c.linear_num_key_heads, v_heads: c.linear_num_value_heads, head_dim: c.linear_key_head_dim} : null,
        partial_rotary: num(c.partial_rotary_factor, num(params.partial_rotary_factor, 1)),
        rope_theta: theta,
        rope_factor,
        rope_llama3,
        tie_word_embeddings: !!c.tie_word_embeddings,
        vocab_size: c.vocab_size,
        prefix: o.prefix,
        embed: o.embed === undefined ? "embed_tokens" : o.embed,
        attention_chunk: num(o.attention_chunk, 512),
        fused: o.fused !== false,
        max_len: num(c.max_position_embeddings, 32768)
    }
}

// The layers, by the checkpoint's names.
function load(sd, settings) {
    const s = settings
    const prefixes = ["model.", "model.language_model."]
    const given_prefix = s.prefix !== undefined && s.prefix !== null
    const prefix = given_prefix ? s.prefix : prefixes.find(p => sd.has(p + "embed_tokens.weight")) || ""
    const nn = ec.ml.nn
    const eps = {eps: s.rms_norm_eps}
    // a norm that scales by one more than its weight: the sum at f32, as bf16 would round it
    const rms_norm = name => {
        if (!s.norm_offset) return nn.RMSNorm(sd, name, eps)
        return ec.ml.scope(() => {
            const weight = sd.get(name + ".weight").float().add(s.norm_offset)
            return nn.RMSNorm(ec.ml.state_dict({weight}), eps)
        })
    }
    const embed_name = prefix + (s.embed || "embed_tokens")
    // the table at the file's dtype in a quantizing load (bf16, half of f32's bytes), its rows given at the load's
    const embed = s.embed === null ? null : nn.Embedding(sd, embed_name, {hold: "file"})
    const layers = []
    for (let i = 0; i < s.num_hidden_layers; i++) {
        const p = `${prefix}layers.${i}.`
        if (s.linear && s.linear[i]) {
            layers.push({linear: new nn.DeltaLayer(sd, p, Object.assign({norm_offset: s.norm_offset}, eps, s.delta))})
            continue
        }
        if (s.fused) {
            const fused = new nn.DecoderLayer(sd, p, {
                heads: s.num_attention_heads,
                kv_heads: s.num_key_value_heads,
                head_dim: s.head_dim,
                eps: s.rms_norm_eps,
                gated: s.gated,
                norm_offset: s.norm_offset
            })
            layers.push({fused})
            continue
        }
        const qk_norm = sd.has(p + "self_attn.q_norm.weight")
        layers.push({
            input_layernorm: rms_norm(p + "input_layernorm"),
            q_proj: nn.Linear(sd, p + "self_attn.q_proj"),
            k_proj: nn.Linear(sd, p + "self_attn.k_proj"),
            v_proj: nn.Linear(sd, p + "self_attn.v_proj"),
            o_proj: nn.Linear(sd, p + "self_attn.o_proj"),
            q_norm: qk_norm ? rms_norm(p + "self_attn.q_norm") : null,
            k_norm: qk_norm ? rms_norm(p + "self_attn.k_norm") : null,
            post_attention_layernorm: rms_norm(p + "post_attention_layernorm"),
            gate_proj: nn.Linear(sd, p + "mlp.gate_proj"),
            up_proj: nn.Linear(sd, p + "mlp.up_proj"),
            down_proj: nn.Linear(sd, p + "mlp.down_proj")
        })
    }
    const norm = rms_norm(prefix + "norm")
    // The output head: lm_head, or the token embeddings when tied, multiplied quantized when held so (a GGUF's, or a
    // quantizing load's), its rows for `vocab_rows` by Linear.rows.
    let lm_head = null
    if (sd.has("lm_head.weight")) lm_head = nn.Linear(sd, "lm_head")
    else if (embed && (s.tie_word_embeddings || !s.vocab_size)) lm_head = nn.Linear(sd, embed_name)
    // The rotary frequencies as transformers makes them, in f32: 1 / theta^(2i / head_dim); Llama 3's scaling as
    // transformers' _compute_llama3_parameters, or a GGUF's own factors (rope_freqs.weight) as llama.cpp divides by them.
    const inv_freq = ec.ml.keep(
        ec.ml.scope(() => {
            const turned = Math.floor(s.head_dim * s.partial_rotary)
            const exps = ec.ml.arange(0, turned, 2, {dtype: "float32"}).div(turned)
            let f = ec.ml
                .full([turned / 2], s.rope_theta)
                .pow(exps)
                .reciprocal()
                .div(s.rope_factor)
            if (s.rope_llama3) f = ec.ml.tensor(llama3_frequencies(f.to_array(), s.rope_llama3))
            else if (sd.has("rope_freqs.weight")) f = f.div(sd.get("rope_freqs.weight").float().to(f.device))
            // beside the weights, which a script may load on another device than the session's
            return f.to(sd.device)
        })
    )
    // the dtype the layers are held at, or give in a quantizing load
    const dtype = ec.ml.scope(() => sd.get(prefix + "norm.weight").dtype)
    return {settings: s, embed, layers, norm, lm_head, inv_freq, dtype}
}

// Llama 3's rotary scaling of `inv` (a Float32Array) as transformers computes it.
function llama3_frequencies(inv, r) {
    const low_wavelen = r.original / r.low
    const high_wavelen = r.original / r.high
    const out = new Float32Array(inv.length)
    for (let i = 0; i < inv.length; i++) {
        const f = inv[i]
        const wavelen = (2 * Math.PI) / f
        if (wavelen < high_wavelen) out[i] = f
        else if (wavelen > low_wavelen) out[i] = f / r.factor
        else {
            const smooth = (r.original / wavelen - r.low) / (r.high - r.low)
            out[i] = (1 - smooth) * (f / r.factor) + smooth * f
        }
    }
    return out
}

// Rows of token ids as one id tensor and its mask, padded on `side` with `pad_id`.
function pad(rows, opts) {
    const o = opts || {}
    const side = o.side || "left"
    const pad_id = num(o.pad_id, 0)
    const batch = rows.length
    let width = 0
    for (const r of rows) width = Math.max(width, r.length)
    const ids = new Uint32Array(batch * width).fill(pad_id)
    const mask = new Uint32Array(batch * width)
    for (let b = 0; b < batch; b++) {
        const r = rows[b]
        const start = b * width + (side === "left" ? width - r.length : 0)
        ids.set(r, start)
        mask.fill(1, start, start + r.length)
    }
    return {
        ids: ec.ml.tensor(ids, {shape: [batch, width]}),
        attention_mask: ec.ml.tensor(mask, {shape: [batch, width]}),
        lengths: rows.map(r => r.length)
    }
}

// The index of each row's last token under a right-padded mask, `(batch,)`.
function last_index(mask) {
    return mask.float().sum(1).sub(1).clamp(0, null)
}

// The hidden state at one position per row: `'last'` or a `(batch,)` index tensor.
function pick(hidden, at) {
    const [b, t, d] = hidden.shape
    if (at === "last") return hidden.select(1, t - 1)
    return hidden.gather(1, at.to("uint32").view(b, 1, 1).expand(b, 1, d).contiguous()).squeeze(1)
}

// Logits of `x (…, hidden)`: every token's, or only the token ids in `rows`.
function logits(model, x, rows) {
    if (!model.lm_head) throw new Error("transformer.logits: the checkpoint has no output head")
    const head = rows ? model.lm_head.rows(rows) : model.lm_head
    return head.forward(x)
}

function new_cache(model, max_len) {
    const n = num(max_len, model.settings.max_len)
    return {length: 0, layers: model.layers.map(l => (l.linear ? new ec.ml.DeltaState() : new ec.ml.KVCache({dim: 2, max_len: n})))}
}

// Attention of `q (b, h, t, d)` over `k`, `v` (all past and new keys), in chunks of queries for a long prefill: chunk
// `c`'s query `i` sees keys `j <= past + c + i`, and the mask's padding.
function attend(q, k, v, mask, past, chunk) {
    const F = ec.ml.F
    const t = q.shape[2]
    if (t <= chunk) return F.scaled_dot_product_attention(q, k, v, {attn_mask: mask, causal: past})
    const parts = []
    for (let c = 0; c < t; c += chunk) {
        const n = Math.min(chunk, t - c)
        parts.push(F.scaled_dot_product_attention(q.narrow(2, c, n), k, v, {attn_mask: mask, causal: past + c}))
    }
    return ec.ml.cat(parts, 2)
}

function layer_forward(model, layer, cache, h, cos, sin, mask, past) {
    const s = model.settings
    if (layer.linear) {
        if (mask) throw new Error("transformer.forward: a model with linear attention takes no padding")
        return layer.linear.forward(h, {state: cache})
    }
    if (layer.fused) {
        return layer.fused.forward(h, {cos, sin, layout: "pairs", cache, attn_mask: mask, chunk: s.attention_chunk})
    }
    const F = ec.ml.F
    const [b, t] = h.shape
    const heads = s.num_attention_heads
    const kv = s.num_key_value_heads
    const d = s.head_dim
    const x = layer.input_layernorm.forward(h)
    let q = layer.q_proj.forward(x)
    let open = null
    if (s.gated) {
        const both = q.view(b, t, heads, 2 * d)
        q = both.narrow(3, 0, d).contiguous()
        open = both.narrow(3, d, d).reshape(b, t, heads * d).sigmoid()
    }
    q = q.view(b, t, heads, d)
    let k = layer.k_proj.forward(x).view(b, t, kv, d)
    let v = layer.v_proj.forward(x).view(b, t, kv, d)
    if (layer.q_norm) {
        q = layer.q_norm.forward(q)
        k = layer.k_norm.forward(k)
    }
    q = F.rope(q.transpose(1, 2), cos, sin)
    k = F.rope(k.transpose(1, 2), cos, sin)
    v = v.transpose(1, 2)
    if (cache) [k, v] = cache.append(k, v)
    const o = attend(q, k, v, mask, past, s.attention_chunk)
    const joined = o.transpose(1, 2).reshape(b, t, heads * d)
    const a = h.add(layer.o_proj.forward(open ? joined.mul(open) : joined))
    const y = layer.post_attention_layernorm.forward(a)
    return a.add(layer.down_proj.forward(F.silu(layer.gate_proj.forward(y)).mul(layer.up_proj.forward(y))))
}

function forward(model, ids, opts) {
    const o = opts || {}
    const given_embeds = o.inputs_embeds || null
    const [b, t] = given_embeds ? given_embeds.shape : ids.shape
    const cache = o.cache || null
    const past = cache ? cache.length : 0
    const mask = o.attention_mask || null
    if (mask && mask.shape[1] !== past + t) {
        throw new Error(`transformer.forward: the mask covers ${mask.shape[1]} positions, not ${past} past and ${t} new`)
    }
    let positions = o.positions
    if (!positions) {
        positions = mask
            ? mask.float().cumsum(1).sub(1).clamp(0, null).narrow(1, past, t)
            : ec.ml
                  .arange(past, past + t, {dtype: "float32", device: model.inv_freq.device})
                  .unsqueeze(0)
                  .expand(b, t)
    }
    const angles = positions.float().unsqueeze(-1).mul(model.inv_freq)
    const cos = angles.cos()
    const sin = angles.sin()
    const attn_mask = mask ? mask.view(b, 1, 1, past + t) : null
    let h = given_embeds || model.embed.forward(ids)
    const wanted = o.hidden_layers || null
    if (wanted && !wanted.every(n => Number.isInteger(n) && n >= 0 && n <= model.layers.length)) {
        throw new Error(`transformer.forward: hidden_layers ${wanted} of a model of ${model.layers.length} layers`)
    }
    const count = wanted ? Math.max(0, ...wanted) : model.layers.length
    const states = new Map([[0, h]])
    for (let i = 0; i < count; i++) {
        const layer = model.layers[i]
        const next = ec.ml.scope(() => layer_forward(model, layer, cache ? cache.layers[i] : null, h, cos, sin, attn_mask, past))
        if (h !== given_embeds && !(wanted && wanted.includes(i))) h.dispose()
        h = next
        if (wanted && wanted.includes(i + 1)) states.set(i + 1, h)
    }
    if (cache) cache.length = past + t
    if (wanted) return {hidden_layers: wanted.map(n => states.get(n))}
    const out = {}
    const given = v => v !== undefined && v !== null
    if (given(o.hidden_at)) out.hidden_at = model.norm.forward(pick(h, o.hidden_at))
    if (given(o.logits_at)) {
        const at = o.logits_at === o.hidden_at ? out.hidden_at : model.norm.forward(pick(h, o.logits_at))
        out.logits = logits(model, at, o.vocab_rows)
    }
    if (o.hidden !== false) out.hidden = model.norm.forward(h)
    if (h !== given_embeds) h.dispose()
    return out
}

;({config, load, pad, last_index, pick, logits, new_cache, forward})
