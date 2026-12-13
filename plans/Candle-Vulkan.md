# Vulkan on candle

Status 2026-12-12: V0 to V6 and RH1 to RH5 done (§4, §6); V7 (hardware) is the user's. Qwen4 runs on Vulkan level with llama.cpp's Vulkan on one card and split decode; prompts on a split and Qwen3-4B's are short of it (§4's V4 row). §6 plans the helper on another machine, serving OpenAI's API. The user's goal that day was Vulkan on candle, not on Burn: one GPU path for AMD, Intel
and other GPUs, and for NVIDIA without the CUDA toolkit, small enough to be in the default build. Metal stays the
default on macOS, and CUDA stays a build option for NVIDIA. As with CUDA ([Qwen4-Local](Qwen4-Local.md) S3), the work
goes until speed is roughly level with llama.cpp's Vulkan backend on the same device; more tuning comes after 0.1.0.
Burn's build options, out of the packages and the default checks since V6, were removed from the code on 2026-12-13
([ML-Burn-Engine](archive/ML-Burn-Engine.md) names the last commit with them).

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

**Burn's Vulkan** (CubeCL) was in our engine then as `moqui-ml-helper-vulkan` (removed since).
- It adds 91 MiB stripped to the helper.
- On decode loops, candle's CUDA was 5 to 8 times faster than Burn ([ML-Burn-Engine](archive/ML-Burn-Engine.md) §3).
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
  For comparison, `libggml-cuda.so` is 95 MB, and Burn's Vulkan added 91 MiB to our helper. Committed SPIR-V,
  compressed and only the variants we use, should cost the helper well under 10 MB.

## 3. The approach

Our own backend in the fork, shaped like the CUDA work: `candle-core`'s `vulkan` feature, `Device::Vulkan`,
`Storage::Vulkan` and `QStorage::Vulkan`, with the shaders taken from `ggml-vulkan`.

