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

// A chat model, mode `chat` (plans/archive/Machine-Learning.md §2.11, D41): a decoder-only model on lib/transformer.js
// (Qwen3, Qwen2, Llama and the Llama-like), from a published GGUF as it is, or from safetensors with `config.json`,
// `tokenizer.json` and a chat template.
//
// - **load(weights, conf)**: the weights are the model's `.gguf` (its settings from the metadata, `sd.config()`; its
//   tokenizer and chat template from the file), else its safetensors with `config.json`, the tokenizer of its
//   directory and the template of `tokenizer_config.json` or `chat_template.jinja`. `conf.chat_template` replaces the
//   file's. The end tokens are the config's EOS, `generation_config.json`'s and the template family's own
//   (`<|im_end|>`, `<|eot_id|>`, `<|eom_id|>`, `<|endoftext|>`, `<|end|>` where the vocabulary has them).
// - **info(model)**: `{context, template, tool_format, architecture, vocab, caches: {conversations, bytes, budget}}`:
//   the context is the `max_tokens` setting (an admin's `contextLength`), else 8192, held to the file's context
//   length; `caches` the conversations' kept caches and the bytes they hold.
// - **generate(model, messages, opts, onToken)**: `messages` are Hugging Face's (`role`, `content`, an assistant's
//   `tool_calls` with object `arguments`, a tool result's `tool_call_id`), rendered by the template with `tools`
//   (Chat Completions' list), `add_generation_prompt` and `enable_thinking`. Each new piece of text goes to `onToken`
//   as it is decoded (whole characters; held back while it could be the start of a stop string); `false` from it
//   stops. The options (each also a setting): `max_tokens` (new tokens, default 1024), `temperature`, `top_k`,
//   `top_p`, `repetition_penalty`, `seed`, `stop` (strings), `enable_thinking`, `schema` (a JSON schema the whole
//   reply is held to, after the thought where the prompt opens one), `grammar` (`false` leaves tool calls unconstrained), `cache` (the conversation's key), `echo`
//   (the result's `prompt` is `{text, ids}`, the prompt as rendered and encoded).
//   It answers `{text, finish, usage: {input, cached, output, reasoning}, timings: {prefill_ms, decode_ms,
//   first_token_ms}}`, `finish` `stop`, `length` or `context_overflow` (a prompt that leaves no room); `reasoning` is
//   the reply's tokens from `<think>` to `</think>` (where the vocabulary has them).
// - **Tool calls.** The template family decides the format (`tool_format`): Hermes' and Qwen's `<tool_call>` (when
//   the template writes it) and Llama 3's JSON reply (`<|python_tag|>` or `{"name": ..., "parameters": ...}`). When the
//   model opens a call, a grammar (ec.ml.Grammar) holds what follows to `{"name": <a tool's name>, "arguments" (or
//   "parameters"): <that tool's parameters>}` until the call's JSON is complete, so the arguments parse. A template
//   that writes Qwen's XML in the tags (`<function=name><parameter=p>value</parameter></function>`, `qwen_xml`:
//   Qwen3-Coder's, Qwen4's) is held to no grammar: the model writes the format it was trained on. The text, tags
//   included, streams as it is; the local protocol reads the calls out of it (crates/moqui-llm).
// - **The cache between turns.** With `cache`, the conversation's key/value cache is kept in the session after the
//   call, with the tokens it holds; the next call of that key computes only the tokens past the longest common prefix
//   (a turn's new messages), appending in place over the rest (Qwen3's template renders an earlier reply without the
//   generation prompt's empty think block, so a turn usually recomputes the last reply). The caches are counted in
//   the bytes of their buffers, the running conversation's included: together at most `cache_bytes` (by default the
//   model's working memory, `weights.working_bytes`, less 256 MiB for the rest, and never less than one context),
//   the least recently used dropped first, before a turn makes room for its own and after it; at most
//   `max_conversations` of them (8), each dropped once idle for `cache_idle_minutes` (120). They go with the session
//   (`ml@idle-unload-minutes`); `reset` keeps them. With `cache_whole` (the gateway's, for callers outside), `cache`
//   names a caller's namespace of several kept caches, and one is taken only by a prompt that starts with all of its
//   messages as the template renders them (without the generation prompt): then the generation prompt's tokens are
//   reused too, and its reply's only when the whole reply follows. A prompt that shares only part of another
//   conversation (the same system message and first question, then a guess at what came next) reuses nothing of it,
//   so `cached_tokens` and the time to the first token tell a caller nothing it did not send itself.
// - **Untrusted text.** An added token's text in a message (`<|im_end|>`, or Qwen's `<tool_response>` and `<think>`,
//   which are added tokens matched anywhere in the text) would otherwise be read as the token: in user, system and
//   tool messages, in the tools' names, descriptions and schemas and in an assistant's tool call arguments, each has
//   a zero-width non-joiner put after its first character, so it is ordinary text. So has an assistant's own text, but
//   for the marks of the model's calls and thought (Llama 3's `<|python_tag|>` is part of a call sent back as written):
//   they stay unless the message has `tool_calls` or `neutral_assistant` true, or the option `neutral_assistant` is true
//   (the LLM gateway's, whose callers write the assistant messages too).
//
// The script is one function's scope: a library's functions share the runtime's global scope (JS-ML, Libraries).

