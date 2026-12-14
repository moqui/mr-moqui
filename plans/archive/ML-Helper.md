# The built-in engine in helper binaries

Status: **built H-0 to H-7, 2026-12-09 to 2026-12-10, and archived 2026-12-10**; what is left is in [Future-Plans,
Machine learning](../Future-Plans.md#machine-learning) and [Testing-Needed](../Testing-Needed.md) (§5 below). As first
written (2026-12-09): The user's decisions of 2026-12-09 (H1 to H6), from four items of [Future-Plans, Machine
learning](../Future-Plans.md#machine-learning) looked at again: the built-in engine leaves the server for separate helper
binaries, the live speech path runs on a GPU with the 1.7B variants, a cheaper end to a live turn's speech to text, and
the gateway's cache key for built-in chat. What came before is [Machine-Learning](Machine-Learning.md)
(archived; the engine, its models and its users, M0b to M11) and [ML-Burn-Engine](ML-Burn-Engine.md) (open; the engine
on Burn). Desktop and Android keep the engine in their own process (`moqui_client::speech`); this plan is the server's.

## 1. What is there

- **The engine** is `crates/moqui-ml`: the tensor facade (candle, and Burn's backends as build options), `ec.ml` for
  model scripts, sessions with admission and queues (`session::Engine`), the catalog, the model store and hardware
  detection. It has no moqui-core dependency. The server reaches it through moqui-llm's `local` protocol: every
  feature, the gateway and the voice worker go through the narrow `LocalEngine` trait
  (`crates/moqui-llm/src/local/mod.rs`), and only `BuiltIn` (`local/engine.rs`) and the admin, readiness and models
  code reach moqui-ml's types.
- **In process.** The server links candle (and Burn in a Burn build) under the `ml` feature (Enterprise and Maximal):
  +9.3 MiB stripped and 61 crates for candle's CPU; +91 MiB with Burn's Vulkan, +142 with Burn's CUDA. A crash, an
  out-of-memory or a GPU driver fault in the engine is the server's; the weights and a CUDA context live as long as
  the server.
- **Helpers already.** The media helper (`crates/moqui-helper`, `crates/moqui-media`, the pool in
  `crates/moqui-host/src/media/pool.rs`, [Media-Helper](../../docs/interfaces/Media-Helper.md)) and the GPL helper
  (`helpers/mr-gpl-helper`): supervised processes with a scrubbed environment, restarts with backoff, watchdogs, a
  version handshake and a lookup beside the server's binary.
- **GPUs.** `ml@device` `auto` picks CUDA in a `cuda` build, a discrete Vulkan GPU in a `burn-vulkan` build, Metal on a
  Mac; a model's own row can name its device. No package has a GPU build (D19, BE5); admission counts the host's
  memory only; an explicit device that will not open is a configuration error.
- **Live speech.** Qwen3-ASR and Qwen3-TTS 0.6B, at q8_0 on a CPU (D35). The voice worker discards the stream's partial
  texts; `finish` recomputes the whole turn because the 600 ms pause after the speech is pushed into the stream, so the
  turn's text comes 643 ms after the speech ends on the CPU at q8_0.
- **The gateway's cache key** for built-in chat is the caller's user and client and a hash of the conversation's start:
  two conversations of one client that start alike share an entry, which another can probe through `cached_tokens`.

## 2. Design

### 2.1 Helper binaries (H1)

- `crates/moqui-ml-helper`, a binary on moqui-ml: one `session::Engine` per process, many sessions over one
  connection. Three builds: `moqui-ml-helper` (the CPU; Metal and Accelerate on macOS), `moqui-ml-helper-cuda`
  (candle's CUDA) and `moqui-ml-helper-vulkan` (Burn's Vulkan).
- `crates/moqui-ml-meta`: the catalog, the model store, the weights' size estimate and hardware detection, without
  candle, for the server (`moqui models`, the Built-in page, admission's estimates). moqui-ml depends on it.
- `crates/moqui-ml-proto`: the messages (requests, responses, streamed frames and tokens, errors, the model spec, the
  engine's settings, a hello with the helper's devices, memory and version) and their framing: length-prefixed frames
  of a JSON header and a raw binary payload (audio as little-endian samples), large inputs by file path under the
  runtime. A version that does not match is refused.
- The server's `RemoteEngine` (moqui-llm) has the engine's surface and is supervised as the media helper is. A helper
  that dies fails its calls in flight (`Closed`), restarts with backoff, and its sessions open again at their next
  call. An idle helper exits after `ml@helper-idle-exit-minutes`, giving its memory back.
- `ml@helper` (`auto`): a GPU helper that is installed and reports a working device, CUDA then a discrete Vulkan GPU,
  else the CPU helper; or a name or a path.
- The helper is confined (Landlock where present): it reads the models, the scripts and their libraries, and writes
  only its kernel cache and tmp.

### 2.2 The live path on a GPU (H2, H3)

- Admission counts a GPU's free memory as a second budget (the helper reports it: CUDA, Vulkan's heaps, Metal's
  working set) and the dtype a model actually loads at.
- A catalog **family** (`qwen3-asr`, `qwen3-tts`) a binding can name resolves when the model opens: the 1.7B variant on
  a GPU, the 0.6B at q8_0 on a CPU; a GPU that is absent, full or busy past its bound falls back to the CPU variant.
- The legs a device serves (`calls/agent@local-legs`, `ml@max-concurrent`) default from it.

### 2.3 A cheaper end to a live turn (H5)

At the gate's pause onset the worker asks the stream for its text, and the pause's silence is not pushed: `finish`
then reuses that text and the turn's text is ready when the pause ends. Encoder windows shorter than 8 s (approximate,
the real saving on long turns) stay in Future-Plans unless the numbers call for them.

### 2.4 The cache per conversation (H6)

A caller's namespace (user and client, and the request's `user` or `prompt_cache_key`) holds several kept caches; one
is reused only by a prompt that starts with its whole previous prompt, and its reply's tokens only when the whole
reply matches. Another conversation, however alike its start, cannot reach a cache it did not make.

