# Vulkan on candle

Status 2026-12-12: V0 done and the decisions made (§5, VK1 to VK5); V1 is next. The user's goal that day was Vulkan on candle, not on Burn: one GPU path for AMD, Intel
and other GPUs, and for NVIDIA without the CUDA toolkit, small enough to be in the default build. Metal stays the
default on macOS, and CUDA stays a build option for NVIDIA. As with CUDA ([Qwen4-Local](Qwen4-Local.md) S3), the work
goes until speed is roughly level with llama.cpp's Vulkan backend on the same device; more tuning comes after 0.1.0.
Burn's build options stay in the code, out of the packages and the default checks, while Burn matures
([ML-Burn-Engine](ML-Burn-Engine.md)).

## 1. What exists

**Upstream candle** has no Vulkan backend. Issues #1810 and #3985 ask for one. Three pull requests are open, and none
is near a merge:

- **#4110** (amejia1, opened 2026-11-12, about 51k lines in 428 files): `candle-vulkan-kernels` in Slang, compiled by
  `slangc` at build time; `ash` at a git revision of its master and a fork of `gpu-allocator`; every candle op across
  the dtypes (casts, conv, pooling, upsampling, scatter and gather), quantized GEMMs for the llama.cpp types with
  decode and prompt forms, routed MoE GEMMs, DP4A for Q8_0, and cooperative-matrix GEMMs at f16 and bf16. It is tested
  on RADV only.
  - A maintainer (DrJesseGlass, 2026-11-18) said it cannot be reviewed as one piece, and that its dependencies (then
    vendored forks of `vulkano` and `ash`) block a release. The author is splitting it into smaller PRs and building
    the Slang toolchain from source (`shader-slang-dev` with `vendored`).
  - A user's Intel iGPU failed on a shader's Float64 capability.
- **#4217** (nglmercer, 2026-12-06, 3k lines): the first stage of a series.
  - `ash` 0.38 from crates.io, loaded at run time, with `naga` compiling GLSL and WGSL at run time.
  - Host-visible buffers, aimed at integrated GPUs.
  - f32 proof kernels, with a counted CPU round trip for every other op.
  - A lavapipe CI job. Quantized storage is a later stage, still in the author's fork.
  - No review yet.
- **#3379** (wgpu, 2026-02, 54k lines): WGSL, aimed at the browser.

**llama.cpp's Vulkan backend** (`ggml-vulkan`, MIT) is itself the target we measure against.
- **Code.** About 19k lines of host C++ and 29k of GLSL in 207 shader files, compiled by `glslc` through its
  generator (`vulkan-shaders-gen`).
- **Qwen4's ops.** It has shaders for them: `gated_delta_net` (with cooperative-matrix forms), sparse flash attention
  (`flash_attn_sparse_compact`), `topk_argsort` and `top_k_mask`, `mul_mat_id` for the experts, and RoPE and the
  norms.
- **Matrix products.** Quantized `mul_mat_vec` and `mul_mm` with integer dot products, `VK_KHR_cooperative_matrix`
  and NVIDIA's `cooperative_matrix2`.
- **Tuning.** Per-vendor settings: subgroup sizes and tile shapes for AMD, Intel and NVIDIA.

**Burn's Vulkan** (CubeCL) is in our engine today as `moqui-ml-helper-vulkan`.
- It adds 91 MiB stripped to the helper.
- On decode loops, candle's CUDA was 5 to 8 times faster than Burn ([ML-Burn-Engine](ML-Burn-Engine.md) §3).
- Qwen4 runs only on candle, so Burn's Vulkan cannot run it at all.

**This box** has three Vulkan devices: NVIDIA's driver on both cards, and RADV on the 9900X's integrated GPU
(Vulkan 1.4). The last is a real AMD device for correctness checks. Discrete AMD and Intel cards are the user's to
test on.

## 2. Baselines (V0)

llama.cpp's Vulkan build (`3p_other/llama.cpp/build-vulkan`, built 2026-12-12 at e43fe3b with `glslc` unpacked from
Ubuntu's package) against its CUDA build at the same commit. Measured with `llama-bench -p 512 -n 128 -r 3 -t 12`, in
tokens a second.

