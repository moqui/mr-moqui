# What upstream candle has for us

Status 2026-12-13: a survey of huggingface/candle's open pull requests (529, about 360 of them touched since June
2026) and branches, for what serves our use cases and platforms:
- the server, desktop and phone CPUs (x86-64 and arm64);
- CUDA, Vulkan and Metal;
- Android;
- later, more selected models, vision and image generation.

Our fork ([Build-Test, Forks](../docs/Build-Test.md#forks)) merges upstream's `main` as it moves. It holds every
upstream commit as of e3e84bdd (2026-12-12), so everything here is unmerged work.

This is a watch list, not a plan of work. An item is taken into the fork when the work it serves comes up:
- a cherry-pick where it applies cleanly;
- a port where the fork has moved;
- a reading where it is only a reference.

Each taken item is checked as the fork's own changes are. "Fork:" notes what the fork already has.

## Take soon: correctness on our targets

- **#4128, NEON SDOT behind a runtime check.** The fork's `quantized/neon.rs` issues `sdot` with no check for the
  CPU's DotProd feature. On arm64 cores without it (Cortex-A53, A72 and A73: older Android phones, a Raspberry Pi 4)
  that is a SIGILL. Phones run speech on the CPU by default (D44), so this is a crash on real devices. The PR
  dispatches on the cached feature flag and falls back to plain NEON.
- **#3870, CUDA i16 and i32 casts.** The facade widens integer ids through the host because candle's GPUs lack these
  (`moqui-ml/src/tensor/mod.rs`, `gpu_lacks`, `layout::candle_ids`). With them, that round trip goes.
- **#3912, `QTensor::quantize` of an offset view.** The upstream bug noted in Qwen4-Local §4's gotchas. Check whether
  the fork worked around it or fixed it.
- **Quantizers:** #4007 (round half to even, as ggml does) and #4130 (constant sub-blocks of Q2_K, Q4_K and Q5_K
  quantized to zero). They matter where we quantize at load time.
- **Accuracy, matching the user's preference for f32 accumulation:**
  - #3717: f16 and bf16 reductions accumulate in f32;
  - #4212: half-precision softmax in f32 on the CPU;
  - #4181: f16 matmul accumulates in f32 on aarch64;
  - #4169: NEON bf16 rounding;
  - #4057: the CPU RMSNorm scale in f32.
- **CUDA edge cases:** #4229 (zero-sized workloads), #4228 (padded leading dimensions in gemm), #4227 (QMatMul on
  non-contiguous inputs).
- **Loading untrusted files.** Hand-added models are downloaded files. The helper's confinement limits what a bad file
  can do, but a panic or an unbounded allocation still takes the helper down. The PRs: #4239 and #4186 (duplicate
  keys and names), #3963, #3840, #3712, #3583, #3970, #3876 and #4117 (GGUF and GGML bounds and overflow), #3965 and
  #4242 (safetensors). Several overlap, so take the newest of each kind.
- **Metal correctness, for the agent doing Metal:**
  - #4238: in-flight encoders forgotten at a sync;
  - #4237: residency set updates racing;
  - #4235: sort of rows over 1,024 columns, which a vocabulary's top-k is;
  - #4236: the SDPA mask with a single query;
  - #4191: random generation races;
  - #3851, #3197 and #3755: the buffer pool's bounds and the autorelease leak.

## Speed on our targets

- **Weights mapped, not copied.**
  - #4061 maps a GGUF's quantized tensors on the CPU instead of copying them into anonymous memory, which today
    doubles the resident cost while the file is in the page cache. That touches Qwen4's CPU experts (8.7 GB on the
    reference box), and every small model on a desktop or phone.
  - #3785 (with #4108) makes a Metal buffer of the mapped file with no copy. On unified memory (the 32 GB M1 Pro,
    [Qwen4-Metal](Qwen4-Metal.md)), that is the difference between holding the weights once and holding them twice.
  - Fork: neither.