## 3. Phases

| Phase | What | Done when |
| --- | --- | --- |
| H-0 | **Done 2026-12-09**. CUDA toolkit 13.1 here beside 13.3 (the driver's 13.2), selected by `update-alternatives`; candle's `cuda` built with it and no PTX wrapper (the wrapper deleted). The fused blocks on CUDA, the real Qwen3-ASR and Qwen3-TTS tests pass (TTS f32 384/384 teacher forced, bf16 RTF 0.24, first audio 45–95 ms). moqui-ml's lib tests on candle's CUDA: 188 pass, 7 fail as they did built with 13.3 and the wrapper: candle's CUDA has no i32 reductions, `ones` or index kernels and refuses a launch over no elements (lib tests written for the CPU and Burn; the scripts' i32 ids are widened, Machine-Learning §2.11). Those 7 go to H-6's GPU work | moqui-ml's CUDA tests and the real ASR and TTS tests pass |
| H-1 | **Done 2026-12-09** (43a78152a). The gateway's cache key (§2.4): the caller's namespace, and the chat script's `cache_whole` reusing a kept cache only for a prompt with all of its messages; Assist's own conversations keep the prefix reuse. Qwen3-1.7B through the gateway: a conversation's next turn 26 cached tokens, another conversation 0 | Two conversations that start alike share no cached tokens; a conversation's next turn keeps its own |
| H-2 | **Done 2026-12-09**. The pause-onset partial (§2.3): at 200 ms of quiet the worker pushes what it has and asks for the text (`TranscribeStream::partial`, an empty push to a model script), holding the rest of the quiet back unless the speaker goes on; `finish` then reuses that text. M6's acceptance test on the CPU (q8_0, release, alone): the turn's text 299 ms after the gate closed, against 622 ms without it (705 → 365 ms after the speech ended) | The stream tests pass; the turn's text measured against 643 ms |
| H-3 | **Done 2026-12-09** (merged a87f1326e). `moqui-ml-meta` (catalog, store, need, hardware detection, `DeviceKind`; no candle) with moqui-ml re-exporting it; `moqui-ml-proto` (serde mirrors of the session's types, converted in `moqui_ml::wire`; an envelope from a hello agreed on its versions before the rest of it reads, open engine and device names in it; frames of an 8-byte prefix, a JSON header and a raw payload, 16 MiB and 64 MiB at most, a larger payload by a file in the reader's directory, created without following a link and removed on every refusal; non-finite numbers cross as finite ones). A row's device or dtype keeps the model's `quantize` in its need; a model's device takes every `ml@device` name, vulkan included | The crates and their tests; moqui-ml on moqui-ml-meta unchanged for its users |
| H-4 | **Done 2026-12-09** (merged 9beb557bf). `moqui-ml-helper` (a reader thread, a thread per session running its calls in order, a writer with a control queue drained before the data queue; a cancel stops the named call and those before it) confined by Landlock (all threads; read: the configured model, lib and script directories, its own file, the system libraries and the `/etc`, `/proc` and `/sys` entries drivers read; write: the spill directory and Burn's kernel cache; the GPU devices) and seccomp (no new sockets), checked on the CPU, candle CUDA and Burn Vulkan builds. The server's `RemoteEngine` on moqui-helper's supervisor in a byte-stream mode: started at the first open, the program chosen once off the lock (`ml@helper` `auto`: the CUDA helper for candle, the Vulkan one for Burn, when its hello reports its GPU), restarts with backoff, a status heartbeat, calls in flight answered `failed` (retried) when it dies, a missing helper answered at once and looked for again after a minute, idle exit by `ml@helper-idle-exit-minutes` (status and fit asks do not hold it up). The server's `ml` feature links no candle, Burn or gemm, and its GPU features moved to the helper. M6 through the helper (CPU, q8_0, release, alone, one run): the turn's text 170 ms after the gate closed, TTS RTF 0.74, no stalls. Open for H-6: the engine's event channel from a script to its session's forwarding thread is unbounded, so a slow server does not slow a script (76,000 frames piled up in 3.7 s in one test) | The server builds without candle; the helper's integration test (with a restart) and M6's acceptance test pass through it |
| H-5 | **Done 2026-12-09** (merged 62aca850f). `./moq build` (and `run`, `test`, `desktop dev`, every task that builds moqui with the engine) builds the CPU helper beside the server, `--no-ml-helper`/`MOQ_ML_HELPER=0` skip it; `--ml-helper cuda|vulkan` builds `moqui-ml-helper-cuda`/`-vulkan` in target directories of their own (CUDA refuses a toolkit newer than the driver and finds nvcc as cudaforge does); a helper beside moqui that this build did not make and is older is named; `./moq archive`, the desktop bundle (an externalBin) and the podman images carry the CPU helper from beside the binary they ship; the helper's hello carries its version and source revision, and the server warns once about a helper of another build. x86_64 release, stripped/gzipped: the server (Maximal with dev tools) 195.9/86.5 MiB (202.4/88.1 at B5, with candle and other changes since), the CPU helper 17.9/6.5, the CUDA helper 90.1/22.1 (toolkit 13.1; it needs the driver and the toolkit's cudart, cuBLAS, cuBLASLt and cuRAND, about 660 MiB, from NVIDIA's repository), the Vulkan helper 109.0/29.8 (libvulkan1 and an ICD, Mesa's for AMD and Intel). Debian-Packaging §6.3 lists the helper packages | `./moq build` makes the CPU helper; the CUDA and Vulkan helpers build; sizes recorded |
| H-6 | **Done 2026-12-10** (merged 6e1682e80). Admission reads a GPU's free memory under its lock after any wait (candle CUDA `cuMemGetInfo`, Metal's working set, Burn's GPUs the hello's figure less CubeCL's pools, said so in the fit text), at the dtype a file loads at there (the catalog's per-file `dtype`, `dtype_instead`, `dtype_on`; bf16 at f32 on a GPU without it), unloading idle sessions only when that makes the room; `ml@max-memory-mb` counts the host's part. Catalog `family` and `devices`: a family resolves per session, its GPU variants first (each variant's own row device kept), then the CPU ones; it falls back on admission and on an out-of-memory load, not on busy; each `LlmCall` names the variant it opened. `calls/agent@local-legs` and `ml@max-concurrent` take `auto` (2 legs per 16 GB, within 90% of the GPU with the speech families' and the call agent's chat model's needs). A call's chunks wait at most 64 deep in the engine (a slow reader slows the script; a stop still ends it). candle's CUDA runs the operations it has no kernels for on the host (moqui-ml's lib tests: 192 pass on CUDA). Open: the server's side of a stream is unbounded (needs flow control in the protocol); Metal's memory reading compiled only on macOS | A load past the GPU's memory is refused; a family falls back to its CPU variant |
| H-7 | **Done 2026-12-10** (7036b5a5e; merged 110df9b70). Each session on its device's engine (`ml@engine auto`, the default: a CPU session on candle's CPU at q8_0 in any helper, a GPU session on its GPU's engine; `candle` and `burn` as before; a row may ask for Burn's), protocol 2 (a version-1 helper runs everything on `ml@engine`'s engine and is not taken for `auto`'s Vulkan), the helper's CUDA in PCI order. Catalog `qwen3-asr-1.7b` and `qwen3-tts-1.7b-customvoice`, the families' GPU variants, and `keeps_up_on` (the device classes a variant keeps up live on: Qwen3-TTS `cpu`, `cuda`, `metal`), so on the Vulkan helper `qwen3-tts` is the 0.6B on candle's CPU and `qwen3-asr` the 1.7B on the GPU (H7); where nothing keeps up a family passes over its GPU-only variants. The real tests and their references take the model; both 1.7B models meet theirs on candle CUDA and Burn Vulkan. Candle CUDA bf16, RTX 5070 Ti: ASR 1.7B RTF 0.024, a step 6.4 ms, the turn's final 62 ms, 4.8 GB of GPU memory; TTS 1.7B RTF 0.245, first audio 25 ms (per frame: talker 5.1, code predictor 12.5, codec 1.9 ms), 4.5 GB; legs (ASR and TTS each) 1: TTS RTF 0.24, 2: 0.55–0.64, 3: 0.82–0.97, 4: 1.37–1.56 (does not keep up), so `auto`'s 2 per 16 GB holds. Through the CUDA helper with the families bound: M6 heard its turn word for word, the text 0 ms after the gate closed, first audio 150 ms, RTF 0.27, no stalls; Assist in a call woke on its name and not on an aside, first audio 159 ms. Burn Vulkan on the same card: ASR 1.7B RTF about 0.1, TTS 1.7B 2.1 (0.6B 1.85) | The 1.7B real tests pass on candle CUDA and Burn Vulkan (and Metal, on the Mac); M0b and legs numbers here |

