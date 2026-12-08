# The built-in engine on Burn

Status 2026-12-07: B1 done (c3ba1bf2b); B2 done, its last fix finished and checked on Metal (§3, "Where B2
stopped"); B2m (Burn on Metal, the user's choice) done; B3 and B4 done on Flex and Metal; B5's Mac numbers in (§3, "B5 on the Mac"), the Linux numbers and the decision
open on the Mac (Flex and Metal), with the
Linux legs (CUDA, Vulkan) left to an agent there (§7). The user's direction after the Burn spike ([Machine-Learning §8](Machine-Learning.md#8-burn-spike)):
put `ec.ml` on Burn and see whether it can run every model type the engine has (embedding, reranking, speech to text,
text to speech), with the GPUs a higher priority than quantized LLMs on the CPU (slower there is an accepted trade).
Burn becomes the engine, and candle goes, if it runs them as well; candle stays as the light default otherwise.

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
| B3 | **Done 2026-12-07** (on the Mac: Flex and Metal): the lib tests' inputs and fixtures on the test device (`testdata::tensor`, `on_test_device`; references on candle's CPU; candle's own CPU paths checked on candle alone), a per-device tolerance (`testdata::device_tolerance`: Burn's CUDA at 2e-3 for TF32, to confirm on Linux); `Tensor::slice_assign` (a value: candle writes in place, Burn in the same buffer when the cache holds it alone) for the key/value cache and conv's blocks, the KV-cache skips gone (a failed append empties the cache rather than lose a buffer); a GGUF on Burn dequantized at load, every tensor at one dtype (f32 on Flex, bf16 or f16 on a GPU); on Burn `conv1d` is Burn's own and attention Burn's own where it gives ours (f32/f64, no mask, causal bottom right with no row masked whole, grouped heads repeated; the default scale lets CubeCL use its fused kernel); `linear` takes a vector on every path. Lib tests: candle 162, Flex 177, Metal 177. Open: a key/value view a script holds makes Burn copy the cache's buffer on the next append (B5 measures it); attention's grouped heads are copied on Burn (B5) | The fused blocks and the weights on Burn: attention, linear (and GGUF dequantized), decoder layer, RoPE, norms, softmax, KV cache, conv, LSTM, interpolate, pad, snake, einsum, sampling; safetensors and the cache | `src/ops/*_tests.rs` and `src/weights/` tests pass on Burn (Flex), within each test's tolerance |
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

## 5. Open points

1. The packages: whether Vulkan (about 67 MB) and CUDA (about 118 MB with LLVM) go in the default build or stay the
   operator's own, as CUDA is today (D19).
2. Burn's per-operation overhead on small inputs (12 ms against candle CUDA's 5 ms on one short query): fusion of the
   script's own chains, or more fused blocks.
3. Metal on the Mac desktop: Burn's `metal` against candle's: measured (§3, "B5 on the Mac"): candle's is faster but
   on long batches; the Mac's builds stay candle unless the user decides otherwise.
4. `burn-cuda` and `ring`: Burn's CUDA backend links LLVM through cubecl-llvm, whose build dependency
   tracel-llvm-bundler downloads the prebuilt LLVM with ureq on rustls and `ring`, which deny.toml bans (AWS-LC is the
   one crypto library). A build-only use, not linked; `cargo deny` on the default graph is unaffected. Before a package
   takes `burn-cuda`: a narrow build-dependency exception, or a fork of the bundler on aws-lc-rs (docs/Build-Test.md,
   Forks), or the LLVM files fetched another way.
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
   ([Built-In-Models, The store](../docs/ai/Built-In-Models.md#the-store)).

## 6. Upstream: Burn's fusion and zero-element operations

The issue text for tracel-ai/burn, for the user to file:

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

## 7. The Linux legs

B2 to B5 are built and tested on the Mac (Flex and Metal). An agent on the Linux machine (Ryzen 9 9900X, RTX 5070 Ti)
runs what the Mac cannot. Pull first (`./moq git pull`). Unverified until it does:

- The `burn-vulkan` and `burn-cuda` builds of B3 to B5's code: the Mac has no Vulkan SDK or nvcc, so only `burn` and
  `burn-metal` were built here. Start with `scripts/check-packages.sh` (nvcc on `PATH`), which lints both.
- Burn's own attention on CUDA and Vulkan: with the default scale CubeCL may take its fused (flash) kernel, which
  computes in half precision fragments even for f32; if the attention fixtures miss 1e-5 there, widen
  `testdata::device_tolerance` for that device rather than the tests.
- The Vulkan fusion bug's fix where it was found (the B2 tests below), and the KV cache's in-place write on CubeCL's
  CUDA and Vulkan (the fifty-step memory test, `js::memory_tests`).

The legs, by phase:

- B2: the fusion tests on Vulkan, where the bug was found, and on CUDA:
  `MOQUI_ML_TEST_ENGINE=burn MOQUI_ML_TEST_DEVICE=vulkan cargo test -p moqui-ml --features burn-vulkan --lib`, and with
  `cuda` and `--features burn-cuda` (`PATH` holding nvcc's directory). On CUDA the 26 TF32 cases of
  `every_operation_matches_pytorch` are expected to miss 1e-4 (open point 5) until B3's per-device tolerance.
- B3: the same lib tests on Vulkan and CUDA (every `src/ops`, `src/weights` and `src/tensor` test now runs on the test
  device). On CUDA, `testdata::device_tolerance` widens f32 to 2e-3 for TF32: tighten it to what the cases need, or
  find CubeCL's switch for exact f32. On NVIDIA's Vulkan (no bf16) a GGUF dequantizes to f16.
- B4: the tiny model tests (`--test qwen3_text`, `qwen3_asr`, `qwen3_tts`, `qwen3_audio_libs`) with
  `MOQUI_ML_TEST_ENGINE=burn MOQUI_ML_TEST_DEVICE=vulkan` (and `cuda`), and the real models with `-- --ignored
  --nocapture` (each test runs every device of the build: Flex, Vulkan f32 and f16, CUDA f32 and bf16;
  `MOQUI_ML_TEST_DEVICE` keeps one GPU's); `tests/kernel_cache.rs` with `MOQUI_ML_TEST_DEVICE=vulkan`. CUDA f32 is not
  held to the strict bounds (TF32). The audio libraries' encoder needs `target/ml-ref/audio/fox16k.wav`
  (`testdata/gen/audio.py --real`).
- B5: M0b on the Ryzen and the RTX 5070 Ti, as on the Mac (`tests/m0b.rs`, release, one model per process under
  `/usr/bin/time -v`): candle CPU and CUDA f32/bf16 (candle CUDA needs a toolkit the driver accepts), Burn Flex, CUDA
  f32/bf16, Vulkan f32/f16 (`MOQUI_ML_TEST_ENGINE`, `MOQUI_ML_TEST_DEVICE`, `MOQUI_M0B_DTYPE`; run each GPU twice and
  keep the second, CubeCL's cache warm), the cold start with `target/environment` emptied, and the release package's
  size with `burn-vulkan` and `burn-cuda`; then the table beside the Mac's and §5's open points 1, 2, 4 and 5 for the
  user.
- `scripts/check-packages.sh` with nvcc on `PATH` (it lints `burn-cuda` there).

