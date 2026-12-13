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

// Qwen3-Embedding, mode `embed` (plans/archive/Machine-Learning.md §2.3, §2.5): `embed(model, texts, {kind})`, one unit
// vector per text, as sentence-transformers gives for this model (its modules.json: the transformer, last-token
// pooling, normalize).
//
// - A query is written `Instruct: {task}\nQuery:{text}` (the model card's `get_detailed_instruct`, and
//   sentence-transformers' "query" prompt); a document as it is. `task` is the setting, or the call's own `task`
//   option. A caller that puts its own prefixes on the texts (Semantic Find's `query-prefix`) sends them as documents.
// - Tokens: the model's tokenizer.json with its special tokens, whose post-processor ends every text with
//   `<|endoftext|>`; that last token is what is pooled. A text over `max_tokens` is cut before the end token, which is
//   kept, as transformers' truncation keeps the post-processor's tokens. A special token's text inside a text
//   (`<|endoftext|>` typed into a document) is encoded as ordinary text (`split_special_tokens`), so a text cannot end
//   itself early or forge the pooled token.
// - Texts are run in batches sorted by length, left padded (the model card's `padding_side='left'`), each batch at most
//   `batch_tokens` padded tokens, so the last position of every row is its end token.
// - Pooling: the final norm's output at that last token, L2 normalised. With `dims` below the hidden size (Matryoshka
//   truncation, which the model supports from 32 up), the vector is cut to `dims` before it is normalised.
//
// Settings (the catalog's `settings`): `task`, `max_tokens` (8192), `batch_tokens` (4096), `dims` (none: the hidden
// size), `dtype` (the weights' dtype for ec.ml.load; none: f32 on a CPU), `transformer` (overrides of config.json).

const T = ec.ml.require("lib/transformer.js")

const DEFAULT_TASK = "Given a web search query, retrieve relevant passages that answer the query"

function file(weights, name) {
    return weights.files[name] || name
}

// The ids of one text, at most `max` with the post-processor's end tokens kept.
function encode(model, text) {
    const full = model.tok.encode(text, {add_special_tokens: true, split_special_tokens: true})
    if (full.length <= model.max_tokens) return full
    const plain = model.tok.encode(text, {add_special_tokens: false, split_special_tokens: true})
    const end = full.subarray(plain.length)
    const out = new Int32Array(model.max_tokens)
    out.set(plain.subarray(0, model.max_tokens - end.length))
    out.set(end, model.max_tokens - end.length)
    return out
}

// One batch of id rows to their vectors, as Float32Arrays.
function run(model, rows) {
    return ec.ml.scope(() => {
        const batch = T.pad(rows, {pad_id: model.pad_id, side: "left"})
        const out = T.forward(model.tf, batch.ids, {attention_mask: batch.attention_mask, hidden: false, hidden_at: "last"})
        let pooled = out.hidden_at
        if (model.dims && model.dims < pooled.shape[1]) pooled = pooled.narrow(1, 0, model.dims)
        const unit = ec.ml.F.normalize(pooled, {p: 2, dim: -1})
        const flat = unit.contiguous().to_array()
        const d = unit.shape[1]
        return rows.map((_, i) => flat.slice(i * d, (i + 1) * d))
    })
}

// Whether the session's device compiles its kernels at run time (Burn's GPUs): then the load warms them.
function compiles() {
    const device = ec.ml.devices().find(d => d.default)
    return !!(device && device.compiles)
}

;({
    load(weights, conf) {
        const c = conf || {}
        const json = ec.ml.read_json(file(weights, "config.json"))
        const sd = ec.ml.load(file(weights, "model.safetensors"), c.dtype ? {dtype: c.dtype} : {})
        const tf = T.load(sd, T.config(json, c.transformer))
        const tok = ec.ml.tokenizer(file(weights, "tokenizer.json"))
        const pad_id = tok.token_to_id("<|endoftext|>")
        const model = {
            tf,
            tok,
            pad_id: pad_id === null ? 0 : pad_id,
            task: c.task || DEFAULT_TASK,
            max_tokens: c.max_tokens || 8192,
            batch_tokens: c.batch_tokens || 4096,
            dims: c.dims || null
        }
        // a padded batch of two, so the first call finds its kernels compiled
        if (compiles()) run(model, [encode(model, "warm"), encode(model, "the kernels, compiled at load")])
        return model
    },

    embed(model, texts, opts) {
        const o = opts || {}
        const task = o.task || model.task
        const query = o.kind === "query"
        const rows = texts.map(t => encode(model, query ? `Instruct: ${task}\nQuery:${t}` : t))
        // Longest first, so each batch pads to little; the vectors go back in the texts' order.
        const order = rows.map((_, i) => i).sort((a, b) => rows[b].length - rows[a].length)
        const out = new Array(texts.length)
        let at = 0
        while (at < order.length) {
            const width = rows[order[at]].length
            const n = Math.max(1, Math.min(order.length - at, Math.floor(model.batch_tokens / width)))
            const ids = order.slice(at, at + n)
            const vectors = run(
                model,
                ids.map(i => rows[i])
            )
            ids.forEach((i, j) => (out[i] = vectors[j]))
            at += n
        }
        return out
    }
})