;(() => {
const T = ec.ml.require("lib/transformer.js")
const C = ec.ml.require("lib/chat_text.js")
const {given, pick, common_prefix} = C

// The weight file(s) of the model: its GGUF, else its safetensors (an index when sharded).
function weight_files(weights) {
    const names = Object.keys(weights.files || {})
    const gguf = names.find(n => n.toLowerCase().endsWith(".gguf"))
    if (gguf) return {gguf: true, files: [weights.files[gguf]]}
    const index = names.find(n => n.endsWith(".safetensors.index.json"))
    if (index) return {gguf: false, files: [weights.files[index]]}
    const st = names.filter(n => n.endsWith(".safetensors")).map(n => weights.files[n])
    if (!st.length) throw new Error("chat: the model has no .gguf or .safetensors file")
    return {gguf: false, files: st}
}

function read_json_or(name, fallback) {
    try {
        return ec.ml.read_json(name)
    } catch (e) {
        return fallback
    }
}

function read_text_or(name, fallback) {
    try {
        return ec.ml.read_text(name)
    } catch (e) {
        return fallback
    }
}

const MIB = 1024 * 1024

function load(weights, conf) {
    const c = conf || {}
    const found = weight_files(weights)
    const sd = ec.ml.load(found.files, {dtype: c.dtype, quantize: c.quantize})
    const config = (found.gguf && sd.config()) || read_json_or("config.json", null)
    if (!config) throw new Error("chat: no settings (a GGUF of a known architecture, or config.json)")
    const settings = T.config(config, c.transformer)
    const model = T.load(sd, settings)
    const tok = found.gguf ? ec.ml.tokenizer(sd) : ec.ml.tokenizer(".")
    let template = c.chat_template || null
    if (!template && found.gguf) template = sd.meta("tokenizer.chat_template") || null
    if (!template) {
        const tc = read_json_or("tokenizer_config.json", {})
        template = typeof tc.chat_template === "string" ? tc.chat_template : null
    }
    if (!template) template = read_text_or("chat_template.jinja", null)
    if (!template) throw new Error("chat: the model has no chat template (give the chat_template setting)")
    const eos = new Set(C.ids_of(config.eos_token_id))
    for (const id of C.ids_of(read_json_or("generation_config.json", {}).eos_token_id)) eos.add(id)
    for (const text of C.END_TOKENS) {
        const id = tok.token_to_id(text)
        if (id !== null) eos.add(id)
    }
    // the setting held to the file's; with none, the file's held to 8192 (the working memory a model added from disk
    // is measured at: weights/hf.rs DEFAULT_CHAT_CONTEXT)
    const file_context = settings.max_len
    const context = Math.min(given(c.max_tokens) ? c.max_tokens : 8192, file_context)
    const bos_id = given(config.bos_token_id) ? config.bos_token_id : null
    return C.chat_model(tok, template, c, {
        tf: model,
        eos,
        context,
        bos_token: bos_id !== null ? tok.id_to_token(bos_id) : "",
        architecture: config.model_type || null,
        working_bytes: (weights && weights.working_bytes) || 0,
        // a position's bytes in every layer's buffers, once a cache has measured it
        position_bytes: 0,
        conversations: new Map()
    })
}

function info(model) {
    let bytes = 0
    for (const entry of model.conversations.values()) bytes += entry.bytes
    return {
        context: model.context,
        template: model.format || "plain",
        tool_format: model.format,
        architecture: model.architecture,
        vocab: model.tok.vocab_size,
        caches: {conversations: model.conversations.size, bytes, budget: cache_budget(model)}
    }
}

// The conversation's kept cache for `key` cut to what `ids` shares with it, or a fresh one; `common` the tokens
// already computed (at least one is left to compute, for the logits). No view of the kept rows outlives a call, so
// the cut appends in place: no copy, the buffers' room kept.
function take_cache(model, key, ids) {
    const kept = key ? model.conversations.get(key) : null
    if (kept) model.conversations.delete(key)
    if (!kept) return {cache: T.new_cache(model.tf, model.context), common: 0}
    const common = Math.min(common_prefix(kept.ids, ids), ids.length - 1)
    for (const layer of kept.cache.layers) layer.truncate(common, {in_place: true})
    kept.cache.length = common
    return {cache: kept.cache, common}
}

// `cache_whole`'s take: the namespace's kept cache whose messages (`base` tokens) all start `ids`, the longest such,
// cut to them, the generation prompt after them, and its reply only when all of the reply follows; or a fresh cache.
function take_whole_cache(model, ns, ids) {
    let found = null
    for (const [k, entry] of model.conversations) {
        if (entry.ns !== ns || entry.base > ids.length - 1) continue
        if (common_prefix(entry.ids.subarray(0, entry.base), ids) < entry.base) continue
        if (!found || entry.base > found[1].base) found = [k, entry]
    }
    if (!found) return {cache: T.new_cache(model.tf, model.context), common: 0}
    const [k, kept] = found
    model.conversations.delete(k)
    const shared = common_prefix(kept.ids, ids)
    const common = Math.min(shared >= kept.ids.length ? kept.ids.length : Math.min(shared, kept.prompt), ids.length - 1)
    for (const layer of kept.cache.layers) layer.truncate(common, {in_place: true})
    kept.cache.length = common
    return {cache: kept.cache, common}
}

function cache_bytes_of(cache) {
    let bytes = 0
    for (const layer of cache.layers) bytes += layer.bytes
    return bytes
}

// The bytes the conversations' caches may hold together (see the header).
function cache_budget(model) {
    const c = model.conf
    if (given(c.cache_bytes)) return c.cache_bytes
    const context = model.position_bytes * model.context
    return Math.max(model.working_bytes - 256 * MIB, context)
}

// Drops the kept caches idle past `cache_idle_minutes`.
function expire_caches(model) {
    const now = Date.now()
    const idle = pick("cache_idle_minutes", {}, model.conf, 120) * 60000
    for (const [k, entry] of model.conversations) {
        if (now - entry.used > idle) model.conversations.delete(k)
    }
}

// Drops the kept caches past `max_conversations` (`room` of them left for one to come), and the least recently used
// while the rest and `active` bytes are over the budget.
function trim_caches(model, active, room) {
    const most = Math.max(0, pick("max_conversations", {}, model.conf, 8) - room)
    const budget = cache_budget(model)
    let total = active
    for (const entry of model.conversations.values()) total += entry.bytes
    for (const [k, entry] of model.conversations) {
        if (model.conversations.size <= most && total <= budget) break
        model.conversations.delete(k)
        total -= entry.bytes
    }
}

// Keeps `cache` (holding `ids`) for `key`, the most recent, within the budget; with `whole` (`{ns, base, prompt}`)
// as one more of the namespace `key`'s caches.
function keep_cache(model, key, cache, ids, whole) {
    const bytes = cache_bytes_of(cache)
    let capacity = 0
    for (const layer of cache.layers) capacity = Math.max(capacity, layer.capacity)
    if (capacity > 0) model.position_bytes = bytes / capacity
    if (!key) return
    trim_caches(model, bytes, 1)
    if (bytes > cache_budget(model)) return
    if (whole) {
        model.kept_seq = (model.kept_seq || 0) + 1
        model.conversations.set(`${key}\u0000${model.kept_seq}`, Object.assign({cache, ids, bytes, used: Date.now()}, whole))
    } else model.conversations.set(key, {cache, ids, bytes, used: Date.now()})
}

// Runs `ids` through the model over `cache` in pieces of `chunk`, giving the last position's logits `(vocab,)`.
function prefill(model, cache, ids, chunk) {
    let logits = null
    for (let at = 0; at < ids.length; at += chunk) {
        const piece = ids.subarray(at, Math.min(ids.length, at + chunk))
        const last = at + chunk >= ids.length
        const out = ec.ml.scope(() => {
            const res = T.forward(model.tf, ec.ml.tensor(piece).unsqueeze(0), {
                cache,
                logits_at: last ? "last" : undefined,
                hidden: false
            })
            return last ? res.logits.squeeze(0) : null
        })
        if (out) logits = ec.ml.keep(out)
    }
    return logits
}

function generate(model, messages, opts, onToken) {
    const o = opts || {}
    if (o.images && o.images.length) throw new Error("image refused: the model reads text only")
    const c = model.conf
    const started = Date.now()
    const tools = Array.isArray(o.tools) ? o.tools : []
    const thinking = pick("enable_thinking", o, c, false)
    const whole = o.cache_whole === true && typeof o.cache === "string" && o.cache !== ""
    const prompt = C.prompt_of(model, messages || [], tools, thinking, o.neutral_assistant === true, whole)
    const ids = prompt.ids
    const max_new = pick("max_tokens", o, c.generate || {}, 1024)
    const sampling = {
        temperature: pick("temperature", o, c, 0.7),
        top_k: pick("top_k", o, c, 20),
        top_p: pick("top_p", o, c, 0.8),
        repetition_penalty: pick("repetition_penalty", o, c, 1)
    }
    const seed = pick("seed", o, c, null)
    const sampler = new ec.ml.Sampler(given(seed) ? seed : Math.floor(Math.random() * 4294967296))
    const key = typeof o.cache === "string" && o.cache ? o.cache : null
    const result = (text, finish, cached, output, reasoning, t) => {
        const out = {text, finish, usage: {input: ids.length, cached, output, reasoning}, timings: t || {}}
        if (o.echo) out.prompt = {text: prompt.text, ids: Array.from(ids)}
        return out
    }
    if (ids.length >= model.context) return result("", "context_overflow", 0, 0, 0)
    const room = Math.min(max_new, model.context - ids.length)

    expire_caches(model)
    const {cache, common} = whole ? take_whole_cache(model, key, ids) : take_cache(model, key, ids)
    // room for this turn's buffers (twice what it will hold, at most the context) before it allocates them
    trim_caches(model, model.position_bytes * Math.min(model.context, 2 * (ids.length + room)), 0)
    const fed = Array.from(ids)
    let logits = prefill(model, cache, ids.subarray(common), pick("prefill_chunk", o, c, 512))
    // the prompt's end once the device has run it (a GPU's ops return before they run)
    ec.ml.synchronize(logits)
    const prefill_ms = Date.now() - started

    const r = C.reply(model, o, tools, ids, started, onToken)
    for (let step = 0; step < room; step++) {
        const id = ec.ml.scope(() => {
            const l = r.grammar ? r.grammar.mask(logits) : logits
            return sampler.sample(l, sampling.repetition_penalty === 1 ? sampling : Object.assign({history: fed}, sampling))
        })
        logits.dispose()
        logits = null
        if (!r.take(id) || step + 1 >= room) break
        fed.push(id)
        logits = ec.ml.keep(
            ec.ml.scope(() => {
                const res = T.forward(model.tf, ec.ml.tensor(Int32Array.of(id)).unsqueeze(0), {
                    cache,
                    logits_at: "last",
                    hidden: false
                })
                return res.logits.squeeze(0)
            })
        )
    }
    if (logits) logits.dispose()
    const done = r.end()
    keep_cache(model, key, cache, Int32Array.from(fed), whole ? {ns: key, base: prompt.base, prompt: ids.length} : null)
    const decode_ms = Date.now() - started - prefill_ms
    return result(done.text, done.finish, common, done.output, done.reasoning, {
        prefill_ms,
        decode_ms,
        first_token_ms: done.first_token_ms
    })
}

// The next caller gets the model with the conversations' caches it keeps.
function reset(model) {
    return model
}

return {load, info, generate, reset}
})()
