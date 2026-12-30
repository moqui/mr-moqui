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
// TinyASR, mode `stt`: speech to text on a CPU too weak for Qwen3-ASR (plans/ML-Helper-Initial.md). The recognizer, the
// voice activity detector and the language detector are `ec.ml.TinyAsr`, TinyASR's own code in Rust; this gives them the
// contract's shape.
//
// - It recognizes in one language at a time, of those of its pack. A language the caller names is used, as an ISO code with
//   or without a region (`en`, `en-US`) or its English name; one the pack does not have is refused, as the words would be
//   nonsense. With none named, the language detector picks one of the pack's by the first 30 s of speech, and speech in
//   another language comes out as words of one of these.
// - `transcribe` gives a segment for each piece the recognizer cuts, a sentence or a few (at most about 20 s), with its
//   words' times. A recording with no speech has no segments and no language.
// - A stream (`open`, for `transcribe-live`) commits a sentence when its speaker has ended it, and its text so far has the
//   words after that, which may still change. With no language named it holds the audio until it has heard enough to tell
//   (`detect_ms` of audio, and more while the detector is unsure), then hears what it held. A push of no audio gives the
//   text as it is.
//
// Settings (the catalog's `settings`, a call's options over them): `language` (none: detected), `beam` (4; 1 is the
// fastest), `live_beam` (1), `low_cpu` (true: a stream spends less on words that may still change), `phrases` (a list of
// names and words to expect), `detect_ms` (2000).
(() => {
    const RATE = 16000
    const NAMES = {english: "en", spanish: "es", italian: "it", portuguese: "pt"}
    // A stream takes the detector's word at this probability, or after this many tries whatever it says.
    const SURE = 0.6
    const TRIES = 3
    // Audio with no speech yet that a stream holds before it lets the start of it go.
    const MAX_HELD = 30 * RATE

    const pick = (...values) => values.find((v) => v !== undefined && v !== null && v !== "")

    /** A language as the pack's own code, or none when none is asked for. */
    function language_of(model, asked) {
        if (!asked || asked === "auto") return null
        const text = String(asked).trim().toLowerCase()
        const plain = NAMES[text] || text.split(/[-_]/)[0]
        const found = model.languages.find((l) => l.toLowerCase() === text) ||
            model.languages.find((l) => l.toLowerCase().split(/[-_]/)[0] === plain)
        if (!found) throw new Error(`request refused: the model does not know the language '${asked}' (it knows ${model.languages.join(", ")})`)
        return found
    }

    function options(model, opts) {
        const o = opts || {}
        const c = model.conf
        return {
            language: language_of(model, pick(o.language, c.language)),
            phrases: pick(c.phrases, []),
            beam: pick(o.beam, c.beam, 4),
            live_beam: pick(o.beam, c.live_beam, 1),
            low_cpu: pick(c.low_cpu, true) !== false
        }
    }

    /** The text of some words: each after a space, but for one that joins the word before it. */
    const text_of = (words) => words.reduce((text, w) => text + (text && !w.join ? " " : "") + w.text, "")

    /** Some words as a segment, `offset` seconds added to their times. */
    const segment = (words, offset, language) => ({
        start: words[0].start + offset,
        end: words[words.length - 1].end + offset,
        text: text_of(words),
        words: words.map((w) => ({start: w.start + offset, end: w.end + offset, text: w.text})),
        language
    })

    const transcript = (segments, language) => ({
        language: segments.length ? language : null,
        segments,
        text: segments.map((s) => s.text).join(" ")
    })

    function transcribe(model, pcm, opts) {
        const how = options(model, opts)
        if (!how.language) {
            const found = model.asr.detect(pcm)
            if (!found) return transcript([], null)
            how.language = found.language
        }
        const segments = []
        model.asr.transcribe(pcm, {language: how.language, beam: how.beam, phrases: how.phrases}, (words) => {
            if (words.length) segments.push(segment(words, 0, how.language))
        })
        return transcript(segments, how.language)
    }

    function open(model, opts) {
        const how = options(model, opts)
        const s = {live: null, held: [], length: 0, offset: 0, tried_at: 0, tries: 0, committed: [], open: []}

        const start = () => {
            s.live = model.asr.open({language: how.language, beam: how.live_beam, phrases: how.phrases, low_cpu: how.low_cpu})
        }

        /** Takes what a push or the end changed; whether it changed anything. */
        function take(heard) {
            for (const words of heard.committed) s.committed.push(segment(words, s.offset, how.language))
            if (heard.open) s.open = heard.open
            else if (heard.committed.length) s.open = []
            return heard.committed.length > 0 || heard.open !== null
        }

        /** The audio held, as one array. */
        function held() {
            if (s.held.length === 1) return s.held[0]
            const all = new Float32Array(s.length)
            let at = 0
            for (const pcm of s.held) {
                all.set(pcm, at)
                at += pcm.length
            }
            s.held = [all]
            return all
        }

        function hold(pcm) {
            // a stream's pushes may come as either kind, and are the caller's to reuse
            const kept = new Float32Array(pcm.length)
            if (pcm instanceof Int16Array) for (let i = 0; i < pcm.length; i++) kept[i] = pcm[i] / 32768
            else kept.set(pcm)
            s.held.push(kept)
            s.length += kept.length
        }

        /** Tells the language of the audio held and hears it; whether it could. */
        function detect(now) {
            const all = held()
            const found = all.length ? model.asr.detect(all) : null
            s.tried_at = s.length
            if (found) s.tries++
            if (found && (now || found.probability >= SURE || s.tries >= TRIES)) {
                how.language = found.language
                start()
                take(s.live.push(all))
                s.held = []
                return true
            }
            if (!found && s.length > MAX_HELD) {
                const kept = all.slice(all.length - model.detect)
                s.offset += (all.length - kept.length) / RATE
                s.held = [kept]
                s.length = kept.length
                s.tried_at = 0
            }
            return false
        }

        const current = () => {
            const texts = s.committed.map((c) => c.text)
            if (s.open.length) texts.push(text_of(s.open))
            return texts.length ? {language: how.language, text: texts.join(" ")} : null
        }

        if (how.language) start()
        return {
            push(pcm) {
                const now = pcm.length === 0
                if (s.live) return now || take(s.live.push(pcm)) ? current() : null
                if (!now) hold(pcm)
                const due = s.length - s.tried_at >= model.detect || (now && s.length > s.tried_at)
                return due && detect(now) ? current() : null
            },
            finish() {
                if (s.live || detect(true)) take(s.live.finish())
                s.live = null
                return transcript(s.committed, how.language)
            }
        }
    }

    return {
        load(weights, conf) {
            if (!ec.ml.TinyAsr) throw new Error("this build of the engine has no TinyASR (moqui-ml's small-speech feature)")
            const c = conf || {}
            const file = (end) => Object.keys(weights.files).find((name) => name.endsWith(end))
            const recognizer = file(".tzf.gz")
            const asr = new ec.ml.TinyAsr({recognizer, vad: file("silero_vad.onnx.gz"), detector: file("tinylid.bin.gz")})
            return {asr, conf: c, languages: asr.languages, detect: Math.round((pick(c.detect_ms, 2000) * RATE) / 1000)}
        },
        transcribe,
        open
    }
})()
