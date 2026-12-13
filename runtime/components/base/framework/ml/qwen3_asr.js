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

// Qwen3-ASR, mode `stt` (plans/archive/Machine-Learning.md §2.1.3, §2.6; D32: it serves both `transcribe` and
// `transcribe-live`), ported from the reference's inference (qwen_asr: Qwen3ASRModel.transcribe and its utils).
//
// - The prompt is the checkpoint's chat template with a system turn of the `context` setting (empty by default) and
//   one audio, its `<|audio_pad|>` repeated once per audio token (13 a second, the encoder's `tokens_for`):
//
//     <|im_start|>system\n{context}<|im_end|>\n<|im_start|>user\n<|audio_start|>{pads}<|audio_end|><|im_end|>\n
//     <|im_start|>assistant\n
//
//   (one line). A language the caller names is forced as the reference forces it, by ending the prompt with
//   `language {Name}<asr_text>`, so the model writes the text only. The context is a setting, so an admin's, never a
//   caller's. It is encoded with `split_special_tokens`, so the special tokens (`<|im_end|>`, `<|audio_pad|>`) in it
//   are ordinary text; the added tokens that are not special (`<think>`, `<|fim_prefix|>`, ...) still encode as
//   tokens, and `<asr_text>`, which would end the answer's metadata, is taken out of it.
// - The prompt's embeddings are the token embeddings with the audio encoder's rows (lib/audio_encoder.js) in place of
//   the pads; a prefill over them and greedy decoding with the key/value cache (lib/transformer.js), a step a scope,
//   until `<|im_end|>` or `<|endoftext|>` (generation_config.json's `eos_token_id`) or `max_new_tokens`.
// - The output, decoded without special tokens, is parsed as the reference does: `language English<asr_text>The
//   text.`; `language None` is silence (no language, no text); without the tag the whole is text. Runs of a character
//   or a short pattern repeated past 20 times are cut to one, as the reference's `detect_and_fix_repetitions`.
// - Long audio is cut, as the reference's `split_audio_into_chunks`, near every `max_chunk_seconds` at the quietest
//   100 ms within 5 s either side (so a piece can be up to `max_chunk_seconds` + 5 s long), and each piece is
//   transcribed alone and becomes a segment with its own start and end in seconds; a piece under 0.5 s is padded with
//   silence to 0.5 s. The reference's limit is 1200 s; the setting's default is 30 s (at least 2 s), which bounds the
//   key/value cache and the prefill's attention, for a piece of up to 35 s, to what `working_memory_mb` allows (a
//   1200 s piece would want gigabytes) at the cost of more cuts. The search never goes back within 0.5 s of the
//   piece's start (the reference's can when `max_chunk_seconds` is under 5 s, making a piece of a few samples).
// - The segments' texts are joined with a space, unless either side is Chinese or Japanese (written without spaces).
//   The reference joins them with nothing, which runs the words of two English pieces together; Korean and Thai do
//   put spaces between words or phrases (a cut falls at a pause), so they are joined with one too.
// - No word timings: Qwen3-ASR has them only through its separate forced aligner (Qwen3-ForcedAligner), which is not
//   ported, so `timestamps` is ignored and `words` is empty; the segments carry the pieces' times.
// - Languages are given and returned as ISO codes (`en`, `zh`, `yue`, ...); a language name (`English`) is taken too.
//   One the model does not know is logged and left to the model to detect.
// - Samples that are not finite (NaN, infinity) are taken as silence, with a log line.
//
// Streaming (`open` for `transcribe-live`: captions, the speech worker): the audio is gathered, and `push` transcribes
// all of it again once at least `partial_ms` of new audio arrived (and at least 0.5 s in all), giving `{language,
// text}` as the partial (the committed segments' text and the new one), or `null` when it did not run.
// - The features are computed over all the audio each time, as `whisper_log_mel` normalises over the whole signal
//   (JS-ML.md, Libraries).
// - As the reference's streaming does (Qwen3ASRModel.streaming_transcribe, vLLM only), from the third partial on, the
//   previous partial's output less its last 5 tokens (more while the rest would end inside a character) is fed back as
//   the start of the answer, so the decode only continues it: the prefill still covers all the audio, but the decode
//   steps are those of the new words. `finish` does the same for what is left. The tokens are fed back as they are,
//   where the reference decodes them to text and its prompt is tokenized again.
// - A partial waits for at least as much new audio as the last one took to compute, so pushes never back up behind a
//   slow device.
// - A push of no audio asks for the partial now, whatever came since the last one (the speech worker's, when its
//   speaker pauses): `finish` with no audio after it then gives that text without computing it again.
// - Past `stream_max_seconds` (15 s, at least 2 s) the audio before the quietest 100 ms of the window's last 10 s is
//   transcribed as a final segment, by itself, and dropped, so a stream holds at most that much audio; a partial of what
//   is left follows at once. The committed text can differ from what the partials showed for that audio (it is
//   transcribed again without what came after the cut), and later partials and `finish` give it as committed.
// - `finish` gives the whole transcript, as `transcribe` would for audio up to `stream_max_seconds`.
//
// Settings (the catalog's `settings`): `max_new_tokens` (512, the reference's), `max_chunk_seconds` (30), `context`
// (""), `partial_ms` (1000), `stream_max_seconds` (15), `dtype` (the weights' dtype for ec.ml.load; none: f32 on a
// CPU), `quantize` (ec.ml.load's: `q8_0` multiplies the linear weights at 8 bits on candle's CPU, twice as fast with
// the same transcripts, plans/archive/Machine-Learning.md D35; the catalog sets it), `transformer` (overrides of the
// text model's config).
(() => {
    const ml = ec.ml
    const T = ml.require("lib/transformer.js")
    const AE = ml.require("lib/audio_encoder.js")

    const RATE = 16000
    const MIN_SAMPLES = RATE / 2
    const SEARCH_SECONDS = 5
    const QUIET_WINDOW = RATE / 10
    const ASR_TEXT = "<asr_text>"
    // The reference's streaming: no feed-back for the first partials, then the last tokens rolled back.
    const UNFIXED_PARTIALS = 2
    const UNFIXED_TOKENS = 5
    const MIN_SECONDS = 2

    // The model's languages (its config's support_languages) and their ISO codes.
    const LANGUAGES = [
        ["Chinese", "zh"], ["English", "en"], ["Cantonese", "yue"], ["Arabic", "ar"], ["German", "de"],
        ["French", "fr"], ["Spanish", "es"], ["Portuguese", "pt"], ["Indonesian", "id"], ["Italian", "it"],
        ["Korean", "ko"], ["Russian", "ru"], ["Thai", "th"], ["Vietnamese", "vi"], ["Japanese", "ja"],
        ["Turkish", "tr"], ["Hindi", "hi"], ["Malay", "ms"], ["Dutch", "nl"], ["Swedish", "sv"], ["Danish", "da"],
        ["Finnish", "fi"], ["Polish", "pl"], ["Czech", "cs"], ["Filipino", "fil"], ["Persian", "fa"],
        ["Greek", "el"], ["Romanian", "ro"], ["Hungarian", "hu"], ["Macedonian", "mk"]
    ]
    const NAME_OF = {}
    const CODE_OF = {}
    for (const [name, code] of LANGUAGES) {
        NAME_OF[code] = name
        CODE_OF[name] = code
    }

    const given = (v) => v !== undefined && v !== null

    function file(weights, name) {
        return weights.files[name] || name
    }

    /** First letter upper, the rest lower, as the reference normalises a language name. */
    function capitalised(s) {
        return s.slice(0, 1).toUpperCase() + s.slice(1).toLowerCase()
    }

    /** The model's name of a language given as a code (`en`, `en-US`) or a name, or null with a log line. */
    function language_name(value) {
        if (!given(value)) return null
        const s = String(value).trim()
        if (!s) return null
        const code = s.split(/[-_]/)[0].toLowerCase()
        if (NAME_OF[code]) return NAME_OF[code]
        const name = capitalised(s)
        if (CODE_OF[name]) return name
        ec.logger.info(`qwen3_asr: language '${s}' is not one the model knows; it is detected instead`)
        return null
    }

    const code_of = (name) => (name ? CODE_OF[name] || name.toLowerCase() : null)

    // ---- the output ------------------------------------------------------------------------------------------------

    /** A character repeated more than `thresh` times in a row, kept once. */
    function fix_char_repeats(s, thresh) {
        let out = ""
        let i = 0
        while (i < s.length) {
            let count = 1
            while (i + count < s.length && s[i + count] === s[i]) count++
            out += count > thresh ? s[i] : s.slice(i, i + count)
            i += count
        }
        return out
    }

    /** The first pattern of up to `max_len` characters repeated at least `thresh` times, kept once (and so on after it). */
    function fix_pattern_repeats(s, thresh, max_len) {
        const n = s.length
        if (n < thresh * 2) return s
        let out = ""
        let i = 0
        while (i <= n - thresh * 2) {
            for (let k = 1; k <= max_len; k++) {
                if (i + k * thresh > n) break
                const pattern = s.slice(i, i + k)
                let valid = true
                for (let rep = 1; rep < thresh; rep++) {
                    if (s.slice(i + rep * k, i + rep * k + k) !== pattern) {
                        valid = false
                        break
                    }
                }
                if (valid) {
                    let end = i + thresh * k
                    while (end + k <= n && s.slice(end, end + k) === pattern) end += k
                    return out + pattern + fix_pattern_repeats(s.slice(end), thresh, max_len)
                }
            }
            out += s[i]
            i++
        }
        return out + s.slice(i)
    }

    function fix_repetitions(text) {
        return fix_pattern_repeats(fix_char_repeats(text, 20), 20, 20)
    }

    /** The reference's parse_asr_output: `[language name, text]` of the raw decoded output. */
    function parse(raw, forced) {
        if (!given(raw)) return ["", ""]
        let s = String(raw).trim()
        if (!s) return ["", ""]
        s = fix_repetitions(s)
        if (forced) return [forced, s]
        const at = s.indexOf(ASR_TEXT)
        if (at < 0) return ["", s.trim()]
        const meta = s.slice(0, at)
        const text = s.slice(at + ASR_TEXT.length).trim()
        if (meta.toLowerCase().includes("language none")) return ["", text]
        let language = ""
        for (let line of meta.split(/\r\n|\r|\n/)) {
            line = line.trim()
            if (!line) continue
            if (line.toLowerCase().startsWith("language ")) {
                const value = line.slice("language ".length).trim()
                if (value) language = capitalised(value)
            }
            break
        }
        return [language, text]
    }

    // Chinese and Japanese (and full-width forms): written without spaces, so none is put between their segments.
    const UNSPACED = /[\u3000-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff\uff00-\uffef]/

    /** The segments' texts as one, a space between two unless either side is written without spaces. */
    function joined(texts) {
        let out = ""
        for (const t of texts) {
            if (!t) continue
            if (out && !/\s$/.test(out) && !/^\s/.test(t) && !UNSPACED.test(out.slice(-1)) && !UNSPACED.test(t[0])) out += " "
            out += t
        }
        return out
    }

    /** The segments' languages as codes, in order, a repeat of the one before dropped, joined by commas. */
    function languages(segments) {
        const out = []
        for (const s of segments) if (s.language && s.language !== out[out.length - 1]) out.push(s.language)
        return out.length ? out.join(",") : null
    }

    // ---- the audio -------------------------------------------------------------------------------------------------

    /** A signal (Float32Array, Int16Array or tensor) as a 1-d float32 CPU tensor in [-1, 1], as the reference's
     * float_range_normalize: scaled down by its peak when that is over 1, then clipped. A sample that is not finite
     * is taken as silence. */
    function signal(pcm) {
        const x = finite(pcm)
        if (x.shape[0] === 0) return x
        const peak = x.abs().max().item()
        return (peak > 1 ? x.div(peak) : x).clamp(-1, 1)
    }

    /** A signal as a 1-d float32 CPU tensor, a sample that is not finite taken as silence (with a log line). */
    function finite(pcm) {
        let x = pcm instanceof Int16Array ? ml.tensor(pcm, {device: "cpu"}).float().div(32768) : ml.tensor(pcm, {device: "cpu"})
        if (x.dtype !== "float32") x = x.float()
        x = x.reshape(-1)
        if (x.shape[0] === 0) return x
        // NaN compares false, so this is 0 for NaN and the infinities
        const ok = x.abs().le(3.4e38)
        const bad = x.shape[0] - ok.sum().item()
        if (bad > 0) {
            ec.logger.warn(`qwen3_asr: ${bad} samples were not finite numbers; taken as silence`)
            x = ml.where(ok, x, 0)
        }
        return x
    }

    /** The reference's low-energy boundary near `cut`: the quietest sample of the quietest 100 ms window in
     * [left, right) of the CPU signal `x`. */
    function quietest(x, left, right) {
        const n = right - left
        if (n <= QUIET_WINDOW) return null
        return ml.scope(() => {
            const a = x.narrow(0, left, n).abs()
            const sums = ml.cat([ml.zeros(1, {dtype: "float64", device: "cpu"}), a.double().cumsum(0)], 0)
            const count = n - QUIET_WINDOW + 1
            const windows = sums.narrow(0, QUIET_WINDOW, count).sub(sums.narrow(0, 0, count))
            const at = windows.argmin().item()
            const inner = a.narrow(0, at, QUIET_WINDOW).argmin().item()
            return left + at + inner
        })
    }

    /** The reference's split_audio_into_chunks: `[start, length]` pieces of `total` samples, each about `max`
     * samples, cut at the quietest point within SEARCH_SECONDS either side. */
    function pieces(x, max) {
        const total = x.shape[0]
        if (total <= max) return [[0, total]]
        const expand = SEARCH_SECONDS * RATE
        const out = []
        let start = 0
        while (total - start > max) {
            const cut = start + max
            const found = quietest(x, Math.max(start + MIN_SAMPLES, cut - expand), Math.min(total, cut + expand))
            const boundary = Math.min(Math.max(found === null ? cut : found, start + 1), total)
            out.push([start, boundary - start])
            start = boundary
        }
        out.push([start, total - start])
        return out
    }

    // ---- the model -------------------------------------------------------------------------------------------------

    /** The prompt's ids around the audio and the number of pads: `{before, pads, after}`; `prefix`, token ids, ends
     * it as the start of the answer. */
    function prompt(model, pads, forced, context, prefix) {
        const enc = (text, split) => model.tok.encode(text, {add_special_tokens: false, split_special_tokens: !!split})
        const parts = [enc("<|im_start|>system\n")]
        const ctx = context ? String(context).split(ASR_TEXT).join("") : ""
        if (ctx) parts.push(enc(ctx, true))
        parts.push(enc("<|im_end|>\n<|im_start|>user\n<|audio_start|>"))
        let tail = "<|audio_end|><|im_end|>\n<|im_start|>assistant\n"
        if (forced) tail += `language ${forced}${ASR_TEXT}`
        let length = 0
        for (const p of parts) length += p.length
        const before = new Int32Array(length)
        let at = 0
        for (const p of parts) {
            before.set(p, at)
            at += p.length
        }
        let after = enc(tail)
        if (prefix && prefix.length) {
            const joined_ids = new Int32Array(after.length + prefix.length)
            joined_ids.set(after, 0)
            joined_ids.set(prefix, after.length)
            after = joined_ids
        }
        return {before, pads, after}
    }

    /** The prompt of one piece of audio (a 1-d CPU tensor): its ids, `(1, length)` uint32, and its embeddings,
     * `(1, length, hidden)`, the audio encoder's rows in place of the pads; `pads_at` and `pads` say where. */
    function inputs(model, wav, forced, context, prefix) {
        return ml.scope(() => {
            const encoded = model.encoder.encode(model.encoder.features(wav.to(model.device)))
            const p = prompt(model, encoded.shape[0], forced, context, prefix)
            const total = p.before.length + p.pads + p.after.length
            const all = new Uint32Array(total)
            all.set(p.before, 0)
            all.fill(model.audio_pad, p.before.length, p.before.length + p.pads)
            all.set(p.after, p.before.length + p.pads)
            const ids_of = (a) => ml.tensor(Uint32Array.from(a), {shape: [1, a.length]})
            const embed = model.tf.embed
            const rows = ml.cat(
                [embed.forward(ids_of(p.before)), encoded.to(model.dtype).unsqueeze(0), embed.forward(ids_of(p.after))],
                1
            )
            return {ids: ml.tensor(all, {shape: [1, total]}), rows, pads_at: p.before.length, pads: p.pads}
        })
    }

    /** One piece of audio (a 1-d CPU tensor, at least MIN_SAMPLES) to the raw decoded output and its token ids, each
     * starting with `prefix` (token ids fed back as the start of the answer), and how many tokens were decoded. */
    function decode_piece(model, wav, forced, context, prefix) {
        const input = inputs(model, wav, forced, context, prefix)
        const total = input.ids.shape[1]
        const cache = T.new_cache(model.tf, total + model.max_new_tokens)
        const ids = prefix ? Array.from(prefix) : []
        const fed = ids.length
        try {
            let next = ml.scope(() => {
                // The text model over the prompt's embeddings: its own layers, with an embedding that gives them
                // (the forward pass disposes them after the first layer).
                const view = Object.assign({}, model.tf, {embed: {forward: () => input.rows}})
                const out = T.forward(view, input.ids, {cache, logits_at: "last", hidden: false})
                return out.logits.argmax(-1).item()
            })
            input.ids.dispose()
            while (!model.eos.includes(next)) {
                ids.push(next)
                if (ids.length - fed >= model.max_new_tokens) {
                    ec.logger.warn(`qwen3_asr: a piece reached max_new_tokens (${model.max_new_tokens}) before its end`)
                    break
                }
                const last = next
                next = ml.scope(() => {
                    const out = T.forward(model.tf, ml.tensor(new Uint32Array([last]), {shape: [1, 1]}), {
                        cache,
                        logits_at: "last",
                        hidden: false
                    })
                    return out.logits.argmax(-1).item()
                })
            }
        } finally {
            for (const layer of cache.layers) layer.reset()
        }
        return {raw: model.tok.decode(ids, {skip_special_tokens: true}), ids, decoded: ids.length - fed}
    }

    /** The reference's streaming feed-back: `ids` less its last UNFIXED_TOKENS, and more while what is left would end
     * inside a character. */
    function rolled_back(model, ids) {
        for (let k = UNFIXED_TOKENS; ids.length - k > 0; k++) {
            const kept = ids.slice(0, ids.length - k)
            if (!model.tok.decode(kept, {skip_special_tokens: true}).includes("\ufffd")) return kept
        }
        return []
    }

    /** A piece `[start, length]` of the CPU signal `x` as a segment, `offset` (samples) added to its times, and the
     * output's token ids: `[segment, ids]`. */
    function decoded_segment(model, x, start, length, forced, context, offset, prefix) {
        const [name, text, ids] = ml.scope(() => {
            let wav = x.narrow(0, start, length)
            if (length < MIN_SAMPLES) wav = ml.F.pad(wav, [0, MIN_SAMPLES - length])
            const d = decode_piece(model, wav, forced, context, prefix)
            return parse(d.raw, forced).concat([d.ids])
        })
        const seg = {start: (offset + start) / RATE, end: (offset + start + length) / RATE, text, words: [], language: code_of(name)}
        return [seg, ids]
    }

    const segment = (model, x, start, length, forced, context, offset) =>
        decoded_segment(model, x, start, length, forced, context, offset, null)[0]

    function transcript(segments) {
        const kept = segments.filter((s) => s.text)
        return {language: languages(kept), segments: kept, text: joined(kept.map((s) => s.text))}
    }

    /** The call's forced language; the context is the setting's only (an admin's, never a caller's). */
    function options(model, opts) {
        const o = opts || {}
        return {forced: language_name(o.language), context: model.context}
    }

    /** ec.ml.load's options from the settings: the dtype and the quantization asked for. */
    function load_options(c) {
        const o = {}
        if (c.dtype) o.dtype = c.dtype
        if (c.quantize) o.quantize = c.quantize
        return o
    }

    function load(weights, conf) {
        const c = conf || {}
        const json = ml.read_json(file(weights, "config.json"))
        const thinker = json.thinker_config || json
        // one file (0.6B), or an index and its shards beside it (1.7B)
        const index = weights.files["model.safetensors.index.json"]
        const sd = ml.load(index || file(weights, "model.safetensors"), load_options(c))
        const encoder = AE.load(sd, json)
        const text_sd = sd.has("thinker.model.embed_tokens.weight") ? sd.prefix("thinker.") : sd
        const tf = T.load(text_sd, T.config(thinker.text_config || thinker, c.transformer))
        const tok = ml.tokenizer(weights.dir)
        const id = (text) => {
            const v = tok.token_to_id(text)
            if (v === null) throw new Error(`qwen3_asr: the tokenizer has no token '${text}'`)
            return v
        }
        let eos = [id("<|im_end|>"), id("<|endoftext|>")]
        if (weights.files["generation_config.json"]) {
            const g = ml.read_json(file(weights, "generation_config.json")).eos_token_id
            if (given(g)) eos = Array.isArray(g) ? g : [g]
        }
        const setting = (name, fallback) => (given(c[name]) ? c[name] : fallback)
        const seconds = (v) => Math.max(1, Math.round(Number(v) * RATE))
        const at_least = (v) => Math.max(MIN_SECONDS * RATE, seconds(v))
        return {
            tf,
            encoder,
            tok,
            eos,
            audio_pad: given(thinker.audio_token_id) ? thinker.audio_token_id : id("<|audio_pad|>"),
            device: tf.norm.weight.device,
            dtype: tf.norm.weight.dtype,
            max_new_tokens: setting("max_new_tokens", 512),
            max_chunk: at_least(setting("max_chunk_seconds", 30)),
            context: String(setting("context", "")),
            partial: seconds(setting("partial_ms", 1000) / 1000),
            stream_max: at_least(setting("stream_max_seconds", 15))
        }
    }

    function transcribe(model, pcm, opts) {
        const {forced, context} = options(model, opts)
        return ml.scope(() => {
            const x = signal(pcm)
            if (x.shape[0] === 0) return {language: null, segments: [], text: ""}
            return transcript(pieces(x, model.max_chunk).map(([start, length]) => segment(model, x, start, length, forced, context, 0)))
        })
    }

    /** A stream: PCM gathered in a growing Float32Array, never more than `stream_max` (and one push) of it. */
    function open(model, opts) {
        const {forced, context} = options(model, opts)
        const s = {
            buf: new Float32Array(model.stream_max + RATE),
            len: 0,
            offset: 0,
            since: 0,
            committed: [],
            current: null,
            // the last partial's output tokens, the partials of this window, and how long the last one took (ms)
            ids: null,
            partials: 0,
            took: 0
        }

        function append(pcm) {
            // the range is normalised over the window when it is transcribed, not push by push
            const x = ml.scope(() => finite(pcm).to_array())
            if (s.len + x.length > s.buf.length) {
                const grown = new Float32Array(Math.max(s.buf.length * 2, s.len + x.length))
                grown.set(s.buf.subarray(0, s.len))
                s.buf = grown
            }
            s.buf.set(x, s.len)
            s.len += x.length
            s.since += x.length
        }

        /** The gathered audio as a CPU signal. */
        const gathered = () => signal(s.buf.slice(0, s.len))

        /** The audio before the quietest point of the last 2 * SEARCH_SECONDS, committed as a segment and dropped. */
        function commit() {
            const cut = ml.scope(() => {
                const x = gathered()
                const end = Math.min(s.len, model.stream_max)
                const found = quietest(x, Math.max(0, end - 2 * SEARCH_SECONDS * RATE), end)
                const at = Math.max(1, found === null ? end : found)
                s.committed.push(segment(model, x, 0, at, forced, context, s.offset))
                return at
            })
            s.buf.copyWithin(0, cut, s.len)
            s.len -= cut
            s.offset += cut
            s.current = null
            s.ids = null
            s.partials = 0
        }

        /** The window's transcript so far, the last partial's output fed back once past the first partials. */
        function current() {
            if (s.len === 0) return null
            const started = Date.now()
            const prefix = s.ids && s.partials >= UNFIXED_PARTIALS ? rolled_back(model, s.ids) : null
            const [seg, ids] = ml.scope(() => decoded_segment(model, gathered(), 0, s.len, forced, context, s.offset, prefix))
            s.ids = ids
            s.partials++
            s.since = 0
            s.took = Date.now() - started
            return seg
        }

        function reset() {
            s.len = 0
            s.since = 0
            s.offset = 0
            s.committed = []
            s.current = null
            s.ids = null
            s.partials = 0
            s.took = 0
        }

        return {
            push(pcm) {
                // a push of no audio asks for the text now (the speaker paused), so a finish with nothing new reuses it
                const now = pcm.length === 0
                if (!now) append(pcm)
                let changed = false
                while (s.len > model.stream_max) {
                    commit()
                    changed = true
                }
                // at least partial_ms of new audio, and as much as the last partial took to compute
                const wanted = Math.max(model.partial, Math.round((s.took * RATE) / 1000))
                if (s.len >= MIN_SAMPLES && (changed || s.since >= wanted || (now && s.since > 0))) {
                    s.current = current()
                    changed = true
                }
                if (!changed) return null
                const t = transcript(s.current ? s.committed.concat([s.current]) : s.committed)
                return {language: t.language, text: t.text}
            },
            finish() {
                const last = s.since > 0 || !s.current ? current() : s.current
                const out = transcript(last ? s.committed.concat([last]) : s.committed)
                reset()
                return out
            }
        }
    }

    return {load, transcribe, open, prompt, inputs, decode_piece, rolled_back, parse, pieces, signal, joined}
})()