| Model, device | CUDA prompt | CUDA decode | Vulkan prompt | Vulkan decode |
|---|---|---|---|---|
| Qwen3-4B Q4_K_M, 5070 Ti | 13,222 | 239.2 | 10,433 | 237.9 |
| Qwen3-4B Q4_K_M, 5060 Ti | 7,105 | 135.0 | 5,108 | 134.5 |
| Qwen3-4B Q4_K_M, 9900X iGPU (RADV, 2 CUs) | | | 87 | 9.8 |
| Qwen3-4B Q4_K_M, the CPU alone (12 threads) | 389 | 25.4 | | |
| Qwen4 UD-Q4_K_XL, both cards (`-ngl 99`) | 3,345 | 112.8 | 2,738 | 92.2 |
| Qwen4 UD-Q4_K_XL, 5070 Ti, 19 layers' experts on the CPU (`-ncmoe 19`) | 1,046 | 90.8 | 945 | 66.7 |

- **NVIDIA.** On one card, Vulkan decodes as fast as CUDA, and its prompts run at 72% to 79% of CUDA's. Across both
  cards it reaches 82% on both prompt and decode. With experts on the CPU, Vulkan's decode drops to 73% of CUDA's,
  which points at the host-device traffic. On NVIDIA, then, a Vulkan build gives most of CUDA's speed.
- **Load.** The machine was shared during these runs (load about 3.5), so the CPU-expert rows have some noise.
- **Targets.** For our candle Vulkan, the targets are the Vulkan columns. Our candle CUDA is at about 3,650 and 106
  split ([Qwen4-Local](Qwen4-Local.md) S3).
- **The 9900X's iGPU** is too small to help: it decodes at 9.8 tok/s, against the CPU's 25.4. `auto` probes an
  integrated GPU against the CPU before using it (§5, VK4).
- **Size.** `libggml-vulkan.so`, with every shader variant for every type, is 43 MB stripped and 6.0 MB with zstd -19.
  For comparison, `libggml-cuda.so` is 95 MB, and Burn's Vulkan adds 91 MiB to our helper. Committed SPIR-V,
  compressed and only the variants we use, should cost the helper well under 10 MB.

## 3. The approach

Our own backend in the fork, shaped like the CUDA work: `candle-core`'s `vulkan` feature, `Device::Vulkan`,
`Storage::Vulkan` and `QStorage::Vulkan`, with the shaders taken from `ggml-vulkan`.

- **Shaders.** GLSL ported from `ggml-vulkan` (its MIT notice kept), and written new for the fork's fused ops that it
  lacks.
  - A generator in the fork compiles each variant to SPIR-V with `glslc`, as `vulkan-shaders-gen` does.
  - The SPIR-V is committed, compressed, and a check confirms it matches its source. A build then needs no shader
    compiler, which the default build on every platform requires.
  - The rejected alternative: compile at build time, as `candle-kernels` does with nvcc.
  - `naga` is not an option: its GLSL front end has no subgroup operations, cooperative matrices or integer dot
    products, which the fast kernels use.
  - Slang is not an option either: building its toolchain from source is too heavy for a default build.
- **Bindings.** `ash`, loaded at run time (`loaded`: libvulkan is opened when a Vulkan device is asked for, so a
  machine without a loader runs on the CPU).
  - The crates.io release, 0.38, has Vulkan 1.3.281's headers. That covers `VK_KHR_cooperative_matrix`, integer dot
    products and subgroup size control. A newer extension's structures can be written by hand.
  - `vulkanalia` (Apache-2.0, with current headers) is the alternative if ash's age gets in the way.
  - No `vulkano` and no allocator crate: a pooled suballocator of our own, as the CUDA backend pools.
- **Execution.**
  - Memory: buffers live on the device, and host copies go through a staging buffer.
  - Submission: candle runs op by op, so ops are recorded into a command buffer and submitted at a sync point (a read
    to the host, or a count of ops), with barriers between dependent dispatches. llama.cpp's decode speed comes from
    submitting a whole graph at once, and recording until a sync is the closest candle's model allows.
  - Pipelines: built when first used, and kept in a `VkPipelineCache` on disk under the models location.
