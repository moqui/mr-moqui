# Qwen4 35B-A3B IQ3_S on Vulkan after the Glimmer changes

> Archived 2026-12-25: built. The draft count follows acceptance since 2026-12-25. What a later round would try is in
> [ML-Helper-Initial](../ML-Helper-Initial.md#where-speed-work-resumes).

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

A temporary benchmark based on [the Qwen4 tests](../../crates/moqui-ml/tests/qwen4.rs) used one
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

The [placement code](../../crates/moqui-ml/src/ops/qwen4/preview.rs) only looks for a second CUDA
GPU on `auto`. For two Vulkan cards, set `second_device = "vulkan:1"` with `vulkan:0` primary.
This still lets the planner choose the split. The 12-layer split above is a benchmark choice.

Using `moqui-ml-helper serve` over loopback with the catalog model, 65,536 positions, one context,
FP8, vision present, zero drafts, temperature zero and reasoning off, repeat a lookup, counting
and an image question three times after a greeting. All six uncached 9,258-token lookups gave the
right label (CEDAR-482, MANGO-931, PINE-639). Every image answer read order 100245 and quantity
77 for item 004 from [the fixture](../../crates/moqui-ml/testdata/qwen4/vision_small.png).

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

| Task set | [Earlier qualification](../../runtime/components/base/tools/test/agent/baseline-qwen4-iq3-none.json) | Current |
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
[seed option](../../docs/Build-Test.md) applies to Chat Completions. A separate build overlapped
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

- The [preview and load](../../crates/moqui-ml/src/ops/qwen4/preview.rs) use the same choice.
  With a discrete Vulkan primary, `second_device = "auto"` considers other discrete cards with
  at least half its memory. It ranks available space after accounting for other models. The
  planner moves the minimum number of whole layers needed, leaving room on the second card
  for other models. Where the peer cannot fit the split, it tries keeping experts in RAM.
  A fixed CPU expert count suppresses automatic Vulkan selection.
- The catalog offers `none` for one card or an explicit device such as `vulkan:1`. An explicit
  split needs two different Vulkan GPUs and enough memory. A Vulkan peer with no decoder
  layers cannot hold the vision tower outside the engine's memory accounting.
- The [pipeline](../../crates/moqui-ml/src/ops/qwen4/pipeline.rs) keeps the chunk width, including
  partial tails. It uses the same layer code as ordinary forwards. The secondary works one
  chunk ahead at most. An error invalidates the partial state and any earlier rollback trail.
  For the helper, a single-slot text segment without MTP runs up to four chunks between
  cancellation checks. Prefix and turn snapshots still happen at their original marks.
  At this revision, multi-slot scheduling, image segments and contexts with the drafting
  block retained ordinary chunk scheduling. [The follow-up](#pipelined-mtp) adds MTP.
  Single-chunk inputs and decode have no pipeline worker.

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

## Short prompts and two-GPU MTP

Follow-up to MR Moqui `3e026c04d`, changing Candle from `081b5763` to
[`89b0710c`](https://github.com/moqui/candle/commit/89b0710c31b2afeee693e6fc864d235dccab2b50).
Same files, release settings and Vulkan devices. **A one-layer split now beats llama.cpp's default two-card
placement at 128 tokens and comes within 0.4% at 512. Tuning llama.cpp's split moves it ahead.**
The 5070 Ti can hold the text model alone at the small test context. At 65,536 positions
with MTP or with images, plan for a different placement.

**Direct FP8 reads remain the default.** For faster dense prompt attention, set
`CANDLE_VULKAN_STAGE_FP8_256=1` before opening the Vulkan device. This stages live
FP8 entries in an FP16 scratch buffer. It can change tool choices. The initial Candle
build `a94e7560` used staging automatically. The final pin makes it opt-in after
[replaying identical inputs](#fixed-assist-replay).

### Matched prompt comparison

The temporary native probe used the earlier two reference prompts, repeated and truncated
to length. The comparison build of `llama-bench` at `08c00f2` changed only the token source
in `test_prompt`. Instead of random IDs it filled each batch with the following cycle,
indexed by position from the start of the prompt.

```text
760 6511 314 9338 369 727 73111 1393 1590 198 262 4071 5423 279 307 7324 76938 1324 71483 198
```

Each engine ran separately. Median tokens/s after warm-up. Native used FP8 KV,
512-token chunks, 4,096 positions for short prompts, no drafts and a readback of the
last logits. Each split counts the first layers on the 5060 Ti, with the rest on the
5070 Ti. llama.cpp used its default FP16 KV and benchmark context sizing, flash attention
and `-p 128,512 -n 0 -r 15 -o json -fa 1 -ngl 99 -t 12`. Its tensor split is a ratio
by device order. The engines account for the output layer differently.

| Engine and placement | Repeats | Prompt 128 | Prompt 512 |
|---|---:|---:|---:|
| Native before, 3 layers | 3 | 1,622 | 2,834 |
| Native, 3 layers | 3 | 1,747 | 3,065 |
| Native, 2 layers | 5 | 1,771 | 3,161 |
| Native, 1 layer | 5 | 1,806 | 3,287 |
| Native, 5070 Ti alone, all experts on GPU | 5 | 1,885 | 3,517 |
| Native, staged, 3 layers | 3 | 1,792 | 3,252 |
| Native, staged, 2 layers | 5 | 1,800 | 3,316 |
| Native, staged, 1 layer | 9 | 1,850 | 3,475 |
| Native, staged, 12 layers | 3 | 1,620 | 2,918 |
| Native, staged, 5070 Ti alone, all experts on GPU | 5 | 1,932 | 3,690 |
| llama.cpp, `-dev Vulkan1/Vulkan2` | 15 | 1,551 | 3,300 |
| llama.cpp, `-dev Vulkan2/Vulkan1 -ts 3/37` | 15 | 1,996 | 4,037 |
| llama.cpp, `-dev Vulkan2/Vulkan1 -ts 1/39` | 15 | 1,952 | 4,251 |
| llama.cpp, `-dev Vulkan1/Vulkan2 -ts 39/1` | 15 | 2,192 | 4,833 |

The one-layer native split with direct reads is 7.5% behind at 128 and 23% behind at
512 against the 1/39 run. At the same three-layer split the default native gains are
7.7% and 8.2%. After 512 tokens, plain greedy decode with full logits read back went
from 82.3 to 93.5 tokens/s. On 3,000 tokens the same split went from 2,292 to 2,451
tokens/s (2,707 with staging). Moving one layer's experts to the CPU on a single card still costs a lot.
With FP16 KV that setup reached 1,337 and 2,015 versus llama.cpp's 1,747 and 4,076
with `-dev Vulkan1 -ncmoe 1` (nine-run means). Keep the model on the GPUs where it fits.

Two other experiments on direct FP8 reads did not beat the one-layer placement.
On 12 layers, 512 tokens as one chunk gave 2,782 tokens/s. Starting with 256, 320
or 384 tokens gave 2,903, 2,681 or 2,620 respectively. The existing FP16 accumulation
option (`CANDLE_VULKAN_COOPMAT2=1`) on one layer reached 1,529 and 2,929.
Keep FP32 accumulation and the default chunk width.

For comparison, the unmodified random-token benchmark with both cards gave 1,344 ± 307
and 2,553 ± 28, and 92.0 ± 0.7 for 128 decode tokens. The first fixed-token run gave
1,471 ± 350 and 3,114 ± 575. The 15-run medians above avoid depending on either noisy mean.
Repeated token IDs exercise relatively few expert routes. These numbers describe short
synthetic inputs, with no guarantee that an application prompt will have the same routing.

### Where the time went

Warm GPU timestamps in ms for the three-layer split, including optional staging. Profiling ran separately from the
throughput measurements.

| Work | Before | After |
|---|---:|---:|
| 102 FP32 matrix products at 512 | 14.22 | 8.70 |
| 30 Gated DeltaNet recurrences at 512 | 20.86 | 14.12 |
| 10 attention reads at 512 | 14.50 | 8.01 plus the cache conversion |
| 208 FP32 matrix-vector products over two decode steps | 5.72 | 2.27 |

- Narrow NVIDIA projections use smaller tiles or a deeper K step according to the number
  of cores. Aligned short vector products use four rows per workgroup and eight unrolled
  loads per lane.
- The 128-wide recurrent rule uses four columns per subgroup with aligned vector reads
  and prefetches the next token. The 5070 Ti benefits from 64 tokens on. The smaller
  card keeps the previous rule below 512 tokens.
- With staging enabled, for dense prompts of at least 64 tokens with 256-wide heads, convert the live FP8 keys
  and values once to temporary FP16 storage. The persistent cache remains FP8. Selected
  attention, decode, and devices without enough scratch space still read FP8 directly.
- A separate Q8_0 tile sweep gave mixed results by projection and GPU. Kept the existing
  tiles. The next largest costs at 512 are 91 indexed IQ3_S products (31.2 ms), 286 Q8_0
  products (24.6 ms) and the remaining mixed expert types. Grouping still reads back
  routing IDs once per layer.

### Numerical checks

The projection and recurrence changes alone preserved every prompt and final logit
at 128, 512 and 3,000 tokens on the three-layer split. The FP8 conversion to FP16 is
exact on finite values, but the two compiled attention kernels round arithmetic
differently. In a direct comparison of a staged 64-token call and two ordinary 32-token
calls the maximum output difference was 2.38e-7 on both cards. Trying twelve variations
of the multiply-add order did not restore exact agreement.

With staging also enabled, all 128 greedy decisions on each of the three- and 12-layer
splits still matched the earlier native runs (32, 64 and 32 steps). **The logits moved.**
On three layers, maximum absolute logit changes after the prompts were 1.70, 1.42
and 1.00. The llama.cpp teacher-forced checks passed, including the two short references.
At 3,000 tokens on 12 layers the top choice stayed at 32/32, with a mean absolute
log-probability difference of 0.016.

| Split at 12,000 tokens | Top choice before → after | Within 0.35 before → after | Mean absolute difference before → after |
|---|---:|---:|---:|
| 3 | 27 → 27 | 32 → 32 | 0.095 → 0.106 |
| 12 | 27 → 26 | 29 → 30 | 0.101 → 0.127 |
| 17 | 28 → 28 | 29 → 31 | 0.116 → 0.116 |

The comparison isolates the effect of staging FP8 after the other kernel changes.
The 32 reference decisions are the same across splits. These small samples show
some additional numerical drift, particularly on 12 layers.

### Pipelined MTP

The [prompt pipeline](../../crates/moqui-ml/src/ops/qwen4/pipeline.rs) can now run with
the draft block loaded. On the primary, a [context](../../crates/moqui-ml/src/ops/qwen4/context.rs)
pairs each arriving chunk's tokens with the preceding residuals. A pending token already
has a pair. The last residual carries over to the next chunk. The block updates its
attention cache and indexer and skips attention readout, experts and vocabulary projection
for known pairs. Only text runs in the pipeline, with the same four-chunk limit per
helper step. Images and multiple slots keep their ordinary scheduling.

Final release build with direct FP8 reads, 3,000 reference tokens, 12 layers on the 5060 Ti,
FP8 KV, a 512-token chunk and 96 greedy decisions. One warm-up per case, then median
tokens/s over three fresh contexts. The timer includes the prompt's final logit
readback. Decode counts 95 tokens after the first. The block stays loaded even
at zero drafts, so that row includes maintaining its state. CPU builds ran concurrently.

| Schedule | Drafts | Prompt | Decode | Drafts accepted |
|---|---:|---:|---:|---:|
| Overlap | 0 | 2,675 | 89.8 | — |
| Overlap | 1 | 2,661 | 111.6 | 43/51 |
| Serial | 2 | 1,863 | 107.3 | 54/79 |
| Overlap | 2 | 2,670 | 107.5 | 54/79 |
| Overlap | 3 | 2,672 | 102.3 | 60/99 |

At two drafts, overlap speeds up the prompt by 43%. MTP accounts for the decode gain.
One draft wins here, 24% faster than zero. With the optional FP8 staging path,
two drafts gave 2,034 → 2,880 prompt tokens/s for serial → overlap. With that path the
best decode choice on the fixture changed to three drafts (89.9 → 124.6 tokens/s).
All five configurations agreed on every prompt logit and all 96 greedy tokens. Serial
and overlapped two-draft runs also matched on steps and acceptance. The snapshot check
compares individual steps after a pending token and a restored prefix.

To repeat with the exports above, run both ignored tests individually.

```sh
export MOQUI_QWEN4_SPLIT=1:12 MOQUI_QWEN4_KV=fp8 MOQUI_QWEN4_MTP=1
export MOQUI_QWEN4_LONG=3000 MOQUI_QWEN4_REPEATS=3 MOQUI_QWEN4_TOKENS=96
for test in pipelined_prompt_on_gpu pipelined_mtp_on_gpu; do
  cargo test --locked --release -p moqui-ml --features vulkan --test qwen4 -- --ignored --exact "$test" --nocapture
done
```

### Drafting in the release helper

With the default direct FP8 reads, repeated the earlier [helper checks](#helper-checks)
with automatic placement, a 65,536-position context and streaming requests. Reloaded
once per draft count and ran three cycles.
Medians for the uncached lookup's seconds to first content and for tokens/s after first
content. The counting and image prompts each reused a prefix once per setting. The short
lookup answers contain too few tokens for useful decode timings.

| `mtp_drafts` | Lookup seconds | Counting tokens/s | Image answer tokens/s |
|---:|---:|---:|---:|
| 0 | 4.215 | 104.8 | 102.4 |
| 1 | 4.079 | 141.6 | 138.7 |
| 2 | 4.057 | 159.3 | 151.1 |
| 3 | 4.081 | 172.6 | 164.1 |

All twelve labels matched. All twelve image replies included order 100245 and quantity
77. All twelve counting outputs were the same correct prefix through 34 and the first
digit of 35 at the 128-token limit. The separate chat test passed its cached and
recomputed answers with two drafts.

The shorter untemplated reference prompts favored fewer drafts. In the second
`mtp_on_gpu` pass at four layers, one draft took greedy prose from 93.9 to 137.0
tokens/s and Fibonacci from 88.5 to 133.7. Sampling at temperature 1, including the
prompt, one draft gave 86.0 versus 77.7 and 123.6 versus 96.7 respectively. The
Fibonacci greedy run matched all 128 tokens at every draft count. On prose all three
counts first differed from ordinary greedy at index 83, where the top two logits
were 0.237 apart. Repeating the four-layer check on the previous release gave the
same split at index 83, the same two token IDs and the same margin.

Try one draft for mixed traffic on this hardware, or two to three for predictable
continuations. Keep the catalog default of zero. The extra block costs GPU memory,
first-use compilation can outweigh a short reply, and acceptance depends on the task.

### Assist with and without staging

Repeated the 25-task Assist evaluation with the same test host and isolated fixture,
each helper build and the usual catalog settings (automatic placement and no drafts).
The host reported the expected helper revision difference. The runner requested
seeds 7–9. The local endpoint recorded a null seed in all 75 final trials. The runs
overlapped CPU builds and regression checks.

| Metric | Before | Staged | Final default |
|---|---:|---:|---:|
| Passes | 56/75 | 51/75 | 50/75 |
| Tasks passing all three runs | 13/25 | 11/25 | 13/25 |
| Wrong / total tool calls | 58/639 | 71/615 | 80/572 |
| Expected approval counts | 73/75 | 73/75 | 75/75 |
| Invented references | 1 | 0 | 0 |
| Model calls | 710 | 689 | 648 |
| Prompt tokens including reuse | 8,683,220 | 7,807,857 | 5,448,528 |
| Completion tokens | 41,404 | 39,707 | 36,267 |

**The final default failed the 75% gate at 66.7%.** Against the earlier helper,
navigation, date resolution, edited approval and paging each lost two passes.
The request to act in Plan mode rose from 1/3 to 3/3. Against the separate checked-in
baseline the runner flagged nine success rates and ten token counts. All three builds
logged blocked writes to UserRecentRecord during rendering. These live runs leave
the cause of the score difference unresolved.

**Staging also failed the gate at 68%.** Edited approval fell from 3/3 to 0/3,
the shared-word negative from 2/3 to 0/3 and paging from 3/3 to 1/3.
The two planning tasks together rose from 1/6 to 3/6. One permission denial
used 100 model calls. One successful missing-record task used 92 calls and
2.57 million tokens including reused context.

### Fixed Assist replay

Captured 100 input frames from three tasks on the previous release with temperature
zero and seed 7 in an isolated copy of the Qwen4 script. The edited approval passed,
the shared-word negative and paging failed. Replayed the same 25 model requests in
the same order into fresh helpers, including the original tool responses, times
and conversation history even where an earlier reply diverged. The diagnostic
script returned input and output IDs and the logits before the first draw. All
captures and diagnostics are local, outside version control.

The previous release reproduced its capture. With staging, 17/25 generated token
sequences matched. Three tool calls differed, including the screen destination
in the edited-approval flow and a new attempt to open a screen in the shared-word
negative. The first token was unchanged on every call. This is evidence of a
numerical effect on decisions. The replay fixes later inputs, so it cannot say
how those changes would affect a live task's outcome or attribute the full score drop.

Disabling only staging restored every one of the 6,208,000 final prompt logits
and all 1,307 output tokens. The helper rebuilt from the final pin repeated that result
with 200,511 input tokens and 179,378 reused. The default therefore retains the faster recurrent
rule and projections and reads FP8 directly.

## IQ3_S and Q8_0 with seeded Assist

MR Moqui `769983582` with the evaluation changes below. Compared Candle `89b0710c`
with [`6b4cd1d0`](https://github.com/moqui/candle/commit/6b4cd1d082f1326aed13d3d28d28228367ae3fb7)
on the same GPUs and GSQ-RCO IQ3_S files. Repeated the [matched prompt comparison](#matched-prompt-comparison)
with one layer on the 5060 Ti and the remaining layers on the 5070 Ti. Native used direct
FP8 KV reads, FP32 accumulation, 512-token chunks and no drafts. Staging remains opt-in.
The native numbers are medians of five warm runs with 32 greedy output tokens and full
logit readback. The two llama.cpp columns are new 15-run medians at `08c00f2`, using
FP16 KV and the same token cycle. Rates are in tokens/s.

| Prompt length | Native before | Native after | Gain | llama.cpp 1/39 | llama.cpp reversed 39/1 | Decode before | Decode after |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 128 | 1,832 | 2,243 | +22.4% | 2,083 | 2,187 | 111.2 | 109.0 |
| 512 | 3,312 | 3,597 | +8.6% | 4,248 | 4,800 | 102.5 | 101.7 |
| 3,000 | 2,388 | 2,530 | +6.0% | — | — | 96.0 | 98.7 |

**At 128 tokens native reached parity with tuned llama.cpp.** The 2.6% lead is
small relative to run variation. A second native sample with seven warm runs and
four decode steps gave 1,818 to 2,238 at 128 and 3,309 to 3,608 at 512. At 512,
native still trails by 15.3% with matching device order and 25.1% against the
fastest order. The repeated IDs limit the variety of expert routes. Decode showed
no consistent gain.

### Which tiles helped

| GPU time at 512 tokens, ms | Calls | Before | After |
|---|---:|---:|---:|
| Indexed IQ3_S | 91 | 30.88 | 29.06 |
| Other indexed IQ formats | 29 | 16.57 | 12.75 |
| Q8_0 | 286 | 24.18 | 14.66 |

- A sweep with 24 independent products in flight favored 64×128 tiles. In the model
  Q8_0 rose to 32.49 ms and an early indexed change took IQ3_S to 36.04 ms.
  Measuring dependent dispatches exposed the latency of the narrow 260×8,192 projection.
- NVIDIA Q8_0 uses 32×32 tiles with four subgroups and a 128-value K step where
  64×64 tiles would leave cores idle. The path requires 256–512 outputs, at least 128
  prompt positions and K divisible by 128 and at least 2,048. Other aligned products
  can store full cooperative matrices directly. Partial tiles retain bounds checks.
- The wide IQ3_S path applies four sign bits together before rounding to FP16.
  An expert with at most 16 routed pairs skips loading, multiplying and storing
  the second half of a 32-column tile. The smaller IQ formats share a lookup grid
  across four subgroups on NVIDIA.

All 96 greedy IDs and all six arrays of 248,320 logits (prompt and final at
each length) matched bit for bit across builds. No CPU fallbacks were recorded.
Both cards passed the 23 Vulkan and 16 quantized tests, including 15/16/17 routed
pairs, partial tiles, an offset input and a K of 2,080 outside the deeper path.

At 512 tokens, catching the faster llama.cpp order would require saving about 36 ms.
Even eliminating all 29 ms of IQ3_S would fall short. Next measure GPU-side grouping
to avoid the routing readback per layer, and profile the 14.6 ms gated attention,
13.2 ms recurrent rule and 11.2 ms Q5_K projections on real Assist inputs. Keep
evaluating tile choices with dependent products and replay before enabling any change
that alters arithmetic.

### Native evaluation seeds

The evaluation selected only Glimmer among local catalog models for seeding.
It now recognizes all four native Qwen4 entries too. The run seed temporarily
overrides the model and any conflicting reasoning options. The original row is
restored after the run. The script restarts sampling for each request, even when it
reuses cached context. This leaves ordinary chats unchanged.

```sh
moqui test tools --agents --spec assist --llm-profile qwen4-iq3 --reasoning none --runs 3 --seed 7
```

The live run used the release helper on Vulkan, automatic placement, 65,536 positions,
direct FP8 KV reads, no drafts and an isolated fixture. With a custom helper, set
`moqui_conf__ml__helper` to its absolute path. An initial smoke test with only
`MOQUI_ML_HELPER` used the installed binary and is excluded.

For a separate navigation and filter task, captured the 13 calls across seeds 7–9.
Replaying with diagnostics on both builds matched all 3,228,160 prompt logits,
746 generated tokens, tool choices and cache use (79,246 of 89,636 input tokens).
The live task passed once in three tries.

**Full live Assist scored 54/75 (72%), below the 75% gate.** Each of the 657
generation requests carried the expected seed in the helper session, in transcript
order. The initial model info lookup is excluded.

| Seed | Tasks passed | Generation calls |
|---:|---:|---:|
| 7 | 20/25 | 196 |
| 8 | 19/25 | 198 |
| 9 | 15/25 | 263 |

Twelve tasks passed all three times. All 75 trials had the expected approval
count and none invented references. There were 93 wrong tool calls out of 583
(16.0%). One plan for a change to many records hit 100 model calls and used
2,107,718 tokens including reuse. Navigation and the capabilities question each
scored 0/3. The run again logged blocked UserRecentRecord writes.

On the 23 tasks common to the checked-in baseline, success fell from 53/69
to 49/69. Navigation and paging each lost two passes. The runner reported eight
success regressions and eleven token increases. One success warning was spurious.
It compared 2/3 with the rounded baseline 0.667. Comparing at the same precision
removes that warning, leaving seven lower rates. The overall gate is unchanged.
The earlier 50/75 live run had no seed. Differences in live prompts, tool responses
and sampling prevent attributing the four extra passes to these kernels.

### Replaying all 75 seeded trials

Captured the complete local helper input stream, then replayed it separately into
fresh release helpers at both pins. Preserved request order, prompts, tool results,
timestamps, session options and closes. Both helpers reproduced the live run's
**657/657 replies**, including the text, finish reason and token counts for every
request. Only timing fields changed. Each consumed 6,913,268 prompt tokens
(6,619,409 cached) and produced 37,998 tokens. The published build also repeated
the 13-call logit comparison exactly. The full replay compares responses, without
collecting logits. This rules out a changed answer on these inputs, including all
of the failed trials. It does not predict how a new live session will score.

| Helper timing over 657 calls | Before | Published |
|---|---:|---:|
| Total prompt time | 229.14 s | 208.69 s |
| Median time to first token | 314 ms | 284 ms |
| Total decode time | 417.05 s | 420.18 s |

Total prompt time fell 8.9%. The median paired reduction was 5.3% per request.
The 582 requests without parking, resuming or saving a prefix on either run
used 182.79 s and 161.84 s for prompts. Among those, the 144 requests with
128–255 uncached tokens had a median paired reduction of 10.1%, and the 182 with
512–1,023 had a 5.4% reduction. Decode was essentially flat. These are script
timings from one sequential replay per build, including prompt setup, with CPU
regression checks running in the background. The captures contain conversation
data and stay out of version control.

## GPU routing, paired FP8 attention and Q5_K

Repeated the [fixed-token benchmark](#matched-prompt-comparison) on 2026-12-22
with MR Moqui `dd164cae5` and the Vulkan routing change. Compared Candle
`6b4cd1d0` with [`86975cf2`](https://github.com/moqui/candle/commit/86975cf2ef7c1b0d50d15d1263e8a892438a8960).
Same Qwen4 GSQ-RCO IQ3_S files, 4,096 positions, 512-token prompt chunks,
direct FP8 reads and FP32 accumulation. No drafts, CPU experts or CPU fallbacks.
The main comparison again puts the first layer on the 5060 Ti, the rest on the
5070 Ti. Medians of seven warm runs, 32 greedy output steps with full logit
readback. Rates in tokens/s. The two llama.cpp columns are fresh 15-run medians
on the same token cycle, stock FP16 KV at `08c00f2`.

| Prompt length | Before | After | Gain | llama.cpp 1/39 | llama.cpp reversed 39/1 | Decode before | Decode after |
|---|---:|---:|---:|---:|---:|---:|---:|
| 128 | 2,276 | 2,529 | +11.1% | 2,093 | 2,199 | 110.3 | 110.0 |
| 512 | 3,614 | 4,189 | +15.9% | 4,247 | 4,806 | 101.9 | 101.6 |
| 3,000 | 2,532 | 3,649 | +44.1% | — | — | 97.6 | 99.5 |

At 512 tokens the two-card run is within 1.3% of llama.cpp with matching device
order and 12.8% behind its faster order. At 128 it leads both. Decode again moved
little. With the 5070 Ti alone the new build reached 2,659 and 4,488 prompt
tokens/s and 115.4 and 105.2 decode tokens/s respectively. That narrows the 512
gap to 6.6% where the model and cache fit. The small benchmark context permits
this placement. Keep automatic placement for longer conversations.

### What changed at 512

| GPU timestamps and transfers | Before | After |
|---|---:|---:|
| Gated attention, 10 calls | 14.58 ms | 4.29 ms |
| Q5_K, 39 products | 11.22 ms | 8.24 ms |
| Indexed IQ3_S, 91 products | 29.04 ms | 28.94 ms |
| Expert grouping, 40 layers | Host | 0.41 ms |
| Download / upload calls | 42 / 125 | 2 / 5 |

- **Expert grouping.** A workgroup counts and groups up to 8,192 routed pairs from
  up to 256 experts. The projections reuse the same tile list, one map for input
  rows per token and one per choice. They skip unused tiles so the host never
  needs to read the tile count. Arbitrary IDs retain host validation. Qwen4
  passes its router's expert count and each product checks it against its weights.
- **Temporary memory.** Removing 40 waits initially dropped throughput to 2,911
  tokens/s. The second request of the diagnostic replay ran out of device memory.
  More queued work kept more temporary buffers alive. Limiting the queue to one
  or two batches of 64 commands gave about 3,792. The final implementation keeps
  the queue depth and recycles exact-size unmapped device ranges. Vulkan orders
  the next use after earlier readers and writers through the existing range
  barriers. Mapped and staging ranges still wait for their fences.
- **Gated attention.** On NVIDIA, two query heads sharing one KV head load eight
  FP8 values per lane and share a conversion table. The path takes aligned
  256-wide heads with an even query-to-KV ratio and at least 64 query positions.
  It covers both dense and selected attention. The NaN branch and multiply-add
  order mattered for exact agreement on this driver. Explicit FP16 staging
  retains precedence on dense prompts. Both direct readers skip indices beyond
  cache capacity.
- **Q5_K.** The paired Q4_K prefetch now also handles Q5_K. Each lane keeps a word
  of high bits for four 64-column steps. The NVIDIA path selects full tiles
  according to the projection size and number of cores. Tail prompts retain
  the previous kernel.

With eight decode steps and five warm runs, the same split gave 3,620 at 512
before changes, 3,690 with Q5_K alone, 3,743 with grouping and reuse alone,
and 4,164 with all three changes. The timestamp profiles were separate from
the throughput measurements.

### Accuracy and real prompts

All 96 greedy decisions and the 1,489,920 prompt and final logits matched the
previous pin bit for bit with the one-layer split. On the 5070 Ti alone the
previous pin reached 2,408 and 3,872 at 128 and 512 tokens. All four arrays also
matched between pins on that card. Moving a layer between devices changed
logits in both builds. Compare like placements when checking precision.

The [seeded Assist capture](#replaying-all-75-seeded-trials) used automatic
placement and 65,536 positions. Q5_K alone, grouping with buffer reuse alone
and the combined changes each reproduced all 13 diagnostic requests with
3,228,160 identical prompt logits and the same 746 output tokens. Then replayed
the entire stream against the combined build. **All 657 responses matched**
the previous capture on text, finish reason and usage. This includes the 21
failed trials. The replay fixes tool results and later inputs. The last live
score remains 54/75, below the 75% gate.

| Script measurements for the same requests | Previous pin | Combined | Rebuilt from published pin |
|---|---:|---:|---:|
| Total prompt time | 208.69 s | 149.79 s | 149.18 s |
| Median time to first token | 284 ms | 204 ms | 202 ms |
| Total decode time | 420.18 s | 399.29 s | 407.30 s |

The full replay covers 6,913,268 input tokens, including 6,619,409 cached,
and 37,998 output tokens. The helper rebuilt from the published pin reproduced
the 13-call logit check and every response again. Total prompt time fell 28.5%
on that build. For the 182 requests
with 512–1,023 new tokens and no prefix saves, parking or resumption, median
time to first token fell from 411.5 to 285 ms. These are separate runs. CPU
builds overlapped the previous and published-pin replays, so use the matched
throughput tests above to judge decode.

### Validation and remaining work

On each RTX card, ran the Vulkan backend unit checks and all nine Vulkan
integration binaries with synchronization validation enabled, including
direct and explicitly staged attention checks. The route-capacity and buffer
reuse tests also passed on the AMD integrated GPU and lavapipe. Initially
the validator rejected device-scoped atomics on workgroup memory. The shader
now explicitly uses workgroup scope. The tests cover 8,192 pairs, empty tiles,
both row maps, nonzero offsets, an independent writer reusing a pending input,
Q5_K tails and selected FP8 attention. Equality on these cards and driver
does not guarantee the same rounding on other devices.

At 512 tokens the one-layer split still needs about 16 ms to catch the faster
llama.cpp order. The 91 indexed IQ3_S products still take 28.94 ms. The next
largest individual cost is the 30 Gated DeltaNet calls at 13.28 ms. Measure
these on diverse routes as well as the repeated prompt, and check whether the
one-card gain persists with larger KV allocations before changing placement.

## IQ3 expert products and Gated DeltaNet

On 2026-12-22, compared the previous Candle pin `86975cf2` with
[`8f49a4df`](https://github.com/moqui/candle/commit/8f49a4df3279dcf91eaa90b76cf8724a5865f6bc)
using MR Moqui `437fb1d39`. Only the Candle revision changed between release builds.
Qwen4 35B GSQ-RCO IQ3_S on Vulkan, direct FP8 KV reads, FP32 accumulation,
4,096 positions, prompt chunks of 512 and 32 greedy output steps with logit
readback. No drafts, CPU experts or CPU fallbacks. The split runs one layer on
the 5060 Ti and the rest on the 5070 Ti. The single card is the 5070 Ti.

### Matched throughput

Medians of seven warm runs, in tokens/s. The [matched prompt comparison](#matched-prompt-comparison)
describes the token cycle and llama.cpp command. Used the same two llama.cpp
orders at `08c00f2` with FP16 KV and 15 timed runs per order.

| Prompt | Split before | Split after | Gain | Single before | Single after | Gain | llama.cpp 1/39 | llama.cpp 39/1 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 128 | 2,534 | 2,674 | 5.5% | 2,654 | 2,831 | 6.6% | 2,116 | 2,199 |
| 512 | 4,186 | 4,606 | 10.0% | 4,489 | 4,975 | 10.8% | 4,249 | 4,832 |
| 3,000 | 3,655 | 3,945 | 7.9% | 3,592 | 3,877 | 7.9% | — | — |

On the 512-token cycle the single card finished 2.9% ahead of the tuned
llama.cpp split. The native split still trails that order by 4.7% (about
5.2 ms) and leads the matching order by 8.4%. Reversing the order of native
builds with 11 warm runs and four decode steps gave 4,202 → 4,635 on the
split and 4,482 → 4,968 on one card. Decode after 512 stayed close to
101 tokens/s on the split and 105 on one card.

With the single card and a fresh state per run, reserving 8,192, 16,384,
32,768 and 65,536 positions gave 5,003, 4,994, 5,001 and 5,000 tokens/s
respectively for the **first 512 tokens**. This only checks the cache
allocation and short prompt. An occupied long cache, image input, multiple
sessions or retaining the draft block have different costs. Placement
defaults remain unchanged.

### Same inputs from Assist

For a less repetitive comparison, used the final 512 input tokens of the
first generated request in the [diagnostic replay](#replaying-all-75-seeded-trials)
as a standalone prompt with an empty cache. These contained 242 distinct IDs.
Fed exactly those IDs to both engines. The native measurements used seven
warm runs and four output steps. The llama.cpp numbers are 15-run medians
after the builds and replay finished. An earlier llama.cpp run during a
build varied between 3,615 and 4,225 tokens/s on the reversed split.

| 512-token Assist sample | Native before | Native after | llama.cpp |
|---|---:|---:|---:|
| 5060 Ti first, 1/39 | 3,997 | 4,364 | 3,765 |
| 5070 Ti first, 39/1 | — | — | 4,129 |
| 5070 Ti alone | 4,250 | 4,677 | 4,161 |

On this sample the native split and single card both exceeded the fastest
llama.cpp median by 4.9% and 12.4% respectively. One sample cannot predict
the routing mix across Assist. On the repeated cycle, llama.cpp alone on
the 5070 Ti reached 4,835 during the build and 4,809 in the quiet rerun,
with 4,797 on the 39/1 split in that rerun. Even using the highest of these
medians, native on one card was 2.9% ahead.

### GPU time at 512

The final warm timestamp sample on each build, separate from throughput runs.
The changes saved 6.3 ms of GPU time in these kernels. The wall-clock
change also includes host synchronization, transfers and scheduling.

| Operation | Dispatches | Before | After |
|---|---:|---:|---:|
| IQ3_S experts | 91 | 28.90 ms | 27.53 ms |
| IQ3_XXS experts | 16 | 7.21 ms | 4.43 ms |
| Gated DeltaNet recurrence | 30 | 13.28 ms | 10.66 ms |
| Gated DeltaNet preparation | 30 after | — | 0.45 ms |

The wide IQ3 tile computes both routed input row addresses per invocation
before the K loop. Padding repeats the last valid input row, and only real
outputs are written. The shader separates a weight row's superblock base
from the group's position in that block. IQ3_XXS uses the same tile on
NVIDIA, with two 8-bit grid indices and an eighth sign bit reconstructed
from the other seven. Both formats retain the GGUF layout and FP32 accumulation.

Gated DeltaNet on NVIDIA computes Q and K normalization, beta and decay
once per token and value head. The 32 subgroups processing that head's
columns reuse the results. The temporary buffer costs 256 KiB for 512
tokens and 32 value heads. The existing aligned 128-wide prefill criteria
still apply. If the buffer is unavailable the original prefill runs.
Decode is unchanged.

In the sweeps, pairing adjacent IQ3_S tiles for the same expert took
34.1 ms, and a 32-value K step took 43.1 ms. Some packed FP16 variants
changed logits. Deeper Gated DeltaNet prefetch and larger workgroups
failed to improve on one token of lookahead with one subgroup per workgroup.
Processing two columns per subgroup almost doubled the recurrence time.

### Accuracy checks

Compared raw FP32 arrays on each placement separately. Across all three lengths
and both placements, 192 greedy token decisions matched and 2,979,840 logits
were bit-identical across the twelve prompt and final arrays. Both native
builds also agreed bit for bit on the more varied 512-token sample. As in
the previous round the layer boundary on the two-card run rounds the residual
to FP16, so moving a layer between devices can change the output.

Replayed the 13 diagnostic Assist requests after the Gated DeltaNet change
alone, the IQ3_S change alone, both with IQ3_XXS, the production build and
the build from the published pin. Each replay reproduced all 3,228,160
prompt logits and 746 generated tokens exactly.

Both RTX cards passed the Vulkan backend, quantized, Gated DeltaNet and
general Vulkan tests under synchronization validation. Added checks for
both IQ3 formats with input offsets, host and GPU routing, partial output
tiles and 15, 16, 17 and 48 choices. The Gated DeltaNet check uses an odd
513-token sequence, nonzero offsets and a SiLU gate. The kernel metadata
test initially lacked the new IQ3_XXS variant in its list of half-operand
shaders. Added it and checked both Gated DeltaNet output binding masks.

### Seeded Assist replay

With automatic placement and 65,536 positions, the helper rebuilt from
`8f49a4df` reproduced all 657 responses from the [seeded Assist capture](#replaying-all-75-seeded-trials)
on text, finish reason and usage. The replay covered 293,859 new input tokens,
6,619,409 cached tokens and 37,998 output tokens. It fixes subsequent requests
and tool results, including those from the 21 failed trials. The last live
score remains 54/75 (72%), below the 75% gate.

| Script measurement | Previous pin | New pin |
|---|---:|---:|
| Total prompt time | 149.18 s | 144.06 s |
| Median time to first token | 202 ms | 192 ms |
| Median time to first token for 512–1,023 new tokens | 285 ms | 272 ms |
| Total decode time | 407.30 s | 412.54 s |

The 512–1,023 group covers the same 182 calls without prefix saves, parking
or resumption. CPU builds overlapped both replays. Use the matched throughput
runs to judge decode performance.

### Remaining gap on two cards

The split still spends about 8.2 ms more than one card at 512 tokens.
A single chunk cannot overlap the prefix and suffix stages. The split
profile shows 2.57 ms in two downloads and 1.80 ms in five uploads, including
transfers that also occur without the split. Next isolate the layer handoff
from the other transfers and measure the cost of running the first layer
on the smaller card. IQ3_S remains the largest individual kernel cost.

## Two-GPU handoff and packed projections

On 2026-12-22, compared MR Moqui `0ba615c20` (Candle `8f49a4df`) with
the changes here and [Candle `f56391a0`](https://github.com/moqui/candle/commit/f56391a037a48006af968518fca08551cbb7bbe0).
The one-layer split keeps the first layer on the RTX 5060 Ti and the
remaining 39 on the RTX 5070 Ti. As above, Qwen4 35B GSQ-RCO IQ3_S,
4,096 positions, chunks of 512, direct FP8 KV reads, FP32 accumulation,
no CPU experts or drafts. Placement and precision defaults are unchanged.

### Where the split spent time

In separate instrumented runs, synchronized the first card immediately
before the residual cast and the second immediately after its conversion
back to FP32. Median of seven warm runs on the [512-token cycle](#matched-prompt-comparison).
The extra waits isolate each stage and affect scheduling, so these times
are separate from the throughput measurements.

| Stage | Before | Staging relay only |
|---|---:|---:|
| From initial residual to end of first layer | 7.23 ms | 7.23 ms |
| Cast, transfer and widen | 4.09 ms | 3.49 ms |

The four residual streams still cross the host as 8 MiB of FP16. Candle
now copies directly between the devices' staging buffers after the source
fence. This removes two CPU allocations and copies and bounds the temporary
memory for large transfers. Neither running the cast kernels on mapped
storage nor submitting the upload in 2 MiB pieces improved throughput.

Three other changes closed the remaining gap.

- Upload BF16 token embeddings in their stored representation. When at
  least one eighth of a wide, uncached gather repeats, read and send
  distinct rows and restore their order on the GPU. The 20-token cycle has 19 distinct IDs and
  needs 76 KiB of BF16 rows plus 2 KiB of indices, down from 4 MiB
  of FP32. The same path also handles F16 and Q8_0 rows.
- While the 5060 Ti runs layer zero, the engram reader sends Q8_0 rows
  to the 5070 Ti and runs the second layer's key and value projections.
  The residual, gating and history update remain on the caller. This
  applies to single-sequence prompts of at least 32 tokens whose first
  embedding layer is on the other Vulkan device. In two 15-run sets
  with reversed order, upload alone reached 4,796 and 4,786 tokens/s.
  Overlapping the projections reached 4,846 and 4,842.
- Read the QKV columns for causal convolution and the gate columns for
  Gated DeltaNet directly from the same packed projection. This removes
  60 copies at 512 tokens, two per recurrent layer, on either placement.

The final warm GPU timestamp sample, separate from the throughput runs,
shows why the change helps even on one card. The strided reads add time
in the consumers, but save more time than they cost.

| GPU work on the split at 512 | Before | After |
|---|---:|---:|
| Copies of 32-bit elements | 202 calls, 2.08 ms | 142 calls, 0.43 ms |
| Causal convolution | 1.40 ms | 1.65 ms |
| Gated DeltaNet output normalization and gate | 0.61 ms | 0.85 ms |
| Uploads | 5 calls, 1.80 ms | 6 calls, 0.40 ms |
| Downloads | 2 calls, 2.57 ms | 2 calls, 2.57 ms |

### Throughput at 512 tokens

Warm medians in tokens/s on the same input IDs. Native runs used four
greedy steps after prefill and included the readback of the final logits.
Rechecked llama.cpp `08c00f2` with FP16 KV and flash attention using
the same command and device orders as above. Compare the orders by GPU,
since the two engines account for the output layer differently.

| 512-token cycle, 15 runs | Before | After | Decode before | Decode after |
|---|---:|---:|---:|---:|
| Native 5060 Ti first, 1/39 | 4,635 | 4,843 | 102.1 | 101.5 |
| Native 5070 Ti alone | 4,973 | 5,087 | 104.4 | 104.4 |

The split gained 4.5%, saving 4.75 ms per 512 tokens. The fastest
llama.cpp median was 4,816 on the 5070 Ti alone, followed by 4,807
with that card first at 39/1. Native on two cards also matched the
previous high of 4,835 to within 0.2%. Treat the result as parity.
One card remains fastest here when the workload fits.

### Longer decode check

Medians of seven warm runs after the builds finished, in tokens/s.
Each run generated 32 greedy tokens with logits read back at every step.
An earlier run during compilation varied between 3,649 and 4,846
tokens/s on the split at 512, so the table uses the complete rerun.

| Prompt | Split before | Split after | Single before | Single after | Split decode before → after | Single decode before → after |
|---|---:|---:|---:|---:|---:|---:|
| 128 | 2,689 | 2,769 | 2,830 | 2,859 | 110.4 → 111.4 | 114.3 → 115.1 |
| 512 | 4,628 | 4,862 | 4,988 | 5,110 | 101.7 → 101.5 | 105.0 → 104.9 |
| 3,000 | 3,974 | 4,018 | 3,879 | 3,944 | 99.5 → 99.6 | 103.0 → 103.0 |

At 512 the split saved 5.33 ms (+5.1% throughput). Decode changed by
less than 1% at each length. Longer prompts already overlap complete
chunks in the pipeline, so the gain there was smaller.

On the [Assist sample](#same-inputs-from-assist) with 242 distinct IDs,
seven warm runs and four output steps, the split rose from 4,406 to
4,602 tokens/s and one card from 4,707 to 4,786. The fastest of the three
15-run llama.cpp medians was 4,148 on one card, followed by 4,144 at
39/1 and 3,701 at 1/39. This sample checks less repetitive routing.

Within each placement, the 192 greedy token decisions above and eight
on the Assist sample matched the previous build. Every pair of prompt
and final FP32 logit arrays matched bit for bit. No CPU fallbacks were
reported. Serial and pipelined 3,000-token runs also agreed through the
next token and prefix restoration with both one and two layers on the
smaller card. The pipeline still stages its residual on the host so the
worker can start the next chunk independently of the primary queue.

### Accuracy and seeded Assist replay

Replayed the 13 diagnostic requests after the staging and embedding changes,
after removing the two copies per recurrent layer, with the projections
overlapped and again from the published Candle pin. Each run reproduced
all 3,228,160 prompt logits bit for bit and all 746 generated tokens.

The pinned helper matched all 657 [captured requests](#replaying-all-75-seeded-trials)
on response text, finish reason and usage with automatic placement and
65,536 positions. The replay took 293,859 new input tokens, 6,619,409 cached
tokens and 37,998 output tokens. The recorded prompts and tool results
include the earlier failures. The last live score remains 54/75.

| Script measurement | Before | After |
|---|---:|---:|
| Total prompt time | 144.06 s | 141.57 s |
| Median time to first token | 192 ms | 188 ms |
| Median time to first token for 512–1,023 new tokens | 272 ms | 270 ms |
| Total decode time | 412.54 s | 416.44 s |

On the 182 calls in that length range without prefix saves, parking
or resumption, total prompt time fell 3.4%, from 50.49 s to 48.76 s.
Both replays overlapped CPU builds. The increase in total decode time
was concentrated in calls with fewer than 128 new tokens.
