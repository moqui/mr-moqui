# The built-in engine on Burn

**Archived 2026-12-13: Burn removed from the code.** Once candle had Vulkan ([Candle-Vulkan](../Candle-Vulkan.md)),
Burn's engine was in no package and its builds ran only on request, so it was removed rather than kept current. The
last commit with it is `7cc1df2b110e717e1509cb63ec262bc4bede747e` (mr-moqui master, 2026-12-12): its
`crates/moqui-ml/src/tensor/burn_arm`, the `burn`, `burn-cuda`, `burn-vulkan` and `burn-metal` features, `ml@engine`
and the per-device engine choice are there to start from again. Burn's main is on the branch `burn-update-0-23`
(BE10). Kept for another engine: the tensor facade (`moqui_ml::tensor`, its candle escapes `as_candle` and
`from_candle`, each with a general path beside it) and the helper protocol's engine name (the hello's, and the
configure's, always `candle`).

Status 2026-12-09: B1 to B4 and B2m done; B2 to B4 checked on Flex and Metal (the Mac) and on Vulkan and CUDA (Linux,
§7); B5's numbers in for both machines (§3, "B5 on the Mac" and "B5 on Linux"); the packages decided (BE5): candle stays
the engine, Burn's backends are build options. Since: BE6 to BE9 done (§5, §7); Burn's main tracked on the branch
`burn-update-0-23`, not merged (BE10); open: admission's estimate on a GPU (§7) and open point 4 (`burn-cuda` and
`ring`). The user's direction after the Burn spike ([Machine-Learning §8](Machine-Learning.md#8-burn-spike)):
put
`ec.ml` on Burn and see whether it can run every model type the engine has (embedding, reranking, speech to text, text
to speech), with the GPUs a higher priority than quantized LLMs on the CPU (slower there is an accepted trade). Burn
becomes the engine, and candle goes, if it runs them as well; candle stays as the light default otherwise.

## 1. Where it starts

- `crates/moqui-ml` is about 20,000 lines; about 11,000 touch candle: the `ec.ml` bindings (`src/js/`, about 5,000:
  the Tensor class, `F`, `nn`, creation, conversion, weights, generation), the fused blocks (`src/ops/`, about 3,500:
  attention, linear, the decoder layer, RoPE, norms, KV cache, conv, LSTM, interpolate, pad, snake, einsum, sampling),
  the weight loaders and cache (`src/weights/`), the audio front end (`src/audio/`), devices (`src/device.rs`) and the
  error type.
- About 100 distinct candle operations are called (`dims`, `dtype`, `to_dtype`, `reshape`, `narrow`, the
  `broadcast_*` family, `matmul`, reductions, `index_select`, `gather`, `scatter_add`, `where_cond`, conv1d/2d,
  conv_transpose1d, interpolate, `cumsum`, `arange`, `cat`, `stack`, …), plus candle_nn's softmax, norms and rope.
- Past the Tensor API: CPU fast paths read candle's storage directly (`storage_and_layout` in `ops/attention.rs`,
  `ops/linear.rs`, `js/convert.rs`, `js/tensor.rs`), `ops/snake.rs` is a candle `CustomOp1`, quantized weights are
  candle's `QMatMul`/`QTensor` (`weights/mod.rs`, `ops/linear.rs`, `js/nn.rs`, `js/weights.rs`), and GGUF files are
  read with candle's `gguf_file` (`weights/gguf.rs`, `tokenizer.rs`).
- The parity harness is there: `crates/moqui-ml/tests/qwen3_text.rs`, `qwen3_asr.rs`, `qwen3_tts.rs` and
  `qwen3_audio_libs.rs` run the model scripts on tiny random weights with the checkpoint's names (regression), and opt
  in the real models; the four real models (`qwen3-embedding-0.6b`, `qwen3-reranker-0.6b`, `qwen3-asr-0.6b`,
  `qwen3-tts-0.6b-customvoice`) are in this checkout's `runtime/models`.
- Burn 0.22.1 facts from the spike: the typed `Tensor<D>` has a compile-time rank, but `burn_dispatch::Dispatch` and
  its `DispatchTensor` take run-time shapes through `burn_backend::ops::{FloatTensorOps, IntTensorOps, BoolTensorOps,
  ActivationOps, ModuleOps}`; reduced precision is `Device::configure(FloatDType::…)` before any tensor on the device;
  Flex needs Burn's `rayon` and `simd` features; `persistence` caches kernels and autotune results (its directory set
  through CubeCL's cache config); NVIDIA's Vulkan has no bf16.

## 2. Design

- **One tensor type, two engines.** `moqui_ml::tensor` holds `Tensor`, `DType`, `Device` and the shape helpers the
  crate uses, with candle's names and semantics (explicit `broadcast_*`, `narrow`, `dims`, `to_dtype`, …), so the rest
  of the crate changes its imports, not its logic. `Tensor` is an engine enum: `Candle(candle_core::Tensor)` and, with
  the `burn` feature, `Burn(...)` over `DispatchTensor` (float, int and bool kinds; `uint8` as PyTorch's bool is to
  candle). Mixing engines in one operation is an error naming both.
- **The engine is chosen at run time** by a conf setting, `ml@engine` (`candle`, the default until the decision, or
  `burn`), with its XSD attribute and conf schema entry (AGENTS.md, Conf settings), so one binary runs the same script
  on both and the tests compare them. `ml@device` keeps its names; on Burn `cpu` is Flex, `cuda` is Burn's CUDA,
  `vulkan` is new, `auto` takes CUDA, then Vulkan's discrete GPU, then Flex.
- **Features.** `moqui-ml`: `burn` (Flex: Burn with `flex`, `rayon`, `simd`), `burn-cuda`, `burn-vulkan` and
  `burn-metal` (each with `fusion`, `persistence` and `cubecl`; `burn-metal` with `autotune` too, CUDA and Vulkan
  without it: BE4); forwarded by `moqui-llm`, `moqui-host` and `moqui`. Which go in which package is decided at the end
  (§4); the Burn crates are added to the workspace (one lockfile), `deny.toml`
  passes them (licences and the provenance check), and `scripts/check-packages.sh` lints the burn features.