- **arm64 CPU kernels** (Android, arm64 Linux, a Mac's CPU path). All are ports of llama.cpp's kernels:
  - #3723: Q8_0 SDOT gemm and gemv, 1.3 to 1.9 times;
  - #3667: a Q4_K prefill kernel and a packed Q6_K;
  - #4147: Q5_0;
  - #3664 to #3668: an f16 KV cache in the CPU flash attention, fused RoPE, and the barrier pool for elementwise ops.

  Fork: some of #3643's repack layouts (`BlockQ8_0x4`, `Q6Kx8`) are in, so diff before porting.
- **x86:** #4247 (AVX2 `vec_dot` unrolled for Q4_K and Q4_0), #4104 (transposed weights for CPU `Linear`), #4224
  (sums over inner dimensions). Compare with the fork's own AVX2 work (Qwen4-Local §4) before taking any.
- **Gated DeltaNet:**
  - #3906: chunked-scan prefill kernels, Metal only;
  - #3897: fused Metal decode kernels;
  - #3890: CUDA delta rule kernels.

  The fork has its own CUDA and Vulkan GDN. On Metal these are for the Metal agent to compare with. Chunked GDN on
  CUDA was assessed and deferred (Qwen4-Local §4), and #3906 shows a chunked form.
- **Metal products:** #3797 (routed MoE `mm_id` and `mv_id`; part of it is merged upstream), #4156 (Q4_0 and Q8_0
  tiles for 4 to 16 rows), #3898 (mat-vec for up to 8 rows), #4056 (a 64-token tile), #4099 (bias in the GEMM
  epilogue).
- **CUDA:**
  - #3525: peer access between cards. Our split goes through the host because cudarc's peer copy was not ordered, and
    GeForce cards mostly lack P2P. It may matter for a workgroup's professional cards.
  - #4170: cuDNN algorithm caching, for the convolutions of vision and image models.

## New capabilities, for later models

- **Quantized formats.**
  - MXFP4: #3899 (GGUF type 39, CPU only, bit-exact with llama.cpp) and #3391 (gpt-oss).
  - FP8: #3844 (a native CUDA FP8 matmul), #4160 (FP8 storage on the `microfloat` crate) and #3895, #3911 and #4118
    (fixes). These serve the FP8 parts of [Qwen4-Local](Qwen4-Local.md) §7's QV5 and QV6.
- **Vision.**
  - #4069: LFM2-VL.
  - Qwen3-VL: #3518, #4124 and #3914 fix it, and Qwen4's `mmproj` follows its shape.
  - #3537 and #3806: Conv3d. Qwen3-VL's patch embedding uses a split-Conv2d workaround today.
  - #3772: LightOnOCR-2-1B, for the OCR in [Future-Plans](Future-Plans.md#machine-learning).
  - #4087: CLIP configs, for photo search.
  - #3966: SAM 2.
  - candle-transformers already has CLIP, SigLIP, PaliGemma and Qwen3-VL to read from.
- **Image generation.** candle-transformers has FLUX, Stable Diffusion, Würstchen and Z-Image. The PRs: #3798 (flash
  attention for Z-Image), and #3842, #3841, #4107 and #3843 (Stable Diffusion and Würstchen fixes).
- **Speech:** #4223 (Cohere Transcribe 2.0) and #3030 (Voxtral, a draft), as alternatives to measure against
  Qwen3-ASR.
- **Small and edge models:** #4026 and #3910 (LFM2.5, including the 8B-A1B MoE), #3932, #3968 and #3608 (Gemma 4),
  #4198 (MiniCPM).
- **Caches and sampling:** #3577 (an int8 KV cache that keeps the attention sinks at full precision), #3768 (a paged
  KV cache, draft), #3731, #4121 and #4250 (min-p, penalties, top-p). Our own engine has most of this, so these are
  for reading.

## Backends and direction (watch)

- **`wax` (branch, Ivar Flakstad, the Metal maintainer, active 2026-12-11).**
  - A tile IR compatible with NVIDIA's CUDA Tile IR. Kernels are written in the cuTile Rust DSL and lowered straight to
    Metal AIR bitcode, with no Metal compiler; it has GEMMs, SDPA, RoPE and RMSNorm so far.
  - If it gains a PTX or SPIR-V lowering, a fused op could be written once instead of in CUDA, GLSL and MSL. Our
    fused ops cost us three ports each today.
- **#3467, the lazy backend (draft, the same maintainer).** It captures ops instead of running them one at a time,
  which is the ground for fusion and CUDA graphs (the deferred lever of about 1.6 ms a token, Qwen4-Local §4). The
  upstream branches `lazy-backend` and `v2` (backend-generic storage) go with it.
- **Other GPU backends.**
  - #3974: Intel GPUs through SYCL.
  - #3801 and #3424: AMD through ROCm.

  We chose Vulkan for both vendors ([Candle-Vulkan](Candle-Vulkan.md) VK1). ROCm is worth a second look only if V7's
  AMD results fall short on a workgroup's AMD cards.
- **#3379, wgpu (WebGPU).** For the browser. Not a target now.
- **#3916, CUDA loaded at run time** (cudarc's `dynamic-loading`). One binary would run with or without CUDA
  installed, which bears on whether the CUDA helper stays a download of its own (Candle-Vulkan §6, RH5).
