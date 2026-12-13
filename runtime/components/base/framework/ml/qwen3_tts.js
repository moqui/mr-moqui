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

// Qwen3-TTS-12Hz CustomVoice, mode `tts` (plans/archive/Machine-Learning.md §2.1.3, §2.3, §2.6; D32: preset speakers,
// no cloning): `voices(model)` and `speak(model, text, {voice, rate, language, seed}, onFrame)`, 24 kHz PCM in frames
// of 80 ms. Ported from the reference's `generate_custom_voice` (qwen_tts: inference/qwen3_tts_model.py and
// Qwen3TTSForConditionalGeneration.generate in core/models/modeling_qwen3_tts.py).
//
// - Three parts. The talker, a Qwen3 decoder of 28 layers (lib/transformer.js; its multimodal RoPE has the same
//   position in all three sections for speech, so it is the plain rotary one), predicts codebook 0 of each 80 ms
//   frame from its codec head. The code predictor, a Qwen3 decoder of 5 layers, predicts codebooks 1 to 15 of the
//   frame one at a time, from the talker's last hidden state and the codes so far, each with a head of its own. The
//   codec (lib/codec/qwen3_tts_tokenizer.js) turns the 16 codes of each frame into 1920 samples.
// - The prompt (the reference's non-streaming text mode, generate_custom_voice's default) is embeddings, not tokens:
//   the text `<|im_start|>assistant\n{text}<|im_end|>\n<|im_start|>assistant\n` in the talker's own text embeddings
//   (2048 wide) through its text projection (a SiLU MLP to 1024), added position by position to codec embeddings: the
//   role (3 tokens) alone; then the codec tags (`nothink, think_bos, think_eos`, or `think, think_bos, {language},
//   think_eos` with a language) and the speaker's embedding (a row of the codec embeddings, its `spk_id`), over
//   `tts_pad`s; `tts_bos` over the codec pad; the text and `tts_eos` over codec pads; `tts_pad` over the codec's bos.
//   The text is encoded with special tokens split, so text cannot end the prompt early. A speaker with a dialect
//   (eric: Sichuan, dylan: Beijing) speaking Chinese, or with no language given, uses the dialect's tag.
// - Each step: codebook 0 is sampled from the codec head at the talker's last hidden state, among the codebook's
//   codes and the end of speech (the reference suppresses the rest of the codec vocabulary), with the end refused for
//   the first two frames (its `min_new_tokens`) and transformers' repetition penalty over the codebook-0 codes so far.
//   The code predictor's prefill is [hidden state, embedding of codebook 0]; codebook i (1 to 15) comes from head i - 1
//   at its last position, and its embedding (the predictor's table i - 1) is the next input. The talker's next input
//   is the sum of the frame's 16 code embeddings and `tts_pad`. The end of speech, or `max_frames`, stops it.
// - Sampling as generation_config.json gives it (temperature 0.9, top-k 50, top-p 1, repetition penalty 1.05; the
//   code predictor the same without the penalty), each overridable by a setting or a call's option of the same name
//   (`do_sample: false` or `temperature: 0` is greedy; `subtalker_*` for the predictor). A `seed` makes a run
//   reproducible: one ec.ml.Sampler draws every code of a call.
// - Streaming: the first `first_push_frames` frames, then every `push_frames` frames (and at the end), the codes go
//   through the codec's stream, one causal pass over the whole utterance, and each frame's 1920 samples go to
//   `onFrame(pcm, {frame, start, end})`, start and end in seconds of audio. The model gives no word or phoneme timings.
//   An `onFrame` that returns false stops at once, with no further talker step; frames already made but not sent are
//   dropped. The last frame `max_frames` allows takes no talker step after it.
// - `rate`: the model has no speed control and resampling would change the pitch, so a rate other than 1 is not
//   supported: it is logged and the speech keeps the model's pace.
// - `instruct` (a style instruction) is the 1.7B models' only; the 0.6B ignores it, as the reference does.
// - Memory: each step runs in ec.ml.scope and keeps only the talker's hidden state; the talker's key/value cache grows
//   by one position a frame (224 KiB in f32) and is freed when the call returns. Its bound is the prompt (at most
//   `max_text_tokens` and about 10 more) and the frames, at most 60 + 8 a text token and `max_frames`: about 640 MiB
//   in f32 at the defaults' worst case (docs/ai/Built-In-Models.md). A blank text speaks no frames.
// - speak returns {frames, steps, stopped, reason (end, max_frames, stopped, empty), pushes, words, max_frames} and its
//   timings in milliseconds (prefill_ms, talker_ms, predictor_ms, codec_ms, first_audio_ms, total_ms); a function
//   `on_codes(codes, frame)` in the options (a test's or a tool's, from a script that requires this one) sees each
//   frame's 16 codes.
//   `score(model, text, opts, codes)` runs the same steps fed given codes (teacher forcing) and gives the raw logits'
//   top five at each, the check against the reference (crates/moqui-ml/tests/qwen3_tts.rs).
//
// Settings (the catalog's `settings`, a call's options over them): `voice` (ryan), `language` (auto: an ISO code such
// as `en`, with a region or not, or the model's name such as `english`; one it does not speak is told from the text),
// `first_push_frames` (1), `push_frames` (4), `max_frames` (2400, 192 s; never over the reference's max_new_tokens, and
// at most 60 + 8 a text token), `max_text_tokens` (512), the sampling
// names above, `dtype` (the talker's for ec.ml.load; none: f32 on a CPU and on Burn's CUDA, the file's bf16 on another
// GPU; f16 loads at f32, as its code predictor overflows), `quantize` (ec.ml.load's, for the talker and code predictor:
// `q8_0` speaks in real time on a CPU but less faithfully, its end of speech sometimes late; the catalog sets it, D35) and
// `codec_dtype` (float32).

