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

// Qwen4 (Qwen4-35B-A3B), mode `chat` (plans/archive/Qwen4-Local.md §5): the model runs whole in Rust (ec.ml.Qwen4), placed by
// its own plan over the session's GPU, a second GPU and the RAM; this script renders the prompt, keeps a
// conversation's context between turns and decodes, a step at a time, with the multi-token prediction block drafting.
// The contract is chat.js's (its header), with these differences:
//
// - **load(weights, conf)**: the weights are the body's GGUF (`-00001-of-00002.gguf`, or the `body` setting) and the
//   engram's (`-00002-of-00002.gguf`, or `engram`), or the one GGUF of a Qwen3.5 MoE (`qwen35moe`: MiniCPM-o 5.5's language
//   model), which has neither an engram nor a block that drafts. The tokenizer and the chat template are the body's (`chat_template`
//   replaces it). The context is `max_tokens` (an admin's `contextLength`), 8192 when not set; the attention cache is
//   allocated for all of it at load, so the plan refuses a context that does not fit. The placement settings:
//   `kv_cache` (`auto`, `f32`, `f16`, `fp8`), `second_device` (`auto` for another CUDA or discrete Vulkan GPU,
//   `none`, `cuda:N` or `vulkan:N`), `prefill_chunk`, `cpu_expert_layers`, `engram_cache_mb`, `reserve_mb`, `reserve_others_mb`
//   (what contexts the plan chooses leave on each GPU for the other models, 8192), `decode_threads`,
//   `mtp_drafts` (the most tokens the block drafts a step, 3, as many as pay by what the model kept of the reply's drafts
//   so far; 0 loads no block), and `contexts` (conversations held on the
//   device at once, each with its caches for the whole context; when not set, as many as the plan finds room for
//   beside the weights, 1 to 8). The model says them as `contexts`, the sessions the engine shares it among.
// - **Room for other models.** `held(model)` says what the model holds now: `mapped_bytes`, its body's mapped pages (the
//   experts in RAM; on Metal all), what it holds on each GPU and could free there, and how many layers' experts are in RAM
//   for want of room with its tokens a second then and before. The engine counts it, and calls
//   `make_room(model, device, bytes)` to have experts go to RAM until another model has so much of a GPU, and
//   `move_back(model, device, keep)` to have a layer's come back, where the GPU has the room. A job says `prompting` while
//   its prompt runs, which the engine then holds back for a speech call on the same GPU. Whether it does, the
//   `make_room` setting says (`unload`, `step-aside`, `stay`; docs/ai/Built-In-Models.md).
// - **Thinking.** `reasoning_effort` (`off`, `low`, `high`, `xhigh`: the template's; the conf's levels send it) says how
//   much it thinks, `off` not at all; without it `enable_thinking` (false) says whether, at the template's `high`.
// - **Sampling.** `temperature`, `top_k`, `top_p`, `min_p`, `presence_penalty` and `repetition_penalty`, each a call
//   option or a setting; the defaults are the model card's: thinking 1.0, 20, 0.95, 0, 0, 1; without thinking 0.7,
//   20, 0.8, 0, 1.5, 1. With the block, the drafts are kept by speculative sampling, so the reply follows the main
//   model's distribution. While a tool call's or a schema's grammar holds the reply, a token a step, chosen
//   under its mask, the model run with the other calls' tokens; the thought before a schema's drafts up to its end.
// - **The cache between turns.** A call's conversation (its key, `cache`) is kept after it: the whole of it, with a
//   snapshot where the messages end (before the generation prompt), where a next turn's prompt starts when the template
//   renders the reply otherwise (Qwen's drops the reasoning of earlier turns). A call of the same key goes on from the
//   longer of the two that its prompt starts with. The recurrent layers' state cannot be cut back, so only a whole kept
//   context or the snapshot is taken, never a part.
// - **A shared opening.** Conversations of one agent and user start with the same tools and system message, or much of
//   it (Assist's are about 5,200 tokens, the first 4,700 the same: its skill catalog goes by the first question). A call
//   with `cache` and `cache_prefix` (who may share, a text: the facade sends the user) that starts a conversation has
//   the context parked where its system messages end, and where they part from a kept opening (so the second conversation
//   to part there keeps what they share); the next conversation of the same `cache_prefix` whose prompt starts with
//   exactly a kept one's tokens resumes the longest such and runs the rest alone; its `cached` counts them. One is kept
//   only for 1,024 tokens or more past what the call resumed. The `prefixes` setting (8; 0 for none) bounds how many
//   are kept, in `parked_mb` with the parked conversations. Without `cache_prefix`, or with `cache_whole` (the
//   gateway's callers), nothing of another conversation is used, so no caller learns from `cached` or the time what
//   another's prompt was.
// - **Images.** With the vision tower among the files (`mmproj-*.gguf`, optional; the `vision` setting false leaves it
//   out) the model sees: a message's content may be a list of parts, `{type: "text", text}` and `{type: "image", image}`,
//   where `image` is the place of its file in `options.images` (each a `Uint8Array`: PNG, JPEG, GIF or WebP), or a
//   `Qwen4Image` (`ec.ml.Qwen4`). `info`'s `vision` says where the tower is (docs/ai/Built-In-Models.md). Each image takes
//   its tokens in the prompt (`usage.input` counts them) and its place among them. Two images of a size have the same tokens, so what
//   a kept conversation or opening shares with a prompt is asked of its context (`common`), which knows its images by
//   their hashes: never found by the tokens alone, and never a part of an image. A call stopped inside an image keeps
//   nothing of that prompt.
// - **Calls stepped together.** The catalog's `batches` setting has the engine share the loaded model among up to
//   `contexts` sessions, their calls run by `start(model, messages, opts, onToken)` (the prompt rendered and queued on
//   the call's context, a job given back) and `step(model, jobs)` (a step of every running call: those held to a
//   grammar, a response schema's, a token each, the others together through `ec.ml.Qwen4`'s `step`, the model run once
//   over all of their tokens; each finished call's result, `null` for the others). A call's prompt runs a piece a step
//   in that same call (`prefill_chunk` less the others' rows), so a long prompt does not hold up the others' tokens; a
//   call stopped in its prompt ends at the next step, its conversation kept as far as it ran. `generate` is the two for
//   one call. A call runs on a context of its own: one running is not parked for another.
// - **Several conversations.** `contexts` conversations stay on the device (each context's caches are allocated at
//   load); a call for another takes the place of the one used longest ago, which is parked in RAM (its states, and its
//   caches as far as it goes) and resumed into a free place when its key comes again. `parked_mb` (the engine gives
//   a catalog model the server's `ml@parked-mb`, 8192, unless its entry sets one) bounds the RAM the parked ones
//   take; past it the one used longest ago goes (its next call starts from the beginning). 0 parks none, and no
//   opening.
//
// The result has chat.js's fields, and `mtp`: `{steps, drafted, accepted}` of the block over the call; its timings
// add `park_ms` and `resume_ms` where it parked another conversation or resumed its own (or an opening), and `prefix_ms`
// where it parked its opening for others.

