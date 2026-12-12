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

// Qwen4 (Qwen4-35B-A3B), mode `chat` (plans/Qwen4-Local.md §5): the model runs whole in Rust (ec.ml.Qwen4), placed by
// its own plan over the session's GPU, a second GPU and the RAM; this script renders the prompt, keeps a
// conversation's context between turns and decodes, a step at a time, with the multi-token prediction block drafting.
// The contract is chat.js's (its header), with these differences:
//
// - **load(weights, conf)**: the weights are the body's GGUF (`-00001-of-00002.gguf`, or the `body` setting) and the
//   engram's (`-00002-of-00002.gguf`, or `engram`). The tokenizer and the chat template are the body's (`chat_template`
//   replaces it). The context is `max_tokens` (an admin's `contextLength`), 8192 when not set; the attention cache is
//   allocated for all of it at load, so the plan refuses a context that does not fit. The placement settings:
//   `kv_cache` (`auto`, `f32`, `f16`, `fp8`), `second_device` (`auto`: another CUDA GPU when the first lacks room;
//   `none`; `cuda:N`), `prefill_chunk`, `cpu_expert_layers`, `engram_cache_mb`, `reserve_mb`, `decode_threads`, and
//   `mtp_drafts` (tokens the block drafts a step, 2; 0 loads no block).
// - **Sampling.** `temperature`, `top_k`, `top_p`, `min_p`, `presence_penalty` and `repetition_penalty`, each a call
//   option or a setting; the defaults are the model card's: thinking 1.0, 20, 0.95, 0, 0, 1; without thinking 0.7,
//   20, 0.8, 0, 1.5, 1. With the block, the drafts are kept by speculative sampling, so the reply follows the main
//   model's distribution. While a tool call's or a schema's grammar holds the reply, a token at a time, no drafts.
// - **The cache between turns.** The model holds one conversation's context (the cache is allocated once, for the
//   whole context): the conversation's, `cache`, kept after the call, with a snapshot of it where the messages end
//   (before the generation prompt), where a next turn's prompt starts when the template renders the reply otherwise
//   (Qwen's drops the reasoning of earlier turns). A call of the same key goes on from the longer of the two that its
//   prompt starts with; a call of another key, or none, starts from the beginning and the kept one goes. The recurrent
//   layers' state cannot be cut back, so only a whole kept context or the snapshot is taken, never a part.
//
// The result has chat.js's fields, and `mtp`: `{steps, drafted, accepted}` of the block over the call.

