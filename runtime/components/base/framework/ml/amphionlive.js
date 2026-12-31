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

// AmphionLive 1.0 (Apache-2.0), a full-duplex conversation: it hears while it writes, one step for each 80 ms of sound
// (plans/ML-Helper-Initial.md, Live conversation and video). Ported from the makers'
// serving code (AmphionTeam/AmphionLive d6449ca0e: engine.py, layout.py, deferred_listening.py) for the releases: the
// language model is Qwen3 (0.6B, 1.7B and 4B) or Qwen3.5 (9B).
//
// - Four parts: the speech encoder (lib/nemotron_encoder.js), what joins it to the language model and the stop head
//   (lib/duplex_heads.js), and the language model (lib/transformer.js), which takes one slot a step. It writes a pad while it
//   listens. A reply is the header of an assistant's message with its first word, all in one step, and then a token a step.
// - It writes text and no sound. The caller speaks the text and says when it has been heard (`heard`), as the model may
//   be stopped until then, long after it wrote the last word.
// - It stops talking when the stop head says so in three steps together (`stop_threshold`), and only where the sound was a
//   voice for three blocks. The sound heard while it wrote reaches it only faintly, so after a stop those blocks are given
//   again as heard.
// - A reply that does not come: the pad is made less likely from 10 to 38 steps after the voice ends (`start_bias`),
//   and after `reply_after` seconds of quiet a reply is begun for it. So is one for a tool's result, after `result_after`.
// - A tool call is written whole within one step, whatever its length; the sound of that time waits its turn. A call
//   takes up what was asked: with the makers' rule, which waits for words, a call without any is made again and again.
// - It says nothing before anyone has spoken or typed, and makes one call for what it was asked, with one reply to it:
//   another waits for a voice, typed text or a tool's result (a reply also for its progress). The model alone answers a silence, and asks its tool for things nobody said
//   (`unasked`: it may, as in the makers' code).
//
// open(model, {instructions, tools, silent}) gives a conversation (`silent`: nobody speaks its text, so a reply is over
// when it is written):
//   push(pcm16k, {voice}) -> events    sound of any length. `voice(block)`, when given, says whether a block of 1280
//                                      samples has a voice in it; without it, how loud it is decides
//   tell(role, text)                   a message read before the next step: "user" for typed text, "tool" for what a tool
//                                      gave, which starts with "progress", "result done" or "result failed" and a line break
//   heard(reply)                       the reply's speech has been played to its end
//   hear(pcm16k, notes)                a session's call (mode `live`): `tell` and `heard` for each note, {tell, text} or
//                                      {heard}, then `push`: {events, slots, used}
//   finish()
// The events, in order: {type: "reply", reply}, {type: "text", reply, delta}, {type: "written", reply} (its last word is
// written), {type: "stop", reply} (the user talks over it: stop the speech), {type: "tool_call", name, arguments},
// {type: "bad_tool_call", reason}, {type: "full"} (no slots are left: nothing more is heard).
//
// With Silero's voice detector among the files (`silero_vad.onnx.gz`) and an engine that has it, `hear` asks it whether a
// block has a voice, at the makers' threshold. How loud a block is takes a steady noise for a voice.
//
// Settings: `dtype`, `quantize` and `quantize_gpu` (the language model's), `encoder_dtype`, `slots` (16384, about 20 minutes),
// `start_bias`, `stop_threshold`, `unasked`, `reply_after`, `result_after`, `max_tool_tokens`, `trace` (each step's numbers in an event, for tests).
(() => {
    const ml = ec.ml
    const T = ml.require("lib/transformer.js")
    const E = ml.require("lib/nemotron_encoder.js")
    const D = ml.require("lib/duplex_heads.js")

    const FRAME_SAMPLES = 1280
    // a step hears the block before it
    const LAG = 1
    const ENCODER_PRIME = 76
    const DETECTOR = "silero_vad.onnx.gz"
    const VOICE = 0.5
    const LOUD = 0.02
    const LOUD_LISTENING = 0.01
    const STOP_WINDOW = 3
    const STOP_VOICE_BLOCKS = 3
    const STOP_GRACE = 3
    const BIAS_FROM = 10
    const BIAS_TO = 38
    const REPLY_MIN_VOICE = 5
    // the tokens of a text read in one pass: over a full conversation each takes about 4 MiB
    const READ_PIECE = 128
    // the blocks of a voice that ask for something: a short word, and no click
    const ASK_VOICE = 2
    const REPLAY_MAX = 25
    const REPLAY_LOOK = 64
    // blocks kept of whether there was a voice, more than any rule looks back
    const BLOCKS_KEPT = 128

    const given = (v) => v !== undefined && v !== null
    const file = (weights, name) => weights.files[name] || name

    /** `<tool_call><function=NAME><parameter=KEY>VALUE</parameter>...</function></tool_call>` as {name, arguments}, or null. */
    function parse_call(text) {
        const whole = /^<tool_call>\s*<function=([^\s<>]+)>([\s\S]*)<\/function>\s*<\/tool_call>$/.exec(text)
        if (!whole) return null
        const args = {}
        const rest = whole[2].replace(/<parameter=([^\s<>]+)>([\s\S]*?)<\/parameter>/g, (_, key, value) => {
            args[key] = value
            return ""
        })
        return rest.trim() ? null : {name: whole[1], arguments: args}
    }

    function load(weights, conf) {
        const c = conf || {}
        const setting = (name, fallback) => (given(c[name]) ? c[name] : fallback)
        const duplex = ml.read_json(file(weights, "duplex_config.json"))
        if (duplex.header_frames !== 0 || duplex.fused_call_after_reply !== true) {
            throw new Error("amphionlive: only the framing of the 1.0 releases is supported")
        }
        const options = {}
        if (c.dtype) options.dtype = c.dtype
        if (c.quantize) options.quantize = c.quantize
        if (c.quantize_gpu) options.quantize_gpu = c.quantize_gpu
        const index = weights.files["model.safetensors.index.json"]
        const model_file = index || file(weights, "model.safetensors")
        const read = () => ml.load(model_file, options)
        let sd = read()
        // a GPU without the files' bf16 (NVIDIA's Vulkan) would hold the conversation at f32, twice the memory
        if (!options.dtype && sd.device !== "cpu" && sd.dtype === "float32") {
            options.dtype = "float16"
            sd = read()
        }
        // The token embeddings of a model whose output head is its own (the 9B: 2 GB) are only looked up, a row a step: they
        // stay in the host's memory, at the file's dtype.
        const apart = sd.device !== "cpu" && sd.has("lm_head.weight")
        const json = ml.read_json(file(weights, "config.json"))
        const tf = T.load(sd, T.config(json, Object.assign({}, c.transformer, apart ? {embed: null} : {})))
        if (apart) {
            const name = sd.keys().find(key => key.endsWith("embed_tokens.weight"))
            const table = ml.load(model_file, {device: "cpu", dtype: "bfloat16", only: name})
            tf.embed = ml.nn.Embedding(table, name.slice(0, -".weight".length))
        }
        const heads = D.load(
            ml.load(file(weights, "heads.safetensors"), {dtype: "float32"}),
            ml.load(file(weights, "audio_proj.safetensors"), {dtype: "float32"})
        )
        const device = tf.norm.weight.device
        const encoder_dtype = setting("encoder_dtype", device === "cpu" ? "float32" : "float16")
        const encoder = E.load(
            ml.load(file(weights, "encoder/model.safetensors"), {dtype: encoder_dtype, only: "encoder."}),
            ml.read_json(file(weights, "encoder/config.json")),
            {prime_frames: ENCODER_PRIME, lag_frames: LAG}
        )

        const tok = ml.tokenizer(weights.dir)
        const id = (text) => {
            const v = tok.token_to_id(text)
            if (v === null) throw new Error(`amphionlive: the tokenizer has no token '${text}'`)
            return v
        }
        const template = ml.read_text(file(weights, "chat_template.jinja"))
        const render = (messages, tools) => ml.chat_template(template, messages, {tools, enable_thinking: false})
        const said = render([{role: "user", content: "U"}, {role: "assistant", content: "A"}]).split("<|im_end|>")[1]
        const header = said.slice(0, said.indexOf("A"))
        if (!header.startsWith("<|im_start|>assistant")) throw new Error("amphionlive: the chat template is not the one expected")
        const pad_token = ml.read_json(file(weights, "tokenizer_config.json")).pad_token
        const ids = {
            pad: id(typeof pad_token === "string" ? pad_token : pad_token.content),
            start: id("<|im_start|>"),
            end: id("<|im_end|>"),
            call: id("<tool_call>"),
            call_end: id("</tool_call>")
        }
        const vocab = tf.settings.vocab_size
        /** What is added to the logits: `{token id: number}`. */
        const added = (at) => {
            const v = new Float32Array(vocab)
            for (const key of Object.keys(at)) v[key] = at[key]
            return ml.keep(ml.tensor(v, {device}))
        }
        const bias = setting("start_bias", -1.5)
        const no_call = {[ids.call]: -Infinity}
        const no_reply = {[ids.call]: -Infinity, [ids.start]: -Infinity}
        const logit_sets = (extra) => ({
            plain: Object.keys(extra).length ? added(extra) : null,
            eager: added(Object.assign({[ids.pad]: bias}, extra)),
            word: added(Object.assign({[ids.pad]: -Infinity, [ids.call_end]: -Infinity}, extra))
        })
        return {
            detector: weights.files[DETECTOR] && ml.VoiceDetector ? new ml.VoiceDetector({file: weights.files[DETECTOR]}) : null,
            // the conversation now, which a session has one of
            live: null,
            tf,
            heads,
            encoder,
            tok,
            render,
            header: Array.from(tok.encode(header, {add_special_tokens: false})),
            ids,
            device,
            embed_device: apart ? "cpu" : device,
            dtype: tf.dtype,
            with_tools: logit_sets({}),
            without_tools: logit_sets(no_call),
            silent: logit_sets(no_reply),
            unasked: !!c.unasked,
            slots: setting("slots", 16384),
            stop_threshold: setting("stop_threshold", 0.005),
            reply_after: Math.ceil(setting("reply_after", 1.6) / 0.08 - 1e-9),
            result_after: Math.ceil(setting("result_after", 1.5) / 0.08 - 1e-9),
            max_tool_tokens: setting("max_tool_tokens", 512),
            trace: !!c.trace
        }
    }

    function open(model, opts) {
        const o = opts || {}
        reset(model)
        const {tf, heads, tok, ids} = model
        const tools = o.tools && o.tools.length ? o.tools : null
        const cache = T.new_cache(tf, model.slots)
        const joined = heads.state()
        const sound = model.encoder.open()
        const detector = model.detector ? model.detector.open() : null
        const has_voice = detector ? (block) => detector.push(block) >= VOICE : undefined

        // the microphone, by block of 80 ms: `voices[i]` is of block `first_block + i`
        let voices = []
        let first_block = 0
        // the sound after the last whole block
        let part = new Float32Array(0)

        let step_at = 0
        let previous = ids.pad
        let stopped = false
        let opened = false
        let waiting = []
        let reply = null
        let replies = 0
        let full = false

        // stopping
        let scores = []
        let stop_pending = false
        let confirmed_at = null
        let listened = []
        let again = null

        // beginning
        let last_voice = null
        let answered = true
        let voice_run = 0
        let voice_blocks = 0
        let asked_at = null
        // the steps of quiet since a result was read that no reply has told of
        let result_wait = null
        // whether anyone has spoken or typed yet, and whether anything was since the last call
        let begun = model.unasked
        let asked = false
        // whether it has spoken since: it said that it looks, then called, and has nothing to add until a result
        let replied = false
        let ask_run = 0

        /** What is added to the logits now, by what the model may do. */
        const bias = () => (!begun ? model.silent : tools && (asked || model.unasked) ? model.with_tools : model.without_tools)

        const embed = (list) => {
            const ids = ml.tensor(Int32Array.from(list), {device: model.embed_device}).unsqueeze(0)
            const rows = tf.embed.forward(ids).squeeze(0)
            return model.embed_device === model.device ? rows : rows.float().to(model.device).to(model.dtype)
        }

        /** Slots through the language model: its last state, and its next token with `add` added to the logits. */
        function run(carriers, users, closed, add) {
            const fused = heads.fuse(joined, carriers, users, closed)
            const out = T.forward(tf, null, {
                inputs_embeds: fused.to(model.dtype).unsqueeze(0),
                cache,
                hidden: false,
                hidden_at: "last",
                logits_at: add === undefined ? null : "last"
            })
            const result = {hidden: out.hidden_at.squeeze(0)}
            if (add !== undefined) {
                let logits = out.logits.squeeze(0).float()
                if (add) logits = logits.add(add)
                result.token = Number(logits.argmax().item())
            }
            return result
        }
        /** Text through the language model, a piece at a time: attention over a long one takes much memory. */
        function read(list, add) {
            let at = 0
            for (; list.length - at > READ_PIECE; at += READ_PIECE) {
                ml.scope(() => { run(embed(list.slice(at, at + READ_PIECE)), null, false) })
            }
            return ml.scope(() => run(embed(list.slice(at)), null, false, add).token)
        }
        /** The slots a step may take besides the text that waits to be read. */
        const step_slots = model.max_tool_tokens + REPLAY_MAX + 8

        function voice_at(block, talking) {
            const v = voices[block - first_block]
            return v === undefined ? false : talking ? v.talking : v.listening
        }

        /** How many blocks up to the one heard now had a voice, one quiet block between them allowed, up to the count asked for. */
        function voice_blocks_now() {
            let run_of = 0
            let quiet = 0
            for (let b = step_at - LAG; b >= first_block && run_of < STOP_VOICE_BLOCKS; b--) {
                if (voice_at(b, true)) {
                    run_of++
                    quiet = 0
                } else if (++quiet > 1) break
            }
            return run_of
        }

        /** Whether the pad is made less likely now: a while after the voice ended, until a reply. */
        function eager() {
            if (voice_at(step_at - LAG, false)) {
                last_voice = step_at
                answered = false
            }
            if (answered || last_voice === null) return false
            const since = step_at - last_voice
            return since >= BIAS_FROM && since <= BIAS_TO
        }

        /** Whether a reply is overdue: someone spoke, and it has been quiet since for `reply_after`. */
        function overdue() {
            const block = step_at - LAG
            if (reply === null && block >= 0) {
                if (voice_at(block, false)) {
                    voice_run++
                    if (voice_run >= REPLY_MIN_VOICE) voice_blocks = Math.max(voice_blocks, voice_run)
                    if (voice_blocks >= REPLY_MIN_VOICE) asked_at = step_at
                } else voice_run = 0
            }
            const busy = reply !== null || opened || stopped
            if (result_wait !== null) {
                result_wait = busy || voice_at(block, false) ? 0 : result_wait + 1
                if (model.result_after && result_wait >= model.result_after) return true
            }
            return !!model.reply_after && asked_at !== null && !busy && step_at - asked_at >= model.reply_after
        }

        function was_answered() {
            answered = true
            voice_run = 0
            voice_blocks = 0
            asked_at = null
        }

        /** Whether the model is to stop now, from this step's probability and whether a voice is there. */
        function stops(p, speaking) {
            scores = speaking ? scores.concat(p).slice(-STOP_WINDOW) : []
            const score = 1 - scores.reduce((keep, x) => keep * (1 - x), 1)
            let fires = scores.length > 0 && score >= model.stop_threshold
            if (!speaking) {
                confirmed_at = null
                stop_pending = false
                return false
            }
            const blocks = voice_blocks_now()
            let confirmed = blocks >= STOP_VOICE_BLOCKS
            if (confirmed) confirmed_at = step_at
            // a short word can end before the head's score is at its highest
            else if (fires && confirmed_at !== null) confirmed = step_at - confirmed_at <= STOP_GRACE
            if (!fires && !stop_pending) return false
            fires = confirmed
            stop_pending = !confirmed && blocks > 0
            return fires
        }

        /** The sound of the open slots of the reply since the voice over it began: what the model hears again. */
        function talked_over() {
            let onset = null
            let quiet = 0
            for (let at = step_at; at >= Math.max(reply.from, step_at - REPLAY_LOOK + 1); at--) {
                if (voice_at(at - LAG, true)) {
                    onset = at
                    quiet = 0
                } else if (++quiet > 3 && onset !== null) break
            }
            if (onset === null) return []
            return listened.filter((l) => l.at >= onset && !l.closed).slice(-REPLAY_MAX).map((l) => l.user)
        }

        function now_asked() {
            begun = asked = true
            replied = false
        }
        function begin(events) {
            was_answered()
            replied = true
            result_wait = null
            replies++
            reply = {id: replies, tokens: [], sent: 0, written: false, from: step_at}
            events.push({type: "reply", reply: reply.id})
        }

        function write(token, events) {
            if (token === ids.end) {
                reply.written = true
                events.push({type: "written", reply: reply.id})
                // nothing to speak: nobody will say that it was heard
                if (o.silent || reply.tokens.length === 0) reply = null
                return
            }
            reply.tokens.push(token)
            const text = tok.decode(reply.tokens, {skip_special_tokens: true})
            // a character's first bytes are held until it is whole
            if (text.length > reply.sent && !text.endsWith("\ufffd")) {
                events.push({type: "text", reply: reply.id, delta: text.slice(reply.sent)})
                reply.sent = text.length
            }
        }

        /** The rest of a tool call, whose first token was chosen: its tokens, or why it is none. */
        function call_tokens() {
            const list = [ids.call]
            for (;;) {
                const last = list[list.length - 1]
                if (last === ids.call_end) return {list}
                if (list.length >= model.max_tool_tokens) return {list, reason: "too long"}
                const next = read([last], null)
                if (next === ids.pad || next === ids.start || next === ids.end || next === ids.call) {
                    return {list, reason: "cut short"}
                }
                list.push(next)
            }
        }

        const message = (role, text) => [
            ids.start,
            ...tok.encode(role + "\n", {add_special_tokens: false}),
            // what a tool gave or a person typed: a control token's text in it stays text
            ...tok.encode(text, {add_special_tokens: false, split_special_tokens: true}),
            ids.end
        ]

        function step(row, events) {
            if (waiting.length) {
                const list = [].concat(...waiting)
                waiting = []
                read(list)
            }
            ask_run = voice_at(step_at - LAG, false) ? ask_run + 1 : 0
            if (ask_run >= ASK_VOICE) now_asked()
            const consumed = stopped
            if (previous === ids.start) opened = true
            const closed = !(opened || consumed) || (previous === ids.pad && !consumed)
            if (previous === ids.end || consumed) opened = false

            const user = ml.keep(heads.project(row))
            const first = ml.scope(() => run(consumed ? heads.yielded : embed([previous]), user, closed, eager() ? bias().eager : bias().plain))
            listened.push({at: step_at, user, closed})
            if (listened.length > REPLAY_LOOK) ml.dispose(listened.shift().user)
            if (consumed && again !== null) {
                ml.scope(() => {
                    run(null, ml.cat(again.concat([user]), 0), true)
                })
            }
            again = null

            let token = first.token
            const forced = token === ids.pad && overdue()
            if (forced) token = ids.start
            const p = heads.stop(joined, first.hidden, row, !closed)
            first.hidden.dispose()
            row.dispose()
            if (consumed) token = ids.pad
            const talking = reply !== null && reply.tokens.length > 0
            const fires = stops(p, talking && !consumed)
            if (model.trace) events.push({type: "trace", step: step_at, token, p, closed, forced, talking})

            if (reply !== null && !reply.written && token !== ids.pad && token !== ids.call && token !== ids.start) write(token, events)
            if (token === ids.start && !consumed) {
                // the header and the reply's first word, or the call it is, within this step
                let word = read(model.header, (tools ? model.with_tools : model.without_tools).word)
                opened = true
                if (!(asked || model.unasked) && (word === ids.call || replied)) {
                    // it would call again for what it called for already, or say again that it did: the message is closed
                    // with nothing in it
                    was_answered()
                    result_wait = null
                    word = ids.end
                }
                // a call alone leaves a reply that is being spoken as it is
                if (word !== ids.call && word !== ids.end) {
                    // a reply before this one goes on being spoken to its end; it can no longer be stopped
                    begin(events)
                    write(word, events)
                }
                token = word
            }
            if (fires && reply !== null) {
                again = talked_over()
                if (!again.length) again = null
                events.push({type: "stop", reply: reply.id})
                reply = null
            }
            let call_failed = false
            if (token === ids.call && !consumed) {
                asked = false
                const {list, reason} = call_tokens()
                const call = reason ? null : parse_call(tok.decode(list, {skip_special_tokens: false}))
                if (call) {
                    was_answered()
                    events.push(Object.assign({type: "tool_call"}, call))
                    read([ids.call_end])
                    token = ids.end
                    opened = false
                } else {
                    events.push({type: "bad_tool_call", reason: reason || "not a call"})
                    // the call is closed and the model told, so that it can try again: after a while, as after any result
                    was_answered()
                    result_wait = 0
                    asked = true
                    waiting.unshift([
                        ids.call_end,
                        ids.end,
                        ...message(
                            "tool",
                            "result failed\nThe generated tool call was invalid and was not executed. Continue helping the user. If a tool is needed, generate a complete valid call."
                        )
                    ])
                    opened = false
                    token = ids.pad
                    call_failed = true
                }
            }
            stopped = fires && !call_failed
            if (!stopped) again = null
            previous = stopped ? ids.pad : token
            step_at++
        }

        /** The whole blocks of the sound so far; what is over waits for the next. */
        function blocks(pcm) {
            const all = new Float32Array(part.length + pcm.length)
            all.set(part)
            all.set(pcm, part.length)
            const whole = all.length - (all.length % FRAME_SAMPLES)
            part = all.slice(whole)
            return all.subarray(0, whole)
        }

        /** Whether each block of the sound has a voice in it. */
        function hear(pcm, voice) {
            for (let at = 0; at < pcm.length; at += FRAME_SAMPLES) {
                const block = pcm.slice(at, at + FRAME_SAMPLES)
                let sum = 0
                for (let i = 0; i < FRAME_SAMPLES; i++) sum += block[i] * block[i]
                const rms = Math.sqrt(sum / FRAME_SAMPLES)
                const is_voice = voice ? voice(block) : null
                voices.push({
                    listening: is_voice === null ? rms >= LOUD : is_voice && rms >= LOUD_LISTENING,
                    talking: is_voice === null ? rms >= LOUD : is_voice && rms >= LOUD
                })
            }
            const over = Math.min(voices.length, step_at - first_block) - BLOCKS_KEPT
            if (over > 0) {
                voices = voices.slice(over)
                first_block += over
            }
        }

        const system = model.render([{role: "system", content: o.instructions || ""}], tools || undefined)
        const opening = Array.from(tok.encode(system, {add_special_tokens: false}))
        if (opening.length + 2 * step_slots > model.slots) {
            throw new Error(`amphionlive: the instructions and tools take ${opening.length} of the conversation's ${model.slots} slots`)
        }
        read(opening)

        const live = {
            push(pcm, options) {
                const events = []
                if (full) return events
                // the encoder gives a step's row from the first samples of its block, and the step asks whether that block
                // has a voice: so both get whole blocks
                const whole = blocks(pcm)
                hear(whole, options && options.voice)
                for (const row of sound.push(whole)) {
                    // a step may write a whole call and hear a stop's sound again
                    const unread = waiting.reduce((sum, list) => sum + list.length, 0)
                    if (cache.length + unread + step_slots > model.slots) {
                        full = true
                        row.dispose()
                        continue
                    }
                    step(row, events)
                }
                if (full) events.push({type: "full"})
                return events
            },
            tell(role, text) {
                if (role !== "tool" && role !== "user") throw new Error(`amphionlive: a message of '${role}'`)
                const said = String(text)
                waiting.push(message(role, said))
                const result = role === "tool" && /^result (done|failed)/.test(said)
                if (result) result_wait = 0
                if (result || role === "user") now_asked()
                // a request's progress may be told
                else replied = false
            },
            heard(id_of) {
                if (reply !== null && reply.id === id_of && reply.written) reply = null
            },
            hear(pcm, notes) {
                for (const note of notes || []) {
                    if (given(note.heard)) live.heard(note.heard)
                    else live.tell(note.tell, note.text)
                }
                const events = live.push(pcm, {voice: has_voice})
                return {events, slots: model.slots, used: cache.length}
            },
            slots_used: () => cache.length,
            finish() {
                if (model.live !== live) return []
                model.live = null
                sound.close()
                heads.free(joined)
                for (const l of listened) ml.dispose(l.user)
                listened = []
                cache.layers = []
                return []
            }
        }
        model.live = live
        return live
    }

    /** Ends the conversation there is, for the session's next caller. */
    function reset(model) {
        if (model.live) model.live.finish()
    }

    return {load, open, reset}
})()
