# Faster Vulkan inference for Glimmer

Investigation on 2026-12-21, starting from MR Moqui `820e80654` and moqui/candle `ba749e04`. See
[Candle-Vulkan](Candle-Vulkan.md) for the other models, the backend design and the decision to accumulate in FP32.

The candidate is Candle `ee6c64c67d27647d3c3f55766e39c587a8782408` on the local branch
`codex/vulkan-glimmer`. MR Moqui still points to the published version. The candidate runs used a
separate Cargo workspace overriding both `candle-core` and `candle-nn` and the same MR Moqui source.

## Where the time went

The native helper uses [Glimmer's forward pass](../crates/moqui-ml/src/ops/glimmer/mod.rs) and
[cache](../crates/moqui-ml/src/ops/glimmer/cache.rs). In a profiled two-card run of Muse Glimmer 1.5 30B INT4
Q4_K with the draft loaded and FP16 KV, the last 512 tokens of a 2,560-token prompt took about a second.
The 427 Q4_K matrix products took about 516 ms and 52 gated attention calls about 403 ms. The first chunk
spent only about 48 ms on attention. The profile reported no CPU fallbacks. Host waits overlap GPU work.

The same profile for 24 single-token steps showed about 624 ms in Q4_K matrix-vector products and 289 ms
in attention. Eight DFlash verification steps spent about 1,040 ms in Q4_K matrix products. The width of a
step matters. A single token, 16 verification rows and 512 prompt rows call different kernels or need
different tile sizes.

## What to borrow

All source comparisons use local checkouts. Paths under each revision identify the implementation to inspect.

| Implementation | What matters here |
| --- | --- |
| [moqui/candle](https://github.com/moqui/candle/tree/ba749e047f918b4f56a65fe975a7a2e3cc3cd3c1) | `candle-core/src/vulkan_backend/quant.rs` uses a vector kernel for up to eight rows, then a tiled product. KHR cooperative matrices accumulate in FP32. The optional NVIDIA cooperative matrix 2 route uses FP16 accumulators and limits K to below 4,096. Glimmer's 6,656-wide input exceeds it. `nn.rs` has cooperative flash attention, but `fused.rs` sends Glimmer through a separate gated kernel to handle the cache, per-query selection and sigmoid gate. It reads each KV row separately for each of the 16 query heads sharing it. |
| [llama.cpp](https://github.com/ggml-org/llama.cpp/blob/08c00f2becc85024ef5cb4d705e402bf9a65b0a0/ggml/src/ggml-vulkan/ggml-vulkan.cpp) | Look at `add_narrow_n_cm1_tile`, `ggml_vk_guess_split_k` and `ggml_vk_should_use_mmvq`. It specializes narrow products, splits long reductions when too few workgroups would run, and considers quantized activations for matrix-vector products. Its Vulkan flash attention selects tiles, groups queries and splits KV work. A default llama-bench run can use different precision from Candle. |
| [Basalt](https://github.com/jesdga95/basalt/tree/c76e53e79a4825f6ff9373613e1b87b1bb42e6e5/src/models/museglimmer) | The closest model match. CUDA `kernels/attn_mma.cu`, `attn_split.cuh` and `attn.cu` exploit 16 query heads per KV head and split by each row's visible history, capped at 64 parts. The FP32 merge uses the local maximum and sum. `session_forward.cpp` also combines sibling projections, norm, rotation and cache writes. Its Blackwell weight formats and intrinsics do not directly apply to GGUF on Vulkan. |
| [Strata](https://github.com/ro99/strata/tree/015b075079c51a7aec670ee24924f920f5e7bb2b/kernels/cuda) | Gemma CUDA kernels. `marlin_adapter.cu` sizes work for small row counts. `detail/backend_dense_page.inc.cuh` shares staged activations across related projections and `detail/backend_kernels.cuh` prepares tiled weights. Try sharing activation conversion first, since a second persistent weight layout costs memory. |
| [infr](https://github.com/kryptic-sh/infr/tree/66fee8ccff5559d6f6c8d741972f570434ea6b6e/crates/infr-vulkan) | Rust and Vulkan. `src/adapter.rs` reuses packed inputs and distinguishes speculative verification. `shaders/native_gemv_kq_warp_mrow.comp` shares weight loads across four rows while retaining decode's lane order. `native_gemm_warp.comp` stages weights and can read converted activations directly. The integer dot-product path changes activation precision. Treat it as a separate quality experiment. |

## Changes in the Candle experiment

- **Prompt processing.** One subgroup handles the 16 query heads of one token and one KV head. Its
  16 × 16 × 16 KHR matrix operations use FP16 operands and FP32 accumulators, running maxima and sums.
  The fast path needs at least 32 tokens and a cache offset aligned to eight FP16 elements.
  Queries and softmax weights round to FP16, so logits need tolerance checks. Contiguous keys and values
  load directly from the FP16 cache. The shader gathers noncontiguous selections and zero-fills holes
  and partial tiles. Staging every tile through shared memory lost to the existing shader. Direct reads
  brought the last chunk's attention to about 73 ms. Other head shapes, global FP8 layers and devices
  missing the required matrix shape keep the existing path.
- **Token generation.** For 1–16 queries and at least 1,024 historical keys or selected positions, split
  the work across up to 32 ranges and merge online softmax states before applying the gate. A sliding
  window splits by its width, even deep into the sequence. Limit scratch to 4 MiB per call. Queued calls
  can hold more in total. The number of splits depends on batch shape, so reduction order can change.
- **DFlash.** For 9–16 rows of Q4_K on supported 32-lane cooperative hardware, use a 32 × 16 tile with
  two subgroups. A 16-row verification pass previously computed a padded 32-column result. Keep the
  existing wide prompt tiles. A ten-configuration sweep found no clear prompt improvement by changing
  tile dimensions and workgroup sizes alone.


## Measurements

Tokens per second, one request, one RTX 5070 Ti plus one RTX 5060 Ti, both using Vulkan. Native results
are medians of three warm runs with profiling disabled. Each rate uses the total elapsed time for the
operation, including all chunks for a prompt. The first four rows use the target alone.

| Workload | Pinned Candle | Candidate | Change | llama.cpp reference |
| --- | ---: | ---: | ---: | ---: |
| Prompt, 512 tokens | 828.1 | 881.2 | +6% | 1,430.8 |
| Prompt, 2,560 tokens | 633.6 | 830.3 | +31% | 1,419.9 |
| Generate 64 after 512 | 33.34 | 33.29 | flat | 36.78 |
| Generate 64 after 2,560 | 25.40 | 33.97 | +34% | 36.50 |
| Prompt, 2,560 with draft loaded | 608.8 | 779.1 | +28% | — |
| DFlash, 8 blocks with 15 proposals each | 59.78 | 70.04 | +17% | — |

The target-only prompt still runs at about 58% of llama.cpp at 2,560 tokens. Output at that depth is
about 93% of its rate. Only the two native columns use identical workloads. Neither a DFlash acceptance
rate on repetitive synthetic input nor the output rate here predicts Assist quality.

With FP8 global KV and FP16 sliding windows, two warm target-only runs at 2,560 tokens measured about
580 → 691 prompt tokens/s and 24.5 → 33.7 tokens/s over the following 24 steps. The grouped prompt path
only accelerates the FP16 layers. A profiled 32-token FP16 prompt tail after 2,048 tokens was essentially
unchanged at 164 → 163 ms.

A separate loopback check ran the actual helper with a primary-heavy layer split, FP16 KV and an
8,192-token context. Both versions returned Paris and recovered CEDAR-482 from a 2,775-token warehouse
register. On that retrieval request, time to first streamed token including reasoning went from 4.45 s
to 3.57 s and total time from 5.80 s to 4.71 s. This was one warm request per build. Each used one
context, vision off, temperature zero, seed 7, low reasoning effort and a 256-token limit. The register
put 370 repetitions of “The adjacent storage bin is empty.” on separate lines between the label and
the question.

### How to repeat

- Use the same `Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf` target. For native inference, use
  `moqui_ml::ops::glimmer::Glimmer` from a dev build with Vulkan, fixed split of the first 18 layers
  on the 5060 Ti and the rest, output and optional draft on the 5070 Ti. Context capacity is prompt
  length plus 2,048. Use FP16 cache, 512-token chunks and a fresh context per run.
- Use IDs `(6971 * i + 1) % 123031` for zero-based positions. Replace the first ID with 200000 and the
  final five with `954,7963,323,11698,373`. Time `forward(..., false)` with both devices synchronized at
  chunk boundaries. Start generation with pending ID 13796, temperature zero, seed 7. For the draft run,
  attach `dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf`, run 24 ordinary steps and then eight verification
  blocks starting again with pending ID 13796 in that context. The temporary Rust harness used
  `got = [13796]` for each timed generation phase, appending each `step` result to the history and
  passing the last ID as pending. Count all returned IDs and exclude the initial pending ID. Each build
  emitted 73 tokens in those blocks.
  Discard the initial run. For a separate breakdown set `CANDLE_VULKAN_PROFILE=1`.
- Build llama.cpp with Vulkan and confirm device names first. Here Vulkan0 in llama.cpp was the AMD iGPU.
  The reference uses its own token generator, layer placement, precision choices, optimized build and
  reported three-run averages. Use the following arguments with `llama-bench -m "$GLIMMER_GGUF"`.

```sh
-dev Vulkan1/Vulkan2 -fa 1 -ngl 999 -ts 11/6 -b 512 -ub 512 -t 12 -r 3 -p 512,2560 -n 64
-dev Vulkan1/Vulkan2 -fa 1 -ngl 999 -ts 11/6 -b 512 -ub 512 -t 12 -r 3 -p 0 -d 512,2560 -n 64
```

## Checks

- Candle's Q4_K tile selection, quantized products, fused operations, gated attention and Vulkan operations
  passed. The focused product and attention tests also passed on the 5060 Ti and the AMD integrated GPU.
  The latter exercises the path without cooperative matrices. Clippy passed with the existing unused
  workspace dependency warning for `candle-flash-attn-v3`.
- The Vulkan-enabled MR Moqui `moqui-ml` and `moqui-ml-helper` suites with normal device selection had
  446 passes and 75 ignored. Forcing `MOQUI_ML_TEST_DEVICE=vulkan:0` gave 444 passes and two failures.
  Both also failed twice in isolation on the pinned and candidate builds. In `chat`, the tiny Qwen3 F32
  logits differed from the reference by 0.0022289753 against a tolerance of 0.0002. In `qwen4_tiny`,
  the four-image deadline case expects a CPU refusal and the GPU completed the work. No tolerances changed.

## Next experiments in priority order

1. **Q4_K prompt products.** Start with the 6,656-wide projections. Measure activation conversion once
   per input and reuse it across Q/K/V and gate/up projections with explicit invalidation on writes.
   Compare direct cooperative loads of the converted activation against today's repeated shared-memory
   staging. Separately split K for products with too few output tiles, particularly the 256-channel K/V
   projections. Preserve FP32 accumulation. Compare full prompt time, memory and logits for each change.
2. **Short decode and verification.** Try a multi-row weight-sharing Q4_K kernel for small verification
   widths with decode's reduction order. For single tokens, profile combined projection, residual and
   normalization dispatches. Use per-query split boundaries if differing softmax reduction orders hurt
   acceptance. Include short prompts, where split attention gives no benefit.
3. **Long contexts.** Benchmark global FP8 conversion, a compact sliding-window representation in place
   of uploading a 4 MiB position table per full chunk per device, and scratch reuse across queued layers.
   Test 8k, 32k and 128k before extrapolating to 1M. Track allocation peaks and retrieval quality. The
   paged INT4 implementation has a distinct path.
4. **Before changing the pin.** Repeat matched real requests and Assist, including tool calls and long
   retrieval, on both cache formats. Check additional sub-512 prompt tails and AMD/Intel throughput. Publish the
   reviewed Candle revision first, then update the MR Moqui pins and lockfiles together as described in
   [Build-Test](../docs/Build-Test.md).
