# Faster Vulkan inference for Glimmer

> Archived 2026-12-25: built. The last round (2026-12-25) found no gain that keeps the logits, and the kernels take only fixes until
> 0.1.0. What a later round would try is in [ML-Helper-Initial](../ML-Helper-Initial.md#where-speed-work-resumes).

Investigation on 2026-12-21, starting from MR Moqui `820e80654` and moqui/candle `ba749e04`. See
[Candle-Vulkan](Candle-Vulkan.md) for the other models, the backend design and the decision to accumulate in FP32.

See the [DASLab IQ3_XXS measurements](#daslab-iq3_xxs-on-vulkan) for the mixed-format target
and the [prompt scheduling follow-up](#iq3_xxs-prompt-scheduling) for the latest comparison.

The first pass used Candle `ee6c64c6`. The [second pass](#second-pass) uses `fa202c51` and
compact sliding windows in MR Moqui. The [long-context follow-up](#retrieval) is Candle
`d09abe78`. The [two-GPU pipeline](#overlapping-vulkan-prompt-chunks) uses `05871b2b`.
The experiments used isolated Cargo workspaces overriding `candle-core` and `candle-nn` together.

## Where the time went

The native helper uses [Glimmer's forward pass](../../crates/moqui-ml/src/ops/glimmer/mod.rs) and
[cache](../../crates/moqui-ml/src/ops/glimmer/cache.rs). In a profiled two-card run of Muse Glimmer 1.5 30B INT4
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

## Overlapping Vulkan prompt chunks

This pass starts from MR Moqui `50386b491` and Candle `d09abe78`. It combines three changes.

1. [Candle 05871b2b](https://github.com/moqui/candle/tree/05871b2be2b918adee7b37b4c085e8f0c8388b9c) prefetches packed Q4_K
   words for the next 64 columns during cooperative multiplication. Each 256-column superblock
   supplies eight scale and minimum pairs once. The shader uses 22,528 bytes of shared memory for
   a 64 × 64 tile or 45,056 for 128 × 128. Dispatch requires a full tile, K ≥ 4,096, at least
   128 tokens and 1,024 output channels, a 32-lane subgroup, 16 × 16 × 16 cooperative matrices
   and sufficient shared memory. Smaller and partial products retain the old paths.
   Inputs to the matrix operations are FP16, accumulators FP32.
2. At load time [Glimmer](../../crates/moqui-ml/src/ops/glimmer/projection.rs) pairs query and gate
   rows by head and stacks keys above values. On the 30B Q4_K target these are two matrices
   of 8,192 and 512 rows. The GPU keeps one copy of each original row with its exact GGUF bytes.
   The two products replace four and preserve the ≤8,192-row reduction order during decode.
   The gate kernel reads the second half of each head and takes the normalized query separately.
   Other geometries, mixed types and other backends retain separate weights.
3. The [pipeline](../../crates/moqui-ml/src/ops/glimmer/pipeline.rs) overlaps the first layers of
   chunk i+1 on the secondary card with the remaining layers of chunk i on the primary. The devices
   keep their own KV, exchanging residuals and early DFlash features through host memory. A rendezvous
   channel bounds work in flight. No model replica or peer-memory extension is required. Existing
   layer placement still applies. The helper groups up to eight chunks of text with one context.
   It stops at vision and prefix boundaries. Multiple contexts retain scheduler fairness.

For full 512-token chunks use four 128-token steps for spans under 1,024 tokens, otherwise two
256-token steps. Rotate the rolling cache once per original chunk so rollback still covers it.
Preserve partial tails, INT4 page boundaries and chunks crossing the FP8 conversion limit. A
caller can cancel between logical chunks. Drop a partially written context on interruption or
failure. The batched scheduler also checks deadlines on polls, token sends and step completion.

### Experiments and controls

- Measured feed-forward gate/up (19,968 × 6,656) and down (6,656 × 19,968) separately. In one
  512-row sweep on the 5060 Ti, median product times went from 3,117 and 3,174 µs to 2,963
  and 3,041 µs with scale reuse and prefetch. On the 5070 Ti the down result varied across
  sweeps, and the gate result was nearly flat. The driver reported 255 registers per thread
  for the large tile, limiting the number of resident workgroups. NVIDIA cooperative matrix 2 with FP32 sums was
  slower on these products. FP16 sums changed outputs and were excluded.
- Holding the old weights and kernels fixed, overlapping 512-token chunks reached 1,408
  tokens/s on 2,560 tokens. Subdividing them into 256 brought this to 1,504. Four 128-token
  steps gave 1,312 on a 512-token prompt. Scale reuse and prefetch then reached 1,378 on 512.
- In a separate matched sweep at 512 the same prefetch variant achieved 1,384 tokens/s
  with separate projections, 1,457 with pairs and 1,464 with a single 8,704-row product.
  The last option crosses the vector reduction threshold. Combining the large feed-forward
  inputs lost throughput (1,425 versus 1,465 with 17 layers on the secondary). Changing
  tiles by projection also produced no consistent additional gain across splits.
- A further microbenchmark grouped headers and packed bytes across 8, 32, 64 or 128 rows
  without increasing the 144-byte superblock. Tested subgroup shuffles and different read
  orders too. At 128 tokens the fastest repacked down product took 481 versus 528 µs on
  the 5070 Ti and 924 versus 994 µs on the 5060 Ti. But the paired query/gate product
  got slower. Summing a layer's six projection times (including gate and up separately),
  the best uniform layout saved 0.7% and 2.4% respectively, and under 1% at 256 tokens.
  These were synthetic products with identical outputs, no decode implementation. Keep
  standard GGUF superblocks for both paths.

### Prompt and generation rates

Use the [same protocol](#how-to-repeat), replacing the per-chunk loop with one
`prefill(&mut ctx, &ids, || false)` call for the pipeline. A temporary benchmark exposed this
crate-private method. The serial control uses the new shader and paired weights. Alternate
the order each round, synchronizing both devices. Rates below are medians after a warmup.
The original control uses `d09abe78` and separate projections. The freshly built llama.cpp
reference at `08c00f2` uses its own generator and Vulkan layer placement. Its numbers are
three-run averages, so small differences near parity should be treated cautiously.

| Prompt | Original | New serial | New pipeline | llama.cpp default | llama.cpp without stream-K |
| --- | ---: | ---: | ---: | ---: | ---: |
| 512 | 959.6 | 1,049.9 | 1,446.9 | 1,471.5 | 1,603.1 |
| 2,560 | 890.5 | 959.2 | 1,749.2 | 1,415.2 | 1,535.3 |
| 2,560 with draft | — | 904.8 | 1,450.2 | — | — |
| 2,560 with FP8 global KV | — | 950.2 | 1,761.7 | — | — |

The pipeline gained 51% and 96% against the original at 512 and 2,560. It is 1.7% below
the default reference at 512 and 23.6% ahead at 2,560. With `GGML_VK_DISABLE_STREAM_K=1`
the respective gaps are −9.7% and +13.9%. With only `GGML_VK_DISABLE_COOPMAT2=1` llama.cpp
measured 1,316.7 and 1,271.0. Compilation overlapped some native measurements. A separate
seven-run check without concurrent builds measured 1,447.4 at 512. Moving one layer to the
primary (17 on the secondary) measured 1,460.1. One exploratory 17-layer run reached 1,475.3.
Eight 64-token chunks with paired weights reached only 1,257 tokens/s.
The shorter prompt does not consistently match the default reference.

With the original 18-layer split, 64 ordinary generation steps ran at 33.64 tokens/s after
512 and 34.39 after 2,560. FP8 after 2,560 gave 34.17 over 24 steps. DFlash produced 73
tokens in eight blocks at 98.21 tokens/s. Serial and pipelined runs agreed on every last-row
logit bit and subsequent token for each configuration. The full FP16 512-token vector also
matched the old unpaired implementation. No Vulkan CPU fallbacks were reported.

To compare serial and pipelined execution on Vulkan devices 0 and 1, set `GLIMMER_GGUF`
to the target file and run the following opt-in test. Optionally set `GLIMMER_FP8=1` or
`GLIMMER_DRAFT` to the draft file. It uses 4,608 positions for both lengths, warms each
path, alternates their order, and checks the next two steps. It reports prompt rates only.

```sh
cargo test --locked -p moqui-ml --lib --features vulkan vulkan_pipeline_prompt -- --ignored --nocapture
```

### Identical Assist inputs

Captured the 63 helper input frames from the seed 9 shared-word negative and unknown-tool
recovery scenarios. Replayed those exact bytes into fresh helpers, preserving the captured
tool responses, times, seed and session order. A diagnostic copy of the script collected token
IDs, final prompt logits before sampling and the lengths of accepted verification blocks.
The capture and per-token diagnostics remain private local test artifacts.

The first pass (`ee6c64c6`), previous default (`d09abe78`) and new production helper
(`05871b2b` with paired weights and the pipeline) agreed on all 12 calls. Seven pipeline
calls covered 15,158 tokens across five generations. The other seven reused enough history
to stay on the shorter path.

The shared-word negative still chose Metrics instead of Artifacts. Unknown-tool recovery passed.
Across 87,767 input tokens (70,603 reused), all 2,424,576 final-row FP32 logit values matched bit
for bit. All 944 output IDs and 141 verification block lengths matched. Each run accepted
803 of 2,115 draft proposals. Visible text, finish reasons and token counts also matched.

On the first build, changing only the prompt times from 16:34 and 16:35 to 14:27
and 14:39 changed eight of twelve generations. Subsequent messages stayed fixed to the
captured history even after different output. This control measures sensitivity to the
clock and cache reuse. It cannot explain every difference in the 75 interactive runs.

### Interactive Assist on the pipeline

The unchanged [Assist protocol](#assist) used the same host, an isolated copy of the runtime,
the updated script and a fresh helper with FP16 global KV. The older host reports a helper
build revision difference at startup. The evaluation completed on the new helper.

| FP16 build, seeds 7–9 | Pass | All three seeds | Wrong calls | Expected approvals |
| --- | ---: | ---: | ---: | ---: |
| First pass | 68/75 | 21/25 | 15/402 | 75/75 |
| Second pass | 66/75 | 20/25 | 16/399 | 75/75 |
| Pipeline | 65/75 | 20/25 | 13/393 | 75/75 |

Seed 7 passed 22/25. Across the three seeds, 62 cases passed on both the second pass and
the pipeline, six failed on both, four changed to failures and three to passes. Unknown-tool
recovery passed all three times. All three shared-word negatives and bulk-change plans
failed, plus two resolved-date queries, one permission refusal and one tool call written
as text. There were no repairs or invented references. The observed pass rate is slightly
lower. The two fixed scenarios provide no evidence of numerical regression there, and
the live sample cannot establish equivalence for the other cases.

### Long prompts and regression checks

Repeat the [standalone retrieval test](#retrieval) with the normal 120-second deadline and
primary-heavy placement. Each case ran once with a warm model. Seconds to first token include
template handling and tokenization. Peak memory is the device-wide reading on each card in MiB.

| Actual tokens | Label returned | Earlier FP16 / FP8 s | Pipeline FP16 / FP8 s | FP16 peaks | FP8 peaks |
| ---: | --- | ---: | ---: | ---: | ---: |
| 7,934 | CEDAR-482 | 9.67 / 9.17 | 6.85 / 6.99 | 15,835 / 5,831 | 15,834 / 4,711 |
| 32,511 | MANGO-931 | 44.81 / 41.93 | 32.52 / 32.57 | 15,835 / 5,863 | 15,834 / 4,743 |

With INT4 global KV the same 7,934-token test returned CEDAR-482 in 6.05 seconds to
first token (15,833 / 5,306 MiB). This single label tests the page-boundary path only.
No new 128k or million-token accuracy claim follows from these checks.

The Candle Vulkan backend, quantized and multi-row products, fused operations and attention
tests passed, including the focused products on both NVIDIA devices and AMD integrated graphics.
The standalone shader metadata test and Clippy passed. The new two-device test passed with
FP16 (1,454 and 1,690 tokens/s). With Vulkan enabled the ML and helper suites passed 454 tests
with 76 ignored. Eight type-generation tests, both workspace lints, package checks, clients
and Android passed. The framework run failed one SMTP timeout test in `moqui-mail`, which
passed twice in isolation. All other framework stages passed.

## Next experiments

1. Close the remaining 512-token gap. Measure per-stage idle time and synchronization on
   both cards, separately for the first, middle and final 128 rows. Compare against both
   llama.cpp configurations above. Keep the unpaired implementation as a numerical control.
2. For single-token generation, measure contiguous reads and reduction cost, then test
   fusing residual addition and normalization. Check DFlash acceptance on identical prompts.
3. For grouped FP8 beyond 128k, process the cache in segments and carry online softmax state
   between segments. Check the crossover, concurrent memory and retrieval before trying 1M.
4. Capture the resolved-date, permission and bulk-plan cases at the helper boundary as well.
   Use the same scripted conversation and clock on both sides and report the first differing
   input, logits, sampled ID or tool result.

## DASLab IQ3_XXS on Vulkan

The [DASLab files and accuracy checks](Glimmer-Validation.md#daslab-iq3_xxs) use a different
target, draft and projector from the INT4 experiments above. The control is the first
working mixed-format build (Candle `c0bdaac0`). Compare it with Candle `7e102045`
on the same 16 GiB RTX 5070 Ti and 16 GiB RTX 5060 Ti. The 5070 Ti is the primary
device. In the native split the 5060 Ti runs the first 18 of 52 layers.

### Measurements

Use the model variables from [validation](Glimmer-Validation.md#daslab-iq3_xxs) and a
release build. The benchmark uses a 4,608-token context, FP16 KV, a fresh cache for
each sample and 512-token chunks. It synchronizes both devices at phase boundaries.
Numbers are tokens per second, medians of five warm runs after one discarded run.
Each pair of columns gives prompt and subsequent greedy generation rates. Native
generation starts with token 13796 and measures at least 64 new tokens, including
the full last verification block. DFlash proposes 15 tokens per step. The longer
prompt leads to repetitive output and especially high acceptance. Use the Assist
replay to estimate the benefit for tool use.

| Native Vulkan | Prompt 512 | Decode after 512 | Prompt 2,560 | Decode after 2,560 |
| --- | ---: | ---: | ---: | ---: |
| 5070 Ti, control | 1,175 | 33.50 | 1,100 | 34.92 |
| 5070 Ti, optimized | 1,280 | 41.02 | 1,201 | 42.09 |
| Split, control | 1,099 | 26.80 | 1,395 | 27.26 |
| Split, optimized | 1,197 | 33.39 | 1,528 | 34.07 |
| Split with DFlash, control | 1,065 | 19.30 | 1,359 | 67.52 |
| Split with DFlash, optimized | 1,160 | 41.12 | 1,478 | 131.06 |

```sh
bench() {
    cargo test --release -p moqui-ml --features vulkan --lib vulkan_glimmer_rates -- --ignored --nocapture
}
(unset GLIMMER_DRAFT; GLIMMER_SPLIT=0 bench; GLIMMER_SPLIT=18 bench)
GLIMMER_SPLIT=18 bench
```

For llama.cpp `08c00f2`, a local copy of llama-bench used the same prompt IDs as
`prompt_ids` in [pipeline_tests.rs](../../crates/moqui-ml/src/ops/glimmer/pipeline_tests.rs).
The base command was `llama-bench -m "$GLIMMER_GGUF" -fa 1 -ngl 999 -b 512 -ub 512 -t 12 -r 5 -p 512,2560 -n 64`.
Use `-dev Vulkan1`, `-dev Vulkan1/Vulkan2 -ts 11/6` or `-dev Vulkan2/Vulkan1 -ts 18/34`
on this machine.

| llama.cpp Vulkan | Prompt 512 | Prompt 2,560 | Independent decode |
| --- | ---: | ---: | ---: |
| 5070 Ti | 1,804 | 1,737 | 52.65 |
| 5070 Ti first, 11/6 | 1,411 | 1,360 | 41.34 |
| 5060 Ti first, 18/34 | 1,339 | 1,297 | 43.32 |

The stock random prompt benchmark on Vulkan1 was within 1% of the
fixed prompts. Disabling stream K lowered solo prompt rates to 1,686 and 1,634.
The llama.cpp generation benchmark runs separately from prefill, so its 64-token
rate is a reference only. It does not use DFlash.

For a closer generation comparison I also timed the two phases separately in a
local llama-bench copy with `-p 0 -n 0 -pg 512,64 -pg 2560,64 -r 6`. Use the
same prompt IDs, feed 13796 as the anchor and choose each next token by argmax,
including after an end token. These are the medians of the last five iterations.

| llama.cpp Vulkan, matched procedure | Prompt 512 | Decode after 512 | Prompt 2,560 | Decode after 2,560 |
| --- | ---: | ---: | ---: | ---: |
| 5070 Ti | 1,774 | 52.38 | 1,734 | 51.53 |
| 5070 Ti first, 11/6 | 1,379 | 41.20 | 1,358 | 40.79 |

Native prompt processing improved by 9–10% and ordinary decode by 21–25%.
The native split beats the llama.cpp split on the longer prompt, but the best
native rates are still 29% and 12% below the best independent llama.cpp prompt
rates. The 5070 Ti alone is fastest for short text without the draft when it fits.
The two-card pipeline helps on longer prompts. DFlash more than doubled generation
after 512 tokens on the split and nearly doubled it after 2,560. The split with
DFlash matched the llama.cpp split within 1% on short decode.

### What changed

1. **Prompt products.** On a 512-token single-card trace, IQ3_XXS, IQ3_S and IQ2_S
   accounted for 273 ms of a 444 ms GPU wait. Prefetching packed codes and scales for
   those formats plus IQ2_XS, IQ2_XXS, Q2_K and Q3_K and using eight subgroups per
   128 × 128 tile raised a three-run median from 1,168 to 1,295. Doubling the inner
   step from 32 to 64 reduced this to about 1,010. Prefetching activations as well
   gave only another 1% and was left out.
2. **Small pipeline stages.** The 128-token subdivisions of a short split prompt
   could leave multiprocessors idle. Require a full grid with at least one workgroup
   per reported multiprocessor before selecting the large tile. The split rate rose
   from about 1,048 to 1,200. Pairing the 52 Q8_0 key/value projections gained less
   than 1% solo and lost ground on the split. Varying the split and subdivision
   width gave no consistent improvement across both lengths.
3. **Decode.** Reuse the same input loads for eight output rows and unpack the
   signs and indices together for IQ3_S, IQ3_XXS and IQ2_S. Keep the lane order,
   FP32 accumulation, subgroup reduction and optional residual addition. The
   128-token probe improved from 35.9 to 43.9 generated tokens/s.
4. **DFlash.** A 16-column verification tile with 64 output rows and 128 values per
   inner step avoids wasting work on extra columns. On a 48-token probe, the best
   narrow variant raised generation from 21.9 to 42.5. A subsequent profile still
   spent 11.3 ms in 104 Q8_0 products per step. Extending the narrow tile to Q8_0
   and then IQ4_XS, IQ1_M, IQ1_S, Q2_0 and Q6_K took a separate 64-token probe from
   36.6 to 42.3 and then 46.9. The IQ4_XS loader must restart the two nibble halves
   at every 32-value group on the wider inner step.

These specializations require compatible NVIDIA subgroup and tile geometry. Partial
tiles and unsupported devices keep their prior paths. The NV cooperative matrix 2
experiment with FP32 accumulation was slower (740–1,097 at 512). FP16 accumulation
reached 1,483 but changed 202,046 of 202,048 last-row logits with a maximum absolute
difference of 0.0802. Neither variant ships.

### Correctness and next experiments

The SHA-256 digests of all 202,048 final FP32 logits matched the original helper,
on both device layouts and with DFlash loaded on the split. The prefixes were
`625afdffe916` (512) and `911596e39581` (2,560). Serial and pipelined runs also
matched each other bit for bit on the same devices, including the next ordinary
and verified steps. The rate runs recorded no Vulkan fallbacks. The two-card
pipeline with the draft loaded raised the 512-token median from 977 to 1,160
and the 2,560-token median from 919 to 1,476 in that alternating comparison.

For the [Assist baseline](Glimmer-Validation.md#daslab-baseline-on-linux), I recorded
the original helper protocol locally, including the clock-dependent prompt text,
tool results, cache history and seeds 7, 8 and 9. Replaying those inputs on the
release helper pinned to `7e102045` reproduced all **423 generation results**
after removing timings and all **45,691 streamed chunks** exactly. Both runs
accepted 38,296 of 111,015 proposals in 7,401 steps.

| Sum of helper timings | Control | Optimized | Reduction |
| --- | ---: | ---: | ---: |
| Prefill | 540.6 s | 518.2 s | 4% |
| Decode | 1,436.4 s | 805.9 s | 44% |
| Combined | 1,977.0 s | 1,324.1 s | 33% |

The Assist prompts include partial tiles and cached prefixes. Both runs overlapped
some CPU builds. These sums exclude host work such as executing tools. The replay
checks the exact responses behind the original score. It does not re-run the judge
or change its qualification.

### IQ3_XXS prompt scheduling

This pass starts at Candle `7e102045` and uses the same GGUF, devices and
[benchmark procedure](#measurements). At 512 tokens the 5070 Ti spent 84 ms
on IQ3_S, 82 ms on IQ3_XXS and 67 ms on IQ2_S out of a profiled 395 ms.
Q3_K, Q2_K, IQ2_XS and IQ2_XXS together accounted for another 94 ms.

#### Experiments

For the matrix tests, take one up and one down projection per format for
IQ3_S, IQ3_XXS and IQ2_S, with 512 input rows and widths 6,656 and 19,968.
The time below is the sum of the six median GPU times, without weighting
by how often the model uses each shape. The short whole-model trials used
a warmup and three or four measured prefill runs.

* Replacing the grid lookup with a constant changed 11.86 ms to 11.71 ms.
  Omitting the signs instead gave 11.66 ms. Omitting the weight fetch gave
  10.13 ms. These artificial experiments isolate costs and produce invalid
  products. Changing the shared-memory padding also failed to help.
* Feeding cooperative matrices from registers required shuffling values
  across lanes. Even with the correct lane mapping and matching logits,
  the model fell to 1,106 tokens/s. Double buffering also cost more than
  the barriers it saved.
* Splitting the inner dimension into two or four partial products and
  reducing them in a second dispatch reached 1,340 tokens/s on one card
  and 1,313 on two. The different FP32 reduction order changed logits.
  On four-way splits of underfilled grids, **8 of the first 25 recorded
  Assist generations changed text** and 11 changed usage. The sample counts individual calls
  within tasks. We excluded split K.
* Packing FP16 inputs before the product looked good in isolation.
  Including conversion, the best three-format run reached 1,334 tokens/s
  against 1,333 with the original inputs. Transposing each weight field
  across 16 rows without adding bytes reduced the six-product total from
  11.21 to 11.04 ms with the same tile order. That would also require new
  decode and verification paths to share one copy of the weights.
* Removing the input row check for complete tiles of all seven packed
  formats reached 1,308 tokens/s. Visiting adjacent token tiles for the
  same weight panel reached 1,339. Extending the specialization to IQ1_S,
  IQ1_M, Q2_0, IQ4_XS and Q6_K gave no consistent gain.

#### Selected kernels

Candle `fff13e6d` uses the new tile order and unchecked activation loads only
on full dense prompt tiles. It keeps FP32 accumulation in the original
order and uses the existing GGUF bytes. Partial tiles, expert routing,
16-token verification and single-token decode keep their previous paths.

The tile dimensions below are weight rows by tokens. For a 128-token
pipeline stage, use 64×64 tiles if a 128×128 grid would give fewer than two
workgroups per streaming multiprocessor. For longer aligned prompts with
at least 4,096 outputs and over twice as many input channels, use 64×128.
IQ2_S stays at 128×128 on these deep projections because narrowing its
panel increased the 512-token down projection from 2.03 to 2.16 ms.
The remaining full prompts use 128×128. The dispatch still requires the
NVIDIA 32-lane cooperative path and checks alignment and device limits.

#### Results

Five warm samples per case, in tokens/s. I reran the old pin with the same
prompt IDs and a one-token decode probe. Decode rates come from the new
build with 64 generated tokens, including any extra tokens in the last
DFlash block. For llama.cpp I reran the fixed-prompt benchmark above with
stream K enabled.

| Vulkan placement | Prompt 512 | Prompt 2,560 | Decode after 512 | Decode after 2,560 |
| --- | ---: | ---: | ---: | ---: |
| 5070 Ti, old pin | 1,282 | 1,208 | — | — |
| 5070 Ti, new pin | 1,351 | 1,261 | 41.11 | 42.25 |
| Split 18/34, old pin | 1,197 | 1,529 | — | — |
| Split 18/34, new pin | 1,254 | 1,636 | 33.45 | 34.26 |
| Split 18/34 with DFlash, new pin | 1,186 | 1,565 | 41.44 | 131.89 |
| llama.cpp 5070 Ti | 1,804 | 1,737 | — | — |
| llama.cpp 5070 Ti first, 11/6 | 1,387 | 1,357 | — | — |

At 512 tokens this gains **5.4% solo and 4.8% split**. The fastest native
run remains **25.1% below llama.cpp**. Closing the gap at this length would
require cutting about 95 ms from 379 ms. At 2,560 tokens the pipeline
gained 7.0% and came within 5.8% of the fastest llama.cpp result.

The SHA-256 digests of all 202,048 last-row FP32 logits matched the old pin
for both prompt lengths in all three native configurations. All runs reported
zero Vulkan fallbacks.

#### Seeded Assist replay

I replayed the captured [67/75 Assist baseline](Glimmer-Validation.md#daslab-baseline-on-linux)
with seeds 7, 8 and 9 and the same DFlash draft. All **423 generation
results** matched after removing timings. All **45,691 streamed chunks**
matched in order. The draft accepted 38,296 of 111,015 proposals across
7,401 steps, unchanged. This checks the generations behind the baseline
score without rerunning the judge.

Summed prefill time fell from 518.2 to 505.4 seconds (2.5%). Decode went
from 805.9 to 808.7 seconds. The corpus includes partial prompts and
cached prefixes, and both runs overlapped CPU builds. The 512-token
benchmark gives a cleaner measure of the effect on full prompt tiles.

#### Next experiments

1. Time the individual IQ3 and IQ2 projections on both backends with the
   same dimensions, precision and inputs. Compare the cost of producing
   FP16 inputs separately from the matrix products. The 95 ms gap is
   larger than the entire attention and normalization time at 512 tokens.
2. In [Glimmer's forward pass](../../crates/moqui-ml/src/ops/glimmer/mod.rs),
   try writing the tiled FP16 inputs as part of RMS normalization and
   sharing them across the gate and up projections. Retain FP32 results
   for paths that consume them. Check scaling and rounding against the
   original shader before measuring whole-model throughput.
3. On two cards, measure time spent filling and draining the 128-token
   stages and vary the layer split. Compare with the single-card time at
   512 as well as sustained throughput at 2,560. Require the same logits
   and replay the captured requests for any candidate default.

#### Where to resume after NemoChonk

Use MR Moqui `d2be25302` and Candle `fff13e6d` as the checkpoint. The next
Candle update adds MXFP4 for [NemoChonk](NemoChonk.md). Recheck the 1,351
tokens/s single-card run before comparing new kernels. The first target is
1,804 tokens/s at 512 on that card. Measure the gate, up and down projections
with their actual mix of IQ3_XXS and IQ2_S, then try experiment 2 only if
input preparation accounts for a meaningful part of the missing 95 ms.
Keep the 1,636 tokens/s split run at 2,560 as a separate guard against
trading away pipeline throughput. A DFlash decode gain alone does not
close the prompt gap. Preserve the full-logit comparison and seeded
Assist replay above, including the order of streamed chunks.
