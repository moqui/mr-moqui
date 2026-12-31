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

// A chat model script's text side, whatever runs the model (chat.js over lib/transformer.js, qwen4.js over
// ec.ml.Qwen4): `const C = ec.ml.require("lib/chat_text.js")`.
//
// - `chat_model(tok, template, conf, extra)`: the fields the rest read (the tokenizer, the template, the tool call
//   format and tokens, the think tokens, the added tokens' pattern), with `extra`'s on top.
//   `media`, a list of the texts of the template's media tokens, has them made ordinary with the added tokens.
// - `prompt_of(model, messages, tools, thinking, all, base)`: `{text, ids}`, the prompt rendered and encoded, untrusted
//   text made ordinary (chat.js's header, "Untrusted text"); with `base`, `base` too: the tokens the messages alone
//   (no generation prompt) share with it, the part of the prompt a later turn starts with.
// - `opening(model, ids, messages, tools, thinking, all, extra)`: the tokens of the prompt `ids` that its leading system
//   messages take, with the tools and what else the template writes before them: the part another conversation with the
//   same ones starts with. 0 where the template renders no such part.
// - `reply(model, opts, tools, ids, started, onToken)`: a reply decoded a token at a time. `take(id)` takes the next
//   token: the think count, an end token, a tool call's grammar opened or kept, the text decoded, a stop string,
//   whole characters streamed to `onToken`; it answers false when the reply is done (`finish` then says why). While
//   `grammar` is set, the next token must be chosen with its mask (`grammar.mask(logits)`). `end()` streams what is
//   left and gives `{text, finish, output, reasoning, first_token_ms}`.
// - `given`, `pick(name, opts, conf, fallback)`, `common_prefix(a, b)`, `END_TOKENS`, `ids_of`.

