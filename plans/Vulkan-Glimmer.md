# Faster Vulkan inference for Glimmer

Investigation on 2026-12-21, starting from MR Moqui `820e80654` and moqui/candle `ba749e04`. See
[Candle-Vulkan](Candle-Vulkan.md) for the other models, the backend design and the decision to accumulate in FP32.

The first pass used Candle `ee6c64c6`. The [second pass](#second-pass) uses `fa202c51` and
compact sliding windows in MR Moqui. The [long-context follow-up](#retrieval) is Candle
`d09abe78`, now pinned in MR Moqui. The experiments used isolated Cargo workspaces overriding
`candle-core` and `candle-nn` together.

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

## First pass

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

| Workload | `ba749e04` | `ee6c64c6` | Change | llama.cpp reference |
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

## Second pass

### Q4_K projections

The low and high nibbles of a byte belong to adjacent groups of 32 values. Decode both together,
load the 16-byte header as one vector and stage 64 columns per K step. Keep FP32 accumulation.
On full output tiles, store the cooperative matrix directly. Partial tiles keep guarded stores.
This requires K ≥ 4,096, a 32-lane subgroup, a 16 × 16 × 16 matrix shape and enough shared memory.
Devices outside those limits keep the previous paths.

A profiled 512-token prompt isolated the changes. Times below are the last warm iteration of each
variant on the same input. The error is the maximum absolute difference in final logits from the
first row. The production shader also includes the vector header load tested separately.

| Experiment | Prompt time | Error |
| --- | ---: | ---: |
| First pass | 599.1 ms | — |
| Decode paired groups | 547.6 ms | 0 |
| Paired groups and direct stores on full tiles | 543.7 ms | 0 |
| Preconvert activations, reuse across projections and load directly | 788.3 ms | 0 |
| Direct stores plus split-K on narrow K/V projections | 537.2 ms | 0.00541 |

Discarded preconversion despite reuse, and split-K for its small gain and changed reduction order.
All variants chose the same next token. For 2–8 rows the existing kernel already shared weights.
Distributing the final sums across lanes in the original reduction order cut an eight-row
19,968 → 6,656 projection from 393 to 317 µs per dispatch. The single-row kernel is unchanged.

### Cache and memory

- For a full 2,048-position window and 512 new tokens, upload 2,559 consecutive indices per device
  (about 10 KiB) and read overlapping rows at stride one. Previously each device received 1,048,576
  indices (4 MiB). Partial windows still support missing positions.
- Global FP8 prompt attention converts a layer's live prefix to FP16 for grouped attention. Each finite
  E4M3 value is representable in FP16. Grouped attention still rounds queries and softmax weights.
  The conversion limit grew from 32,768 positions in `fa202c51` to 131,072 in `d09abe78`.
  Larger prefixes and failed scratch allocations use the original in-place kernel.
- Each Vulkan device reuses a scratch buffer for that conversion and split decode. Placement budgets
  up to 128 MiB for conversion or 4 MiB for decode, shared across layers. Older allocations can remain
  live during growth until queued work completes. Paged INT4 storage is unchanged.

### Throughput

Same [native protocol](#how-to-repeat) as the first pass, in tokens/s. The earlier FP8 reference
uses two warm runs. All other columns use three warm runs per workload. FP16 unless marked.

| Workload | `ee6c64c6` | `fa202c51` with compact windows | Change |
| --- | ---: | ---: | ---: |
| Prompt, 512 tokens | 881.2 | 980.4 | +11% |
| Prompt, 2,560 tokens | 830.3 | 918.4 | +11% |
| Generate 64 after 512 | 33.29 | 33.31 | flat |
| Generate 64 after 2,560 | 33.97 | 33.92 | flat |
| Prompt, 2,560 with draft loaded | 779.1 | 864.9 | +11% |
| DFlash, 8 blocks, 73 tokens | 70.04 | 90.04 | +29% |
| FP8 prompt, 2,560 tokens | 691.1 | 912.3 | +32% |
| FP8 generate 24 after 2,560 | 33.7 | 33.69 | flat |

At 2,560 tokens, FP16 prompt throughput reached 65% of the earlier llama.cpp reference.
Single-token output stayed at about 93%. The draft result is specific to this synthetic sequence.

For partial final chunks after 2,048 tokens, the median of three warm FP16 runs fell from
153.7 to 148.5 ms for 31 tokens, 203.4 to 178.7 ms for 128 and 614.3 to 583.0 ms for 385.
No CPU fallbacks were reported. Framework compilation overlapped the tail runs.

### Assist

Used the same host, fresh runtime copies, the Glimmer profile with low reasoning effort, a
single context, primary-heavy split and 15 proposals. Each seed runs all 25 tasks. To repeat,
set `settings.kv_cache` on the Glimmer catalog entry in the runtime copy, point both
`moqui_conf__ml__helper` and `MOQUI_ML_HELPER` to the helper under test, and run the following command.

```sh
moqui_conf__ml__device=vulkan:0 MOQUI_RUNTIME="$runtime" moqui test tools \
    --agents --llm-profile glimmer --reasoning low --spec assist --seed 7 --runs 3
```

| Build and global KV | Seeds | Passed | Wrong calls | Approvals as expected |
| --- | --- | ---: | ---: | ---: |
| First pass FP16 | 7 | 23/25 | 4/134 | 25/25 |
| Second pass FP16 | 7 | 22/25 | 5/130 | 25/25 |
| Second pass FP8 | 7 | 23/25 | 8/136 | 25/25 |
| Final FP8 (`d09abe78`) | 7 | 22/25 | 6/145 | 25/25 |
| First pass FP16 | 7–9 | 68/75 | 15/402 | 75/75 |
| Second pass FP16 | 7–9 | 66/75 | 16/399 | 75/75 |

For FP16 the first pass ran seed 7 and then seeds 8–9 in a second process. The second pass ran all three
together. Of 75 paired FP16 outcomes, 63 passed on both builds and four failed on both. Five went
from pass to fail and three from fail to pass. The count of tasks passing all seeds fell from 21 to
20. Neither run had repairs or invented references. The sample shows a small decline and does not
establish equivalent accuracy. Generated tool exchanges can differ, and separate processes reuse
different amounts of the prompt cache, so compare throughput using the fixed inputs above.

On seed 7 all four runs missed the bulk-change plan and the shared-word negative. Second-pass FP16
and final FP8 also missed unknown-tool recovery. Across all three seeds,
the nine second-pass FP16 misses were three bulk-change plans, two shared-word negatives,
two unknown-tool recoveries, one resolved-date query and one permission refusal. The last refused access with “not authorized”, which missed the evaluator's wording check.
All scores use the unmodified evaluator. The second-pass Assist runs used `fa202c51`. The longest
FP8 model inputs were 17,447 tokens on `fa202c51` and 19,834 on `d09abe78`. Neither exercised
conversion beyond 32k. The higher cap can affect layer placement at load time. See the separate [CUDA runs](Glimmer-Validation.md#seeded-assist).

### Isolating numerical changes

On each build feed `(6971 * i + 1) % 123031` with the first token replaced by 200000 and no
suffix. Keep one context of 10,240 tokens with the draft loaded. Use five chunks of 512, then
385, 128, 31, 32, 17, 16, 9, 8, 4, 2, 1, 1 and 512. Compare the 202,048 final logits after
each chunk to the previous build with the **same** cache type.

- FP16 had zero differing values across all 18 vectors, including after window rollover.
- FP8 matched the top token on all 18 vectors. Maximum absolute logit difference was 0.138.
  The largest per-vector RMS difference was 0.0139 rounded up. This path now uses grouped
  attention for prompts of at least 32 rows within the conversion limit.
- Starting with pending ID 13796 and temperature zero, eight DFlash steps returned the same
  29 new IDs on both builds with each cache. No CPU fallback was reported. This synthetic
  check cannot rule out differences on Assist inputs.

With profiling on, Q4_K products in the fifth chunk fell from 512 to 446 ms over 427 dispatches.
Grouped attention stayed at 73 ms. On the second single-token step, 428 Q4_K products took
26 of 32 ms, attention and reduction took 2.4 ms and 320 RMS norms took 1.8 ms.

### Retrieval

One local helper request per length with 131,072 context capacity, one context, primary-heavy
placement, vision off, temperature zero, low effort, seed 7 and 256 output tokens. Use the same
warehouse register as in the first pass, changing the label for every length. Time to first
streamed token includes reasoning. No prompt tokens were cached. The two peak columns refer to the second pass.
They show device-wide memory in MiB sampled every 0.2 s since launch on the 5070 Ti and 5060 Ti,
including other processes.

| Prompt tokens | Label | First pass FP16 / FP8 | Second pass FP16 / FP8 | FP16 peak | FP8 peak |
| ---: | --- | ---: | ---: | ---: | ---: |
| 7,934 | CEDAR-482 | 10.28 / 14.85 s | 9.67 / 9.17 s | 15,832 / 7,798 | 15,841 / 6,311 |
| 32,511 | MANGO-931 | — | 44.81 / 41.93 s | 15,832 / 7,830 | 15,841 / 6,343 |
| 130,812 | PINE-639 | — | 299.38 / 1,509.35 s | 15,832 / 7,926 | 15,841 / 6,405 |

Both standard 128k requests hit the standalone helper's 120-second call deadline (HTTP 504).
For **all** 128k measurements, a benchmark-only build allowed 4,200 seconds per call. The shipping
deadline is unchanged. The short and 8k/32k calls completed within the normal deadline. All
completed register requests recovered the exact label. A single label in repeated text checks
retrieval only.

The FP8 slowdown above 32k came from returning to the original attention kernel. On the same
130,812-token request, allowing conversion scratch to grow to **128 MiB** cut first-token time
to **279.58 s** (5.4× faster), total time to 285.24 s and returned PINE-639. Peak device readings
were 15,842 / 6,538 MiB. Candle `d09abe78` adopts this higher limit. The buffer grows only as needed.
At most 96 MiB more is reserved per GPU in Glimmer placement, once across layers and contexts.
This can change a tight split or refuse a marginal fit. A subsequent placement can count retained
scratch again in the free-memory estimate. Avoid projecting these rates beyond 131,072 tokens.

### Validation

The Vulkan quantized, multi-row, fused, gated attention and operation tests passed in Candle.
The focused gated attention tests passed on both NVIDIA cards and on the AMD integrated GPU.
Candle Clippy passed with its existing unused workspace dependency warning. MR Moqui's
Vulkan-enabled ML and helper suites on `d09abe78` passed 447 tests with 75 ignored using normal
device selection. Clippy passed for both crates with Vulkan enabled. The AMD device
exercises fallback logic. No Intel hardware was measured.

## Next experiments

1. Focus on the 427 Q4_K products in a full prompt chunk. Profile the two large feed-forward
   projections separately. Try overlapping weight unpacking with cooperative matrix multiplies,
   tracking register pressure, occupancy and full-chunk time on each device. Keep FP32 sums.
2. For single-token generation, measure contiguous reads and reduction cost in the 428 Q4_K
   products. Test a fused residual and normalization pass against the remaining 1.8 ms norm cost.
3. To extend grouped FP8 beyond 128k without another large allocation, process the cache in
   segments and carry the online softmax state across segments. Measure the crossover at the
   current boundary, check memory under concurrent contexts and repeat retrieval before trying 1M.
4. Replay identical captured tool inputs through each build, including the Metrics versus Artifacts
   cases. Compare logits, sampled tokens and draft acceptance before interpreting small Assist deltas.