;(() => {
const C = ec.ml.require("lib/chat_text.js")
const {given, pick} = C

// The fewest tokens an opening kept for other conversations saves them, past a shorter one kept: each takes about 66 MB
// of recurrent state whatever its length.
const PREFIX_FROM = 1024

// The most conversations kept of a namespace that several share (a caller who names none).
const MOST_IN_SPACE = 8

// The vision tower's file.
const MMPROJ = /(^|\/)mmproj[^/]*\.gguf$/

// The template's tokens for images and video, which an assistant's own text has no part in.
const MEDIA = ["<|vision_start|>", "<|vision_end|>", "<|image_pad|>", "<|video_pad|>"]

function file_of(weights, setting, pattern, what) {
    const names = Object.keys(weights.files || {})
    const name = setting ? names.find(n => n === setting) : names.find(n => pattern.test(n))
    if (!name) throw new Error(`qwen4: no ${what} file among ${names.join(", ")}`)
    return weights.files[name]
}

// `senses`: what makes prompt of pictures and sounds for a model that has no tower of the engine's (`ml/minicpm_o.js`):
//   token               the text of the token that stands for an embedding
//   ready(tok)          told the tokenizer, before anything else
//   silent              the texts of the tokens a reply may have that are no part of its text
//   parts(messages)     the parts there are to read, in order
//   read(part, files)   one of them read: `{spans, run(ms), ...}`, each span `{tokens, layout, hash, rows}`, its `rows`
//                       there once `run` says it is done
//   mark(messages), expand(text, read)   the messages with a mark for each part, and the rendered text with what they are
//   place(ids, read)    where the spans are in the prompt's tokens, `[{start, span, read}]`
//   seconds(tokens)     about how long a span of so many takes to encode where that is on a CPU, or null
//   vision, bytes, device   where they are in words, and what they hold on the GPU
function load(weights, conf, senses) {
    const c = conf || {}
    const names = Object.keys(weights.files || {}).filter(n => n.endsWith(".gguf") && !MMPROJ.test(n))
    // Qwen3.5's MoE is one file, with no engram
    const one = names.length === 1 && !c.body && !c.engram
    const body = one ? weights.files[names[0]] : file_of(weights, c.body, /-00001-of-00002\.gguf$/, "body")
    const engram = one ? null : file_of(weights, c.engram, /-00002-of-00002\.gguf$/, "engram")
    const context = pick("max_tokens", {}, c, 8192)
    const drafts = pick("mtp_drafts", {}, c, 3)
    const asked = pick("contexts", {}, c, null)
    const mmproj = c.vision === false ? undefined : Object.keys(weights.files || {}).find(n => MMPROJ.test(n))
    const q = new ec.ml.Qwen4(body, engram, {
        device: c.device,
        vision: mmproj && weights.files[mmproj],
        second_device: c.second_device,
        context,
        contexts: given(asked) ? Math.max(1, Math.floor(asked)) : undefined,
        contexts_least: c.contexts_least,
        kv_cache: c.kv_cache,
        mtp: drafts > 0,
        drafts,
        prefill_chunk: c.prefill_chunk,
        cpu_expert_layers: c.cpu_expert_layers,
        engram_cache_mb: c.engram_cache_mb,
        reserve_mb: c.reserve_mb,
        reserve_others_mb: c.reserve_others_mb,
        decode_threads: c.decode_threads,
        image_token: senses ? senses.token : undefined
    })
    const tok = q.tokenizer()
    const template = c.chat_template || q.meta("tokenizer.chat_template") || null
    if (!template) throw new Error("qwen4: the model has no chat template (give the chat_template setting)")
    const eos = new Set(C.ids_of(q.meta("tokenizer.ggml.eos_token_id")))
    for (const text of C.END_TOKENS) {
        const id = tok.token_to_id(text)
        if (id !== null) eos.add(id)
    }
    if (senses) senses.ready(tok)
    const slots = []
    // every conversation is a snapshot of a slot's context, or resumed into its caches: the caches allocated once, for
    // as many contexts as the plan made room for
    for (let i = 0; i < q.contexts; i++) slots.push({root: q.context(), key: null, running: false})
    return C.chat_model(tok, template, c, {
        q,
        slots,
        // the sessions the engine lets share the model: a place each (its plan's number when the settings set none)
        contexts: slots.length,
        eos,
        media: MEDIA,
        senses: senses || null,
        silent: new Set(((senses && senses.silent) || []).map(text => tok.token_to_id(text)).filter(given)),
        // a `Qwen4Image` of an image's file; null for a model with no vision tower
        encode: q.vision ? bytes => q.encode(bytes) : null,
        context,
        drafts,
        architecture: "qwen4",
        // key -> {key, live, base, slot, parked, used}: on the device in `slot` (live, base), or parked
        // ({live, base, bytes})
        conversations: new Map(),
        // the openings kept for other conversations: {scope, length, parked, bytes, used}
        prefixes: [],
        // what tells the conversations of a namespace apart
        serial: 0,
        most_prefixes: Math.max(0, Math.floor(pick("prefixes", {}, c, 8))),
        // what the parked conversations and the openings take
        parked_bytes: 0,
        parked_budget: Math.max(0, pick("parked_mb", {}, c, 8192)) * 1048576,
        // the tokens a second of the last reply with as few layers in RAM as ever, and with how many now
        rates: {least: null, before: null, now: null}
    })
}

// What the model holds now (the header).
function held(model) {
    // a helper of before this has no `held`
    if (!model.q.held) return {}
    const out = model.q.held()
    out.parked = model.parked_bytes
    const s = model.senses
    const gpu = s && s.bytes ? out.gpus.find(g => g.device === s.device) : null
    if (gpu) gpu.bytes += s.bytes
    const r = model.rates
    if (r.now !== null && r.least !== null && out.aside.layers > r.least) {
        out.aside.rate = r.now
        out.aside.rate_before = r.before
    }
    return out
}

function make_room(model, device, bytes) {
    model.rates.now = null
    return model.q.make_room(device, bytes)
}

function move_back(model, device, keep) {
    const moved = model.q.move_back(device, keep)
    if (moved) model.rates.now = null
    return moved
}

// Notes a finished reply's speed: one that ran alone, of enough tokens to tell.
function rate(model, j, output, decode_ms) {
    if (!model.q.held || j.together || output < 32 || decode_ms <= 0) return
    const layers = model.q.held().aside.layers
    const r = model.rates
    r.now = Math.round((output * 1000) / decode_ms)
    if (r.least === null || layers <= r.least) {
        r.least = layers
        r.before = r.now
    }
}

function info(model) {
    return {
        context: model.context,
        template: model.format || "plain",
        tool_format: model.format,
        architecture: model.architecture,
        vocab: model.tok.vocab_size,
        plan: model.q.plan,
        vision: (model.senses ? model.senses.vision : model.q.vision) || null,
        caches: {
            conversations: model.conversations.size,
            resident: model.slots.filter(slot => slot.key !== null).length,
            running: model.slots.filter(slot => slot.running).length,
            parked: Array.from(model.conversations.values()).filter(conv => conv.parked).length,
            prefixes: model.prefixes.length,
            bytes: model.parked_bytes,
            budget: model.parked_budget
        }
    }
}

// A context that is done with lets its memory go now: the collector does not see that it holds 66 MB of a GPU, so left to
// it they add up until the GPU is full. (A helper of before protocol 5 has no `dispose`.)
function free(ctx) {
    if (ctx && ctx.dispose) ctx.dispose()
}

// A conversation taken out of the kept ones: its place on the device freed, its parked copy's bytes no longer counted.
function drop(model, conv) {
    model.conversations.delete(conv.key)
    if (conv.parked) model.parked_bytes -= conv.parked.bytes
    else if (conv.slot >= 0 && model.slots[conv.slot].key === conv.key) model.slots[conv.slot].key = null
}

// A conversation forgotten: taken out, and what it holds on the device let go.
function forget(model, conv) {
    drop(model, conv)
    free(conv.live)
    free(conv.base)
}

// The tokens the context `ctx`, or a parked one, shares with the prompt `ids` with `images`. A helper of before protocol 5
// has no images, so there the tokens alone say it.
function common(ctx, ids, images) {
    return ctx.common ? ctx.common(ids, images) : C.common_prefix(ctx.tokens, ids)
}

// The resident conversation `conv` parked in RAM, its place freed; dropped when the budget has no room or the copy
// fails (logged), and the parked used longest ago dropped until the rest fit.
function park(model, conv, t) {
    drop(model, conv)
    if (model.parked_budget <= 0) {
        free(conv.live)
        free(conv.base)
        return
    }
    const started = Date.now()
    let live, base
    try {
        live = conv.live.park()
        base = conv.base ? conv.base.park(live) : null
    } catch (e) {
        ec.logger.error(`qwen4: parking conversation ${conv.key} failed, so it goes (its next call starts over): ${e}`)
        return
    } finally {
        free(conv.live)
        free(conv.base)
    }
    t.park_ms = (t.park_ms || 0) + Date.now() - started
    ec.logger.debug(`qwen4: parked a conversation of ${ran(live)} tokens in ${Date.now() - started} ms`)
    const shared = base && base.shares_caches(live)
    const bytes = live.bytes + live.cache_bytes + (base ? base.bytes + (shared ? 0 : base.cache_bytes) : 0)
    conv.slot = -1
    conv.live = null
    conv.base = null
    conv.parked = {live, base, bytes}
    model.conversations.set(conv.key, conv)
    model.parked_bytes += bytes
    trim(model)
}

// The parked conversations and openings used longest ago dropped until the rest fit the budget.
function trim(model) {
    if (model.parked_bytes <= model.parked_budget) return
    const parked = Array.from(model.conversations.values())
        .filter(c => c.parked)
        .concat(model.prefixes)
        .sort((a, b) => a.used - b.used)
    for (const old of parked) {
        if (model.parked_bytes <= model.parked_budget) break
        if (old.scope !== undefined) drop_prefix(model, old)
        else drop(model, old)
    }
}

function drop_prefix(model, prefix) {
    const at = model.prefixes.indexOf(prefix)
    if (at < 0) return
    model.prefixes.splice(at, 1)
    model.parked_bytes -= prefix.bytes
}

// What an image is refused with, which the caller's 400 says.
function refused(why) {
    return new Error(`image refused: ${why}`)
}

// The image parts of `messages`, in order. The messages may be a caller's JSON, so nothing is an image by its shape: a
// part is a `Qwen4Image` (`is_image`), or names one of the request's files by its place.
function image_parts(model, messages) {
    if (model.senses) return model.senses.parts(messages)
    const parts = []
    for (const m of messages) {
        if (!m || !Array.isArray(m.content)) continue
        for (const part of m.content) if (part && part.type === "image") parts.push(part)
    }
    if (!parts.length) return parts
    if (!model.q.is_image) throw refused("the model helper is of an older build that takes no images")
    if (!model.encode && parts.some(part => !model.q.is_image(part.image)))
        throw refused("the model was loaded with no vision tower")
    return parts
}

// The image of a part: itself, or its file's among `files` named by the tower.
function image_of(model, part, files) {
    if (model.senses) return model.senses.read(part, files)
    if (model.q.is_image(part.image)) return part.image
    const bytes = Number.isInteger(part.image) && Array.isArray(files) ? files[part.image] : null
    if (!bytes) throw refused(`the request has no image ${part.image}`)
    try {
        return model.encode(bytes)
    } catch (e) {
        const said = String((e && e.message) || e)
        throw said.includes("image refused: ")
            ? refused(`image ${part.image + 1}: ${said.slice(said.indexOf("image refused: ") + 15)}`)
            : e
    }
}

// The messages with each image part left bare for the template.
function bare_images(messages) {
    return messages.map(m => {
        if (!m || !Array.isArray(m.content) || !m.content.some(part => part && part.type === "image")) return m
        const content = m.content.map(part => (part && part.type === "image" ? {type: "image"} : part))
        return Object.assign({}, m, {content})
    })
}

// A rendered prompt's `ids`, each image token among them as many times as its image has tokens: `{ids, images, at}`,
// `images` where each is (`[{start, image}]`) and `at(i)` the place of what was at `i`.
function place_images(model, ids, images) {
    if (model.senses) {
        // already as many tokens as they have; an image of the engine's for each span, given its rows once encoded
        const spans = model.senses.place(ids, images).map(({start, span, read}) => ({
            start,
            image: model.q.image(null, Object.assign({hash: span.hash}, span.layout)),
            span,
            read
        }))
        // what one part of a message has (a video's frames and sounds) is encoded as one, and filled in at its end
        const sources = new Map()
        for (const {read} of spans) {
            if (sources.has(read)) continue
            const own = spans.filter(s => s.read === read)
            const source = {done: false}
            source.run = ms => {
                if (!source.done && read.run(ms)) {
                    for (const {image, span} of own) image.fill(span.rows)
                    source.done = true
                }
                return source.done
            }
            sources.set(read, source)
        }
        return {ids, images: spans.map(({start, image, read}) => ({start, image, source: sources.get(read)})), at: i => i}
    }
    const token = given(model.q.image_token) ? model.q.image_token : null
    const from = []
    for (let i = ids.indexOf(token); token !== null && i >= 0; i = ids.indexOf(token, i + 1)) from.push(i)
    if (from.length !== images.length)
        throw new Error(`qwen4: the prompt has ${from.length} image tokens for ${images.length} images`)
    if (!images.length) return {ids, images, at: i => i}
    const out = []
    const spans = []
    let done = 0
    from.forEach((i, n) => {
        for (; done < i; done++) out.push(ids[done])
        spans.push({start: out.length, image: images[n]})
        for (let k = 0; k < images[n].tokens; k++) out.push(token)
        done = i + 1
    })
    for (; done < ids.length; done++) out.push(ids[done])
    const at = i => from.reduce((to, was, n) => (was < i ? to + images[n].tokens - 1 : to), i)
    return {ids: out, images: spans, at}
}

// The tokens a context, or a parked one, has run.
function ran(ctx) {
    return ctx.length - (ctx.pending === null ? 0 : 1)
}

// The longest kept opening of `scope` that the prompt `ids` with `images` starts with and goes past, or null.
function find_prefix(model, scope, ids, images) {
    let best = null
    for (const p of scope ? model.prefixes : []) {
        if (p.scope !== scope || p.length >= ids.length || (best && p.length <= best.length)) continue
        if (common(p.parked, ids, images) === p.length) best = p
    }
    return best
}

// The most tokens the prompt `ids` with `images` starts with that a kept opening of `scope` starts with too.
function shared_with(model, scope, ids, images) {
    return model.prefixes.reduce((n, p) => (p.scope === scope ? Math.max(n, common(p.parked, ids, images)) : n), 0)
}

// `ctx`, which has run an opening and nothing more, parked for `scope`'s other conversations. A failure is logged: the
// call goes on without.
function keep_prefix(model, scope, ctx, t) {
    const started = Date.now()
    let parked
    try {
        parked = ctx.park()
    } catch (e) {
        ec.logger.error(`qwen4: parking a conversation's opening failed, so others run it themselves: ${e}`)
        return
    }
    const prefix = {scope, length: ran(ctx), parked, bytes: parked.bytes + parked.cache_bytes, used: Date.now()}
    model.prefixes.push(prefix)
    model.parked_bytes += prefix.bytes
    while (model.prefixes.length > model.most_prefixes)
        drop_prefix(model, model.prefixes.reduce((a, b) => (b.used < a.used ? b : a)))
    trim(model)
    t.prefix_ms = (t.prefix_ms || 0) + Date.now() - started
}

// A place on the device: a free one, else the one whose conversation was used longest ago, that conversation parked
// (never one running a call).
function free_slot(model, t) {
    const free = model.slots.findIndex(slot => slot.key === null && !slot.running)
    if (free >= 0) return free
    let oldest = null
    for (const slot of model.slots) {
        if (slot.running || slot.key === null) continue
        const conv = model.conversations.get(slot.key)
        if (!oldest || conv.used < oldest.used) oldest = conv
    }
    if (!oldest) throw new Error(`qwen4: every one of the ${model.slots.length} contexts is running a call`)
    const at = oldest.slot
    park(model, oldest, t)
    return at
}

// The conversations a call may go on from: the one its key names; or, of a namespace that several conversations share
// (`cache_whole`, a caller who names none), each of those.
function kept_of(model, job) {
    if (job.space === null) return job.key && model.conversations.has(job.key) ? [model.conversations.get(job.key)] : []
    return Array.from(model.conversations.values()).filter(conv => conv.space === job.space)
}

// The context to go on from for the prompt `ids` with `images` of `job`, and its place on the device: a kept
// conversation's (the whole of it, or its snapshot where its messages end, resumed when parked) when the prompt starts
// with it and goes past it, else a `fresh` one, from an opening `scope`'s conversations share where one is kept;
// `common` its tokens. The conversation is taken out of the kept ones (the call keeps it again).
function take_context(model, job, scope, ids, images, t) {
    let best = null
    const kept = kept_of(model, job)
    for (const conv of kept) {
        const own = conv.parked ? conv.parked : conv
        for (const ctx of [own.live, own.base]) {
            if (!ctx) continue
            const length = ran(ctx)
            if (length >= ids.length || common(ctx, ids, images) < length) continue
            if (!best || length > best.length) best = {conv, ctx, length}
        }
    }
    if (!best) {
        // the one this key names starts over; those of a namespace are others' conversations
        if (job.space === null) for (const conv of kept) forget(model, conv)
        const prefix = find_prefix(model, scope, ids, images)
        if (prefix) prefix.used = Date.now()
        const slot = free_slot(model, t)
        const root = model.slots[slot].root
        if (prefix) {
            const started = Date.now()
            try {
                const ctx = prefix.parked.resume(root)
                t.resume_ms = Date.now() - started
                return {ctx, common: prefix.length, base: null, slot, fresh: true}
            } catch (e) {
                ec.logger.error(`qwen4: a kept opening was not resumed, so it goes and the prompt runs whole: ${e}`)
                drop_prefix(model, prefix)
            }
        }
        return {ctx: root.snapshot(), common: 0, base: null, slot, fresh: true}
    }
    const conv = best.conv
    let ctx = best.ctx
    let slot = conv.slot
    // the snapshot stays good when the whole conversation goes on on the device (it is a prefix of it)
    const base = !conv.parked && ctx === conv.live ? conv.base : null
    drop(model, conv)
    if (conv.parked) {
        slot = free_slot(model, t)
        const started = Date.now()
        ctx = ctx.resume(model.slots[slot].root)
        t.resume_ms = Date.now() - started
        ec.logger.debug(`qwen4: resumed a conversation of ${ran(ctx)} tokens in ${t.resume_ms} ms`)
    } else if (ctx === conv.base) {
        free(conv.live)
    }
    let shared = best.length
    if (ctx.pending !== null) {
        // an image token the model wrote itself is no image, whatever the prompt has there
        const goes_on = ctx.pending === ids[shared] && ctx.pending !== model.q.image_token
        if (goes_on && shared + 1 < ids.length) shared++
        else ctx.drop_pending()
    }
    return {ctx, common: shared, base, slot}
}

// The longest a turn of image work holds the other calls' tokens up, in ms (a part of the tower runs whole, so on a CPU a
// turn may be a second or so).
const TURN = 100

// A call started (the batching contract's `start`): a prompt of text rendered and queued on a context of its own; `step`
// runs it a piece at a time, then decodes, with the others running. A call with images only notes them here: its steps
// read them, then encode them, a turn at a time between the others' tokens (`see`).
function start(model, messages, opts, onToken) {
    const o = opts || {}
    const all = messages || []
    const parts = image_parts(model, all)
    const job = {
        o,
        messages: all,
        onToken,
        started: Date.now(),
        // in its prompt
        prompting: true,
        // the image parts not read yet, with those that are; the images the next piece waits for, encoded one by one
        unread: parts,
        read: [],
        unseen: [],
        next: null,
        // the turns of image work it had
        turns: 0,
        ctx: null,
        base: null,
        images: null,
        slot: -1,
        marks: [],
        done: null
    }
    return parts.length ? job : lay_out(model, job)
}

// The call's prompt, its images read: rendered, a context taken for it and its first piece queued. The job; one that is
// done already where the prompt is past the context.
function lay_out(model, job) {
    const {o, onToken, started} = job
    const c = model.conf
    const tools = Array.isArray(o.tools) ? o.tools : []
    // the template's reasoning effort (off, low, high, xhigh), which says whether it thinks; else enable_thinking
    const effort = pick("reasoning_effort", o, c, null)
    const thinking = given(effort) ? effort !== "off" : pick("enable_thinking", o, c, false)
    const extra = given(effort) ? {reasoning_effort: effort} : {}
    const senses = model.senses && job.read.length ? model.senses : null
    const marked = senses ? senses.mark(job.messages) : null
    const messages = marked ? marked.messages : bare_images(job.messages)
    const read = job.read
    const expand = marked ? text => senses.expand(text, marked, read) : undefined
    const prompt = C.prompt_of(model, messages, tools, thinking, o.neutral_assistant === true, true, extra, expand)
    // past the context before an image is placed (a text past the template's limit has none of their tokens)
    const over = prompt.ids.length >= model.context
    const {ids, images, at: placed} = over
        ? {ids: Array.from(prompt.ids), images: [], at: i => i}
        : place_images(model, Array.from(prompt.ids), job.read)
    job.messages = null
    job.read = null
    // all of it now: a piece queued later runs beside other calls
    if (!over && model.slots[0].root.check) model.slots[0].root.check(ids, images)
    const base = placed(prompt.base)
    const max_new = pick("max_tokens", o, c.generate || {}, 1024)
    const card = thinking
        ? {temperature: 1, top_p: 0.95, presence_penalty: 0}
        : {temperature: 0.7, top_p: 0.8, presence_penalty: 1.5}
    job.sampling = {
        temperature: pick("temperature", o, c, card.temperature),
        top_k: pick("top_k", o, c, 20),
        top_p: pick("top_p", o, c, card.top_p),
        min_p: pick("min_p", o, c, 0),
        presence_penalty: pick("presence_penalty", o, c, card.presence_penalty),
        repetition_penalty: pick("repetition_penalty", o, c, 1)
    }
    job.drafts = model.q.mtp ? pick("mtp_drafts", o, c, model.drafts) : 0
    const given_seed = pick("seed", o, c, null)
    const seed = given(given_seed) ? given_seed : Math.floor(Math.random() * 4294967296)
    job.seed = seed
    const key = typeof o.cache === "string" && o.cache ? o.cache : null
    // a namespace of several conversations (a caller who names none): each is kept by itself
    job.space = key && o.cache_whole === true ? key : null
    job.key = job.space === null ? key : `${key}\n${++model.serial}`
    const shares = key && model.most_prefixes > 0 && model.parked_budget > 0 && o.cache_whole !== true
    const scope = shares && typeof o.cache_prefix === "string" && o.cache_prefix ? o.cache_prefix : null
    const moves = {}
    job.scope = scope
    job.moves = moves
    job.result = (text, finish, cached, output, reasoning, t, mtp) => {
        const out = {
            text,
            finish,
            usage: {input: ids.length, cached, output, reasoning},
            timings: Object.assign({}, t || {}, moves)
        }
        if (mtp) out.mtp = mtp
        if (o.echo) out.prompt = {text: prompt.text, ids}
        return out
    }
    if (ids.length >= model.context) {
        job.done = job.result("", "context_overflow", 0, 0, 0)
        return job
    }
    job.room = Math.min(max_new, model.context - ids.length)
    job.produced = 0
    job.sampler = null
    job.prefill_ms = 0

    const taken = take_context(model, job, scope, ids, images, moves)
    model.slots[taken.slot].running = true
    job.slot = taken.slot
    job.ctx = taken.ctx
    job.common = taken.common
    job.base = taken.base
    // the prompt queued a segment at a time, each `marks` entry where one ends (an opening kept for others there, or the
    // messages' end, a snapshot taken for the next turn)
    job.ids = Uint32Array.from(ids)
    job.images = images
    try {
        in_time(model, job)
        const ctx = job.ctx
        ctx.reseed(seed)
        job.before = ctx.stats
        let at = job.common
        // where the system messages part from another conversation's, and their end, for the ones that start with them
        if (scope && taken.fresh) {
            const neutral = o.neutral_assistant === true
            const end = placed(C.opening(model, prompt.ids, messages, tools, thinking, neutral, extra))
            for (const stop of [Math.min(end, shared_with(model, scope, ids, images)), end]) {
                if (stop < at + PREFIX_FROM || stop >= ids.length) continue
                job.marks.push({end: stop, opening: true})
                at = stop
            }
        }
        // the messages' end, for the next turn, where this prompt passes it
        if (key && base > at && base < ids.length) job.marks.push({end: base, base: true})
        feed(job, job.common, job.marks.length ? job.marks[0].end : ids.length)
        job.r = C.reply(model, o, tools, ids, started, onToken)
    } catch (e) {
        model.slots[job.slot].running = false
        release(job)
        throw e
    }
    return job
}

// Refuses a call whose images the tower, on a CPU, would not be done with in the time the call has (`time_ms`): told now,
// not when that time has passed. One image is always tried, and its time is what the next are told by.
function in_time(model, job) {
    if (!model.q.vision_seconds || !given(job.o.time_ms)) return
    const ahead = job.images.filter(i => i.start >= job.common)
    if (ahead.length < 2) return
    const seconds = model.senses ? model.senses.seconds : n => model.q.vision_seconds(n)
    const takes = ahead.reduce((sum, i) => sum + (seconds(i.image.tokens) || 0), 0)
    const left = (job.o.time_ms - (Date.now() - job.started)) / 1000
    if (takes > Math.max(0, left))
        throw refused(
            `${ahead.length} images take about ${Math.ceil(takes)} s here, where the vision tower runs on the CPU, and the ` +
                `call has ${Math.max(0, Math.floor(left))} s left: send fewer or smaller ones`
        )
}

// The prompt's tokens from `from` to `to`, with the images among them, queued on the call's context: now, or once those
// images are encoded.
function feed(job, from, to) {
    const images = job.images
        .filter(i => i.start >= from && i.start < to)
        .map(i => ({start: i.start - from, image: i.image, source: i.source || i.image}))
    job.next = {from, to, images}
    job.unseen = Array.from(new Set(images.map(i => i.source))).filter(source => source.run && !source.done)
    if (!job.unseen.length) queue(job)
}

function queue(job) {
    const {from, to, images} = job.next
    job.next = null
    job.ctx.queue(job.ids.slice(from, to), images)
}

// A turn of one call's image work: an image read, or a part of one encoded; what is due after the last. The call that
// had the fewest turns goes first, so the images of several take turns too.
function see(model, jobs) {
    let job = null
    for (const j of jobs) if (!j.done && (j.unread.length || j.unseen.length) && (!job || j.turns < job.turns)) job = j
    if (!job) return
    job.turns++
    try {
        if (job.unread.length) {
            job.read.push(image_of(model, job.unread[0], job.o.images))
            job.unread.shift()
            if (!job.unread.length) lay_out(model, job)
        } else {
            if (job.unseen[0].run(TURN)) job.unseen.shift()
            if (!job.unseen.length) queue(job)
        }
    } catch (e) {
        fail(model, job, e)
    }
}

// A step of each running call (the batching contract's `step`, over `start`'s jobs): those held to a grammar a token
// each, chosen under its mask; the others together, the model run once over all of their tokens (`ec.ml.Qwen4`'s
// `step`). Each finished call's result, `null` for one that goes on.
function step(model, jobs) {
    try {
        return stepped(model, jobs)
    } catch (e) {
        // the engine fails every running call with it: their places go free, their conversations with them
        for (const j of jobs) {
            if (!j.done && j.slot >= 0) model.slots[j.slot].running = false
            release(j)
        }
        throw e
    }
}

// Whether a call is taken a token at a time: a grammar holds its reply, so its mask chooses each one.
const one_by_one = j => !!j.r.grammar

// What a call takes of the model's step: a token's logits alone where a mask chooses, else its drafts; those of a thought
// before a schema's reply end with the thought, as what comes after is the mask's to choose (a helper from before that takes
// neither, so there a masked call is no part of the step and such a thought has no drafts).
function take_of(model, j) {
    if (!j.prompting && one_by_one(j)) return {logits: true}
    const waits = !!j.r && j.r.schema_waits
    const ends = model.q.takes_logits && given(model.think_close)
    return Object.assign({drafts: waits && !ends ? 0 : drafts_of(j)}, j.sampling, waits && ends ? {until: model.think_close} : {})
}

// The drafts of a call's next step: as many as pay, within the setting and the room left (a helper from before the count
// followed them has no `drafts`: the setting itself).
function drafts_of(j) {
    const most = Math.max(0, Math.min(j.drafts, j.room - j.produced - 1))
    return j.ctx.drafts ? j.ctx.drafts(most) : most
}

function stepped(model, jobs) {
    if (jobs.length > 1) for (const j of jobs) j.together = true
    const outs = new Map()
    for (const j of jobs) {
        if (j.done || !j.prompting) continue
        // a call stopped in its prompt ends here (asked without a token, as nothing has come out)
        if (j.onToken() === false) {
            if (j.ctx) j.ctx.drop_queued()
            finish(model, j, "stop")
        } else if (j.ctx && !j.next && j.ctx.queued === 0 && j.marks.length) {
            // a mark reached: the opening kept for the others of its scope, or the messages' end kept for the next turn;
            // then the prompt's next segment
            const mark = j.marks.shift()
            try {
                if (mark.opening) keep_prefix(model, j.scope, j.ctx, j.moves)
                if (mark.base) {
                    free(j.base)
                    j.base = j.ctx.snapshot()
                }
                feed(j, mark.end, j.marks.length ? j.marks[0].end : j.ids.length)
            } catch (e) {
                fail(model, j, e)
            }
        }
    }
    see(model, jobs)
    // the calls in their prompts go with the free ones: the model's step runs a piece of theirs with the others' tokens
    const alone = j => one_by_one(j) && !model.q.takes_logits
    const free_ones = jobs.filter(j => !j.done && j.ctx && !j.next && (j.prompting || !alone(j)))
    if (free_ones.length) {
        const got = model.q.step(
            free_ones.map(j => j.ctx),
            free_ones.map(j => take_of(model, j))
        )
        free_ones.forEach((j, i) => outs.set(j, got[i]))
    }
    for (const j of jobs) {
        if (j.done || j.prompting || !one_by_one(j)) continue
        if (!j.sampler) j.sampler = new ec.ml.Sampler(j.seed)
        const id = ec.ml.scope(() => {
            const logits = j.ctx.logits()
            return j.sampler.sample(j.r.grammar.mask(logits), Object.assign({history: j.r.generated}, j.sampling))
        })
        j.ctx.accept(id)
        outs.set(j, [id])
    }
    return jobs.map(j => {
        if (j.done) return j.done
        if (j.prompting) {
            if (j.ctx && !j.next && j.ctx.queued === 0 && !j.marks.length) {
                j.prompting = false
                // their embeddings ran with it
                j.images = null
                // the prompt's end once the device has run it (a GPU's ops return before they run)
                ec.ml.synchronize()
                j.prefill_ms = Date.now() - j.started
            }
            return null
        }
        for (const id of outs.get(j)) {
            j.produced++
            if (!j.r.take(id) || j.produced >= j.room) return finish(model, j)
        }
        if (j.produced >= j.room) return finish(model, j)
        return null
    })
}

// A finished call's result (`stopped` in its prompt, its finish that); its conversation kept, its context's place
// free for another call.
function finish(model, j, stopped) {
    if (!j.ctx) {
        // stopped while its images were read: nothing ran
        const usage = {input: 0, cached: 0, output: 0, reasoning: 0}
        j.done = {text: "", finish: stopped, usage, timings: {prefill_ms: Date.now() - j.started, decode_ms: 0}}
        release(j)
        return j.done
    }
    const done = j.r.end()
    if (stopped) {
        done.finish = stopped
        j.prefill_ms = Date.now() - j.started
    }
    const slot = model.slots[j.slot]
    slot.running = false
    const after = j.ctx.stats
    // stopped inside an image, nothing goes on from the context: what is kept is the snapshot before this prompt, if any
    const live = j.ctx.inside_image ? j.base : j.ctx
    if (j.key && live) {
        // another call of this conversation may have ended meanwhile: the last one to end is the one kept
        const other = model.conversations.get(j.key)
        if (other) forget(model, other)
        const base = live === j.base ? null : j.base
        const conv = {key: j.key, space: j.space, live, base, slot: j.slot, parked: null, used: Date.now()}
        model.conversations.set(j.key, conv)
        slot.key = j.key
        if (live === j.ctx) j.ctx = null
        j.base = null
        few(model, j.space)
    }
    const decode_ms = Date.now() - j.started - j.prefill_ms
    rate(model, j, done.output, decode_ms)
    j.done = j.result(
        done.text,
        done.finish,
        j.common,
        done.output,
        done.reasoning,
        {prefill_ms: j.prefill_ms, decode_ms, first_token_ms: done.first_token_ms},
        j.drafts > 0
            ? {
                  steps: after.steps - j.before.steps,
                  drafted: after.drafted - j.before.drafted,
                  accepted: after.accepted - j.before.accepted
              }
            : null
    )
    release(j)
    return j.done
}

// The conversations kept in the namespace `space` held to `MOST_IN_SPACE`, the one used longest ago forgotten.
function few(model, space) {
    if (space === null) return
    const kept = Array.from(model.conversations.values()).filter(conv => conv.space === space)
    if (kept.length > MOST_IN_SPACE) forget(model, kept.reduce((a, b) => (b.used < a.used ? b : a)))
}

// What a call that is over held, let go: the contexts that no conversation keeps.
function release(j) {
    free(j.ctx)
    free(j.base)
    j.ctx = null
    j.base = null
    j.images = null
    j.messages = null
    j.read = null
    j.unread = []
    j.unseen = []
    j.next = null
}

// A call that failed by itself: its place free, its conversation forgotten (its context holds a part of the prompt),
// its result the error, so the others go on.
function fail(model, j, e) {
    if (j.slot >= 0) model.slots[j.slot].running = false
    release(j)
    // a helper of before protocol 5 takes no such result
    if (!model.q.is_image) throw e
    j.done = {error: String((e && e.message) || e)}
}

// One call alone: started, then stepped to its end.
function generate(model, messages, opts, onToken) {
    const job = start(model, messages, opts, onToken)
    for (;;) {
        const [result] = step(model, [job])
        if (result && result.error) throw new Error(result.error)
        if (result) return result
    }
}

// A context for a use of its own (a live conversation), as a call takes one: empty, its place no other's until `back()`. One
// is kept for the calls, where the model has more than one.
function lend(model) {
    const lending = model.lent || 0
    if (model.slots.length > 1 && lending + 1 >= model.slots.length)
        throw new Error(`request refused: the model holds ${lending} other conversation${lending === 1 ? "" : "s"}, as many as it can beside its chats`)
    const slot = model.slots[free_slot(model, {})]
    slot.running = true
    const ctx = slot.root.snapshot()
    model.lent = lending + 1
    let lent = true
    const back = () => {
        if (!lent) return
        lent = false
        model.lent--
        free(ctx)
        slot.running = false
    }
    return {ctx, back}
}

// The next caller gets the model with the conversations it keeps.
function reset(model) {
    return model
}

return {load, info, generate, start, step, reset, held, make_room, move_back, lend}
})()