## 4. Decisions

| # | Decision | By |
| --- | --- | --- |
| H1 | The engine runs in separate helper binaries, not in the server: a CPU helper by default (Metal on a Mac), candle CUDA and Burn Vulkan helpers optional | The user's, 2026-12-09 |
| H2 | The 1.7B Qwen3-ASR and Qwen3-TTS are tested as the defaults on a GPU (Metal, candle CUDA, Burn Vulkan) | The user's, 2026-12-09 |
| H3 | Where a 1.7B variant does not keep up on a device class, its family keeps the 0.6B there. Measured 2026-12-10: on candle's CUDA both 1.7B models keep up (TTS bf16 RTF 0.24, ASR 0.024); on Burn's Vulkan (the RTX 5070 Ti) ASR 1.7B does (RTF about 0.1) and TTS does not, the 1.7B at RTF 2.1 nor the 0.6B at 1.85 (H7) | The user's, 2026-12-10 |
| H4 | This machine's CUDA toolkit goes back to one the driver takes (13.1); the driver's update and retesting what uses it come later | The user's, 2026-12-09 |
| H5 | A live turn ends with the partial taken at the pause's onset; shorter encoder windows wait | The user's, 2026-12-09 |
| H6 | The gateway's built-in chat reuses a kept cache only for a prompt that starts with its whole previous prompt | The user's, 2026-12-09 |
| H7 | One helper runs each session on the engine its device needs: a Vulkan (Burn) helper runs a family's CPU variant on candle's CPU at q8_0, so live text to speech there is the 0.6B on candle's CPU (RTF 0.79) while speech to text is the 1.7B on the GPU. The Ryzen's integrated GPU's numbers (2 compute units) are no guide to AMD's discrete GPUs or APUs | The user's, 2026-12-10 |