- **Fused blocks** keep candle's code, and its CPU fast paths, in the candle arm; the Burn arm is composed from the
  facade's operations or calls Burn's own (`attention`, conv, interpolate). `snake` and the storage reads have Burn
  arms of their own.
- **Weights.** The loaders make facade tensors; on Burn a safetensors tensor is made from its bytes at the device's
  dtype, and a GGUF's quantized tensor is dequantized to float at load (Burn reads no GGUF and its quantized matmul
  dequantizes anyway: the accepted CPU trade). candle's `gguf_file` reader stays for the metadata until candle goes.
- **Kernel cache.** With `persistence`, CubeCL's cache goes under the models location (`<models>/.kernels`), never a
  workspace `target/`; a model's load warms its common shapes where the script says them (an embedder's batch
  buckets).

## 3. Phases

Each phase is one implementing agent in its own worktree and a fresh reviewing agent before it is merged
(orchestrated; the plan's only writer is the orchestrator). Focused tests at each phase, `./moq test-framework` once at
the end.

| Phase | What | Done when |
| --- | --- | --- |
| B1 | **Done 2026-12-07** (6277a3260, c3ba1bf2b): `src/tensor/` (mod, create, elementwise, reduce, layout, convert, nn); candle reached only by the marked escapes (the CPU fast paths' storage reads, snake's custom op, quantized weights as `ops::linear::LinearWeight`, the GGUF reader, devices, the pool's thread count); the shape vocabulary is candle's, re-exported; benches unchanged. The facade over candle alone: `moqui_ml::tensor` with the operations in use, every module of the crate (and its tests) on it, no behaviour change | `cargo test -p moqui-ml` (lib and tests, the ignored real-model ones skipped), `moqui-llm`'s and the host's engine tests pass unchanged; `cargo lint`, `cargo lint-min` |
| B2 | Burn under the facade: the `Burn` arm of every core operation, the `burn` features and dependencies (deny.toml, check-packages), `ml@engine`, devices (Flex, CUDA, Vulkan), dtypes, conversions in and out | The `ec.ml` API tests (`src/js/api_tests.rs` and the op tests) pass on both engines (an engine switch for the tests: `MOQUI_ML_TEST_ENGINE=burn`, `MOQUI_ML_TEST_DEVICE`) |
| B2m | **Done 2026-12-07**: Burn on Metal (the user's choice, for the Mac): `burn-metal` in moqui-ml, moqui-llm, moqui-host and moqui (Burn's `metal`: CubeCL's wgpu with its MSL compiler, f16 and bf16, no f64; fusion, autotune, persistence), `ml@device metal` on Burn, `auto` CUDA, Vulkan, Metal, then Flex; in no package (open point 1); check-packages lints it on macOS | The lib tests pass on Burn Metal as on Flex (174 on the M1 Pro) |
| B3 | **Done 2026-12-07** (on the Mac: Flex and Metal): the lib tests' inputs and fixtures on the test device (`testdata::tensor`, `on_test_device`; references on candle's CPU; candle's own CPU paths checked on candle alone), a per-device tolerance (`testdata::device_tolerance`: Burn's CUDA at 2e-3 for TF32; on Linux `tf32_tolerance` for wide products, BE3); `Tensor::slice_assign` (a value: candle writes in place, Burn in the same buffer when the cache holds it alone) for the key/value cache and conv's blocks, the KV-cache skips gone (a failed append empties the cache rather than lose a buffer); a GGUF on Burn dequantized at load, every tensor at one dtype (f32 on Flex, bf16 or f16 on a GPU); on Burn `conv1d` is Burn's own and attention Burn's own where it gives ours (f32/f64, no mask, causal bottom right with no row masked whole, grouped heads repeated; the default scale lets CubeCL use its fused kernel where it has autotune, BE4); `linear` takes a vector on every path. Lib tests: candle 162, Flex 177, Metal 177. Open: a key/value view a script holds makes Burn copy the cache's buffer on the next append (B5 measures it); attention's grouped heads are copied on Burn (B5) | The fused blocks and the weights on Burn: attention, linear (and GGUF dequantized), decoder layer, RoPE, norms, softmax, KV cache, conv, LSTM, interpolate, pad, snake, einsum, sampling; safetensors and the cache | `src/ops/*_tests.rs` and `src/weights/` tests pass on Burn (Flex), within each test's tolerance |
| B4 | **Done 2026-12-07** (on the Mac): the model tests share `tests/common` (the engine from `MOQUI_ML_TEST_ENGINE`, the tiny tests on `MOQUI_ML_TEST_DEVICE`, the real models on each device of that engine this build has; m0b too); Burn's kernel cache under `<ml@models-location>/.kernels` (`device::set_kernel_cache`, set when an engine on Burn has a resolved location; CubeCL's runtime config is loaded first, as it resets the root at its first load; `tests/kernel_cache.rs`); `ec.ml.devices()` entries say `compiles` (Burn's GPUs), and the embedder and reranker warm at load there (Metal f32's first 8 texts 10.9 s cold, 1.1 s warmed, the compile moved into the load). Tiny tests pass on candle, Flex and Metal (the ASR stream's partial rule checked as a rule: a slow device waits for as much audio as a partial took). The real models against the references: text (cosine 0.999999 at f32, 0.99978 bf16), reranker, ASR (the words spoken) and TTS (384/384 teacher forced, 23/23 greedy frames at f32) pass on Flex and Metal f32; at bf16 TTS agrees 363/384 on Burn's Metal and 368/384 on candle's (bound 94%). Not run here: the audio libraries' encoder (needs `target/ml-ref/audio/fox16k.wav`), Vulkan, CUDA | The model types end to end: `qwen3_text.rs` (embed, rerank), `qwen3_asr.rs`, `qwen3_tts.rs`, `qwen3_audio_libs.rs` on Burn; the kernel cache directory and warming | The tiny-weight regression tests pass on Burn Flex; the real models' opt-in tests pass on Flex, CUDA and Vulkan against candle's answers |
| B5 | **The Mac's part done 2026-12-07** ("B5 on the Mac" below): M0b on candle (CPU with Accelerate, Metal f32 and bf16) and Burn (Flex, Metal f32 and bf16), cold start with and without the kernel cache, the binary's size with `burn` and `burn-metal`; m0b runs on either engine and falls back to the committed Opus copy of the fox recording. Open: the Linux numbers (§7) and the user's decision; candle stays until then | Measurements and the decision: M0b's numbers per engine and device (load, speed, memory, script overhead, cold start), binary sizes, the packages' features; candle's removal if Burn holds | The numbers in this plan and Machine-Learning; the user's decision |

**B5 on the Mac (2026-12-07).** The M1 Pro (32 GB, macOS 27.2), release builds, M0b as
`tests/m0b.rs` runs it (one model per process; peak memory by `/usr/bin/time -l`). Burn's Metal with its kernels
already in CubeCL's cache (each new shape compiles once, on first use); the fox recording is the committed Opus copy
(`target/ml-ref/audio` is not made here), so ASR's numbers compare across engines, not with M0b's of 2026-12-06.

| | candle CPU+Accelerate f32 | candle Metal f32 | candle Metal bf16 | Burn Flex f32 | Burn Metal f32 | Burn Metal bf16 |
| --- | --- | --- | --- | --- | --- | --- |
| Embedding: load (s) | 0.64 | 0.61 | 0.47 | 0.65 | 1.96 (with its warm-up) | 8.4 |
| short texts, 1 / 16 a call (texts/s) | 7.3 / 13.4 | 35.3 / 158.5 | 36.8 / 145.1 | 9.3 / 17.7 | 16.8 / 57.8 | 3.7 / 6.8 |
| 253-token texts, 1 / 16 a call (texts/s) | 3.2 / 4.2 | 4.9 / 4.3 | 4.9 / 4.2 | 1.2 / 1.5 | 4.7 / **7.0** | 1.4 / 2.7 |
| peak memory (MB) | 3,257 | 1,471 | 1,587 | 3,359 | 1,766 | 1,620 |
| Reranker: a pair alone / a label batched (ms) | 180 / 124 | 74 / 62 | 79 / 64 | 351 / 329 | 251 / 67 | 478 / 208 |
| ASR: real-time factor, 5.5 s / a minute | 0.19 / 0.14 | 0.11 / 0.08 | 0.08 / 0.07 | 0.40 / 0.34 | 0.15 / 0.14 | 0.20 / 0.19 |
| a decode step; a stream's partial (ms) | 30; 550 | 17; 279 | 12; 231 | 70; 1,062 | 37; 886 | 36; 993 |
| peak memory (MB) | 4,450 | 2,129 | 2,194 | 4,628 | 2,238 | 2,322 |
| TTS: first audio (ms); real-time factor | 245; 1.34 | 122; 1.08 | 113; **0.90** | 373; 3.17 | 373; 1.99 | 683; 1.84 |
| talker / code predictor / codec a frame (ms) | 24 / 65 / 16 | 14 / 47 / 25 | 10 / 37 / 25 | 53 / 161 / 37 | 29 / 104 / 23 | 25 / 105 / 13 |
| peak memory (MB) | 4,800 | 2,362 | 2,672 | 5,402 | 2,722 | 2,721 |

- **Cold start** (Burn's Metal, the embedder, f32): the kernel cache empty, the load (with its warm-up batch) 14.1 s
  and the first short texts 5.0/s; kept, 1.7 s and 17.2/s. Every new shape still compiles once (a stream's growing
  window is a new shape each partial, hence its partials).
- **The binary** (the release package, Maximal with the dev tools, aarch64 macOS; stripped / gzipped): 175.5 / 82.3
  MiB; with `burn` (Flex) 182.3 / 83.8 (+6.8 / +1.5); with `burn-metal` 247.4 / 103.2 (+71.9 / +20.9: wgpu, naga and
  its MSL path).
- **What it shows.** On the Mac candle holds. Burn's Metal is ahead only on long batches (253-token texts 16 at a
  time, 1.6×); everything made of many small operations (a decode step, the TTS code predictor, a reranked pair, short
  texts) is 2 to 3 times slower, the per-operation cost of open point 2. Burn's bf16 is slower than its f32 on the M1
  (no native bfloat16 before M3), where candle's is its fastest. On the CPU Flex is 2 to 2.5 times slower than candle
  with Accelerate (Apple's AMX; Burn's `apple-amx` gemm, experimental, not tried); the spike's Ryzen had Flex at
  candle's speed. Memory is about even (Flex a little more).
- **Proposed for the packages (open point 1, the user's).** The Mac's builds stay candle (Metal and Accelerate), without
  `burn-metal` (72 MB more, slower). The decision on Linux waits for §7's numbers: where Burn's CUDA and Vulkan lead
  (the spike's batch numbers), Burn's Vulkan is the GPU that candle has no form of (AMD, Intel, Android), and CUDA's
  run-time compile spares a toolkit-matched build; candle is not removed while it is the faster engine on a target the
  packages serve.

**B5 on Linux (2026-12-08).** The Ryzen 9 9900X (12 cores, 60 GB) and the RTX 5070 Ti (16 GB, driver 595, CUDA 13.2),
release builds, M0b as on the Mac, one model per process under `/usr/bin/time -v` (memory is the host's; a GPU's own
is not in it), each GPU leg run twice and the second kept. candle's CUDA was built with toolkit 13.3 through a wrapper
lowering its PTX to the driver's ISA 9.2 (not committed; an operator needs a toolkit no newer than the driver). Burn's
CUDA and Vulkan without autotune (BE4), CUDA's f32 in TF32 (BE3). The fox recording is the committed Opus copy. TTS at
f16 gives NaN logits (§7), so Vulkan f16 has none.

| | candle CPU f32 | candle CUDA f32 | candle CUDA bf16 | Burn Flex f32 | Burn CUDA f32 | Burn CUDA bf16 | Burn Vulkan f32 | Burn Vulkan f16 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Embedding: load (s) | 0.90 | 0.62 | 0.62 | 0.99 | 1.47 | 1.49 | 2.07 | 2.39 |
| short texts, 1 / 16 a call (texts/s) | 9.4 / 54.3 | 170.6 / 410.5 | 161.5 / 1125.6 | 13.6 / 33.1 | 25.0 / 226.5 | 24.6 / 277.2 | 11.2 / 65.9 | 26.6 / 419.0 |
| 253-token texts, 1 / 16 a call (texts/s) | 2.0 / 2.7 | 44.2 / 38.2 | 85.5 / 106.3 | 1.9 / 1.5 | 22.8 / 54.8 | 30.6 / 78.5 | 10.5 / 29.3 | 30.9 / 121.3 |
| peak memory (MB, host) | 3,181 | 961 | 1,046 | 3,294 | 1,198 | 1,198 | 2,819 | 1,932 |
| Reranker: a pair alone / a label batched (ms) | 255 / 160 | 11 / 11 | 8 / 3 | 207 / 254 | 41 / 9 | 49 / 5 | 89 / 25 | 31 / 6 |
| ASR: real-time factor, 5.5 s / a minute | 0.25 / 0.19 | 0.02 / 0.02 | 0.02 / 0.02 | 0.29 / 0.26 | 0.12 / 0.09 | 0.11 / 0.10 | 0.18 / 0.13 | 0.09 / 0.08 |
| a decode step; a stream's partial (ms) | 40; 697 | 4; 54 | 6; 56 | 50; 737 | 26; 317 | 24; 393 | 35; 481 | 23; 256 |
| peak memory (MB, host) | 4,366 | 910 | 1,105 | 4,361 | 1,699 | 1,715 | 3,552 | 2,295 |
| TTS: first audio (ms); real-time factor | 257; 1.73 | 22; 0.19 | 27; 0.23 | 274; 2.34 | 263; 1.49 | 333; 1.77 | 273; 1.85 | — |
| talker / code predictor / codec a frame (ms) | 30 / 79 / 26 | 3 / 10 / 2 | 4 / 12 / 2 | 39 / 122 / 25 | 26 / 85 / 10 | 34 / 100 / 11 | 30 / 103 / 12 | — |
| peak memory (MB, host) | 4,637 | 999 | 1,030 | 4,737 | 2,328 | 2,444 | 5,425 | — |

- **Cold start**: without autotune there is little to keep. The embedder's load and speed with CubeCL's cache emptied
  were the same as with it kept (CUDA f32 1.63 s against 1.47; Vulkan f32 2.10 against 2.17); a cold run writes 68 KB.
- **The binary** (the release package, Maximal with the dev tools, x86_64 Linux; stripped / gzipped): 202.4 / 88.1
  MiB; with `burn-vulkan` 293.4 / 111.5 (+91.0 / +23.4); with `burn-cuda` 344.7 / 132.6 (+142.3 / +44.5).
- **What it shows.** candle holds here too, and by more than on the Mac. candle's CUDA is 5 to 8 times Burn's on
  everything made of many small operations (a decode step 4 ms against 26; ASR's real-time factor 0.02 against 0.12;
  TTS 0.19 against 1.49, Burn's slower than real time) and ahead on batches but the long ones in half precision
  (Burn's Vulkan f16 121 texts/s against candle bf16's 106). Flex is about candle's speed on the CPU (the decode step
  50 ms against 40, TTS 2.34 against 1.73), unlike the Mac's Accelerate. Burn's Vulkan, the one GPU candle has no form
  of, runs every model but TTS faster than the CPU (ASR 0.18 at f32, 0.09 at f16).

**B2 finished (2026-12-07, on the Mac).** The WIP's guard holds: Burn's fusion bug reproduces on Metal below the
facade (a scratch test on Burn's own tensors: after `m.slice([0..0, 0..4]) * 3`, a `(1,4)` `a * 2`, `a + a` and
`full([1,4], 5)` read zeros every time), and through the facade the element-wise and fill tests pass on Metal. The
`filled` workarounds were already gone in the WIP (its message says otherwise); an empty tensor made from data does not
trigger the bug (checked on Metal); a convolution with no output (a kernel longer than the padded input, a transposed
one's padding past its output) is an error naming it, where Burn panicked; the guard's comment says where each part
is; a JS case fills on the device after an empty operation; the issue text for tracel-ai/burn is §6. Not run here:
Vulkan and CUDA (§7).

**Where B2 stopped (2026-12-07, the Linux session).** Merged into master as it stood (2aa672ba1; the user: "as long as it builds it's
good enough for now"; `cargo lint` passes, moqui-ml lib tests pass on candle 161 and Flex 174, Vulkan not run): 9
reviewed commits (1c73a5086 … d6f8cee6e), each review round's fixes
reviewed by a fresh agent and found correct. Five review rounds; the last found the real cause of the Vulkan garbage
the fill fixes chased: Burn 0.22.1's fusion (burn-fusion stream/context.rs:71 gives size 1 relative shape id 0;
burn-cubecl-fusion engine/fuser.rs:826 `output_is_compatible` treats `new == 0` as broadcast) lets any op with a 1
where a pending same-rank op has 0 join that op's zero-element block, so it is never written — fills and element-wise
ops alike (on Vulkan after `m.narrow(0,0,0)*3`, a (1,4) `a*2`, `a+a`, `a.exp().log()` read stale or zero). The fix
asked for, under way when the session stopped and merged unfinished and unreviewed as the WIP commit 06cd99b8c (10
files under crates/moqui-ml/src/tensor/ and js/api_tests.rs — read it and finish it): no zero-element op reaches Burn's stream
(the arm builds empty results itself, at one choke point if possible; reductions over an empty dim, cat with an
empty part, etc. correct), then drop the `filled` workarounds (≤1-element upload, flat-then-reshape) unless a test
needs them, keep their tests, add the element-wise tests (read with to_vec2/3, never through flatten, which hides the
bug), a JS `full([1], NaN, {dtype:int})` case, an accurate comment, and an upstream issue text for tracel-ai/burn for
the user. Then a fresh review of the finished fix and `./moq test-framework` once.

**B2 starts from the B1 review** (all low, none blocking): the CPU device has two spellings (`Device::Cpu` and
`Device::Candle(Cpu)`), so `is_cpu`, `same_device`, the weight cache and `target_dtype` can disagree; `DType::from_candle`
ends in `unreachable!` for a dtype candle may add; `Tensor::device()` clones a GPU device per call on hot paths; a
`LinearWeight::Quantized(QMatMul::Tensor)` skips the dense checks. And the facade is still candle-shaped where B2 adds an
arm: `Device::as_candle()` cannot fail and every creation function goes through it; `Device::Cpu` is used as the host
staging device (`Tensor::from_vec(.., &Device::Cpu).to_device(&x.device())` in pad, select, js/tensor, js/convert);
`TensorOrScalar` converts to candle; `storage_of` (memory accounting) and `tensor_to_typed` match the candle arm alone.

## 4. Decisions

| # | Decision | By |
| --- | --- | --- |
| BE1 | `ec.ml` on Burn through one engine-enum tensor type, chosen at run time (`ml@engine`), candle the default until the decision | Proposed 2026-12-07 |
| BE2 | GPUs before quantized CPU LLMs: a dequantized GGUF on Burn is accepted | The user's, 2026-12-07 |
| BE3 | Burn's CUDA keeps TF32 for f32 matrix products (CubeCL's own choice; open point 5), and the tests widen for it rather than a fork of cubecl-cuda keeping f32 exact | The user's, 2026-12-08 |
| BE4 | Burn's CUDA and Vulkan are built without autotune (Metal keeps it): its winners, kept for a bucket of shapes, failed on other shapes of it on CUDA (a matmul in the tiny codec's stream, flash attention on a decode step), and at the level that tunes each shape for itself a stream's partials waited seconds for it; without it nothing failed and CUDA's ASR ran best from the first run (§7) | The user's, 2026-12-08 |
| BE5 | The packages: candle stays the default engine, with the CPU in every build and Metal (with Accelerate) in every macOS build, `auto` taking Metal there; candle's CUDA (`cuda`) and Burn's backends (`burn`, `burn-vulkan`, `burn-cuda`, `burn-metal`) are build options in no package, any of them supported by build config; `burn-vulkan` the one recommended, for AMD and Intel GPUs. Burn's `vulkan` takes an integrated GPU where there is no discrete one, `auto` a discrete GPU alone (docs/Build-Test.md, A Burn build) | The user's, 2026-12-08 |
| BE6 | TTS at f16 (NaN in the code predictor on Vulkan): the real TTS test runs at f16 on candle's CUDA first; if it fails there too the model does not run in f16 and `qwen3_tts.js` loads at f32 when f16 is asked (with a warning), else only on Burn, and the issue goes to §6 | The user's, 2026-12-09 |
| BE7 | TTS on Burn's CUDA at bf16 speaking long: the speak test with several seeds first; if bf16 is reliably long, TTS loads at f32 on Burn's CUDA unless a dtype is set, else the point closes | The user's, 2026-12-09 |
| BE8 | Burn's per-operation overhead (open point 2), bounded: no read-back of index tensors to the host (`index_select`, `gather`, `embedding`, scatter) with the bounds still held, then one decode step profiled on CUDA (Vulkan timed: nsys does not see its compute) and the numbers recorded; no fused CubeCL kernels | The user's, 2026-12-09 |
| BE9 | The test recordings (fox16k.wav and tts_ryan.wav, lost with target/ml-ref on both machines): a public recording (public domain, else CC-BY with attribution) in fox16k's place and tts_ryan made again, both committed under `crates/moqui-ml/testdata`, and every reference made from them made again, the Opus copy (`testdata/fox16k.opus`, used by the ASR, M0b and moqui-host tests) with them | The user's, 2026-12-09 |
| BE10 | Burn's main is tracked by `rev` ahead of 0.23.0 on the branch `burn-update-0-23` (pushed), which goes to master only when it is functional and performs as 0.22.1 does; the pin is moved and measured again as Burn nears its release. Measured 2026-12-09 at 38bd0a3e (0.23.0-pre.3; CubeCL f2aa7d0c, CubeK f42e25e3): a small port (argmax's index dtype, attention's new arguments, Metal's device), every test passing on Flex, Vulkan and CUDA with one workaround (a half-precision batch-1 rank-3 product with a transposed weight panics on CUDA, tracel-ai/cubek#1310: done at rank 2 there); Vulkan faster (reranked pair 89 to 43 ms, TTS predictor 109 to 81 ms a frame, ASR step 35 to 31 ms), the CPU level. Not merged: (1) CubeCL's kernel cache is SQLite through rusqlite 0.41 in every Burn GPU build, and with the workspace's 0.43 both link `sqlite3`, so cargo refuses the whole workspace's lock (the branch patches a local CubeCL checkout, as its Cargo.toml says); (2) CUDA's batched products are 2.5 to 4.8 times slower without autotune (embedding 16 short texts 234 to 49 a second, a label batch 35 to 103 ms), a CUDA decode step now bound by Burn's host-side dispatch (5.7 ms of GPU time in 26). BE4 holds (Vulkan's autotune still fails). The merge clears Dependabot's zip 0.6.6 (tch and torch-sys go) | The user's, 2026-12-09 |

## 5. Open points

1. The packages: whether Vulkan (about 67 MB) and CUDA (about 118 MB with LLVM) go in the default build or stay the
   operator's own, as CUDA is today (D19). Measured on Linux (§3, "B5 on Linux"): `burn-vulkan` adds 91 MiB stripped
   (23 gzipped), `burn-cuda` 142 (45). **Decided 2026-12-08 (BE5):** candle stays the engine; candle's CUDA and every
   Burn backend are build options, `burn-vulkan` recommended for AMD and Intel GPUs.
2. Burn's per-operation overhead on small inputs (12 ms against candle CUDA's 5 ms on one short query): fusion of the
   script's own chains, or more fused blocks. Measured again on Linux without autotune: an ASR decode step of about
   100 bindings 26 ms on Burn's CUDA against candle's 4, a reranked pair 41 ms against 11. **Decided 2026-12-09
   (BE8):** the bounded fix and a profile. **Done 2026-12-09:** an index tensor made from host data or by an `argmax`
   carries its values' range, so `index_select`, `gather`, `embedding` and scatter check it without a read back (a
   range out of bounds, or none, still reads, for candle's exact answer). It changed the ASR step and the reranked pair
   within their noise (26.4 ms and 39.5 ms with it, 25.8 and 42.3 without; Vulkan 35.2 ms and 89 ms either way) and
   TTS's code predictor a little (81 ms a frame against 88). The profile (nsys, Burn's CUDA at f32, M0b's `asr`) says
   why: a decode step is about 1,540 kernels and 23.9 ms of GPU time in its 26 ms, the host's launches about 3.3 ms of
   it, so it is the GPU's work, not the overhead per operation. Of the 23.9 ms, 16.2 are its 253 matrix products at
   batch 1 (64 µs each: CubeCL's tiled matmul on 32 to 96 blocks of 64 threads, reading the layers' 1.68 GB at about 104 GB/s of the
   card's ~900), 3.3 one `argmax` over the 151,936 logits, and the rest about 1,300 small kernels (norms, RoPE,
   attention's parts) of 1 to 6 µs. So Burn would catch candle's 4 ms with a matrix-vector kernel for one row and a
   faster `argmax`, not with fusion; that is CubeCL's (§6). Vulkan was timed, not profiled (the same CubeCL kernels
   through SPIR-V).
3. Metal on the Mac desktop: Burn's `metal` against candle's: measured (§3, "B5 on the Mac"): candle's is faster but
   on long batches; the Mac's builds stay candle unless the user decides otherwise.
4. `burn-cuda` and `ring`: Burn's CUDA backend links LLVM through cubecl-llvm, whose build dependency
   tracel-llvm-bundler downloads the prebuilt LLVM with ureq on rustls and `ring`, which deny.toml bans (AWS-LC is the
   one crypto library). A build-only use, not linked; `cargo deny` on the default graph is unaffected. Before a package
   takes `burn-cuda`: a narrow build-dependency exception, or a fork of the bundler on aws-lc-rs (docs/Build-Test.md,
   Forks), or the LLVM files fetched another way. Unchanged on Linux (`burn-cuda` builds there, the download at build
   time); moot while no package takes `burn-cuda` (open point 1).
5. TF32, **decided 2026-12-08 (BE3): kept.** CubeCL 0.11.4 registers tf32 for every CUDA GPU of sm_80 or newer
   (cubecl-cuda `runtime.rs`) and cubek-matmul's accelerated kernels then run every f32 product in it; there is no
   switch. Measured on the RTX 5070 Ti: the error about 7e-4 times the square root of the inner dim (unit-normal
   operands), against 3e-6 with tf32 left out of a local copy of cubecl-cuda, which made f32 products 1.4 to 3 times
   slower (a 2048 cube 0.57 ms against 0.91; bf16 0.24 ms either way) and passed every lib test. The tests' floor on
   Burn's CUDA: 2e-3 for every check (`testdata::device_tolerance`), 3e-2 absolute and 1e-2 relative where wide f32
   products are (`testdata::tf32_tolerance`), 1e-2 for the tiny models' (`tests/common` `tf32_tol`).

6. **Deserializers in Cargo.lock** (since B2's 1c73a5086), **resolved 2026-12-07 at the user's word.** moqui-core's
   `untrusted_data_is_deserialized_only_into_plain_values_and_fixed_types` refuses a lock naming one; it now passes
   each only by the Burn crates named for it: rmp-serde by burn-remote (burn-dispatch's `remote` feature, never built),
   ciborium by burn-pack, burn-cubecl-fusion and cubecl-environment, linked in every Burn build to read Burn's own files
   (packed models, the kernel cache under `<models>/.kernels`), never request data. The default build has none of them.
   `scripts/check-packages.sh` holds it there on the graph of every feature and target: rmp-serde never built,
   ciborium built by those three alone. Kept so: `ec.ml` never reaches Burn's own model formats (burn-pack, burn-store,
   its records), whose readers would then decode a script's files; weights stay safetensors and GGUF through
   `src/weights`. The models location, `.kernels` with it, is the server account's alone to write
   ([Built-In-Models, The store](../../docs/ai/Built-In-Models.md#the-store)).

## 6. Upstream

The issue texts for the user to file, none filed. CubeCL's SQLite kernel cache (2026-12-09, BE10):

> **cubecl-environment: rusqlite 0.41 conflicts with applications on a newer rusqlite**
>
> CubeCL's kernel cache uses rusqlite 0.41 (libsqlite3-sys 0.39) in every GPU build. An application whose own
> workspace uses rusqlite 0.43 (libsqlite3-sys 0.40) cannot resolve its lock at all, as both link `sqlite3`. Moving
> CubeCL's workspace dependency to 0.43 builds and passes the kernel cache's tests unchanged.

The others: Burn's fusion and zero-element operations (2026-12-07):

> **Fusion: an operation joins a pending zero-element block when its dim of 1 meets the block's 0, and its output is
> never written**
>
> Burn 0.22.1 with `fusion` on CubeCL's wgpu (seen on Vulkan, NVIDIA 595 driver and Mesa RADV, and on Metal, an M1
> Pro on macOS 27). After an operation over no elements, an operation of the same rank with a 1 where the empty one
> has 0 reads zeros or stale values:
>
> ```rust
> let d = Device::metal(DeviceKind::DefaultDevice); // or Device::vulkan(DeviceKind::DiscreteGpu(0))
> let m = Tensor::<2>::from_data(TensorData::new(vec![1f32, 2., 3., 4., 5., 6., 7., 8.], [2, 4]), &d);
> let a = Tensor::<2>::from_data(TensorData::new(vec![1f32, 2., 3., 4.], [1, 4]), &d);
> let _e = m.clone().slice([0..0, 0..4]) * 3.0;
> let r = (a.clone() * 2.0).into_data(); // [0.0, 0.0, 0.0, 0.0], not [2.0, 4.0, 6.0, 8.0]
> // the same for a + a, a.exp().log(), Tensor::full([1, 4], 5.0, &d), and zeros(0) then full([1], 5.0)
> ```
>
> The cause, as read: burn-fusion's `stream/context.rs` (around line 71) gives a dim of size 1 the relative shape id
> 0, and burn-cubecl-fusion's `engine/fuser.rs` `output_is_compatible` (around line 826) treats a new dim of 0 as a
> broadcast. So the `[1, 4]` operation is fused into the `[0, 4]` block, which launches on no threads, and its output
> is never written. A zero-element tensor made by `from_data` does not trigger it; an operation over one does. Expected:
> an operation over no elements never joins a non-empty one (or a 0 is never a broadcast of 1).
>
> Workaround used: no operation over no elements reaches Burn (empty results made from data, operations with an empty
> operand computed on the host).

Found on Linux (2026-12-08), each a summary for an issue:

**tracel-ai/burn: a flash attention kernel autotune picks cannot launch, and the error is not a fallback.** Burn
0.22.1, `burn-cuda` with `autotune`, RTX 5070 Ti. Consider an `attention` with the default scale, one query and four or
more keys (a decode step over a cache), or queries four times the keys. Autotune picks `blackbox_accelerated_*`, whose
values matmul then needs an f16 cmma instruction CUDA does not list: k = 32 after a score tile of 8×32, or k = 8 after
32×8. That fails with `Unavailable(MatmulInstructionUnavailable(TileSizeNotFound))`. `kernel::attention::attention`
degrades only `InvalidConfig` to the fallback, so the read after it fails with "Should run when selected by autotune …
No tile size is available for the problem". It happens at every autotune level. Expected: an unavailable flash kernel
degrades to the fallback, as an invalid config does, or the tuner never selects one that cannot launch on the problem.

**tracel-ai/burn: a cached matmul winner that cannot launch on another shape of its anchored bucket fails.** Burn
0.22.1, `burn-cuda`, autotune level balanced (the default). Below `full`, cubek-matmul's `MatmulAutotuneKey` anchors
m, n and k, so one winner serves a bucket of shapes. `simple_sync_mma`, benchmarked on one shape, is run on another
shape of the bucket and fails: `InvalidConfig("Too many data will be loaded, resulting in out of bounds. Try setting
vector size and number of planes so that total unit count 32 divides number of vectors in stage")`. The work after it
fails. `burn_cubecl::kernel::matmul::matmul` has no fallback. Workaround used: CUDA and Vulkan built without autotune
(BE4).

**tracel-ai/cubecl: a way to keep f32 matmul exact on CUDA.** `cubecl-cuda` registers tf32 for every GPU of sm_80
or newer, and cubek-matmul's `adjust_dtypes` then runs every f32 accelerated matmul in TF32. There is no switch, unlike
PyTorch's `allow_tf32` (off by default for matmul). Asked: a runtime config entry, or a matmul precision setting.

**tracel-ai/cubecl: matrix products of one row run at about a tenth of the memory's bandwidth** (2026-12-09). cubecl
0.11.4, cubek-matmul 0.3.1, `burn-cuda` (no autotune), RTX 5070 Ti, f32. A decode step of a 0.6B transformer (one token,
`[1, 1024] × [1024, n]` products) launches `matmul_entry_*` on grids of 32 to 96 blocks of 64 threads; each takes about
64 µs, reading its weights at about 104 GB/s, where a matrix-vector kernel is bound by the card's ~900 GB/s (candle's
cuBLAS step is 4 ms against Burn's 26). An `argmax` over 151,936 f32 logits takes 3.25 ms. Asked: a matrix-vector path
when one side has a row (or a few), and a parallel `argmax`.

**tracel-ai/cubecl: f64 transcendental operations on wgpu's Vulkan.** Through SPIR-V, f64 `log`, `sin`, `cos`, `tanh`,
`powf` (and GELU's tanh) are emitted as GLSL.std.450 instructions, which are defined for 16- and 32-bit floats only.
NVIDIA's shader compiler (driver 595) dies on them with SIGILL inside `create_compute_pipeline`, killing the process.
f64 `exp` runs, but at f32 precision. Expected: f64 reported unsupported for these on Vulkan, or lowered another way.

## 7. The Linux legs

Run 2026-12-08 on the Ryzen 9 9900X and the RTX 5070 Ti (CUDA device 0 and Vulkan's first discrete GPU, with
`CUDA_DEVICE_ORDER=PCI_BUS_ID`), at a95e9be64 and after. What ran and passed:

- `clippy -D warnings` on moqui-ml with `burn`, `burn-vulkan`, `burn-cuda` and both; `cargo lint`, `cargo lint-min`.
- The lib tests: candle 163; Burn's Flex, Vulkan and CUDA 178 each (the fusion guard's tests on Vulkan, where the bug
  was found; the fifty-step memory test on both GPUs). `MOQUI_ML_TEST_ENGINE=burn MOQUI_ML_TEST_DEVICE=vulkan|cuda
  cargo test -p moqui-ml --features burn-vulkan,burn-cuda --lib`.
- The tiny model tests (`--test qwen3_text`, `qwen3_asr`, `qwen3_tts`, `qwen3_audio_libs`) and `kernel_cache` on Flex,
  Vulkan and CUDA, and on candle.
- The real models (release, `-- --ignored --nocapture --exact`, one per process): embedding (lowest cosine 0.99977 at
  CUDA bf16, 0.999995 at Vulkan f16), reranker, ASR (the words spoken on every device) and the codec on every device of
  the build; TTS's logits and speech on Flex and Vulkan f32, its logits on CUDA f32 and bf16 alone (TF32: greedy
  frames diverge after a few; not held to the strict bounds).
- M0b (§3, "B5 on Linux"): its tests are `embedding`, `rerank`, `asr`, `tts`.

What the legs changed: f64 off Vulkan (NVIDIA's shader compiler dies on CubeCL's f64 transcendental operations);
BE3 (TF32 kept, the tests' tolerances); BE4 (no autotune on CUDA and Vulkan); attention's separate kernels with the
queries scaled first; `testdata::half_dtype` for a GPU without bf16.

After the legs (each marked done, fixed or open):

- **Done 2026-12-09: TTS at f16** (BE6) gave NaN or infinite logits in the code predictor on Vulkan (its one half
  precision; not the attention's QK^T, checked with the queries scaled first). Candle's CUDA at f16 gives NaN too, so
  it is the model, not Burn: `qwen3_tts.js` loads at f32 when f16 is asked for, with a warning (tiny test
  `f16_is_loaded_at_f32`), and no issue goes upstream.
- **Done 2026-12-09: TTS on Burn's CUDA at bf16** (BE7) spoke the real test's sentence for 9.8 s where 3 to 8 are
  expected. Over six seeds it spoke 6.24 to 9.76 s (four past 8 s), longer than f32's 5.60 to 7.92 s with every
  seed, while candle's CUDA at bf16 spoke 6.08 to 7.20 s: bf16 with TF32's products drifts the talker. With no dtype
  set, `qwen3_tts.js` loads at f32 on Burn's CUDA (a CUDA device that compiles its kernels at run time); the speak
  test takes `MOQUI_ML_TEST_SEED`. Candle's CUDA (a `cuda` build) is among the real tests' devices now: f32 matches the
  reference exactly (384/384, greedy 23/23), bf16 agrees 355/384, so the bf16 bound is 92% (Metal's 368 and 363).
- **Partly fixed 2026-12-09: admission's estimate of what a load holds.** On a CPU it now counts what is held
  (`store::need::HeldOn`: candle's CPU with `quantize` at 8 bits for linear weights and the file's dtype for held
  tables, Burn's Flex dense at f32; a tied head counted twice; a catalog file's `only` and `quantize: false`).
  **Still open:** on a GPU the need is the file's dtype, so where the weights load at f32 instead (TTS on Burn's CUDA
  with no dtype, f16 asked of TTS, any model on NVIDIA's Vulkan without bf16) it is about half the load (TTS 1.8 GB
  against 3.6 GB); and the rules are conventions (table names, tied heads), so a script holding weights otherwise is
  misjudged.
- **Fixed 2026-12-08: a session's worker outlived it.** `Session` and `Engine` dropped without waiting for the worker,
  still on the GPU at process exit (NVIDIA's Vulkan driver segfaulted; CUDA's server thread panicked), and a second
  engine loaded beside the first one's weights (the real TTS speak test ran the 16 GB GPU out of memory). Now
  `Engine::shutdown`, and dropping the last engine handle when no caller holds a session, waits for the session
  threads (at most twice the stop grace); the server's stop shuts its engine down so (`moqui_llm::stop`, after the
  listeners); and a thread that ends gives its device's free pool pages back (`Device::release_memory`; CubeCL kept
  them for the ended thread's stream). The tiny TTS tests exit cleanly on Vulkan; the speak test's GPU
  memory stays at 5 to 8 GB across its engines.
- **An integrated GPU** (the Ryzen's own Radeon, 2 compute units, Mesa's RADV): the lib and tiny model tests pass on it
  (the fusion guard on RADV too); the real embedder matches the reference but at 1.1 texts/s (f32) and 2.6 (f16)
  against Flex's 9, and ASR at f32 lost the device (its weights past the GPU's 2 GB). So `auto` keeps to a discrete
  GPU (BE5).
- **Done 2026-12-09 (BE9): the test recordings.** `target/ml-ref/audio` was lost on both machines. The reading is now
  a public domain LibriVox sentence with numbers in it (`testdata/audio/fogg16k.wav`, 9.7 s, cut where the reference's
  greedy decode has its widest smallest margin, 0.37 logits, so the exact-token check holds on every device), and
  `tts_ryan.wav` is made again; both are committed with their `NOTICE` and `testdata/gen/recordings.py`, and every
  reference and the Opus copy are made from them. The mel features' check is a regular test now. **Found with the
  longer reading:** `qwen_asr`'s audio encoder windows its attention (`n_window_infer`, 800 frames) only on flash attention; on the CPU
  it attends across the whole input, so the references of audio over 8 s were not the model as served, where
  `lib/audio_encoder.js` windows as flash attention does. The gen scripts now give the CPU reference the windows
  (`common.window_audio_encoder`). The real encoder, ASR and transcription tests pass on candle's CPU and on Burn's
  Flex, Vulkan and CUDA (the encoder's bounds widened for TF32 there, BE3), and M6's acceptance test passes alone on the
  new reading. The reference environment's versions: torch 2.15, transformers 4.57.6, qwen-asr 0.0.6, qwen-tts 0.1.1.
  M0b's ASR on the CPU with it: RTF 0.237 (0.213 on the minute), a step 41 ms, the turn's final 1,363 ms
  after its end, partials 815 ms on average.

Checks at the end: `scripts/check-packages.sh` with nvcc on `PATH` passes (`burn-cuda` and candle's `cuda` linted);
`./moq test-framework` passes but `cargo test --workspace`, whose failures with `--no-fail-fast` are moqui-client's
`app_workspaces` (moqui-client-tauri's lock, toml 1.2.1 against 1.2.3, so before this work), moqui-drivers' backup round
trip (another test's `.backup.lock`; passes alone twice) and moqui-host's xmpp (passes alone), as on the Mac.
