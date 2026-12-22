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
