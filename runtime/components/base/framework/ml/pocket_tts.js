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
// Pocket TTS, mode `tts`: text to speech in six languages, a model each, on a CPU too weak for Qwen3-TTS
// (plans/ML-Helper-Initial.md). The model is `ec.ml.PocketTts`; this holds its config, which its publisher gives in the
// source of their package and not with the weights, and prepares the text as that package does.
//
// - The text is cut into pieces of whole sentences of at most `max_tokens`, as the model was trained on single sentences and
//   skips words in a long one; a longer sentence is cut at its commas, then between words. Each piece starts with a capital
//   and ends with a sentence's mark: without one the last word is often said twice. Characters the model never saw are
//   replaced (`REPLACE`), and numbers are put in words (lib/spoken_numbers.js), as outside English it cannot say digits.
// - `speak` streams 24 kHz audio, a frame of 80 ms at a time: `onFrame(pcm, {frame, start, end})`, start and end in seconds.
//   An `onFrame` that answers false stops it.
// - `rate`: a call's rate is not supported, as with Qwen3-TTS: it is logged, and the speech keeps the model's pace.
// - A voice is what the model keeps after hearing it, about 6 MB a voice and other for each language's model, loaded when it
//   is first used. The catalog has only voices whose licence allows commercial use: not `cosette` and `jean`, which are
//   CC BY-NC, nor `juergen` and `rafael`, whose source is not given. There is no voice cloning.
//
// Settings (the catalog's `settings`, a call's options over them): `model_language` (en: the language of the model's files),
// `voice` (the first of its files), `temperature` (0.3), `seed` (42, so a text sounds the same each time), `max_tokens` (50),
// `quantize` (`q8_0` halves the memory; with it speech takes two to four times as long on a CPU with AVX-512).
(() => {
    const N = ec.ml.require("lib/spoken_numbers.js")

    // The config of the 100M models, the same for each language (pocket_tts/config/<language>.yaml), by the names of
    // ptts's config.json. ptts does not count the current position in the codec's context of 250, hence 249.
    const CONFIG = {
        flow_lm: {
            d_model: 1024, num_heads: 16, num_layers: 6, dim_feedforward: 4096, max_period: 10000, n_bins: 4000,
            lut_dim: 1024, flow_dim: 512, flow_depth: 6, ldim: 32
        },
        mimi: {
            channels: 1, sample_rate: 24000, frame_rate: 12.5, dimension: 512, quantizer_dimension: 32,
            quantizer_output_dimension: 512, n_filters: 64, n_residual_layers: 1, ratios: [6, 5, 4], kernel_size: 7,
            last_kernel_size: 3, residual_kernel_size: 3, dilation_base: 2, compress: 2, transformer_d_model: 512,
            transformer_num_heads: 8, transformer_num_layers: 2, transformer_layer_scale: 0.01, transformer_context: 249,
            transformer_max_period: 10000, transformer_dim_feedforward: 2048, inner_dim: 32
        },
        lsd_decode_steps: 1,
        eos_threshold: -4,
        model_id: null
    }

    const VOICES = {
        alba: {language: "en", gender: "female"},
        anna: {language: "en", gender: "female"},
        caro_davy: {language: "en", gender: "female"},
        mary: {language: "en", gender: "female"},
        bill_boerst: {language: "en", gender: "male"},
        charles: {language: "en", gender: "male"},
        paul: {language: "en", gender: "male"},
        peter_yearsley: {language: "en", gender: "male"},
        estelle: {language: "fr", gender: "female"},
        lola: {language: "es", gender: "female"},
        giovanni: {language: "it", gender: "male"}
    }

    const APOSTROPHES = {"’": "'", "‘": "'"}
    const NO_QUOTES = {'"': "", "“": "", "”": "", "„": "", "«": "", "»": "", "(": "", ")": "", "[": "", "]": "", "–": ","}
    // By the model's language: what stands for each character missing from its training text.
    const REPLACE = {
        en: Object.assign({"“": '"', "”": '"'}, APOSTROPHES),
        fr: Object.assign({":": ",", ";": ","}, NO_QUOTES, APOSTROPHES),
        de: Object.assign({"—": ",", ";": ","}, NO_QUOTES, APOSTROPHES),
        es: Object.assign({"¡": "", "¿": ""}, NO_QUOTES, APOSTROPHES),
        it: Object.assign({}, NO_QUOTES, APOSTROPHES),
        pt: Object.assign({}, NO_QUOTES, APOSTROPHES)
    }

    // A full stop after one of these, or after an initial, ends no sentence.
    const ABBREVIATION = /(^|\s)(\p{Lu}|mrs?|ms|dr|dra|prof|rev|vs|e\.g|i\.e|mm|sra?|srta|sig|dott)\.$/iu
    const CLOSERS = "\"'”’)\\]»"

    const pick = (...values) => values.find((v) => v !== undefined && v !== null && v !== "")

    /** The text in words and characters the model knows, in paragraphs. */
    function known(text, language) {
        const replace = REPLACE[language] || REPLACE.en
        return Array.from(N.spoken(text, language), (c) => (replace[c] === undefined ? c : replace[c])).join("")
            .split(/\n\s*\n/)
            // a quote taken out after a sentence's mark can leave `Hi?, she said`
            .map((p) => p.replace(/\s+/g, " ").replace(/([!?…])\s*[,;:]/g, "$1").trim())
            .filter((p) => /[\p{L}\p{N}]/u.test(p))
    }

    /** A paragraph's sentences. */
    function sentences(paragraph) {
        const out = []
        for (const part of paragraph.split(new RegExp(`(?<=[.!?…][${CLOSERS}]*)\\s+`, "u"))) {
            const last = out[out.length - 1]
            if (last !== undefined && ABBREVIATION.test(last)) out[out.length - 1] = `${last} ${part}`
            else out.push(part)
        }
        return out
    }

    /** `parts` joined with spaces into as few texts as hold at most `most` tokens each; one part over it stays alone. */
    function grouped(tts, parts, most) {
        const out = []
        let count = 0
        for (const part of parts) {
            const n = tts.count_tokens(part)
            if (out.length && count + n <= most) {
                out[out.length - 1] += ` ${part}`
                count += n
            } else {
                out.push(part)
                count = n
            }
        }
        return out
    }

    /** The pieces a text is said in. */
    function pieces(tts, text, language, most) {
        const over = (part) => tts.count_tokens(part) > most
        const out = []
        for (const paragraph of known(text, language)) {
            const parts = sentences(paragraph).flatMap((s) => {
                if (!over(s)) return [s]
                return grouped(tts, s.split(/(?<=[,;:])\s+/), most).flatMap((c) => (over(c) ? grouped(tts, c.split(" "), most) : [c]))
            })
            out.push(...grouped(tts, parts, most))
        }
        return out.map(ended)
    }

    /** A piece starting with a capital and ending with a sentence's mark. */
    function ended(piece) {
        const text = piece.replace(/^([^\p{L}\p{N}]*)(\p{L})/u, (all, before, first) => before + first.toUpperCase())
        const [, body, closers] = text.match(new RegExp(`^(.*?)([${CLOSERS}\\s]*)$`, "su"))
        if (/[.!?…]$/.test(body)) return text
        return `${body.replace(/[\s,;:–—-]+$/, "")}.${closers.trim()}`
    }

    return {
        pieces,
        load(weights, conf) {
            if (!ec.ml.PocketTts) throw new Error("this build of the engine has no Pocket TTS (moqui-ml's small-speech feature)")
            const c = conf || {}
            const file = (end) => {
                const found = Object.keys(weights.files).find((name) => name.endsWith(end))
                if (!found) throw new Error(`pocket_tts: the model has no ${end}`)
                return found
            }
            const files = {}
            for (const name of Object.keys(weights.files)) {
                const [, voice] = name.match(/embeddings\/([^/]+)\.safetensors$/) || []
                if (voice) files[voice] = name
            }
            const voices = Object.keys(files)
            if (!voices.length) throw new Error("pocket_tts: the model has no voices")
            const tts = new ec.ml.PocketTts({
                weights: file("model.safetensors"),
                tokenizer: file("tokenizer.json"),
                config: CONFIG,
                quantize: c.quantize
            })
            return {tts, voices, files, loaded: new Set(), conf: c, language: pick(c.model_language, "en")}
        },
        voices: (model) => model.voices.map((id) => {
            const known = VOICES[id] || {}
            const name = id.split("_").map((part) => part[0].toUpperCase() + part.slice(1)).join(" ")
            return {id, name, language: known.language || model.language, languages: [model.language], gender: known.gender}
        }),
        speak(model, text, opts, onFrame) {
            const o = opts || {}
            const c = model.conf
            const voice = String(pick(o.voice, c.voice, model.voices[0])).toLowerCase()
            if (!model.voices.includes(voice)) {
                throw new Error(`request refused: the model has no voice '${voice}' (the voices are ${model.voices.join(", ")})`)
            }
            const language = String(pick(o.language, "auto")).toLowerCase()
            if (language !== "auto" && language.split(/[-_]/)[0] !== model.language) {
                ec.logger.info(`pocket_tts: asked to speak '${language}'; this model speaks '${model.language}' alone`)
            }
            if (pick(o.rate, 1) !== 1) ec.logger.info(`pocket_tts: a rate of ${o.rate} is not supported; the model's own pace is kept`)
            const started = Date.now()
            if (!model.loaded.has(voice)) {
                model.tts.add_voice(voice, model.files[voice])
                model.loaded.add(voice)
            }
            const rate = model.tts.sample_rate
            let first = null
            let frame = 0
            let at = 0
            let reason = "empty"
            const parts = pieces(model.tts, text, model.language, pick(o.max_tokens, c.max_tokens, 50))
            for (const part of parts) {
                const how = {
                    voice,
                    temperature: pick(o.temperature, c.temperature),
                    seed: pick(o.seed, c.seed),
                    // the package's: a short text needs longer to fade out
                    frames_after_end: part.split(" ").length <= 4 ? 5 : 3
                }
                reason = model.tts.speak(part, how, (pcm) => {
                    if (first === null) first = Date.now() - started
                    const start = at / rate
                    at += pcm.length
                    return onFrame(pcm, {frame: frame++, start, end: at / rate})
                })
                if (reason === "max_frames") ec.logger.warn(`pocket_tts: a text of ${part.length} characters was cut off, as the model gave it no end`)
                if (reason === "stopped") break
            }
            return {
                frames: frame,
                stopped: reason === "stopped",
                reason,
                pieces: parts.length,
                seconds: at / rate,
                first_audio_ms: first,
                total_ms: Date.now() - started
            }
        }
    }
})()