;(() => {
const END_TOKENS = ["<|im_end|>", "<|eot_id|>", "<|eom_id|>", "<|endoftext|>", "<|end|>", "<|end_of_text|>"]

function given(v) {
    return v !== undefined && v !== null
}

function pick(name, opts, conf, fallback) {
    if (given(opts[name])) return opts[name]
    if (given(conf[name])) return conf[name]
    return fallback
}

function ids_of(value) {
    if (Array.isArray(value)) return value.filter(v => typeof v === "number")
    return typeof value === "number" ? [value] : []
}

// The template family's tool call format, from the template's text: Qwen's XML inside the tool call tags
// (`<function=name><parameter=p>value</parameter></function>`, Qwen3-Coder's and Qwen4's) before Hermes' JSON in them.
function tool_format(template) {
    if (!template) return null
    if (template.includes("<atem:invoke") && template.includes("<|message|>")) return "atem"
    if (template.includes("<tool_call>") && template.includes("<function=")) return "qwen_xml"
    if (template.includes("<tool_call>")) return "hermes"
    if (template.includes("<|python_tag|>") || (template.includes("ipython") && template.includes("parameters")))
        return "llama3"
    return null
}

// What a model of each format writes itself in a reply that is sent back as it wrote it: the marks of its calls, and
// those of its thought in any. No other added token stands in an assistant's text: a turn's or a role's there is text
// that the model repeated.
const THOUGHT = ["<think>", "</think>", "[THINK]", "[/THINK]"]
const CALLS = {
    hermes: ["<tool_call>", "</tool_call>"],
    qwen_xml: ["<tool_call>", "</tool_call>", "<function=", "</function>", "<parameter=", "</parameter>"],
    llama3: ["<|python_tag|>"],
    mistral: ["[TOOL_CALLS]", "[ARGS]", "[CALL_ID]"],
    atem: ["<atem:", "</atem:"]
}

// A RegExp of every added token's text (the longest first), or null.
function added_pattern(tok, format, media) {
    const texts = tok.added_tokens.filter(t => t.length > 1 && t.trim() === t && t.trim().length > 0)
    texts.push(...(media || []))
    if (format === "atem") {
        // The tool markup and recipient boundaries remain special even on a tokenizer that lists only BOS and EOS.
        texts.push("<|patch|>", "<|image_start|>", "<|image_end|>", "<|video|>", "<|start|>", "<|message|>", "<|eom|>", "<|eot|>", "<atem:", "</atem:", "<tool_output", "</tool_output>")
    }
    if (!texts.length) return null
    texts.sort((a, b) => b.length - a.length)
    const escaped = texts.map(t => t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
    return new RegExp(escaped.join("|"), "g")
}

function chat_model(tok, template, conf, extra) {
    const format = (extra && extra.format) || conf.tool_format || tool_format(template)
    return Object.assign(
        {
            tok,
            template,
            conf,
            format,
            tool_call: tok.token_to_id("<tool_call>"),
            python_tag: tok.token_to_id("<|python_tag|>"),
            bos_token: "",
            added: added_pattern(tok, format, extra && extra.media),
            own: new Set(THOUGHT.concat(CALLS[format] || [])),
            think_open: tok.token_to_id("<think>"),
            think_close: tok.token_to_id("</think>")
        },
        extra
    )
}

// `text` with every added token's text made ordinary text (a zero-width non-joiner after its first character), but those
// of the set `but`.
function neutral_text(model, text, but) {
    if (typeof text !== "string" || !model.added) return text
    model.added.lastIndex = 0
    return text.replace(model.added, t => but && but.has(t) ? t : t.slice(0, 1) + "‌" + t.slice(1))
}

// A value with every string in it, and every key, made ordinary text (a message's parts, tools, call arguments). What
// is nested deeper than 32 is its JSON as text.
function neutral(model, value, depth) {
    if (typeof value === "string") return neutral_text(model, value)
    if (value === null || typeof value !== "object") return value
    if ((depth || 0) > 32) return neutral_text(model, JSON.stringify(value))
    if (Array.isArray(value)) return value.map(v => neutral(model, v, (depth || 0) + 1))
    const out = {}
    for (const k of Object.keys(value)) out[neutral_text(model, k)] = neutral(model, value[k], (depth || 0) + 1)
    return out
}

// A message as the template gets it, its text made ordinary. An assistant's is too when its calls are apart from its text
// (`tool_calls`), when a caller outside wrote it (`all`), or when the message says so (`neutral_assistant`); any other
// assistant's text may be a reply sent back as the model wrote it, so the marks of its own calls and thought (`own`) stay.
function neutral_message(model, m, all) {
    if (!m || typeof m !== "object") return m
    const {neutral_assistant, ...message} = m
    if (m.role !== "assistant" || all || neutral_assistant === true || (Array.isArray(m.tool_calls) && m.tool_calls.length))
        return neutral(model, message)
    const bare = said => {
        if (typeof said === "string") return neutral_text(model, said, model.own)
        if (Array.isArray(said)) return said.map(bare)
        // a part's text, where the content is a list of them
        return said && typeof said.text === "string" ? Object.assign({}, said, {text: bare(said.text)}) : said
    }
    for (const part of ["content", "reasoning_content"]) if (given(message[part])) message[part] = bare(message[part])
    return message
}

// `expand`: what makes the rendered text the prompt's, where the messages hold marks for it (a picture's place).
function prompt_of(model, messages, tools, thinking, all, base, extra, expand) {
    const safe = messages.map(m => neutral_message(model, m, all))
    // `extra`: other arguments the template takes (Qwen4's `reasoning_effort`)
    const opts = Object.assign({}, extra || {}, {add_generation_prompt: true, enable_thinking: thinking, bos_token: model.bos_token})
    if (tools && tools.length) opts.tools = neutral(model, tools)
    let text
    try {
        text = ec.ml.chat_template(model.template, safe, opts)
    } catch (e) {
        // more text than a template may give: as many tokens as the context, so the caller answers context_overflow
        if (!model.context || !String((e && e.message) || e).includes("the rendered text passes")) throw e
        return {text: "", ids: new Array(model.context).fill(0), base: 0}
    }
    if (expand) text = expand(text)
    const ids = model.tok.encode(text, {add_special_tokens: false})
    if (!base) return {text, ids}
    // the messages alone (no generation prompt): the part of the prompt a later turn starts with
    const rendered = ec.ml.chat_template(model.template, safe, Object.assign({}, opts, {add_generation_prompt: false}))
    const messages_only = expand ? expand(rendered) : rendered
    const head = model.tok.encode(messages_only, {add_special_tokens: false})
    return {text, ids, base: common_prefix(head, ids)}
}

function opening(model, ids, messages, tools, thinking, all, extra) {
    const leading = []
    for (const m of messages) {
        if (!m || (m.role !== "system" && m.role !== "developer")) break
        leading.push(neutral_message(model, m, all))
    }
    const opts = Object.assign({}, extra || {}, {
        add_generation_prompt: false,
        enable_thinking: thinking,
        bos_token: model.bos_token
    })
    if (tools && tools.length) opts.tools = neutral(model, tools)
    let text
    try {
        text = ec.ml.chat_template(model.template, leading, opts)
    } catch (e) {
        // a template that takes no prompt without a user's message
        return 0
    }
    return common_prefix(model.tok.encode(text, {add_special_tokens: false}), ids)
}

function common_prefix(a, b) {
    const n = Math.min(a.length, b.length)
    let i = 0
    while (i < n && a[i] === b[i]) i++
    return i
}

// The tokens of a reply decoded again with each new one.
const WINDOW = 64

function is_high_surrogate(code) {
    return code >= 0xd800 && code <= 0xdbff
}

function first_stop(text, stops, from) {
    let at = -1
    for (const s of stops) {
        const i = text.indexOf(s, from)
        if (i >= 0 && (at < 0 || i < at)) at = i
    }
    return at
}

function reply(model, o, tools, ids, started, onToken) {
    const c = model.conf
    const stops = (Array.isArray(o.stop) ? o.stop : given(o.stop) ? [o.stop] : []).filter(s => s)
    const hold = stops.reduce((n, s) => Math.max(n, s.length - 1), 0)
    const use_grammar = pick("grammar", o, c, true) !== false
    const tool_spec = key_name => ({tools, name_key: "name", args_key: key_name})
    // a reply that starts inside a think block (a template whose generation prompt opens one)
    // Glimmer starts with a recipient header. A schema constrains only the body addressed to the user.
    const atem = model.format === "atem"
    let thinking_now = !atem && model.think_open !== null && ids.lastIndexOf(model.think_open) > ids.lastIndexOf(model.think_close)
    const eom = atem ? model.tok.token_to_id("<|eom|>") : null
    const eot = atem ? model.tok.token_to_id("<|eot|>") : null
    const message = atem ? model.tok.token_to_id("<|message|>") : null
    let header = atem ? [] : null
    const schema_reply = !!o.schema
    const schema_grammar = () => {
        try {
            return new ec.ml.Grammar(model.tok, {schema: o.schema})
        } catch (e) {
            // the schema is the caller's
            throw new Error("request refused: the response's schema: " + String((e && e.message) || e))
        }
    }
    const r = {
        // the reply's own grammar (a response schema), or a tool call's once the model opens one
        grammar: schema_reply && !thinking_now && !atem ? schema_grammar() : null,
        // the schema's holds what comes after the thought: until then the caller takes a token at a time, as the one
        // after the thought's end is chosen under its mask
        schema_waits: schema_reply && (thinking_now || atem),
        generated: [],
        text: "",
        finish: "length",
        first_token_ms: null,
        reasoning: 0
    }
    let emitted = 0
    let stopped = false
    // such a reply's text starts with the tag the prompt opened, so a reader sees a whole thought (Qwen4's template
    // opens <think> itself)
    const opened = thinking_now ? model.tok.decode([model.think_open]) : ""
    // The text decoded so far, in time that grows with the reply and not with its square: `settled` is that of the tokens
    // before a window, and the window's own is what comes after `before`, the text of its first tokens, which are in
    // `settled` too and are decoded again for what a decoder makes of a token by the one before it.
    let settled = ""
    let from = 0
    let before = ""
    const decoded = () => {
        const text = model.tok.decode(from ? r.generated.slice(from) : r.generated)
        const whole = settled + text.slice(before.length)
        if (r.generated.length - from >= WINDOW && !text.endsWith("�")) {
            // from where a character starts: a decoder that joins byte tokens takes none of a run that starts within one
            const start = r.generated.length - WINDOW / 8
            const head = model.tok.decode(r.generated.slice(start))
            if (!head.includes("�")) {
                settled = whole
                from = start
                before = head
            }
        }
        return whole
    }
    const emit = at => {
        // never between the halves of a surrogate pair (a stop string's hold may end there)
        const upto = at < r.text.length && at > 0 && is_high_surrogate(r.text.charCodeAt(at - 1)) ? at - 1 : at
        if (upto > emitted) {
            const piece = r.text.slice(emitted, upto)
            emitted = upto
            if (onToken(piece) === false) stopped = true
        }
    }
    r.take = id => {
        if (r.first_token_ms === null) r.first_token_ms = Date.now() - started
        if (!atem) {
            if (id === model.think_open) thinking_now = true
            if (thinking_now) r.reasoning++
            if (id === model.think_close) thinking_now = false
        }
        if (id === eot || (id !== eom && model.eos.has(id))) {
            r.finish = "stop"
            return false
        }
        // a mark for a voice that does not speak here (`silent`, a model's own): no part of the text
        if (model.silent && model.silent.has(id)) return !stopped
        if (atem && thinking_now && id !== eom) r.reasoning++
        let final_answer = false
        if (id === eom) {
            thinking_now = false
            header = []
        } else if (header) {
            if (id === message) {
                const recipient = model.tok.decode(header).trim().replace(/^<\|start\|>assistant/, "").trim()
                thinking_now = recipient === "to=self"
                // The bare message marker is also a final reply in llama.cpp's Glimmer grammar.
                final_answer = recipient === "to=user" || recipient === ""
                header = null
            } else {
                header.push(id)
            }
        }
        if (r.schema_waits) {
            if (atem ? final_answer : !thinking_now) {
                r.schema_waits = false
                r.grammar = schema_grammar()
            }
        } else if (r.grammar) {
            // masked, so it is the grammar's; a sampler that drew past the mask leaves the rest unconstrained
            if (!r.grammar.accept(id)) r.grammar = null
        } else if (use_grammar && tools.length) {
            if (model.format === "hermes" && id === model.tool_call) {
                r.grammar = new ec.ml.Grammar(model.tok, tool_spec("arguments"))
            } else if (model.format === "llama3" && (id === model.python_tag || r.generated.length === 0)) {
                if (id === model.python_tag) r.grammar = new ec.ml.Grammar(model.tok, tool_spec("parameters"))
                else if (model.tok.decode([id]).trimStart().startsWith("{")) {
                    r.grammar = new ec.ml.Grammar(model.tok, tool_spec("parameters"))
                    if (!r.grammar.accept(id)) r.grammar = null
                }
            }
        }
        r.generated.push(id)
        const had = r.text.length
        r.text = opened + decoded()
        const stop_at = stops.length ? first_stop(r.text, stops, Math.max(0, had - hold - 8)) : -1
        if (stop_at >= 0) {
            r.text = r.text.slice(0, stop_at)
            emit(r.text.length)
            r.finish = "stop"
            return false
        }
        // whole characters only (a token may end inside one), and not what could start a stop string
        if (!r.text.endsWith("�")) emit(Math.max(emitted, r.text.length - hold))
        if (schema_reply && r.grammar && r.grammar.done) {
            r.finish = "stop"
            return false
        }
        if (r.grammar && r.grammar.done) r.grammar = null
        return !stopped
    }
    r.end = () => {
        if (stopped) r.finish = "stop"
        // the end: what is left, a broken character included
        emit(r.text.length)
        return {
            text: r.text,
            finish: r.finish,
            output: r.generated.length,
            reasoning: Math.min(r.reasoning, r.generated.length),
            first_token_ms: r.first_token_ms
        }
    }
    return r
}

return {END_TOKENS, given, pick, ids_of, tool_format, chat_model, neutral, prompt_of, opening, common_prefix, reply}
})()