## 5. What is left

Moved on 2026-12-10, all after v0.1.0 unless a check finds a problem:
- To [Future-Plans, Machine learning](../Future-Plans.md#machine-learning): Burn's Vulkan against candle's CUDA on the
  same card (TTS 1.7B RTF 2.1 against 0.24, ASR 0.1 against 0.024: Burn's per-operation dispatch, ML-Burn-Engine §5);
  the server's side of a stream bounded (flow control in the protocol; the engine's side holds 64 chunks a call);
  the CPU's repacked weights in admission (already there).
- To [Testing-Needed](../Testing-Needed.md): Metal on a Mac (the 1.7B real tests, M0b `asr`, `tts` and `legs`, M6
  through the helper; Metal's GPU memory reading, compiled only on macOS; drop `metal` from TTS 1.7B's `keeps_up_on`
  if it does not keep up), the Vulkan helper end to end (TTS on candle's CPU, ASR 1.7B on Vulkan), Burn's Vulkan on a
  discrete AMD GPU and an APU (already there), and the Debian names of the CUDA and Vulkan helpers' dependencies
  (Debian-Packaging §6.3).

**Metal on the Mac, checked 2026-12-10** (the M1 Pro, 32 GB, macOS 27.2; release builds; Testing-Needed's row closed).
moqui-ml's lib tests failed 72 of 193 on candle's Metal before that day's fixes (an empty tensor and i32 work through the
host as on CUDA, a contiguous empty view, a real `copy`, a contiguous convolution kernel, no f64, a tensor declaring
what its layout reaches) and pass after them; Metal's working set as admission reads it is checked by the opt-in
`metal_refuses_a_load_past_its_working_set`, and the helper's hello reports it (`MOQUI_ML_HELPER_DEVICE=metal`). The
1.7B models meet their references on Metal: ASR word for word at f32 and bf16, TTS 384/384 teacher forced and 23/23
greedy at f32, 365/384 at bf16. M0b at bf16 (peak memory by `/usr/bin/time -l`):

| Metal bf16 unless said | RTF | first audio | a frame: talker / predictor / codec | peak |
| --- | --- | --- | --- | --- |
| ASR 1.7B | 0.137 (a minute 0.134); a step 25 ms, the turn's final 602 ms | | | 5.8 GB |
| TTS 1.7B | 1.08 to 1.10 | 156 to 161 ms | 22 / 39 / 25 ms | 5.0 GB |
| TTS 0.6B | 0.90 | 114 ms | 10 / 37 / 25 ms | 3.0 GB |
| TTS 0.6B, the CPU at q8_0 (Accelerate) | 0.54 | 101 to 113 ms | 9 / 17 / 16 ms | 3.6 GB |
| 1 leg, ASR 1.7B and TTS 0.6B on Metal | TTS 1.26 / 1.66 | 114 / 461 ms | | 8.3 GB |
| 1 leg, ASR 1.7B and TTS 1.7B on Metal | TTS 1.53 / 1.93 | 156 ms | | 10.2 GB |
| 2 legs, TTS 0.6B / 1.7B on Metal | TTS 1.6 to 6.9 / 3.1 to 7.0; the turn's final about 1.4 / 2.0 s | | | 8.8 / 10.8 GB |

The user's decision (H3): Qwen3-TTS keeps up on the CPU and CUDA alone (`keeps_up_on` `["cpu", "cuda"]` on both
variants), so on a Mac `qwen3-tts` is the 0.6B on candle's CPU at q8_0 and `qwen3-asr` the 1.7B on Metal. M6 through
the Mac's helper with the families bound: the turn heard word for word, `turn.final` 313 ms after the speech (the text
254 ms after the gate closed), first audio 286 ms, RTF 0.56 with no stall. Not measured: more than one leg with the
TTS on the CPU (M0b's legs put both models on one device); run on 2026-12-13, they do not keep up
([Built-In-Models](../../docs/ai/Built-In-Models.md#the-built-in-speech-worker)).