;(() => {
const C = ec.ml.require("lib/chat_text.js")
const {given, pick} = C

// The prompt is run in pieces of this many tokens, so a session's interrupt lands between them.
const PREFILL_PIECE = 8192

function file_of(weights, setting, pattern, what) {
    const names = Object.keys(weights.files || {})
    const name = setting ? names.find(n => n === setting) : names.find(n => pattern.test(n))
    if (!name) throw new Error(`qwen4: no ${what} file among ${names.join(", ")}`)
    return weights.files[name]
}

function load(weights, conf) {
    const c = conf || {}
    const body = file_of(weights, c.body, /-00001-of-00002\.gguf$/, "body")
    const engram = file_of(weights, c.engram, /-00002-of-00002\.gguf$/, "engram")
    const context = pick("max_tokens", {}, c, 8192)
    const drafts = pick("mtp_drafts", {}, c, 2)
    const q = new ec.ml.Qwen4(body, engram, {
        device: c.device,
        second_device: c.second_device,
        context,
        kv_cache: c.kv_cache,
        mtp: drafts > 0,
        prefill_chunk: c.prefill_chunk,
        cpu_expert_layers: c.cpu_expert_layers,
        engram_cache_mb: c.engram_cache_mb,
        reserve_mb: c.reserve_mb,
        decode_threads: c.decode_threads
    })
    const tok = q.tokenizer()
    const template = c.chat_template || q.meta("tokenizer.chat_template") || null
    if (!template) throw new Error("qwen4: the model has no chat template (give the chat_template setting)")
    const eos = new Set(C.ids_of(q.meta("tokenizer.ggml.eos_token_id")))
    for (const text of C.END_TOKENS) {
        const id = tok.token_to_id(text)
        if (id !== null) eos.add(id)
    }
    return C.chat_model(tok, template, c, {
        q,
        // every conversation is a snapshot of this one: the caches allocated once
        root: q.context(),
        eos,
        context,
        drafts,
        architecture: "qwen4",
        kept: null
    })
}

function info(model) {
    return {
        context: model.context,
        template: model.format || "plain",
        tool_format: model.format,
        architecture: model.architecture,
        vocab: model.tok.vocab_size,
        plan: model.q.plan,
        caches: {conversations: model.kept ? 1 : 0, bytes: 0, budget: 0}
    }
}

// The context to go on from for `key`'s prompt `ids`: the kept conversation's (the whole of it, or its snapshot where
// its messages end) when the prompt starts with it and goes past it, else a fresh one; `common` its tokens.
function take_context(model, key, ids) {
    const kept = key && model.kept && model.kept.key === key ? model.kept : null
    let best = null
    for (const ctx of kept ? [kept.live, kept.base] : []) {
        if (!ctx) continue
        const tokens = ctx.tokens
        if (tokens.length >= ids.length || C.common_prefix(tokens, ids) < tokens.length) continue
        if (!best || tokens.length > best.tokens.length) best = {ctx, tokens}
    }
    if (!best) {
        // going on from the beginning writes over the kept conversation's caches
        model.kept = null
        return {ctx: model.root.snapshot(), common: 0, base: null}
    }
    const ctx = best.ctx
    let common = best.tokens.length
    if (ctx.pending !== null) {
        if (ctx.pending === ids[common] && common + 1 < ids.length) common++
        else ctx.drop_pending()
    }
    // the snapshot stays good when the whole conversation goes on (it is a prefix of it); not the other way
    const base = ctx === kept.live ? kept.base : null
    model.kept = null
    return {ctx, common, base}
}

function prefill(ctx, ids) {
    for (let at = 0; at < ids.length; at += PREFILL_PIECE) ctx.prefill(ids.slice(at, at + PREFILL_PIECE))
}

function generate(model, messages, opts, onToken) {
    const o = opts || {}
    const c = model.conf
    const started = Date.now()
    const tools = Array.isArray(o.tools) ? o.tools : []
    const thinking = pick("enable_thinking", o, c, false)
    const prompt = C.prompt_of(model, messages || [], tools, thinking, o.neutral_assistant === true, true)
    const ids = Array.from(prompt.ids)
    const max_new = pick("max_tokens", o, c.generate || {}, 1024)
    const card = thinking
        ? {temperature: 1, top_p: 0.95, presence_penalty: 0}
        : {temperature: 0.7, top_p: 0.8, presence_penalty: 1.5}
    const sampling = {
        temperature: pick("temperature", o, c, card.temperature),
        top_k: pick("top_k", o, c, 20),
        top_p: pick("top_p", o, c, card.top_p),
        min_p: pick("min_p", o, c, 0),
        presence_penalty: pick("presence_penalty", o, c, card.presence_penalty),
        repetition_penalty: pick("repetition_penalty", o, c, 1)
    }
    const drafts = model.q.mtp ? pick("mtp_drafts", o, c, model.drafts) : 0
    const given_seed = pick("seed", o, c, null)
    const seed = given(given_seed) ? given_seed : Math.floor(Math.random() * 4294967296)
    const key = typeof o.cache === "string" && o.cache ? o.cache : null
    const result = (text, finish, cached, output, reasoning, t, mtp) => {
        const out = {text, finish, usage: {input: ids.length, cached, output, reasoning}, timings: t || {}}
        if (mtp) out.mtp = mtp
        if (o.echo) out.prompt = {text: prompt.text, ids}
        return out
    }
    if (ids.length >= model.context) return result("", "context_overflow", 0, 0, 0)
    const room = Math.min(max_new, model.context - ids.length)

    const taken = take_context(model, key, ids)
    const ctx = taken.ctx
    const common = taken.common
    let base = taken.base
    ctx.reseed(seed)
    const before = ctx.stats
    // the messages' end, for the next turn, where this prompt passes it
    if (key && prompt.base > common && prompt.base < ids.length) {
        prefill(ctx, ids.slice(common, prompt.base))
        base = ctx.snapshot()
        prefill(ctx, ids.slice(prompt.base))
    } else prefill(ctx, ids.slice(common))
    const prefill_ms = Date.now() - started

    const r = C.reply(model, o, tools, ids, started, onToken)
    let sampler = null
    let produced = 0
    decode: while (produced < room) {
        let out
        if (r.grammar) {
            // a token at a time, chosen under the grammar's mask
            if (!sampler) sampler = new ec.ml.Sampler(seed)
            const id = ec.ml.scope(() => {
                const logits = ctx.logits()
                return sampler.sample(r.grammar.mask(logits), Object.assign({history: r.generated}, sampling))
            })
            ctx.accept(id)
            out = [id]
        } else {
            out = ctx.step(Object.assign({drafts: Math.max(0, Math.min(drafts, room - produced - 1))}, sampling))
        }
        for (const id of out) {
            produced++
            if (!r.take(id) || produced >= room) break decode
        }
    }
    const done = r.end()
    if (key) model.kept = {key, live: ctx, base}
    const after = ctx.stats
    const decode_ms = Date.now() - started - prefill_ms
    return result(
        done.text,
        done.finish,
        common,
        done.output,
        done.reasoning,
        {prefill_ms, decode_ms, first_token_ms: done.first_token_ms},
        drafts > 0
            ? {
                  steps: after.steps - before.steps,
                  drafted: after.drafted - before.drafted,
                  accepted: after.accepted - before.accepted
              }
            : null
    )
}

// The next caller gets the model with the conversation it keeps.
function reset(model) {
    return model
}

return {load, info, generate, reset}
})()
