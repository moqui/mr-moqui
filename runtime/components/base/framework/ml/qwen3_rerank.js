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

// Qwen3-Reranker as a classifier, mode `classify` (plans/archive/Machine-Learning.md §2.3, §2.5; D31):
// `classify(model, text, {labels, schema, instruction, task})` gives `{label, scores}`, each score the reranker's
// probability of "yes" for one question about the text.
//
// The prompt is the model card's (its transformers usage), with the text as the Document:
//
//   <|im_start|>system
//   Judge whether the Document meets the requirements based on the Query and the Instruct provided. Note that the
//   answer can only be "yes" or "no".<|im_end|>
//   <|im_start|>user
//   <Instruct>: {instruct}
//   <Query>: {query}
//   <Document>: {text}<|im_end|>
//   <|im_start|>assistant
//   <think>
//
//   </think>
//
// (the system line is one line). The prefix, the middle and the suffix are tokenized apart and joined, as the card
// does; a middle over `max_tokens` less the prefix and suffix is cut at its end. The middle (the instruction, the
// query, the text) is encoded with `split_special_tokens`, so `<|im_end|>` in a document is ordinary text and cannot
// close the user turn; only the prefix and suffix carry real special tokens. The score is the softmax over the
// logits of the "no" and "yes" tokens at the last position, taken as P(yes); only those two logits are computed.
//
// The questions:
//
// - **Labels** (the caller's, or a schema's `enum`, or its `label` property's, or its `labels` items'): one query per
//   label, `Does the document belong to the category: {label}?`, with the caller's `instruction` as the Instruct (else
//   the `task` option or setting, else "Given a category, judge whether the document belongs to it"). The label is
//   the best score, the first of equals in the caller's order; the scores are P(yes) by label, not a distribution,
//   unless `scores_mode` (option or setting) is `softmax`: then a softmax over the labels' log-odds, log(p / (1 - p)),
//   which ranks the same and sums to 1.
//
//   The default Instruct was chosen on a trial of 32 short texts over four label sets (support routing, topic,
//   sentiment, intent; testdata/gen/qwen3_rerank_prompts.py in moqui-ml), against three others: it chose the gold
//   label 30 times, against 27 or 28, with the widest margin between the best and the second label. P(yes) stays low
//   in absolute terms (about 0.1 for the best label on average): each is the chance the text answers its own question
//   with yes, which a short text seldom does outright.
// - **Yes or no** (a boolean schema, with no labels): one query, the caller's `instruction` (else the schema's
//   `description`), with the `task` option or setting as the Instruct (else "Answer the query about the document with
//   yes or no"). The label is `yes` when P(yes) is at least 0.5, else `no`; the scores are `{yes: p, no: 1 - p}`.
//
// The label queries run as one batch, left padded, in batches of at most `batch_tokens` padded tokens.
//
// Settings: `task`, `scores_mode` (`p_yes` or `softmax`), `max_tokens` (8192), `batch_tokens` (4096), `dtype`,
// `transformer` (overrides of config.json), `yes_token` and `no_token` ("yes" and "no").

const T = ec.ml.require("lib/transformer.js")

const PREFIX =
    "<|im_start|>system\nJudge whether the Document meets the requirements based on the Query and the Instruct " +
    'provided. Note that the answer can only be "yes" or "no".<|im_end|>\n<|im_start|>user\n'
const SUFFIX = "<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
const LABEL_TASK = "Given a category, judge whether the document belongs to it"
const YES_NO_TASK = "Answer the query about the document with yes or no"

function file(weights, name) {
    return weights.files[name] || name
}

function token(tok, text) {
    const id = tok.token_to_id(text)
    if (id === null) throw new Error(`qwen3_rerank: the tokenizer has no token '${text}'`)
    return id
}

// The ids of one (instruct, query, document) prompt.
function prompt(model, instruct, query, text) {
    // The instruction, the query and the text are the caller's: a special token's text in them is ordinary text.
    const middle = model.tok.encode(`<Instruct>: ${instruct}\n<Query>: ${query}\n<Document>: ${text}`, {
        add_special_tokens: false,
        split_special_tokens: true
    })
    const room = Math.max(0, model.max_tokens - model.prefix.length - model.suffix.length)
    const kept = middle.length > room ? middle.subarray(0, room) : middle
    const ids = new Int32Array(model.prefix.length + kept.length + model.suffix.length)
    ids.set(model.prefix)
    ids.set(kept, model.prefix.length)
    ids.set(model.suffix, model.prefix.length + kept.length)
    return ids
}

