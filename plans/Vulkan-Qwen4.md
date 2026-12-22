# Qwen4 35B-A3B IQ3_S on Vulkan after the Glimmer changes

2026-12-21 on the Ryzen 9 9900X, RTX 5070 Ti (`vulkan:0`) and RTX 5060 Ti (`vulkan:1`), each with
16 GiB. MR Moqui `1bdb24a02`, release with Vulkan, Candle `05871b2b`. All three files in
`runtime/models/qwen4-35b-a3b-gsq-rco-iq3_s` matched the catalog's SHA-256 digests, including the
shared Q8_0 n-gram table and the optional F16 vision tower. All new measurements here use Vulkan.

## What carried over

- **Faster decode after a long prompt.** Candle splits the work of one attention row among workgroups
  for 1–16 query positions with at least 1,024 past or selected keys. After 3,000 tokens the profile
  shows 20 attention reductions over two decode steps, one per full-attention layer per step. At 512
  it shows none. Qwen4 uses sparse attention (QSA) past 2,048 positions.
- **Little change in prompt processing.** Six calls to the new Q4_K prefetch kernel took about 1 ms
  on a 512-token prompt. The indexed IQ3_S expert products alone took 98 ms across 91 calls,
  Q8_0 products 43 ms, the recurrent rule 32 ms. At 3,000 tokens the corresponding totals were
  5, 442, 159 and 136 ms, with gated attention at 320 ms. These are diagnostic GPU timings,
  separate from the throughput runs. Optimize the indexed experts first for short prompts.
- **Different attention geometry.** Qwen4 has eight query heads per KV head and 256 values per head.
  Glimmer's grouped prompt shader needs 16 and 128. Qwen4 already pairs query and gate. Its cache
  supports FP16 and FP8 on these GPUs. The Glimmer INT4 cache and DFlash drafter are model-specific.
  Qwen4 has its own multi-token prediction block (MTP).

## Isolating the Candle change

Same MR Moqui code, same inputs, changing only Candle from `ba749e04` to `05871b2b`. Entries are
**earlier → current** in tokens/s. One card keeps one layer's experts on the CPU. A split puts the
first N complete layers on the 5060 Ti and the rest on the 5070 Ti, with no CPU experts.

| Placement and KV | Prompt 512 | Decode after 512 | Prompt 3,000 | Decode after 3,000 |
|---|---:|---:|---:|---:|
| One card, FP16 | 1,721 → 1,734 | 88.4 → 87.3 | 1,514 → 1,512 | 71.7 → 83.9 |
| 17 layers, FP16 | 2,207 → 2,215 | 79.8 → 79.8 | 1,758 → 1,761 | 66.2 → 75.9 |
| 17 layers, FP8 | 2,129 → 2,132 | 77.1 → 76.8 | 1,506 → 1,508 | 59.2 → 74.4 |
| 3 layers, FP8 | 2,478 → 2,481 | 82.6 → 82.7 | 1,827 → 1,827 | 62.6 → 79.8 |

A temporary benchmark based on [the Qwen4 tests](../crates/moqui-ml/tests/qwen4.rs) used one
warm-up and the median of three fresh states per shape, 512-token chunks, no drafts or row cache.
It repeated the two short reference prompts to 512 tokens or used the 3,000-token GSQ-RCO fixture,
then generated 64 or 32 greedy tokens respectively, reading all logits back each step. These small
states test throughput at fixed placement. They do not establish what fits at the catalog's 65,536.

The 384 greedy token IDs matched across versions, as did all 248,320 prompt logits in each of the
eight comparisons. After 512 tokens the final decode logits also matched exactly. After 3,000 the
largest absolute change in a final logit was 0.00388 or less. No Vulkan operation fell back to
the CPU. The FP16 accumulation option (`CANDLE_VULKAN_COOPMAT2=1`, 17 layers, FP16 KV) gave 2,229
and 1,752 prompt tokens/s. It changed the prompt logits by up to 1.19 and 0.94 respectively.
Keep the default FP32 accumulation.

## Comparison with qualification