- **Shaders.** GLSL ported from `ggml-vulkan` (its MIT notice kept), and written new for the fork's fused ops that it
  lacks.
  - **The build.** A build script in the fork generates each variant and compiles it to SPIR-V with `glslc` at build
    time (VK2), as `vulkan-shaders-gen` does for llama.cpp and as `candle-kernels` runs nvcc. The SPIR-V is embedded
    compressed. A shader is rebuilt only when its source changes.
  - **Without glslc.** A build of the fork's `vulkan` feature stops with the message below. `./moq build` looks for
    `glslc` first (`GLSLC`, then the `PATH`), and where there is none it builds the helper without Vulkan, printing a
    warning of several lines, so the rest of the build goes on.
  - **Downloads.** The release builds install `glslc`, so the helpers that are downloaded carry Vulkan (§6).
  - The message names the package to install on each system:
    - Debian and Ubuntu: `sudo apt install glslc`
    - Fedora: `sudo dnf install glslc`
    - Arch: `sudo pacman -S shaderc`
    - openSUSE: `sudo zypper install shaderc`
    - Windows: the LunarG Vulkan SDK (`winget install KhronosGroup.VulkanSDK`), which carries `glslc`
    - elsewhere: set `GLSLC` to the compiler's path.
  - **Variants.** Only the quantization types our models use are generated: the K-quants, Q8_0, IQ4_NL and IQ4_XS,
    F16, F32 and BF16. By llama.cpp's sizes that is about 20 MB raw and 3 to 4 MB compressed. A GGUF of another type
    still runs, its products on the CPU. Adding a type to the generator's list costs only size.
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
| V1 | **Done 2026-12-12** (fork 3e094a9a, two review rounds; 341 candle-core tests on the 5070 Ti, the RADV iGPU and lavapipe, clean under the Khronos validation layer; 110 variants, 96 KiB compressed, about 1 s to compile). The backend's skeleton in the fork: device choice, the suballocator, staging, command recording and sync, pipeline cache, the CPU fallback; the dense ops (copies and strided copies, fill, casts, unary, binary, affine, reduce, where, index_select, gather, cat) at f32, f16 and bf16 where the device has it | candle's own core tests pass on Vulkan on NVIDIA, the RADV iGPU and lavapipe |
| V2 | **Done 2026-12-12** (fork 6e85282d, mr-moqui merge 0175148c0, pin 492afa706; two review rounds; embeddings on the 5070 Ti 235 texts/s f32 against CUDA's 218, 373 bf16 against 540; nothing on the CPU for the embedder and reranker). Dense products: f32 and f16 GEMM (cooperative matrices where the device has them) and GEMV; softmax, the norms and RoPE | The embedding and rerank models run on the GPU and agree with the CPU |
| V3 | **Done for correctness 2026-12-12** (fork f6d24b08, pin b9aa4d2ad; three review rounds; twelve types on the device, the chat models with no CPU fallbacks, barriers by each kernel's written bindings). **Speed not yet level**: Qwen3-4B Q4_K_M on the 5070 Ti 5,500 tok/s prompt and 197 decode against llama.cpp's Vulkan 10,386 and 238. What limits it, by GPU timestamps: the prompt's quantized product (ggml's `mul_mmq_cm1`, int8 cooperative matrices, not ported), attention on f32 scores (no prefill flash attention), and about 23 dispatches a decode layer against llama.cpp's 13 (fusions). These go with V4a's fused ops and a speed batch after it. Quantized: `QStorage::Vulkan`, `mul_mat_vec` for Q4_0 to Q8_0, the K-quants, IQ4_NL and IQ4_XS; `mul_mm` with integer dot products for prompts; `mul_mat_id` for experts | A small chat model's decode and prompt are level with llama.cpp's Vulkan on the 5070 Ti and the iGPU |
| V4 | **V4b done 2026-12-12** (fork 9d9d518f, pin 36b0bafcf; two review rounds): Qwen4 whole on Vulkan (MTP, batched steps, parking, the split), its GPU tests pass split across both cards; one card with CPU experts runs out of memory with four contexts or 32k (no memory check on a context, a follow-up) and `mtp_on_gpu` misses its 50% acceptance on a near tie (76 of 156). With f32 accumulation (the user's default), tok/s ours against llama.cpp's Vulkan at the same load: Qwen4 one card with CPU experts 1,387/65.7 against 876/60.5; split 2,304/91.6 against 3,312/94.3 (prompt 70%); Qwen3-4B 6,012/204 against 10,399/237.9 (prompt 58%, decode 86%). Left after 0.1.0: stream-K for long-K products, a faster flash attention (llama.cpp's is 2x), a one-pass decode attention, fused cache writes; coopmat2 (f16) gives prompts about 9% more when opted in. **V4a done 2026-12-12** (fork f68e3593, pin 50384f98c; two review rounds): every fused op on Vulkan, the prompt's experts grouped on the device, a prefill flash attention, placement on Vulkan GPUs; `agrees_on_gpu` on vulkan:0 with no fallbacks; with 18 layers' experts on the CPU a 512-token prompt 1,341 tok/s and decode 66.2 (llama.cpp's Vulkan 945 and 66.7). Left for V4b: MTP, batched steps, parking and the two-GPU split on Vulkan, the int8 cooperative-matrix product (Qwen3-4B's prompt is still about 5,500 against 10,386), a cooperative flash attention, decode fusions. Qwen4: the fused ops (gated delta rule, hyper-connections, `qk_norm_rope`, `kv_write`, gated attention with the f16 and fp8 caches, QSA's scores and select, `top_k`, `topk_softmax`, `silu_mul` and the rest), MTP, batched steps, parking; tests like `agrees_on_cuda` | Qwen4 agrees with the CPU and is level with llama.cpp's Vulkan on one card with CPU experts, and split |
| V5 | **Done 2026-12-12** (fork f267b7c5, pin 061b2ff5f; two review rounds): every family on Vulkan with no CPU fallbacks; TTS 1.7B RTF 0.32 on the 5070 Ti through Vulkan (CUDA 0.23), embeddings 118/s bf16 (CUDA 105); integrated Vulkan GPUs a class of their own, kept off TTS and ASR 1.7B until measured; memory given back by budget; two upstream CPU fixes (a batched matmul, UpsampleBilinear2D) to offer. Speech and the rest: the conv ops ASR and TTS use, and every family's tests on Vulkan | The families' real tests pass on Vulkan |
| V6 | **Done 2026-12-12** (merge eb3935a6c, two review rounds; the default helper +1.3 MiB stripped with Vulkan; the RADV iGPU's probe lost to the CPU, 9.9 ms against 4.8, and is remembered; `./moq archive` refuses a non-macOS helper without Vulkan unless `--cpu-ml-helper`; Burn's clippies behind `--burn`; the probe key takes the driver's version at the next repin). Packaging: the CPU helper gains Vulkan on Linux and Windows where `glslc` is found, and `./moq build` warns and builds it without Vulkan where it is not (VK2; its size measured); `ml@engine auto` takes CUDA if built, then Metal, then a discrete Vulkan GPU, then an integrated one that won its probe against the CPU (VK4), then the CPU; `--ml-helper vulkan` is gone; Burn out of the packages and of `check-packages.sh` by default (an opt-in flag), its features kept; docs | `./moq build` gives one helper that uses a Vulkan GPU where there is one |
| V7 | Hardware: the user's AMD cards, an Intel GPU, Windows; Android's GPUs (Adreno, Mali) noted for later | Results recorded per device |

## 5. Decisions (the user, 2026-12-12)

| | Decision |
|---|---|
| VK1 | **The base:** our own backend in the fork, with the shaders ported from `ggml-vulkan` (§3), rather than #4110 (Slang), #4217's series (naga) or a hybrid of them. |
| VK2 | **Shaders:** `glslc` at build time, as nvcc is for CUDA, with no SPIR-V committed. This was changed the same day from committed SPIR-V. A Vulkan build needs `glslc`. `./moq build` skips Vulkan where it is missing, with a warning of several lines that says how to install it on Debian and Ubuntu, Fedora, Arch, openSUSE and Windows. The release builds have it, so the downloaded helpers carry Vulkan. |
| VK3 | **The default build:** Vulkan goes in the default helper on Linux and Windows, if it is small. V6 confirms it adds well under about 10 MB. It replaces the Burn-based `moqui-ml-helper-vulkan`. CUDA stays a build option, and Metal stays the default on macOS. |
| VK4 | **Integrated GPUs:** `auto` measures an integrated GPU the first time it meets one, with a short probe against the CPU. It keeps the GPU only if it wins, and the result is kept. A setting can still name the GPU or the CPU outright. Discrete GPUs need no probe. |
| VK5 | **Upstream:** the backend stays in the fork while it is built. Once Qwen4 runs at the target, we talk with #4110's and #4217's authors and the maintainers, and offer it as small staged PRs if there is interest. |
| VK6 | **The helper on another machine** (§6), the same day: a helper can run on another machine and serve the server over the network. It is a separate download, so few need to build it. Its protocol is a standard API, OpenAI's, rather than a wire format of our own. It will always cost more than the local helper over its pipe, which stays the default. |

## 6. The helper on another machine

**Why.**
- A GPU in another box: a workstation or a GPU server serves a server or a desktop that has none.
- Fewer local builds: the helper downloads, with Vulkan (and CUDA as its own download), so building it, with `glslc` or
  nvcc, is for developers. Without `glslc`, a local build skipping Vulkan matters little.

**What there is today.**
- **The local helper.** It is a child of the server, speaking length-prefixed frames over its standard input and output
  ([Ml-Helper](../docs/interfaces/Ml-Helper.md)). It runs the model scripts itself, so prompts, templates and sampling
  are already on the helper's side. It gets everything from the server's `configure`: its settings, the script
  directories and the models location. Its sandbox refuses every socket.
- **The OpenAI-compatible gateway** (`crates/moqui-llm/src/gateway`, [Gateway](../docs/ai/Gateway.md)) serves the
  built-in models from the server process. It answers `/chat/completions`, `/responses`, `/embeddings`,
  `/audio/transcriptions` and `/audio/speech`, reading the request into the local protocol's chat (`local_chat`) and
  its events back into the API's answer. Tool calls are read from the model's text (`local::chat`'s `ToolText`) and
  passed back as `tool_calls`; no tool runs there.
- **The server as a client.** It calls `chat-completions` and `responses` endpoints (`provider/chat_completions.rs`,
  `responses.rs`) for chat, embeddings and audio. A remote helper is then just such an endpoint, with a base URL and a
  key.

**The protocol.**
- **Chat Completions** (`POST /v1/chat/completions`, streamed with server-sent events or not) is the main one: it is
  what llama.cpp's server, vLLM, Ollama and LM Studio speak, and what most clients call.
  - OpenAI's newer API is Responses (2025). The gateway already answers it from the same reading of a request, so the
    helper offers it too at little cost.
- **The rest:** `GET /v1/models`, `POST /v1/embeddings`, `POST /v1/audio/transcriptions` and `POST /v1/audio/speech`,
  in OpenAI's shapes. Rerank, which OpenAI has no API for, uses `POST /v1/rerank` in the shape llama.cpp's server and
  vLLM serve (Jina's and Cohere's).
- **What the network costs**, against the local helper:
  - Each request carries the whole conversation. The helper's prompt cache still reuses a conversation's prefix, keyed
    by `prompt_cache_key` or `user`, as the gateway keys it.
  - Placement questions (`ask_fit`, `ask_place`, `status`) are not asked: the remote helper places its own models, and
    the server sees what it offers in `/v1/models`.
  - A cancel is the closing of the stream.
  - Tokens and audio go as JSON events, not frames.

**The design.**
- **One translation.** The gateway's reading of requests and writing of answers (`local_chat`, the embeddings and audio
  routes), with `ToolText`, moves into a crate that both the gateway and the helper link. It has no candle and no
  server in it, so the API is implemented once.
- **`moqui-ml-helper serve`.**
  - The helper gains an HTTP mode: `--listen` an address, keys from a file (a bearer key is required except on
    loopback), and TLS from a certificate and key, or behind a reverse proxy.
  - The request bounds are the gateway's.
  - It binds its listener before its sandbox holds it. Landlock then allows only that port. Seccomp still refuses a new
    socket, and accepting a connection on the bound one needs none.
- **Standalone.** With no server to configure it, the helper needs its own sources:
  - settings from a file or flags: the models location, the models it offers, devices, memory;
  - the framework's model scripts and catalog (`framework/ml`), embedded in the binary;
  - model downloads, from code the server has today (`moqui-llm/src/local/models.rs`), moved into a shared crate, as
    `moqui-ml-helper pull <model>`.
- **The server's side.** The conf names a remote helper as an endpoint of the `chat-completions` protocol, with its base
  URL and key. Assist and the other features bind its models as they bind any endpoint's. Nothing new is needed past
  the documentation and a test.
- **Downloads.** The release builds make the helper packages with `glslc` installed:
  - CPU and Vulkan for Linux (x86-64, arm64) and Windows;
  - CUDA for Linux and Windows;
  - Metal for macOS.

  Each also serves as the local helper beside a server built without `glslc`.

| Phase | Work | Done when |
|---|---|---|
| RH1 | **Done 2026-12-12** (merge ba4383bff, follow-up 6ba103b8b): `crates/moqui-ml-api`, the translation (Chat Completions, Responses, models, embeddings, audio, rerank) and `ToolText`, with no server or candle in its tree; the gateway on it, unchanged but for embeddings held to 2,048 inputs and, on the built-in engine, sized; three review rounds | The gateway's tests pass on the moved code |
| RH2 | **Done 2026-12-12** (merge f5938b81a, six review rounds; the churn tests opt-in). `moqui-ml-helper serve`: the HTTP routes above, streaming, keys, TLS, bounds, the sandbox with its listener | A serve-mode helper on loopback answers each route, and its tests run it so |
| RH3 | **Done 2026-12-12** (merge ca98969b8, five review rounds; a real pull of qwen3-embedding-0.6b served standalone). Standalone: settings, embedded scripts and catalog, `pull` | A helper with no server downloads a model and serves it |
| RH4 | **Done 2026-12-12** (merge 4d34a9565, three review rounds). Assist's eval through a standalone CUDA helper on loopback serving Qwen4 from its own files location on another disk, at `high`, 3 runs: pass@1 0.87, 19 of 26 tasks every run, 83% of the prompt tokens cached, 652 s (the local helper's baseline 0.83, 18 of 26, about 12 min). The server on a remote helper: its conf, the docs, Assist's eval run through it on loopback | `moqui test tools --agents` on a remote helper's Qwen4 gives the local helper's pass rate |
| RH5 | **Done 2026-12-12** (merge daaa9cb3a, two review rounds; `./moq archive --ml-helper-downloads`, the Vulkan download 11.1 MB and the CUDA one 27.1 MB, with notices from `moqui-release notices`; the build image installs Debian's glslc, which skips one bf16 variant). The downloads: release builds of each helper package, with `glslc` | The packages are published with a release |

These phases do not wait on V1 to V5, except that the Vulkan package needs V6. RH1 and RH2 can go first or alongside.

The user, 2026-12-12: off loopback, `moqui-ml-helper serve` refuses to start unless Landlock and seccomp hold. On
macOS and Windows, which have neither, it serves off loopback only with `--allow-unconfined`. That stays required
there, with no default exemption.

The user, 2026-12-12 (V4b): Vulkan's products accumulate in f32 by default. ggml's coopmat2 port, which accumulates in f16 as llama.cpp does by default, has 15 to 25 times the rounding error (about 0.4% to 0.6% of the largest value at Qwen4's shapes), for 10% to 25% faster prompt products on some NVIDIA shapes. It is kept behind a setting, off by default.
