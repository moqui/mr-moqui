# Machine learning

Status 2026-12-09: built through M11. M0b and M5 to M9 and M11 (the Qwen3 defaults, D30 to D33; M6's lead, D38; Assist
in calls, D39, D42, D43; transcripts; speech on the desktop and on Android, D40, D44; small chat models, D41), checked
on Linux with CUDA (§6 point 5); speech on a CPU at q8_0 with only the 8-bit copy held (D35); the engine on Burn as a
build option ([ML-Burn-Engine](ML-Burn-Engine.md), BE5). **Archived 2026-12-09**: what was left (a 30B class model, D26;
the CPU's repacked weights in admission; the leftovers of §2.11, §6 and §7) is in [Future-Plans, Machine
learning](../Future-Plans.md#machine-learning), and the checks this machine cannot run (a real arm64 phone, the
desktop's bundles, Assist with real people and a real cluster) in [Testing-Needed](../Testing-Needed.md). This is the
machine learning half of the first pass of 2026-12-05; the other half is [Media](Media.md). It was split, corrected and
widened the same day after a review against the code. The direction and the decisions of §5 are the user's of
2026-12-05:

- candle as the inference runtime (the spike's binary size is in §2.1.1; the only one as first decided, since
  2026-12-08 the default one with Burn's backends as build options, BE5), in a crate `moqui-ml`, with each model a JavaScript model script on `ec.ml`, an API
  with PyTorch's names (§2.1.2, §2.1.3).
- The built-in engine is an alternative to an external ML environment, for the common light work: embeddings,
  classification, speech to text, text to speech, and chat models where they are fast enough.
- Built-in models are set up in the same System area as endpoint models: a model file or directory, the script that
  runs it, and the hardware the server found (§2.4). A very basic LM Studio.
- The project ships the engine and a small number of model scripts, only for models that download and run as their
  publishers made them. Any other model, and the script it needs, is the installation's own to add (D15).
- Local text to speech and speech to text on the server, in the desktop app and in the mobile app, for Assist in calls
  and for private transcripts of calls kept in Knowledge or Files.

The model defaults (§2.3) were proposed from the research of 2026-12-05. On 2026-12-06 the user set the Qwen3 family
as the first defaults, the small variants first (D30 to D33), with the next steps decided from M0b's numbers on them.
That work runs through M6.

The goal: a recording or a voice is something the framework can hear and speak, a text something it can embed and
answer, with no service the operator installs and nothing that leaves the deployment unless an admin points it
elsewhere.

Sections: [1 what is there](#1-what-is-there) · [2 design](#2-design)
([2.1 engine](#21-the-engine-moqui-ml-and-ecml), [2.2 local endpoints](#22-local-models-are-endpoints),
[2.3 models](#23-models-the-defaults-and-how-they-arrive), [2.4 System](#24-built-in-models-in-system),
[2.5 embeddings and classification](#25-embeddings-and-classification),
[2.6 speech on the server](#26-speech-on-the-server),
[2.7 speech worker](#27-the-built-in-speech-worker), [2.8 Assist in calls](#28-assist-in-calls),
[2.9 transcripts](#29-transcripts-of-calls-in-knowledge-or-files), [2.10 desktop and mobile](#210-desktop-and-mobile),
[2.11 chat models](#211-chat-models)) · [3 phases](#3-phases) · [4 tests](#4-tests) · [5 decisions](#5-decisions) ·
[6 open points](#6-open-points) · [7 later and not in scope](#7-later-and-not-in-scope) ·
[8 Burn spike](#8-burn-spike)

## 1. What is there

Read from the code on 2026-12-05, and brought up to date on 2026-12-09 with what M5 to M6 built (§3).

| Area | Now | Where |
| --- | --- | --- |
| The LLM facade | `llm-facade` has `endpoint` (a server, with a `protocol`: `chat-completions`, `responses`, `anthropic-messages`, `fake` or, since batch 2C, `local` for the built-in engine; a `local` flag meaning the data stays on site), `model` (on an endpoint) and `bind` (a feature to a model). Features are free text; the code resolves `assist`, `title`, `summarize`, `classify`, `ai-field`, `embed`, `transcribe`, `transcribe-live`, `speak` and `text-action`. Database rows (`LlmEndpoint`, `LlmModel`, `LlmFeatureBinding`) override the conf by id. The `fake` protocol answers in process. Speech and embeddings build their own HTTP calls and do not go through the `Protocol` trait. | `crates/moqui-llm/src/conf.rs`, `provider/mod.rs`, `registry.rs`; `LlmEntities.xml` |
| System screens | System › LLM and Agents › Models: boxes Endpoints, Models and Feature Bindings, with detail screens. This is where an admin points the server at a llama-server, vLLM or other OpenAI-compatible endpoint. Since M5a a Built-in page beside them: the hardware, installed models, the catalog, a model added from disk with its confirmed script (§2.4). | `System/Llm/Models.xml`, `Models/ModelList.xml`, `Models/BuiltIn.xml` |
| The gateway | `/llm/v1` answers `/models`, `/chat/completions`, `/responses`, `/embeddings`, and since M5b `/audio/transcriptions` and `/audio/speech` for endpoint and local models, with keys, clients and quotas; chat for local models since M11. | `crates/moqui-llm/src/gateway.rs`; [Gateway](../../docs/ai/Gateway.md) |
| Speech to text | The `transcribe` binding: an OpenAI-compatible `/v1/audio/transcriptions` endpoint, behind `org.moqui.call.SpeechServices.transcribe#Audio` and `get#SpeechProvider`. It serves Assist's dictation, live captions, voicemail transcripts and chat voice notes. Since batch 2C the binding may name a model on the `local` endpoint (the built-in engine, `crates/moqui-llm/src/local`), which hears the audio decoded to 16 kHz in process: Qwen3-ASR on the engine (`ml/qwen3_asr.js`), batch and live, or the fake engine in tests. The `speech-local` stub and `calls/captions@provider` are gone. | `crates/moqui-llm/src/speech.rs`, `local/`; `crates/moqui-core/src/llm_hooks.rs` |
| Captions | Each leg's own audio, gated by level (−50 dBov), cut at a 600 ms pause or at `calls/captions@chunk-seconds` (5), resampled to 16 kHz and sent as a WAV. Two chunks at once, a queue of six, 20 s each. They run on the call's media node. The notice's provider label and its `local` flag come from the `transcribe-live` binding's endpoint, else the `transcribe` one's (batch 2C). Chunks start with the 200 ms before the gate opened (`voice::PRE_ROLL`). The agent's own voice is a leg and is captioned too (until M7). | `crates/moqui-host/src/rtc/captions.rs`; `CallCaptions.js`; [WebRTC, Captions](../../docs/interfaces/WebRTC.md#captions) |
| Text to speech | Since M5b the `speak` binding, `SpeechServices.speak#Text` and `stream#Speech`, and prompts from text (voicemail, IVR, queue places, the recording notice) cached by text, voice and model; Qwen3-TTS on the engine (`ml/qwen3_tts.js`). | `SpeechServices.xml`; `crates/moqui-llm/src/speak.rs`; [Built-In-Models](../../docs/ai/Built-In-Models.md) |
| Voice agents | A `CltAgent` leg joins a call and talks to an external speech worker over `ws://` only (the agent bridge): the room's mix less the agent at 16 kHz in 20 ms frames in, PCM at 24 kHz out, `say` and `clear`, visemes, the played clock. The worker makes every speech event (`turn.final`, `vad.*`, `barge`, `say.*`); the server forwards them. Since M6 the built-in worker runs in process with `calls/agent@url` `local:` (`hear` `turns` or `barge`), over a channel pair. | [Call-Agent](../../docs/interfaces/Call-Agent.md#the-built-in-worker); `crates/moqui-host/src/rtc/agent.rs`, `rtc/transport.rs`, `rtc/worker/` |
| Assist in calls | The presenter is built (AP1 to AP3), and so are the `speak` binding and the speech worker (M5b, M6). The assistant's name (`ASSIST_NAME`) and the matcher that hears it (`moqui_llm::name::addressed`, `wake_name`) are built. Voice (AP7, M7) is not: spoken requests from directors' captions answered aloud. | [Assist-Presenter §2.13](Assist-Presenter.md#213-voice); [Future-Plans](../Future-Plans.md#assist-presenter) |
| Transcripts | `CallTranscript` rows from captions when `calls/captions@store` is true, kept for `calls/captions@retention-days` (30), and voicemail transcripts. Nothing transcribes a call recording, and no transcript becomes a document. A recording has a notice and consent (`calls/recording@ack-required`); captions have only a notice. | `CallEntities.xml` `CallTranscript`; [Call-Recording](../../docs/interfaces/Call-Recording.md#the-notice-and-consent) |
| Local models | Since M5 `moqui-ml` (candle; Burn as a build option, BE5) under the `ml` feature, with rayon for it alone; the four Qwen3 scripts and their libraries in the framework's `ml/`, the catalog, the store and `moqui models`. Semantic Find's embedder is the `embed` binding, local or an endpoint. | `crates/moqui-ml`; `runtime/components/base/framework/ml/`; [Built-In-Models](../../docs/ai/Built-In-Models.md); [Semantic-Find](../../docs/ui/Semantic-Find.md) |
| The script engine | quickjs-oxide, the project's fork, a git dependency wrapped by moqui-core's `script` module; no crate of its own wraps it. An interpreter with no JIT; a host call costs 0.25 to 0.5 µs ([Profiling4](../Profiling4.md)). A runtime is not `Send`: one thread each. The collector is mark-sweep; since M5 (a9891d799) host objects declare their external bytes, so tensors press it (D25). Typed arrays cross to `ec.ml` (`Float32Array`, `Int32Array`, `Uint8Array`, one copy); elsewhere only `Uint8Array` crosses, by copy. `script/standalone.rs` is a runtime with no `ec`, a heap cap and an interrupt. A script module's value lives only for the run that loaded it. | `crates/moqui-core/src/script/`; [JS-Service-Scripts](../../docs/dev/JS-Service-Scripts.md#script-modules) |
| Audio code | Opus encode and decode, the resampler for any rates, the Ogg Opus writer and reader, the WAV reader and writer and decoding a WAV or Ogg Opus file at a chosen rate are in `moqui-audio` (moved there in M5 from moqui-rtc and moqui-host's `sip` and captions, which use it). The FFT, STFT and mel are moqui-ml's. | `crates/moqui-audio/src/`; `crates/moqui-ml/src/audio/` |
| Hardware | The server reads core count, memory and load on Linux (`resources.rs`). Since M5a moqui-ml's hardware report adds the CPU's model, cores and SIMD features, memory on Linux (held to the cgroup's limit) and macOS, and the GPUs from Metal, `nvidia-smi` and `/sys/class/drm`; `moqui models hardware` prints it. Windows gives only logical cores and SIMD features. | `crates/moqui-core/src/context/resources.rs`; `crates/moqui-ml/src/hardware/` |
| A cluster | A node's role is about edge and front only. A media node is one with `media-server@enabled`; a call is pinned to it. Nothing sends a service to the node that has a model or a GPU. | [WebRTC](../../docs/interfaces/WebRTC.md); [Run-Deploy](../../docs/Run-Deploy.md) |
| Desktop and mobile | The desktop app is one binary that runs a node in process or as a sidecar, or is a client of a server; it links moqui-core and the script engine in every mode. The Android app is a client; its Rust core links neither and runs no JavaScript. It builds for arm64-v8a and x86_64. Offline map packages show the download pattern (asked, removable, and on the phone the user's choice of unmetered networks only). | [Desktop-Client](../../docs/ui/Desktop-Client.md); `crates/moqui-desktop/README.md`; [Mobile-Client](../../docs/ui/Mobile-Client.md#offline-map-packages) |
| Knowledge and Files | Knowledge is the wiki's spaces (`WikiServices.xml`: `update#WikiPage`, `ensure#UserNotesSpace` for a private space); Files is the drives (`FileServices.xml`: `save#Text`, `ensure#PersonalDrive`). Both are indexed for search. | [Revision-Management](../../docs/data/Revision-Management.md) |

## 2. Design

### 2.1 The engine: moqui-ml and `ec.ml`

D3, D9 and D10.

- **The crate.** A new crate `moqui-ml` (CC0, permissive dependencies only) in the static graph of the server, the
  desktop app and the Android app. It binds to quickjs-oxide itself and does not depend on moqui-core, so the Android
  app can link it.
- **What is native.** The compiled part is candle, and Burn in a `burn` build, behind one engine-enum tensor type
  chosen at run time (`ml@engine`; [ML-Burn-Engine](ML-Burn-Engine.md)), and a small set of native operations around
  it.
- **What is script.** Each model's wiring is a JavaScript model script, written against `ec.ml`, an API with PyTorch's
  names. A new model, or a fix to one, is a script and its weights, not a new binary.
- **Users.** Embeddings for Semantic Find and classification are the first (§2.5), then speech (§2.6), then small
  chat models (§2.11).
  Image models for mr-home's photo search can follow on the same engine (§7).
- **The feature** is `ml`, in moqui-host's Enterprise list (so Maximal and Debug have it) and forwarded as the others
  are. `speech-local`, an empty feature today, goes. Lite does not have it (D18): a Lite
  install uses an endpoint for any model.
- **Build profile.** A workspace crate builds unoptimized in dev and test, while dependencies build at level 3. The
  crate's own mel and STFT code would then be far too slow for the regression budget, so `.cargo/config.toml` gets
  `[profile.dev.package.moqui-ml] opt-level = 3`, and the desktop app's own list the same.
- **rayon comes in.** candle, `gemm` and `tokenizers` compute on rayon's global pool. The workspace has kept rayon
  out until now (`image`'s is off). This plan reverses that for the `ml` feature only, and sizes the pool at boot
  (§2.1.4).

#### 2.1.1 What is native and what is a script

| Native, in `moqui-ml` | Script, a model script |
| --- | --- |
| candle's tensors and operations on CPU (Metal in every macOS build, CUDA a build option; Burn's Flex, Vulkan, CUDA and Metal as build options, BE5), quantized matrix multiplies | Each model's architecture: which layers, in what order, with which settings |
| Fused blocks where a script would make too many calls: attention with a key/value cache, RoPE, RMSNorm and LayerNorm, an LSTM, softmax, sampling | The weight names (a checkpoint's own, read as they are) |
| Audio analysis: an FFT, mel spectrogram, STFT and inverse STFT. Decoding (WAV, Ogg Opus) and resampling come from the shared audio crate (below) | Decoding loops: greedy, beam, transducer, codebook and flow steps; streaming state |
| Tokenizers (`tokenizer.json`, or the vocabulary in a GGUF), chat templates, the safetensors and GGUF loaders, the model store (§2.3) | Text and audio before and after: normalizing numbers for speech, joining segments |
| Sessions and their threads, memory admission, gathering the call worker's audio frames into chunks (§2.1.4) | The mode's contract (§2.1.3) |

- **The shared audio crate.** Opus, the resampler, the Ogg writer and reader and the WAV reader and writer, once
  spread over moqui-rtc and private parts of moqui-host, are in a small crate, `moqui-audio` (M5), that moqui-rtc,
  moqui-host and `moqui-ml` use, and that builds for Android without the SFU. Only the FFT (a permissive crate, or
  our own), STFT and mel are new code.
- **No GPL in the path.** A text to speech model that needs espeak-ng (GPL-3.0) for grapheme to phoneme is not a
  default, and espeak-ng is not linked or run. If a needed language has no other way, that model's phonemizer is a
  later `mr-gpl-helper` subcommand, decided then.
- **Inference: candle by default** (D9 as revised by ML-Burn-Engine BE1 and BE5). `candle-core` and `candle-nn` 0.11
  (MIT OR Apache-2.0, pure Rust, by Hugging Face).
  - **Burn as a build option.** Burn 0.22 runs the same scripts with `ml@engine burn` in a build with its `burn`,
    `burn-vulkan`, `burn-cuda` or `burn-metal` feature, none of them in a package (BE5). No ONNX Runtime (`ort`) or
    tract, and no native library to ship on any platform.
  - **candle-transformers** holds candle's models, which here are references for writing scripts, not code we call.
    The loaders are in candle-core. M0b measures the build without candle-transformers, with its few quantized-layer
    and sampling helpers written in `moqui-ml`: fewer crates and a shorter build if it holds.
  - **Hardware.** The packages build candle's CPU path (its own SIMD matrix code, `gemm`, threads on rayon).
  - **GPU builds.** Metal (with Accelerate) is in every macOS build, desktop and server (D34). CUDA (`cuda`) is a
    build option for a server the operator builds where the toolkit is (`nvcc`); the other packages CI builds are CPU
    only (D19), and Build-Test has the steps. candle has no Vulkan backend; an AMD or Intel GPU is used by Burn's
    Vulkan in a `burn-vulkan` build (the Burn option recommended, BE5): a discrete one by `auto`, an integrated one
    only by `ml@device vulkan`. System says which (§2.4).
  - **Accelerate on macOS.** candle's `accelerate` feature uses the system's own library for the CPU path, with
    nothing to ship. M0b measured it (§2.3): it speeds up whatever multiplies many rows at once (a 253-token
    document 2.4x, the reranker 2x, ASR's encoder and prefill: a turn's final 725 ms against 1,322, TTS's codec 16 ms
    a frame against 28), leaves batch-1 decode steps as they were (bound by memory), and slows only very short texts
    (5-token texts 16 a call: 13.6/s against 36.8). Decided (D34) and built (63a3043f8): `accelerate` and Metal in
    every macOS build, desktop and server, `auto` taking Metal.
  - **Never MKL.** Intel MKL (`mkl`) is never on: its licence is Intel's, not an open one.
  - **Precision.** On a CPU candle computes in f32, so a half-precision checkpoint takes about twice its file size in
    memory. Quantization is GGUF's k-quants, for matrix multiplies only; an int8 safetensors or ONNX file is not
    something candle runs. Both to confirm in M0b; §2.3's sizes follow from them.
  - **Tokenizers.** `tokenizers` 0.23 with `fancy-regex` only, as candle-core itself takes it: no Oniguruma, and no
    C++ for the SentencePiece trainer.
  - **The spike of 2026-12-05.** `speech_local::transcribe` was made a real greedy Whisper decode in Rust, full
    precision and quantized GGUF, with the tokenizer, behind `speech-local`. It was then built in the release package
    (Maximal with the dev tools) and reverted; the patch is kept outside the repository. Against the same build
    without it:

    | | Before | With candle | Added |
    | --- | --- | --- | --- |
    | `target/release/moqui` | 241.1 MiB | 247.1 MiB | +6.0 MiB (+2.5%) |
    | Stripped | 190.0 MiB | 194.5 MiB | +4.6 MiB (+2.4%) |
    | Stripped, gzipped | 84.4 MiB | 86.1 MiB | +1.7 MiB |

    - The build took 2 min 36 s, compiling candle and relinking.
    - The tree gained about 60 crates: candle, `gemm` and `pulp`, `safetensors`, `tokenizers`, `rayon`, `float8` and
      small helpers. `cargo deny check licenses` passed with the repository's `deny.toml`.
    - Most of the cost is candle-core's kernels (the k-quant types among them) and the tokenizer, paid once.
    - With the models in scripts, the binary carries `ec.ml`'s bindings in place of the model code. M0b measures the
      size again, for the server and for the Android app per ABI (which gains the script engine as well).
  - **The built engine** (M0b, 2026-12-06): the release package (Maximal with the dev tools) as committed, against
    the same features less `ml` (`--no-default-features -F devtools,moqui-host/<Maximal's features but ml>`), on the
    M1 Pro (aarch64 macOS) with `CARGO_BUILD_JOBS=4`. The spike's "before" was an older tree, so compare within a row:

    | | Without `ml` | With `ml` | Added |
    | --- | --- | --- | --- |
    | `target/release/moqui` | 205.0 MiB | 217.0 MiB | +12.0 MiB (+5.9%) |
    | Stripped | 165.0 MiB | 174.3 MiB | +9.3 MiB (+5.6%) |
    | Stripped, gzipped | 78.8 MiB | 82.1 MiB | +3.3 MiB |

    - About twice the spike's cost: the bindings, the session engine and catalog, minijinja for chat templates, the
      FFT crates and the whole of candle-nn and tokenizers are in, where the spike linked only what Whisper used.
    - **No candle-transformers:** `cargo tree -p moqui-ml -i candle-transformers` finds no such package, and
      Cargo.lock has none. `ml` adds 61 crates to the server's tree (761 against 700): candle-core and candle-nn,
      `gemm` (7 crates) and `pulp`, `safetensors`, `tokenizers` and its helpers, `rayon`, `rustfft` and `realfft`,
      `minijinja`, `float8` and small derive and helper crates.
    - **Build time.** moqui-ml and all of its dependencies from cold, release, 4 jobs: 82 s (candle-core 50 s,
      moqui-ml 24 s, tokenizers 23 s; candle-core, candle-nn and moqui-ml are the critical path). The server binary
      after a moqui-ml change: 6 min 4 s; switching `ml` off: 5 min 50 s (both recompile moqui-llm, moqui-host and
      what depends on them, then link).
  - **Script overhead** (M0b): `ec.ml.memory()` gives the calls a runtime made and the time in them when a
    measurement turns the count on (`moqui_ml::js::count_calls`; off it costs one relaxed load a call). On the CPU an
    ASR decode step is 103 calls in 32 ms with 1.0–1.3% of it outside them; a TTS frame (80 ms of audio) is 821 calls
    with 1.6% outside; the embedder and reranker, one fused `nn.DecoderLayer` call a layer, about 120 calls a forward
    and under 0.1% outside: 2 to 3 µs of script a call. Metal's numbers are not comparable (an operation returns
    before the GPU runs it).

#### 2.1.2 `ec.ml`: PyTorch's names on candle

D10.

- **The rules:**
  1. **PyTorch's names and meaning**, where PyTorch has the operation. That means its broadcasting, `dim` and negative
     dims, `keepdim`, and `torch.nn.functional`'s names, so a reference implementation in Python ports line by line.
     - The names are PyTorch's own, snake_case included (`index_select`, `log_softmax`,
       `scaled_dot_product_attention`), not camelCase versions (D11).
     - Our additions, which PyTorch lacks, use the same style (`to_array`, `chat_template`).
  2. **What candle lacks is added natively**, never emulated in a script: a loop over elements in the interpreter is
     far too slow.
  3. **Inference only.** No autograd and no optimizer; training is not in scope (§7).
  4. **Methods, not operators**: JavaScript has no operator overloading, so `a.add(b)` and `a.matmul(b)`.
  5. **Data crosses only at the edges**, as typed arrays (`Float32Array`, `Int32Array`, `Uint8Array`), never element
     by element, and with one copy each way. The engine has the buffer calls for this; the binding that uses them is
     new work in M5, since today only `Uint8Array` crosses.
  6. **An error names the operation, the shapes and the dtypes**, and is a JavaScript exception the script can catch.
  7. **No complex numbers.** candle has no complex dtype, so `stft` answers, and `istft` takes, a real and an
     imaginary tensor (or magnitude and phase), stated in the reference.
- **The surface.** A sketch; `docs/dev/JS-ML.md` will be the reference, with `moqui-host.d.ts` and the typegen golden as
  AGENTS.md asks. The typings give a model script its own `ec` type with only `ml` and `logger`, as `MoquiBrowserEc`
  is a restricted `ec` today.

  | Area | `ec.ml` | PyTorch |
  | --- | --- | --- |
  | Making tensors | `tensor(data, {dtype, device})` from a typed array or nested arrays; `zeros`, `ones`, `full`, `arange`, `linspace`, `randn` (seeded), `cat`, `stack`, `where` | `torch.*` |
  | A tensor | `shape`, `dtype`, `device`, `dim()`, `size(d)`, `to(dtype or device)`, `float()`, `contiguous()` | `Tensor.*` |
  | Shape | `view`, `reshape`, `transpose`, `permute`, `unsqueeze`, `squeeze`, `expand`, `repeat`, `flatten`, `chunk`, `split`, `flip`, `roll` | the same |
  | Indexing | `narrow`, `select`, `slice(dim, start, end, step)` for `x[:, a:b]`, `index_select`, `gather`, `scatter`, `masked_fill`, `tril`, `triu` | the same; `slice` ours |
  | Math | `add`, `sub`, `mul`, `div`, `pow`, `matmul`, `einsum`, `exp`, `log`, `sqrt`, `rsqrt`, `sin`, `cos`, `tanh`, `sigmoid`, `erf`, `abs`, `neg`, `floor`, `ceil`, `round`, `clamp`, `maximum`, `minimum`, `sum`, `mean`, `std`, `var`, `norm`, `max`, `min`, `argmax`, `cumsum`, `softmax`, `log_softmax`, `topk`, `sort`, `multinomial`, `eq`, `ne`, `gt`, `ge`, `lt`, `le` | the same |
  | Out | `to_array()` (a typed array; ours), `item()`, `tolist()` | `numpy()`, `item()`, `tolist()` |
  | `ec.ml.F` | `linear`, `conv1d` and `conv2d` (with `groups`), `conv_transpose1d`, `layer_norm`, `rms_norm`, `group_norm`, `batch_norm`, `embedding`, `gelu`, `silu`, `relu`, `elu`, `leaky_relu`, `glu`, `pad`, `interpolate`, `scaled_dot_product_attention` (fused: causal, a mask, grouped-query), `rope` (ours: the rotation styles in use) | `torch.nn.functional` |
  | `ec.ml.nn` | `Linear`, `Conv1d`, `ConvTranspose1d`, `Conv2d`, `Embedding`, `LayerNorm`, `RMSNorm`, `GroupNorm`, `BatchNorm1d`, `LSTM`, each made from a weight prefix; a quantized checkpoint's weights give quantized layers without the script asking; weight norm (`weight_g`, `weight_v`, common in audio codecs) folded at load | `torch.nn` with `load_state_dict` |
  | Weights | `load(files, {dtype, device})` gives a state dict: `get(name)`, `prefix(p)`, `has(name)`, `keys()`, `meta()` (GGUF's). Safetensors, sharded or not, and GGUF; loaded once per process by file and hash, and shared by every session; files only inside the model's directory | `load_file`, `state_dict` |
  | Generating | `KVCache`, `sample(logits, {temperature, top_k, top_p, repetition_penalty, seed})`, `chat_template(template, messages, {tools, add_generation_prompt})` (ours: Jinja, through `minijinja`, Apache-2.0) | transformers' `generate` pieces and `apply_chat_template` |
  | Audio | `audio.decode(bytes)` (WAV, Ogg Opus), `audio.mel_spectrogram`, `audio.mel_filterbank`, `audio.stft`, `audio.istft`, `audio.resample` | torchaudio |
  | Tokens | `tokenizer(file)`: `encode(text, {add_special_tokens})`, `decode(ids, {skip_special_tokens})`, `token_to_id`. Also from a GGUF's own vocabulary. SentencePiece `.model` files through a small pure-Rust reader (M0b) | Hugging Face tokenizers |
  | Hardware | `devices()`: what §2.4 found, so a script can place layers | `torch.cuda.*` |
  | Memory | `scope(fn)`: the tensors made inside are freed when it returns, all but what it returns. `dispose()` frees one now. `memory()` gives the counts (§2.1.4) | `tf.tidy` (TensorFlow.js) |

  The operations added in this revision are the ones the default models need and the first sketch lacked: `sin` and
  `cos` (Whisper's positions, RoPE, flow steps), an LSTM (Parakeet's prediction network, and VAD models such as
  Silero), `batch_norm` and grouped convolution (FastConformer). Parakeet's relative-position attention is not the
  fused one: it is written from `matmul` in the script, or becomes a second fused block if M0b says so.
- **Where `ec.ml` is.**
  - The bindings are in `moqui-ml`, against quickjs-oxide. `moqui-ml` makes its own runtimes for model scripts, each
    with a global `ec` that has only `ml` and `logger`; on the server they are built as `script/standalone.rs` builds
    its runtime today.
  - A service's or a screen's `ec` does not get `ec.ml` at first (D17), so moqui-core does not install it.
    The server reaches the engine through the facade (§2.2).
  - The desktop app has the engine in every mode. The Android app links `moqui-ml` and with it the script engine,
    which its Rust core does not have today.

#### 2.1.3 Model scripts

- **What one is.** A file whose value is an object of functions, as a script module is written
  ([JS-Service-Scripts, Script modules](../../docs/dev/JS-Service-Scripts.md#script-modules)), in a component's `ml/`
  directory (`component://framework/ml/whisper.js`) or, for a model an admin added by hand, in the model's own
  directory (§2.3, D13).
- **It does not have a module's lifetime.** A script module's value is dropped at the end of the run that loaded it.
  A model session keeps its script's objects (the model, its caches, a stream's state) for as long as the session
  lives, in a runtime of its own (§2.1.4).
- **A catalog model's script is component code.** It is reviewed and versioned in git, and a download never brings
  one: weights are data (Hugging Face's `trust_remote_code` is the case this rules out).
- **The contract by mode.** Every model has `load(weights, conf) -> model`, the files found by the catalog's names and
  its settings. `load` runs once per session over weights the process already holds, so it must be cheap. Then:

  | Mode | Functions |
  | --- | --- |
  | `embed` | `embed(model, texts, {kind}) -> [Float32Array]`, `kind` `query` or `document` |
  | `classify` | `classify(model, text, {labels, schema}) -> {label, scores}`: one of the labels the caller gives, or a value of a typed schema (a yes or no, a choice, a number in a range), with a score for each; `labels(model)` for a model with fixed labels |
  | `stt` | `transcribe(model, pcm16k, {language, timestamps}) -> {language, segments: [{start, end, text, words}]}`; to stream, `open(model, opts)` giving `push(pcm) -> partial` and `finish() -> final` |
  | `tts` | `voices(model)`; `speak(model, text, {voice, rate}, onFrame)`, `onFrame(pcm24k, timings)` once per chunk |
  | `vad` | `open(model)` giving `push(pcm) -> [{speech, start, end}]` |
  | `chat` | `info(model) -> {context, template}`; `generate(model, messages, {max_tokens, temperature, stop, tools, grammar, cache}, onToken)` (§2.11) |

- **The script drives its loop, and the caller can stop it.** `speak` and `generate` loop in the script and call back
  once per chunk: a text to speech frame of about 80 ms, a token. A callback that returns `false` ends the loop, which
  is how barge-in cuts a sentence short. The session's interrupt (the engine's own) stops a script that does not
  return.
- **Chunks, not media frames.** The engine never calls a script per 20 ms media frame. It gathers the call's frames
  and calls `push` with about 100 ms at a time; a VAD script, where one is installed, steps its own windows inside that
  call (Silero's are 32 ms).
- **Shared libraries.** Families share code: `ml/lib/transformer.js` is a decoder-only transformer with settings
  (attention kind, norm, RoPE scaling, experts), and `ml/lib/codec/` holds the audio codecs. A new Llama-like model is
  a settings object, not a new script.
- **What a script can reach.** `ec.ml` and the logger only: no transaction, no entity or resource access, no network,
  and weight files only inside its model's directory. A model computes; it does not reach data.
- **When a script is too slow.** If M0b shows a script's calls cost too much in a hot path, the fix is a general
  native operation in `ec.ml` (a fused block), never a native model. Every model stays a script. A host call costs
  0.25 to 0.5 µs, so a decoder step of a few hundred calls spends about 0.1 ms crossing; the expected cost is in
  small tensors made and freed, not in the calls.
- **Tests without downloads.** A regression spec builds tiny random weights in the test, with the real names and
  small shapes, and runs the script. Shapes and wiring are checked in milliseconds. A real model's numbers are an
  opt-in test (§4).

#### 2.1.4 Sessions, threads and memory

- **A session** is one model in use by one caller: a leg's captions, an agent leg's voice, a gateway request, an
  embedding batch. It has a thread and a runtime of its own, because a runtime cannot move between threads.
- **Weights are shared; a session's state is not.** Weights load once per process, by file and hash. What `load`
  derives from them and is the same for every session (folded weight norm, mel filters) is kept natively by key. The
  key/value caches and stream state are the session's.
- **Two thread counts:**
  - `ml@max-concurrent`: session threads. Each mode has a bounded queue, and each call or user its share.
  - `ml@threads`: the compute threads, rayon's global pool, sized once at boot. The default leaves cores for requests
    and for calls' media threads, and the ML threads run at low priority so a transcription does not break a call's
    audio.
  - Inference never runs on the service pool or a media thread.
- **Memory the collector cannot see.** The script engine's collector is mark-sweep, and a tensor behind a script
  object counts as 0 bytes on its heap, so tensors alone never make it collect. Three things hold memory down:
  1. `scope(fn)` around every step of a contract's loop, and `dispose()` where a script knows;
  2. quickjs-oxide, the project's fork, gains an account of host data's size, so tensors add to the collector's
     pressure (D25); a script that forgets `scope` then does not grow without bound;
  3. a session's runtime is dropped when it ends, which frees whatever is left.

  `memory()` reports live tensors and bytes, and a regression test fails a script that grows per step.
- **Admission before a load.** A model's need (its weights at the dtype it will run in, plus its working memory at the
  configured context) is checked against free RAM, or free VRAM on a GPU, and against `ml@max-memory-mb`. A load that
  does not fit is refused with the numbers; it does not take the server down. A model loads at first use, is shared,
  and unloads after `ml@idle-unload-minutes`.
- **A failure stays in its session.** Each session runs under `catch_unwind`, with the script's deadline.
- **A process of its own, later** (D14). The FFmpeg helper is a separate process so that a crash ends a job
  and not the server ([Media §2.2](Media.md#22-the-media-helper-ffmpeg-in-moqui-gpl-helper)). The engine starts in
  process, which is the simple way and the only way on a phone. Its session interface is shaped as messages from the
  start (open, push, a chunk back, stop), and a model script needs nothing from the server, so `ml@isolation`
  `worker` can later run the engine in a child process of the same binary (`moqui ml-worker`) for a server with large
  models or a GPU driver to distrust.
- **Conf:**
  `<ml enabled models-location model-roots download threads max-concurrent max-memory-mb idle-unload-minutes engine device isolation/>`.
  `engine` is `candle` (the default) or `burn`; `device` is `cpu`, `cuda`, `metal`, `vulkan` (Burn only) or `auto`.

### 2.2 Local models are endpoints

D12. The built-in engine is one more protocol of the LLM facade, not a second way to choose a provider.

- **A protocol `local`** beside `chat-completions`, `responses`, `anthropic-messages` and `fake`. The framework's conf
  has one endpoint of it, with no URL and `local="true"`. A built-in model is a `model` on that endpoint, its `name`
  the installed model's id, and `<bind feature=…>` binds it as any other.
- **What that gives with no new mechanism:**
  - Voicemail, dictation and chat voice notes, which only know the `transcribe` binding, use a local model when it
    is bound. So do captions.
  - The `local` flag every notice already reads ("speech is transcribed on this organization's own server") is the
    endpoint's, and is right.
  - Quotas and the `LlmCall` log apply, with no price.
  - Semantic Find uses a local embedder through `embedder="llm"` and the `embed` binding, unchanged.
  - The gateway serves local models to clients with a key (§2.6).
  - **A cluster needs no new routing.** A node without models binds an ordinary endpoint to the gateway of the node
    that has them.
- **Features.** New: `speak` (text to speech) and `transcribe-live` (captions and the call worker; it falls back to
  `transcribe` when unbound). Live and batch speech to text want different models (§2.3), so they are two bindings.
  A text to speech model's voice is in its `api-config`.
- **What goes.** `calls/captions@provider`, `speech_local.rs` and `LocalTranscriber`: captions use `transcribe-live`.
  Nothing is migrated (no release yet).
- **Where the code changes** (read 2026-12-05):
  - `ProtocolId` and the `Protocol` trait in `moqui-llm` (`conf.rs`, `provider/`): a `provider/local.rs` that opens
    in process, as `fake.rs` does.
  - `registry.rs`: the no-URL check exempts only `fake`.
  - `speech::transcribe_with` and `embed::post` build HTTP calls of their own: each gets a local branch.
    `embed::has_embeddings` and the gateway's `Kind::accepts` list the protocols they take.
  - The XSD's protocol list and the drop-downs of `ModelList.xml` and `EndpointDetail.xml`.
  - `get#SpeechProvider` takes the feature, so captions ask about `transcribe-live`.
- **The crates.** `moqui-llm` calls `moqui-ml` behind the `ml` feature; M5a places the seam by
  [Crate-Split](Crate-Split.md)'s rules. Without `ml`, a model on the local endpoint answers `notBuiltIn`.

### 2.3 Models: the defaults and how they arrive

**The first defaults: Qwen3** (D30 to D33, the user's of 2026-12-06). Each is published as safetensors under Apache-2.0,
not gated, and fetched at a pinned revision:

| Role | Model | Revision | Script |
| --- | --- | --- | --- |
| Embeddings | `Qwen/Qwen3-Embedding-0.6B` | `97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3` | `ml/qwen3_embed.js` on `ml/lib/transformer.js` |
| Classification | `Qwen/Qwen3-Reranker-0.6B`: the probability of "yes" from its yes and no logits, one score per label | `e61197ed45024b0ed8a2d74b80b4d909f1255473` | `ml/qwen3_rerank.js` on `ml/lib/transformer.js` |
| Speech to text, batch and live | `Qwen/Qwen3-ASR-0.6B` | `5eb144179a02acc5e5ba31e748d22b0cf3e303b0` | `ml/qwen3_asr.js` |
| Text to speech | `Qwen/Qwen3-TTS-12Hz-0.6B-CustomVoice`: preset speakers, no cloning, with its 12 Hz speech tokenizer | `85e237c12c027371202489a0ec509ded67b5e4b5` | `ml/qwen3_tts.js` |

- Qwen3-ASR and Qwen3-TTS ship `vocab.json` and `merges.txt`, not a `tokenizer.json`, so the engine builds their BPE
  tokenizer from those two files.
- In PyTorch on the M1 Pro's CPU (f32, 2026-12-06), the reference took 3.2 s for 5.6 s of speech to text, and 21 s to
  speak 5.4 s of text (0.26x real time).
- The rest of this section after "Measured" is the research of 2026-12-05. It stays as the list of other candidates.

**Measured** (M0b, 2026-12-06): the engine and the four scripts as committed, release builds, on the M1 Pro (6
performance and 2 efficiency cores, 32 GB), one model per process, `crates/moqui-ml/tests/m0b.rs`. Four targets: the
CPU with candle's own kernels (what the Linux packages get), the CPU with `accelerate`, Metal at f32 and Metal at the
checkpoints' bf16. The compute pool at its default (6 threads); the load average of the other work on the machine was
2 to 4 throughout. Real-time factor (RTF) is compute time over audio time: under 1 keeps up.

| | CPU | CPU + Accelerate | Metal f32 | Metal bf16 |
| --- | --- | --- | --- | --- |
| **Embedding**, texts/s: short (5 tokens) one at a time / 16 a call | 10.0 / 36.8 | 7.4 / 13.6 | 35.4 / 159 | 37.0 / 145 |
| ... a 253-token document one at a time / 16 a call | 1.29 / 1.72 | 3.21 / 4.15 | 4.92 / 4.30 | 4.87 / 4.21 |
| **Reranker**: one (query, document) pair; 4 labels in one call | 365 ms; 1,060 ms | 180 ms; 472 ms | 74 ms; 247 ms | 78 ms; 256 ms |
| **ASR**: RTF on the 5.5 s clip / on 65 s | 0.264 / 0.209 | 0.205 / 0.160 | 0.115 / 0.095 | 0.090 / 0.076 |
| ... a decode step (one token) | 32 ms | 30 ms | 17 ms | 12 ms |
| ... a 5.5 s turn streamed in real time: partials mean / max; final after the turn's end | 802 / 994 ms; 1,322 ms | 577 / 707 ms; 725 ms | 314 / 399 ms; 319 ms | 267 / 350 ms; 285 ms |
| **TTS**: RTF, 3.2 s and 6.6 s of speech | 1.60, 1.61 | 1.50, 1.47 | 1.08, 1.08 | 0.91, 0.90 |
| ... first audio of a short sentence | 264 ms | 254 ms | 122 ms | 114 ms |
| ... per 80 ms frame: talker / code predictor / codec | 26 / 72 / 28 ms | 27 / 73 / 16 ms | 14 / 47 / 25 ms | 10 / 37 / 25 ms |
| **Load**, cold / warm (a second session sharing the weights) | 0.6–0.9 s / 0.14–0.18 s | the same | 0.6–0.9 s / 0.14–0.18 s | 0.47–0.71 s / 0.14–0.18 s |

- **Memory.** On the CPU the weights are f32, twice the files: resident after load, embedding and reranker 2.5 GB
  each, ASR 3.7 GB, TTS 4.4 GB (its codec is f32 in the file, 0.68 GB). A further session of a model adds 25 to 45 MB
  while the weights are shared. Metal bf16 holds the files' size (1.2, 1.2, 1.9 and 1.8 GB plus the codec); its peak
  footprints were 1.9, 2.9, 4.5 and 2.9 GB, Metal f32's 4.5, 7.7, 12.4 and 7.1 GB (candle keeps freed Metal buffers
  for reuse). The live tensors a script holds at its peak (`ec.ml.memory()`) are small beside the weights: 35 MB
  (embedding, 16 documents), 3 MB (reranker), 217 MB (ASR, the prefill of 5.5 s; 332 MB for a 35 s piece), 63 MB (TTS).
  Transcribing 65 s raised the resident size to 4.2–4.3 GB from 3.7 after load (4.7 GB at the peak), and it stayed
  there over five rounds.
- **Without `scope`, D25 holds memory down.** Qwen3-ASR's loop run five times with `ec.ml.scope` replaced by a plain
  call (so only the collector, pressed by the tensors' declared bytes, frees a step's tensors), against the script as
  written. On the 5.5 s clip: live tensor bytes after each call 4.2 MB every round (0.04 MB with `scope`), at most
  13 MB at a step's end, peak resident 4.32 GB against 4.32, 7.2 s against 7.8. On 65 s: 24 MB after each call, at
  most 73 MB, resident 4.17–4.23 GB over the rounds against 4.22–4.27 with `scope`, 69.3 s against 69.2. Nothing grew
  from round to round; `scope` still frees at once what the collector frees a little later.
- **Weights were shared only until the collector ran (fixed).** A session's weights were shared through the weight
  cache's weak reference, held by the script's state dict object. The scripts keep the modules and drop `sd`, so once
  the collector freed it the cache entry was dead while the tensors lived on in the first session, and the next
  session loaded a second copy: in the reranker's run a third session opened after a few calls took 0.56 s (a cold
  load) and raised the resident size from 2.6 to 5.6 GB, and the ASR run reached 8.4 GB the same way. Now a session's
  runtime holds every load its script made until it is dropped: the same reranker run (two sessions, three calls
  each, then a third session) opens the third in 0.19 s and stays at 2.65 GB (5.57 GB before the fix), and ASR's in
  0.15 s at 4.14 GB.
- **The 4-thread pool** (`ml@threads` 4 with `CANDLE_NUM_THREADS` and `RAYON_NUM_THREADS` 4, standing in for a 4-core
  server): ASR RTF 0.253 (CPU) and 0.193 (Accelerate), a turn's final in 1,339 and 655 ms; TTS RTF 1.44 and 1.38, first
  audio 238 and 212 ms. The same as 6 threads within a few percent: a decode step is bound by reading the weights
  from memory, not by the cores (below).
- **Where the time goes.** A decode step reads every weight once at batch 1, so at f32 it is bound by memory bandwidth:
  the talker's step reads its layers' 1.8 GB (26 ms, about 68 GB/s), the code predictor's 15 steps a frame 4.7 GB
  (72 ms), and an ASR step 1.8 GB of layers and the 0.6 GB output head (32 ms).
  Halving the bytes (bf16 or f16 weights on the CPU) or quartering them (8-bit) was the speed-up open on the CPU;
  Metal bf16 shows the effect of half the bytes on the same steps (talker 10 ms, predictor 37 ms). Since D35 the
  speech models load at q8_0 on the CPU (§6, point 2).

**The other candidates.** These come from the web research of 2026-12-05 (model cards, READMEs and leaderboards
read that day), corrected by the review of the same day. Licences are as published and are checked again in M0b. The
user's own listening decides (open point 2).

Each model is a model script (§2.1.3). The last column names the script and what it is ported from. Almost always that
is the model's own PyTorch reference, with any Rust port (candle-transformers, Kyutai's `moshi`) read beside it.

**Sizes are for candle.** The first pass took several sizes from files candle does not read (whisper.cpp's ggml,
ONNX int8). On candle a model is safetensors at full or half precision, or a GGUF with k-quants.

**Only what runs as published** (D15). A model is in the catalog only if its publisher's own files load and run on
the engine as they are. The project converts nothing and hosts nothing. That keeps the catalog small, and it rules
some models out: a quantized Whisper where only whisper.cpp's files exist, and Silero, published as TorchScript and
ONNX. M0b loads each default from its publisher's files and records its size and memory; one that does not load
leaves the catalog. Any other model is the installation's own to add, with its script (D13).

| Role | Model | Files for candle | Licence (code / weights) | Why | Script, ported from |
| --- | --- | --- | --- | --- | --- |
| Embeddings, default | **Qwen3-Embedding-0.6B** (candidate; BGE and Arctic Embed are the others) | safetensors, as published | Apache / Apache (to check) | An open licence, many languages, and the model [Semantic-Find](../../docs/ui/Semantic-Find.md) already names. It is a decoder-only transformer, so it runs on `ml/lib/transformer.js`. M0b compares it with a small BERT-class model for speed | `ml/qwen3_embed.js`, from its PyTorch |
| Text to speech, default | Kyutai **Pocket TTS** (100M), the repository without voice cloning | about 236 MB safetensors | MIT / CC-BY-4.0, not gated | No grapheme-to-phoneme step: it takes SentencePiece text tokens, so no espeak-ng. It streams, about 200 ms to first audio and 2.3–6x real time on 2–4 CPU cores. Six languages in Kyutai's README (English, French, German, Portuguese, Italian, Spanish). The cloning repository is the gated one and is not used (§7) | `ml/pocket_tts.js`, from Kyutai's PyTorch, with the community candle port beside it |
| Text to speech, small (phone) | Pocket TTS's small English variants (18M, 6.9M) | under 100 MB | as Pocket TTS | The same script as the default, with other settings | `ml/pocket_tts.js` |
| Text to speech, quality (a candidate, not in the first catalog) | **Qwen3-TTS**, 0.6B or 1.7B | 1.7B: about 3.8 GB bf16, so about twice that in memory on a CPU | Apache / Apache | Ten languages, text tokens. The 1.7B runs at about 0.2x real time on an M4 CPU, so it needs a GPU in a live call: files and prompts on CPU, calls on GPU. The 0.6B is the one to try on a CPU | `ml/qwen3_tts.js`, from Qwen's PyTorch, with the candle ports (`qwen_tts`, `any-tts`) beside it |
| Speech to text, batch default | OpenAI **Whisper large-v3-turbo** | 1.62 GB safetensors, as published. whisper.cpp's 574 and 874 MB files are its own format and do not load; a quantized one only if a publisher has a GGUF candle reads | MIT / MIT | 99 languages; candle-transformers has it, full and quantized (the spike's code, the reference for M0b's script). For recordings, voicemail and files, where it need not keep up | `ml/whisper.js`, from candle-transformers and OpenAI's PyTorch |
| Speech to text, live default | To pick in M0b: NVIDIA **Parakeet TDT 0.6B v3**, Kyutai **STT 1B**, or Whisper **small** | Parakeet: safetensors in NVIDIA's repository. Kyutai: about 1 GB | Parakeet CC-BY-4.0; Kyutai Apache code / CC-BY-4.0 weights; Whisper MIT | Whisper encodes a fixed 30 s window however short the chunk, so large-v3-turbo cannot meet §2.7's targets on a CPU. Parakeet: 25 European languages, word timestamps, about 1.3 WER points better than Whisper turbo and faster on a CPU, if the script (a FastConformer encoder and a TDT decoder) holds that. Kyutai: true streaming (0.5 s delay) with its own voice activity, English and French. Whisper small: every language, with the audio context shortened in the script, which M0b measures for speed and accuracy | `ml/parakeet.js`, from NeMo's PyTorch; `ml/kyutai_stt.js`, from Kyutai's Rust (`moshi`, on candle) and PyTorch; `ml/whisper.js` |
| Speech to text, small (phone) | Whisper **base** or **small**, quantized | safetensors, as published; quantized only where a publisher's GGUF loads (M0b) | MIT / MIT | The same script as the batch default | `ml/whisper.js` |
| Speech to text, quality (a candidate, not in the first catalog) | **Qwen3-ASR**, 0.6B or 1.7B | 0.6B: 1.88 GB at half precision | Apache | 30 languages, about 5.5 WER for the 1.7B | `ml/qwen3_asr.js`, from Qwen's PyTorch, with the `qwen3-asr` candle crate beside it |
| Voice activity | The **level gate** captions use today (−50 dBov, a 600 ms pause), native, no model | none | ours | Silero VAD, the usual choice, is published only as TorchScript and ONNX, so it is not in the catalog (D15). M0b says whether the gate is enough for turn ends and barge-in. The `vad` contract stays for a model an admin adds; Kyutai STT brings its own | none |
| Classification | To pick in M0b: an open typed decision model (Together AI's **Tev1-0.8B-experimental** and **Qwen3-1.7B-Jev** are the ones found on 2026-12-05), and a DeBERTa-class encoder for fixed labels | as published, where they load (D15) | to check; open licences only | Predefined outputs with scores, far cheaper than a chat model for the `classify` feature (§2.5). Jev itself is not public | a decision head on `ml/lib/transformer.js`; `ml/deberta_classify.js`, from candle-transformers and its PyTorch |
| Chat, small | To pick in M0b: an Apache or MIT model of 1B to 4B (Qwen3, Phi-4-mini, Granite and SmolLM3 are candidates) | a GGUF as published | Apache or MIT | Title, classify, summarize and offline use (§2.11) | a settings object on `ml/lib/transformer.js` |

**Not first in line:** Kokoro-82M (espeak-ng outside English), Nemotron 3.5 streaming, Moonshine, Phonon 31M and
Granite Speech. Each is published for another runtime (ONNX mostly). Any of them can be a model an
installation adds, or join the catalog if its publisher has files candle reads and M0b finds it worth keeping.

**Not defaults, and why** (the same research):

- **Piper** is now `piper1-gpl`, GPL-3.0 with espeak-ng inside.
- **Kitten TTS 2:** the licence of its small models' weights is disputed (issue #203, open), and the 1.7B model is under
  a community licence.
- **Non-commercial or restricted weights:** Supertonic (OpenRAIL-M), OmniVoice, F5-TTS, Spark-TTS, XTTS-v2, IndexTTS,
  Fish S2, VibeVoice ("research only") and Phonon 40M. **EmbeddingGemma** is the same case: Google's Gemma terms, a
  gated download and a prohibited-use policy. It stays usable on an endpoint an admin sets up; it is not a default.
- **Retired:** Chatterbox, since August 2026.
- **Wrapper crates that link espeak-ng or a port of it:** `kokoroxide`, `kokoro-micro`, `kokoro-tiny`, `kittentts`, and
  sherpa-onnx before 2.0.
- **Speaker attribution in calls:** each leg is its own track, so calls need no diarization model; a single-microphone
  room is open point 3.

**How catalog models arrive** (D6):

- **Never in the binary or a repository.** A catalog file in a component's `ml/` (the framework's first; found in
  each component as `skill/` is) lists each model:
  - its mode, its script and the script's settings;
  - its files and their URLs (Hugging Face at a pinned revision) with sha256 and size;
  - its licences and the attribution its licence asks for;
  - its languages and voices, and for an embedder its dimensions and prefixes.
- **Only safetensors and GGUF.** A pickle (`.pth`, `.bin`) is code and is never loaded.
- **From the publisher only** (D15). Every file in the catalog is its publisher's own, at a pinned revision. There is
  no project mirror and no conversion step.
- **Kept** in `ml@models-location`, `models/` in the runtime by default; the desktop and the phone use their app
  data directory. In a cluster each node has its own, and System shows each node's.
- **Fetched:**
  - `ml@download` is `ask` (the default: an admin presses Download in System), `auto` (at first use), or `never`
    (air-gapped: copy the files in);
  - `moqui models list|fetch|verify|remove` does the same from the command line, and a container image can fetch in a
    build stage;
  - a download checks the free disk space first and resumes where it stopped;
  - a file whose hash does not match is removed and refused.
- **Notices.** The installed models and their attributions show in System and in the app's notices (a CC-BY-4.0 model
  must be credited where it is used). Kyutai's request not to use its voices to impersonate or deceive is shown with
  its model.

**A model added by hand** (D13, the user's):

- **What the admin gives.** In System (§2.4): a directory or a file, a mode, and the script that runs it.
  - The directory is under `ml@models-location` or one of `ml@model-roots`, so the screen cannot be used to read
    elsewhere on the disk.
  - The script is one of the components' model scripts, or a `.js` file in the model's own directory.
- **A script from the model's directory is confirmed.** The screen shows the file and its sha256, and the admin, who
  needs the System permission for it, confirms once. The model is pinned to that hash. A changed file does not run
  until it is confirmed again.
- **What a download can never do.** The catalog fetches only the weight files it lists. No script arrives through
  `ml@download`, and `auto` never runs one.
- **Why a confirmed script is tolerable.** It runs under §2.1.3's rules: `ec.ml` and the logger, weight files only in
  its own directory, a heap cap, a deadline, the memory admission, and no way to the database, the network or a
  resource.
- **Kept** as a row (proposed `LlmLocalModel`: location, mode, script location and hash, who confirmed and when,
  settings, device, dtype) beside its `LlmModel` on the local endpoint.

### 2.4 Built-in models in System

D16. System › LLM and Agents › Models is where endpoint models are set up today. Built-in models go in the same place:
a "Built-in" page beside the endpoint list, so the choice between a model in this server and a model on an endpoint
is made in one screen.

- **Hardware**, at the top:
  - the CPU's model, physical and logical cores, and SIMD features (AVX2, AVX-512, NEON);
  - total and available memory;
  - each GPU by name with total and free memory, and whether this build uses it: a CUDA card on a CUDA build, Metal on
    macOS (its memory is the system's); a GPU Burn's backends can use is named in the hints, not marked used;
  - what this binary was built with (`cpu`, `metal`, `cuda`, `accelerate`, and Burn's `burn`, `burn-cuda`,
    `burn-vulkan`, `burn-metal`);
  - for an NVIDIA card on a build without CUDA, a line saying a CUDA build would use it (or, in a `burn-cuda` or
    `burn-vulkan` build, that the burn engine can); for an AMD or Intel GPU, that only Burn's Vulkan uses it, in a
    `burn-vulkan` build (a discrete one by `auto`, an integrated one by `ml@device vulkan`).
- **Installed.** Each model's mode, size, quantization, device, whether it is loaded, the memory it holds, the features
  bound to it, and Load, Unload and Remove.
- **Catalog.** Each model with its licence and attribution, shown before Download; progress while it fetches.
- **A fit mark** on every model, installed or not: fits, tight or too large, from §2.1.4's admission check against
  this machine.
- **Add from disk**: §2.3's model added by hand, with the confirmation of a script from its directory.
- **Settings per model**: context length, device, dtype, idle unload.
- **Try it.** A prompt for a chat model, a recording for speech to text, a sentence for text to speech, a text for an
  embedder. It answers with tokens per second or the real-time factor, kept per model and device so the list shows
  what each model does here.
- **Bind.** A model is bound to a feature from here; it writes the same `LlmFeatureBinding` the Models page edits.

**Detection** (built in M5a, `crates/moqui-ml/src/hardware/`). `moqui-core`'s `context/resources.rs` still reads
memory and cores on Linux only; moqui-ml's report adds the CPU's model and SIMD features (`std::arch`'s run-time
detection), memory on macOS (`sysctl`, `vm_stat`) and on Linux held to a cgroup v2 limit, and the GPUs: the Metal
device in a metal build, Apple's GPU otherwise on Apple silicon, NVIDIA cards by `nvidia-smi` when it is on the `PATH`,
and the DRM cards of `/sys/class/drm` on Linux (amdgpu's VRAM). No `sysinfo`; Windows gives only the logical cores and
SIMD features (no CPU model, physical cores, memory or GPUs). `moqui models hardware` prints the same, and
`ec.ml.devices()` gives a script the session engine's devices as `{name, kind, default, accelerate, compiles}`
(`vulkan` among them on Burn).

### 2.5 Embeddings and classification

The first model through the engine (M5a). An embedder has no decoding loop and no audio, so it proves the whole chain
(catalog, download, script, session, endpoint, binding) with the least script, and it removes the one external ML
service a default install is told to run.

- **The binding.** `<bind feature="embed" model="…"/>` to a model on the local endpoint. Semantic Find is unchanged:
  `search-facade/semantic@embedder` stays `llm`.
- **Prefixes and dimensions.** The catalog entry carries the model's query and document prefixes and its dimensions,
  and System offers them when the model is bound. They stay settings of `semantic`, as today.
- **Batches.** The embedder already sends 64 texts a request; `embed(model, texts)` takes them as one batch.
- **Changing the model** re-indexes, as it does today: the store pins the model's name and refuses another.
- **The guide.** [Semantic-Find](../../docs/ui/Semantic-Find.md) shows the built-in model first and the external
  `llama-server` as the other way. Its example uses 768 dimensions while the setting defaults to 1024; the rewrite
  makes the two agree.

**Classification** (D29) comes with it in M5a, since a classifier is the same backbone with a small head in place of
the pooling.

- **What it is.** A model that answers a question about a text with one of a set of predefined outputs, and a score
  for each: a label, a yes or no, a choice. It is not a chat model asked to name a label.
- **Two kinds of model:**
  - an encoder with a classification head, trained for fixed labels (DeBERTa-class models for prompt injection,
    language, toxicity; candle's own DeBERTa-v2 code is the reference);
  - a typed decision model: a language-model backbone with a decision head, which takes any question and the outputs
    allowed. Jev (TypeSafe, 2026) made the kind known, but its weights and architecture are not public, so it is not
    a candidate. The open models that follow it are (§2.3).
- **Open source only.** A catalog classifier has an open licence and files that load as published (D15).
- **The binding.** The facade's `classify` feature, which goes to a chat model with a prompt today, may be bound to a
  `classify` model on the local endpoint. The facade passes the caller's labels to the contract and answers in the
  shape it answers today, so callers do not change. Bound to a chat model it works as it does now.
- **Uses.** The `classify` feature wherever it is called, and a component's own features (spam, routing, a
  yes-or-no check before a costly call): a small classifier answers in milliseconds where a chat model takes a turn.
- **Token classification** (names, PII) has the same machinery with a label per token; it is added when a use needs
  it.

### 2.6 Speech on the server

- **The framework's own callers** reach speech through the bindings (§2.2): `transcribe`, `transcribe-live` and
  `speak`. Captions, voicemail, dictation and voice notes do not change beyond that.
- **A `speak` binding** for text to speech: an endpoint model (`POST /v1/audio/speech`) or a local one. Output is
  24 kHz PCM with word or phoneme timings where the model has them.
- **Services.** `org.moqui.call.SpeechServices` has `transcribe#Audio` and `get#SpeechProvider`; it gains `speak#Text`
  (text, voice, format: Ogg Opus, WAV or PCM). A screen gets spoken audio from a transition that streams it.
- **The gateway** (`/llm/v1`) gains `/audio/transcriptions` and `/audio/speech`, for endpoint and local models alike.
  A desktop in client mode, an agent, another node or another server can then use this server's speech with its
  account's key and quotas.
- **Prompts from text.** A voicemail or IVR prompt, a queue message and a recording notice may be text: it is spoken by
  `speak#Text` into the WAV the phone engine plays, cached by text, voice and model, and made again when the model
  changes.
- **Not bound, or not downloaded.** A feature with no binding answers `notConfigured`, as today. A local model that is
  bound but not yet fetched answers that, and a readiness check under "Needs attention" on the System home names it.
- **A fake engine for tests.** A model on the local endpoint can be a fake (fixed text for audio, a tone for text), so
  captions, the worker's events, barge-in, transcripts and the gateway routes are tested with no model.

### 2.7 The built-in speech worker

- **The bridge in process.** `calls/agent@url` `local:` runs the agent bridge's worker in the media node's process
  instead of over `ws://`, with the same messages and events as [Call-Agent](../../docs/interfaces/Call-Agent.md), so the
  apps' agent services do not change. An external `ws://` worker stays supported.
- **The transport is abstracted first.** `agent.rs` holds a WebSocket and accepts only `ws://`. M6 puts the worker's
  messages behind a transport with two forms, the socket and a pair of channels.
- **Per agent leg:**
  - the room's 16 kHz audio (less the agent) goes through voice activity, then turns, then speech to text
    (`transcribe-live`), and comes out as `turn.final`;
  - `say { id, text, opts }` is spoken sentence by sentence as 24 kHz frames, with `say.first_audio` and `say.done`;
  - `say.visemes` come from the model's phoneme timings, else from the audio's energy;
  - speech starting while the agent talks is barge-in: `clear` and `barge`. The worker's `clear` is what stops
    playback on the server, so the built-in worker must send it.
- **A worker that only speaks.** A session option `hear` is `turns` (the default, above) or `barge`: voice activity
  for barge-in only, no speech to text. Assist in calls uses `barge` (§2.8).
- **Targets to measure in M0b**, with the live model, not the batch one:
  - first audio within 500 ms of `say` for a short sentence on a 4-core server CPU;
  - `turn.final` within 1 s of the end of a 5 s turn;
  - at least 4 agent legs on that CPU.
- **Measured** (M0b, 2026-12-06, Qwen3-ASR-0.6B and Qwen3-TTS-0.6B on the M1 Pro; a 4-core server stood in for by a
  compute pool of 4 threads; §2.3 has the setup). A leg in the concurrency runs is an ASR stream of a 5.5 s turn fed
  in real time, 100 ms a push, and a TTS session speaking two sentences at the same time, all legs in one process.

  | Target | CPU (Linux packages) | CPU, 4 threads | CPU + Accelerate | Metal bf16 |
  | --- | --- | --- | --- | --- |
  | First audio ≤ 500 ms (short sentence, alone) | 264 ms, met | 238 ms, met | 254 ms (212 at 4 threads), met | 114 ms, met |
  | ... and the speech keeps up (TTS RTF < 1) | 1.60, no | 1.44, no | 1.50, no | 0.91, yes |
  | `turn.final` ≤ 1 s after a 5.5 s turn (alone) | 1,322 ms, no | 1,339 ms, no | 725 ms (655 at 4 threads), met | 285 ms, met |
  | One leg (ASR and TTS at once): TTS RTF; `turn.final` | 2.0–2.3; 1.3–2.3 s | 1.9–2.3; 1.4 s | 1.7–1.9; 1.2 s | 1.1–1.2; 0.32–0.34 s |
  | Two legs | 2.6–4.8; 3.0–3.7 s | 2.8–4.9; 4.2 s | 2.5–3.5; 2.4–2.6 s | 1.9–2.5; 0.58–0.83 s |
  | Four legs | 4.5–30; 36–40 s | 4.9–28; 23–42 s | 3.7–20; 9–38 s | 3.1–5.9; 1.6–1.8 s |
  | Legs in real time | none | none | none | about one (TTS at 1.1x) |

  - First audio is met everywhere: `first_push_frames` 1 sends the first frame after the prefill and one frame.
    But on a CPU the speech then falls behind (a frame takes 120–130 ms of compute for 80 ms of audio), so a `say`
    stalls after its first audio unless the worker buffers most of the sentence first.
  - The turn's final is met with Accelerate and on Metal, not with candle's own CPU kernels (the stream transcribes the
    whole turn again at `finish`: an encoder pass and a prefill of all of it, then the last tokens).
  - The CPU sustains no agent leg in real time: TTS alone needs 1.4–1.6x its audio's time. The estimate from the RTFs
    agrees with the runs: a leg costs about 1.5 (TTS) + 0.3 to 0.8 (the stream's partials) of the machine. Even with
    TTS at Metal bf16's 0.9 (half the bytes read), the CPU would hold about one leg.
  - On a 4-core x86 server, whose memory bandwidth is usually lower than the M1 Pro's, expect the CPU columns or worse.
    The 0.6B models do not meet §2.7 on a CPU; they do for one leg on an Apple GPU.
  - **Closing M6 (2026-12-09, D38).**
    - **The lead.** The worker holds a sentence's start until `ahead + held ≥ length × (rtf − 1) / rtf`, capped at the
      session's bound of audio ahead (10 s). Here `length` is the say's remaining text at the session's measured
      seconds per character (0.07 at first), and `rtf` the speech's measured compute time per second of audio: the
      session's so far, else the sentence's first pushes.
    - **What it does.** Slower than real time, a say plays without a gap after a later first audio: its first sentence
      waits, the later ones follow on. A say whose lead passes the cap may still pause between sentences. Faster than
      real time, nothing is held but the session's first measure (one push). A barge or a clear drops what is held
      (`rtc/worker/speaking.rs`, its tests in `rtc/worker/tests.rs`).
    - **Legs on candle's CUDA**, bf16, RTX 5070 Ti, M0b `legs` (each leg a 9.7 s turn streamed and a voice speaking;
      the model's numbers, not the worker's):

      | Legs | TTS RTF | `turn.final` | The model's first audio |
      | --- | --- | --- | --- |
      | 1 | 0.23–0.26 | 56 ms | 24–26 ms |
      | 2 | 0.56–0.63 | 86–110 ms | 77–100 ms |
      | 4 | 1.40–1.49 | 235–374 ms | 108–239 ms |

      Two legs keep up on that GPU. Four do not; through the worker they would play after a lead (inferred from the
      worker's tests, not measured with four legs).
    - **On a CPU** with Qwen3-ASR at q8_0 (D35), the turn's final meets §2.7 (643 ms), and Qwen3-TTS at q8_0 keeps up
      (RTF 0.79), so only the first measure is held; at f32 (RTF 1.7) the lead makes a say play whole after about 40% of it.

### 2.8 Assist in calls

This takes over [Assist-Presenter](Assist-Presenter.md) AP7 (its §2.13 and its D14) and widens it: Assist as
a voice in a call, with or without the presenter's stage.

- **Hearing** goes through the captions' path, which cuts each speaker's audio and names the leg, so a request is
  attributed (Assist-Presenter's D14). A caption from a director that starts with the name of that director's own
  assistant is a request; others are ignored.
  - The name is the director's own name for Assist (`ASSIST_NAME`, "Pip, …"), else "Assist"; once a director has a
    name only it wakes their assistant, so each director's assistant answers to its own name in a call with several
    ([Assist, The assistant's name](../../docs/ai/Assist.md#the-assistants-name)).
  - `moqui_llm::name::addressed(caption, name)` decides it and gives the request after the name, taking speech to
    text's spellings of the name; `name::wake_name(user_id)` is the name. Built with its tests ahead of M7.
  - With the presenter, the directors are the presenter's.
  - Without it, they are the host and the members the host switches on in the call's people list; a guest never
    (D39).
  - Captions cut a chunk at five seconds even mid-sentence, so a request is the director's chunks joined until the
    pause that ends it.
- **Speaking** goes through a `CltAgent` leg with `say` on the built-in worker, with `hear` `barge`: the worker does
  not transcribe the mix the captions already transcribe per leg. Answers are streamed from the model sentence by
  sentence into `say`, and are also posted as text in the call's chat.
- **Assist's own voice is not transcribed.** The agent's leg is a leg like any other, so captions would run speech to
  text on words the server already has. Captions skip a `CltAgent` leg; its caption and transcript lines are the `say`
  text, timed by the played clock.
- **Who it acts as.** The director's own Assist: their permissions, their quota, the Constitution and their tools'
  approvals. A request that needs an approval asks the director on their screen, never by voice.
- **Notice.** Every leg is told that Assist is listening, with the captions' notice naming the provider; a phone leg
  hears Assist's own prompt (`calls/assist@prompt-audio`, else `@prompt-text` spoken, after three rising tones), at
  each Assist start and when it joins while Assist listens.
- **Refused** in an end-to-end encrypted call (the server cannot hear it), as captions and agent legs are.

### 2.9 Transcripts of calls in Knowledge or Files

- **Kept live.** A host turns on "Keep a transcript" in a call, or a room or call link turns it on by default. It runs
  captions with `store`. Every leg gets a notice that a transcript is kept and who keeps it. The notice and consent
  follow the recording's (D7), which captions do not have today: a new `calls/transcript@ack-required`,
  acknowledging and withdrawing, a phone's tone and its key 1.
- **Made from a recording.** "Transcribe" on a recording runs speech to text on each leg's own track, which gives the
  speaker without diarization, and merges the turns by time. It is not live, so it uses the batch model
  (`transcribe`). It needs no media helper: the tracks are Ogg Opus.
- **Made from a file.** "Transcribe" on an audio or video file in Files does the same for one track. WAV and Ogg Opus
  are read in process; any other format goes through the media helper
  ([Media §2.5](Media.md#25-general-business-media), built), as phone audio's uploads do; without a helper only WAV
  and Ogg Opus are taken.
- **The document:**
  - the call, room, date and duration, and the people;
  - turns as `hh:mm:ss Name: text`;
  - optionally a summary, decisions and action items by Assist (the `summarize` binding; when that model is not local,
    the host is told before it runs).
- **Saved** where the host picks:
  - a page in a Knowledge space (`update#WikiPage`), by default the host's private notes space
    (`ensure#UserNotesSpace`);
  - or a Markdown file in their Files (`save#Text` into `Calls/<date> <room>.md` of their personal drive by default).
  - Private to the host by default (D8). Sharing it is the host's choice, through the space's or the file's own sharing.
  - It is indexed for search as any page or file is.
- **Retention** (D20). Rows from live captions expire by `calls/captions@retention-days`, as stored captions do
  today. Rows made from a recording go with the recording when it is deleted. A saved document is the host's
  thereafter; deleting the recording does not delete it, and the dialog says so.
- **Refused** in an end-to-end encrypted call, as captions are.

### 2.10 Desktop and mobile

**Mac, 2026-12-19** (M1 Pro, 32 GB, macOS 27.2.1, release profile). The client's M9 test with the real 0.6B
models transcribed the 9.7 s Fogg recording in 2.83 s cold and 1.21 s warm. Read-aloud took 8.49 s for 6.8 s
of audio cold, 9.51 s for 8.1 s warm (first audio 2.98 s and 390 ms). It passed but ran slower than playback
even after compilation finished. Separately the Metal helper transcribed its own spoken sentence correctly.
The installed client's microphone and speaker controls on a clean Mac remain to be tried.

- **Desktop with its own node:** everything above runs in process.
- **Desktop as a client:** the binary already has the script engine, so it links `moqui-ml` and runs models on the
  device with no node started.
- **The Android app:** `moqui-ml` in the app's Rust core, which brings the script engine with it. M9 measures the APK
  for arm64-v8a and x86_64 (D33), judged before it ships (D40). It uses the small models, on the CPU, while the app is in front.
- **Model scripts in the apps.** The framework's model scripts are staged into the app with the shell's files
  (versioned with the app; only the weights are downloaded), and the Rust core reads them from the app's assets.
- **Host commands** (Tauri commands in `moqui-client-tauri`, for the shell's page only, as the others are):
  - `speech_transcribe`: dictation in Assist's drawer and the chat composer, on the device;
  - `speech_speak`: reading Assist's answers and messages aloud, also for accessibility;
  - `speech_models`: list, download and remove. A download is asked for, and on the phone the user chooses whether
    only unmetered networks may be used, as for map packages.
- **Local continuous listening** (planned, after M9): while the app runs on the user's own device, a switch the user
  turns on listens continuously on the device and wakes Assist by the user's name for it.
  - Voice activity on the device makes turns, as the worker's do (§2.7); each turn is transcribed on the device and
    passed to `name::addressed` with the user's name (`name::wake_name`), and only a turn addressed to it, with its
    request, leaves the device as a drawer turn. The name alone opens the drawer listening for the next turn.
  - Nothing heard is kept or sent otherwise. While it is on, the shell shows that it is listening, and the switch is
    in Assist's settings, off by default.
  - Desktop and Android, with the device's speech model (the order below, the device's first).
- **The shell's `moqui.speech`** has the same calls, and the drawer picks in order:
  1. the device's model;
  2. the server's speech (through the gateway);
  3. the browser's or the platform's speech API, only where the conf allows it (`llm-facade/assist@browser-dictation`,
     off by default: the audio may go to the vendor).
- iOS comes with the iOS app (§7).

### 2.11 Chat models

A chat model on the engine is a `model` on the local endpoint, bound to a feature like any other (§2.2). What is
realistic is for M11's measurements to say (D33 moved them there from M0b), and until they have, the plan claims
little: small models in full (D41), large ones as far as the measurements justify (D26).

- **What is expected.**
  - Small models (1B to 4B) for Assist's cheap features (`title`, `classify`, `summarize`) and for offline use on the
    desktop and the phone.
  - Most of Assist wants a model of the 30B class. On candle that is practical only on a GPU that holds it, and
    candle is expected to be slower than llama.cpp or vLLM on the same hardware. The external endpoint stays the way
    for Assist's main model until M11's numbers say otherwise.
- **What M11 measures.** The same GGUF on candle and on llama.cpp, on a CPU and on a GPU (CUDA, and Metal on the
  Mac), at about 1B, 4B and 8B (D41; 30B was the first pass's): tokens per second, time to first token, memory.
  **Measured 2026-12-09** on the Ryzen 9 9900X (12 threads) and the RTX 5070 Ti, Qwen's own Qwen3 GGUFs, a 512-token
  prompt and 128 decoded tokens: candle through `ml/chat.js` (`crates/moqui-ml/tests/chat.rs`
  `timings_of_the_real_ggufs`, one model a process) against llama.cpp's `llama-bench` (279ba5e, built locally with
  CUDA for sm_120, its CPU run with the GPU hidden). Tokens a second, candle / llama.cpp:

  | Model | CPU decode | CPU prefill | CUDA decode | CUDA prefill |
  | --- | --- | --- | --- | --- |
  | Qwen3-1.7B Q8_0 | 26.1 / 35.4 (74%) | 432 / 593 | 231 / 352 (66%) | 13,842 / 31,661 |
  | Qwen3-4B Q4_K_M | 16.5 / 25.4 (65%) | 227 / 385 | 173 / 239 (72%) | 6,046 / 13,202 |
  | Qwen3-4B Q8_0 | 12.7 / 15.3 (83%) | 197 / 235 | 130 / 166 (78%) | 6,188 / 14,427 |
  | Qwen3-8B Q4_K_M | 9.7 / 13.7 (71%) | 172 / 217 | 121 / 152 (80%) | 4,496 / 7,672 |
  | Qwen3-8B Q8_0 | 7.2 / 8.3 (87%) | 144 / 117 | 82 / 96 (85%) | 4,614 / 8,535 |

  - Decoding, candle runs at 65 to 87% of llama.cpp's speed, nearer it the larger the model; prefill about the same on
    the CPU (59 to 123%) and about half on CUDA (43 to 59%). Time to the first token of a 500-token prompt: 1.2 s
    (1.7B) to 3.7 s (8B Q8_0) on the CPU, 41 to 124 ms on CUDA.
  - Memory, resident after the run: 1.7B 3.8 GB on the CPU (the file and an f32 key/value cache for the default 8192
    context), 4B 5.7 and 8.6 GB, 8B 10.7 and 16.4 GB; on CUDA the process holds about 0.7 GB of host memory.
  - **Why the CPU holds about twice the file (found 2026-12-09, heaptrack on 8B Q4_K_M).** The load holds the file's
    size (5.0 GB for Q4_K_M, 8.6 for Q8_0). candle 0.11, on a CPU with AVX-512 VNNI (this Ryzen), repacks a Q4_K or
    Q8_0 linear weight into x86 tiles at its first multiply (`quantized::repack_x86`, from mistral.rs) and keeps the
    tiles in the `QTensor` beside its blocks: 5.7 GB over the 252 layer weights of 8B Q4_K_M. The rest is the f32
    key/value cache (1.1 GB at the test's 4,096 tokens). The tiles are what make decoding fast; candle has no switch
    that keeps only one form. The same holds for a quantizing load's q8_0 speech weights after their first use.
    Admission counts a GGUF by its file, so on such a CPU it undercounts (Future-Plans).
  - So the small models serve the cheap features well on either (a title in under a second on the CPU), an 8B is
    usable on the GPU (80+ tokens a second) and slow on the CPU (7 to 10); Assist's main model stays on an endpoint
    (D26) until a 30B class model is measured on a GPU that holds it.
  - Found by the CUDA run: candle's CUDA has no index kernels or casts for i32 ids, which the scripts give
    (`ec.ml.tensor` of an `Int32Array`); the facade now widens i32 and i16 ids to i64 through the host on candle's
    GPUs (`tensor::layout::candle_ids`, for `index_select`, `gather`, `embedding` and a quantized table's lookup).
- **What a chat model needs beyond `generate`:**
  - **Its tokenizer and template from the file.** A GGUF carries its vocabulary and a Jinja chat template; `ec.ml`
    reads both, so a published GGUF needs no other file. A safetensors model brings `tokenizer.json` and its template.
  - **Tool calls.** The local protocol decodes the model's tool-call text into the facade's own events, per template
    family, as the endpoint protocols decode theirs.
  - **Arguments that parse.** A grammar that holds the output to a tool's JSON schema, as a native mask on the logits.
  - **The cache between turns.** A conversation's key/value cache is kept in its session until idle, so each turn
    pays only for the new tokens.
  - **The context length** read from the file and reported to `LlmModel`, as an endpoint's reported context is.
- **Layers on devices.** candle puts a tensor on one device and has no partial offload of its own. A script can move a
  tensor (`x.to('cuda')`), but a load's weights are on the session's device, so a model split between the GPU and
  the CPU is not built (Future-Plans, Machine learning).
- **Adding one.** A Llama-like GGUF is added from disk in System with `ml/lib/transformer.js` and a settings object
  read from the file's metadata; no new script.
- **Through the gateway.** A chat model on the local endpoint answers `/chat/completions` and `/responses` with the
  caller's key, client and quotas ([Gateway, Chat on the built-in engine](../../docs/ai/Gateway.md#chat-on-the-built-in-engine)).

## 3. Phases

M0b first; M5 before M5a; M5a before M5b and M11; M5b before M6 to M9; after M6, M7, M8, M9 and M11 in that order
(D37). The order of the engine's users is embeddings and classification, then speech, then chat (D24). The ids are those of the first pass, with M5a and M11 added; M0a, M0c and
M1 to M4 are in [Media](Media.md#3-phases), and M10 in [Future-Plans](../Future-Plans.md#media). Each phase's commit has
its own regression tests (§4), and `./moq test-framework` runs once at the end of a batch.

| Phase | What | Done when |
| --- | --- | --- |
| M0b | **Done 2026-12-06**: the numbers are in §2.1.1 (the binary, the build, script overhead), §2.3 (Measured), §2.7 (the targets) and §6 (open points 1 and 2); `crates/moqui-ml/tests/m0b.rs` repeats them. Trimmed by D33: the Qwen3 defaults on the M1 Pro (CPU, Accelerate and Metal), the server binary's size, the build without candle-transformers and the script overhead. The Android APK goes to M9 and the llama.cpp table to M11. Measured on the engine as M5 to M5b build it (as first written: spikes, measured and written here. **The engine:** a prototype of `ec.ml` with enough of the API for Whisper, and `ml/whisper.js` on it, against the spike's Rust Whisper on the same audio: speed, peak memory with and without `scope` and the collector's account, the native calls per decoded token; typed arrays crossing with one copy; the binary's size for the server and the Android APK per ABI; the build without candle-transformers; Accelerate on macOS. **Speech:** the text to speech and speech to text candidates on candle, on a server CPU, a desktop and a mid-range Android phone (real-time factor, first audio, memory, a listening test); the live candidates against §2.7's targets, Whisper with a shortened audio context among them; the native calls per 80 ms frame of a first cut of Pocket TTS; a first cut of Parakeet; the level gate for turn ends and barge-in, against a VAD model added by hand; SentencePiece's `.model` read in Rust; the third-party candle ports read for quality and licence. **Embeddings:** the candidates for speed and for Semantic Find's results. **Classification:** which open typed decision models load as published, their licences, and their accuracy and speed on the `classify` feature against a small chat model. **Chat:** §2.11's table against llama.cpp. **Formats:** each default loaded from its publisher's files as they are, with its size and memory; one that does not load leaves the catalog.) | Numbers for each Qwen3 default in §2.1, §2.3 and §6, for the user's next steps |
| M5 | **Done 2026-12-06** (894216803, 27663a247, d1606fc72's sessions and engine, 3117bf3ba, a9891d799; on Burn too since ML-Burn-Engine B1 to B5). The engine (§2.1): `moqui-ml`, `ec.ml` with `docs/dev/JS-ML.md`, its typings and the typegen golden, typed arrays across the edge, the runtime for model scripts, sessions with their threads, memory account (with the fork's count of host data), admission and interrupts, the shared audio crate, the `ml` feature and the build profile | Each operation against values PyTorch computed (fixtures made once, outside the tests); a transformer script on tiny random weights, with no growth in memory per step; the size of the release binary recorded |
| M5a | **Done 2026-12-06** (d1606fc72's catalog, store and hardware detection, 870357fd6, e0685418c, db6ebc776, ab22c344f; Windows gives only logical cores and SIMD features, §2.4). Built-in models in System, and the first one (§2.2 to §2.5): the `local` protocol, the catalog, the model store and `moqui models`, hardware detection, the Built-in page with the catalog, a model added from disk and its confirmed script, the embedding script, the `classify` mode and its script, Semantic Find's guide | Semantic Find ranks with a built-in embedder and no other service; the `classify` feature answers from a built-in classifier; a model added from disk runs only after its script is confirmed, and not after the file changes; the fake engine serves the regression tests |
| M5b | **Done 2026-12-06** (15b83041d, 4937d57c2, 40838ba77, c004dc6cb, a2deb0520), with Qwen3-ASR for batch and live and Qwen3-TTS in place of Whisper, Pocket TTS and a separate live model (D32). Speech on the engine (§2.6), as first written: `ml/whisper.js`, `ml/pocket_tts.js`, the live model's script, `ml/lib/`, the `speak` and `transcribe-live` bindings, `speak#Text`, the gateway's audio routes, prompts from text; `calls/captions@provider` and the stub removed | Each script on tiny random weights in the regression suite; one opt-in test per real model; captions, voicemail, dictation and voice notes run on a local model through their bindings |
| M6 | **Done 2026-12-06, the targets met on Metal, not all on a CPU** (a CPU meets them since D35's q8_0, §2.7): the transport (`rtc/transport.rs`: the WebSocket and a channel pair), `calls/agent@url` `local:` with options (`local:?hear=barge`), the worker (`rtc/worker/`: a session, a hearing and a speaking thread per leg; turns by captions' level gate, now shared in `rtc/voice.rs`; streaming `transcribe-live`; sentence-by-sentence `speak`; visemes from energy; barge-in; `hear` `turns` or `barge`; each sentence and turn an `LlmCall` against the leg's principal, its quota checked; `calls/agent@local-legs`, 1 by default; a say paced to 10 s ahead of the play), its events in [Call-Agent](../../docs/interfaces/Call-Agent.md#the-built-in-worker), regression tests on the fake engine, and the acceptance test `rtc::agent::tests::acceptance_the_voice_agent_on_local_with_the_qwen3_models` (ignored; real Qwen3 models, a 5.5 s turn, a 70-character answer). Measured on the M1 Pro: first audio after `say` 283 ms on the CPU with Accelerate, 136 ms on Metal (met); `turn.final` 1,013 ms after the speech ended on the CPU (600 ms of it the gate's pause), 722 ms on Metal; the speech's RTF 1.56 on the CPU (19 stalls, 3.2 s waiting in 5.8 s of audio) and 0.98 on Metal (one 0.25 s stall). Closed 2026-12-09 (D38, §2.7): the worker's adaptive lead before a sentence plays on a slow device, and one, two and four legs measured on candle's CUDA (two keep up on an RTX 5070 Ti). The built-in speech worker (§2.7), with the transport abstracted and the `hear` option | An agent leg on `local:` answers `say` and `turn.final` in a call, meeting §2.7's targets in an acceptance spec |
| M7 | **Done 2026-12-09** (74fc80904, 98565cb61; merged 1f391b308). A host turns Assist on in a call (`start#CallAssist`): captions on, every leg's notice says Assist listens (phone legs hear the captions notice again), and its voice is a `CltAgent` leg with `hear` `barge`. Directors: the presenter's when there is one, else the host and the members a host switches on in the people list (`CallParticipant.assistDirector`, D39); never a guest or the agent. Captions join a leg's chunks until one ends at the pause (an end is sent after a 5 s cut once the speaker pauses, through empty or failed chunks, and by time); `hear#CallAssist` takes it as a request when it begins with the director's own assistant's name (the name alone: "Yes?", then the next words), only from an answered, non-agent leg, from an edge node only for its own legs (the residual risk accepted, D43). The run is the director's own Assist (their permissions, quota, Constitution; approvals on their screen), said sentence by sentence on the agent leg, one answer at a time per leg, and posted in the call's chat unless the room has external members (then only said, D42). Captions never transcribe an agent leg; each say is its caption when it plays. Assist goes off with its leg. Acceptance `rtc::agent::tests::acceptance_assist_in_a_call` (CPU, Qwen3 ASR and TTS): the request heard and answered, an aside ignored, first audio 419 ms after the say, no speech to text of Assist's words. Since (423834f8c): a phone leg's own Assist prompt; "Yes?" through the agent leg's speaking order (said when no answer is mid-sentence, else skipped); the name-alone window as `CallAssistNamed` rows on the database's clock; a call's hearing on one cluster member (`CallCaptions.assistNodeId`, others forward on the `call-assist` topic) | A director's spoken request to their assistant by its name runs and is answered aloud; a non-director's is ignored, and one to another name; Assist's own words are not sent to speech to text |
| M8 | **Done 2026-12-09** (71ba50032, cfb25c23b; merged c4e1ce389). Transcripts (§2.9). Kept live: a host's Keep a transcript, or the room's own `ChatRoom.keepCallTranscript`, through the captions; a caption goes into the transcript only while it is on and its leg was told, has not withdrawn and, under `calls/transcript@ack-required`, acknowledged (checked by the server, `CallTranscript.transcriptStartedDate` tags it; plain stored captions are never a transcript); the recording's notice and consent, a withdrawal following the person across their legs, a phone's tone and its 1 answering the notice it heard last. From a recording: a job (`media/drain.rs`, status and progress on the recording, one at a time), each leg's Ogg Opus track in stretches by `transcribe#Audio` `turns`, merged by time, the speaker by leg (D36). From a file: WAV and Ogg Opus in process, other formats through the media helper's `phone-wav` at 16 kHz, `notAvailable` without one, `calls/transcript@max-file-mb` (256) bounding what is read. The document (`hh:mm:ss Name: text`, a summary off by default, the host told when its model is not local), saved by the hosts to a Knowledge page or `Calls/<date> <room>.md` in Files, private (D8), also after the call from its history; retention as D20. Acceptance `CallTranscriptSaved` (Qwen3-TTS spoke both legs, Qwen3-ASR heard both turns word for word, saved to Files and Knowledge, the other person refused); the terminal call screen (`CallTui`) has the notice with Acknowledge and Withdraw and the hosts' Transcript menu (keep, stop, save; 423834f8c) | A transcript of a two-person call lands in the host's Files and in a Knowledge space, private |
| M9 | Desktop and Android (§2.10): the desktop first, then Android, whose APK size is recorded and judged before it ships (D40). **The desktop done 2026-12-09** (40931311a, c1562aa30; merged 6494b1d71): the client mode runs Qwen3-ASR and Qwen3-TTS on the device with no node (`moqui_client::speech`, moqui-client-tauri's `speech_transcribe`, `speech_speak`, `speech_models`, the scripts staged with the shell, the node's own models store, a download only on the user's consent); `moqui.speech` takes the device's model, then the server's gateway (when this account's key may use it), then the browser's only where `assist@browser-dictation` allows it; dictation in Chat and the Assist drawer, read-aloud of messages and Assist's answers. On the CPU at q8_0 (Ryzen 9 9900X): dictation RTF 0.16 warm, read-aloud RTF 0.78 warm with first audio 280 ms. **Android done 2026-12-09** (e291f742d, 0886b13c2, 6ebfca5fb, 839a6f745, 6631da9fb; merged b421d1be6), **on by default** (D44): the app's `speech` feature runs Qwen3-ASR and Qwen3-TTS on the phone's CPU, one model at a time within 60% of its memory, unloaded after 2 minutes idle and shut down in the background with its memory given back; downloads only with consent, optionally on unmetered networks only, resumed on failure; `./moq android --no-speech` leaves it out. The APK: arm64-v8a 50.3 → 70.9 MB (+6.2 MB compressed), x86_64 50.7 → 72.9 MB. A quantizing load now keeps linear weights only at q8_0, read lazily (on every CPU: ASR 4.3 → 1.2 GB after load, TTS 4.8 → 1.8 GB, and faster). On the 6 GB x86_64 emulator (no AVX2): dictation of 9.7 s in 16.5 s warm (2.4 GB), read-aloud RTF 5.7, first audio 2.9 s (2.2 GB). Open: a real arm64 phone's figures | Dictation and read-aloud work offline on both, with models downloaded as the user allowed |
| M11 | **Done 2026-12-09** (f0a618bff, f14e53be4, d504b0ce6, 2a543a64a, the merge 8ac673c33; merged 20ead8ab3). Chat models (§2.11), small ones in full (D41): a GGUF read by transformers' names with its settings from its metadata (`weights/hf.rs`; llama, qwen2 and qwen3; a Llama's Q and K unpermuted), `ml/chat.js` on `lib/transformer.js` (template, tokenizer and stops from the file), the `local` protocol's chat streaming the facade's events, tool calls per template family and only of tools offered, `ec.ml.Grammar` holding tool arguments and replies to a JSON schema, the cache between turns kept in place within the working memory (bytes, count, idle) with the engine's affinity, added tokens neutralized in untrusted text, the context reported, a GGUF added from disk, the catalog's Qwen3-1.7B Q8_0 and 4B Q4_K_M. Qwen3-1.7B on the CPU: the same top token as transformers at every position, a title in 0.9 s, a summary in 1.5 s through their bindings. Against llama.cpp: §2.11, What M11 measures. The gateway's `/chat/completions` and `/responses` serve a chat model on the local endpoint (b5c0996fe, a55979a35, 3195ab2ef; merged 62875b43d): the request read into the chat script's messages, tools and options and its events returned in the API's shape, reasoning as `reasoning_content`, a required call held by the grammar, context overflow 400 `context_length_exceeded`, the key/value cache per conversation (`prompt_cache_key`, else the conversation's start), refusals logged with their status and no usage, `/models` with `context_length`; Qwen3-1.7B answers through it | `title` and `summarize` run on a built-in model; a GGUF added from disk answers in Try it with its speed shown |

## 4. Tests

- **Regression.**
  - `ec.ml`: each operation against values PyTorch computed for the same inputs, kept as small fixtures made once
    outside the test run (PyTorch is not a test dependency).
  - Model scripts: each on tiny random weights with its real names and small shapes, built in the test; a check that
    live tensors do not grow per step.
  - The facade: the fake engine on the local endpoint for captions, the worker's events, barge-in, transcripts,
    embeddings and the gateway routes.
  - A model added by hand: refused outside the allowed roots; its script refused until confirmed and after a change.
  - No regression test downloads a model.
- **Opt-in** (`#[ignore = "..."]` or an opt-in `[[test]]`, run by `./moq accept-all`): each real model on a fixed
  input: text within a word error bound, spoken audio of the expected length, an embedding close to its reference,
  the expected label for a text.
- **Acceptance**, one per walk, added with its phase and run alone when added
  (`./moq accept <component> --spec Name`):
  - the voice agent on `local:`;
  - Assist in a call;
  - a transcript saved to Files and to Knowledge.
- **Security.** No request names a model URL. A model's path comes only from the admin's screen and is held to the
  allowed roots. A script beside weights runs only confirmed, by its hash. A model script reaches nothing but
  `ec.ml`. A proof only where an ASVS requirement fits.

## 5. Decisions

The numbers are those of the first pass, with D12 to D20, D24 to D26 and D29 added; D1, D2, D4, D5, D21 to D23, D27 and
D28 are in [Media](Media.md#5-decisions).

| # | Decision | Whose |
| --- | --- | --- |
| D3 | Local text to speech and speech to text in a permissive crate (`moqui-ml`) in the server, desktop and Android builds, for Assist in calls and transcripts; no espeak-ng or other GPL in the speech path | The user's, 2026-12-05 |
| D6 | A catalog's model weights are fetched with pinned revisions and hashes, never shipped in a binary or repository; `ask` by default | The user's, 2026-12-05 |
| D7 | A kept transcript has the recording's notice and consent | The user's, 2026-12-05 |
| D8 | A saved transcript is private to the host until they share it | The user's, 2026-12-05 |
| D9 | candle is the only inference runtime: no ONNX Runtime, burn or tract. **Revised 2026-12-08** ([ML-Burn-Engine](ML-Burn-Engine.md) BE1, BE5): candle the default engine, Burn's backends build options (`ml@engine burn`); still no ONNX Runtime or tract | The user's, 2026-12-05; revised 2026-12-08 |
| D10 | `moqui-ml` holds candle (and Burn as a build option, BE5) and the native operations; each model is a model script on `ec.ml`, an API with PyTorch's names and meaning, so a model changes without a new binary; a catalog model's script is component code, and no download brings a script | The user's, 2026-12-05 |
| D11 | `ec.ml` uses PyTorch's own names, snake_case included, not camelCase versions | The user's, 2026-12-05 |
| D12 | The built-in engine is a protocol `local` of the LLM facade: a built-in model is a model on that endpoint, bound to features as any other; `calls/captions@provider` and the stub go | The user's, 2026-12-05 |
| D13 | A model an admin adds by hand may bring its script in its own directory; the admin selects it and confirms it once, by its hash, and again when it changes | The user's, 2026-12-05 |
| D14 | The engine runs in process, with its session interface shaped as messages so it can later run in a child process (`ml@isolation`) | The user's, 2026-12-05 |
| D15 | The project ships the engine and a small number of model scripts, only for models that download and run as their publishers made them: no conversion and no mirror. Any other model, and the script it needs, is the installation's own to add | The user's, 2026-12-05 |
| D16 | The built-in engine is an alternative to an external ML environment for embeddings, classification, speech and chat, set up in the same System area as endpoint models: a model file or directory, its script, and the hardware found | The user's, 2026-12-05 |
| D17 | `ec.ml` is for model scripts in their own runtimes only, at first; services and screens reach a model through the bindings, which queue and share | The user's, 2026-12-05 |
| D18 | The `ml` feature is in Enterprise, Maximal and Debug, not in Lite | The user's, 2026-12-05 |
| D19 | A CUDA server is the operator's own build, documented; the packages CI builds are CPU only (Metal in macOS's, D34). Since BE5 so is every Burn backend (`burn`, `burn-vulkan`, `burn-cuda`, `burn-metal`), `burn-vulkan` the one recommended, for AMD and Intel GPUs | The user's, 2026-12-05; 2026-12-08 |
| D20 | Transcript rows from live captions expire by `calls/captions@retention-days`; rows made from a recording go with the recording; the saved document is the host's and outlives both | The user's, 2026-12-05 |
| D24 | After the engine, its users are built in the order embeddings, speech, chat | The user's, 2026-12-05 |
| D25 | quickjs-oxide gains an account of host data's size, so tensors count toward its collector | The user's, 2026-12-05 |
| D26 | Built-in chat is for small models now (title, classify, summarize, offline use); what the plan says of large ones follows M0b's comparison with llama.cpp | The user's, 2026-12-05 |
| D29 | Open source classification models run on the engine through a `classify` mode, which the facade's `classify` feature can bind to | The user's, 2026-12-05 |
| D30 | The Qwen3 family is the first default, the 0.6B variants first: Qwen3-Embedding, Qwen3-ASR and Qwen3-TTS; next steps follow their numbers | The user's, 2026-12-06 |
| D31 | Classification defaults to Qwen3-Reranker-0.6B, scoring each label by its yes/no logits | The user's, 2026-12-06 |
| D32 | Text to speech defaults to Qwen3-TTS-12Hz-0.6B-CustomVoice (preset speakers, no cloning); Qwen3-ASR-0.6B serves both `transcribe` and `transcribe-live` | The user's, 2026-12-06 |
| D33 | M0b is trimmed to the Qwen3 defaults on a Mac and the server binary; the Android APK goes to M9 and the llama.cpp comparison to M11 | The user's, 2026-12-06 |
| D34 | macOS builds always have Accelerate and Metal, and `ml@device` defaults to `auto` (Metal on a Mac, the CPU in the Linux packages); reduced precision on the CPU is left for later, M0b's numbers being the record | The user's, 2026-12-06 |
| D35 | Speech on a CPU (open point 2): text to speech is the bottleneck, so TTS and ASR are measured on candle's CPU with bf16 and f16 weights and with 8-bit weights quantized in memory at load (nothing converted or hosted, D15); what keeps the quality and gains speed is adopted, after the user's listening Measured 2026-12-09 (§6 point 2): half precision is slower on candle's CPU; q8_0 adopted for ASR (twice as fast, the same transcripts) and, after the user's listening, for TTS (real time on a CPU, less faithful) | The user's, 2026-12-09 |
| D36 | Diarization (open point 3) is later (§7): M7 and M8 attribute speech by leg | The user's, 2026-12-09 |
| D37 | After M6 the phases go M7, M8, M9, M11 (D24's order) | The user's, 2026-12-09 |
| D38 | M6's stall on a slow device: the worker measures its speech's speed per leg and holds just enough lead for a sentence to play without a stall (none when it keeps up), dropped on barge and `clear`; two and four legs measured on CUDA | The user's, 2026-12-09 |
| D39 | Assist in calls without a presenter: the host's assistant always, a member's when the host switches it on in the call's people list, a guest's never | The user's, 2026-12-09 |
| D40 | M9: the desktop first, then Android; the APK's size recorded and judged before Android's ships | The user's, 2026-12-09 |
| D41 | M11: small chat models in full (the chat mode, tool calls, the grammar, the cache between turns), measured at about 1B, 4B and 8B against llama.cpp; large models stay on endpoints unless the numbers say otherwise | The user's, 2026-12-09 |
| D42 | Assist in calls answers aloud whoever is on the call (guests, phone parties, link joiners): the director chose to ask in front of them; its chat post is left out where the room has external members | The user's, 2026-12-09 |
| D43 | An edge node's word on who spoke is trusted for Assist in calls only for an answered, non-agent leg it holds; the remaining risk (a compromised edge node running a director's Assist) is accepted and recorded | The user's, 2026-12-09 |
| D44 | Speech on the Android device ships on by default: about 20 MB more in every APK, the models downloaded only on the person's consent | The user's, 2026-12-09 |

## 6. Open points

1. **Scripts to keep.** The project keeps a small number of scripts up with their upstreams (D15). As first written:
   the embedder, Whisper, Pocket TTS and the live model, Qwen3-TTS and Qwen3-ASR joining only if M0b showed them worth
   keeping. **Since D30 to D32 the kept scripts are the four Qwen3 ones** (`ml/qwen3_embed.js`, `qwen3_rerank.js`,
   `qwen3_asr.js`, `qwen3_tts.js`, with `ml/lib/`); Whisper and Pocket TTS were never written. Two things to decide
   with M0b's numbers:
   - Is the script overhead in a hot path small enough with the fused blocks of §2.1.1?
   - Which further operations go native?

   M0b's answer (2026-12-06, §2.1.1): the overhead is small. On the CPU about 1% of an ASR decode step (103 calls,
   32 ms) and under 2% of a TTS frame (821 calls, about 125 ms) is spent outside `ec.ml`'s calls, 2 to 3 µs a call,
   and the embedder and reranker spend under 0.1% outside them (about 120 calls a forward, one fused layer a call).
   Turning the count off changed no timing beyond the runs' noise. No operation needs to go native for overhead; the
   time is in the native matrix multiplies at batch 1, bound by reading f32 weights. The candidates for native work
   are therefore kernels, not script: matrix multiplies on bf16, f16 or 8-bit weights for the CPU, and the code
   predictor's 15 small steps a frame (the largest share of a TTS frame), which a native loop would not speed up
   unless it also changes how the weights are read.
2. **The model defaults** (§2.3): Qwen3 first (D30 to D33). After M0b's numbers and the user's listening, the next
   steps: larger Qwen3 variants, a GPU for the live path, or the other candidates. **Decided 2026-12-09 (D35):** half
   precision and 8-bit weights on the CPU measured next, adopted where the quality holds. **Measured 2026-12-09**
   (candle's CPU on the Ryzen 9 9900X, M0b, the new reading of ML-Burn-Engine BE9):
   - Half precision is slower on candle's CPU, which has no fast kernels for it here: TTS at bf16 RTF 6.9 against
     1.72 at f32 (the code predictor 387 ms a frame against 80), an ASR step 279 ms at bf16 and 76 at f16 against 41.
   - 8 bits (`ec.ml.load`'s `quantize: 'q8_0'`: a linear weight quantized in memory at its first use, nothing
     converted or written, D15) halves what a step reads. ASR: a step 21 ms against 40, RTF 0.14 against 0.24, the
     turn's final 643 ms after its end against 1,402 (§2.7's 1 s met on a CPU), the transcripts unchanged; the first
     load 2.8 s against 1.2 (the quantizing), and the resident size 0.6 GB more after load (the dense weights then stayed
     for `get`; since M9 a quantizing load reads a linear weight from the file at its first use and holds it only at
     q8_0: ASR 4.3 → 1.2 GB after load, TTS 4.8 → 1.8 GB). **Adopted:** the catalog's ASR entry sets `quantize` (no effect on a GPU).
   - TTS at q8_0 keeps up in real time on the CPU (RTF 0.79 against 1.72, first audio 105 ms against 259, the talker
     11 ms and the code predictor 26 a frame against 30 and 80) but is less faithful: teacher forced, 348 of 384
     codes agree (bf16's bound is 92%), and its end of speech comes late with some seeds (9.2 s for a sentence f32
     speaks in 6.6). The code predictor alone at q8_0 does not keep up (RTF 1.08) and drifts as much. **Decided by the
     user after listening (2026-12-09): q8_0 by default** in the catalog's TTS entry too (`quantize` unset in a model's
     settings gives f32).

   What M0b's numbers suggested, before D35 (kept as the record; superseded by the q8_0 numbers above; what is left,
   a GPU and larger speech variants for the live path, is in Future-Plans):
   - **Embeddings and classification** are fine on a CPU for background work (1.7 documents of 253 tokens a second, a
     label in 265 ms; 4.1 and 118 ms with Accelerate); nothing to change first.
   - **Speech to text** keeps up on every target (RTF 0.08–0.26); the live `turn.final` needs Accelerate or a GPU,
     or a cheaper stream (keeping the encoder's output for audio already seen instead of encoding the whole turn at
     each partial and at `finish`).
   - **Text to speech** is the bottleneck: 1.4–1.6x real time on the CPU. In order: weights at half precision or
     8-bit on the CPU (candle's quantized matrix multiply, quantized in memory at load from the publisher's files:
     nothing converted or hosted, to confirm against D15); then the GPU for the live path (Metal by default on Macs,
     a CUDA build for servers); Pocket TTS (100M) as the CPU voice for calls if those fall short.
   - **Larger variants** (1.7B) only on a GPU: the 0.6B models are already at the CPU's limit for the live path.
   - **Fixed:** the weight cache's sharing across sessions (§2.3, Measured), which doubled memory per extra session
     once the collector ran.
3. **One microphone, several people.** Diarization for a room of people around one device; each leg is one speaker
   today. **Decided 2026-12-09 (D36):** later, in §7.
4. **Hardware detection without a GPU build** (§2.4). **Closed: built in M5a** with `nvidia-smi`, `/sys/class/drm` and
   Metal, no `sysinfo` (§2.4, Detection); a CPU build names the GPUs it does not use. Windows gives only logical cores and SIMD features.
5. **Linux.** M0b to M6 were measured on macOS (the M1 Pro: CPU, Accelerate and Metal). The first Linux run, 2026-12-07
   on x86_64 (Ryzen 9 9900X, 12 cores, AVX-512; the CPU build, `ml@device` auto as cpu):
   - `moqui models fetch` of Qwen3-ASR and Qwen3-TTS, the hardware report (it names the two NVIDIA cards as not used
     by a CPU build) and the M6 acceptance test pass. M6's numbers: the turn's text 1,310 ms after the speech ended
     (600 ms of it the gate's pause; target 1,000: missed, as on the Mac's CPU), first audio 310 ms after `say` (met),
     text to speech at RTF 1.84 (22 stalls).
   - The name's acceptance test (`acceptance_the_name_wakes_through_the_local_speech_models`) found captions' gate
     cutting off a soft first sound ("Pip, open …" heard as "Hip. Open …"); chunks and the worker's turns now start
     with the 200 ms before the gate opened (`voice::PRE_ROLL`), and it passes.
   - A CUDA build (`--features cuda`, added the same day, [Build-Test](../../docs/Build-Test.md#a-cuda-build)) on the RTX
     5070 Ti: candle's kernels build with toolkit 13.3 but are PTX the 13.2 driver refuses
     (`CUDA_ERROR_UNSUPPORTED_PTX_VERSION`). With the PTX's version lowered by an `NVCC` wrapper for the run (the
     operator's fix is a toolkit no newer than the driver, or a newer driver), the fused blocks give the CPU's answers
     and both speech tests pass; M6 meets every §2.7 target but one 29 ms stall (the turn's text 482 ms after the speech
     ended, first audio 80 ms, RTF 0.25). The device now runs a kernel when it opens: `cuda` refuses with what to do,
     and `auto` falls back to the CPU.
   - candle 0.11.1, the latest, has no Vulkan or wgpu backend, so candle does not use the machine's AMD GPU. Burn's
     Vulkan does, in a `burn-vulkan` build (2026-12-08): the Ryzen's integrated Radeon passes the tests but is slower
     than the CPU, so `auto` keeps to a discrete GPU ([ML-Burn-Engine](ML-Burn-Engine.md) §7, BE5).

## 7. Later and not in scope

Moved to [Future-Plans, Machine learning](../Future-Plans.md#machine-learning) on 2026-12-09, with the other leftovers.

- Diarization: one microphone, several people (D36, open point 3).
- Captions in an end-to-end encrypted call made on each device from its own microphone and shared in the encrypted
  room.
- The iOS app.
- Voice cloning, and a person's own voice for Assist: consent and misuse need their own design first. The defaults
  are picked without it.
- Translated captions.
- Image models for mr-home's photo search and tags (CLIP-like), and OCR: a plan of their own on this engine.
- Training and fine-tuning: `ec.ml` has no autograd.

## 8. Burn spike

2026-12-07, the user's question: Burn beside candle (candle kept for the light default build), or in its place if it
is as efficient. Burn 0.22.1 (Oct 2026; MSRV 1.95): tensors no longer carry a backend type (a `Device` picks it at run
time), all GPU backends are CubeCL's (CUDA, ROCm, Metal, Vulkan, WebGPU), the CPU has Flex (pure Rust, on `gemm` as
candle is) and a CubeCL backend compiled through LLVM; ndarray and LibTorch are deprecated, and Burn's own candle
backend is gone. The spike was `crates/moqui-ml-burn-spike`, a workspace of its own, removed 2026-12-09 once moqui-ml's
Burn arm and M0b measured what it did (its code is in bde2e3993).

**What it measured.** Qwen3-Embedding-0.6B's transformer over one batch of 5 texts of 253 tokens, the bf16
checkpoint: on candle as moqui-ml runs the embedder (the fused `DecoderLayer` of `qwen3_embed.js`), and on Burn from its
tensor ops and fused `attention`; each pooled vector against candle's CPU f32 run. Ryzen 9 9900X (12 cores,
AVX-512), RTX 5070 Ti; release builds; medians.

| Backend | dtype | 5 × 253 tokens | 1 × 16 tokens | First call (cold) | Worst row cosine |
| --- | --- | --- | --- | --- | --- |
| candle CPU (production) | f32 | 2,030 ms | 128 ms | 2.0 s | reference |
| Burn Flex (`rayon`, `simd`) | f32 | 2,273 ms | 83 ms | 2.2 s | 1.000000 |
| Burn CubeCL CPU (LLVM) | f32 | 7,307 ms | | 22.7 s | 1.000000 |
| candle CUDA | f32 / bf16 | 128 / 40 ms | 5 ms (bf16) | 0.1–0.2 s | 1.0 / 0.99980 |
| Burn CUDA | f32 / bf16 / f16 | 54 / 34 / 34 ms | 12 ms (f16) | 12–27 s; 1.2 s cached | 0.9999991 / 0.99923 / 1.0 |
| Burn Vulkan (RTX 5070 Ti) | f32 / f16 | 116 / 41 ms | 12 ms (f16) | 7–17 s; 0.5 s cached | 1.0 / 1.0 |
| Burn Vulkan (the Ryzen's iGPU, RADV) | f32 / f16 | 20.2 / 13.9 s | | 47–62 s | 1.0 / 1.0 |

Binary (the spike, stripped; each has candle's CPU path through moqui-ml): Flex only 7.4 MB; with Vulkan 74.5 MB (wgpu,
naga, its SPIR-V compiler); with Burn CUDA 125.8 MB and with the CubeCL CPU 119.7 MB (both link LLVM, which
`tracel-llvm-bundler` downloads prebuilt at build time); candle CUDA 67.6 MB. Peak memory at f32 on the CPU: candle
2.6 GB, Flex 4.0 GB (the spike reads the file whole and copies each weight to transpose it; candle maps it).

**Findings.**
- Flex is as efficient as candle on the CPU: 11% slower on the batch, 35% faster on a short query. It needs Burn's
  `rayon` and `simd` features (off without Burn's defaults: 10.5 s on one thread).
- The CubeCL CPU backend is not a candidate: 3.6× slower, a 23 s first call, and LLVM in the binary.
- Burn CUDA is faster warm on a batch (2.4× at f32, where it uses TF32; 1.2× at bf16) and slower on a short query
  (per-operation overhead). It runs on this machine's CUDA 13.2 driver with no workaround (it compiles at run time with
  NVRTC), where candle's toolkit-13.3 PTX is refused.
- Vulkan works: the NVIDIA cards, and the Ryzen's integrated GPU through Mesa's RADV (correct, slow on 2 compute
  units), which candle cannot use at all; Android and Intel GPUs go the same way.
- Cold start: CubeCL compiles and autotunes each new shape on first use (7–27 s on these GPUs). Its `persistence`
  feature keeps both on disk (0.5–1.2 s after): by default under the outermost Cargo workspace's `target/environment`,
  else `~/.cache/cubecl`; a server would set the directory under its runtime, and could warm the common shapes (an
  embedder's batch buckets) at load.
- Reduced precision is the device's: `device.configure(FloatDType::F16)` before any tensor; a `cast` alone left the
  weights at f32. NVIDIA's Vulkan has no bf16 (`supports_dtype` says so), and casting to it anyway crashed the 595
  driver's shader compiler.
- The `ec.ml` layer can sit on Burn without per-rank code: the typed `Tensor<D>` has a compile-time rank, but the
  dispatch backend (`burn_dispatch::Dispatch`, its `DispatchTensor` and `FloatTensorOps`) takes run-time shapes. The
  spike's `Dyn` runs matmul, softmax, exp, add, swap_dims, reshape, slice, cat and sum at ranks 2 to 6 chosen at run
  time, equal to candle's on Flex and within 5e-7 on Vulkan.
- Not measured: quantized and GGUF models (Burn dequantizes before each operation, and reads no GGUF), Metal, ROCm,
  the speech models' scripts, and `ec.ml`'s own overhead on Burn.
- Since (2026-12-07, [ML-Burn-Engine](ML-Burn-Engine.md) B2 to B5): `ec.ml` runs on Burn (`ml@engine burn`), GGUF
  dequantized at load, and all four Qwen3 models meet their references on Flex and Metal. On the M1 Pro candle is the
  faster engine but on long embedding batches (Burn's Metal 1.6× there, 2 to 3× slower on decode loops and short
  inputs; Flex 2 to 2.5× slower than candle with Accelerate): ML-Burn-Engine §3, "B5 on the Mac". On Linux (2026-12-08,
  the RTX 5070 Ti) all four meet their references on Flex, Vulkan and CUDA, and candle holds by more: its CUDA is 5 to
  8× Burn's on decode loops (an ASR step 4 ms against 26), Burn ahead only on long half precision batches on Vulkan;
  Flex about candle's CPU speed; `burn-vulkan` adds 91 MiB to the binary, `burn-cuda` 142 (ML-Burn-Engine §3, "B5 on
  Linux"). Decided (ML-Burn-Engine BE5): candle stays the engine; its CUDA and Burn's backends are build options,
  `burn-vulkan` recommended for AMD and Intel GPUs.