- **Older NVIDIA cards:** #3494 (Pascal, sm_60) and #2704 (BF16 before Ampere), for a workgroup's second-hand
  servers (P40, T4, V100). The user, 2026-12-13: supported on request, by demand among Moqui's users. Worth noting and
  tracking, but not a priority now. The CUDA helper builds for Ampere (sm_80) and later until then.

## Implementation notes

The user, 2026-12-13: do the first four now (A to D). The rest are notes for vision and image generation later.

"Clean" and "conflicts" below are from `git merge-tree` of each PR's head against the fork's `main` at 9d9d518f.
Cherry-picks keep the upstream author and add `-x`. Each batch is a branch in the fork, merged after review, as the
Vulkan phases were. The pin then moves in the four manifests ([Qwen4-Local](Qwen4-Local.md) §4, the fork's
gotchas).

### A. NEON SDOT behind a runtime check (#4128)

- It cherry-picks clean (`quantized/neon.rs`, a test). It keeps each SDOT helper behind `target_feature`, and
  dispatches on `cpu::features::get().dotprod`, falling back to widening multiplies and pairwise adds.
- Go past the PR: every `#[target_feature(enable = "dotprod")]` or `"i8mm"` function in the fork must be reached only
  behind a runtime check. That includes `repack.rs`'s packed aarch64 kernels, which came in with #3643, and the fork's
  own MoE paths on aarch64.
- Checks:
  - here, `cargo clippy --target aarch64-linux-android` with NDK 30;
  - on an arm64 machine, the PR's `quantized_dotprod_fallback` test, which calls the fallback directly, so it runs on
    a CPU that has DotProd too (the Mac);
  - a device without DotProd (a Cortex-A53, A72 or A73 phone, or qemu with `-cpu cortex-a72`), for the real dispatch.
  - The last two are in [Testing-Needed](Testing-Needed.md).

### B. Weights mapped, not copied (#4061, #3785, #4108)

- **CPU (#4061, conflicts).** The fork's `quantized/mod.rs` and `gguf_file.rs` have moved (the IQ types, the repacks,
  the MoE paths), so this is a port:
  - `QStorage::from_mapped` holds an `Arc<Mmap>` window, read-only, and `Content::from_mmap` and
    `TensorInfo::read_mapped` carry it through the GGUF reader. Our loader (`moqui-ml/src/weights`, the GGUF path)
    maps the file for CPU tensors. A GPU tensor still copies, since its upload needs the bytes.
  - *The repacks.* The x86 VNNI tiles and the aarch64 packs are built beside the blocks at the first multiply and stay
    anonymous memory. The blocks themselves become file-backed and can be evicted.
  - Check whether `moe_x86`'s expert-major layout copies the experts. If it does, Qwen4's CPU experts gain nothing until
    it reads the mapped blocks.
  - The engram is already read by row, and does not change.
  - *Admission* (`store/need.rs`) counts the mapped blocks as file pages, not as the load's own memory. The tiles stay
    counted.
  - *A file replaced while mapped* faults with SIGBUS. The store writes a new file beside the old and renames it, and
    never truncates or rewrites in place; check that the store does, and that `remove` waits for the model to unload.
  - *First touch.* Pages fault in at the first use, not at load. Measure the first token's time: `MAP_POPULATE` or
    `madvise(WILLNEED)` for a small model, lazy paging for a large one.
  - The helper's Landlock read access already covers mapping the files.