- **Fallback.** An op with no kernel yet runs on the CPU through a counted round trip, logged once. This takes #4217's
  idea. Every model runs from the start, and the counters show what to port next.
- **Placement.** Qwen4's `PlacementConfig` takes Vulkan devices as it takes CUDA ones, and the two-GPU split moves
  tensors through the host as on CUDA.
- **From the PRs.**
  - From #4110: its op and dtype list, and its tests, as the checklist of what candle's ops need.
  - From #4217: the lavapipe CI job. Mesa's software Vulkan runs the correctness tests on a runner with no GPU.

## 4. Phases

| Phase | Work | Done when |
|---|---|---|
| V0 | Baselines (§2): llama.cpp Vulkan and CUDA on Qwen4 (5070 Ti with CPU experts, both cards split) and on a small chat model (each card and the iGPU); the size of `ggml-vulkan`'s shader set | The numbers are in §2 |
| V1 | The backend's skeleton in the fork: device choice, the suballocator, staging, command recording and sync, pipeline cache, the CPU fallback; the dense ops (copies and strided copies, fill, casts, unary, binary, affine, reduce, where, index_select, gather, cat) at f32, f16 and bf16 where the device has it | candle's own core tests pass on Vulkan on NVIDIA, the RADV iGPU and lavapipe |
| V2 | Dense products: f32 and f16 GEMM (cooperative matrices where the device has them) and GEMV; softmax, the norms and RoPE | The embedding and rerank models run on the GPU and agree with the CPU |
| V3 | Quantized: `QStorage::Vulkan`, `mul_mat_vec` for Q4_0 to Q8_0, the K-quants, IQ4_NL and IQ4_XS; `mul_mm` with integer dot products for prompts; `mul_mat_id` for experts | A small chat model's decode and prompt are level with llama.cpp's Vulkan on the 5070 Ti and the iGPU |
| V4 | Qwen4: the fused ops (gated delta rule, hyper-connections, `qk_norm_rope`, `kv_write`, gated attention with the f16 and fp8 caches, QSA's scores and select, `top_k`, `topk_softmax`, `silu_mul` and the rest), MTP, batched steps, parking; tests like `agrees_on_cuda` | Qwen4 agrees with the CPU and is level with llama.cpp's Vulkan on one card with CPU experts, and split |
| V5 | Speech and the rest: the conv ops ASR and TTS use, and every family's tests on Vulkan | The families' real tests pass on Vulkan |
| V6 | Packaging: the CPU helper gains Vulkan on Linux and Windows (its size measured); `ml@engine auto` takes CUDA if built, then Metal, then a discrete Vulkan GPU, then an integrated one that won its probe against the CPU (VK4), then the CPU; `--ml-helper vulkan` is gone; Burn out of the packages and of `check-packages.sh` by default (an opt-in flag), its features kept; docs | `./moq build` gives one helper that uses a Vulkan GPU where there is one |
| V7 | Hardware: the user's AMD cards, an Intel GPU, Windows; Android's GPUs (Adreno, Mali) noted for later | Results recorded per device |

## 5. Decisions (the user, 2026-12-12)

| | Decision |
|---|---|
| VK1 | **The base:** our own backend in the fork, with the shaders ported from `ggml-vulkan` (§3), rather than #4110 (Slang), #4217's series (naga) or a hybrid of them. |
| VK2 | **Shaders:** a generator in the fork compiles the GLSL with `glslc`. The SPIR-V is committed, compressed, with a check that it matches its source, so no build needs a shader compiler. |
| VK3 | **The default build:** Vulkan goes in the default helper on Linux and Windows, if it is small. V6 confirms it adds well under about 10 MB. It replaces the Burn-based `moqui-ml-helper-vulkan`. CUDA stays a build option, and Metal stays the default on macOS. |
| VK4 | **Integrated GPUs:** `auto` measures an integrated GPU the first time it meets one, with a short probe against the CPU. It keeps the GPU only if it wins, and the result is kept. A setting can still name the GPU or the CPU outright. Discrete GPUs need no probe. |
| VK5 | **Upstream:** the backend stays in the fork while it is built. Once Qwen4 runs at the target, we talk with #4110's and #4217's authors and the maintainers, and offer it as small staged PRs if there is interest. |