// Its helpers stay in a function of their own: the libraries it requires share the global scope.
;(() => {
    const T = ec.ml.require("lib/transformer.js")
    const Codec = ec.ml.require("lib/codec/qwen3_tts_tokenizer.js")

    // The speakers of the model card: name, native language (ISO) and voice.
    const SPEAKERS = {
        vivian: {name: "Vivian", language: "zh", gender: "female"},
        serena: {name: "Serena", language: "zh", gender: "female"},
        uncle_fu: {name: "Uncle Fu", language: "zh", gender: "male"},
        dylan: {name: "Dylan", language: "zh", gender: "male", dialect: "Beijing"},
        eric: {name: "Eric", language: "zh", gender: "male", dialect: "Sichuan"},
        ryan: {name: "Ryan", language: "en", gender: "male"},
        aiden: {name: "Aiden", language: "en", gender: "male"},
        ono_anna: {name: "Ono Anna", language: "ja", gender: "female"},
        sohee: {name: "Sohee", language: "ko", gender: "female"}
    }

    // ISO codes to the model's language names.
    const LANGUAGES = {
        zh: "chinese",
        en: "english",
        de: "german",
        it: "italian",
        pt: "portuguese",
        es: "spanish",
        ja: "japanese",
        ko: "korean",
        fr: "french",
        ru: "russian"
    }

    // The reference's hard defaults, under generation_config.json.
    const SAMPLING = {
        do_sample: true,
        temperature: 0.9,
        top_k: 50,
        top_p: 1.0,
        repetition_penalty: 1.05,
        subtalker_dosample: true,
        subtalker_temperature: 0.9,
        subtalker_top_k: 50,
        subtalker_top_p: 1.0,
        max_new_tokens: 8192
    }

    function file(weights, name) {
        return weights.files[name] || name
    }

    function given(v) {
        return v !== undefined && v !== null
    }

    // Whether `key` is an own property of `table`: a name such as `constructor` or `__proto__` is not a voice.
    function own(table, key) {
        return Object.hasOwn(table, key)
    }

    // The first of the values that is given.
    function pick(...values) {
        for (const v of values) if (given(v)) return v
        return undefined
    }

    function ids(list) {
        return ec.ml.tensor(Uint32Array.from(list))
    }

    // The talker's text embeddings of token ids through its projection: (1, n, hidden).
    function text_embeds(model, list) {
        const e = model.text_embedding.forward(ids(list).unsqueeze(0))
        return model.text_fc2.forward(ec.ml.F.silu(model.text_fc1.forward(e)))
    }

    // Codec embeddings of codec ids: (1, n, hidden).
    function codec_embeds(model, list) {
        return model.talker.embed.forward(ids(list).unsqueeze(0))
    }

    // The prompt's token ids: `<|im_start|>assistant\n{text}<|im_end|>\n<|im_start|>assistant\n`, the text with special
    // tokens split (a special token's text in it is ordinary text).
    function prompt_ids(model, text) {
        const tok = model.tok
        const body = tok.encode(`assistant\n${text}`, {add_special_tokens: false, split_special_tokens: true})
        const nl = tok.encode("\n", {add_special_tokens: false})
        const role = tok.encode("assistant\n", {add_special_tokens: false})
        return [model.im_start, ...body, model.im_end, ...nl, model.im_start, ...role]
    }

    function instruct_ids(model, instruct) {
        const tok = model.tok
        const body = tok.encode(`user\n${instruct}`, {add_special_tokens: false, split_special_tokens: true})
        const nl = tok.encode("\n", {add_special_tokens: false})
        return [model.im_start, ...body, model.im_end, ...nl]
    }

    // The options of a call: its own, then the settings, then generation_config.json, then the reference's defaults.
    function options(model, opts) {
        const o = opts || {}
        const c = model.conf
        const value = name => pick(o[name], c[name], model.generation[name], SAMPLING[name])
        const voice = String(pick(o.voice, c.voice, model.default_voice)).toLowerCase()
        if (!own(model.spk_id, voice)) {
            throw new Error(`qwen3_tts: no voice '${voice}' (the voices are ${Object.keys(model.spk_id).join(", ")})`)
        }
        // a name of the model's (`english`), or an ISO code with or without a region (`en`, `en-US`, as a page's locale
        // gives it); any other is logged and the model tells the language from the text, as qwen3_asr detects it
        const asked = String(pick(o.language, c.language, "auto")).toLowerCase()
        let language = asked
        if (language !== "auto" && !own(model.language_id, language)) {
            const code = language.split(/[-_]/)[0]
            language = own(LANGUAGES, code) && own(model.language_id, LANGUAGES[code]) ? LANGUAGES[code] : "auto"
            if (language === "auto") {
                ec.logger.info(`qwen3_tts: language '${asked}' is not one the model speaks (${Object.keys(model.language_id).join(", ")}); it is told from the text`)
            }
        }
        const greedy = value("do_sample") === false || value("temperature") === 0
        const sub_greedy = value("subtalker_dosample") === false || value("subtalker_temperature") === 0
        return {
            voice,
            language,
            instruct: pick(o.instruct, c.instruct, ""),
            rate: pick(o.rate, 1),
            seed: pick(o.seed, c.seed),
            first_push_frames: Math.max(1, Math.floor(pick(o.first_push_frames, c.first_push_frames, 1))),
            push_frames: Math.max(1, Math.floor(pick(o.push_frames, c.push_frames, 4))),
            max_frames: Math.max(1, Math.floor(Math.min(pick(o.max_frames, c.max_frames, 2400), value("max_new_tokens")))),
            max_text_tokens: pick(o.max_text_tokens, c.max_text_tokens, 512),
            talker: {
                temperature: greedy ? 0 : value("temperature"),
                top_k: value("top_k"),
                top_p: value("top_p"),
                repetition_penalty: value("repetition_penalty")
            },
            predictor: {
                temperature: sub_greedy ? 0 : value("subtalker_temperature"),
                top_k: value("subtalker_top_k"),
                top_p: value("subtalker_top_p")
            }
        }
    }

    // The talker's prompt for a call, (1, length, hidden), and the number of text tokens.
    function prefill(model, text, o) {
        const all = prompt_ids(model, text)
        const words = all.slice(3, all.length - 5)
        if (words.length > o.max_text_tokens) {
            throw new Error(
                `qwen3_tts: the text is ${words.length} tokens, over max_text_tokens (${o.max_text_tokens}): speak it in parts`
            )
        }
        const s = model.special
        let language_id = o.language === "auto" ? null : model.language_id[o.language]
        const dialect = own(model.spk_dialect, o.voice) ? model.spk_dialect[o.voice] : false
        if (dialect && own(model.language_id, dialect) && (o.language === "auto" || o.language === "chinese")) {
            language_id = model.language_id[dialect]
        }
        const tags =
            language_id === null ? [s.nothink, s.think_bos, s.think_eos] : [s.think, s.think_bos, language_id, s.think_eos]
        const codec = codec_embeds(model, [...tags, model.spk_id[o.voice], s.pad, s.bos])
        const n = codec.shape[1]
        const d = model.hidden
        const tagged = ec.ml.cat([model.tts_pad.expand(1, n - 2, d), model.tts_bos], 1).add(codec.narrow(1, 0, n - 1))
        const said = ec.ml
            .cat([text_embeds(model, words), model.tts_eos], 1)
            .add(codec_embeds(model, new Array(words.length + 1).fill(s.pad)))
        const parts = [text_embeds(model, all.slice(0, 3)), tagged, said, model.tts_pad.add(codec_embeds(model, [s.bos]))]
        if (o.instruct && model.instruct) parts.unshift(text_embeds(model, instruct_ids(model, o.instruct)))
        return {embeds: ec.ml.cat(parts, 1), words: words.length}
    }

    // Codebook 0's logits at the talker's hidden state h (1, hidden), over the allowed codes (the codebook, then the end
    // of speech): (allowed,).
    function head_logits(model, h) {
        return model.head.forward(h).squeeze(0)
    }

    // Codebooks 1 to 15 of a frame, from the talker's hidden state and codebook 0: each code from `choose(logits, i)` (or
    // `forced[i]`), and the sum of the frame's 16 code embeddings (1, hidden).
    function predict(model, h, code0, choose) {
        const cp = model.predictor
        const cache = model.cp_cache
        cache.length = 0
        for (const layer of cache.layers) layer.reset()
        const groups = model.groups
        const codes = new Int32Array(groups)
        codes[0] = code0
        let sum = model.talker.embed.forward(ids([code0]))
        let x = ec.ml.cat([h.unsqueeze(1), sum.unsqueeze(1)], 1)
        for (let i = 0; i < groups - 1; i++) {
            const next = ec.ml.scope(() => {
                const input = model.mtp ? model.mtp.forward(x) : x
                const out = T.forward(cp, null, {inputs_embeds: input, cache, hidden: false, hidden_at: "last"})
                const code = choose(model.cp_heads[i].forward(out.hidden_at).squeeze(0), i)
                codes[i + 1] = code
                const e = model.cp_embeds[i].forward(ids([code]))
                return {e, sum: sum.add(e)}
            })
            x = next.e.unsqueeze(1)
            sum = next.sum
        }
        return {codes, sum}
    }

    // The talker's step: the frame's code embeddings and tts_pad in, its last hidden state (1, hidden) out.
    function talk(model, cache, sum) {
        const input = sum.add(model.tts_pad_row).unsqueeze(1)
        return T.forward(model.talker, null, {inputs_embeds: input, cache, hidden: false, hidden_at: "last"}).hidden_at
    }

    function release(cache) {
        for (const layer of cache.layers) layer.reset()
        cache.length = 0
    }

    // The five highest logits and their ids.
    function top5(logits) {
        const [values, indices] = logits.topk(5)
        // on the CPU first: Metal does not convert int64 to int32
        return {ids: Array.from(indices.to("cpu").int().to_array()), values: Array.from(values.float().to_array())}
    }

    return {
        load(weights, conf) {
            const c = conf || {}
            const json = ec.ml.read_json(file(weights, "config.json"))
            let generation = {}
            try {
                generation = ec.ml.read_json(file(weights, "generation_config.json"))
            } catch (e) {
                ec.logger.info(`qwen3_tts: no generation_config.json (${e.message}); the reference's defaults`)
            }
            const tc = json.talker_config
            const pc = tc.code_predictor_config
            // f16 overflows: the code predictor's logits come out NaN or infinite at f16 on every engine (candle's CUDA
            // and Burn's Vulkan alike, plans/ML-Burn-Engine.md BE6), so asked for f16 the model loads at f32
            let dtype = c.dtype
            if (["f16", "float16", "half"].includes(dtype)) {
                ec.logger.warn(`qwen3_tts: dtype ${dtype} gives NaN in the code predictor; loading at float32 instead`)
                dtype = "float32"
            }
            // Burn's CUDA (its kernels compiled at run time) at the checkpoint's bf16, with TF32's products, drifts the
            // talker: the end of speech comes seconds late (BE7), so with no dtype set it loads at f32 there
            const here = ec.ml.devices().find((d) => d.default)
            if (!dtype && here && here.kind === "cuda" && here.compiles) dtype = "float32"
            const options = {}
            if (dtype) options.dtype = dtype
            if (c.quantize) options.quantize = c.quantize
            const sd = ec.ml.load(file(weights, "model.safetensors"), options)
            // of the conf's transformer settings, only those that fit both decoders (their sizes differ)
            const tf = {}
            for (const key of ["fused", "attention_chunk"]) {
                if (c.transformer && c.transformer[key] !== undefined) tf[key] = c.transformer[key]
            }
            const talker = T.load(sd, T.config(tc, Object.assign({}, tf, {prefix: "talker.model.", embed: "codec_embedding"})))
            const predictor = T.load(
                sd,
                T.config(pc, Object.assign({}, tf, {prefix: "talker.code_predictor.model.", embed: null}))
            )
            const nn = ec.ml.nn
            const groups = tc.num_code_groups || 16
            const codebook = pc.vocab_size
            const eos = tc.codec_eos_token_id
            const cp_heads = []
            const cp_embeds = []
            // the heads as layers, held at 8 bits by a quantizing load; the tables at the file's dtype
            for (let i = 0; i < groups - 1; i++) {
                cp_heads.push(nn.Linear(sd, `talker.code_predictor.lm_head.${i}`))
                cp_embeds.push(nn.Embedding(sd, `talker.code_predictor.model.codec_embedding.${i}`, {hold: "file"}))
            }
            const head_full = nn.Linear(sd, "talker.codec_head")
            const tok = ec.ml.tokenizer(".")
            const token = (text, fallback) => pick(tok.token_to_id(text), fallback)
            const model = {
                conf: c,
                generation,
                talker,
                predictor,
                tok,
                groups,
                codebook,
                eos,
                hidden: tc.hidden_size,
                head_full,
                cp_heads,
                cp_embeds,
                text_embedding: nn.Embedding(sd, "talker.model.text_embedding", {hold: "file"}),
                text_fc1: nn.Linear(sd, "talker.text_projection.linear_fc1"),
                text_fc2: nn.Linear(sd, "talker.text_projection.linear_fc2"),
                mtp: sd.has("talker.code_predictor.small_to_mtp_projection.weight")
                    ? nn.Linear(sd, "talker.code_predictor.small_to_mtp_projection")
                    : null,
                im_start: token("<|im_start|>", json.im_start_token_id),
                im_end: token("<|im_end|>", json.im_end_token_id),
                spk_id: tc.spk_id || {},
                spk_dialect: tc.spk_is_dialect || {},
                language_id: tc.codec_language_id || {},
                special: {
                    pad: tc.codec_pad_id,
                    bos: tc.codec_bos_id,
                    think: tc.codec_think_id,
                    nothink: tc.codec_nothink_id,
                    think_bos: tc.codec_think_bos_id,
                    think_eos: tc.codec_think_eos_id
                },
                instruct: json.tts_model_size !== "0b6",
                cp_cache: T.new_cache(predictor, groups + 1)
            }
            const voices = Object.keys(model.spk_id)
            model.default_voice = "ryan" in model.spk_id ? "ryan" : voices[0]
            // What is the same for every call: the codec head's rows for the codebook and the end of speech, and the
            // projected tts_bos, tts_eos and tts_pad.
            const rows = Array.from({length: codebook}, (_, i) => i)
            rows.push(eos)
            model.head = head_full.rows(rows)
            Object.assign(
                model,
                ec.ml.keep(
                    ec.ml.scope(() => {
                        const tts = text_embeds(model, [json.tts_bos_token_id, json.tts_eos_token_id, json.tts_pad_token_id])
                        return {
                            tts_bos: tts.narrow(1, 0, 1).contiguous(),
                            tts_eos: tts.narrow(1, 1, 1).contiguous(),
                            tts_pad: tts.narrow(1, 2, 1).contiguous(),
                            tts_pad_row: tts.select(1, 2).contiguous()
                        }
                    })
                )
            )
            model.codec = Codec.load(
                // the decoder alone: the encoder (speech to codes) is never run (the catalog's file says so too, with
                // quantize false, for the memory need)
                ec.ml.load(file(weights, "speech_tokenizer/model.safetensors"), {
                    dtype: c.codec_dtype || "float32",
                    only: "decoder."
                }),
                ec.ml.read_json(file(weights, "speech_tokenizer/config.json"))
            )
            return model
        },

        voices(model) {
            const languages = Object.values(LANGUAGES).filter(l => own(model.language_id, l))
            const iso = Object.keys(LANGUAGES).filter(k => languages.includes(LANGUAGES[k]))
            return Object.keys(model.spk_id).map(id => {
                const known = own(SPEAKERS, id) ? SPEAKERS[id] : {}
                const v = {id, name: known.name || id, language: known.language || null, languages: iso}
                if (known.gender) v.gender = known.gender
                if (known.dialect) v.dialect = known.dialect
                return v
            })
        },

        speak(model, text, opts, onFrame) {
            const o = options(model, opts)
            const on_codes = opts && typeof opts.on_codes === "function" ? opts.on_codes : null
            const clock = {prefill_ms: 0, talker_ms: 0, predictor_ms: 0, codec_ms: 0, first_audio_ms: null}
            const started = Date.now()
            if (o.rate !== 1) ec.logger.info(`qwen3_tts: rate ${o.rate} is not supported; the speech keeps the model's pace`)
            if (o.instruct && !model.instruct) o.instruct = ""
            if (!String(text === undefined || text === null ? "" : text).trim()) {
                return Object.assign({frames: 0, steps: 0, stopped: false, reason: "empty", total_ms: 0}, clock)
            }
            const {embeds, words} = ec.ml.scope(() => prefill(model, text, o))
            const max_frames = Math.min(o.max_frames, 60 + 8 * words)
            const cache = T.new_cache(model.talker, embeds.shape[1] + max_frames + 1)
            const sampler = new ec.ml.Sampler(given(o.seed) ? o.seed : Math.floor(Math.random() * 4294967296))
            const eos_index = model.codebook
            // the distinct codebook-0 codes so far, for the repetition penalty (which counts each code once)
            const seen = new Set()
            const history = []
            const stream = model.codec.stream()
            const hop = model.codec.hop
            const seconds = hop / model.codec.sample_rate
            let pending = []
            let pushes = 0
            let sent = 0
            let steps = 0
            let stopped = false
            let reason = "max_frames"
            // The pending frames through the codec, each frame's samples to onFrame; false when onFrame stopped it.
            const flush = () => {
                if (pending.length === 0) return true
                const n = pending.length
                const flat = new Int32Array(model.groups * n)
                pending.forEach((codes, f) => codes.forEach((c, g) => (flat[g * n + f] = c)))
                pending = []
                pushes++
                const t0 = Date.now()
                // int64 made on the CPU: the codec takes int64 codes, and Metal cannot convert int32 to them
                const pcm = ec.ml.scope(() => stream.push(ec.ml.tensor(flat, {dtype: "int64", shape: [model.groups, n]})))
                clock.codec_ms += Date.now() - t0
                if (clock.first_audio_ms === null) clock.first_audio_ms = Date.now() - started
                for (let f = 0; f < n; f++) {
                    const t = {frame: sent, start: sent * seconds, end: (sent + 1) * seconds}
                    sent++
                    if (onFrame(pcm.subarray(f * hop, (f + 1) * hop), t) === false) return false
                }
                return true
            }
            let h = null
            try {
                h = ec.ml.keep(
                    ec.ml.scope(
                        () =>
                            T.forward(model.talker, null, {inputs_embeds: embeds, cache, hidden: false, hidden_at: "last"})
                                .hidden_at
                    )
                )
                embeds.dispose()
                clock.prefill_ms = Date.now() - started
                for (let f = 0; f < max_frames; f++) {
                    const step = ec.ml.scope(() => {
                        const t0 = Date.now()
                        const logits = head_logits(model, h)
                        // the end of speech is the last allowed code, refused for the first two frames
                        const allowed = f < 2 ? logits.narrow(0, 0, eos_index) : logits
                        const k = sampler.sample(allowed, Object.assign({history}, o.talker))
                        if (k === eos_index) return {end: true}
                        if (!seen.has(k)) {
                            seen.add(k)
                            history.push(k)
                        }
                        const t1 = Date.now()
                        clock.talker_ms += t1 - t0
                        const {codes, sum} = predict(model, h, k, logits => sampler.sample(logits, o.predictor))
                        clock.predictor_ms += Date.now() - t1
                        if (on_codes) on_codes(Array.from(codes), f)
                        pending.push(codes)
                        const due = pushes === 0 ? o.first_push_frames : o.push_frames
                        if (pending.length >= due && !flush()) return {stop: true}
                        // the last allowed frame needs no talker step after it
                        if (f === max_frames - 1) return {last: true}
                        steps++
                        const t2 = Date.now()
                        const next = talk(model, cache, sum)
                        clock.talker_ms += Date.now() - t2
                        return {h: next}
                    })
                    if (step.end) {
                        reason = "end"
                        break
                    }
                    if (step.stop) {
                        stopped = true
                        reason = "stopped"
                        break
                    }
                    if (step.last) break
                    h.dispose()
                    h = ec.ml.keep(step.h)
                }
                if (!stopped && !flush()) {
                    stopped = true
                    reason = "stopped"
                }
                if (reason === "max_frames") ec.logger.info(`qwen3_tts: no end of speech in ${max_frames} frames; cut there`)
            } finally {
                if (h) h.dispose()
                stream.reset()
                release(cache)
            }
            return Object.assign(
                {frames: sent, steps, pushes, words, max_frames, stopped, reason, total_ms: Date.now() - started},
                clock
            )
        },

        // Teacher forcing: the steps of speak fed `codes` (frames of 16), giving at each frame the raw logits' top five
        // (before the penalty and the suppression, over the whole codec vocabulary) of the talker's head and of each of the
        // predictor's 15 heads: [{head: {ids, values}, groups: [{ids, values}, ...]}].
        score(model, text, opts, codes) {
            const o = options(model, opts)
            const embeds = ec.ml.scope(() => prefill(model, text, o).embeds)
            const cache = T.new_cache(model.talker, embeds.shape[1] + codes.length + 1)
            const out = []
            let h = null
            try {
                h = ec.ml.keep(
                    ec.ml.scope(
                        () =>
                            T.forward(model.talker, null, {inputs_embeds: embeds, cache, hidden: false, hidden_at: "last"})
                                .hidden_at
                    )
                )
                embeds.dispose()
                for (const frame of codes) {
                    const step = ec.ml.scope(() => {
                        const head = top5(model.head_full.forward(h).squeeze(0))
                        const groups = []
                        const {sum} = predict(model, h, frame[0], (logits, i) => {
                            groups.push(top5(logits))
                            return frame[i + 1]
                        })
                        out.push({head, groups})
                        return talk(model, cache, sum)
                    })
                    h.dispose()
                    h = ec.ml.keep(step)
                }
            } finally {
                if (h) h.dispose()
                release(cache)
            }
            return out
        }
    }
})()