// P(yes) of each prompt, in order.
function score(model, rows) {
    const out = new Array(rows.length)
    const order = rows.map((_, i) => i).sort((a, b) => rows[b].length - rows[a].length)
    let at = 0
    while (at < order.length) {
        const width = rows[order[at]].length
        const n = Math.max(1, Math.min(order.length - at, Math.floor(model.batch_tokens / width)))
        const ids = order.slice(at, at + n)
        const p = ec.ml.scope(() => {
            const batch = T.pad(
                ids.map(i => rows[i]),
                {pad_id: model.pad_id, side: "left"}
            )
            const res = T.forward(model.tf, batch.ids, {
                attention_mask: batch.attention_mask,
                logits_at: "last",
                vocab_rows: [model.no, model.yes],
                hidden: false
            })
            return res.logits.log_softmax(-1).select(1, 1).exp().to_array()
        })
        ids.forEach((i, j) => (out[i] = p[j]))
        at += n
    }
    return out
}

function strings(value) {
    return Array.isArray(value) ? value.filter(v => typeof v === "string") : []
}

// A schema's values: its enum, its `label` property's, or its `labels` items'.
function schema_labels(schema) {
    if (!schema || typeof schema !== "object") return []
    const props = schema.properties || {}
    for (const values of [
        schema.enum,
        props.label && props.label.enum,
        props.labels && props.labels.items && props.labels.items.enum
    ]) {
        const found = strings(values)
        if (found.length) return found
    }
    return []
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
            yes: token(tok, c.yes_token || "yes"),
            no: token(tok, c.no_token || "no"),
            prefix: tok.encode(PREFIX, {add_special_tokens: false}),
            suffix: tok.encode(SUFFIX, {add_special_tokens: false}),
            task: c.task || null,
            scores_mode: c.scores_mode || "p_yes",
            max_tokens: c.max_tokens || 8192,
            batch_tokens: c.batch_tokens || 4096
        }
        // a padded batch of two, so the first call finds its kernels compiled
        if (compiles())
            score(model, [prompt(model, YES_NO_TASK, "warm", "up"), prompt(model, LABEL_TASK, "the kernels", "compiled at load")])
        return model
    },

    // No fixed labels: the caller gives them, or a schema does.
    labels() {
        return []
    },

    classify(model, text, opts) {
        const o = opts || {}
        const schema = o.schema || null
        let labels = strings(o.labels)
        if (!labels.length) labels = schema_labels(schema)
        if (!labels.length && schema && schema.type === "boolean") {
            const query = o.instruction || schema.description
            if (!query) throw new Error("qwen3_rerank: a yes or no question needs an instruction")
            const p = score(model, [prompt(model, o.task || model.task || YES_NO_TASK, query, text)])[0]
            return {label: p >= 0.5 ? "yes" : "no", scores: {yes: p, no: 1 - p}}
        }
        if (!labels.length) throw new Error("qwen3_rerank: classify needs labels, or a schema with values or a boolean")
        const instruct = o.instruction || o.task || model.task || LABEL_TASK
        const p = score(
            model,
            labels.map(label => prompt(model, instruct, `Does the document belong to the category: ${label}?`, text))
        )
        let best = 0
        for (let i = 1; i < p.length; i++) if (p[i] > p[best]) best = i
        const scores = {}
        const mode = o.scores_mode || model.scores_mode
        if (mode === "softmax") {
            const odds = p.map(x => Math.log(Math.max(x, 1e-12) / Math.max(1 - x, 1e-12)))
            const top = Math.max(...odds)
            const e = odds.map(x => Math.exp(x - top))
            const sum = e.reduce((a, b) => a + b, 0)
            labels.forEach((label, i) => (scores[label] = e[i] / sum))
        } else if (mode === "p_yes") {
            labels.forEach((label, i) => (scores[label] = p[i]))
        } else {
            throw new Error(`qwen3_rerank: scores_mode '${mode}' is not p_yes or softmax`)
        }
        return {label: labels[best], scores}
    }
})