- **Metal (#3785 and #4108, conflicts; on the Mac).** `newBufferWithBytesNoCopy` makes a Metal buffer of the mapped
  file.
  - Base and length must be page-aligned (16 KB on Apple Silicon), so map the tensor-data region once, as one buffer,
    with each tensor an offset into it.
  - Port it with the agent doing Metal, since `quantized/metal.rs` is theirs too.
- **Measure:**
  - the helper's resident memory with Qwen3-4B on the CPU, and Qwen4 with CPU experts, before and after;
  - on the M1 Pro, the UD-IQ4_NL load's total memory ([Qwen4-Metal](Qwen4-Metal.md)).

### C. arm64 CPU kernels

- The fork already has #3643's packs (`Q4Kx8`, `Q6Kx8`, `Q8_0x4` in `repack.rs`) and #4000's decode fix. So #3723
  (Q8_0 SDOT gemm and gemv) and #3667 (Q4_K lane=row prefill, packed Q6_K) conflict because they are partly in. Diff
  each against `repack.rs` and `neon.rs`, and port only what is missing.
- Clean: #4147 (Q5_0 on aarch64), #4181 (f16 matmul accumulating in f32 on aarch64), #4169 (NEON bf16 rounding).
- #3665 (an f16 KV cache in candle-nn's CPU flash attention) is clean, but our attention is our own: read it, and take
  the f16 KV idea where our CPU attention would use it.
- #3666 is a fused RoPE in candle-transformers' `quantized_qwen3`, which we do not run. Read it only.
- #3664 and #3668 (elementwise ops over the barrier pool) conflict with the fork's parallel CPU ops (f4c0c39e). Take
  only what the fork lacks.
- Every new kernel goes behind the runtime checks of A.
- Checks:
  - each kernel against the scalar dot product in unit tests;
  - `chat`'s `timings_of_the_real_ggufs` and the ASR and TTS real tests on the M1 Pro's CPU and on an Android phone,
    before and after.
  - Both are in [Testing-Needed](Testing-Needed.md). Here: clippy for `aarch64-linux-android`.

### D. Correctness

- **Clean cherry-picks:**
  - numerics: #3717, #4212 and #4057;
  - quantizers: #3912, #4007 and #4130;
  - CUDA: #4228 and #4227;
  - loading: #4239 (#4186 is the same fix, so take one), #3963, #3840, #3712, #3970, #3876 and #4117;
  - safetensors: #3965.
- **Ports (conflicts):**
  - #3870, the CUDA i16 and i32 casts: the fork's `cast.cu` has moved. Then drop the facade's host widening where only
    a cast or a fill was missing (`moqui-ml/src/tensor/mod.rs`, `gpu_lacks`, `layout::candle_ids`). The fork's Vulkan
    backend has its own integer casts, so `gpu_lacks` may go for both GPUs.
  - #4229: zero-sized CUDA workloads.
  - #3583: GGUF bounds. It may be covered by #3712, so check before porting.
  - #4242: safetensors serialization.
- **Numerics move numbers.** f32 accumulation can shift the real-model tests' expected values: the embedder, the
  reranker, ASR and the chat agreements. Rerun them on the CPU and CUDA, and re-record a value only with its cause
  named.
- **Metal (on the Mac).**
  - Clean: #4238, #4237, #4235, #4236, #4191 and #3755.
  - Conflicts: #3851 and #3197.
  - Cherry-pick them onto a fork branch (`upstream/metal-fixes`), not onto `main`, since nothing Metal builds here.
    Build, test and merge them on the Mac, with the agent doing Metal ([Testing-Needed](Testing-Needed.md)).

### Later: vision and image generation

- **Formats.** MXFP4 (#3899, CPU only so far) and the FP8 group (#3844, #4160 and the fixes) go with
  [Qwen4-Local](Qwen4-Local.md) §7's QV5 and QV6, and with gpt-oss if it is ever a catalog model (#3391).
- **Vision.**
  - Qwen4's own vision tower is the `mmproj` beside its GGUFs (mmproj-F32 is on disk). It follows Qwen3-VL's shape:
    take #3537's real Conv3d over the split-Conv2d workaround, and #3518, #4124 and #3914's fixes as references.
  - A small vision-language model for phones: LFM2-VL (#4069).
  - OCR: LightOnOCR-2-1B (#3772).
  - mr-home's photo search: CLIP or SigLIP (#4087; both are in candle-transformers).
  - SAM 2 (#3966) is lower: segmentation has no use case yet.
- **Image generation.**
  - candle-transformers' FLUX, Stable Diffusion and Z-Image are references. Our engine runs model scripts over
    `ec.ml`, so the work is the ops on each device: conv2d and group norm, attention at image sizes, the VAE.
  - Vulkan's convolution speed is unmeasured.
  - CUDA convolutions gain from #4170's cuDNN algorithm caching, and Z-Image from #3798.
  - Check each model's weight licence before it is offered: a catalog entry shows the weights' licence before a download
    ([Built-In-Models](../docs/ai/Built-In-Models.md), `licence`), and some are non-commercial (FLUX.1-dev).

## Training (not ours to follow)

Upstream's training path is maturing:
- backward passes for the fused ops: #4059, #3823, #3613, #3612 and #3724;
- AdamW checkpoints: #3819;
- fixes to bf16 cross-entropy (#4206) and to RmsNorm's gradients (#4207);
- cuDNN backprop: #3905.

By the strategy in [Future-Plans, Machine learning](Future-Plans.md#machine-learning), we leave training to Unsloth and
other specialists, and none of this is tracked.
