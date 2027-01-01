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

// MiniCPM-o 5.5 as a chat model that sees and hears: a chat catalog script (the chat contract: docs/ai/Built-In-Models.md,
// "Chat models"). Its language model is a Qwen3.5 MoE, which `qwen4.js` runs, with all that script has: conversations kept
// and parked, several at once, tools. `lib/minicpm_o.js` makes tokens of what is no text.
//
// The files, by their names: `*vision*.gguf` or `mmproj*.gguf` (optional: without it, or with the setting `vision` false,
// it sees no pictures), `*audio*.gguf` (optional: without it it hears nothing), and the language model's.
//
// Settings: `qwen4.js`'s, and
//   encoder_device   where the two encoders are: auto (default: the model's first device) or cpu, which takes seconds for
//                    a picture and leaves the GPU the 1.7 GB
//   slices           the most slices a picture is seen in beside its whole (9): 1 sees it whole only, in fewer tokens
//
// A message's content may be a list of parts, joined by a new line each, whose files are the request's by their places:
//   {type: "text", text}, {type: "image", image: 0}
//   {type: "audio", audio: 1}                          a WAV or Ogg Opus file
//   {type: "video", frames: [2, 3, 4], audio: 5, every: 1}   a video's frames, one each `every` seconds, and its sound
(() => {
const C = ec.ml.require("lib/chat_text.js")
const M = ec.ml.require("lib/minicpm_o.js")
const Q = ec.ml.require("qwen4.js")

const KINDS = ["image", "audio", "video"]

// the voice's files, by their names, and about the room it needs on the GPU: its weights and its work
const VOICE = {speech: /tts/i, encoder: /(^|[/])encoder/i, flow: /flow_matching/i, extra: /flow_extra/i, vocoder: /hift/i, prompt: /prompt_cache/i}
const VOICE_ROOM = 2560 * 1048576

function load(weights, conf) {
    const c = conf || {}
    const files = weights.files || {}
    const all = Object.keys(files).filter(n => n.endsWith(".gguf"))
    const parts = Object.keys(VOICE).map(part => [part, all.find(n => VOICE[part].test(n))])
    const names = all.filter(n => !parts.some(([, name]) => name === n))
    const vision = names.find(n => /mmproj|vision/i.test(n))
    const audio = names.find(n => /audio/i.test(n))
    const body = names.find(n => n !== vision && n !== audio)
    if (!body) throw new Error(`minicpm_o: no language model among ${names.join(", ")}`)
    const cpu = c.encoder_device === "cpu"
    const device = cpu ? "cpu" : c.device || ec.ml.devices().find(d => d.default).name
    // half precision keeps 0.999 of an embedding's direction, in half the memory
    const dtype = device === "cpu" ? "float32" : "float16"
    const encoders = M.load(
        {vision: c.vision === false ? null : vision && files[vision], audio: audio && files[audio]},
        {device, vision_dtype: dtype, audio_dtype: dtype}
    )
    // the plan counts what is free once they are there; this is for their work
    const room = device === "cpu" ? {} : {reserve_mb: Math.max(1024, c.reserve_mb || 0)}
    // a live conversation has one to itself until it ends
    if (audio) room.contexts_least = 2
    const only = Object.assign({}, weights, {files: {[body]: files[body]}})
    const model = Q.load(only, Object.assign({}, c, room), senses_of(encoders, device, C.pick("slices", {}, c, 9)))
    model.encoders = encoders
    // loaded with the first conversation it is spoken to in
    model.voice = null
    model.voice_files = parts.every(([, name]) => name) ? Object.fromEntries(parts.map(([part, name]) => [part, files[name]])) : null
    return model
}

// Its voice, loaded with the first conversation it speaks in.
function voice_of(model) {
    if (model.voice || !model.voice_files) return model.voice
    const device = model.senses.device
    // the model fills its GPUs: some of its layers' experts go to RAM where there is no room beside it
    if (device !== "cpu") Q.make_room(model, device, VOICE_ROOM)
    const dtype = device === "cpu" ? "float32" : "float16"
    const voice = ec.ml.require("lib/minicpm_voice.js").load(model.voice_files, {device, flow_dtype: dtype, speech_dtype: dtype})
    if (device !== "cpu") model.senses.bytes += voice.bytes
    model.voice = voice
    // what a GPU compiles and lays out at a first word is done before one is said
    const words = Array.from(model.tok.encode("Hello there.", {add_special_tokens: false}))
    ec.ml.scope(() => voice.turn({seed: 1}).say(words, ec.ml.zeros([words.length, 2048], {dtype: "float32", device: "cpu"}), true))
    return voice
}

// A live conversation: `lib/minicpm_live.js`, which has the options and what it gives. It takes one of the contexts.
function open(model, options) {
    const {ctx, back} = Q.lend(model)
    try {
        const voice = options && options.silent ? null : voice_of(model)
        const parts = {ctx, back, tok: model.tok, q: model.q, encoders: model.encoders, voice, slices: model.senses.slices}
        return ec.ml.require("lib/minicpm_live.js").open(parts, options)
    } catch (e) {
        back()
        throw e
    }
}

function senses_of(encoders, device, slices) {
    const refused = why => new Error(`image refused: ${why}`)
    const unheard = why => new Error(`request refused: ${why}`)
    // the seconds a token took on a CPU, the last time
    let pace = null

    const is_part = part => !!part && KINDS.includes(part.type)

    function parts(messages) {
        const found = []
        for (const m of messages) if (m && Array.isArray(m.content)) found.push(...m.content.filter(is_part))
        if (!encoders.sees && found.some(p => p.type !== "audio")) throw refused("the model was loaded with no vision tower")
        if (!encoders.hears && found.some(p => p.type === "audio" || C.given(p.audio)))
            throw unheard("the model was loaded with no audio encoder, so it hears no sound")
        return found
    }

    // What `read` gives, its turns timed on a CPU.
    function timed(made) {
        if (device !== "cpu") return made
        const tokens = made.spans.reduce((n, s) => n + s.tokens, 0)
        let spent = 0
        let done = false
        const run = ms => {
            if (done) return true
            const from = Date.now()
            done = made.run(ms)
            spent += Date.now() - from
            if (done) pace = spent / 1000 / tokens
            return done
        }
        return Object.assign({}, made, {run})
    }

    function read(part, files) {
        const file = (at, what) => {
            const bytes = Number.isInteger(at) && Array.isArray(files) ? files[at] : null
            if (!bytes) throw refused(`the request has no ${what} ${at}`)
            return bytes
        }
        if (part.type === "audio") return timed(encoders.sound(file(part.audio, "sound")))
        try {
            if (part.type === "image") return timed(Object.assign(encoders.picture(file(part.image, "image"), {slices}), {numbered: true}))
            if (!Array.isArray(part.frames) || !part.frames.length) throw refused("a video has no frames")
            const sound = C.given(part.audio) ? file(part.audio, "sound") : null
            return timed(encoders.video(part.frames.map(at => file(at, "image")), sound, {every: part.every}))
        } catch (e) {
            const said = String((e && e.message) || e)
            const at = said.indexOf("image refused: ")
            throw at < 0 || part.type !== "image" ? e : refused(`image ${part.image + 1}: ${said.slice(at + 15)}`)
        }
    }

    // Each part a mark in its message's text, which no text of the messages can hold: it is drawn for this call.
    function mark(messages) {
        const key = `${Date.now().toString(36)}${Math.random().toString(36).slice(2)}${Math.random().toString(36).slice(2)}`
        let n = 0
        const text_of = part => (is_part(part) ? `{{${key}:${n++}}}` : typeof part === "string" ? part : (part && part.text) || "")
        const marked = messages.map(m => {
            if (!m || !Array.isArray(m.content) || !m.content.some(is_part)) return m
            return Object.assign({}, m, {content: m.content.map(text_of).join("\n")})
        })
        return {messages: marked, key, count: n}
    }

    function expand(text, {key, count}, read) {
        const pieces = text.split(new RegExp(`\\{\\{${key}:(\\d+)\\}\\}`))
        let pictures = 0
        const seen = []
        for (let i = 1; i < pieces.length; i += 2) {
            const one = read[Number(pieces[i])]
            seen.push(Number(pieces[i]))
            pieces[i] = one.text(one.numbered ? pictures++ : undefined)
        }
        if (seen.length !== count || seen.some((n, i) => n !== i))
            throw new Error(`minicpm_o: the prompt has ${seen.length} of the messages' ${count} pictures and sounds`)
        return pieces.join("")
    }

    let marks = null
    // Where each span is: a picture from its <image>, a sound past its <|audio_start|>.
    function place(ids, read) {
        const spans = read.flatMap(one => one.spans.map(span => ({span, read: one})))
        const found = []
        ids.forEach((id, i) => {
            if (id === marks.image) found.push(i)
            else if (id === marks.audio) found.push(i + 1)
        })
        if (found.length !== spans.length)
            throw new Error(`minicpm_o: the prompt has places for ${found.length} pictures and sounds, not ${spans.length}`)
        return spans.map((s, i) => Object.assign({start: found[i]}, s))
    }

    return {
        token: encoders.token,
        // the most a live picture is seen in: a tower on the CPU takes seconds for more than one
        slices: device === "cpu" ? 1 : slices,
        // it ends its answer to a voice as if it spoke it
        silent: ["<|tts_bos|>", "<|tts_eos|>"],
        parts,
        read,
        mark,
        expand,
        place,
        ready: tok => {
            marks = {image: tok.token_to_id("<image>"), audio: tok.token_to_id("<|audio_start|>")}
        },
        seconds: tokens => (pace === null ? null : pace * tokens),
        vision: encoders.sees ? `on ${device}` : null,
        bytes: device === "cpu" ? 0 : encoders.bytes,
        device
    }
}

// `hears`: it takes messages with sound and video, which are refused for another script
return Object.assign({}, Q, {load, open, hears: true})
})()
