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

// Muse Glimmer 1.5, mode chat. Each call owns a context and a pending token. A step feeds a piece of a
// prompt or verifies up to a block of drafts. The caller can stop between pieces and at every output token.

;(() => {
const C = ec.ml.require("lib/chat_text.js")
const {pick} = C
const V = ec.ml.require("lib/glimmer_vision.js")

function load(weights, conf) {
    const c = conf || {}
    const files = weights.files || {}
    const file = prefix => files[Object.keys(files).find(name => name.startsWith(prefix) && name.endsWith(".gguf"))]
    const body = file("Muse-Glimmer-")
    if (!body) throw new Error("Missing Muse Glimmer target GGUF")
    const drafts = pick("drafts", {}, c, 15)
    if (!Number.isInteger(drafts) || drafts < 0 || drafts > 15) throw new Error("Expected 0 to 15 DFlash-2 proposals")
    const draft = drafts ? file("dflash-") : undefined
    const vision = c.vision === false ? undefined : file("mmproj-")
    const q = new ec.ml.Glimmer(body, Object.assign({}, c, {draft, vision}))
    const tok = q.tokenizer()
    const template = c.chat_template || q.meta("tokenizer.chat_template")
    if (!template) throw new Error("Missing Muse Glimmer chat template")
    return C.chat_model(tok, template, c, {
        q,
        format: "atem",
        media: V.media,
        bos_token: tok.id_to_token(q.meta("tokenizer.ggml.bos_token_id")),
        eos: new Set(C.ids_of(q.meta("tokenizer.ggml.eos_token_id"))),
        contexts: q.contexts,
        context: pick("max_tokens", {}, c, 8192),
        chunk: pick("prefill_chunk", {}, c, 512),
        drafts: draft ? drafts : 0,
        kept: new Map(),
        parked: 0,
        budget: Math.max(0, pick("parked_mb", {}, c, 8192)) * 1048576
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
        architecture: "muse-glimmer",
        vocab: m.tok.vocab_size,
        plan: m.q.plan,
        drafts: m.drafts,
        vision: m.q.vision ? "Glimmer" : null,
        caches: {parked: m.kept.size, bytes: m.parked, budget: m.budget}
    }
}

// A different message can begin at any point in a previous window. Only an exact continuation
// can reuse it, since the keys for a shorter prefix may already have dropped out.
function take(m, key) {
    const old = m.kept.get(key)
    if (old) {
        m.parked -= old.bytes
        m.kept.delete(key)
    }
    return old
}

// All three kinds of parked state count against one LRU budget. The only cross-conversation key
// is the explicitly authorized scope for shared instructions and tool descriptions.
function keep(m, key, ctx, ids) {
    try {
        const bytes = ctx.park()
        if (bytes <= m.budget) {
            const old = take(m, key)
            if (old) old.ctx.dispose()
            while (m.parked + bytes > m.budget) take(m, m.kept.keys().next().value).ctx.dispose()
            m.kept.set(key, {ctx, ids: ids.slice(0, ctx.position), bytes})
            m.parked += bytes
            return true
        }
    } catch (e) {
        ec.logger.error("Glimmer could not park a conversation: " + e)
    }
    return false
}

function snapshot(m, j, key) {
    if (!key || !j.ctx.snapshot) return
    try {
        const copy = j.ctx.snapshot()
        if (!keep(m, key, copy, j.ids)) copy.dispose()
    } catch (e) {
        ec.logger.error("Glimmer could not save a prompt: " + e)
    }
}

function start(m, messages, opts, onToken) {
    const started = Date.now()
    const o = opts || {}
    const c = m.conf
    const tools = Array.isArray(o.tools) ? o.tools : []
    const effort = pick("reasoning_effort", o, c, "low")
    const level = effort === "none" || effort === "off" ? "low" : effort === "max" ? "xhigh" : effort
    const drafts = pick("drafts", o, {}, m.drafts)
    if (!Number.isInteger(drafts) || drafts < 0 || drafts > 15) throw new Error("Expected 0 to 15 DFlash-2 proposals")
    const prompt = V.prompt(m, messages, o, tools, level)
    const ids = Array.from(prompt.ids)
    const room = Math.min(pick("max_tokens", o, c.generate || {}, 1024), m.context - ids.length)
    if (room <= 0) {
        return {done: {text: "", finish: ids.length >= m.context ? "context_overflow" : "length",
            usage: {input: ids.length, cached: 0, output: 0, reasoning: 0}}}
    }
    const sampling = {
        temperature: pick("temperature", o, c, 1),
        top_k: pick("top_k", o, c, 64),
        top_p: pick("top_p", o, c, 1),
        min_p: pick("min_p", o, c, 0),
        presence_penalty: pick("presence_penalty", o, c, 0),
        repetition_penalty: pick("repetition_penalty", o, c, 1)
    }
    const seed = pick("seed", o, c, Math.floor(Math.random() * 4294967296))
    const sampler = new ec.ml.Sampler(seed)
    const r = C.reply(m, o, tools, ids, started, onToken)
    const key = typeof o.cache === "string" && o.cache && m.budget > 0 && !prompt.images.length ? o.cache : null
    const reply = key && JSON.stringify(["reply", key])
    const base = key && JSON.stringify(["prompt", key])
    const shared = key && !o.cache_whole && typeof o.cache_prefix === "string" && o.cache_prefix
        ? JSON.stringify(["system", o.cache_prefix]) : null
    let ctx = null
    for (const handle of [reply, base, shared]) {
        if (!handle) continue
        const old = m.kept.get(handle)
        if (!old || old.ids.length >= ids.length || C.common_prefix(old.ids, ids) !== old.ids.length) continue
        take(m, handle)
        try {
            old.ctx.resume(seed)
            ctx = old.ctx
            break
        } catch (e) {
            old.ctx.dispose()
            ec.logger.error("Glimmer could not restore a conversation: " + e)
        }
    }
    if (!ctx) ctx = m.q.context(seed)
    const opening = shared && ctx.snapshot
        ? C.opening(m, ids, messages, tools, true, o.neutral_assistant === true, {reasoning_effort: level})
        : 0
    const stop = opening >= 1024 && opening < ids.length ? opening : 0
    const job = {ctx, ids}
    if (stop && ctx.position === stop) snapshot(m, job, shared)
    return {
        ids, ctx, room, started, onToken, r, key: reply, base, shared, stop, sampling, sampler, images: prompt.images, cached: ctx.position,
        echo: o.echo && {text: prompt.text, ids},
        drafts: o.schema ? 0 : Math.min(m.drafts, drafts),
        stats: {steps: 0, drafted: 0, accepted: 0}
    }
}

function finish(m, j, interrupted) {
    const done = j.r.end()
    const elapsed = Date.now() - j.started
    const prefill_ms = j.prefill_ms ?? elapsed
    const result = {
        text: done.text,
        finish: interrupted ? "stop" : done.finish,
        usage: {input: j.ids.length, cached: j.cached, output: done.output, reasoning: done.reasoning},
        timings: {prefill_ms, decode_ms: elapsed - prefill_ms, first_token_ms: done.first_token_ms}
    }
    if (j.echo) result.prompt = j.echo
    if (j.drafts) result.mtp = j.stats
    // A stop midway through a verified block leaves extra tokens in the context. Never store those.
    const all = j.ids.concat(j.r.generated)
    if (!interrupted && j.key && j.ctx.position <= all.length && keep(m, j.key, j.ctx, all)) j.ctx = null
    if (j.ctx) j.ctx.dispose()
    return result
}

function advance(m, j, verified) {
    if (j.done) return j.done
    const {ctx, r} = j
    const at = ctx.position
    const prefill = at < j.ids.length
    let tokens
    if (prefill || !j.drafts) {
        const image = prefill && j.images.find(i => i.start + i.embeds.shape[0] > at)
        const inside = image && at >= image.start
        const end = image ? (inside ? image.start + image.embeds.shape[0] : image.start)
            : j.stop > at ? j.stop : j.ids.length
        // A multi-context scheduler yields to the other jobs after each chunk. Keep vision
        // embeddings and the shared-prefix boundary on their own side of every handoff.
        let logits
        if (prefill && !inside && m.contexts === 1 && m.q.pipeline && ctx.prefill && end - at >= m.chunk) {
            logits = ctx.prefill(j.ids.slice(at, Math.min(end, at + 8 * m.chunk)), () => j.onToken())
            if (logits === null) return finish(m, j, true)
        } else {
            if (prefill && j.onToken() === false) return finish(m, j, true)
            const chunk = prefill ? j.ids.slice(at, Math.min(at + m.chunk, end)) : [j.anchor]
            logits = inside ? ctx.forward(chunk, image.embeds, at - image.start, chunk.length) : ctx.forward(chunk)
        }
        if (j.stop && ctx.position === j.stop) snapshot(m, j, j.shared)
        if (ctx.position < j.ids.length) return null
        if (prefill) {
            // Tools can be serialized differently on the next turn. Preserve the prompt before any
            // reasoning or tool arguments roll its last keys out of the local layers.
            snapshot(m, j, j.base)
            j.prefill_ms = Date.now() - j.started
        }
        tokens = [j.sampler.sample(r.grammar ? r.grammar.mask(logits) : logits,
            Object.assign({history: r.generated}, j.sampling))]
    } else {
        const drafts = Math.min(j.drafts, j.room - r.generated.length - 1)
        tokens = verified || ctx.step(j.anchor, Object.assign({drafts}, j.sampling), r.generated)
        j.stats.steps++
        j.stats.drafted += drafts
        j.stats.accepted += tokens.length - 1
    }
    for (const id of tokens) {
        j.anchor = id
        if (!r.take(id) || r.generated.length >= j.room) return finish(m, j)
    }
    return null
}

function step(m, jobs) {
    // Only decode jobs enter the shared verifier. Prompts and schema-constrained jobs advance under
    // their own grammar and never expose keys to a different sequence.
    const batch = jobs.filter(j => !j.done && j.drafts && j.ctx.position >= j.ids.length)
    const verified = new Map()
    if (batch.length > 1 && m.q.step) {
        try {
            const options = batch.map(j =>
                Object.assign({drafts: Math.min(j.drafts, j.room - j.r.generated.length - 1)}, j.sampling))
            const rows = m.q.step(batch.map(j => j.ctx), batch.map(j => j.anchor), options, batch.map(j => j.r.generated))
            batch.forEach((j, i) => verified.set(j, rows[i]))
        } catch (e) {
            for (const j of batch) {
                j.ctx.dispose()
                j.done = {error: String((e && e.message) || e)}
            }
        }
    }
    return jobs.map(j => {
        try {
            return ec.ml.scope(() => advance(m, j, verified.get(j)))
        } catch (e) {
            if (j.ctx) j.ctx.dispose()
            return {error: String((e && e.message) || e)}
        }
    })
}

function generate(m, messages, opts, onToken) {
    const job = start(m, messages, opts, onToken)
    for (;;) {
        const [result] = step(m, [job])
        if (result && result.error) throw new Error(result.error)
        if (result) return result
    }
}

return {load, info, held, generate, start, step, reset: m => m}
})()