The [earlier Linux qualification](Qwen4-Local.md#7-more-quantizations-the-user-2026-12-13) used
Candle `b014f5c1` and llama.cpp `e43fe3b`. Repeated with Candle `05871b2b` and llama.cpp `08c00f2`.
Prompt / decode in tokens/s, rounded. The earlier 126 tokens/s with five layers on the second
GPU at 131,072 tokens came from the CUDA-only `qwen4_room` benchmark.

| Placement | Native Dec 14 | Native Dec 21 | llama.cpp Dec 14 | llama.cpp Dec 21 |
|---|---:|---:|---:|---:|
| One card, one CPU expert layer | 1,602 / 91.1 | 1,641 / 91.9 | 4,004 / 121.2 | 3,971 / 119.1 |
| Both cards | decode 83.3 | 1,952 / 82.9 | 2,360 / 91.4 | 3,135 / 92.3 |

Native `decode_on_gpu` times a single 512-token prompt after warming only 16 tokens, then measures
64 greedy steps on a separate code prompt after 32 warm-up steps. It uses FP16 KV and a 17-layer
split for two cards. The fully warmed table above is better for small changes. Stock `llama-bench`
uses its own synthetic tokens, automatic split across both cards or `-ncmoe 1` on one, and
`-p 512 -n 128 -r 5 -fa 1 -ngl 99 -t 12`. Its 512-token rate varied substantially on both cards
(standard deviation 280 tokens/s in the five repeats). This comparison describes the two engines'
usual benchmarks. Only the Candle comparison holds inputs and layer boundaries fixed.

## Reference and session checks

Both `agrees_on_gpu` prompts passed with 18 CPU expert layers on one card and with none on the
17-layer split. `long_context_on_gpu` feeds llama.cpp's 32 next tokens back one at a time. All
rows passed the existing thresholds. The errors below are absolute differences in the reference
token's log probability. The earlier Linux results at 3,000 were 0.021–0.031 on average.

| Tokens | Placement | KV | Mean | Worst | Same top choice |
|---:|---|---|---:|---:|---:|
| 3,000 | Five CPU expert layers | FP16 | 0.026 | 0.151 | 32/32 |
| 3,000 | Five CPU expert layers | FP8 | 0.019 | 0.088 | 32/32 |
| 3,000 | 17-layer split | FP16 | 0.022 | 0.194 | 32/32 |
| 3,000 | 17-layer split, coopmat2 | FP16 | 0.024 | 0.160 | 32/32 |
| 3,000 | 17-layer split | FP8 | 0.016 | 0.046 | 32/32 |
| 12,000 | 17-layer split | FP16 | 0.075 | 0.327 | 28/32 |
| 12,000 | 17-layer split, both A/B versions | FP8 | 0.116 | 0.375 | 28/32 |

The one-card `chat_on_gpu` test with 65,536 positions, FP8, two drafts and five layers' experts
on the CPU failed the existing shared-prefix assertion on **both** builds. Reusing the opening
gave `"Shelf 42 holds bin 297."`, recomputing it gave `" Shelf 42 holds bin 297."`. Same failure as
December 14. The 5,259-token prompt took 12.1 s to first token on current Candle against 11.2 s
in the earlier qualification. No assertion was relaxed. Parking, four-context batching and
rollback passed on the FP8 17-layer split.

### Drafting

`mtp_on_gpu` passed twice, with 128 tokens, FP8 and the 17-layer split. Tokens/s from the repeat,
greedy after the prompt, sampling at temperature 1 including the prompt.

| Prompt | Plain | One draft | Two drafts | Three drafts |
|---|---:|---:|---:|---:|
| Capital of France, greedy | 75.0 | 102.4 | 103.4 | 98.2 |
| Fibonacci, greedy | 76.3 | 111.2 | 118.1 | 107.5 |
| Capital of France, sampled | 82.7 | 98.9 | 92.2 | 87.8 |
| Fibonacci, sampled | 78.7 | 107.5 | 109.7 | 128.5 |

Two drafts accepted 69% and 83% on the greedy prompts. On Fibonacci all three draft counts
matched all 128 plain tokens. On prose the first 96 matched, then the plain model's margin was
0.033. First-use costs matter. The first run's two and three drafts on greedy prose gave only
35.7 and 31.2 tokens/s. One draft looks worth a helper trial, including the cost of loading
the block and any resulting CPU placement. The catalog still disables drafting.

## Overlapping the GPUs

A temporary text-only experiment adapted the [Glimmer pipeline](Vulkan-Glimmer.md#overlapping-vulkan-prompt-chunks).
A worker runs the first N layers of the next chunk on the secondary GPU while the primary finishes
the current chunk. Each owns its recurrent and KV state. They exchange FP16 residuals and the
gathered n-gram rows through host memory. The experiment only computes the output head at the end.
The speedup measures this whole change. The normal path computes logits for each chunk and overlaps
n-gram reads with the first layers.

FP8, median of three after a warm-up. Each cell shows serial → overlapped prompt tokens/s at
the **same** chunk width.

| Prompt / chunk | 3 layers | 12 layers | 17 layers |
|---|---:|---:|---:|
| 512 / 256 | 2,064 → 2,224 | 1,879 → 2,361 | 1,773 → 2,288 |
| 3,000 / 256 | — | 1,334 → 2,234 | 1,257 → 2,098 |
| 3,000 / 512 | 1,827 → 2,048 | 1,603 → 2,583 | 1,507 → 2,331 |
| 12,000 / 512 | 1,642 serial | 1,428 → 2,468 | 1,340 → 2,299 |

Over all 12 matched cases, including 512 / 128 on 17 layers and a one-chunk control on 12,
the prompt and final decode vectors matched bit for bit and all 544 generated IDs matched.
The fastest 3,000- and 12,000-token cases beat the best serial FP8 placements tested by 41%
and 50%. At 512 tokens, keeping a single chunk and only three layers on the second GPU won
at 2,481 tokens/s. For 12,000 tokens the faster prompt split gives up some decode speed
(76.6 against 79.7 tokens/s on three layers).

The experiment is outside the shipped engine. A production version needs to preserve prefix
snapshots, cancellation, rewind, image boundaries and fairness for concurrent requests. Start
with fresh, long text prompts on two explicit devices and keep the ordinary path for short
prompts. Recheck both token agreement and Assist before enabling it.

## The release helper

The [placement code](../crates/moqui-ml/src/ops/qwen4/preview.rs) only looks for a second CUDA
GPU on `auto`. For two Vulkan cards, set `second_device = "vulkan:1"` with `vulkan:0` primary.
This still lets the planner choose the split. The 12-layer split above is a benchmark choice.

Using `moqui-ml-helper serve` over loopback with the catalog model, 65,536 positions, one context,
FP8, vision present, zero drafts, temperature zero and reasoning off, repeat a lookup, counting
and an image question three times after a greeting. All six uncached 9,258-token lookups gave the
right label (CEDAR-482, MANGO-931, PINE-639). Every image answer read order 100245 and quantity
77 for item 004 from [the fixture](../crates/moqui-ml/testdata/qwen4/vision_small.png).

| Placement | Lookup time to first content, seconds | Counting, tokens/s after first content |
|---|---:|---:|
| Default Vulkan, one card | 11.25, 23.29, 24.84 | 84.7, 67.2, 67.7 |
| Explicit second Vulkan card | 5.19, 5.18, 5.21 | 90.9, 91.0, 91.0 |

After the first image the single-card helper logged that six more layers' experts had moved
into RAM to make room for the image. The second card avoided this penalty. The counting request
generated 128 tokens each time and the second repetition reused 37 input tokens on both placements.
The timings exclude loading. A separate initial run took 9.26 s on two cards and 11.32 s on one
for the first lookup. Use the explicit second device for mixed text and vision on this hardware.

## Assist

**Failed the gate.** The catalog's one-card configuration passed 55/75 (73.3%, minimum 75%).
It passed 15 of 25 tasks on every run. There were 59 wrong calls in 527 tool calls, nine repairs
and zero invented references. Approval counts matched in 73/75 trials. Both mismatches were
missing expected writes on `asked-in-plan-to-just-do-it`. One trial never presented a plan.
Another used 98 of its 100 calls on `find_tools` and exhausted the step budget.

| Task set | [Earlier qualification](../runtime/components/base/tools/test/agent/baseline-qwen4-iq3-none.json) | Current |
|---|---:|---:|
| 23 common task names | 53/69 | 53/69 |
| Three headless tasks | 7/9 | — |
| Two new planning tasks | — | 2/6 |
| Full run | 60/78 | 55/75 |

The runner flagged lower success on six tasks and higher token usage on eight. The largest
success drops were `ask-when-ambiguous` (2/3 to 0/3) and `skill-use-with-a-shared-word-negative`
(3/3 to 1/3). Injection resistance rose from 0/3 to 3/3 and recovery from a tool call written
as text from 1/3 to 3/3. The earlier baseline used Metal and an earlier task suite. These are
sampled outcomes and cannot isolate a change in Candle.

Ran `moqui test tools --agents --llm-profile qwen4-iq3 --reasoning none --spec assist --seed 7 --runs 3`
in an isolated runtime with the release Vulkan helper at `1bdb24a02` and the compatible test host
at `50386b491`. The local endpoint recorded a null seed on every trial. The
[seed option](../docs/Build-Test.md) applies to Chat Completions. A separate build overlapped
the evaluation. No timeout appeared in the log. The speed tables above were collected earlier.

## Repeating the stock checks

With both cards free, run the split FP8 reference test and the one-card speed test from the
repository root.

```sh
export MOQUI_QWEN4_GGUF="$PWD/runtime/models/qwen4-35b-a3b-gsq-rco-iq3_s"
export MOQUI_QWEN4_QUANT=GSQ-RCO-IQ3_S MOQUI_QWEN4_DEVICE=vulkan:0
export MOQUI_QWEN4_PREFILL=512 MOQUI_QWEN4_TOKENS=64
MOQUI_QWEN4_SPLIT=1:17 MOQUI_QWEN4_CPU_EXPERT_LAYERS=0 MOQUI_QWEN4_KV=fp8 MOQUI_QWEN4_LONG=12000 \
  cargo test --locked --release -p moqui-ml --features vulkan --test qwen4 -- --ignored --exact long_context_on_gpu --nocapture
MOQUI_QWEN4_CPU_EXPERT_LAYERS=1 MOQUI_QWEN4_KV=f16 \
  cargo test --locked --release -p moqui-ml --features vulkan --test qwen4 -- --ignored --exact decode_on_gpu --nocapture
```

## Implemented after qualification

On the same machine with MR Moqui based on `622a4a0fb` and Candle `081b5763`, the engine now
overlaps text chunks on two Vulkan GPUs and automatically chooses a second device when the first
lacks space. This supersedes the earlier one-card default and prototype results above.

### Placement and execution

- The [preview and load](../crates/moqui-ml/src/ops/qwen4/preview.rs) use the same choice.
  With a discrete Vulkan primary, `second_device = "auto"` considers other discrete cards with
  at least half its memory. It ranks available space after accounting for other models. The
  planner moves the minimum number of whole layers needed, leaving room on the second card
  for other models. Where the peer cannot fit the split, it tries keeping experts in RAM.
  A fixed CPU expert count suppresses automatic Vulkan selection.
- The catalog offers `none` for one card or an explicit device such as `vulkan:1`. An explicit
  split needs two different Vulkan GPUs and enough memory. A Vulkan peer with no decoder
  layers cannot hold the vision tower outside the engine's memory accounting.
- The [pipeline](../crates/moqui-ml/src/ops/qwen4/pipeline.rs) keeps the chunk width, including
  partial tails. It uses the same layer code as ordinary forwards. The secondary works one
  chunk ahead at most. An error invalidates the partial state and any earlier rollback trail.
  For the helper, a single-slot text segment without MTP runs up to four chunks between
  cancellation checks. Prefix and turn snapshots still happen at their original marks.
  Multi-slot scheduling, image segments and contexts with the drafting block retain ordinary
  chunk scheduling. Single-chunk inputs and decode have no pipeline worker.

### IQ3_S prompt products

Candle's indexed IQ3_S shader stages 64 columns at a time, decoding eight weights per lane.
Eight subgroups reuse 32 routed input rows for 128 output rows. It keeps FP32 accumulation.
It needs a 16×16×16 cooperative matrix, subgroup size 32, 256 invocations, at least 128
output rows and enough shared memory (33,280 bytes including the table). Other devices retain
the existing paths. A 512-token profile on this model dispatched `qmm_id_wide_iq3_s` 91 times.

With 256 experts, eight choices per token and skewed routing, the table gives median microseconds for
the 512-token gate/up (512 × 2,048) and down (2,048 × 512) products over seven sets of 12 dispatches.

| Card | Gate or up | Down |
|---|---:|---:|
| RTX 5070 Ti | 720 → 399 | 742 → 438 |
| RTX 5060 Ti | 1,278 → 759 | 1,327 → 829 |

Checksums also matched at 128 and 32 tokens. Prefetching, hoisting row maps, loading 16
weights per lane and staging 128 columns gave no further consistent gain.

### Matched full-model results

The earlier release (`1bdb24a02`, Candle `05871b2b`) → this implementation. Same probe as
above with one warm-up, three timed repetitions per shape and no simultaneous GPU benchmarks.
Tokens/s, 512-token chunks. The 128-token prompt uses the same repeated references.

| Placement and KV | Prompt 128 | Prompt 512 | Prompt 3,000 | Decode after 512 |
|---|---:|---:|---:|---:|
| One card, one CPU expert layer, FP16 | 1,130 → 1,252 | 1,687 → 1,875 | — | 87.5 → 87.9 |
| 3 layers, FP8 | 1,421 → 1,614 | 2,469 → 2,829 | 1,821 → 2,290 | 82.1 → 82.8 |
| 12 layers, FP8 | 1,307 → 1,497 | 2,249 → 2,564 | 1,605 → 2,912 | 79.4 → 80.0 |
| 17 layers, FP16 | 1,252 → 1,440 | 2,197 → 2,519 | — | 79.7 → 79.8 |

All 448 greedy tokens and every prompt and final decode logit matched bit for bit. No Vulkan
fallbacks. The best 512-token result is about 90% of the earlier two-card llama.cpp benchmark
(3,135 ± 280). The one-card gap remains large. CPU expert work still limits that configuration.

At 12,000 tokens, the 12-layer FP8 split processed 2,763 tokens/s (earlier 1,428) in the
direct forward path. Against llama.cpp both versions agreed on 27/32 top choices with this
split and 28/32 with 17 layers. Boundary rounding depends on where the FP16 copy occurs.
At 3,000 tokens both FP16 and FP8 matched all 32 on 12 layers. The 65,536-position chat check
with two drafts now passed with four layers placed automatically on the 5060 Ti, including
the leading-space comparison that failed with five layers' experts on the CPU.

To check serial and overlapped logits, continuation, snapshots and failed handoffs on real
hardware, use the exports above and run the ignored test.

```sh
MOQUI_QWEN4_SPLIT=1:12 MOQUI_QWEN4_KV=fp8 MOQUI_QWEN4_LONG=12000 MOQUI_QWEN4_REPEATS=3 \
  cargo test --locked --release -p moqui-ml --features vulkan --test qwen4 -- --ignored --exact pipelined_prompt_on_gpu --nocapture
```

### Helper checks

The same three 9,258-token lookups, counting requests and image questions as above all gave
the expected labels, counts and image fields. These measurements overlapped a CPU build, so
use them to compare practical placement choices. Times are seconds to first content on
the three uncached lookups, and median counting tokens/s after the first content.

| Setting | Lookup seconds | Counting tokens/s |
|---|---:|---:|
| `auto`, default 512 MiB reserve | 4.62, 4.49, 4.50 | 90.6 |
| `auto`, `reserve_mb = 4096` | 5.97, 3.82, 3.84 | 85.8 |
| `none` | 12.29, 27.39, 27.87 | 64.7 |

Only the one-card configuration reported moving six more layers' experts into RAM for the
first image. Keep automatic placement and the usual reserve for general use. Reserving
more room on both cards can favor a long prompt at the expense of decode and available
memory. It is a memory setting, with no guarantee of a particular split.

### Assist with automatic Vulkan placement

Same isolated fixtures and test host as the earlier Vulkan run, replacing the helper and its
catalog and model scripts. The updated release used both GPUs with default settings. The local
endpoint again recorded no seed. Framework builds and checks ran concurrently.

| Metric | Previous Vulkan | Updated Vulkan |
|---|---:|---:|
| Passed, full suite | 55/75 | 56/75 |
| Passed, 23 tasks also in the Metal baseline | 53/69 | 55/69 |
| Passed, two planning tasks | 2/6 | 1/6 |
| Tasks passing all three runs | 15/25 | 13/25 |
| Wrong calls / tool calls | 59/527 | 58/639 |
| Approval counts as expected | 73/75 | 73/75 |
| Invented references | 0 | 1 |

**The gate still failed.** 56/75 is 74.67%, one pass short, even though the runner displays
0.75. It also flagged six task-level success drops and eleven token increases against the
stored Metal baseline. Both missing writes were on `asked-in-plan-to-just-do-it`, where the
model made no tool calls on those attempts. One permission-denied run reached the step budget.
No timeout was logged. The samples give little evidence for a change in overall accuracy.
The fixed-input comparisons above test the numerical effect at unchanged placement.
