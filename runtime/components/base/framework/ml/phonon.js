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
// Phonon, mode `tts`: English text to speech on a CPU too weak for Qwen3-TTS (plans/ML-Helper-Initial.md). The model is
// `ec.ml.Phonon`, its authors' own runtime in Rust, which also spells out numbers, symbols and money, cuts the text into
// sentences and ends each one; this gives it the contract's shape.
//
// - `speak` streams 24 kHz audio as it is made: `onFrame(pcm, {frame, start, end})`, start and end in seconds. An `onFrame`
//   that answers false stops it.
// - `rate`: a call's rate is not supported, as with Qwen3-TTS: it is logged, and the speech keeps the model's pace.
// - The voices are Gradium's own, an embedding each, all loaded with the model (256 KB each). There is no voice cloning.
//
// Settings (the catalog's `settings`, a call's options over them): `voice` (easton), `temperature` (0.3), `seed` (42, so a
// text sounds the same each time), `max_tokens` (50: the tokens of text said in one go), `quantize` (`q8_0` halves the
// memory; with it speech takes about twice as long on a CPU with AVX-512).
(() => {
    // The voices of the catalog's files, by the id Gradium gives each.
    const VOICES = {
        easton: {id: "LMDIYE0Oa377Qh6Z", accent: "US", gender: "male"},
        micah: {id: "40QrMVgAxFiUnP9f", accent: "US", gender: "male"},
        trevor: {id: "0zLApsZfVLLNaEGl", accent: "US", gender: "male"},
        russell: {id: "_6Aslh2DxfmnRLmP", accent: "US", gender: "male"},
        zoey: {id: "NbpkqMVS3CJeq2j8", accent: "US", gender: "female"},
        juniper: {id: "NIWIOv5vTi5eRMj8", accent: "US", gender: "female"},
        everly: {id: "vjFyp2BcCyTlUmYb", accent: "US", gender: "female"},
        harper: {id: "4SZHfMpw-p46Ywgs", accent: "US", gender: "female"},
        alfie: {id: "X6NceqF285Gr04gb", accent: "UK", gender: "male"},
        hugh: {id: "YyKcxPG7iIgS3jsK", accent: "UK", gender: "male"},
        maeve: {id: "6PWnV0Nq4wu7RVBT", accent: "UK", gender: "female"},
        freya: {id: "GgfEkEJtxZR7gnpy", accent: "UK", gender: "female"}
    }

    const pick = (...values) => values.find((v) => v !== undefined && v !== null && v !== "")

    return {
        load(weights, conf) {
            if (!ec.ml.Phonon) throw new Error("this build of the engine has no Phonon (moqui-ml's small-speech feature)")
            const c = conf || {}
            const tts = new ec.ml.Phonon({
                config: "config.json",
                weights: "model.safetensors",
                tokenizer: "tokenizer.json",
                language: "en",
                quantize: c.quantize
            })
            const voices = []
            for (const name of Object.keys(VOICES)) {
                const file = `voices/${VOICES[name].id}.safetensors`
                if (!weights.files[file]) continue
                try {
                    tts.add_voice(name, file)
                    voices.push(name)
                } catch (e) {
                    ec.logger.error(`phonon: the voice ${name} is left out: ${e.message}`)
                }
            }
            if (!voices.length) throw new Error("phonon: none of its voices could be loaded")
            return {tts, voices, conf: c}
        },
        voices: (model) => model.voices.map((id) => ({
            id,
            name: `${id[0].toUpperCase()}${id.slice(1)} (${VOICES[id].accent})`,
            language: "en",
            languages: ["en"],
            gender: VOICES[id].gender
        })),
        speak(model, text, opts, onFrame) {
            const o = opts || {}
            const c = model.conf
            const voice = String(pick(o.voice, c.voice, model.voices[0])).toLowerCase()
            if (!model.voices.includes(voice)) {
                throw new Error(`request refused: the model has no voice '${voice}' (the voices are ${model.voices.join(", ")})`)
            }
            const language = String(pick(o.language, "en")).toLowerCase()
            if (language !== "auto" && !/^en(glish)?([-_]|$)/.test(language)) {
                ec.logger.info(`phonon: asked to speak '${language}'; it speaks English alone`)
            }
            if (pick(o.rate, 1) !== 1) ec.logger.info(`phonon: a rate of ${o.rate} is not supported; the model's own pace is kept`)
            if (!String(text).trim()) return {frames: 0, stopped: false, reason: "empty"}
            const how = {
                voice,
                temperature: pick(o.temperature, c.temperature),
                seed: pick(o.seed, c.seed),
                max_tokens: pick(o.max_tokens, c.max_tokens)
            }
            const rate = model.tts.sample_rate
            const started = Date.now()
            let first = null
            let frame = 0
            let at = 0
            const ended = model.tts.speak(text, how, (pcm) => {
                if (first === null) first = Date.now() - started
                const start = at / rate
                at += pcm.length
                return onFrame(pcm, {frame: frame++, start, end: at / rate})
            })
            return {
                frames: frame,
                stopped: !ended,
                reason: ended ? "end" : "stopped",
                seconds: at / rate,
                first_audio_ms: first,
                total_ms: Date.now() - started
            }
        }
    }
})()
