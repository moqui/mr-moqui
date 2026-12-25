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

// Mistral 5 Nano Preview. One active recurrent context. Vulkan can place routed experts on one or
// two GPUs. Other backends keep them on the CPU. The first shard carries the Tekken chat template.

;(() => {
const C = ec.ml.require("lib/chat_text.js")
const {pick} = C
const {keep, snapshot, resume} = ec.ml.require("lib/chat_cache.js")

function load(weights, conf) {
    const c = conf || {}
    const files = weights.files || {}
    const shard = n => files[Object.keys(files).find(name => name.endsWith("-0000" + n + "-of-00002.gguf"))]
    const names = Object.keys(files).filter(name => name.endsWith(".gguf"))
    const single = names.length === 1 && !/-\d{5}-of-00002\.gguf$/.test(names[0])
    const first = single ? files[names[0]] : shard(1)
    const second = single ? null : shard(2)
    if (!first || (!single && (names.length !== 2 || !second))) throw new Error("NemoChonk needs one GGUF or both shards")
    const q = new ec.ml.NemoChonk(first, second, c)
    const tok = q.tokenizer()
    const template = c.chat_template || q.meta("tokenizer.chat_template")
    if (!template) throw new Error("Missing NemoChonk chat template")
    const eos = q.meta("tokenizer.ggml.eos_token_id")
    return C.chat_model(tok, template, c, {
        q,
        format: "mistral",
        bos_token: tok.id_to_token(q.meta("tokenizer.ggml.bos_token_id")),
        eos_token: tok.id_to_token(eos),
        eos: new Set([eos]),
        think_open: tok.token_to_id("[THINK]"),
        think_close: tok.token_to_id("[/THINK]"),
        context: pick("max_tokens", {}, c, 65536),
        drafts: pick("mtp_drafts", {}, c, 0),
        chunk: pick("prefill_chunk", {}, c, 512),
        kept: new Map(),
        parked: 0,
        budget: Math.max(0, pick("parked_mb", {}, c, 2048)) * 1048576
    })
}

function held(m) {
    return Object.assign(m.q.held(), {parked: m.parked})
}

function info(m) {
    return {
        context: m.context,
        template: m.format,
        tool_format: m.format,
        architecture: "nemochonk",
        vocab: m.tok.vocab_size,
        plan: m.q.plan,
        drafts: m.drafts,
        caches: {parked: m.kept.size, bytes: m.parked, budget: m.budget}
    }
}

function generate(m, messages, opts, onToken) {
    const started = Date.now()
    const o = opts || {}
    const c = m.conf
    const tools = Array.isArray(o.tools) ? o.tools : []
    const effort = pick("reasoning_effort", o, c, "high")
    const level = effort === "none" || effort === "off" ? "low" : effort === "medium" ? "high" : effort
    const extra = {reasoning_effort: level, eos_token: m.eos_token}
    if (o.schema) extra.json_schema = C.neutral(m, o.schema)
    for (const message of messages) {
        if (Array.isArray(message.content) && message.content.some(p => p.type === "image" || p.type === "image_url" || p.type === "video"))
            throw new Error("NemoChonk takes text only")
    }
    const prompt = C.prompt_of(m, messages, tools, true, o.neutral_assistant === true, false, extra)
    const ids = Array.from(prompt.ids)
    const room = Math.min(pick("max_tokens", o, c.generate || {}, 1024), m.context - ids.length)
    if (room <= 0) {
        return {text: "", finish: ids.length >= m.context ? "context_overflow" : "length",
            usage: {input: ids.length, cached: 0, output: 0, reasoning: 0}}
    }
    const sampling = {
        temperature: pick("temperature", o, c, 1),
        top_k: pick("top_k", o, c, 0),
        top_p: pick("top_p", o, c, 1),
        min_p: pick("min_p", o, c, 0.005),
        presence_penalty: pick("presence_penalty", o, c, 0),
        repetition_penalty: pick("repetition_penalty", o, c, 1)
    }
    const seed = pick("seed", o, c, Math.floor(Math.random() * 4294967296))
    const sampler = new ec.ml.Sampler(seed)
    const r = C.reply(m, o, tools, ids, started, onToken)
    const key = typeof o.cache === "string" && o.cache && m.budget > 0 ? o.cache : null
    const reply = key && JSON.stringify(["reply", key])
    const base = key && JSON.stringify(["prompt", key])
    const shared = key && !o.cache_whole && typeof o.cache_prefix === "string" && o.cache_prefix
        ? JSON.stringify(["system", o.cache_prefix]) : null
    // The GGUF template writes the tools and model settings immediately before the first [INST].
    // Only share a system prefix. A history starting with earlier replies is private to its key.
    const first = messages.find(message => message.role !== "system")
    const opening = shared && !c.chat_template && first && first.role === "user"
        ? ids.indexOf(m.tok.token_to_id("[INST]")) : 0
    let ctx = resume(m, [reply, base, shared], ids, seed)
    const cached = ctx.position
    let prefill_ms
    let cancelled = false
    let reusable = true
    let proposed = 0
    let accepted = 0
    const drafts = Math.min(m.drafts, pick("mtp_drafts", o, c, 0))
    try {
        if (opening >= 1024 && cached === opening) snapshot(m, {ctx, ids}, shared)
        let anchor
        generate: while (r.generated.length < room) {
            const batch = ec.ml.scope(() => {
                if (ctx.position >= ids.length && !o.schema) {
                    const most = Math.min(drafts, room - r.generated.length - 1)
                    // a helper from before the count followed what is kept has no `drafts`
                    const count = ctx.drafts ? ctx.drafts(most) : most
                    const out = ctx.step(anchor, r.generated, Object.assign({drafts: count}, sampling))
                    proposed += count
                    accepted += out.length - 1
                    return out
                }
                // A schema constrains every token, so keep using the same sampler and masked logits.
                const at = ctx.position
                const end = opening >= 1024 && opening > at ? opening : ids.length
                const chunk = at < ids.length ? ids.slice(at, Math.min(at + m.chunk, end)) : [anchor]
                const logits = ctx.prefill(chunk, () => onToken())
                if (logits === null) {
                    cancelled = true
                    return null
                }
                if (ctx.position === opening && opening >= 1024) snapshot(m, {ctx, ids}, shared)
                if (ctx.position < ids.length) return null
                if (ctx.position === ids.length) {
                    snapshot(m, {ctx, ids}, base)
                    prefill_ms = Date.now() - started
                }
                return [sampler.sample(r.grammar ? r.grammar.mask(logits) : logits,
                    Object.assign({history: r.generated}, sampling))]
            })
            if (cancelled) break
            if (batch === null) continue
            for (let i = 0; i < batch.length; i++) {
                anchor = batch[i]
                if (!r.take(anchor)) {
                    // A stop inside a verified batch must not park unseen future tokens.
                    reusable = i + 1 === batch.length
                    break generate
                }
            }
        }
        const done = r.end()
        const elapsed = Date.now() - started
        prefill_ms = prefill_ms ?? elapsed
        const result = {
            text: done.text,
            finish: cancelled ? "stop" : done.finish,
            usage: {input: ids.length, cached, output: done.output, reasoning: done.reasoning},
            timings: {prefill_ms, decode_ms: elapsed - prefill_ms, first_token_ms: done.first_token_ms}
        }
        if (proposed) result.timings.mtp = {proposed, accepted}
        if (o.echo) result.prompt = {text: prompt.text, ids}
        if (!cancelled && reusable && reply && keep(m, reply, ctx, ids.concat(r.generated))) ctx = null
        return result
    } finally {
        if (ctx) ctx.dispose()
    }
}

return {load, info, held, generate, reset: m => m}
})()
