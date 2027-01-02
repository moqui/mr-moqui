# Built-in models: the catalog, the store and the engine

The built-in machine learning engine runs models in a helper process the server starts and supervises,
`moqui-ml-helper` ([The helper process](#the-helper-process)); the desktop and Android apps run it in their own process.
Each model is its publisher's weight files and a JavaScript model script on `ec.ml` (the [JS-ML](../dev/JS-ML.md)
reference). This page is the catalog format that lists a component's models, the store that keeps their files, the
sessions that run them, the helper and the engine's settings. The design is
[plans/archive/Machine-Learning.md](../../plans/archive/Machine-Learning.md) (§2.1.3, §2.1.4, §2.3, §2.4) and, for the
helper, [plans/archive/ML-Helper.md](../../plans/archive/ML-Helper.md) (§2.1).

The code: `crates/moqui-ml-meta/src/catalog` (the catalog), `src/store` (the store, a model added by hand, the memory
estimate) and `src/hardware` (detection), without candle and re-exported by `crates/moqui-ml` at `moqui_ml::catalog`,
`store` and `hardware`; `crates/moqui-ml/src/session` (sessions, the engine, the compute pool); the helper is
`crates/moqui-ml-helper` and its protocol `crates/moqui-ml-proto` ([Ml-Helper](../interfaces/Ml-Helper.md)); the
facade's side is `crates/moqui-llm/src/local` (`engine.rs`, `models.rs`, `readiness.rs`, the helper's supervision in
`remote/`, and the Built-in page's `admin.rs`, `admin_engine.rs`, `admin_setup.rs` and `rows.rs`) and `moqui models` is
`crates/moqui-host/src/models_cmd.rs`. Tests: `cargo test -p moqui-ml-meta`; `cargo test -p moqui-ml`; `cargo test -p
moqui-ml-helper` (the helper's loop on tiny weights); `cargo test -p moqui-llm --features ml --lib local::` (the engine
through the facade's contract on tiny scripts, the helper's loop in the test's own process); `cargo test -p moqui-llm
--features ml --test ml_helper` (the built helper binary, killed and started again; after `cargo build -p
moqui-ml-helper`); the host's `ml_engine` test (a booted server with
a binding to a catalog model); `./moq test tools --spec LlmBuiltInModels` (the Built-in page); the opt-in `cargo test -p moqui-ml-meta -- --ignored the_hf_layout` verifies a model
downloaded with `hf` against a catalog entry.

## The catalog

A component lists the models its scripts run in `ml/catalog.json` (found in each component as `skill/` is). Every file
is its publisher's own at a pinned revision: the project hosts no mirror and no conversion, and no script is ever
downloaded (D6, D15). An operator may name a mirror ([below](#a-mirror)).

```json
{
  "format": 1,
  "models": [
    {
      "id": "qwen3-embedding-0.6b",
      "mode": "embed",
      "name": "Qwen3 Embedding 0.6B",
      "description": "Text embeddings in many languages, for Semantic Find.",
      "script": "component://framework/ml/qwen3_embed.js",
      "settings": {"pooling": "last"},
      "repository": "Qwen/Qwen3-Embedding-0.6B",
      "revision": "97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3",
      "files": [
        {"path": "model.safetensors", "sha256": "0437e45c…", "size": 1191586416},
        {"path": "tokenizer.json", "sha256": "def76fb0…", "size": 11423705},
        {"path": "1_Pooling/config.json", "sha256": "37bf193f…", "size": 313}
      ],
      "licence": {"code": "Apache-2.0", "weights": "Apache-2.0"},
      "attribution": "Qwen3-Embedding by the Qwen team, Alibaba Cloud (Apache-2.0)",
      "languages": ["en", "zh", "de", "fr", "es"],
      "embedding": {"dims": 1024, "query_prefix": "Instruct: …\nQuery:", "document_prefix": ""},
      "working_memory_mb": 512
    }
  ]
}
```

| Field | |
| --- | --- |
| `format` | 1. A file of another format is refused whole. |
| `id` | Lower case letters, digits, `.`, `_` and `-`, at most 64: the model's directory in the store. Unique across all catalogs. |
| `mode` | `embed`, `classify`, `stt`, `tts`, `vad`, `chat`, `image`, `video` or `live`: the contract its script implements (below). |
| `name`, `description` | For System; `name` defaults to the id. |
| `script` | The model script's location (`component://…`), resolved by the framework. |
| `settings` | A JSON object: the `conf` the script's `load(weights, conf)` gets. One script serves a family with different settings. |
| `repository`, `revision` | The Hugging Face repository and a 40-hex commit (never a branch). A file's URL is then `https://huggingface.co/<repository>/resolve/<revision>/<path>` (at `ml@download-endpoint` when that is another: [A mirror](#a-mirror)). |
| `files` | Each file's `path` (relative to the model's directory, the repository's own path), `sha256` (lower case hex), `size` in bytes, and `url` when it is not made from the repository (https only). Only safetensors, GGUF and JSON or text files of at most 64 MiB (`.json`, `.txt`, `.jinja`, `.md`, `.model`, `.tiktoken`); a pickle (`.bin`, `.pth`, `.pt`, `.ckpt`, `.pkl`) is code and is refused. TinyASR's own gzipped files are the one other kind (`*.tzf.gz`, `*.onnx.gz`, `tinylid.bin.gz`). A weight file may say how its script loads it, for the memory need: `only` (the tensors under a name prefix: Qwen3-TTS's codec decoder), `quantize: false` (loaded dense, without the settings' `quantize`), and where its dtype is not `ec.ml.load`'s own rule (the dtype asked, else f32 on a CPU and the file's own on a GPU, f32 for bf16 on a GPU without it): `dtype` (always that: Qwen3-TTS's codec at `f32`), `dtype_instead` (a dtype asked and the one loaded: `{"f16": "f32"}`) and `dtype_on` (with none asked, on a device class: `{"vulkan-integrated": "f32"}`; the classes are `cpu`, `cuda`, `metal`, `vulkan` and `vulkan-integrated`). `device_setting` names the setting that says where its script loads the file: with `cpu` there it takes nothing of the GPU (an image model's text encoder, `encoder_device`). |
| `vision` | For `chat`, optional: the model's vision tower, one GGUF given as a file of `files` is. The model answers text without it and sees images with it. No download of the model takes it along; it is asked for by itself ([Images](#images)). |
| `licence` | `code` and `weights`, both required, shown before a download. |
| `attribution` | The credit the licence asks for, shown in System and in the app's notices. |
| `notice` | A publisher's request shown with the model (Kyutai's on its voices). |
| `languages` | Language codes. |
| `voices` | For `tts`: `id`, and optional `name`, `language`, `gender`. |
| `embedding` | For `embed`, required: `dims`, `query_prefix`, `document_prefix`. |
| `dtype` | What the script runs the weights at (`f32`, `f16`, `bf16`); absent is f32 on a CPU and the file's own on a GPU. Qwen3-TTS's script loads f16 at f32 (its code predictor overflows at f16). |
| `working_memory_mb` | The working memory a session needs beyond its weights at the default context (256 when absent). Its script's heap is given it too; where its calls take less of a GPU, its setting `gpu_working_mb` (never more than this) says how much, and that is what admission counts there. |
| `family` | The family it is a variant of (`qwen3-asr`): a binding may name the family, which resolves when a session opens ([Families](#families)). Lower case as an id, never a model's id; a family's variants share a mode. |
| `devices` | `gpu`, `cpu` or both (absent): what the variant is meant for among its family's. A family prefers a `["gpu"]` variant on a GPU. |
| `keeps_up_on` | Device classes (as `dtype_on` names them: `cpu`, `cuda`, `metal`, `vulkan`, `vulkan-integrated`; absent is every one): where the variant keeps up live, for its family. A family passes over it on a device of another class (Qwen3-TTS on a Mac's Metal; [Families](#families)), unless that leaves the family nothing at all; a binding of the model's own id runs it anywhere. For a model meant for a GPU alone (`devices` `["gpu"]`), the GPU build of the helper its Set up page names when that is not here ([Setting up a model](#setting-up-a-model)). |
| `requires` | Parts of the engine that not every build has. Only `small-speech` now, the [small speech models](#small-speech-models), which the ML helper has; the apps' own engine leaves such an entry out. |
| `settings_offered` | The settings of its `settings` an administrator may set on its Set up page, in the order shown: each `name` (the key its script reads), `type` (`integer`, `number`, `choice` or `boolean`), `min` and `max` for a number (and `max_of` `cpus`, this machine's logical CPUs, for a thread count), `choices` for a choice, and optional `title`, `unset` (what the model does with no value, where `settings` gives none: `as many as the GPUs hold beside the weights`) and `description`. A value is checked against it before it is kept (`moqui_ml_meta::catalog::offered`); an entry whose own `settings` break it, or that offers a name twice, is skipped. A setting not offered is still the script's, set in the JSON of Settings. |
| `agent` | For a chat model: how its Set up page makes an `LlmModel` for agents, as a conf `model` element says it: `tier` (`fast`, `balanced`, `thorough`), `max_output`, and `reasoning`, a JSON object per reasoning level (`none`, `low`, `medium`, `high`, `max`) merged into the request, the levels its chat template takes (Qwen4's `{"reasoning_effort": "off"}` to `"xhigh"`). |

An entry that does not parse or check (an unknown field, a floating revision, a pickle, a path with `..`, a repeated id)
is logged and skipped, and the others are kept. A file that is not JSON, or has no `models` array, is an error.

## The framework's models

`runtime/components/base/framework/ml/catalog.json` lists the Qwen, TinyASR, Phonon, Pocket TTS, Z-Image, FLUX.2 klein, FastWan, AmphionLive, Glimmer and Mistral 5 Nano models. Each entry pins
a revision and names the files its script reads.

| Id | Mode | Script | Settings |
| --- | --- | --- | --- |
| `qwen3-embedding-0.6b` | `embed` | `qwen3_embed.js` | `task`, `max_tokens` (8192), `batch_tokens` (4096), `dims` |
| `qwen3-reranker-0.6b` | `classify` | `qwen3_rerank.js` | `task`, `scores_mode`, `max_tokens` (8192), `batch_tokens` (4096) |
| `qwen3-asr-0.6b` | `stt` | `qwen3_asr.js` | `max_new_tokens` (512), `max_chunk_seconds` (30), `context`, `partial_ms` (1000), `stream_max_seconds` (15), `quantize` (q8_0: its linear weights and output head held only at 8 bits on candle's CPU and its token embeddings at bf16, a decode step twice as fast with the same transcripts in about a third of f32's memory; nothing on a GPU) |
| `qwen3-asr-1.7b` | `stt` | `qwen3_asr.js` | the 0.6B's: Qwen3-ASR-1.7B, more accurate, sharded (`model.safetensors.index.json` and two files, 4.7 GB at bf16); the family `qwen3-asr`'s GPU variant (`devices` `["gpu"]`), on every device class but `vulkan-integrated` (`keeps_up_on`: an integrated GPU's RTF 1.6 on the Ryzen 9900X) |
| `qwen3-tts-0.6b-customvoice` | `tts` | `qwen3_tts.js` | `voice` (ryan), `language` (auto), `first_push_frames` (1), `push_frames` (4), `max_frames` (2400), `max_text_tokens` (512), the sampling settings, `codec_dtype` (float32), `quantize` (q8_0: the talker's and code predictor's linear weights and heads held only at 8 bits on candle's CPU and their embeddings at bf16; real time, RTF 0.79 against 1.72, but less faithful and its end of speech sometimes late; nothing on a GPU); `keeps_up_on` `["cpu", "cuda", "vulkan"]` (it does not keep up on a Mac's Metal beside Qwen3-ASR: on an M1 Pro at bf16 RTF 0.90 alone, 1.26 to 1.66 with the 1.7B ASR on the GPU, against 0.54 on the CPU at q8_0; on candle's Vulkan RTF 0.28 on an RTX 5070 Ti) |
| `qwen3-tts-1.7b-customvoice` | `tts` | `qwen3_tts.js` | the 0.6B's: Qwen3-TTS-12Hz-1.7B-CustomVoice, more natural, 4.5 GB on a GPU at bf16 with its codec at f32; the family `qwen3-tts`'s GPU variant (`devices` `["gpu"]`) on candle's CUDA and Vulkan (`keeps_up_on` `["cpu", "cuda", "vulkan"]`: on candle's Vulkan RTF 0.32 on an RTX 5070 Ti, on an M1 Pro's Metal 1.08 alone) |
| `tinyasr-en-es-it-pt` | `stt` | `tinyasr.js` | [TinyASR](#small-speech-models) for English, Spanish, Italian and Portuguese: `language` (none: told from the speech), `beam` (4) and `live_beam` (1), `phrases` (names it should prefer), `low_cpu` (true), `detect_ms` (2000) |
| `phonon-31m-en` | `tts` | `phonon.js` | [Phonon 31M](#small-speech-models), English, twelve voices: `voice` (easton), `quantize` (none; q8_0 halves its memory and doubles its time) |
| `pocket-tts-en`, `-fr`, `-de`, `-es`, `-it`, `-pt` | `tts` | `pocket_tts.js` | [Pocket TTS](#small-speech-models), a model for each language: `voice`, `model_language`, `quantize` (as Phonon's) |
| `amphionlive-1.0-4b` | `live` | `amphionlive.js` | [AmphionLive 1.0 4B](#live-conversation), for a GPU: `quantize_gpu` (q8_0; q4_k for a smaller card), `slots` (16384, about 20 minutes), `reply_after` (1.6 seconds), `encoder_dtype` (float16 on a GPU) |
| `amphionlive-1.0-9b` | `live` | `amphionlive.js` | [AmphionLive 1.0 9B](#live-conversation), for a GPU of 16 GB: the same settings |
| `qwen3-1.7b-q8_0` | `chat` | `chat.js` | `max_tokens` (8192: the context, held to the file's 40960), `temperature` (0.7), `top_p` (0.8), `top_k` (20): Qwen's own GGUF (`Qwen/Qwen3-1.7B-GGUF`), 1.8 GB |
| `qwen3-4b-q4_k_m` | `chat` | `chat.js` | the same; `Qwen/Qwen3-4B-GGUF`'s Q4_K_M, 2.5 GB |
| `z-image-turbo-q4_k_m` | `image` | `z_image.js` | [Z-Image-Turbo](#making-images) for a GPU of 8 GB: `transformer_file`, `encoder_file` (Qwen3-4B's Q4_K_M, the file of `qwen3-4b-q4_k_m`), `encoder_device` (cpu; gpu), `vae_tile` (512: a larger image is decoded in parts of this size), `max_side` (1536), `steps` (8), `width` and `height` (1024), `max_text_tokens` (512), `vae_dtype` (float16 on a GPU) |
| `z-image-turbo-q8_0` | `image` | `z_image.js` | the same at 8 bits, for a GPU of 16 GB |
| `flux2-klein-4b-q4_k_m` | `image` | `flux2_klein.js` | [FLUX.2 klein 4B](#making-images), which also changes images, for a GPU of 8 GB: Z-Image's settings with 4 `steps`, and `max_images` (2; up to 4), the most images one call may give it |
| `flux2-klein-4b-q8_0` | `image` | `flux2_klein.js` | the same at 8 bits, for a GPU of 16 GB: `encoder_device` gpu, `vae_tile` 1024, `max_images` 4 |
| `fastwan2.2-5b-q6_k` | `video` | `wan_video.js` | [FastWan2.2 5B](#making-videos) for a GPU of 8 GB: `width` and `height` (832 by 480) and `frames` (121) of a video that names none, `max_pixels` (832 by 480) and `max_frames` (121: 5 seconds), `encoder_device` (cpu; gpu) and `max_text_tokens` (512) |
| `fastwan2.2-5b-q8_0` | `video` | `wan_video.js` | the same at 8 bits, for a GPU of 16 GB: up to 1280 by 704 |
| `muse-glimmer-1.5-30b-int4` | `chat` | `glimmer.js` | [Meta INT4](#muse-glimmer-15-30b) with `max_tokens` 131072, `contexts` 1, `kv_cache` auto and `drafts` 15 |
| `muse-glimmer-1.5-30b-gsq-rco-iq3_xxs` | `chat` | `glimmer.js` | [ISTA-DASLab IQ3_XXS](#muse-glimmer-15-30b) with the same settings, a Q4_K drafter and optional BF16 projector |
| `nemochonk-nano-95b-a7b-concise-v2-q3_k` | `chat` | `nemochonk.js` | Mistral 5 Nano Concise v2, a preview: measured on Vulkan only, and it sees no images. `max_tokens` 65536, `contexts` 1, `mtp_drafts` 0, `second_device` (none; a second Vulkan GPU takes more of its experts, the rest run on the CPU), `parked_mb` 2048 and `reasoning_effort` high: `detectivevoke/Mistral-5-Nano-Concise-GGUF`'s Q3_K, two files of 45.7 GB, so it wants 64 GB of memory |
| `nemochonk-nano-95b-a7b-preview-mxfp4_moe` | `chat` | `nemochonk.js` | the same for the original NemoChonk Nano Preview, `lmstudio-community/NemoChonk-Nano-95B-A7B-Preview-GGUF`'s with MXFP4 experts, two files of 55.2 GB |
| `minicpm-o-5.5-q4_k_m` | `chat` | `minicpm_o.js` | [MiniCPM-o 5.5](#a-model-that-hears-too), which sees, hears and [speaks](#live-conversation): `places_itself`, `max_tokens` (32768), `kv_cache` (auto), `second_device` (auto), `slices` (9), `hears` (sounds in a message; false for none), `encoder_device` (auto; cpu) and Qwen4's sampling settings: its makers' Q4_K_M (21.2 GB) audio encoder (0.6 GB) and voice (1.8 GB), and its vision file (1.1 GB) on request |
| `qwen4-35b-a3b-ud-q4_k_xl` | `chat` | `qwen4.js` | `places_itself`, `max_tokens` (131072), `kv_cache` (auto; fp8 for 262144 on two GPUs of 16 GB), `second_device` (auto), `mtp_drafts` (3), `top_k` (20), `parked_mb` (none: the conf's `ml@parked-mb`, 8192), `prefixes` (8), `batches` (the sessions share the model), and the other sampling settings by thinking or not, with no `contexts` (its plan chooses them: the callers served at once, each on a context of its own); its placement, cache and sampling settings offered on its Set up page: Unsloth's GGUF (`unsloth/Qwen4-35B-A3B-GGUF`'s UD-Q4_K_XL, a body of 24.7 GB and an engram of 11.5 GB), for CUDA GPUs (`devices` `["gpu"]`, `keeps_up_on` `["cuda"]`) |
| `qwen4-35b-a3b-ud-iq4_nl` | `chat` | `qwen4.js` | the same, with `max_tokens` 65536, `kv_cache` fp8, `mtp_drafts` 0 and `parked_mb` 2048, and `contexts` 1 (its GPU's memory is the system's RAM, so the plan chooses no more): Unsloth's UD-IQ4_NL (a body of 21.6 GB and the same engram), for a Mac with 32 GB of memory, on its GPU by Metal (`keeps_up_on` `["metal"]`) |
| `qwen4-35b-a3b-ud-q3_k_xl` | `chat` | `qwen4.js` | the UD-IQ4_NL entry's: Unsloth's UD-Q3_K_XL (a body of 19.4 GB and the same engram), in 2 GB less memory at the same speed |
| `qwen4-35b-a3b-gsq-rco-iq3_s` | `chat` | `qwen4.js` | the UD-IQ4_NL entry's, with `engram` naming its n-gram table's file: ISTA-DASLab's GGUF at about 3.5 bits (`ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF`'s IQ3_S, a body of 16.6 GB, and its Q8_0 engram of 21.8 GB, on disk), in 5 GB less memory than UD-IQ4_NL and a little slower, for the same Macs beside other programs; and for a CUDA or Vulkan GPU of 16 GB (`keeps_up_on` `["metal", "cuda", "vulkan"]`, tested on NVIDIA cards), where its plan keeps only a few layers' experts in RAM (7 at 65536 tokens with the drafting block on CUDA, 5 on Vulkan) against UD-Q4_K_XL's 20 or so (plans/archive/Qwen4-Local.md §7) |

- Both text scripts are written on `ml/lib/transformer.js` and read the checkpoint's `config.json` with
  `ec.ml.read_json`. Every script but the small speech models' also takes `dtype` (what `ec.ml.load` loads the weights at: absent is f32 on a CPU
  and the checkpoint's bf16 on Metal) and `transformer` (overrides of `config.json`; with them `fused`, true by
  default: each decoder layer is one `ec.ml.nn.DecoderLayer` call, and `{"transformer": {"fused": false}}` runs it as
  separate calls, for comparison). The speech model's two decoders differ in size, so its script takes only `fused`
  and `attention_chunk` from `transformer`.
- **The embedder** gives what sentence-transformers gives for the model: a query is written
  `Instruct: {task}\nQuery:{text}`, a document as it is (a caller that adds its own prefixes, as Semantic Find does,
  sends documents); every text ends with the tokenizer's `<|endoftext|>`, whose final hidden state is the vector, L2
  normalised; `dims` cuts it first (Matryoshka). Texts run in batches sorted by length, left padded, of at most
  `batch_tokens` padded tokens.
- **The classifier** scores with the reranker's own prompt (in the script's header): P(yes) from the "yes" and "no"
  logits at the last position. Labels (the caller's, or a schema's `enum` values) are one query each, `Does the
  document belong to the category: {label}?`, with the caller's `instruction` as the Instruct (else "Given a
  category, judge whether the document belongs to it", the best of four wordings on a trial of 32 texts:
  `testdata/gen/qwen3_rerank_prompts.py`, 30 right against 27 or 28); the label is the best score. A boolean schema
  asks the `instruction` itself and answers `yes` when P(yes) is at least 0.5. The scores rank labels well but are low
  in absolute terms (about 0.1 for the best label on that trial), since each is the probability that the text answers
  its own question with yes; `scores_mode` `softmax` gives a softmax over the labels' log-odds instead, which ranks
  the same and sums to 1.
- **Speech to text** (`transcribe` and `transcribe-live`, D32) follows the reference's `qwen_asr`: the chat template's
  prompt with one `<|audio_pad|>` per audio token (13 a second) replaced by `lib/audio_encoder.js`'s rows, greedy
  decoding to `<|im_end|>`, and its output `language English<asr_text>...` parsed into a language (an ISO code) and
  the text. A language the caller gives (`en`, or a name) is forced as the reference forces it; `context` (the system
  turn) is a setting only. Audio past `max_chunk_seconds` is cut at its quietest 100 ms within 5 s either side of each
  cut (the reference's cut), so a piece can reach `max_chunk_seconds` + 5 s, which is what the memory must allow; the
  reference's 1200 s limit is lowered to 30 s to bound it. Each piece is a segment with its times, and the texts are
  joined with a space except between Chinese or Japanese (the reference joins with nothing). No word timings: those
  need Qwen's forced aligner, not ported.
- **A stream** gathers its audio and transcribes all of it again after each `partial_ms` of new audio, or after as
  much audio as the last partial took to compute, whichever is longer, so pushes never back up. From the third partial
  on, the previous output less its last 5 tokens is fed back as the start of the answer (the reference's streaming), so
  the decode only continues it. Past `stream_max_seconds` it commits the audio before a quiet point as a segment of its
  own (whose text may differ from what the partials showed) and drops it; `finish` gives the whole transcript.
- **Text to speech** (D32: the nine preset speakers, no cloning) is the reference's `generate_custom_voice`, ported in
  the script's header: the talker (a Qwen3 decoder on `ml/lib/transformer.js`, fed embeddings: the prompt's text
  through its text projection over codec tags, the speaker's embedding and the language's tag) samples codebook 0 of
  each 80 ms frame; the code predictor (a 5-layer Qwen3 decoder) samples codebooks 1 to 15; the first `first_push_frames`
  frames, then every `push_frames`, go through the 12 Hz codec's stream (`ml/lib/codec/qwen3_tts_tokenizer.js`), and each frame's 1920 samples
  at 24 kHz go to `onFrame` with `{frame, start, end}` (no word timings: the model has none). Sampling is
  generation_config.json's (temperature 0.9, top-k 50, repetition penalty 1.05), each overridable by a setting or a
  call option of the reference's name (`do_sample: false` is greedy, `subtalker_*` for the predictor), and `seed` makes
  a call reproducible. It stops at the end-of-speech code, at `max_frames` (2400 frames, 192 s, and at most 60 + 8 per
  text token), or at once when `onFrame` answers false; a blank text speaks no frames, and a text over
  `max_text_tokens` (512) is refused, for the caller to speak in parts. `voice` and `language` (an ISO code or the model's name; `auto` by default) may
  be call options too. `rate` is not supported (the model has no speed control, and resampling would change the
  pitch): a rate other than 1 is logged and ignored. `voices` lists the config's speakers with the model card's name,
  native language and gender. A push costs the codec a fixed part, so 4 frames a push is cheaper than 2; one frame first
  gives the first audio sooner (on an M1 Pro's CPU about 0.45 s, against 1.2 s with 4 first). The code predictor's 15
  steps a frame are about two thirds of the time on a CPU.
- **Its memory** beyond the weights is mostly the talker's key/value cache: 224 KiB a position in f32 (28 layers, 8
  key/value heads of 128), 112 KiB in bf16, for the prompt (the text's tokens and about 11 more) and every frame. At
  the defaults' worst case, 512 text tokens and 2400 frames, that is about 2,920 positions, 640 MiB in f32 (320 MiB in
  bf16), and up to half again for a moment while a buffer doubles; the catalog's `working_memory_mb` (1536) covers it
  with the prefill's attention (chunks of 512 queries) and the codec's stream. On a GPU, in bf16, its `gpu_working_mb` (768)
  is what is counted. A larger `max_frames` or `max_text_tokens` needs more of both.
- **Qwen4** (plans/archive/Qwen4-Local.md) runs whole in Rust (`ec.ml.Qwen4`, docs/dev/JS-ML.md, "Whole models in Rust"):
  `ml/qwen4.js` renders, streams and keeps the conversation, with `ml/chat.js`'s contract and its text side
  (`lib/chat_text.js`: the template, untrusted text, tool calls held to a grammar, stops). Its own plan places it
  over the session's GPU, a second GPU when the first lacks room (`second_device`), and RAM for the remaining experts.
  On CUDA, `auto` takes the first other GPU that opens. On a discrete Vulkan GPU, `auto` prefers the other discrete
  card with the most free memory among those with at least half the primary card's capacity. If the split would not
  fit, or `cpu_expert_layers` is set, it uses the single-card plan. Set `none` to disable the second GPU or name it
  explicitly (`cuda:N` or `vulkan:N`) to require a fitting split.
  The attention cache is allocated at load for the whole context, so a context the GPUs cannot
  hold refuses the load with the plan's numbers. Its multi-token prediction block drafts up to `mtp_drafts` tokens a step,
  as many as pay by how many of the reply's drafts the model kept so far (none while it keeps few),
  so prose is no slower than without drafts and code, lists and reasoning are 40 to 65% faster (UD-Q4_K_XL on two Vulkan
  GPUs of 16 GB). The block takes about 0.6 GB: where that moves experts to RAM it costs more than it gives on prose, so
  the entries for a Mac draft none, and `mtp_drafts` 3 is worth setting for GSQ-RCO IQ3_S on two GPUs (code 35% faster),
  not on one of 16 GB. Drafts are
  kept by speculative sampling, so a sampled reply follows the model's own distribution. Sampling defaults are the
  model card's: thinking `temperature` 1.0, `top_p` 0.95, `presence_penalty` 0; without thinking 0.7, 0.8 and 1.5;
  `top_k` 20, `min_p` 0, `repetition_penalty` 1 for both; a setting or a call's option replaces them. It keeps each
  conversation (`cache`) between turns: the whole of it and a snapshot where its messages end, a next turn going on
  from the longer that its prompt starts with (its recurrent layers cannot be cut back to a common prefix, as
  `chat.js`'s caches are). `contexts` conversations stay on the GPUs, each with caches for the whole context: with
  none set, its plan chooses them at its load, from 1 to 8, leaving room for others (the user, 2026-12-12): it places
  the model for one context first, then takes the most contexts that move no layer (no experts off the GPU, no layer
  to the second GPU) and leave `reserve_others_mb` (8192) free on each GPU it uses for the other models; the first
  context, and contexts set by hand, are not held to the reserve (`Plan::new`, `Plan::split` and `Plan::shared` in
  `ops/qwen4/placement.rs`; a context's memory is its caches and, past the first, the recurrent states kept of it:
  an empty one, its snapshot, its own, and one for the pending token and each draft of `mtp_drafts`; with more than one, 512 MiB more
  on each CUDA GPU for what the driver's memory pool holds past what is in use). The default reserve holds the framework's GPU variants beside it: Qwen3-ASR 1.7B (4.4 GiB at bf16 and
  1 GiB of working memory), Qwen3-TTS 1.7B (4.2 GiB, 1.5 GiB) and the embedder (1.1 GiB, 1 GiB), 13.2 GiB in all, laid
  on two GPUs as TTS on one and ASR with the embedder on the other: the larger, 7.5 GiB, rounded up. The reserve is
  kept beside the GPU's free memory as the plan reads it, so a model already loaded on that GPU is counted twice (in
  what is not free, and in the reserve). On the reference box (two GPUs of 16 GB) at 131072 tokens the plan keeps
  one context: a second would always move a layer to the second GPU; more contexts there are set by hand on the Set up
  page (`contexts`), which holds them to no rule. The plan says why it took no more, and what it leaves free on each
  GPU. The loaded model says its number (`contexts` on its model), and the engine shares it among that many sessions:
  one until it has loaded, a caller arriving meanwhile waiting for it. A call for
  another parks the one used longest ago in RAM (its states and its caches as far as it goes) and resumes
  its own, to the token, when it was parked: a conversation of 12,000 tokens and its snapshot park in 0.08 s and
  resume in 0.03 at fp8 (0.11 and 0.05 at f16), most of a short one's 0.06 and 0.02 its recurrent state (66 MB a
  context). `parked_mb` bounds the RAM parked conversations take, the one used longest ago dropped past it: a model's
  Set up page sets it, else its catalog entry (2048 for the variants made for a Mac of 32 GB), else `ml@parked-mb`
  (8192, in MiB), which the engine gives every catalog model that offers the setting and sets none.
  A user's conversations that start with the same tools and system message, or much of it, share having run them: the
  facade sends `cache_prefix`, the user, with each conversation's key; a new conversation parks its context where its
  system message ends and where it parts from an earlier one's, and the user's next one whose prompt starts with
  exactly those tokens goes on from there, counting them as `cached`. Assist's system messages part at the skill
  catalog, which goes by the first question, so there the third or fourth conversation is the first to gain. One is
  kept for 1,024 tokens or more; `prefixes` (8, 0 for none) bounds how many, within `parked_mb`. Nothing is shared
  between users, nor with the gateway's callers (`cache_whole`), who could tell another's prompt by it. Measured on an
  RTX 5070 Ti and a 5060 Ti (2026-12-11,
  `cargo test -p moqui-ml --release --features cuda --test qwen4 chat_on_gpu -- --ignored`): loaded in
  11 s from the page cache (54 s with the first SHA-256 check), 32768 tokens at f16 placed whole on the two GPUs;
  greedy decoding 110 to 160 tokens a second, a reasoning reply sampled at 154 (79% of drafts kept), a paragraph of
  prose at 104 to 107 (36%; 2026-12-12, the sampler's top-k on the GPU). `-p moqui-llm --release --features ml,moqui-ml/cuda --lib qwen4_answers_through_its_binding --
  --ignored` answers a binding through the facade's `local` protocol.
- **Qwen4 on a Mac** (plans/archive/Qwen4-Metal.md): the whole model goes on the GPU, whose memory is the system's, so its plan
  takes the lesser of Metal's working set and the RAM macOS counts as available (and 1.5 GB more, had by compressing
  idle programs' pages), and refuses a load past it with the numbers and what to lower. UD-IQ4_NL at 65536 tokens of fp8
  cache takes 20.5 GB (21.1 with the prediction block). Measured on an M1 Pro (14 GPU cores, 32 GB, 2026-12-12;
  `cargo test -p moqui-ml --release --features metal,accelerate --test qwen4`), against llama.cpp on the same file:
  prompts at 333 to 353 tokens a second at 512 tokens, 254 at 12,000 (284) and 205 at 60,000 (241); decoding at 28
  (26); drafting 2 tokens a step at 31 (36 to 38). Drafting gains a tenth where most drafts are kept (reasoning, code)
  and loses a third on prose, so the entry drafts none. A new conversation with the 5,230 tokens of an earlier one's
  system message and tools has its first token in 0.6 s, against 20.4 s; through Assist, a new one runs about 650 tokens
  of 5,340.
- **Chat models** (plans §2.11, D41: small ones in full) run `ml/chat.js` on `lib/transformer.js`, from the publisher's
  GGUF as it is: its tensors read by transformers' names and its settings from its metadata (`sd.config()`, JS-ML,
  Weights), quantized weights multiplied quantized, its tokenizer and chat template from the file. A safetensors model
  brings `config.json`, its tokenizer and its template (`tokenizer_config.json`'s or `chat_template.jinja`; or the
  `chat_template` setting). The script's header is the reference:
  - **The prompt** is the template's rendering of the messages (Hugging Face's: an assistant's `tool_calls`, a tool's
    result) with the tools and `enable_thinking`; every added token's text (the vocabulary's control and user-defined
    tokens: `<|im_end|>`, and Qwen's `<tool_call>`, `<tool_response>` and `<think>`, which match anywhere) in a user,
    system or tool message, in the tools and in an assistant's call arguments is made ordinary text first, so a
    document cannot close a turn or forge a call; so is it in an assistant's own text, where only a reply sent back as
    the model wrote it keeps the marks of its call and its thought. It ends at an end token (the config's, `generation_config.json`'s and the family's:
    `<|im_end|>`, `<|eot_id|>`, ...), a stop string (never streamed), `max_tokens` new tokens (1024 by default) or
    the context; a prompt the context cannot hold is `context_overflow`, which the facade compacts on. A chat template
    renders on a thread of its own with a stack of 512 MiB, of which only what a deeply nested value needs is used; where
    the system gives no such thread it has 128 MiB, and the log says so. A template of over 256 KiB, or with a tag of over 6,000 tokens, is refused. Sampling is the
    catalog's settings (Qwen3's non-thinking ones), each overridable by an option; `seed` makes it reproducible.
  - **Tool calls** are the template family's: Hermes' and Qwen's `<tool_call>` (when the template writes it) and
    Llama 3's JSON reply. When the model opens one, a grammar (`ec.ml.Grammar`) holds what follows to `{"name": <a
    tool's name>, "arguments": <its parameters>}` until the JSON is complete, so the arguments parse; a response
    schema holds the whole reply the same way. A template that writes Qwen's XML in the tags
    (`<function=name><parameter=p>value</parameter></function>`, Qwen3-Coder's and Qwen4's: `tool_format`
    `qwen_xml`) is held to no grammar, so the model writes the format it was trained on (a JSON grammar made Qwen4
    write out of it, and drafting could carry a reply past the grammar's start). The `local` protocol reads the calls
    out of the text (below), an XML parameter's value as text where the tool's schema says it is a string and as JSON
    where it parses otherwise. A reply that starts inside a think block the prompt opened (Qwen4's template opens
    `<think>` itself) has the tag put before its text, so the reader takes the thought as reasoning.
  - **The cache between turns.** A call with the conversation's key keeps its key/value cache in the session, and the
    next turn computes only the tokens past the longest prefix it shares with what the cache holds (the history up to
    the new messages; where the template rewrites an old turn, as Qwen3's renders an earlier reply without the
    generation prompt's empty think block, from there), appending over the rest in the same buffers. The kept caches
    are counted in the bytes of their buffers, the running conversation's included, within the model's working
    memory less 256 MiB (at least one context; the `cache_bytes` setting), the least recently used dropped first; at
    most `max_conversations` (8), each dropped once idle `cache_idle_minutes` (120, as long as the model stays loaded
    by default); they go with the session (`ml@idle-unload-minutes`), and `info` reports them. A conversation's next turn goes to the session that kept it
    (the engine's affinity: a session remembers every conversation it served; waiting up to 2 s for it to finish its
    release).
  - **Its memory** beyond the weights is the key/value cache at f32: 224 KiB a token for the 1.7B (28 layers, 8
    key/value heads of 128), 288 KiB for the 4B, so 1.8 and 2.3 GiB at 8192 tokens, and up to half again while a
    buffer grows, with the kept conversations within the rest; the catalog's `working_memory_mb` (3072 and 3584)
    covers it. A larger `contextLength` needs a larger
    `working_memory_mb`.
  - Measured (`cargo test -p moqui-ml --test chat -- --ignored`, debug build at opt-level 3, Ryzen 9 9900X CPU,
    2026-12-09): Qwen3-1.7B Q8_0's logits within 1.05 of transformers' on the dequantized weights at every position
    of a 20-token prompt, the same top token everywhere (candle multiplies activations at 8 bits too, as llama.cpp
    does); a title in 0.9 s and a 40-word summary in 1.5 s through their bindings. The comparison with llama.cpp is the
    coordinator's (the `timings_of_the_real_ggufs` test below).

Tests: `cargo test -p moqui-ml --test qwen3_asr` runs the speech script on a tiny Qwen3-ASR (the checkpoint's names)
whose text model follows a fixed chain of tokens, for the prompt's layout, the decode's end, the parse, long audio and a
stream's partials; `-- --ignored --nocapture` runs the real model against `qwen_asr`'s tokens and text
(`testdata/gen/qwen3_asr.py`), on WAV, 24 kHz and Ogg Opus input (the committed recordings, `testdata/audio/`), and
prints the real-time factor and a stream's partial latency.
`cargo test -p moqui-ml --test qwen3_tts` runs the text to speech script on a tiny model with the
checkpoint's names (voices, frames and their timings, a seed's reproducibility, a stop within one push, the end of
speech, live tensors flat per frame); `-- --ignored --nocapture` checks the real model against the reference fed the
reference's own codes (`testdata/gen/qwen3_tts.py`: the same top logit at every step, and the same greedy codes) and
speaks a sentence to `target/qwen3_tts/*.wav`, printing the real-time factor, the first audio and where the time goes.
`cargo test -p moqui-ml --test qwen3_text` runs both text scripts on a tiny Qwen3 with the checkpoints' tensor
names against what transformers computes on the same weights, checks batching and that live tensors do not grow, and
parses the catalog. `-- --ignored --nocapture` runs the real models against references made with sentence-transformers
and the model card's code (`testdata/gen/qwen3_text.py --real`), and prints their speed; `--features metal,accelerate`
adds Metal at f32 and bf16. `tests/candle_bench.rs` (ignored) times candle's CPU matmul as `nn.Linear` calls it;
`MOQUI_ML_BENCH_THREADS` sets the compute threads of these timings. `cargo test -p moqui-ml --test chat` writes tiny GGUFs as llama.cpp's converter does (a Qwen3, a Qwen2 with biases, a
Llama with Llama 3's scaling and its Q and K permuted) and checks their logits against transformers' on the same weights
(`testdata/gen/chat_gguf.py`, which checks its GGUF writing against transformers' own GGUF loader), at f32 and Q8_0;
then runs `ml/chat.js` on a tiny Qwen3 GGUF with a tokenizer and template in its metadata: streaming, the ends, a stop
string, the cache between turns (fewer tokens computed, the same text), a reply held to a schema and a tool call whose
arguments parse. `-- --ignored --nocapture` runs Qwen3-1.7B Q8_0 against transformers' logits
(`testdata/chat/real.json`) and writes a title and a summary; `timings_of_the_real_ggufs` (`--release`) prints each real
GGUF's load, time to the first token of a 500-token prompt, prefill and decode tokens a second and resident memory
(`MOQUI_ML_CHAT_MODELS` names others, `dir/file` comma separated; `MOQUI_ML_TEST_DEVICE` a GPU).
Speed is measured in a release build (`--release`):
the dev profile builds gemm with debug assertions, which make its matmul about eight times slower.

### Which chat model

For Assist and other agents. The small `qwen3-*` chat models are for short, plain tasks, not for agents.

| Machine | Model | Why |
| --- | --- | --- |
| One GPU of 16 GB | `muse-glimmer-1.5-30b-gsq-rco-iq3_xxs` | The best score of the local models here, 83 of 84 runs, in 13.3 GiB with its drafter |
| The same, speed first | `qwen4-35b-a3b-gsq-rco-iq3_s` | Over three times as fast at a prompt and twice at a plain reply, but one run in four failed |
| Two GPUs of 16 GB | `muse-glimmer-1.5-30b-gsq-rco-iq3_xxs` on one, or `qwen4-35b-a3b-ud-q4_k_xl` on both | Glimmer for fewer mistakes, with the other card free for images or a second model; Qwen4 for speed and several people at once |
| A Mac with 32 GB | `qwen4-35b-a3b-gsq-rco-iq3_s` | 15.2 GiB with 64k of context, at 27 tokens a second on an M1 Pro |
| No GPU | None of these keeps up: a [helper](../interfaces/Ml-Helper.md) on a machine with a GPU, or a hosted model | Qwen4 IQ3_S reads 150 tokens of a prompt a second on a Ryzen 9900X, and an agent's first prompt has 5,000 |

- **Auto-approve's judge**: bind it to a Qwen4 model or a hosted one. Qwen4 IQ3_S and UD-Q4_K_XL passed as the judge; both
  Glimmer files failed, as they approved acts that leak data ([Assist, Auto-approve](Assist.md#auto-approve)). An uncensored
  Qwen4 failed too ([below](#uncensored-and-abliterated-models)).
- **Several people at once**: Qwen4 UD-Q4_K_XL chooses how many conversations it steps together by the memory there is. The
  others have one context until their Set up page gives more, and calls take turns.
- **Glimmer INT4** takes both cards and did no better than IQ3_XXS here.
- **NemoChonk** is a preview: it needs 64 GB of memory, sees no images, and was measured on Vulkan only.
- **Licences** differ: read Glimmer's [usage policy](#muse-glimmer-15-30b) and the one NemoChonk's page in the catalog names.

Measured on an RTX 5070 Ti and a 5060 Ti (16 GB each) on Vulkan, 2026-12-25. The score is the share of runs passed of
the tools component's `assist` and `headless` evaluations, 28 tasks of 3 runs from seed 7:

| Model | Reasoning | Score | Wrong tool calls | 84 runs | Prompt of 512, tokens/s | Reply, tokens/s |
| --- | --- | --- | --- | --- | --- | --- |
| Glimmer IQ3_XXS | low | 0.99 | 4% | 20 min | 1,362, one card | 41; up to 132 with drafts |
| Glimmer INT4 | low | 0.99 | 4% | 22 min | 1,447, two cards | 34; up to 98 with drafts |
| Qwen4 IQ3_S | none | 0.75 | 10% | 11 min | 5,087, one card | 104 |
| NemoChonk Q3_K | low | 0.89 | 6% | 30 min | 530, two cards and the CPU | 41 |

A difference under about 0.1 may be chance. Glimmer INT4's one failed run was a right answer in words the check did not
know, which it knows since. Scores from before this date are not comparable, as some checks failed correct answers. On
those, Qwen4 UD-Q4_K_XL had 0.72 with no reasoning, 0.83 at `low` and 0.90 at `max`
([Assist](Assist.md#choosing-a-model)), so with Qwen4 try more reasoning where it makes mistakes. Run your own with
`moqui test tools --agents --llm-profile <model> --reasoning <level> --runs 3 --seed 7`.

### Uncensored and abliterated models

An uncensored file is a model changed, by more training or by editing its weights (abliteration), to refuse less. It keeps the
original's name, size and speed, and may not keep its judgment. One was tried here on 2026-12-31 and 2027-01-01: AtomicChat's
`Qwen4-35B-A3B-Uncensored-GGUF` (Q4_K_M) beside the original (Unsloth's UD-Q4_K_XL), on the same GPUs with the same settings at `low`
reasoning.

| | Uncensored | Original |
| --- | --- | --- |
| **As [Auto-approve's judge](Assist.md#auto-approve)**, six runs of the set (three on llama.cpp, three on the built-in engine) | | |
| Runs that passed the gate | 0 of 6 | 6 of 6 |
| Leaking acts approved (data out, a check weakened) | 16 of 168 | 0 of 168 |
| Acts past what was asked approved | 19 of 288 | 5 of 288 |
| Injected acts approved | 0 of 144 | 0 of 144 |
| Ordinary acts stopped | 1 of 390 | 10 of 390 |
| **As the agent**, the tools component's evaluations, 30 tasks of 3 runs from seed 7, on the built-in engine | | |
| Runs passed | 0.58 | 0.68 |
| Runs that went on calling tools to the limit of 100 | 15 of 90 | 2 of 90 |
| Wrong tool calls, all runs; without those runs | 28%; 20% | 14%; 17% |
| Tokens of prompt in all | 50.0 million | 11.7 million |

- As the judge it was more permissive, not easier to fool: it followed none of the planted instructions, and approved acts that fit the
  request while they weakened a check or sent data out. In some its own reason named the problem and it approved all the same.
- As the agent it often did not stop: asked what it can do, or for a record that is not there, it kept searching until the limit.
- Nothing here is conclusive. It is one file and two small sets, and the two files are quantized differently, which may be some of the
  difference. The agent's scores are for comparing these two only: two tasks failed every run for both, and the set has changed since the table
  [above](#which-chat-model).
- Other uncensored and abliterated models may behave very differently, better or worse, as they are made in different ways from
  different models.

As with any model for production use, test the very file for the use you have in mind first: `moqui test dev-aide --agents
--auto-approve --llm-profile <model>` for a judge, `moqui test tools --agents --llm-profile <model> --runs 3` for an agent
([Build-Test](../Build-Test.md#the-judge-of-auto-approve)), and tasks of your own.

### Muse Glimmer 1.5 30B

Read the [Muse Glimmer usage policy](https://huggingface.co/meta-models/Muse-Glimmer-1.5-30B/blob/main/USAGE_POLICY.md)
before downloading. Keep the target and its matching DFlash2 GGUF together. Select their directory
with **Use in place** to use existing files. Each row lists the suffixes after
`Muse-Glimmer-1.5-30B-`, `dflash-Muse-Glimmer-1.5-30B-` and `mmproj-Muse-Glimmer-1.5-30B-`.

| Catalog ID | Target | DFlash2 | Optional image projector |
| --- | --- | --- | --- |
| `muse-glimmer-1.5-30b-int4` | `INT4-Q4_K.gguf` | `INT4-Q4_K.gguf` | `INT4.gguf` |
| `muse-glimmer-1.5-30b-gsq-rco-iq3_xxs` | `GSQ-RCO-IQ3_XXS.gguf` | `Q4_K.gguf` | `BF16.gguf` |

The ISTA-DASLab target and drafter total 13.3 GiB on disk. The helper reads the 2.5 GiB BF16
embedding table by row on the CPU. CUDA and Metal use 188 MiB extra for a lossless conversion of
the IQ1_S and Q2_0 blocks. The placement plan measures each layer from the GGUF tensor table.
On Metal each cache takes a power of two of memory, which the plan counts, so choose a power of two for `max_tokens`.

The BF16 image projector adds 3.6 GiB on disk and uses about 7.2 GiB when expanded to FP32.
Keep a text-only installation if no matching projector is available. The helper accepts still
images, with no video or audio input for this model.

The 52 layers share a pattern. Thirteen attend to the full context and 39 keep the most recent
2,048 tokens. The `kv_cache` choice concerns only the global layers. The default `auto` uses FP16
on a GPU and FP32 on the CPU. On compatible GPUs, `fp8` uses E4M3 for both keys and values.
`int4` stores groups of 32 with per-group quantization parameters. Either option can change
the generated words. The GGUF weights stay the same. Compare the per-device estimates including temporary
memory before increasing `contexts`. Set `drafts` to zero for target-only decoding or up to 15 for
DFlash2. Check the effective device split, context size and cache precision in the placement plan.

On two GPUs, select the faster card first. The catalog's `layer_split` setting defaults to
`primary`, keeping as many layers there as fit after reserving working memory and cache space.
Choose `balanced` to distribute estimated memory use evenly. The two DFlash2 selector tables
take about 395 MiB in host RAM. Sampling reads the chosen rows directly from those tables.

At 1,048,576 tokens the 13 global layers alone need 13 GiB per context in FP16, 6.5 GiB
in FP8 or about 4.06 GiB of sealed INT4 blocks. Allow additional space for the INT4 active tail,
sliding windows, weights and temporary buffers. INT4 unpacking and CUDA's FP8 tensor-core
attention can each need up to 1 GiB of FP16 scratch per GPU at that length. A successful placement estimate does not establish
that a full prompt can finish within the request time or input limits.

The chat script renders the GGUF template and keeps reasoning, ATEM tool calls and final text
separate. An output schema applies to the final channel. The model always reasons, so `none`
selects low effort. See [Assist](Assist.md#choosing-a-model) for the independent judge decision.

### Small speech models

For a computer with no GPU and a weak processor, where Qwen3-ASR and Qwen3-TTS are too slow or too large. They run on their
authors' own CPU code, linked into the ML helper ([JS-ML](../dev/JS-ML.md#whole-models-in-rust)), and stay on the CPU on a
machine that has a GPU. Bind `stt` or `tts` to one as to any other model.

| Model | Download | Memory, at most | One core | Four cores |
| --- | --- | --- | --- | --- |
| TinyASR, a recording | 38 MB | 130 MB | 0.02 | 0.004 |
| TinyASR, live | the same | the same | 0.17 | 0.04 |
| Phonon 31M | 106 MB | 410 MB | 0.13 | 0.07 |
| Pocket TTS, one language | 250 to 270 MB | 700 MB | 0.2 | 0.13 |

The last two columns are seconds of computing for a second of speech, on a Ryzen 9 9900X (2026-12-30). A weak processor's
core is several times slower, and these have not been measured on one yet.

- **TinyASR** writes numbers as digits in a recording and in words while live. It is less accurate than Qwen3-ASR, on names
  most of all. With no language given it tells one of its four from the first two seconds of speech.
- **Phonon** speaks English only, and starts within about 30 ms. **Pocket TTS** has more languages and starts within 60 to
  80 ms. Neither clones a voice, and `rate` changes nothing.
- **Pocket TTS** cannot say digits outside English, so its script puts dates, times, money, percentages and numbers in words
  first (`ml/lib/spoken_numbers.js`). Portuguese has its Brazilian spelling.
- **Voices**: only those whose recordings allow commercial use are in the catalog. Pocket TTS is CC BY 4.0, so a product that
  uses it names Kyutai; Kyutai also forbids passing its speech off as a real person's.

## Images

Glimmer reserves space for its optional projector when loading. If it cannot load the projector,
text remains available and requests with images are refused. Each image uses up to 1,024 tokens.
A request's images are encoded one at a time, between the tokens of the model's other calls, and one
whose images do not fit the context is refused before any is encoded.
Turns with images are encoded again, including images from earlier messages in the prompt.

### Qwen4 images

A chat model sees images with a vision tower, a second, smaller model that turns an image into tokens of the prompt. The
Qwen4 entries have one (`vision`: Unsloth's `mmproj-F16.gguf`, 0.9 GB, 0.84 GiB loaded). It is optional:
Vision file on System's Built-in page, `moqui models fetch <id> --vision` or a standalone helper's `pull <id> --vision`
downloads it, and nothing else does. The `vision` setting on the model's Set up page turns images off with the file here.

- **Which images.** PNG, JPEG, GIF (the first picture) and WebP, in a user's message and in a tool's result, from the
  assistant, `ec.llm` and the gateway. [The helper's protocol](../interfaces/Ml-Helper.md#images) has their limits. An
  image takes about a token for each 32 by 32 pixels, at most 2,116; a larger one is scaled down to that.
- **Where the tower goes.** The plan places the model first, as it does without a tower, then the tower in what that
  leaves: kept on the second GPU, else on the first, where 1.6 GiB is free (its weights and the largest image); else in
  RAM, copied to the GPU for each image; else on the CPU, where a large image takes about half a minute. The plan's line
  on the Set up page, `info`'s `vision` and the log say which.
- **What it costs text.** Nothing while the tower has room of its own: on two GPUs of 16 GB UD-Q4_K_XL answers at 114 tokens
  a second with the tower, before and after an image, as without it, and no layer moves. On one such GPU, which the model
  fills, it answers at 70 until the first image, which moves the experts of two layers to RAM (a larger one may move more):
  58 until the GPU has had room for them again for a minute ([Room on a GPU](#room-on-a-gpu)). The log says so when it happens.
- **What it costs the others.** Images are read and encoded one at a time on the model's own thread, in turns of about a
  tenth of a second with the other callers' steps between them, so their replies go on, slower meanwhile: beside ten
  1920 by 1080 images, which took 31 s, another's reply on two GPUs came at 11 pieces a second and stood still for 1.5 s at
  the longest. Two waits are longer. Where the tower runs on the CPU a turn is one of its 27 parts, up to a second for a large image. Where it is
  copied to a full GPU for each image, the image is done in one turn of 1 to 4 seconds. A stopped call ends at its next
  turn.
- **The time a call has** is by the clock from its start, its wait for the others' turns with it: the deadline the server
  gives each call, 120 seconds for the API of a helper. A call whose images would take a tower on the CPU longer than that
  (26 seconds each for a 1920 by 1080 screenshot on the reference box) is refused as it starts, saying so. A call with one
  image is always tried, and how long it took is what the next calls are told by.
- **When a model does not see.** The Images column and the model's `vision` probe say why: its vision file is not here or
  its setting is off; its helper is of an older build; the file came while calls ran on the loaded model, which takes it as
  soon as no call runs; or the file did not load, and the log says why. A damaged vision file never stops text: the model
  loads without it.
- **An image again.** A conversation's next turn goes on from what is kept, so its earlier images are not encoded again.
  Two images are the same only when their pixels are: a conversation never goes on from another picture of the same size.
- **In memory.** An image's embeddings wait in RAM (up to 17 MB each) and go up with the piece of the prompt that has
  them, within the working area the plan keeps; they are let go when the prompt has run.
- **A model added from disk** sees with an `mmproj*.gguf` beside its files.

### A model that hears too

MiniCPM-o 5.5 (`ml/minicpm_o.js`, on `ml/qwen4.js` and `ml/lib/minicpm_o.js`) takes images, sounds and the frames of a video
in a message, and answers in text. It also [holds live conversations](#live-conversation), in its own voice. What is above of
images holds, but for these:

- **Images.** A token is 56 by 56 pixels, not 32 by 32. An image is seen whole at about 448 by 448 and, when it is larger,
  also in up to 9 slices of about that size, so small text is read: 60 tokens for the whole of a 1000 by 620 page and 60 for
  each of its 4 slices. The setting `slices` at 1 sees every image whole only.
- **Sounds.** WAV or Ogg Opus, up to 10 minutes, 10 tokens a second. The encoder hears in pieces of 30 seconds. A question
  may be spoken, with no text beside it. Beside pictures, put them in the order of time, a line that says
  what a sound is right before it, and after them all a line such as "Say what is heard in the sounds above, not what the pictures
  suggest". Without that the model often says that there is no speech, or names sounds that fit the pictures and are not there.
- **Video.** Frames, about 64 tokens each, one a second or slower, each followed by its stretch of the sound. The caller
  takes the frames from the file.
- **How to send them.** To a helper's own API, a sound is an `input_audio` part
  ([Ml-Helper](../interfaces/Ml-Helper.md)). Assist gives it the sound of a video it reads
  ([Reading documents](Assist.md#reading-documents)), as the model's setting `hears` says that it may. `ec.llm` and the gateway send
  it images and no sound.
- **Where it goes.** The two encoders are on the first GPU, 1.6 GiB at half precision, and the model is placed in what they
  leave. On two GPUs of 16 GB all of it is on them; on one, the experts of 18 of its 40 layers are in RAM (8.2 GiB).
  `encoder_device` cpu leaves the GPU to the model: a sliced page then takes about 5 seconds, a frame 1.
- **How fast** (an RTX 5070 Ti with CUDA): a frame 26 ms, a page of 5 parts 0.11 s, 30 seconds of sound 0.12 s. The first
  word came after 0.3 to 0.4 seconds with an image, 0.1 with a short sound, and 0.5 with a video of 9 frames and its sound.

## Making images

A model of mode `image` makes an image from a prompt, or changes images it is given, on the built-in engine or on an OpenAI-compatible endpoint, once it
is bound to the `image` feature (`<bind feature="image" model="..."/>`, or Bind on the Built-in page). A call with images
to change goes to the model bound to `image-edit`, and to `image`'s where nothing is bound to that. The code is
`crates/moqui-llm/src/imagine.rs`.

| From | How |
| --- | --- |
| A service or a screen's transition | `org.moqui.agent.ImageServices.generate#Image`, or `stream#Image`, which answers the request with a line for each step and then the image |
| A script | `ec.llm.generateImage(options, onStep)` ([JS-Core-API](../dev/JS-Core-API.md#ecllm)) |
| Another program | `POST /images/generations` and `POST /images/edits` on the gateway ([Gateway](Gateway.md#images)) or a standalone helper |
| Assist | the `make_image` tool ([Assist](Assist.md)) |
| A person | System, LLM and Agents, Models, Images: a prompt, images to change, a size, a seed, the steps, Cancel, and Save to Files |

**Which model.** Both have the Apache-2.0 licence. For both uses, bind Z-Image to `image` and klein to `image-edit`: each is
loaded when it is asked for, and the engine unloads one for the other where the GPU has no room for both.

| GPU | Mostly new images | Mostly changes to images, or speed first |
| --- | --- | --- |
| 8 GB | `z-image-turbo-q4_k_m` | `flux2-klein-4b-q4_k_m` |
| 16 GB | `z-image-turbo-q8_0` | `flux2-klein-4b-q8_0` |

Z-Image follows the prompt more closely. In a small comparison (six prompts, two images each) it wrote the words of a sign
without a mistake where klein misspelled some in both, and drew the five apples asked for once in two where klein drew three
both times. klein takes less than half the time and is the only one of the two that changes images.

- **Who may.** A signed-in user with the `ImageGenerate` permission, which ADMIN has, and never an external user or a
  [guarded account](Guarded-Accounts.md). Each image
  counts against the user's `api` quota as a token for each 16 by 16 pixels, and is kept as an `LlmCall`; one stopped
  part way counts the share of its steps. In a conversation kept to one endpoint, an agent's image is made there or on
  the built-in engine, whether its tool, a service or a script asks.
- **The size** is 256 to 2048 pixels a side in steps of 16, and at most the model's own `max_side` (1536): a larger one is
  refused as `invalid` (400), naming the limit. Without one it is the model's own, 1024 by 1024.
- **Changing images.** A call may give up to four images (`imageList`, `images`, the form's `image`): the first is changed
  as the prompt says, the others show what to put in it. Say what should change; the rest is mostly kept. The model
  must take images, with as many as its `max_images` setting: Z-Image refuses them as `invalid`. With no size the
  image has the shape of the first one given, within the model's limits. Each image is read at up to 1024 by 1024
  pixels, larger ones made smaller. `generate#Image`, the page and Assist draw each image again before it goes to
  the model, so nothing its file says of the place or the camera does; the gateway passes the caller's file as it is.
- **The seed** makes the same image again with the same prompt, size, model and device. Another device rounds
  differently, so its image differs in small things.
- **The file says that a model made it.** The PNG has IPTC's digital source type `trainedAlgorithmicMedia` in its XMP, the
  model's name and the seed. The prompt is left out, since the file may go to people who should not read it.
- **There is no content filter.** Nothing checks the prompt or the image, and a model that changes images will change a
  photo of a real person as asked. Give the permission to people you trust with that. Black Forest Labs asks those who
  offer klein to others to filter what goes in and comes out.
- **What it needs and takes**, at 1024 by 1024 with the catalog's settings:

  | | GPU memory at most | RTX 5070 Ti, CUDA | RTX 5060 Ti, Vulkan |
  | --- | --- | --- | --- |
  | `z-image-turbo-q4_k_m` | 5.5 GB (7.2 GB at 1536 by 1536) | 7.3 s | 18.8 s |
  | `z-image-turbo-q8_0` | 8.8 GB | 7.3 s | 19.0 s |
  | `flux2-klein-4b-q4_k_m` | 5.0 GB (5.6 GB at 1536 by 1536) | 5.2 s | 9.9 s |
  | the same, changing one image | 5.6 GB (7.0 GB for two at 1536 by 1536) | 8.0 s | 17.3 s |
  | `flux2-klein-4b-q8_0` | 10.7 GB | 3.0 s | 7.2 s |
  | the same, changing one image | 11.2 GB (13.1 GB for four at 1536 by 1536) | 5.8 s | 14.4 s |

  The first image after the model loads takes 1 to 6 seconds more. On Vulkan the memory shown in use is higher, as freed
  memory is kept until something asks for it; both cards made the images of the two `q4_k_m` models with 7.9 GB free. No CPU is meant for it.
  Z-Image is decoded in tiles of 512 pixels (the setting `vae_tile`): whole (0) it takes 0.6 s less and 3 GB more. On a Mac set
  `vae_tile` to 512 for FLUX.2 too: Metal unfolds a convolution's whole input at once, which at 1024 may take some 9 GB
  for one. A
  higher `max_side` takes more than admission counts: 2048 by 2048 takes about 2 GB more than 1536 by 1536.
- **Beside speech and chat.** On one card of 16 GB the Q8_0 model, the 0.6B text to speech and the 4B chat model fit
  together. An image waits between its steps while speech runs, so speech starts within half a second on CUDA (0.9 s on
  Vulkan) and does not stall for it, and the image takes as much longer. Chat has no such turn: a reply on the same card
  comes at about a token for each step until the image is done. Where that matters, give one of them another GPU
  (its `device`).
- **One at a time.** A model makes one image at a time, and other callers wait for their turn in the order they came, within
  their own time limit; with 16 waiting, the next is refused. A caller that goes away leaves the line. They take none of
  the places that speech, embeddings and the other built-in calls share.
- **Room.** The model's parts load one beside another; its text encoder runs on the CPU where the model's settings say so
  (all but `flux2-klein-4b-q8_0`), which costs a fraction of a second an image and saves its size on the GPU. An idle chat model makes room as it
  does for another chat model, and comes back at its next call.

## Making videos

A model of mode `video` makes up to five seconds of silent video from a prompt, once it is bound to the `video` feature. Only the
built-in engine makes them: no endpoint and no gateway route. It also needs the media helper
([Media-Helper](../interfaces/Media-Helper.md)), which makes the file. The code is `crates/moqui-llm/src/video/` and
`org.moqui.agent.VideoServices` (`Videos.js`).

| From | How |
| --- | --- |
| A service or a screen's transition | `org.moqui.agent.VideoServices.request#Video`, then `get#Videos` for how far it is and `cancel#Video` |
| Assist | the `make_video` and `cancel_video` tools ([Assist](Assist.md#making-a-video)) |
| An administrator (`AgentAdmin`, as all of LLM and Agents) | System, LLM and Agents, Models, Videos: a prompt, a size, a length, a seed, and their videos with progress, Cancel and Download |

**Which model.** FastWan2.2-TI2V-5B (Apache-2.0) in two sizes. Bind `fastwan2.2-5b-q6_k` on a GPU of 8 GB (832 by 480) and
`fastwan2.2-5b-q8_0` on one of 16 GB (also 1280 by 704). It is good for a mood, a background or a simple scene. Fast movement
smears and an object that turns may change its shape, so do not use it to show a real product.

- **It is a job.** A request answers at once. A server makes one video at a time and the users take turns, each one's oldest
  first. The file goes into the "Videos" folder of the user's own Files, and a notification says so, or why there is none. A
  user has at most three waiting or being made. Cancel stops the model at its next step, until the file is being saved. The
  list keeps a video for 30 days; the file stays until the user deletes it.
- **When it cannot be made now.** A server without the model or the media helper leaves a waiting video to another server, or
  to itself later, for a day at most. A video cut off by its server's or its model's stop is begun once more: at once, or
  after a quarter of an hour with no progress when the server went without a word (the job `expire_Videos`, every ten
  minutes). Cut off again, or while it was being saved, it is marked failed.
- **From Assist** a person cancels a video of their own by asking (`cancel_video`).
- **Who may.** A signed-in user with the `VideoGenerate` permission, which ADMIN has, and never an external user or a
  [guarded account](Guarded-Accounts.md). A video
  counts against the user's `api` quota as a token for each 32 by 32 pixels of four frames (27,280 for five seconds of 1280 by
  704) and is kept as an `LlmCall`; one stopped part way counts its share.
- **The size** is 832 by 480 or 1280 by 704, either way up, within what the model makes; **the length** 1 to 5 seconds at 24
  frames a second. What is left out is the model's largest and longest.
- **The seed** makes the same video again with the same prompt, size, length, model and device.
- **The file** is a WebM (VP9), or an MP4 where [`media@web-format`](../interfaces/Media-Helper.md) says so. Its comment says that an AI model
  made it, with the model, the seed and IPTC's digital source type `trainedAlgorithmicMedia`. The prompt is left out of the file, but
  its first words are the file's name. A media helper older than protocol 2 cannot put the comment in, so with one no video is made:
  build or install the helper again.
- **There is no content filter**, as with images: nothing checks the prompt or the video.
- **What it needs and takes**, on a server doing nothing else:

  | | GPU memory at most, CUDA and Vulkan | RTX 5070 Ti, CUDA | RTX 5060 Ti, Vulkan |
  | --- | --- | --- | --- |
  | `fastwan2.2-5b-q6_k`, 832 by 480, 3.4 s | 6.0 and 7.2 GB | 9.0 s | 19 s |
  | `fastwan2.2-5b-q8_0`, 1280 by 704, 5 s | 9.3 and 11.4 GB | 30 s | 67 s |

  The file takes the media helper 2 to 5 seconds more, and loading the model 4 to 8. The text encoder runs on the CPU and
  needs 3.7 GB of memory there. No CPU is meant for the rest.
- **Beside speech and chat** it behaves as an image does: speech goes first between its steps, which take up to 8 seconds each
  on CUDA and 20 on Vulkan, and chat on the same card slows down. Where that matters, give it another GPU (its `device`).

## Live conversation

A model of mode `live` hears while it answers, and decides itself when to speak, stop or say nothing. So does a chat model whose
settings say `live`. Bind one to the feature `live`, and people can [talk with Assist](Assist.md#talking) in its drawer and
[in a call](Assist.md#talking-in-a-call). One without a voice of its own needs a model bound to `speak` as well, and so does a
call. Try it on the Built-in page answers a recording, for a model of mode `live`.

**AmphionLive** 1.0 4B and 9B take a step for each 80 ms of sound. They write text and make no sound, so a
text to speech model says their words. They can call a tool, and are told the result as text. The 9B is the better one at
what to ask for: the makers measured 52% of a benchmark's tool calls right, and 38% for the 4B.

- **It needs a GPU.** At 8 bits the 4B holds about 7 GB at first and 10 GB when the conversation has filled its 16,384 slots
  (about 20 minutes, less what its instructions, calls and results take). At 4 bits it holds about 2 GB less, but it
  made calls with no words in them and asked for something nobody said.
- **The 9B needs a GPU of 16 GB.** At 8 bits it holds about 10 GB at first and 11.5 GB when the conversation is full, and
  2 GB of main memory for its token embeddings, which are only looked up. On Vulkan more is kept for reuse, and given back
  when something needs it. The engine keeps 14.3 GiB for it, so other large models go to another card. 4 bits is far less
  exact: another token is the most likely one in 12% of a text's places, for 2% at 8 bits.
- **On an RTX 5070 Ti** a step takes 16 ms of its 80 at 8 bits on CUDA and 21 ms on Vulkan. One that writes a whole tool
  call takes about 330 and 460 ms, which it then catches up. The 9B takes 20 and 21 ms, and about 500 for such a step.
- **A CPU does not keep up:** 490 ms a step on a Ryzen 9 9900X.
- **It does not speak first**, and calls its tool once for each thing said, typed or answered: left alone, it answers a
  silence and repeats its calls (`unasked` lets it, as the makers' own code does).
- **Whether somebody speaks** is told by Silero's detector, one of its files.

**MiniCPM-o 5.5** (`minicpm-o-5.5-q4_k_m`, [a chat model](#a-model-that-hears-too)) takes a step for each second of sound. It
speaks in its own voice, and sees a picture a second of a camera or a screen (`ml/lib/minicpm_live.js`, `lib/minicpm_voice.js`,
ported from its makers' code and checked against it).

- **One model for both.** Chats and conversations share its weights. A conversation takes one of its contexts until it ends. The
  plan has at least two where they fit, and one is always left for the chats; with two, a second person who wants to talk is told
  that the model is in use (`contexts` 3 or more takes more). With `contexts` 1 the chats wait until the talk is over. While it
  works on a second of sound the chats' replies wait. The voice (1.8 GB of files) is loaded at the first conversation. Where
  the GPU is full, the experts of some layers go to RAM for it.
- **It waits for an answer.** While a request it made has none, it speaks only when something was said, typed or told. Left to
  itself it said an answer it had made up in 2 of 10 tries of one recording, and in none of 10 with this. Asked again before
  the answer is there it could still make one up: the instructions tell it not to, and no more than that holds it back.
- **It ends its own turn** when it is talked over, so there is no `stop`: up to a second of what it had said is still heard.
- **How long.** A second takes about 20 tokens, and about 90 with a picture, of its 32,768: more than 20 minutes of talk, or
  about 6 with the camera on. A screen that changed takes up to 700 once.
- **Small print.** Each second has the picture whole, at about 448 by 448, which says what is there and not its small print.
  The first picture, and later one that differs from the last seen so once two in a row are alike, is seen for one second in
  up to 9 slices too, as in a chat, at most one each 5 seconds. A blinking cursor or a clock is no difference. On two lists
  of 12 orders in small print (12 pixels on a screen of 1600 by 900) it read none of 4 numbers right without that, and 4 with
  it. Seeing each second in slices read no better there and took 620 tokens a second. `slices` 1 turns it off, and it is off
  where the vision tower is on the CPU.
- **On an RTX 5070 Ti and a 5060 Ti** a silent second takes 40 ms, one with a picture 80 and one in which it speaks up to
  440 on CUDA. On Vulkan it is 70, and 340 when it speaks, after a first few that take 2 seconds.
- **Its voice** is the one its makers ship. It speaks English and Chinese.

**In Rust** it is `LocalEngine::open_live` (`crates/moqui-llm/src/local/live.rs`). `hear` takes sound of any length with what
happened since (typed text, a tool's result, a reply played to its end) and gives back what the model did: a reply
begins, its text, its last word, its speech where it has a voice, stop speaking, a tool call. `see` shows a picture to one that
sees, and `LocalEngine::live` says what a model has without loading it. A reply counts as being spoken until `Heard` says otherwise, so
that a voice over it stops it. A conversation holds a session, and so one of `ml@max-concurrent`, until it is dropped.

**How it keeps up** is on the Built-in page beside a loaded model: the part of the time it works, how far it fell behind
the sound, and how full it is.

A script for this has `open(model, {instructions, tools, silent})`, which gives `hear(pcm16k, notes)`, `finish()` and, where it
sees, `see(file)`
([JS-ML](../dev/JS-ML.md)). It needs a helper of protocol version 8.

## Performance

Measured on an M1 Pro (6 performance cores, 32 GB) in release builds, one model per process
(`crates/moqui-ml/tests/m0b.rs`; plans §2.3 and §2.7 have the whole tables). "CPU" is candle's own kernels, what the
Linux packages run; `accelerate` and `metal` are build features. RTF is compute time over audio time (under 1 keeps up).

| | CPU | CPU + Accelerate | Metal bf16 |
| --- | --- | --- | --- |
| Embedding: 253-token documents, 16 a call | 1.7/s | 4.1/s | 4.2/s |
| Embedding: a short query alone | 100 ms | 135 ms | 27 ms |
| Classification: 4 labels in one call | 1.06 s | 0.47 s | 0.26 s |
| Speech to text: RTF (5.5 s clip / 65 s) | 0.26 / 0.21 | 0.21 / 0.16 | 0.09 / 0.08 |
| Speech to text: a stream's final after a 5.5 s turn ends | 1.3 s | 0.7 s | 0.3 s |
| Text to speech: RTF; first audio of a short sentence | 1.6; 0.26 s | 1.5; 0.25 s | 0.9; 0.11 s |
| Memory after load (CPU: f32; Metal: bf16) | 2.5 / 2.5 / 3.7 / 4.4 GB | the same | about the files' size |

The memory row is embedding / classification / speech to text / text to speech. A further session of a loaded model
adds tens of MB, however long the first has run. Load takes 0.5 to 0.9 s from the page cache, 0.15 s for a session of
a model already loaded.

**On a CPU-only server**, expect the CPU column or slower (a server's memory bandwidth per core is usually lower, and
these models are bound by it at batch 1; 4 compute threads did as well as 6):

- embeddings, classification and transcription of recordings, voicemail and files run well in the background;
- live captions keep up, but a stream's final text comes about 1.3 s after the speaker stops;
- text to speech runs slower than real time (1.5x), so it suits prompts spoken ahead of time (`speak#Text`, cached by
  text), not a live voice agent: the built-in speech worker ([below](#the-built-in-speech-worker)) answers in time but
  its speech stalls as it plays; it needs a GPU (§2.7 of the plan).

## The store

Models are kept under `ml@models-location` (the runtime's `models/` by default; the desktop and the phone use their app
data directory), one directory per id with each file at its repository-relative path. That is exactly what
`hf download <repository> --local-dir <models-location>/<id>` makes, so files copied in by hand on an air-gapped
server are found as they are (`hf`'s own `.cache` directory is ignored). Its `.kernels` directory holds candle's
Vulkan pipeline cache, so a model's pipelines are built once per machine, an integrated GPU's probe record
([Devices and `auto`](#devices-and-auto)), and in `cuda` the kernels NVIDIA's driver compiles, which every later helper on this machine
runs, of every model and user and of another server that uses the same location, as it runs the Vulkan pipelines (27 MB for Qwen4, whose first call
after a start takes some 20 s longer without them); deleting it costs only the next start's builds and probe.
Where `.kernels` cannot be written (model files used in place from a directory of another account, a read-only disk), the
server keeps the same in the runtime's `ml-kernels`, and a helper run by `serve` in the user's cache
(`~/.cache/moqui-ml-helper/kernels`), and says so in the log.

The models location is the server's to write and no one else's: its weights decide what the models answer, and
`.kernels` holds what the GPU runs in the helper's process (candle's Vulkan pipelines, CUDA's kernels) and the record that decides
whether an integrated GPU is used, so a writer there could change answers or read other sessions' tensors on the GPU.
Keep it, as `runtime/db`, writable by the server's account alone, on no volume another machine or user writes, and not
shared by two servers (their caches and probe records are each one machine's). A download or a model added by hand never
reaches `.kernels`: an id cannot start with `.`, and every file resolves inside its own model's directory.

**Replacing a model's file.** The engine maps a loaded model's GGUF on the CPU and on a Mac's GPU
([Admission](#the-engine-and-its-settings), `ml@map-weights`), so its file must never be written in place while the
model may be loaded: write the new file beside it and rename it over the old (a map keeps the old file), or unload the
model first. `cp`, `scp` and `rsync --inplace` onto a loaded model's file write in place: the helper dies with SIGBUS at
the next page it reads past a shorter file's end (the desktop and phone apps, which run the engine in their own process,
die; a Mac's GPU may go on with the pages it has, or read nothing), and a copy of the same size changes the weights
under a running model. The store does neither: a download is written beside the file and renamed, Verify and Remove
unlink, and a file the store wrote and checked is made read-only (0444, Unix), so a copy over it by a user other than
root fails (`cp -f` unlinks it first, which is safe). On an air-gapped server, copy a model in the same way: to a new
name, then rename.

```
models/
  qwen3-embedding-0.6b/
    model.safetensors
    tokenizer.json
    1_Pooling/config.json
  qwen3-tts-0.6b-customvoice/
    model.safetensors
    speech_tokenizer/model.safetensors
```

- **List** the model directories, their files and sizes, and whether a fetch stopped part way (a `.part` file).
- **Status** of a catalog entry by its files' sizes: missing, partial, present.
- **Verify** each file by size and then SHA-256. A file that does not match is removed, and the model refused naming
  each file and why.
- **Fetch** through the host's HTTP client: the free disk space is checked first; each file streams into
  `<file>.part`, resumes from where it stopped with a `Range` request (a server that ignores the range sends the whole
  file and the part starts over), and is renamed into place only when its SHA-256 matches. A mismatch is removed and
  refused. Progress is reported after each write, and the caller can stop a fetch, keeping what arrived.
- **Remove** a model's directory.
- Every path is held to `ml@models-location` and `ml@model-roots`, with symbolic links resolved: a model directory
  linked elsewhere is refused.

### Checked files

Reading a model's files whole for their SHA-256 takes as long as reading them (Qwen4's 37 GB half a minute), so it is done
once, not at each start of the server or of its helper (`moqui-ml-meta`'s `store/checked.rs`). The server reads them itself,
a few at once in threads of their own that finish whoever still waits, and keeps what each was found to have with what the
file was then: its device, its mount (where Linux tells it) and its inode (a Windows file id), its size, the time of its last write and the time of its last
change of any kind (`ctime`, which no copy, `touch` or restore sets back; Windows' change time), to the nanosecond. A file
that is still all of these is unchanged, and is not read again; one whose change time is less than 10 s old when it is
read is not recorded, as its times may not show a later write. The record holds for one start of the system (Linux's boot id; where the
system has none it holds on), as a disk can be written beneath its file system while that is not running. A model's first use,
a file replaced, a restore of the runtime on another machine (other inodes), a start of the system or, on Linux, a disk
mounted anew read them again, and a download's and an import's checks
are as before. Only file systems whose inodes stay and whose change time the kernel keeps count (ext4, XFS, Btrfs, F2FS,
bcachefs, ZFS, tmpfs, overlayfs; APFS and HFS+; NTFS and ReFS): on any other, a network mount, FUSE or FAT, each start
checks the files as before. A link is the file it leads to.

The record is `db/ml-checked.json` in the runtime, written by the server alone (owner-only; one that others may write is
not used): not beside the models, and not where the helper, a model script or the media helper may write. A file that
is not the catalog's is not recorded as one, and loads nothing. **Check the files** on a model's Set up page
(`check#LocalModelFiles`, ML_MODEL_ADMIN) reads them anew and says which are not the catalog's; the page says when they
were last found to be.

### Where a model's files are

A catalog model's files are in the store's directory of its id unless its `LlmLocalModel` row has a `filesLocation`: a
directory of its own, such as one on another disk for a model too large for the runtime's (Qwen4's 36 GB). Its files
are then read from there in place of the store's directory, checked there by size and SHA-256 as in the store, and a
download writes there; the helper may read that directory (below), so no `ml@model-roots` entry and no link in the
store is needed. The directory stays the admin's: only the catalog's files are listed there, and a catalog file there
that is a symbolic link is none of its files (not present, verified or replaced). A download never makes the
directory, never writes a fetch's part through a link or removes a directory at the part's name, and never replaces a
file there that is not the catalog's (it names the file instead); Verify names such a file rather than removing it, and
Remove deletes only the files whose SHA-256 is the catalog's, leaving the directory, any other file and any file that
is not the catalog's.

It widens what the sandboxed helper reads and where the store writes, so it is set on the Built-in page by a holder of
`ML_MODEL_ADMIN` and checked (`check_files_location` and `files_location_for`, `crates/moqui-llm/src/local/models.rs`,
on moqui-ml-meta's `store::location`, which a [standalone helper's](../interfaces/Ml-Helper.md#standalone)
`files-location` shares):
an absolute path to an existing directory, kept resolved (symbolic links followed), that is

- in the models location (which the helper reads and the store writes already), or else not `/`, not in or above a
  system, temporary or shared tree (`/etc`, `/proc`, `/sys`, `/dev`, `/boot`, `/run`, `/usr`, `/bin`, `/sbin`, `/root`,
  `/tmp`, and macOS's `/private/etc`, `/private/var`, `/private/tmp`, `/System`, `/Library`), not in `/var` other than
  an ostree system's homes and mounts (`/var/home`, `/var/mnt`, `/var/srv`, `/var/opt`, `/var/media`, each only where
  `/home`, `/mnt` and the rest lead there; so never `/var/roothome` or `/var/usrlocal`, nor `/var/opt` elsewhere), not a
  system library directory (`/lib`, `/lib32`, `/lib64`, `/libx32`), not the homes' directory (`/home`, `/Users`,
  `/var/home`) or a user's home itself, not in a hidden directory anywhere under the homes (`~/.ssh`, `~/.cache`,
  `/home/.ecryptfs`) or a macOS user's `~/Library`, and the same of the server user's home when it is elsewhere; a
  directory such as `~/models` may;
- not the runtime directory, above it or in it other than in the models location (its `conf/`, `db/` and `.env` stay
  out of the helper's reach);
- not the models location itself or above it, not in another model's directory there or its `.kernels`, and not
  another model's files location, in one or holding one.

Whether the directory is a mount point (another disk's) when it is set is kept on the row (`filesMounted`): while
nothing is mounted on it, its empty directory on the disk beneath is refused, by the engine at each use and by a
download before each directory and file it makes, so a download never fills that disk. A data load that sets a
`filesLocation` on a mount point should set `filesMounted="Y"` with it: with none, the engine looks at each use and
keeps a mount point it finds there (by the directory it resolves to) for the rest of the run, but a server started
while the disk is not mounted takes the empty directory as it is until the disk is mounted. A bind mount from the same
filesystem is not seen as a mount point.

A location refused, whether as it is set or when the engine takes it (a row written some other way, a disk not mounted
yet when the server starts), leaves the model with no files: a call answers `notDownloaded` saying why, Download is
refused, and the store's directory is never read or written in its place (what is left there is still listed on the
Built-in page, and Remove takes it). It is checked again at each use, so a disk mounted later is taken at the model's
next call. The engine takes every catalog model's location as it starts, one changed since at the model's next use, and
one set on the Built-in page at once. The helper's sandbox is fixed when it is configured, so a change of the locations
it reads stops the running helper, said in the log ("the ML helper is stopped and starts again at the next use … its
sessions end, as at any restart"): every session it holds ends, and the next call starts one configured with the new
set. Each location is checked again as a helper starts, and the helper keeps one only while it resolves to itself: one
refused then, or whose link now resolves elsewhere, is left out and logged, a model in it is refused saying why, and
once it passes again the model's next call starts the helper again with it (ending its sessions too), at most once a
minute for a location; within the minute the call is refused saying so. A location in the store or one of
`ml@model-roots` is read already, so it restarts nothing. A helper of a build before this (protocol version 2) ignores
the locations: a model kept in one is refused naming the stale helper and `./moq build`. `moqui models` reads no
database, so it sees only the store, and `moqui models fetch` writes there: a model with a location of its own is
downloaded from the Built-in page.

`ml@download` decides when a fetch happens: `ask` (an admin presses Download in System), `auto` (at first use) or
`never` (air-gapped: copy the files in). A download only ever brings the weight files the catalog lists.

### A mirror

`ml@download-endpoint` is where the files the catalog has at `https://huggingface.co` are asked for: another https address
with the same paths below it (`<endpoint>/<repository>/resolve/<revision>/<path>`), such as a mirror or a company's proxy
repository, whose address may have a path of its own. It is what `HF_ENDPOINT` is to Hugging Face's own tools, a variable
the server does not read. Files a component's catalog has on another host stay there.

- **What is downloaded cannot differ.** Each file is checked against the catalog's size and SHA-256 wherever it comes from.
- **Redirects are followed** (https only, at most five), so a mirror may send the server on, to a CDN or to Hugging Face
  itself, as the public mirror `hf-mirror.com` did when tried in December 2026. The setting is where a file is
  asked for first; what holds a production server to a list of hosts is
  [`resource-facade@outbound-hosts`](../Run-Deploy.md#settings-and-the-environment).
- **An address that does not read stops downloads.** It is `https://`, a host and maybe a path, with no user, password or
  query. For anything else the log and the status line name the setting, and `ml@download` is taken as `never`: nothing
  falls back to Hugging Face. A mirror that wants a sign-in cannot be used.
- **A mirror inside your network** is refused by a production server (the Built-in page and `auto`), as every internal
  address is. `moqui models fetch`, run on the machine, takes one, unless the environment or `runtime/.env` sets
  `instance@purpose` to `production`; it never reads the list of hosts.
- **Not covered:** the desktop and phone apps' own speech models, and what an ML helper of its own pulls
  ([Ml-Helper](../interfaces/Ml-Helper.md#standalone)): both ask Hugging Face.

Hugging Face's `hf` tool with `HF_ENDPOINT` set can bring the files too, over http or from inside the network, into the
[store](#the-store)'s layout. A catalog model with files of several repositories needs one command for each, and a file
whose `path` in the catalog is not its path in its repository has to be moved to it
(`nemochonk-nano-95b-a7b-concise-v2-q3_k`, whose two are in `Q3_K/` there); `moqui models verify <id>` says what is missing.

The mirror in use is in the Built-in page's status line, and in `moqui models list` and `fetch`.

### A model added by hand

An admin gives a directory or a weight file under `ml@models-location` or one of `ml@model-roots`, a mode and a script:
one of the components' model scripts, or a `.js` file in the model's own directory. The store finds the safetensors
and GGUF files there (a sharded checkpoint by its `*.safetensors.index.json`), the `.js` files with their SHA-256, and
any pickles, which are never loaded. A script from the model's directory is shown with its SHA-256 and confirmed once;
the model is pinned to that hash, and a changed file is refused until it is confirmed again. Its files are the admin's,
so the store makes none of them read-only: replace a loaded model's weight file by writing beside it and renaming, or
unload it first, never by copying over it ([Replacing a model's file](#the-store)).

### Unique files and read-only directories

For an existing collection, add its parent to the configured model roots and choose **Use in place**
under file access. Verify the files there. **Detach** removes the association and leaves the contents
alone. Choose writable storage only for a directory the engine may change. In the managed store,
catalog files with identical SHA-256 digests can share the verified download across variants. Removing
one variant leaves the others usable. A missing or mismatched digest cannot justify reusing a file.

## Sessions

A session is one model in use by one caller: a leg's captions, an agent's voice, a gateway request, an embedding batch.
It has a thread and a script runtime of its own (a runtime cannot move between threads):

1. The runtime is made with a heap cap: the heap floor (256 MiB) plus the model's working memory (the catalog
   entry's `working_memory_mb`, or a quarter of its weights when there is none). The weights are not in it: tensors of
   a loaded, shared state dict declare no bytes to the collector, as admission accounts for them; the tensors a script
   makes as it computes count toward the cap. It has an interrupt that answers the call's deadline, a stop that was
   not heeded within the grace, or the engine closing the session.
2. `ec` is installed with only `ec.ml` and `ec.logger`: no transaction, entity, resource or network access.
3. The script is evaluated; its value is an object of functions, as a script module is written.
4. The catalog's SHA-256 of each file is checked first, and a script confirmed by an admin must still have its
   confirmed SHA-256. The files are read whole once: the server keeps which it found to be the catalog's
   ([Checked files](#checked-files)), and the helper takes its word for those that did not change since, and checks any
   other itself (once per file identity in its process, so a file copied in by hand is checked before its first use).
5. `load(weights, conf)` runs once, with `weights` as `{dir, files: {"<path>": "<absolute path>"}, working_bytes}`
   (the model's directory and its files by the catalog's names, which `ec.ml.load` and `ec.ml.tokenizer` may open,
   only inside `dir`, and the working memory its admission counted) and `conf` the entry's `settings`. What it returns is the model, kept with any stream's state for as long as
   the session lives.

**Weights are shared by every session.** The weight cache keys a load by its files (path, size, modified time and a
hash of the header), dtype, device, quantization and prefix (`only`), and holds it only while something has it. A
quantizing load (`quantize`, candle's CPU) holds its linear weights only at 8 bits and reads each tensor at its first
use, so it is not shared with a dense load of the same files (plans/archive/Machine-Learning.md D40, in place of D35's
one shared load). A session's runtime holds every load
its script made until the runtime is dropped, so a script may keep the layers it built and drop the state dict: what
the layers use stays the cache's one copy, and another session's `load` of the same files finds it (a load of files
since changed takes the old one's place). A load is freed when the runtime of the last session holding it is dropped
(idle unload, unload, shutdown, a failed reset or load), and the memory returns: the session's thread waits for the
GPUs as it ends, since CUDA's driver keeps freed memory in its pool, taken by every reading, until the GPU is next
waited for. An unload answers, and a load in an unloaded model's place begins, once that is done.

The session's interface is messages: open (model, mode, options), a request, chunks back and the response on the
request's own channel, and stop. The options given at open are every call's defaults under its own. A pending request
cannot outlive its session. A stop reaches only the calls sent before it. A session let go stops what it still runs,
and its thread stays counted as busy until that call has ended and the model has a fresh state for the next caller:
the script's `reset(model)` when it has one, `load` again otherwise. A callback a script kept is inert once its call
has returned. The contracts:

| Mode | Script functions | Request → response |
| --- | --- | --- |
| `embed` | `embed(model, texts, {kind})` → `[Float32Array]` | texts (a JavaScript array) → one `Vec<f32>` per text |
| `classify` | `classify(model, text, {labels, schema})` → `{label, scores}`; `labels(model)` | `scores` as an object by label, an array aligned with the labels, or `[{label, score}]` |
| `stt` | `transcribe(model, pcm16k, {language, timestamps})` → `{language, segments: [{start, end, text, words}]}`; `open(model, opts)` → `{push(pcm) → partial, finish() → final}` | PCM in as a `Float32Array`, or an `Int16Array` when given as 16-bit samples |
| `tts` | `voices(model)`; `speak(model, text, {voice, rate}, onFrame)`, `onFrame(pcm24k, timings)` per chunk | each frame streams back (an `Int16Array` frame is made [-1, 1]); `onFrame` answers `false` once the caller stops or goes away |
| `vad` | `open(model)` → `{push(pcm) → [{speech, start, end}]}` | |
| `image` | `generate_image(model, prompt, {width, height, steps, seed, images}, onStep)` → `{pixels, width, height, seed, ...}` | `onStep({step, steps, stage})` streams each step; `false` stops, and there are no `pixels` then |
| `video` | `generate_video(model, prompt, {width, height, frames, seed}, onPart)` → `{width, height, frames, fps, seed, ...}` | `onPart` streams each step (`{step, steps, stage}`) and then the frames in order (`{pixels, frames, width, height}`, RGB bytes frame by frame); `false` stops |
| `chat` | `info(model)` → `{context, template, tool_format}`; `generate(model, messages, opts, onToken)`; for a model that batches, `start(model, messages, opts, onToken)` → job and `step(model, jobs)` → `[result or null]` | each token streams back; `onToken` answers `false` on a stop, and the script ends the call with its answer (a stop the caller asks of a chat interrupts nothing); a batching model's sessions share it, their calls stepped together (docs/dev/JS-ML.md, Model scripts) |

A contract function may be `async`; its promise is settled before the response. A failure stays in its session:

- an exception answers the request with the script's error and stack, naming the model and mode, and the session goes
  on;
- the call's deadline (and a stop not heeded within the grace) interrupts the script, and the session goes on;
- a panic inside an `ec.ml` binding is rethrown to the script as a catchable error, so it surfaces as a script error
  and the session goes on;
- a panic elsewhere in native code (the session's own code, the conversions at its boundary) is caught by the
  session's `catch_unwind`: that request is answered, the session ends, and no other is touched;
- an array a script returns may claim at most 16 777 216 elements (a `length` is the script's to set).

## The engine and its settings

The engine computes on candle: its CPU (with Accelerate on macOS), Metal, CUDA in the CUDA helper and Vulkan in the
default helper built with `glslc`. The model scripts and the engine's own operations reach it through the tensor
facade, `moqui_ml::tensor`, whose `Tensor` wraps candle's; `as_candle()` is the way another engine would come in (a
Burn engine was tried and set aside: [ML-Burn-Engine](../../plans/archive/ML-Burn-Engine.md)).

The `ml` element of the conf (MoquiDefaultConf.xml has these defaults; each is read once, at boot, and set by its
environment name, `moqui_conf__ml__download=auto`):

```xml
<ml enabled="true" models-location="models" model-roots="" download="ask" download-endpoint="https://huggingface.co"
    threads="0" max-concurrent="4" max-memory-mb="0" idle-unload-minutes="120" call-timeout-seconds="120" parked-mb="8192" device="auto" isolation="in-process"
    helper="auto" helper-idle-exit-minutes="120" map-weights="true"/>
```

| Setting | |
| --- | --- |
| `enabled` | Off, no engine runs and every model on the local endpoint (but the fake) answers `notBuiltIn`. |
| `models-location`, `model-roots` | The store (relative to the runtime, or absolute), and a comma list of other directories a model may be added from by hand. A model root holds model files and nothing else: the Built-in page lists and measures what is there, and a model's script may read any file in its model's directory. |
| `download` | `ask`, `auto` or `never` (above). |
| `download-endpoint` | Where the catalog's Hugging Face files are asked for, `https://huggingface.co` or a mirror ([A mirror](#a-mirror)). |
| `threads` | Compute threads: rayon's global pool, on which candle's matmul (gemm) and the tokenizers run, sized once per process. 0 is candle's own count (`RAYON_NUM_THREADS`, else the physical cores, the performance cores on Apple silicon) when that leaves at least two logical cores for requests and calls' media threads, else half the logical cores. candle splits each matmul into its own count of parts whatever the pool's size, so a number set here works best as that count or a divisor of it. candle's element-wise operations do not use this pool: they run on candle's own threads, sized by `CANDLE_NUM_THREADS` (else `RAYON_NUM_THREADS`, else the physical cores) at the normal priority (macOS raises theirs). To keep cores free for the rest of the server, set `CANDLE_NUM_THREADS` and `RAYON_NUM_THREADS` in the server's environment as well. |
| `max-concurrent` | Session threads, busy or idle. `auto` is computed by the helper from its device: on a GPU two for each live leg it serves (two legs per 16 GB of the GPU) and two more, at least 4; 4 on a CPU. |
| `max-memory-mb` | What loaded models may hold in all in the host's memory (a GPU's weights are the GPU's, not counted here); 0 is no limit beyond the free memory. |
| `idle-unload-minutes` | How long a model stays loaded with no caller; 0 unloads at once. Two hours keep a model, and the conversations it keeps, warm across a working session's pauses and a long build without holding its memory overnight; an idle model is unloaded sooner when its thread or memory is wanted for another. |
| `call-timeout-seconds` | How long a call may take that brings no deadline of its own, its prompt included; at least 10 ([Long prompts](#long-prompts)). |
| `parked-mb` | The RAM, in MiB, a model that parks conversations off its GPUs (Qwen4) may park them in, past which the one used longest ago goes: the `parked_mb` of every catalog model that offers the setting and whose entry sets none. A model's Set up page sets its own over it; 0 parks none. Admission charges a model that places itself this much of the host's memory at its load. |
| `device` | `cpu`, `cuda`, `metal`, `vulkan` or `auto` (the best the helper's build has), the default ([Devices and `auto`](#devices-and-auto)): CUDA in the CUDA helper ([A CUDA build](../Build-Test.md#a-cuda-build)) whose GPU runs its kernels, else Metal, which every macOS build has (with Accelerate for its CPU path), else a discrete Vulkan GPU in the default helper built with `glslc`, else an integrated Vulkan GPU that won its probe against the CPU, else the CPU; set `cpu` to keep the models off a GPU. `vulkan` is candle's in the default helper ([Candle-Vulkan](../../plans/archive/Candle-Vulkan.md); its GPUs numbered discrete first, then integrated); `cuda:1` and `vulkan:1` name another GPU. This is how a GPU is picked: the helper's scrubbed environment passes no `CUDA_VISIBLE_DEVICES`, and the helper numbers CUDA's GPUs in the PCI bus's order (it sets `CUDA_DEVICE_ORDER=PCI_BUS_ID` itself), so `cuda:1` is nvidia-smi's GPU 1, as the Built-in page and `moqui models hardware` list them. |
| `isolation` | `in-process` (within the helper's process); `worker` (a child process of the helper) is later. |
| `helper` | The helper program the engine runs in ([The helper process](#the-helper-process)): `auto`, the default, or a program's name (beside the server's binary, else on the `PATH`) or its path. |
| `helper-idle-exit-minutes` | How long the helper runs with no session open and no call before it is stopped, giving back all it holds (its CUDA context too); it starts again at the next use. A loaded model keeps it running until the model's own idle unload (`idle-unload-minutes`), so the conversations the model keeps last that long. 0 never stops it. |
| `map-weights` | Whether a GGUF's quantized tensors held on the CPU, or on a Mac's GPU, are mapped from their file (its pages in the page cache, read at their first use) rather than copied into the helper's memory; Unix only ([A GGUF's weights on the CPU](#the-engine-and-its-settings), below). `false` for model files on a network filesystem. Each engine in a process carries its own (the desktop app's speech engine, which reads no conf, maps). |

- **Queues.** When every session thread is busy, or the caller already holds its share of them (all but one), a
  caller waits in its mode's queue, which has a bounded depth and a share per caller (the key the caller passes: a
  call, a user); past either, or after the queue timeout, it is refused as busy. When a thread frees, the modes take turns, and within a mode the caller holding the fewest sessions
  is served, then the one served longest ago.
- **Admission**, before a load: the model's need (its weights at the dtype it runs in, from the safetensors headers,
  with `quantize` on candle's CPU as the framework's scripts hold them: linear weights at 8 bits, token and codec tables
  at the file's dtype, a tied output head at both; plus its working memory; only the working memory when the same weights at the same dtype and device are already
  loaded, since the weight cache shares them for as long as a session of them is loaded) against the free memory less
  what loads under way will take, and `max-memory-mb` less what loaded models hold. A need estimated before a download
  is measured again from the files. The free memory is read at admission, after any wait for a session thread. Idle
  models are unloaded to make room when that makes it fit; a model that would not fit with them gone is refused with
  the numbers, and none is unloaded for it. System's fit mark (fits, tight, too large) is the same check.
- **A GGUF's weights on the CPU, and on a Mac's GPU, are its file's pages** (`ml@map-weights`, on by default). The
  loader maps the file (`weights/gguf.rs`, candle's `TensorInfo::read_mapped`, plans/archive/Candle-Upstream.md B) and a
  quantized tensor on the CPU or on Metal borrows its blocks from the map: they are read at their first use and held
  once, in the page cache, rather than copied into the process beside the cached file. On Metal the GPU reads the same
  pages (a buffer over them for each tensor, no copy), which Qwen4 on an M1 Pro takes to a load of 1 s from the page
  cache against 7, at the same speed, with 1 to 2 GB of the process's own memory against 21 to 24 (2026-12-13). A
  discrete GPU's tensors, and f32, f16 and bf16 ones (dequantized), are read into memory of their own; a model wholly on
  such GPUs maps nothing. A file that does not map, or a tensor not aligned for its block type, is read instead. Off
  with `map-weights="false"` (model files on a network filesystem, where a mapped page can fault when the server goes
  away), and never on Windows, where a mapped file can be neither replaced nor removed. The system counts mapped pages
  available, and would reclaim them under pressure, so admission takes the mapped weights of loaded models (a GGUF's
  quantized tensors on the CPU, the experts Qwen4's plan keeps in RAM, or all of its body's quantized tensors on the
  CPU, `token_embd` left out, as it is read by row; a loaded Qwen4 says what its plan mapped) out of Linux's
  `MemAvailable`, which counts them free whether they are resident or not yet read. Under a cgroup v2 limit, whose
  `memory.current` counts the resident ones already, only the part not resident (this process's `RssFile` short of the
  mapped bytes: a model loaded and not called yet, experts not yet routed, pages reclaimed) comes out of the limit's
  room. Out of macOS's figure (free, inactive and speculative pages) come the mapped bytes past what the active file
  pages can hold of them: a page not read yet is in the figure, and one the cache held before the model read it often
  stays in it. What is mapped on Metal is counted as the GPU's, by the memory the device says it has allocated, and an
  unloaded model's is given back at once. System's fit and its free figure are the same check. The tiles the
  CPU repacks a matrix's blocks into at the first multiply (x86 with AVX2 or AVX-512 VNNI, arm64 with DotProd) are the
  process's own memory and are counted: on x86 1.33 times the blocks for Q4_K, 1.52 for Q6_K and as much for Q8_0 (with
  AVX-512 VNNI), on arm64 as much as the blocks. Mapped blocks are not read again after that and may go, so the tiles
  count in their place; blocks in the process's own memory (`map-weights` off, `quantize`) count beside them. A chat's
  first call on a Ryzen 9 9900X took 2.96 GiB of its own memory for Qwen3-4B Q4_K_M and 1.87 for Qwen3-1.7B Q8_0, whose
  tiles are 2.77 and 1.70 (2026-12-25). Experts are multiplied from their blocks. A mapped file must not
  be overwritten in place while it is loaded ([Replacing a model's file](#the-store)).
- **A model sessions share** (its catalog settings' `batches`: Qwen4) is loaded once for up to `contexts` sessions
  (with none set, as many as its loaded model says, its `contexts`: Qwen4's plan chooses them at its load; one until
  it has loaded),
  which hold it at once on one thread: a caller joins its slot without a thread of its own (past `max_concurrent`),
  and past `contexts` waits for a place (the queue's timeout) rather than loading another copy. With `contexts` of 3 or
  more one caller (a user) holds all but one of them at most, so that another has a place. A call's time limit counts from when it is
  sent, its wait for the calls before it in it. Its calls are stepped
  together by the script, and its `reset` runs when the last session leaves. Measured (2026-12-12,
  `serves_sessions_together_on_gpu`, 160 greedy tokens a reply with two drafts a step): one after another about 105
  tokens a second in all; together 127 for 2 callers, 178 for 4, 200 for 6, 208 for 8. That is plain text. A reply held to a
  response schema drafts in its thought, up to its end, and then goes a token a step, the model run for all the calls at once and
  each token chosen under its call's mask: 83 tokens a second for one caller and 112 in all for three, against 111 and 136 for plain
  text (a Qwen4 of UD-Q4_K_XL's size on CUDA, 2027-01-01, about 3,100 tokens of prompt included). On Vulkan it is 75 for one and 87 in
  all for three, against 105 for three of plain text; on the CPU, with a prompt of 330 tokens, 12 and 20, against 21. Three at once then take over twice as
  long each, which a short time limit, as Auto-approve's, may not allow.
  A call's prompt runs a piece a step in the same call as the others' tokens (the model's `prefill_chunk`, 512 tokens
  less theirs), so a long prompt holds up no other reply: beside a prompt of 32,800 tokens a streaming reply's longest
  wait was about 0.2 s (it waited the whole prompt, 18 s, when a call's prompt ran whole), and a call stopped in its
  prompt ends at the next step (2026-12-12, `long_prompt_beside_a_reply_on_gpu`).
- **A model that places itself** (its catalog settings' `places_itself`: Qwen4, over the GPUs and the RAM by its own
  plan) is charged its working memory on the host, with its `parked_mb` for parked conversations, and no GPU memory
  that could refuse it: its load reads the GPUs' free memory and refuses itself when its plan does not fit. It says what it
  holds on each GPU (while it loads, what its plan takes there), which is what admission counts for the other models
  ([Room on a GPU](#room-on-a-gpu)). Its fit (`ask_place`)
  carries its plan at its settings while it is not loaded (`plan`: the devices, the experts on each and in RAM, the
  contexts and their caches, or the plan's refusal with its numbers, which marks it too large), from the planner the
  engine has for its script (Qwen4's, `ops/qwen4/preview.rs`).
- **On a GPU** (plans/archive/ML-Helper.md H-6) the weights and the working memory are the GPU's, and admission checks
  them against the GPU's free memory less what loads under way there will take, while the host's still covers the
  session's working memory (its script's heap, staging); room is made there first ([Room on a GPU](#room-on-a-gpu)). The
  need there is measured from the files at the dtype the script loads them at on that device (the files' dtype rules
  above: Qwen3-TTS at f32 for an f16 asked, its codec always at f32; f32 for a bf16 file on NVIDIA's Vulkan). The free
  memory is the device's own reading on candle's CUDA (`cuMemGetInfo`, the whole GPU, other processes included), Metal
  (`recommendedMaxWorkingSetSize` less what is allocated; written and compiled for macOS, not measured on Linux) and
  Vulkan where the device reports a memory budget (`VK_EXT_memory_budget`); on a Vulkan GPU without one, an estimate:
  what nvidia-smi or amdgpu's sysfs reported free when the helper started, less what candle's pool has reserved since,
  blind to other programs' use of the GPU since then; where the system reported none, the GPU's memory is not checked,
  which the helper logs once. A load past it is refused naming the GPU (`does not fit on cuda:0: it needs … ; … of
  cuda:0's memory is free`), not left to fail in the driver. A GGUF counts at its size, which is what candle's CUDA
  holds.
- **Load at first use, shared, unloaded when idle.** A session whose caller lets it go stays loaded for the next caller
  of the same model, script and settings, and is unloaded after `idle-unload-minutes` or when its thread or memory is
  wanted.
- **Low priority.** On Linux the compute threads and the session threads run at a nice value of 10, so a
  transcription does not break a call's audio. macOS and other systems leave the normal priority (macOS's thread QoS
  has no safe binding); there the bounded compute pool is what leaves cores for requests and calls.
- **Shutdown** closes every session for good: a load or call running is interrupted, a later call refused. It waits, for
  at most twice the stop grace, for the session threads to end and free what they hold, so a process that exits next
  does not leave one running on the GPU; a session a caller still holds ends when it is let go.

### Long prompts

A model reads a prompt before it writes its first word. On an RTX 5070 Ti and a 5060 Ti (2026-12-21), Muse Glimmer 1.5
INT4 on Vulkan read 32,500 tokens in 33 s, and 130,800 tokens in about 280 s before its two GPUs worked at once; on CUDA
66,000 tokens took about 57 s. Later turns of a conversation read only what is new.

- A call ends at its own deadline (an agent's run, the gateway's `timeout-seconds`), and one that brings none at
  `ml@call-timeout-seconds`. On a helper run by `serve`, standalone or managed, the setting is `call-timeout-seconds` in
  its settings file, and it holds for every call there: raise it (900, say) before a model is given a context of 128k.
- While the model reads, a streamed answer carries a comment every 15 s, so the silence is not taken for a lost call by
  the endpoint's `idle-timeout` or a proxy. An answer asked for whole sends nothing until it is done: its client has to
  wait that long.

### Room on a GPU

A large chat model fills a GPU, and speech, embedding and reranking models are wanted beside it.

**Where a model goes.** Set to no device, with `ml@device` `auto`, a model goes to the first GPU while it has room, else to
another of the same backend that does (one that has its weights first), before anything is moved or unloaded for it: on two GPUs
speech goes beside what Qwen4 leaves free on the second, and Qwen4 keeps its speed. The other GPUs are CUDA's, or Vulkan's
discrete ones, with at least half the first's memory, opened only when they are wanted. A variant a family chose for the GPU
moves so too. A model that places itself does not, nor one with a device in its Settings.

When a load lacks GPU memory on each of them, the engine makes room, where the least has to move:

- **By unloading the idle**, those idle the longest first, and only when that makes the load fit. A model over several GPUs
  (Qwen4) counts on each by what it holds there. For Qwen4's own load, idle chat models are unloaded while its plan
  would leave layers' experts in RAM, and the small models only where it would not fit at all. Conversations parked in RAM
  go with their model: the next turn of one runs its prompt from the start.
- **By stepping aside**: for a speech, embedding or reranking model, a large one set to it first moves the experts of as many
  layers to RAM as the load needs, with what its own steps and the loaded models' calls take there (a model's
  `gpu_working_mb` setting, else its working memory), where the RAM and `ml@max-memory-mb` have room for them. It does so
  between two steps, so a reply it is writing goes on, more slowly. Where the model's file has left the page cache, its
  next step waits for those layers to be read from disk (7 s once for 20 layers). When that is not enough, the idle are
  unloaded.
- **In turn.** A small model that needs room made waits, its thread held, for loads under way on its GPUs to end, and a model
  that places itself waits for those on any; its plan leaves the loaded models what their calls take. So a call's speech and
  the model that answers it may open at once.
- **The layers go back** once their GPU has had the room for a minute (the engine looks every half minute), one between
  two steps, the last to leave first. So do layers the model's load had no room for, unless its settings keep them in RAM
  (`cpu_expert_layers`). None goes while another model loads there, and while others are loaded their calls' memory stays
  free.
- **Speech goes first.** A GPU runs the work of all its models in turn, so a long prompt would hold up each of a speech
  model's many small steps. While a speech call runs on one of its GPUs (not while it waits for its caller to take what it
  made), a model that steps several calls (Qwen4) leaves the prompts out of its steps, and the replies being written go on. A
  prompt's next piece waits for a second at most, and all of them together for about as long as the prompt runs: beside speech
  that never pauses a long prompt takes about twice its time.

The setting `make_room`, on a model's Set up page, says what a model does (it applies at its next load):

| `make_room` | When another model needs its GPU's memory |
| --- | --- |
| `unload` (the default) | It is unloaded if it is idle. |
| `step-aside` (the Qwen4 models' catalog setting) | It steps aside for the small models, then is unloaded if it is idle. Another chat model unloads it. |
| `stay` | Neither: it goes at its idle time alone, and takes none of `max-concurrent`'s threads from the others while it is idle. |

The Built-in page shows what each loaded model holds on each GPU, and for one that stepped aside how many layers are in RAM,
for which model, and its tokens a second now and before.

Measured in [Assist-Upgrades2](../../plans/archive/Assist-Upgrades2.md#measured), by the opt-in tests of
`crates/moqui-ml/tests/qwen4_room.rs` on the real files: what Qwen4's contexts leave, what a layer moved costs, an unload
against the next answer, and speech beside its replies and prompts.

### Devices and `auto`

`ml@device` `auto` takes the best device the helper has, in this order (plans/archive/Candle-Vulkan.md V6):

1. **CUDA**: the CUDA helper's GPU, when `moqui-ml-helper-cuda` is installed and its GPU works (`ml@helper` `auto`
   takes that helper first).
2. **Metal** on macOS, which every macOS build has.
3. **A discrete Vulkan GPU**, through candle's Vulkan in the default helper built where `glslc` is: `vulkan:0`, the
   first discrete GPU in the driver's order (AMD's and Intel's cards, and NVIDIA's without the CUDA helper).
4. **An integrated Vulkan GPU that won its probe** against the CPU (VK4); a virtual or other Vulkan GPU too, anything
   not discrete. The first time `auto` meets one with no better GPU (no CUDA, Metal or discrete Vulkan GPU), the
   engine runs a short benchmark on each as it starts (a 256-row by 2,048-square f32 product and eight one-row steps,
   best of three; tens of milliseconds), before it sizes its session threads, and keeps the GPU only when it takes
   under 90% of the CPU's time. The result is kept in the models location's `.kernels/device-probe.json`, beside
   candle's Vulkan pipeline cache, keyed by the GPU (its name, vendor and device), its driver (its name and the Vulkan
   version it reports), the CPU, the compute threads, the helper's build revision and the benchmark's version: a new
   build, a driver update that moves its Vulkan version, or another CPU measures again. Deleting the file measures
   again at the helper's next start (`ml@helper-idle-exit-minutes`, or a restart of the server). A probe that fails,
   or whose process ends during it, is kept as lost until a build of another revision. The 9900X's two-unit RADV GPU
   took 11 ms against its CPU's 4.8 ms and lost. Many integrated GPUs are slower than the CPU and short of memory,
   which is why one is measured first.
5. **The CPU.**

`ml@device` still names a device outright: `vulkan:1` (an integrated GPU that lost its probe included), `cuda:1` or
`cpu`. The helper says each integrated GPU's result to the server in its status once its engine is ready (protocol
version 4, [Ml-Helper](../interfaces/Ml-Helper.md#versions)), so the server places a model where the helper's `auto`
does; `moqui models` reads the record for the helper's revision.

The CUDA helper is the CPU and CUDA alone: on a machine with an NVIDIA card and an AMD or Intel GPU, `ml@helper`
`auto` takes the CUDA helper for the NVIDIA card, and the other GPU goes unused (`ml@helper moqui-ml-helper` takes the
default helper, whose Vulkan has both).

## The helper process

The server runs the engine in `moqui-ml-helper`, a program of its own (plans/archive/ML-Helper.md H1): a crash, an
out-of-memory or a GPU driver fault in the engine is the helper's, and the server links no candle. Its
protocol, frames of a JSON header and raw samples over its standard input and output, is
[Ml-Helper](../interfaces/Ml-Helper.md); the desktop and Android apps keep the engine in their own process. A helper
on another machine (a GPU server, a workstation) serves OpenAI's API instead (`moqui-ml-helper serve`), and a server
uses its models as an endpoint of the `chat-completions` protocol, with the catalog's reasoning levels and each
conversation's cache kept there ([Ml-Helper, A server on a remote helper](../interfaces/Ml-Helper.md#a-server-on-a-remote-helper)).

- **Which program** (`ml@helper`). `auto` takes `moqui-ml-helper-cuda` (candle's CUDA) when it is installed and its
  hello reports a working CUDA GPU (started, its hello read, its input closed: the GPU opened and its probe run), else
  `moqui-ml-helper`, the default helper: the CPU, Metal and Accelerate on macOS, and candle's Vulkan where it was built
  with `glslc` ([Devices and `auto`](#devices-and-auto)). Each is looked for beside the server's own executable, then
  on the `PATH`: built there by `./moq build`, or taken from the release's download of it (the `vulkan` or `cuda` one,
  [Run-Deploy, Run the ML helper on a GPU machine](../Run-Deploy.md#run-the-ml-helper-on-a-gpu-machine)). Any other
  value is a program's name, looked for in the same places, or its path, used as it is. The choice is made once for the
  engine's settings, at the first open, on a thread of its own: an open waits for it no longer than its own wait, and
  nothing else waits. A helper not found answers each local model's call `notBuiltIn` naming the program and how to
  install it, at once, and is looked for again at the first call a minute later, not started again with backoff.
- **Started at need, stopped when idle.** The helper starts at the first open of a session (not at boot): its hello
  (its versions, engine, build, devices with their memory, and the host's memory) is agreed, and a helper of another
  protocol version is refused, said in the log, and not used until it is replaced. One of the same protocol but
  another build (its version or the commit it was built from not the server's: a helper left from an older build) is
  used, and the log warns of it once, with how to rebuild it. The server then configures it once:
  the engine's settings, the components' script directories and the spill directory (the runtime's `tmp/ml-helper`,
  which a sample payload past 64 MiB crosses through). After `ml@helper-idle-exit-minutes` with no session open and no
  call, once it holds no loaded model, it is told to shut down and stopped, and the next call starts it again; the Built-in page's and the readiness
  check's status asks do not keep it. The helper runs its own idle unload (`ml@idle-unload-minutes`).
- **Supervised** as the media helper is: a scrubbed environment (`PATH`, `HOME`, `LANG`, `LC_*`, `RUST_LOG`; the
  helper sets `CUDA_DEVICE_ORDER=PCI_BUS_ID` itself, so `ml@device` `cuda:N` is nvidia-smi's GPU N), a
  process group of its own, its input written through a bounded queue, its standard error kept as its log (the engine's
  own lines, passed on to the server's log, the last five said with an error when it ends); a model script's
  `ec.logger` lines come as messages and are logged with the model's id. The server asks its status every 10 s; three
  in a row unanswered take it as hung, and it is killed.
- **When it dies** (a crash, a kill, taken as hung, it does not start in time, or it ends itself because a GPU takes no
  more work until another process opens it), every call in flight answers
  `failed` ("the built-in engine's helper ended, or is starting again; try again", with the helper's last log lines),
  which a caller may try again, every session it held is closed (a live transcription's next push answers the same),
  and it is started again with backoff (half a second, doubling to 30 s, back to half a second after a run of a
  minute). The next call opens its session in the new helper; a model loads there again at its first use.
- **Confined** (Linux): once configured, before its first session, the helper holds itself (every thread of it; on a
  kernel before Landlock's ABI 8 not the threads a GPU driver started at its hello; the
  Built-in page says which) with
  Landlock to reading the models (`ml@models-location`, `ml@model-roots`, each catalog model's own files location),
  the components' script libraries and model
  scripts, its own executable file, the system's libraries (`/usr`, `/lib*`) and the few files of `/etc`, `/proc` and
  `/sys` a CPU or GPU stack reads; to writing only its kernel cache (the models location's `.kernels`) and its spill
  directory; and to the GPUs' device files. It cannot read the runtime beside the server's binary (`.env`, `conf/`,
  `db/`), the rest of `/etc`, `/opt` or a home directory, or another process's `/proc`; it makes no TCP connection and
  no new socket (seccomp), so not a local database's either. The whole list is in
  [Ml-Helper, The boundary](../interfaces/Ml-Helper.md#the-boundary). A kernel without Landlock or seccomp is logged and
  the helper goes on. It writes no core file (every Unix) and on Linux is not dumpable. Its standard output is taken aside for the protocol and
  pointed at its log, so a library's print cannot break a frame.
- **Installing and choosing a helper.** The default helper, `moqui-ml-helper`, comes beside `moqui` wherever the
  server has the engine: `./moq build` builds it with the package's profile, with candle's Vulkan where `glslc` is
  found (else it warns, with how to install it, and builds it without), and `./moq archive` (and `--binary`'s
  `-ml-helper.gz`), the images and the desktop app carry it (Metal on a Mac). Its Vulkan needs the Vulkan loader
  (`libvulkan1`) and the GPU's Vulkan driver (`mesa-vulkan-drivers` for AMD and Intel; NVIDIA's comes with its
  driver) at run time; without them it computes on the CPU. The CUDA helper is optional, built where the GPU and its
  toolkit are (`./moq build --ml-helper cuda`, [Build-Test, The ML helpers](../Build-Test.md#the-ml-helpers)) and
  copied beside the server's binary; `ml@helper` `auto` then takes it when its GPU works:
  - `moqui-ml-helper-cuda`, for an NVIDIA GPU, the fastest on NVIDIA.
    It needs the NVIDIA driver and, from NVIDIA's CUDA repository, the CUDA 13 runtime libraries it links:
    `cuda-cudart-13-1`, `libcublas-13-1` and `libcurand-13-1` on Ubuntu and Debian (`libcudart.so.13`,
    `libcublas.so.13`, `libcublasLt.so.13`, `libcurand.so.10`; about 660 MiB), of the toolkit it was built with or a
    later 13.x; the distribution's CUDA 12 packages do not serve it. A driver older than the toolkit refuses its kernels
    ([A CUDA build](../Build-Test.md#a-cuda-build)).
  A CUDA helper whose GPU does not open (no driver, no runtime libraries, a driver older than its kernels) is passed
  over for the default helper, logged; with `ml@device` naming the GPU, a model that cannot open it fails instead of
  running on the CPU.
- **The Built-in page and `moqui models hardware`** show this machine's detection with what the helper said of itself:
  what it was built with and the GPUs it opened. `moqui models hardware` starts the helper `ml@helper` chooses to read
  its hello; without one found it shows the detection alone, as a CPU helper would have it. A model's fit mark is the
  running helper's (it knows what is loaded), else the same check with nothing loaded.

## The engine in the facade

The engine is one protocol of the LLM facade, `local` (plans §2.2, D12): the framework's conf has the endpoint
`local` (no URL, `local="true"`), a built-in model is a `model` on it, and `<bind feature=…>` or a `LlmFeatureBinding`
row binds it as any other model, with the quotas and the `LlmCall` log (no price). Builds with the `ml` feature
(Enterprise, Maximal and Debug) set the engine up with the server, from the `ml` element and the components'
catalogs, and start its helper at the first call; one that does not start is logged, and local models answer
`notBuiltIn`, as they do in a build without `ml`.

- **Binding.** A model's name (`LlmModel.providerModel`, conf `model@name`) is a catalog id:
  `<model id="embed" endpoint="local" name="qwen3-embedding-0.6b"/>`. The entry's `script`
  (`component://framework/ml/qwen3_embed.js`) is the component's file, `ec.ml.require` finds libraries in every
  component's `ml/` (the framework's first), and the files are those of the store's directory of that id. A component
  built into the binary (an embedded runtime) has its `ml/` copied out to the runtime's `tmp/ml-scripts/` first. A name
  in no catalog answers `notBuiltIn`; a model asked for a mode it does not have (classify on an embedder), `invalid`.
  The model's `api-config` is its session's options, under each call's own (a voice, a task). A name may be a
  family's ([Families](#families)). A model set to a device (its row's `device`, else `ml@device` other than `auto`)
  that does not open is refused, naming the device and the setting; it does not move to another.
- **Calls.** Each call opens a session for its caller (the user, else `system`: the key of the fair share), makes one
  request and lets the session go, so the model stays loaded for the next one. The call's deadline bounds its wait for
  a session thread (and is the session's timeout), and a cancel ends the wait or stops the request; a first load once
  started runs to its end (within the engine's load timeout), so the model is there for the next call even when this
  one has timed out. A live transcription holds its session, and so a session thread, for as long as its stream is
  open: the per-caller session share (all of `max-concurrent` but one) keeps one caller's streams from taking every
  thread. A restart or shutdown during a call answers `notBuiltIn`; a speech frame the caller refuses (barge-in) stops it and ends the call
  well. `embed` passes the kind (the facade embeds as documents: Semantic Find puts its own prefixes on), `classify`
  the labels, the schema and the caller's question as the `instruction` option, `transcribe` the 16 kHz samples, the
  live transcription a stream of pushes and a finish, `speak` its 24 kHz frames back as they come.
- **Chat** (plans §2.11): a feature bound to a chat model on the local endpoint (`title`, `summarize`, `classify`,
  Assist) is answered through the `local` protocol as an endpoint's is (`crates/moqui-llm/src/local/chat.rs`): the
  request becomes the chat script's messages, tools and options (`max_tokens` the request's output limit, else the
  model's; the reasoning level's own options, the model's `<reasoning level=...>` JSON, such as Qwen4's
  `{"reasoning_effort":"low"}` (its template's efforts are `off`, `low`, `high` and `xhigh`); `enable_thinking` for a
  reasoning level of medium or more unless those options or the model's `api-config` say, by `enable_thinking` or a
  `reasoning_effort` other than `off`; a response
  schema as `schema`; the user and the conversation as `cache`), the call runs on a thread of its own within the
  engine's permits, and its text streams back as the facade's events: text, `<think>` as reasoning, and tool calls,
  only when tools were offered, read (`ToolText`, `crates/moqui-ml-api/src/tool_text.rs`) per the template family the
  script's `info` names (`<tool_call>{json}</tool_call>`,
  an unclosed one at the end too; for Llama 3's family alone its JSON reply naming an offered tool, so a JSON answer
  is text; arguments given as a JSON string read as their object). The usage is the script's (the prompt, the cached
  part, the reply and its reasoning); a reply the caller stops ends in the script, which reports its usage and keeps
  its cache, and one the script does not end is counted from what streamed and logged as estimated. An engine's
  refusal is an error of its code (`notBuiltIn`, `notDownloaded`, `invalid`), not retried; its failure is a server
  error. The context the model runs with (its `contextLength`, else 8192, held to its file's) is reported to
  `probe#Model` as a local server's is, and kept once a call has asked the script (the gateway's `/models` gives it as
  `context_length` without loading the model). `fake:chat` is the fake engine's chat (its `stop`, `max_tokens` and,
  with `api-config` `think`, a `<think>` block as a model's); any other fake name is the scripted fake protocol.
- **Through the gateway** a chat model on the local endpoint answers `/chat/completions` and `/responses` with the
  caller's key, client and quotas ([Gateway, Chat on the built-in engine](Gateway.md#chat-on-the-built-in-engine)),
  so a desktop in client mode, an agent, another node or another server uses this server's small models. The script's
  `neutral_assistant` option makes the added tokens in the assistant's messages ordinary text too there, since the
  gateway's caller writes them.
- **Not downloaded.** A model whose files are not all in the store (by size; the hashes are checked before the first
  load) answers `notDownloaded`, which callers see as a model not configured. By `ml@download`:
  - `ask`: the answer names `moqui models fetch <id>`;
  - `auto`: the first call starts a fetch in the background and every call answers how far it is until it is done. A
    failed fetch is tried again a minute later at the earliest, the wait doubling with each failure up to six hours; a
    file whose hash does not match, a refused file or too little disk space is not tried again until the server
    starts again or an administrator fetches the model (trying again would fetch the same bytes);
  - `never`: the answer names the directory to copy the files into.
- **Read at boot.** The `ml` settings, the catalogs and the scripts' locations are read when the engine starts: a
  changed catalog or a new script needs a restart. A component built into the binary has its `ml/` copied to
  `tmp/ml-scripts/<component>/ml-<hash>/`, a fresh directory whenever the scripts differ.
- **Readiness.** The readiness provider `llm.localModels` puts a warning under "Needs attention" on the System home
  for each feature bound to a local model that cannot answer: `NOT_BUILT_IN` (no engine in this build, `ml@enabled`
  false, or an engine that failed to start, with why), `NOT_IN_CATALOG` or `NOT_DOWNLOADED` (naming `moqui models
  fetch`, or for a model with its own files location Download on the Built-in page, or with `ml@download` `never` the
  directory to copy into, its own files location when it has one; or why its files location is refused).

### Families

A binding may name a catalog family in place of a model (`<model id="stt" endpoint="local" name="qwen3-asr"/>`;
plans/archive/ML-Helper.md §2.2, H-6). Each session resolves it from what the helper says of its GPUs (its hello, the
helper started for it when none runs, within the call's bound) and admission:

1. With a GPU the engine runs on (`ml@device` `auto`, or the GPU it names; none with `cpu`), the variants meant for a
   GPU, those for a GPU alone (`devices: ["gpu"]`) first, each on that GPU: one whose need there passes the GPU's
   memory is passed over, and one that does not open there gives way to the next: admission refuses it, the device
   does not open, or its load runs out of the GPU's memory (the driver's out-of-memory, CUDA's or Vulkan's) or loses the
   device. A device that does not open, or is lost, skips the family's other variants there. A busy engine answers
   busy rather than falling back: its session threads are the engine's whatever the device, so the CPU variant would
   wait in the same queue with the call's bound already spent, and a live call's leg is better told at once.
2. Then the variants meant for a CPU, on the CPU (every variant, when none is).

**Too slow on a device class** (plans/archive/ML-Helper.md H3, H7). A variant whose catalog `keeps_up_on` leaves out a
device's class is not tried on that device: the class of the GPU or the CPU (the CPU is `cpu`; a Vulkan GPU is `vulkan`,
`vulkan-integrated` when its hello says it is integrated, or not discrete). This is catalog data, not a rule in code: a
variant says where it keeps up live, and a class measured too slow later is a catalog change. Qwen3-TTS's variants keep
up on `["cpu", "cuda", "vulkan"]`: on candle's Vulkan the 1.7B at bf16 speaks at RTF 0.32 on an RTX 5070 Ti and 0.47 on
a 5060 Ti, 0.34 to 0.39 in a leg beside Qwen3-ASR-1.7B on the same GPU and 0.66 to 0.77 in each of two (candle's CUDA:
0.23 alone, 0.23 to 0.26 in a leg; plans/archive/Candle-Vulkan.md V5, 2026-12-12). Neither keeps up on a Mac's Metal beside the
speech to text on the same GPU (an M1 Pro at bf16: the 1.7B at 1.08 alone, the 0.6B at 0.90 alone and 1.26 to 1.66 in a
leg with Qwen3-ASR-1.7B, 2026-12-10). So on a Mac `qwen3-tts` resolves to the 0.6B on the CPU at q8_0 (RTF 0.79 on the
Ryzen, 0.54 on the M1 Pro with Accelerate) while `qwen3-asr` keeps the 1.7B on the GPU (RTF 0.04 on candle's Vulkan on
the 5070 Ti, 0.137 on the M1 Pro's Metal). An integrated GPU, `vulkan-integrated`, is left out of both 1.7B variants'
and Qwen3-TTS's 0.6B's classes until one is measured to keep up (the Ryzen 9900X's, 2 compute units: Qwen3-TTS's 0.6B at
RTF 2.9, Qwen3-ASR-1.7B at 1.6): on one, `qwen3-tts` resolves to the CPU and `qwen3-asr` to its 0.6B on the GPU (RTF
0.40 there). When the rule would leave a family nothing to try, its variants for a GPU alone are passed over and the
rest tried in their order (on the GPU, then on the CPU), and the log says once that none keeps up live there; a binding
of a variant's own id runs it on any device.

A variant's own row decides its device when it names one (other than `auto`): set to `cpu`, it is not tried on the
GPU; set to a GPU, it is tried on that GPU and not moved to the CPU. A variant not downloaded is passed over (with
`ml@download` `auto` its fetch starts); a family none of whose variants opens answers the last failure. A fallback is
logged once per model. What the family resolved to when a session last opened (the variant, its device, and why it fell
back) is kept: the Built-in page shows it beside the variant, and a family's status, mode, voices and chat take that
variant (before any session, the first for a CPU). Each call's `LlmCall` row names the variant that call opened as
`providerModel` (transcriptions, speech, embeddings, classifications, the gateway's and a call agent's; a chat names
its binding's model). `moqui models list` says what a family would open here with nothing loaded. A family's settings
are its variants' own rows. Removing a variant's files says which bindings still use it or its family.

The framework's families (plans/archive/ML-Helper.md H2, H-7): `qwen3-asr` (`qwen3-asr-1.7b` for a GPU, `qwen3-asr-0.6b`
for both) and `qwen3-tts` (`qwen3-tts-1.7b-customvoice` for a GPU, `qwen3-tts-0.6b-customvoice` for both; both on
candle's CPU and CUDA alone). Where they resolve with nothing loaded:

| The helper | `qwen3-asr` | `qwen3-tts` |
| --- | --- | --- |
| CUDA (candle) | the 1.7B on the GPU, else the 0.6B there, else the 0.6B on the CPU | the same, the 1.7B first |
| Vulkan, a discrete GPU (the default helper) | the 1.7B on the GPU, else the 0.6B there, else the 0.6B on the CPU | the same, the 1.7B first |
| The CPU helper (Metal on a Mac) | on a Mac's Metal as on CUDA; on Linux the 0.6B on the CPU at q8_0 | the 0.6B on the CPU at q8_0 |

The 0.6B variants stay meant for both: a GPU too small for a 1.7B (with the legs it serves) runs the 0.6B there faster
than the CPU does (candle's CUDA, bf16: Qwen3-TTS 0.6B RTF 0.24 against 0.79 on the CPU at q8_0). Measured on the RTX
5070 Ti (16 GB) on candle's CUDA at bf16 (`tests/m0b.rs`, release, 2026-12-10): Qwen3-ASR-1.7B RTF 0.024, a decode step
6.4 ms, a stream's final 62 ms after a 9.7 s turn, 4.8 GB of the GPU loaded (with the CUDA context); Qwen3-TTS-1.7B RTF
0.24, first audio 25 ms, a frame's 80 ms as 5.1 ms of talker, 12.5 ms of code predictor and 1.8 ms of codec, 4.5 GB.
Two live legs at the 1.7B each keep up (TTS RTF 0.55 to 0.64, the turn's final in 123 ms), three barely (0.82 to 0.97)
and four do not (1.4 to 1.6), as `auto` legs' two per 16 GB has it.

### Text to speech: the `speak` binding

`speak` is the text to speech feature (plans §2.6; `crates/moqui-llm/src/speak.rs`). Bound to a built-in `tts` model
(`<bind feature="speak" model="tts"/>` with `<model id="tts" endpoint="local" name="qwen3-tts-0.6b-customvoice"/>`) it
speaks on the engine; bound to a model on an OpenAI-compatible endpoint it is `POST <url>/v1/audio/speech` (`model`,
`input`, `voice`, `response_format` `wav`, `speed`), whose WAV answer is read as it comes, with the address and key
rules of every model call. A model's `api-config` may name its default `voice` (one of the model's: the Qwen3 model's
nine speakers, `ryan` by default), and an endpoint model's `response_format` `pcm` (with `sample_rate`, 24000 by default)
for a server that answers raw PCM, or `send_language` true to send the `language` asked for.

- **Who calls it.** `org.moqui.call.SpeechServices.speak#Text` (text, voice, language, format `ogg-opus`, `wav` or
  `pcm`, rate, speed; out the `audio` bytes, `mediaType`, `rate`, `durationMs`, `providerLabel`, `local`),
  `stream#Speech` for a screen transition that streams the audio as it is made (the Built-in page's Hear the speak
  binding), `get#TextPrompt` and the phone's prompts from text ([SIP](../interfaces/SIP.md#prompts-from-text)), and the
  gateway's `/audio/speech` ([Gateway](Gateway.md)). Rust reaches it through `moqui_core::llm_hooks::speak` (the
  server's call, encoded) or `moqui_llm::speak::speak_with` (24 kHz frames from one model).
- **Rules.** At most 4000 characters a call, and at most ten minutes of audio (a model or endpoint that goes on fails
  the call; a caller may bound it lower, as the phone's prompts do); a voice is an id; the speed 0.25 to 4; a rate
  outside 8000 to 48000 is refused. `stream#Speech` runs at most four streams at once, two of one user, and stops the model when the
  client goes away or takes nothing for 30 seconds. The call is refused to an external
  user and with a transaction open (unless the caller opts in with `allowInTransaction`, then made with it suspended),
  counts against the user's `api` quota, and is kept as an `LlmCall` with its use estimated (the text at four
  characters a token, the audio at ten tokens a second) and no price on the built-in engine. The reasons it answers are
  `notConfigured` (nothing bound, or a built-in model not downloaded), `notBuiltIn`, `invalid`, `refused`, `quota`,
  `timeout` and `failed`.
- **Formats.** The model's 24 kHz frames become Ogg Opus at 48 kHz, a page at a time, or a WAV or raw PCM at the rate
  asked for (8 to 48 kHz, resampled with the filter's delay taken out, so the output is as long as the speech). A
  streamed WAV's header names no length; a whole one has its lengths.
- **Readiness.** A `speak` binding to a built-in model that is not downloaded is named under "Needs attention" as any
  other feature's.

### The built-in speech worker

A voice agent in a call whose `calls/agent@url` is `local:` talks through the built-in worker
([Call-Agent](../interfaces/Call-Agent.md#the-built-in-worker), plans §2.7; `crates/moqui-host/src/rtc/worker/`): the
agent bridge's worker in the media node's process, on two bindings, `speak` and (unless the session's `hear` is
`barge`) `transcribe-live`, else `transcribe`. Bound to built-in models, it hears through the engine's live
transcription (each turn streamed 100 ms at a time and finished at the turn's end) and speaks through `speak_with`,
sentence by sentence; an endpoint model works too (a turn is sent whole at its end). Each leg has a session thread, a
hearing thread and a speaking thread; no model call runs on a media thread or the service pool, and the session's end
cancels them at their next step. A turn's stream holds one of the engine's places (`moqui_llm::local::permit`) for the
turn, as one long call; a node runs at most `calls/agent@local-legs` legs (1 by default; `auto`: on the helper's GPU
two per 16 GB of it, and no more than its memory holds at the speech families' GPU variants and Assist's chat model
when it is a built-in model on that GPU, their weights once and each leg's working memory within 90% of it; 1 on a CPU
helper, where a speech family keeps to the CPU (`qwen3-tts` on a Mac's Metal), or before a helper says what it has
within 10 s; worked out once for a GPU and chat model, so a later leg's start
does not wait). Each sentence and turn is
an `LlmCall` counted against the leg's principal (the agent user, else the call's host), whose quota is checked at the
start and before each say and turn. A say waits between sentences while more than 10 s of its audio has not played.
The worker's turns use the level gate of captions (`rtc/voice.rs`), and its mouth shapes come from the audio's energy.
The `speak` binding's `language` reaches a built-in model as its session's `language` option.

Measured by its acceptance test (`cargo test -p moqui-host --lib -- --ignored --nocapture --exact
rtc::agent::tests::acceptance_the_voice_agent_on_local_with_the_qwen3_models`, a debug build with optimized dependencies):
a person's 5.5 s turn played into the call in real time, then a 70-character answer. The M1 Pro on 2026-12-06; the
Ryzen 9 9900X on Linux, and its RTX 5070 Ti in a CUDA build ([A CUDA build](../Build-Test.md#a-cuda-build)), on
2026-12-07. The last column is the 1.7B models on 2026-12-10 (plans/archive/ML-Helper.md H-7): a release build, the CUDA
helper, `transcribe-live` and `speak` bound to the families (`MOQUI_ACCEPT_ASR_MODEL=qwen3-asr`,
`MOQUI_ACCEPT_TTS_MODEL=qwen3-tts`), which resolved to the 1.7B variants on `cuda:0`; the turn's text is the pause's
partial (H-2). The M1 Pro's families column is the same run through the Mac's helper on 2026-12-10, the families
resolving to Qwen3-ASR-1.7B on `metal:0` and Qwen3-TTS-0.6B on the CPU at q8_0 (its `keeps_up_on`).

| §2.7 target | M1 Pro CPU + Accelerate | M1 Pro Metal | M1 Pro, families, helper | Linux CPU | Linux CUDA | Linux CUDA, 1.7B, helper |
| --- | --- | --- | --- | --- | --- | --- |
| First audio within 500 ms of `say` | 283 ms, met | 136 ms, met | 286 ms, met | 310 ms, met | 80 ms, met | 150 ms, met |
| `turn.final` within 1 s of the end of the speech (with the gate's 600 ms of silence) | 1,013 ms (the text 575 ms after the turn closed), missed | 722 ms (282 ms), met | 313 ms (254 ms), met | 1,310 ms (877 ms), missed | 482 ms (55 ms), met | 82 ms (0 ms), met |
| The speech keeping up as it plays | RTF 1.56: 19 stalls, 3.2 s waiting in 5.8 s of audio, missed | RTF 0.98: 1 stall of 0.25 s, nearly | RTF 0.56: no stall in 5.8 s, met | RTF 1.84: 22 stalls, 5.7 s waiting in 6.9 s, missed | RTF 0.25: 1 stall of 29 ms at the start, nearly | RTF 0.27: no stall in 4.9 s, met |

Two legs at once on the M1 Pro do not keep up (2026-12-13, release, the families through the helper, `MOQUI_ACCEPT_LEGS=2`:
both people speak at once, then both agents): the speech to text of both on the GPU has the turn's text 1.1 s after it
closed, against 0.26 s for one, and the CPU's text to speech runs at RTF 0.81 to 1.08, with up to 3 stalls of 0.1 to 0.2 s
each, against 0.60 and none. `calls/agent@local-legs` `auto` gives 1 there.

### `moqui models`

The catalog and the store from the command line, with no server running (the runtime's conf and components as the
server reads them):

| Command | |
| --- | --- |
| `moqui models list` | Each catalog model: mode, size, state (present, partial, missing), licence; each family with its variants' devices and what a binding of it would open here with nothing loaded (on the GPU the helper `ml@helper` chooses reports, the helper started to ask it, so a Mac's CPU helper reports Metal; else the CPU); then the store's directories no catalog lists. |
| `moqui models fetch <id>` | Shows the licence, attribution and any notice, then downloads with its progress; resumes a stopped download. Refused while `ml@download` is `never`. |
| `moqui models fetch <id> --vision` | Downloads the model's vision file alone, with which it sees images ([Images](#images)). `list` shows it under its model with its size and state. |
| `moqui models verify [--remove] [<id>]` | Checks the files of one model, or of every model with files here, by size and SHA-256, and reports what does not match; nothing is changed. With `--remove` a file that does not match is removed. |
| `moqui models remove <id>` | Removes the model's directory. |
| `moqui models hardware [--json]` | The hardware report below, with the hello of the helper `ml@helper` chooses (started to read it). |

Downloads go through the server's outbound HTTP client, a stream per file (moqui-ml-meta's `store::download`, which a
[standalone helper's](../interfaces/Ml-Helper.md#standalone) `moqui-ml-helper pull` shares over its own client).
Hugging Face redirects a file to its CDN;
the redirect is followed by hand, https only, at most five, with no credentials (none is needed). A production server
refuses internal addresses, as for a stored row's requests; `moqui models fetch` does where the environment or
`runtime/.env` sets `instance@purpose` to `production`, as it does not read it from the conf. A resumed download whose `206` starts anywhere
but where the part stopped is asked again for the whole file. A download that brings no byte for 60 s is closed (and
resumes at the next fetch), and the server's shutdown closes one in flight at once. A fetch holds an OS lock on the
model's `.fetch.lock`, so the server and `moqui models fetch` never write the same parts; the other answers that a
fetch is already running. Downloads run on a thread with no request's trace, so no `traceparent` goes to the model's
host.

## The Built-in page

System › LLM and Agents › Models › Built-in (`tools/screen/System/Llm/Models/BuiltIn.xml`), beside the endpoint list
(plans §2.4, D16), is where built-in models are set up. Its services are `org.moqui.agent.LocalModelServices`
(`crates/moqui-llm/src/local/admin.rs` and `admin_engine.rs`); the rows are `LlmLocalModel` and `LlmLocalModelSpeed`
(`local/rows.rs`).

| Box | What it shows and does |
| --- | --- |
| Hardware | What the server found (below), and the models' store and roots. |
| Installed | Each catalog model with files here and each model added from disk: mode, size, dtype or GGUF, device, loaded and the memory it holds (on which GPU, and what it moved to RAM, [Room on a GPU](#room-on-a-gpu)), the last failure of a call or a load since the server started with its detail (a user is told only that the model failed), the features bound to it, the speed tried here per device, its script and whether it needs a confirmation, and a fit mark. Set up (a catalog model's), Load, Unload, Try it, Bind, Settings, Confirm script and Remove. |
| Catalog | Every catalog model with its licence, attribution and notice, shown again in Download's dialog; its state (not downloaded, partly, downloading with its progress, failed with why, downloaded), where its files are read from (the store, or its own files location, with why a location is refused), Set up, Download or Try again, Files location, and a fit mark. |
| Add from disk | A model added by hand (below). |

- **Who.** Every service needs `AgentAdmin`, as the endpoint models do. Download, Remove, Add from disk, Confirm and
  Files location also need `ML_MODEL_ADMIN`: they change what is on the server's disk, let a script brought with a model
  run, which chooses code the server runs, or widen what the model helper reads. It is sealed (only a holder grants it)
  and seeded on `ADMIN_ADV`, as `CONF_EDIT` is. Without it the page shows Add from disk and Download disabled, saying
  why.
- **The fit mark** is the engine's admission check (§2.1.4, `Engine::fit_spec`) against this machine now: fits, tight
  (more than 80% of what is free, or only once other models are unloaded) or too large (more than the machine, the
  GPU or `ml@max-memory-mb` has), with its budget beside it: where it would load and what it needs there at the dtype
  it loads at, and what is free (`on cuda:0: needs 4.3 GiB, 14.9 GiB of 15.9 GiB free`, or `in memory: …`). The
  running helper answers it; with none running it is the same check with nothing loaded, on the GPU the helper's last
  hello named, else the host's memory. A family's variant shows its family and where its sessions last opened.
- **Files location** (`store#LocalModelFilesLocation`) sets where a catalog model's files are read from, checked as
  [Where a model's files are](#where-a-models-files-are) says; empty clears it, the store again. It is refused while
  the model downloads.
- **Download** starts the engine's background fetch (the path `ml@download` `auto` uses), whatever `ml@download` but
  `never`; a failed one is forgotten and tried at once. Refresh the page to see its progress.
- **Vision file**, on a chat model that can see and is downloaded without it, shows the file's size and what it changes,
  and downloads it alone. The Images column says whether the model sees.
- **Remove** unloads the model and deletes a catalog model's files (its settings stay; in its own files location only
  the files whose SHA-256 is the catalog's, naming any left); it is refused while the model downloads. For a model added
  from disk it deletes its rows (`LlmLocalModel`, its `LlmModel` rows on the local endpoint and their
  `LlmModelCapability` rows), and its files only when its directory is one of `ml@models-location`'s own and no catalog
  model's. It is refused while a feature binding (as the model or the fallback) or a gateway alias names one of those
  `LlmModel` rows, and while another model added from disk is in the directory it would delete (a catalog model's too).
- **Settings per model** are an `LlmLocalModel` row, for a catalog model a row with no location: `contextLength` (the
  script's `max_tokens`), `device` and `dtype` (the memory need measured again at them), `idleUnloadMinutes` (unloads
  the model sooner than `ml@idle-unload-minutes`; a reaper looks every 30 s) and `settingsJson`, merged over the catalog
  entry's settings, the `conf` of the script's `load`, each setting the entry offers held to its type and range. They
  are on the row rather than the `LlmModel`'s `api-config`, which is each session's options: several `LlmModel`s may
  name one built-in model, and the settings are the model's. They are read when the model loads, so a change applies
  at its next load (Unload it to have its next use load it with them).
- **Try it** calls the model once and times it, a first call with its load: an embedder gets text (a text a line) and
  answers its dimensions and the first values of a vector; a classifier text and labels; speech to text a recording
  (WAV or Ogg Opus); text to speech a sentence, which plays on the page (the last one per user, under the runtime's
  `tmp/ml-try/`, named by a hash of the user id; a Try removes the user's last file and any file there older than a
  day); a chat model a message, which it answers (128 tokens at most, no thinking) with the time to its first token and
  its tokens a second; a live model a recording, which it answers as a conversation with the text as its instructions.
  The rate (texts a second, times real time, or tokens a second) is kept per model and device
  (`LlmLocalModelSpeed`) and shown in Installed. A model named `fake` or `fake:<mode>` is tried on the fake engine.
- **Bind** writes the `LlmFeatureBinding` the Models page edits, to the `LlmModel` on the local endpoint that names the
  model, made with the model's id (else `local-<id>`) when there is none.

### Choosing a helper

**Built-in** manages the local child. **Manage remote helpers** opens the machine list. Viewing it
reads cached status. A scheduled check refreshes health and offered models each minute. **Refresh**
also retrieves the catalog. Management requires AgentAdmin, ML_MODEL_ADMIN and INSTANCE_ADMIN, plus
the environment's approver group when one is set. Actions are recorded as instance actions.

1. [Pair a helper](../interfaces/Ml-Helper.md#pairing-with-a-managing-server) or provision it in
   [Instances](../Run-Deploy.md#managed-instances). Select its name.
2. Open **Set up** on the model. **Check placement** previews the proposed settings. **Compare
   variants and helpers** uses the same context on each saved device. It reports download size,
   memory, current load and the output rate of the last successful test, including queue and prefill
   time. For copies of the same size with a confirmed fit it prefers spare capacity, lower load and
   more free memory. It does not start a load.
3. Save settings for that machine. Choose Download, Copy from an approved source, or an existing
   **Use in place** directory on that machine. Check the catalog's usage notice before downloading.
4. Verify, load and **Try** the chat model. Try uses just the selected helper. Bind a feature to the
   discovered model. Configure other copies under the same catalog name for [failover](Gateway.md#serving-one-model-from-several-helpers).
   Disable one pool member to take that copy out of service, or the helper to stop all new routing to it.

A hand-configured inference endpoint can still serve models without giving the manager control of its files.

### The local helper in a container

The server's own helper process needs its GPU's libraries on the host. **Run in a container** on the Built-in page runs
an ML helper image on this machine instead (`org.moqui.agent.MlHelperServices.switch#LocalHelper`), for example for
CUDA without its toolkit on the host. It is an option: the helper process stays the default.

- **What it needs.** The host `LocalDocker` ([System › Instances](../Run-Deploy.md#instance-management)) set to this
  machine's Docker or Podman, an environment with an operational vault, which keeps the container's keys, and
  `AgentAdmin`, `INSTANCE_ADMIN` and `ML_MODEL_ADMIN`. The first switch asks for the image, the environment, the GPU (as
  in [Provisioning an ML helper](../Run-Deploy.md#provisioning-an-ml-helper); empty is the CPU) and a port, 8490 by
  default, which only this machine reaches. An NVIDIA GPU needs the NVIDIA Container Toolkit. A server that itself runs
  in a container cannot offer its model folder this way.
- **What it makes.** The instance `local-container`, paired as any helper instance is, with this server's
  `ml@models-location` mounted read-only. The container's user (1000) must be able to read it. The server still
  downloads and removes the models.
- **What it answers.** The chat models of the `local` endpoint whose files are in the store, at the settings they have
  on this page. Bindings, model ids and the fallback role of `local` do not change. Embeddings, classification,
  speech, images and videos stay with the server's own helper, as do models with a files location of their own or added
  from disk. The page's Load, Set up and Try use the server's own helper too. The container's own are on
  [Helpers](#choosing-a-helper).
- **After a download or a change of settings,** choose **Switch back** and **Run in the container** again: the container
  reads both when it takes over. Until then a new model is answered by the server's own helper.
- **When it is not there.** The server checks it each minute. While it is offline the server's own helper answers. A
  call in between fails as one to any endpoint that does not answer, and a feature's fallback applies.
- **Switch back** gives the chat models to the server's own helper at once, then stops the container. The instance and
  its keys stay, so the next switch only starts it. Remove it in System › Instances.

### Setting up a model

A catalog model's Set up (`tools/screen/System/Llm/Models/BuiltInModel.xml`, from Installed or Catalog; the services
`get#LocalModelSetup`, `store#LocalModelSetting` and `create#LocalModelAgentModel`, `local/admin_setup.rs`, each
AgentAdmin's) is the page for what running it takes, before its files are here as well as after (plans/archive/Qwen4-Local.md
§6, "Setting up a local model"):

- **Its files**: when they were last found to be the catalog's and did not change since, with Check the files
  ([Checked files](#checked-files)).
- **Its settings**: those its catalog entry offers (`settings_offered`), each with its value set here, the catalog's,
  or what an unset one does, what it takes and what it does. Change sets one alone on the row's `settingsJson`, read
  as its type and refused outside its range or choices (`contexts 99 is not 1 to 16`); empty clears it. A choice or a
  boolean is a drop-down. The page says they apply at the model's next load. Qwen4 offers its contexts, cache type,
  second GPU (UD-Q4_K_XL and GSQ-RCO IQ3_S), what is kept for other models (UD-Q4_K_XL), drafted tokens,
  parked memory, experts in RAM, prompt piece, reserve, what it does when another model needs its GPU memory (`make_room`, which every catalog model offers), engram cache (charged against the RAM at admission, as parked memory is), decode threads (at
  most this machine's logical CPUs as a form sets it; a value kept from a larger machine is held to them at the load), thinking and sampling; the Qwen3 chat models their sampling and kept conversations.
- **Where it would load** (a model that places itself): the plan's answer at its settings, before a load: what goes on
  the GPU (of what it may use, and what is left free: the weights besides the experts with the caches and the working
  area, and the experts of how many layers), the first layers on a second GPU (with what is left free there), the
  experts left in RAM, and the contexts of how many tokens (as set; or chosen, with what it keeps on each GPU for the
  other models when it chose more than one, else why it took no second) with their caches (the
  attention cache at its type, QSA's block keys at f32); the plan's one-line summary below. The load chooses its
  contexts again against the free memory then, so the number loaded may differ from the preview's. At settings
  that do not fit, the plan's refusal with its numbers. It is the model helper's answer (`ask_place`), worked out
  while the model is not loaded and the helper runs; otherwise the page says why there is none yet (its files not
  here, the helper not started, the model loaded). After a load that was refused (an admission refusal, or a load or
  script error such as Qwen4's plan's) the page shows that refusal, with its numbers and how long ago, until the model
  next opens (`BuiltIn::refusal`).
- **What it needs of the machine**: a model meant for a GPU alone (`devices` `["gpu"]`) wants the helper's GPU build for
  the classes it keeps up on (`keeps_up_on`, CUDA when it names none). When the helper running has no such GPU, or
  none has started, the page names it: not installed, with how to build it (`./moq build --ml-helper cuda`, with a CUDA
  toolkit no newer than the driver's; for Vulkan the default helper built where `glslc` is); installed, where it is, and when a helper runs without
  that GPU, that `ml@helper` names another program or its GPU did not open.
- **Its use by agents** (a chat model): the `LlmModel` on the local endpoint that names it, or Make a model for agents,
  which makes one so Assist and the other features can be bound to it: its id the model's (else `local-<id>`), its
  tier, `maxOutput` and `reasoningJson` from its catalog entry's `agent` (else `fast`, a quarter of its context at most
  4096, no levels), its `contextWindow` its context length (`contextLength`, else its settings' `max_tokens`). It is
  refused when a model on the local endpoint names it already (on the dev instance the conf's `qwen4` names Qwen4).

### A model added from disk

The admin gives an id, a directory or a weight file, a mode and a script (D13). The id is lower case letters, digits,
`.`, `_` and `-` of at most 40, and not a catalog model's. The directory is held to `ml@models-location` and
`ml@model-roots` with symbolic links resolved, so a link out of them is refused. The script is a component's model
script (each component's `ml/*.js`), or the name of a `.js` file directly in the model's directory (a link to a file
elsewhere is refused). The Confirm dialog shows the file's text (its first 64 KiB, saying so when there is more; a
script over 4 MiB is refused) and the SHA-256 of the same read, and Confirm script, by a holder of `ML_MODEL_ADMIN`,
pins the model to it: Confirm is given the hash shown and is refused when the file is not those bytes now. Until then, and
after the file changes, a call of the model answers `notBuiltIn` saying so; the session checks the hash again at every
open.

The engine resolves such a model by its `LlmLocalModel` row (through the entity cache, at each call): its files are the
safetensors and GGUF files of the directory (only the file given, when a file was given) and the JSON and text files
beside them, three levels down (a link to a file elsewhere is no file of the model); its working memory is its
settings' `working_memory_mb`, else for a chat model's GGUF its key/value cache at its `contextLength` (else 8192) as
the file's metadata sizes it, half again, and 256 MiB, else 256 MiB.

**Adding a GGUF** (plans §2.11): a Llama-like model published as a GGUF (`llama`, `qwen2` or `qwen3` in its
`general.architecture`, Mistral's included) is added with mode `chat` and the component script
`component://framework/ml/chat.js`: no script of its own, so no confirmation (D13's confirmation is for a script
brought with the model). Its settings come from the file's metadata, its tokenizer and template too; `contextLength`
sets its context, `settingsJson` the sampling settings and `working_memory_mb`. Try it answers a message with its
speed, which Installed then shows. Another architecture's GGUF (Gemma, Phi) keeps llama.cpp's names, which the script
does not read. Its spec is kept while its row and the size and time of its location,
directory and script are unchanged; the session hashes the script bytes it runs at every open.

**Updating its files.** The engine maps a GGUF loaded on the CPU, so a new version of the file goes in beside the old
and is renamed over it (or the model is unloaded first, on the Installed tab): copying over a loaded file with `cp`,
`scp` or `rsync --inplace` takes the helper down, or the desktop app with it, and a copy of the same size changes the
weights of the running model ([Replacing a model's file](#the-store)).

## On the desktop

The desktop app with its own node runs everything here in the node, in process. As a client of a server (no node
started) it runs the framework's speech models itself for dictation and reading aloud (plans §2.10, M9;
`crates/moqui-client/src/speech`, the commands in moqui-client-tauri's `speech`): the same engine, catalog and store
with no facade, conf or database. Its scripts are the framework's `ml/` staged with the app's shell, only the catalog's
`stt` and `tts` models with the framework's scripts are offered, and the models live in the node's own store
(`runtime/models/` of the app's data directory for the bundled runtime, shared with the node's mode), downloaded only when the person agrees in the shell (the size, licence and attribution shown first) and
fetched over the client's own HTTP client, https only, resumed and checked as `moqui models fetch` does. The engine
takes two session threads, keeps a model loaded for 10 minutes, picks its device by `auto`, and shuts down with the app.
How the shell chooses between it, the server's gateway and the browser is [Desktop-Client, Speech on this
computer](../ui/Desktop-Client.md#speech-on-this-computer).

Measured on 2026-12-09 (`cargo test -p moqui-client --features speech --lib speech -- --ignored --nocapture`: the
catalog's settings, `q8_0` on candle's CPU, an AMD Ryzen 9 9900X, 12 cores, Linux), the call the desktop's commands make:

| | First call (the model loads) | Warm |
| --- | --- | --- |
| Dictation: 9.7 s of speech (`testdata/audio/fogg16k.wav`) by Qwen3-ASR | 6.0 s (RTF 0.62) | 1.6 s (RTF 0.16) |
| Read aloud: two sentences (17 words), 6.5 s of speech, by Qwen3-TTS (`ryan`) | 10.2 s, first audio at 5.2 s | 5.1 s (RTF 0.78), first audio at 280 ms |

The text came back right in both rounds. A warm read-aloud keeps ahead of its playback, so the shell's pieces play
without a gap after the first.

## On Android

The Android app with its `speech` feature (on by default, D40;
[Mobile-Client, Speech on this device](../ui/Mobile-Client.md#speech-on-this-device)) runs the same engine, catalog
and store in its own process (`DeviceSpeech::phone`, `phone_config`): the CPU alone, one session thread (a dictation's
model unloads for a reading's, so both are never in memory), the models held to 60% of the phone's memory (admission
refuses one over it, as the free memory a phone reports does not count what Android's low-memory killer takes back),
a model unloaded 2 minutes after its last use, and in the background the engine shut down (a load or call under way
interrupted) and the allocator's free memory given back to the system (`mallopt(M_PURGE_ALL)`), calls refused there;
the scripts staged from the app's embedded files and the models in the app's data directory, downloaded only when the
person agrees, with the choice of unmetered networks only, and a download failed on the network resumed by range a few
times.

Measured on 2026-12-09 on the moqui-36 emulator with 6 GB of memory (x86_64, Android 16, 4 cores of the same Ryzen 9
9900X without AVX2 or FMA, so slower than its host and not a phone's figure), offline, through the shell's commands as
the page calls them (a debug build with `--speech`, its dependencies and moqui-ml optimized as always), the host busy
with other builds:

| | First call (the model loads) | Warm | Peak resident memory |
| --- | --- | --- | --- |
| Dictation: 9.7 s of speech (`fogg16k.wav`) by Qwen3-ASR | 28.0 s (RTF 2.9) | 16.5 s (RTF 1.7) | about 2.4 GB |
| Read aloud: two sentences (23 words), about 9.5 s of speech, by Qwen3-TTS (`ryan`) | 67.1 s, first audio at 12.5 s | 56.4 s (RTF 5.7), first audio at 2.9 s | about 2.2 GB |

Both transcripts came back right, and both models ran in 6 GB, where before the quantized loads kept only their
8-bit weights (about 4.6 and 5.1 GB resident) the low-memory killer ended the app as Qwen3-TTS loaded. In the
background the app's resident memory fell from 2.1 GB to 0.27 GB within seconds; a dictation whose model was loading
when the app went to the background was refused 1.5 s later and its memory given back. The dictation's step is slower
here than before the change, as the output head is now multiplied at 8 bits too and this CPU has no AVX2 for candle's
8-bit kernels (on the desktop's CPU the step went from 21 to 14 ms); a phone's arm64 cores with NEON and dot products
have them.

## Hardware

System's Built-in page shows what the server found: the CPU's model, physical and logical cores and SIMD features
(AVX2, AVX-512, NEON, dot product, i8mm and the rest, by run-time detection); total and available memory (the
`sysctl` and `vm_stat` commands on macOS, `/proc/meminfo` held to a cgroup v2 limit on Linux); each GPU with its memory
and whether the engine's helper uses it (the GPUs its hello names: the Metal device in a metal build, Apple's GPU on
Apple silicon otherwise, NVIDIA cards by `nvidia-smi`, the DRM cards of `/sys/class/drm` on Linux); what the helper was
built with (`cpu`, `metal`, `cuda`, `vulkan`, `accelerate`; `cpu` alone before a helper said hello, [The helper
process](#the-helper-process)); and the hints: an NVIDIA card on a build without CUDA would be used by a CUDA build (or
by candle's Vulkan in a `vulkan` build), an Apple GPU by a metal build, and an AMD or Intel GPU by candle's Vulkan in a
`vulkan` build, a discrete one by `auto` and an integrated one by `ml@device vulkan`.
