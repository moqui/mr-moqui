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
// MiniCPM-o 5.5 in a live conversation (plans/ML-Helper-Initial.md, docs/dev/JS-ML.md): it hears, sees, speaks and calls
// tools at once, a second at a time. Ported from its makers' full duplex mode with tools (cap_fc_duplex.py and
// fc_protocol.py); `ml/minicpm_o.js` opens one on the model it chats with.
//
// Each second is a unit of its prompt, and the slots of it are always these, in this order:
//   <unit><user_video_slot>[a picture]</user_video_slot><user_audio_slot>[10 tokens]</user_audio_slot>
//   <input_event_slot>[what tools gave, what was typed]</input_event_slot>
//   <ai_spoken_slot><|listen|></ai_spoken_slot>                     it stays silent, or
//   <ai_spoken_slot><|speak|>words<|chunk_eos|></ai_spoken_slot>    speaks, on in the next unit until <|turn_eos|>
//   <ai_non_spoken_slot><|no_action|></ai_non_spoken_slot></unit>   or <tool_call>...</tool_call>, over units if long
// It decides each second whether to speak, and what it hears meanwhile may end its turn early: nobody tells it to stop.
// Each token is chosen among those the slot allows there, the likeliest one, as the makers do. But while a call has no result it
// begins no reply unless something was said, typed or told since it began the last: left to itself it now and then says a
// result it made up.
//
// const live = ec.ml.require("lib/minicpm_live.js").open({ctx, tok, q, encoders, voice, back}, {instructions, tools, ...})
//   hear(pcm16k, notes) -> {events, pcm, slots, used}
//       sound of any length; `notes` as ml/amphionlive.js has them. `pcm` is the 24 kHz speech of the events
//       {type: "speech", reply, samples}, one after the other.
//   see(file)     what it sees: each second has it whole and small until another comes, or a note {see: false}. One that differs
//                 from the last it saw so is also seen finer, in `slices` as in a chat, for one second: that is what reads
//                 small print, and each second it would fill the conversation in a few minutes.
//   finish()
// Without `voice` it writes its replies and says nothing.
(() => {
    const ml = ec.ml

    const RATE = 16000
    // as the makers decide it: a little sooner than where speaking is the likelier
    const SPEAK_FROM = 0.3
    // tokens of a unit: of its words, and of its calls and thoughts while it listens and while it speaks
    const MOST_WORDS = 24
    const MOST_SILENT = 45
    const MOST_BESIDE = 25
    // what a unit may take at most, beside its events
    const A_UNIT = 220
    // a voice: this loud (-46 dBFS) in two blocks of 80 ms
    const A_BLOCK = 1280
    const A_VOICE = 0.005
    const HEARD = 10
    // a picture's glance (`encoders.glance`): a cell differs by this much, and a picture by this many cells. On a screen of 1600
    // by 900 in small print a blinking cursor is 4 cells and a clock's digit none, a number typed 14 and another list 100
    const A_CHANGE = 0.08
    const CHANGES = 10
    // seconds between two finer pictures, and the room left without which there is none
    const FINE_EVERY = 5
    const FINE_ROOM = 10 * A_UNIT
    const differs = (a, b) => {
        let cells = 0
        for (let i = 0; i < a.length && cells < CHANGES; i++) if (Math.abs(a[i] - b[i]) > A_CHANGE) cells++
        return cells >= CHANGES
    }

    const MARKS = {
        begins: "<|im_start|>",
        ends: "<|im_end|>",
        unit: "<unit>",
        unit_end: "</unit>",
        video: "<user_video_slot>",
        video_end: "</user_video_slot>",
        image: "<image>",
        image_end: "</image>",
        audio: "<user_audio_slot>",
        audio_end: "</user_audio_slot>",
        events: "<input_event_slot>",
        events_end: "</input_event_slot>",
        event: "<standalone_event>",
        event_end: "</standalone_event>",
        response: "<tool_response_event>",
        response_end: "</tool_response_event>",
        id: "<tool_call_id>",
        id_end: "</tool_call_id>",
        started: "<|tool_started|>",
        result: "<tool_response>",
        result_end: "</tool_response>",
        spoken: "<ai_spoken_slot>",
        spoken_end: "</ai_spoken_slot>",
        listen: "<|listen|>",
        speak: "<|speak|>",
        words_end: "<|chunk_eos|>",
        turn_end: "<|turn_eos|>",
        no_words: "<|tts_pad|>",
        silent: "<ai_non_spoken_slot>",
        silent_end: "</ai_non_spoken_slot>",
        nothing: "<|no_action|>",
        think: "<think>",
        think_end: "</think>",
        call: "<tool_call>",
        call_end: "</tool_call>",
        silent_done: "<|non_spoken_eos|>",
        silent_cut: "<|non_spoken_budget_reached|>"
    }

    // what the makers tell it of its slots
    const SLOTS = sees =>
        "You are operating in duplex Agent mode. The timeline is organized into units of approximately one second. " +
        (sees ? "In the user_video_slot, you receive one frame of the user's video for the current unit. " : "") +
        "In the user_audio_slot, you receive the user's speech for the current unit. When you need to speak, make a speak " +
        "decision in the ai_spoken_slot and generate the text to be spoken during the current unit; otherwise, make a listen " +
        "decision. In the ai_non_spoken_slot, you may generate tool_call content, but you must not generate think content; if " +
        "no additional action is needed, generate no_action. In the input_event_slot, you receive tool results or other " +
        "independent event information. Unless there are other special requirements, you must follow these interaction " +
        "principles: you should not speak while the user is speaking. You should begin replying to the user in the unit where " +
        "the user finishes expressing their intent. If the user's intent can be answered without any tool call, you should " +
        "only generate the text to be spoken in the ai_spoken_slot. If the user's request requires a tool call to fulfill, " +
        "then in that same unit you should begin generating a short filler sentence in the ai_spoken_slot to acknowledge the " +
        "task, and at the same time begin generating the tool call content in the ai_non_spoken_slot of that unit. A tool call that " +
        "was started has no result yet. Until its tool_response arrives you do not know the answer: never state or guess it, and " +
        "say only that you are still working on it, if the user asks."

    const TOOLS = json =>
        "You are provided with function signatures within <tools></tools> XML tags:\n<tools>\n" +
        json +
        "\n</tools>\n\nTool usage guidelines:\n- You may call zero or more functions. If no function calls are needed, just " +
        "answer normally and do not include any <function ... </function>.\n- When calling a function, return an XML object " +
        "within <function ... </function> using:\n<function name=\"function-name\"><param name=\"param-name\">param-value" +
        "</param></function>\n- param-value may be multi-line. If it contains <, & or newline characters, wrap it in a CDATA " +
        'block: <param name="param-name"><![CDATA[...multi-line value...]]></param>'

    /** JSON as Python writes it, which is how it saw its tools: a space after each comma and colon. */
    function python_json(value) {
        if (Array.isArray(value)) return `[${value.map(python_json).join(", ")}]`
        if (value === null || typeof value !== "object") return JSON.stringify(value)
        const pairs = Object.keys(value).filter(key => value[key] !== undefined)
        return `{${pairs.map(key => `${JSON.stringify(key)}: ${python_json(value[key])}`).join(", ")}}`
    }

    const plain = text =>
        text
            .replace(/&#(x[0-9a-f]+|\d+);/gi, (_, n) => String.fromCodePoint(n[0] === "x" || n[0] === "X" ? parseInt(n.slice(1), 16) : Number(n)))
            .replace(/&(lt|gt|quot|apos|amp);/g, (_, name) => ({lt: "<", gt: ">", quot: '"', apos: "'", amp: "&"})[name])
    // a body's text: its CDATA blocks as they are, the rest unescaped
    const body = text =>
        text
            .split(/(<!\[CDATA\[[\s\S]*?\]\]>)/)
            .map(part => (part.startsWith("<![CDATA[") ? part.slice(9, -3) : plain(part)))
            .join("")

    /** What a call's text says, `{name, arguments}`, its values as the tool's schema has them. Throws why it does not read. */
    function parse_call(text, tools) {
        const whole = /^\s*<function\s+name="([^"]*)"\s*>([\s\S]*)<\/function>\s*$/.exec(text)
        if (!whole) throw new Error("it is no <function name=\"...\"> with its <param>s")
        const name = plain(whole[1])
        const tool = tools.find(t => t.function.name === name)
        if (!tool) throw new Error(`there is no tool '${name}'`)
        const {properties, required} = Object.assign({properties: {}, required: []}, tool.function.parameters)
        const args = {}
        const rest = whole[2].replace(/<param\s+name="([^"]*)"\s*>((?:<!\[CDATA\[[\s\S]*?\]\]>|[^<])*)<\/param>/g, (_, key, value) => {
            const param = plain(key)
            const schema = properties[param]
            if (!schema) throw new Error(`'${name}' has no parameter '${param}'`)
            const said = body(value)
            const types = [].concat(schema.type || "string")
            if (types.includes("string")) args[param] = said
            else {
                try {
                    args[param] = JSON.parse(said)
                } catch (_) {
                    throw new Error(`the parameter '${param}' is no ${types.join(" or ")}`)
                }
            }
            return ""
        })
        if (rest.trim()) throw new Error("it has text that is no parameter")
        for (const param of required) if (!(param in args)) throw new Error(`the parameter '${param}' is missing`)
        return {name, arguments: args}
    }

    function has_voice(pcm) {
        let loud = 0
        for (let at = 0; at + A_BLOCK <= pcm.length; at += A_BLOCK) {
            let sum = 0
            for (let i = at; i < at + A_BLOCK; i++) sum += pcm[i] * pcm[i]
            if (Math.sqrt(sum / A_BLOCK) >= A_VOICE) loud++
        }
        return loud >= 2
    }

    /** What goes between the words of a unit and those of the next: it begins them with a space or without, as it likes. */
    const between = (before, after) =>
        /[\p{Script=Latin}\p{Script=Cyrillic}\p{Script=Greek}\p{N},.;:!?)]$/u.test(before) && /^[\p{Script=Latin}\p{Script=Cyrillic}\p{Script=Greek}\p{N}(]/u.test(after)
            ? " "
            : ""

    function open(model, options) {
        const o = options || {}
        const {ctx, tok, q, encoders, voice} = model
        const slices = model.slices || 1
        if (!encoders.hears) throw new Error("request refused: the model was loaded with no audio encoder, so it hears no sound")
        const tools = Array.isArray(o.tools) ? o.tools : []
        const ids = {}
        for (const name of Object.keys(MARKS)) {
            ids[name] = tok.token_to_id(MARKS[name])
            if (ids[name] === null) throw new Error(`minicpm_live: the model has no ${MARKS[name]}`)
        }
        const held = tok.token_to_id(encoders.token)
        // what may be in a text: the tokens before the first with a meaning of its own
        const ordinary = tok.token_to_id("<|endoftext|>")
        // what others wrote: a mark's text in it stays text
        const written = text => Array.from(tok.encode(String(text), {add_special_tokens: false, split_special_tokens: true}))
        // which sound a span of tokens is of: no other conversation's
        const name = `minicpm-o live ${Date.now()} ${Math.random()}`

        const ear = encoders.listen()
        let part = new Float32Array(0)
        let units = 0
        // the picture seen now
        let seen = null
        // the same finer, for one second; the glance and the unit of the last one, and the glance of the last picture
        let fine = null
        let finest = null
        let before = null
        // the events of the next unit, as tokens
        let told = []
        // the calls without their result, in the order they were made
        let calls = []
        let called = 0
        // the reply it is in, {id, tokens, sent}, and the voice that says it
        let reply = null
        let replies = 0
        let speech = null
        // whether anything was said, typed or told since it began its last reply
        let stirred = false
        // what it is in the middle of beside its words, and its tokens so far; whether a unit was cut where one had just ended
        let wrapped = null
        let wrapping = []
        let owed = false
        // tokens that close the unit before
        let closing = []
        let full = false
        let ended = false

        // `slots` replaces what it is told of its slots; "" leaves it to the instructions
        const slots = o.slots === undefined ? SLOTS(encoders.sees) : o.slots
        const instructions = [slots, o.instructions].filter(Boolean).join("\n\n")
        const functions = tools.length ? written(TOOLS(python_json(tools))) : []
        const opening = [ids.begins, ...written("system\n"), ...written(instructions), ...functions, ids.ends]
        if (opening.length + 10 * A_UNIT > ctx.max_len) {
            throw new Error(`minicpm_live: the instructions and tools take ${opening.length} of the conversation's ${ctx.max_len} tokens`)
        }
        ctx.prefill(opening)

        /** The likeliest next token of the ordinary ones, where `words`, and `marks`. Theirs, once it has run, are `ctx.hidden()`. */
        function choose(words, marks) {
            return ml.scope(() => {
                const logits = ctx.logits()
                const of = logits.index_select(0, ml.tensor(marks, {dtype: "int64", device: "cpu"})).to_array()
                let [best, most] = [null, -Infinity]
                marks.forEach((id, i) => {
                    if (of[i] > most) [best, most] = [id, of[i]]
                })
                if (!words) return best
                const {values, indices} = logits.narrow(0, 0, ordinary).max(0)
                return values.item() > most ? indices.item() : best
            })
        }

        function wants_to_speak() {
            return ml.scope(() => {
                const [listen, speak] = ctx.logits().index_select(0, ml.tensor([ids.listen, ids.speak], {dtype: "int64", device: "cpu"})).to_array()
                return 1 / (1 + Math.exp(listen - speak)) > SPEAK_FROM
            })
        }

        /** The spoken slot: whether it speaks. The speech of this unit goes to `out`. */
        function speaks(out) {
            const going = reply !== null
            if (!going && ((calls.length && !stirred) || !wants_to_speak())) {
                ctx.accept(ids.listen)
                ctx.prefill([ids.spoken_end, ids.silent])
                return false
            }
            if (!going) {
                stirred = false
                reply = {id: ++replies, tokens: [], sent: 0, last: "", cut: false}
                out.events.push({type: "reply", reply: reply.id})
            }
            ctx.accept(ids.speak)
            const say = {ids: [], hidden: []}
            const run = token => {
                // the voice goes by what the model made of each word, so each runs before the next is chosen
                ctx.accept(token)
                ml.scope(() => {
                    ctx.logits()
                    if (voice) say.hidden.push(ml.keep(ctx.hidden().to("cpu").float()))
                })
                say.ids.push(token)
            }
            let over = false
            for (let words = 0; words < MOST_WORDS; words++) {
                const others = words ? [ids.turn_end, ids.words_end] : going ? [ids.turn_end, ids.no_words] : [ids.turn_end]
                const token = choose(true, others)
                if (token === ids.words_end) break
                run(token)
                if (token === ids.no_words) break
                over = token === ids.turn_end
                if (over) break
                reply.tokens.push(token)
            }
            const text = tok.decode(reply.tokens, {skip_special_tokens: true})
            // a character's first bytes are held until it is whole
            const whole = text.replace(/\ufffd+$/, "")
            if (whole.length > reply.sent) {
                const delta = whole.slice(reply.sent)
                // a unit that was full may have ended inside a word
                out.events.push({type: "text", reply: reply.id, delta: (reply.cut ? "" : between(reply.last, delta)) + delta})
                reply.sent = whole.length
                reply.last = delta
            }
            reply.cut = say.ids.length === MOST_WORDS
            if (voice) {
                if (!speech) speech = voice.turn({seed: o.seed})
                const hidden = ml.cat(say.hidden, 0)
                const pcm = speech.say(say.ids, hidden, over)
                ml.dispose([say.hidden, hidden])
                if (pcm.length) {
                    out.events.push({type: "speech", reply: reply.id, samples: pcm.length})
                    out.pcm.push(pcm)
                }
            }
            if (over) {
                out.events.push({type: "written", reply: reply.id})
                reply = null
                speech = null
            }
            ctx.prefill([ids.words_end, ids.spoken_end, ids.silent])
            return true
        }

        function made_call(out) {
            const text = tok.decode(wrapping, {skip_special_tokens: false})
            const id = `call_${++called}`
            try {
                const call = parse_call(text, tools)
                calls.push(id)
                told.push({id, started: true})
                out.events.push(Object.assign({type: "tool_call"}, call))
            } catch (e) {
                const reason = String((e && e.message) || e)
                told.push({id, result: `The call was not made: ${reason}. If a tool is still needed, make a complete call.`})
                out.events.push({type: "bad_tool_call", reason})
            }
        }

        /** The slot beside the spoken one: a call, or nothing. What is not done goes on in the next unit. */
        function acts(speaking, out) {
            const openers = o.think ? [ids.think, ids.call] : [ids.call]
            for (let n = 0, most = speaking ? MOST_BESIDE : MOST_SILENT; n < most; n++) {
                let token
                if (wrapped !== null) {
                    const end = wrapped === ids.call ? ids.call_end : ids.think_end
                    token = choose(true, wrapped === ids.call && !wrapping.length ? [] : [end])
                    if (token !== end) wrapping.push(token)
                    else {
                        if (wrapped === ids.call) made_call(out)
                        wrapped = null
                        owed = true
                    }
                } else {
                    token = choose(false, owed ? [ids.silent_done, ...openers] : [ids.nothing, ...openers])
                    owed = false
                    if (openers.includes(token)) [wrapped, wrapping] = [token, []]
                }
                ctx.accept(token)
                if (token === ids.nothing || token === ids.silent_done) return []
            }
            return [ids.silent_cut]
        }

        /** The tokens of what happened since the last unit. */
        function events_of() {
            if (!told.length) return []
            const list = [ids.events]
            for (const event of told) {
                if (event.text !== undefined) {
                    list.push(ids.event, ...written(event.text), ids.event_end)
                    continue
                }
                // a call that has its result by now is not told that it was begun
                if (event.started && told.some(other => other.id === event.id && other.result !== undefined)) continue
                list.push(ids.response, ids.id, ...written(event.id), ids.id_end)
                if (event.started) list.push(ids.started)
                else list.push(ids.result, ...written(event.result), ids.result_end)
                list.push(ids.response_end)
            }
            told = []
            list.push(ids.events_end)
            return list
        }

        function unit(second, out) {
            const list = closing.concat(ids.unit)
            const spans = []
            const put = (span, rows) => {
                spans.push({start: list.length, image: q.image(rows, Object.assign({hash: span.hash}, span.layout))})
            }
            const now = fine || seen
            if (now) {
                list.push(ids.video)
                put(now, now.rows)
                list.push(...now.marks, ids.video_end)
            }
            const heard = ear.hear(second)
            const positions = Array.from({length: HEARD}, (_, i) => [i, i, i]).flat()
            list.push(ids.audio)
            put({hash: ml.sha256(name, String(units)), layout: {positions, advance: HEARD}}, heard)
            list.push(...Array(HEARD).fill(held), ids.audio_end)
            heard.dispose()
            if (has_voice(second) || told.some(event => !event.started)) stirred = true
            list.push(...events_of(), ids.spoken)
            if (ctx.length + list.length + A_UNIT > ctx.max_len) {
                full = true
                return
            }
            ctx.prefill(list, spans)
            if (fine) {
                ml.dispose(fine.rows)
                fine = null
            }
            units++
            const speaking = speaks(out)
            closing = [...acts(speaking, out), ids.silent_end, ids.unit_end]
        }

        function look(span) {
            if (seen) ml.dispose(seen.rows)
            seen = span
        }

        // Whether `file` is to be seen finer: the first, and then one that differs from the last seen so once it rests, as two
        // alike one after the other.
        function finer(file) {
            const glance = encoders.glance(file)
            const rests = before && !differs(glance, before)
            before = glance
            if (finest && (!rests || units - finest.unit < FINE_EVERY || !differs(glance, finest.glance))) return
            if (ctx.length + FINE_ROOM > ctx.max_len) return
            if (fine) ml.dispose(fine.rows)
            fine = pictured(file, slices)
            // no larger than what it is seen in anyway
            if (fine.tokens === seen.tokens) {
                ml.dispose(fine.rows)
                fine = null
            }
            finest = {glance, unit: units}
        }

        // a picture's one span with its tokens: its marks, and a place for each it is embedded in
        function pictured(file, slices) {
            const picture = encoders.picture(file, {slices})
            picture.run()
            const id = mark => (mark === "\n" ? written(mark)[0] : tok.token_to_id(mark))
            const known = {}
            const marks = picture.text().match(/<[^>]+>|\n/g).map(mark => (known[mark] === undefined ? (known[mark] = id(mark)) : known[mark]))
            return Object.assign({marks}, picture.spans[0])
        }

        function take(note) {
            if (note.see === false) {
                look(null)
                if (fine) ml.dispose(fine.rows)
                fine = finest = before = null
            }
            else if (note.tell === "user") told.push({text: `The user typed: ${note.text}`})
            else if (note.tell === "tool") {
                const [status] = /^[^\n]*/.exec(note.text)
                const rest = note.text.slice(status.length + 1)
                if (!status.startsWith("result") || !calls.length) told.push({text: `From the tool, ${note.text}`})
                else told.push({id: calls.shift(), result: status === "result done" ? rest : `It failed. ${rest}`})
            }
        }

        return {
            see(file) {
                if (!encoders.sees) throw new Error("image refused: the model was loaded with no vision tower")
                look(pictured(file, 1))
                if (slices > 1) finer(file)
                return {events: [], slots: ctx.max_len, used: ctx.length}
            },
            hear(pcm, notes) {
                const out = {events: [], pcm: []}
                for (const note of notes || []) take(note)
                const all = new Float32Array(part.length + pcm.length)
                all.set(part)
                all.set(pcm, part.length)
                let at = 0
                for (; !full && at + RATE <= all.length; at += RATE) ml.scope(() => unit(all.subarray(at, at + RATE), out))
                part = all.slice(at)
                if (full) {
                    part = new Float32Array(0)
                    out.events.push({type: "full"})
                }
                const said = new Float32Array(out.pcm.reduce((n, piece) => n + piece.length, 0))
                out.pcm.reduce((from, piece) => (said.set(piece, from), from + piece.length), 0)
                return {events: out.events, pcm: said, slots: ctx.max_len, used: ctx.length}
            },
            finish() {
                if (ended) return {events: []}
                ended = true
                ear.end()
                if (speech) speech.end()
                look(null)
                if (fine) ml.dispose(fine.rows)
                fine = null
                model.back()
                return {events: []}
            }
        }
    }

    return {open, parse_call, python_json}
})()
