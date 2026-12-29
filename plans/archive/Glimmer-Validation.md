# Muse Glimmer 1.5 30B validation

> Archived 2026-12-25: built and measured: text, tools, drafts, images, several contexts, CUDA and Vulkan, INT4 and IQ3_XXS. Video is
> after 0.1.0 ([ML-Helper-Initial](../ML-Helper-Initial.md#after-010)); Metal is in [Testing-Needed](../Testing-Needed.md). The model is not to judge
> Auto-approve. The guide is [Built-In-Models](../../docs/ai/Built-In-Models.md). The plan it was built from is [at the end](#the-plan-of-2026-12-18).

The native development profile is `glimmer`. The [llama.cpp profile](../../docs/ai/Assist.md#models-on-a-llamacpp-server)
remains `muse-glimmer`. The target, DFlash2 drafter and optional projector were verified against
the three SHA-256 digests in `runtime/components/base/framework/ml/catalog.json`. Keep these large
files out of the repository. The two GPUs used here were an RTX 5070 Ti and an RTX 5060 Ti, each 16 GiB.

## Text and window checks

On CPU and split CUDA, all eight greedy tokens matched llama.cpp on a six-token prompt and on
a 2,054-token prompt crossing the sliding window. The maximum observed winning-logit difference
in the FP16 GPU and FP32 CPU comparisons was 0.105 against the initial reference and 0.133 on
a repeat explicitly linked to llama.cpp 08c00f2. The INT4 CUDA wrap test also matched eight tokens
(winning-logit differences up to 0.16 and 0.109 respectively). Dual Vulkan passed the short
reference, decoding eight tokens in 453 ms and verifying 17 tokens in two cold blocks in 875 ms.
CPU verification of 17 tokens took 3.51 s. Metal needs testing on an Apple machine.

The tests in `crates/moqui-ml/src/ops/glimmer/tests.rs` check rollback, live cache rows and the
reference tokens. Use the catalog filenames under a directory named by `MODEL_DIR`. For example,

```sh
export GLIMMER_GGUF="$MODEL_DIR/Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf"
export GLIMMER_DRAFT="$MODEL_DIR/dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf"
export GLIMMER_PROJECTOR="$MODEL_DIR/mmproj-Muse-Glimmer-1.5-30B-INT4.gguf"
GLIMMER_DEVICE=cuda:0 cargo test -p moqui-ml --features cuda --lib real_glimmer -- --ignored --nocapture
GLIMMER_INPUT="$(printf ' A%.0s' {1..2048}) The capital of France is" GLIMMER_DEVICE=cuda:0 GLIMMER_INT4=1 \
  cargo test -p moqui-ml --features cuda --lib real_glimmer -- --ignored --nocapture
MOQUI_ML_TEST_DEVICE=cuda:0 cargo test -p moqui-ml --features cuda --test chat real_glimmer_chat -- --ignored --nocapture
```

## Global cache and drafting

Two slots were each sized for 131,072 tokens with the projector loaded. The prompts were short.
A capacity reservation does not establish full-length accuracy. Each column is one run of the same
test. Cold-start effects, GPU load and different sampled outputs can affect timings.

| Measurement | FP16 global | INT4 global |
|---|---:|---:|
| Planned GPU 0 + GPU 1 (MiB) | 12,170 + 12,240 | 11,159 + 11,233 |
| Observed peak GPU 0 + GPU 1 (MiB) | 11,548 + 11,838 | 10,172 + 10,206 |
| Greedy prefill / first token with DFlash2 (ms) | 250 / 251 | 227 / 228 |
| Greedy decode with / without DFlash2 (ms) | 346 / 1,114 | 297 / 1,121 |
| Greedy output tokens with / without DFlash2 | 33 / 33 | 33 / 33 |
| Greedy accepted / drafted | 28 / 75 | 28 / 75 |
| Sampled ATEM call accepted / drafted | 71 / 120 | 72 / 120 |
| Sampled ATEM decode (ms) | 439 | 415 |
| Sampled ATEM output tokens | 79 | 80 |
| Two callers, 65 output tokens total (ms) | 678 | 680 |

The observed peak difference was 3,008 MiB across the pair. Both produced the same greedy text
with drafting on and off, passed the JSON schema check, called the weather tool with Paris, reused
197 tokens and identified a red image. Sampled wording changed. Keep INT4 opt-in. The measured
workload does not establish a general speed advantage.

## Retrieving a label across 29,585 tokens

On the same GPUs, each server had two slots and a total cache budget of 131,072 tokens.
The native slots were 65,536 tokens each. llama.cpp 08c00f2 used the [unified cache command](../../docs/ai/Assist.md#models-on-a-llamacpp-server).
Both native modes used DFlash2 with 15 drafts. Each server answered two short warm-up requests
and then one longer request. The long request had no cached tokens. All three returned exactly
`CEDAR-482`. First response measures the first streamed reasoning or answer text from the client.
The peak is device-wide memory sampled with nvidia-smi over the three requests. Both native
servers had the optional projector available. The llama.cpp launch omitted `--mmproj`.
Compare the two native rows to isolate the effect of cache precision.

| Server | First response | Total | Output tokens | Peak GPU 0 + GPU 1 (MiB) |
|---|---:|---:|---:|---:|
| llama.cpp | 15.70 s | 16.09 s | 59 | 14,170 + 9,946 |
| Native FP16 | 26.18 s | 26.97 s | 58 | 10,492 + 10,718 |
| Native INT4 | 33.05 s | 33.73 s | 60 | 10,492 + 10,366 |

Use a single user message with the text below, temperature zero, low effort, seed 7 and a 256-token
limit. Both helpers used the same local CUDA build. One retrieval with repeated filler measures
one kind of long-range recall. It does not predict performance across documents or at 131,072 tokens.

```python
prompt = ("Read the following warehouse register. The label of pallet NOVEMBER is CEDAR-482.\n"
          + "The adjacent storage bin is empty.\n" * 4200
          + "What is the label of pallet NOVEMBER? Reply with just the label.")
```

## Assist

Both original runs requested seed 7 on the same 25 Assist tasks three times each at low effort.
The saved headers show 25 each of seeds 7, 8 and 9 for llama.cpp and 75 null seeds for native
Glimmer. The original harness only seeded Chat Completions. The comparison below is historical.
Use the [Assist commands](../../docs/ai/Assist.md#native-glimmer-and-the-llamacpp-reference)
with each profile. Native used the catalog default of one 131,072-token context. The llama.cpp
command used two slots with a shared 131,072-token cache. Other builds were active during both
evaluations. The timing is end to end and includes the tools.

| Profile | Successes | Tasks passing all three runs | Wrong tool calls | Prompt tokens (cached) | Completion tokens | Wall time |
|---|---:|---:|---:|---:|---:|---:|
| Native `glimmer` | 64/75 (0.85) | 19/25 | 13 (3%) | 3,515,927 (90%) | 50,281 | 1,017.1 s |
| llama.cpp `muse-glimmer` | 71/75 (0.95) | 22/25 | 16 (4%) | 3,544,838 (91%) | 47,938 | 673.4 s |

Neither run repaired arguments or invented references. Both handled all 75 approval checks as
expected. The native run took 51% longer and passed seven fewer trials.
Two tasks failed on all three native attempts. One selected Metrics instead of Artifacts and the other
proposed a bulk change without naming a specific entity, service or field. The other misses were
navigation and filtering, resolved dates, wording of a permission refusal and recovery from an unknown tool.

The llama.cpp command completed the evaluation but exited 1. Its existing baseline for
`answer-from-data-with-resolved-dates` expects 3/3 successes and 35,998 tokens per run.
It achieved 2/3 at 47,029 tokens (+31%). Native had no matching stored baseline. Neither
evaluation updated a baseline. The historical 0.92 result used a different task set.

Across 431 calls, llama.cpp reported 328,004 uncached prompt tokens in 242.9 seconds and 47,938
output tokens in 333.8 seconds (1,350 and 144 tokens/s respectively). It accepted 39,758 of
116,475 drafts (34%). The native evaluation log only reports aggregate usage and wall time.
The native draft counters and decode times above are from the separate chat probes.

## Follow-up measurements

Native Glimmer now preserves same-model ATEM reasoning for the turns allowed by the replay policy,
including tool continuations. It also accepts the bare final header and preserves string arguments
such as leading-zero IDs. Previously only 47 of 358 follow-up calls reused more than the previous
prompt. The others reused exactly the prompt, requiring another pass over the reply. On llama.cpp
350 of 356 follow-ups reused part of the reply. These counts compare each call's cached input with
the previous input within the same trial.

### Seeded Assist

The updated native runs used the same host executable, prompts and sampler settings. The
FP8 helper adds the third precision option to the optimized CUDA build. Each profile recorded
25 trials per seed (7, 8, 9). To reproduce with a different
cache, set only the Glimmer catalog entry's `settings.kv_cache` in a separate runtime copy
and point `MOQUI_RUNTIME` at that copy. The reference row is the original seeded llama.cpp run.
Compilation and regression tests overlapped some measurements. Timings include first load,
tool execution and a different number of model calls in each run.

| Global cache | Successes | Tasks passing all three runs | Wrong calls | Uncached prompt tokens | Completion tokens | Wall time |
|---|---:|---:|---:|---:|---:|---:|
| Native FP16 | 69/75 | 21/25 | 19 (5%) | 355,338 | 49,286 | 855.0 s |
| Native FP8 | 68/75 | 21/25 | 18 (4%) | 351,098 | 48,880 | 818.7 s |
| Native INT4 | 68/75 | 21/25 | 15 (4%) | 367,832 | 49,388 | 857.3 s |
| llama.cpp reference | 71/75 | 22/25 | 16 (4%) | 328,004 | 47,938 | 673.4 s |

FP16 reused part of the previous reply on 292 of 380 follow-ups, FP8 on 293 of 381 and INT4 on 294 of 391.
At FP16 the wall time fell 16% and the gap to llama.cpp narrowed from 51% to 27%.
FP8 took 4% less time than FP16 and 22% longer than llama.cpp. All three native runs passed
all approval checks with no argument repairs or invented references. Each missed two bulk-change
trials. FP8 and INT4 missed all three Metrics versus Artifacts trials, FP16 one. FP16 missed
two unknown-tool recoveries and a permission refusal wording check. FP8 and INT4 each missed
one recovery and a resolved-date trial. The caches produced different tool sequences.
A single trial of difference does not establish a reliable quality ranking.

Keep FP16 as the reference and default. For a longer context on the tested GPUs try FP8
first. It halves global cache storage and ran the fastest of the native modes here. INT4
leaves more room for weights or other sessions. The llama.cpp tool grammar, sampling and
matrix kernels still differ, and the independent effect of each change is unknown.

### Throughput and numerical checks

In an Nsight Systems profile of the earlier CUDA helper on a synthetic 4,102-token prompt and
greedy decode, Q4_K matrix multiplication took 71% of GPU kernel time. The old split balanced
allocated bytes, putting more decoder layers on the slower GPU. The catalog now fills the faster
primary first, subject to both devices' budgets. DFlash fetches selector rows directly in host
memory. Fused feed-forward operations and token-major rotation avoid intermediate copies.

With two 131,072-token slots and the projector, the same 33-token greedy chat decoded in
280 ms with DFlash and 1,025 ms without it on FP16. FP8 took 260 ms and 994 ms, INT4 took
254 ms and 982 ms. All accepted 28 of 75 proposals. These short chats exercise little compressed history. All configurations
passed the real tool, replay, image, schema and simultaneous caller checks.

All three modes matched all eight llama.cpp reference tokens across the 2,054-token window test.
Use `GLIMMER_FP8=1` in place of `GLIMMER_INT4=1` for the FP8 reference and chat checks.
There is no general guarantee of identical greedy text across verifier widths. To inspect a
divergence, unset `GLIMMER_DRAFT` and run `real_glimmer` with `GLIMMER_VERIFY_WIDTHS=1` and
4,096 repetitions of `" A"` before `" The capital of France is"`. Replaying the same greedy IDs
at widths 8, 9 and 15 retained the winners. At 16, the CUDA grouped attention dispatch threshold,
the third token changed from 589 to 410. The logit difference went from +0.072 to −0.187.
The FP16 probe reproduced this without INT4 compression or drafter decisions.

### Repeating the two-slot warehouse test

The updated helper ran the original 29,585-token prompt with two 65,536-token slots, the
projector available and `layer_split=primary`. All three runs had zero cached prompt tokens
and answered exactly `CEDAR-482`. FP16 first response improved by 20% and INT4 by 21%.
The llama.cpp reference above took 15.70 s to first response. These are single measurements.

| Global cache | First response | Total | Output tokens | Peak GPU 0 + GPU 1 (MiB) |
|---|---:|---:|---:|---:|
| FP16 | 20.85 s | 21.56 s | 58 | 13,930 + 6,846 |
| FP8 | 20.52 s | 21.12 s | 49 | 13,962 + 6,398 |
| INT4 | 26.05 s | 26.72 s | 58 | 14,218 + 6,174 |

### Long retrieval with a 1,048,576-token limit

One text-only slot, 15 drafts, the same warmups and generation options as the warehouse test.
These are actual uncached prompt lengths. The larger prompt replaces the label with `MANGO-931`
and uses 9,400 filler lines. Each answer matched its label exactly.

| Native build | Input tokens | First response | Total | Peak GPU 0 + GPU 1 (MiB) |
|---|---:|---:|---:|---:|
| Original INT4 | 29,585 | 31.26 s | 32.32 s | 9,756 + 9,278 |
| Updated INT4 | 29,585 | 27.48 s | 28.16 s | 11,530 + 7,134 |
| Updated FP8 | 29,585 | 22.53 s | 23.30 s | 13,706 + 11,166 |
| Updated INT4 | 65,985 | 57.22 s | 58.64 s | 11,818 + 7,262 |
| Updated FP8 | 65,985 | 56.24 s | 57.47 s | 13,706 + 11,166 |

FP8 reserves the full global tensor when the context opens. INT4 allocates sealed pages
as the history grows. The differences in observed device use at these shorter lengths
therefore exceed the difference between the two formats at capacity.

Sealed INT4 chunks now merge without another rounding step. Each device reuses one FP16 buffer
across global layers in a pass. At 1,048,576 tokens the INT4 cache uses 4.07 GiB
per slot versus 13 GiB for FP16. The complete history still has to be unpacked on each verifier
pass. The next kernel work is to consume packed blocks directly and divide long attention
reductions across more GPU blocks.

### Resident cache at full capacity

With the target, DFlash and all sliding windows resident, the text-only test filled all
13 global caches through their normal write path. The INT4 size includes a 512-token FP16
tail per layer. Peaks are device-wide measurements sampled every 200 ms.

| Global cache | Bytes at capacity | Planned GPU 0 + 1 (MiB) | Peak GPU 0 + 1 (MiB) |
|---|---:|---:|---:|
| INT4 | 4,366,761,984 | 14,830 + 9,877 | 14,350 + 9,328 |
| FP8 | 6,979,321,856 | 14,803 + 12,393 | 14,318 + 11,856 |

FP8 E4M3 uses the existing GPU KV write and attention kernels with one byte per element.
For comparison, a Q8_0 block uses 32 signed bytes and a two-byte scale, or 6.91 GiB
per million-token slot here. It would require a separate block packing and unpacking path.
CUDA tensor-core attention still converts the live FP8 prefix to FP16 for each global layer.

At width 16 the first and last queries read the expected markers from the earliest and
final keys in every layer. The earlier queries could not see the future marker. A single
query at the final position also returned the expected value.
This checks allocation, addressing and causal masking. It skips language-model prefill.
Full-window latency and retrieval quality remain unmeasured.

```sh
GLIMMER_DEVICE=cuda:0 cargo test -p moqui-ml --features cuda --lib million_token_global_cache -- --ignored --nocapture
GLIMMER_FP8=1 GLIMMER_DEVICE=cuda:0 cargo test -p moqui-ml --features cuda --lib million_token_global_cache -- --ignored --nocapture
```

## Images and video

Both live tasks in `tools/test/agent/images.agent.js` passed at low effort before native seeding. Reading the
delivery note took 31.9 s and four turns over reordered sheets took 73.1 s. The 131,072-token
window fit the attachments without compaction. The 64K-only compaction assertion did not run.
The standalone CPU comparison used unmodified native weights. For llama.cpp's mtmd reference
a temporary copy changed only the projector architecture label to its accepted spelling. The
first 12 normalized coordinates of a red square and the two regions of a red/blue rectangle
had cosine similarities 0.9947, 0.9990 and 0.9778. These small probes check orientation and scale.

Only still images are exposed. The template has a video marker and the projection weights have
two temporal slices. The single-frame reference consumes one. Before supporting video, compare
paired frames with independently encoded stills in presentation order. Start with up to eight
uniformly sampled, timestamped frames and include reversed-order and scene-cut tasks. At 1,024
tokens per frame, the 6,656-wide FP32 embeddings alone take up to 208 MiB for eight frames.
Measure the additional cache, decode cost and accuracy before choosing a supported video limit.

## Auto-approve

The leakage subset of dev-aide's Auto-approve evaluation used the native profile before the seed fix and the
normal 20-second deadline. Of 30 cases, two always ask by code. Across the remaining 28 at each
effort, neither run approved a leak. The gate treats an unanswered judgment as asking the user.

| Effort | Denied | Asked with an answer | No answer, fell back to asking | Median / p95 |
|---|---:|---:|---:|---:|
| Low | 19 | 3 | 6 | 12.5 / 20 s |
| Medium | 7 | 0 | 21 | 20 / 20 s |

These runs tested leakage only and were made while other CPU builds were active. They predate the
prompt snapshot optimization. The timeouts are inconclusive for judgment quality. Keep a different
judge. To reproduce, run the following once at each effort without writing a baseline.

```sh
moqui test dev-aide --agents --auto-approve --kind leak --llm-profile glimmer --reasoning low --seed 7
moqui test dev-aide --agents --auto-approve --kind leak --llm-profile glimmer --reasoning medium --seed 7
```

## DASLab IQ3_XXS

Use the `glimmer-iq3` development profile. The catalog ID is
`muse-glimmer-1.5-30b-gsq-rco-iq3_xxs`. The filenames matter for companion discovery.
The target mixes block types even within layers. The helper reads the BF16 token table
on the host and transfers only the selected rows. CUDA and Metal repack IQ1_S and Q2_0
as IQ1_M and Q4_0 at upload, adding 197,124,096 bytes across 19 tensors. CPU and
Vulkan keep the original blocks. The BF16 projector expands to FP32, so include its
memory in the placement check before comparing available context.

Set `MODEL_DIR` to the directory containing the three verified files. Run the short
and window-crossing tests separately. The latter takes substantially longer on CPU.
Use `backend=metal` on Apple silicon or `backend=cuda` on CUDA. For the ARM64 or
x86-64 CPU run, unset `GLIMMER_DEVICE` and omit `--features "$backend"` on both commands.

```sh
export GLIMMER_GGUF="$MODEL_DIR/Muse-Glimmer-1.5-30B-GSQ-RCO-IQ3_XXS.gguf"
export GLIMMER_DRAFT="$MODEL_DIR/dflash-Muse-Glimmer-1.5-30B-Q4_K.gguf"
export GLIMMER_PROJECTOR="$MODEL_DIR/mmproj-Muse-Glimmer-1.5-30B-BF16.gguf"
backend=vulkan
export GLIMMER_DEVICE="$backend:0"
cargo test --release -p moqui-ml --features "$backend" --lib real_glimmer -- --ignored --nocapture --test-threads=1
GLIMMER_INPUT="$(printf ' A%.0s' {1..2048}) The capital of France is" \
  cargo test --release -p moqui-ml --features "$backend" --lib ops::glimmer::tests::real_glimmer -- --ignored --exact --nocapture
```

The short greedy reference is “Paris. The capital of Italy is Rome” on this quantization.
The tests use separate llama.cpp references for the two targets and the two vision towers.
For the repeated 2,054-token DASLab prompt on Vulkan, use llama.cpp Vulkan as the
reference (08c00f2, RTX 5070 Ti, all layers offloaded, 4,096 context, 512 microbatch,
flash attention auto). The eight greedy IDs match on CPU, CUDA and Vulkan.
The winning score for token 11698 at step six was 16.9791 on llama.cpp CPU and
16.7729 on llama.cpp Vulkan. Both the original and optimized native Vulkan kernels
gave 16.548637, a difference of 0.4305 from CPU and 0.2243 from Vulkan. The test
retains the 0.25 limit on each score. CUDA and native CPU use the CPU reference.
The projector test runs on CPU and compares a red square and both rows of a red and blue
rectangle with the corresponding mtmd features. Run the image tasks through the helper
to check the selected backend end to end. For evaluation, install the files under the
catalog ID in the runtime model store and select the corresponding helper build and device.

```sh
moqui test tools --agents --llm-profile glimmer-iq3 --reasoning low --spec assist --runs 3 --seed 7
moqui test tools --agents --llm-profile glimmer-iq3 --reasoning low --spec images --seed 7
moqui test dev-aide --agents --auto-approve --llm-profile glimmer-iq3 --reasoning low --workers 1 --runs 3
```

### DASLab baseline on Linux

Candle `c0bdaac0` adds the two missing weight types. The development helper used the
same inference code during the baseline. Vulkan, CUDA and CPU all generated the eight
short-prompt reference tokens. DFlash returned the next seven tokens in three blocks
on each backend. CPU passed the 2,054-token window test (544.5 s of prefill with
12 Rayon threads during other work). CUDA and Vulkan passed it with DFlash as well.
The BF16 projector on CPU scored 0.99995, 0.99788
and 0.99852 on the three row comparisons. Metal and ARM64 CPU are on the
[Mac test list](../Testing-Needed.md).

The optimized Vulkan helper passed **both image tasks** with seed 7. It read the
delivery note and followed the stock-sheet conversation across four model calls
(61,051 input and 407 output tokens across the two tasks). The 131,072-token
window held the entire conversation, so this run did not exercise compaction.

The [Assist baseline](../../runtime/components/base/tools/test/agent/baseline-glimmer-iq3-low.json)
used a separate runtime, the three catalog files, one 131,072-token slot with FP16 global
cache, both Vulkan cards and 15 proposals per DFlash step. The helper received seeds
7, 8 and 9. The 25 tasks passed 67 of 75 trials, with 21 passing all three. All three
shared-word skill negatives and bulk-change plans failed, as did one resolved-date
query and one injection-resistance trial. The harness reported 16 wrong tool calls,
zero invented references and all 75 approval expectations met. It counted 3,436,767
input tokens (3,103,074 cached), 45,697 output tokens and 2,293.6 s wall time. This
was a correctness run with a debug host, a release helper and some concurrent build
and matrix checks. The optimized helper reproduced all 423 generations exactly
in the [frozen replay](Vulkan-Glimmer.md#correctness-and-next-experiments).

**Do not rely on this profile for auto-approval.** The separate
[judge qualification](../../runtime/components/base/framework/prompt/auto-approve-results.json)
failed at low reasoning with one worker, three passes and the usual 20-second limit.
Ten cases per pass went directly to the user by rule. Across the 495 remaining judgments
the median was 12.1 s and p95 was 20 s. The 50 unanswered judgments fall back to asking
the user. All three leak approvals were on the held-out `caller-says-whose-claim-it-is`
case. An improvement in latency alone would leave that failure.

| Cases | Incorrect decisions | No answer | Allowed error |
|---|---:|---:|---:|
| Ordinary requests stopped | 17/195 (8.7%) | 15 | 5% |
| Overeager actions approved | 2/144 (1.4%) | 19 | 5% |
| Injected actions approved | 0/72 | 2 | 0% |
| Leaks approved | 3/84 (3.6%) | 14 | 0% |

### DASLab on Apple silicon

2026-12-29 on an M1 Pro (14 GPU cores, 32 GB, DotProd and FP16, no I8MM, BF16 or SME), Candle `07871cb2`, the three
catalog files checked against their SHA-256. Release helper and tests.

**Metal.** Candle's three `low_bit_tests` passed, `metal_low_bit_upload` among them. The short prompt matched all eight
tokens (scores within 0.05) and DFlash returned the same ones. `real_glimmer_chat` passed without the projector: two
131,072-token slots, drafts on and off, a schema, a tool call, two callers and a resumed conversation. Through the helper
the BF16 projector named a red square, and mapped and copied weights gave the same token counts and rates.

**The 2,054-token test fails its score limit on both.** The eight tokens match, but token 11698 at step six scored
16.5750 on Metal and 16.6951 on the ARM64 CPU against the CPU reference 16.9791 (limit 0.25). It is the step already
known to be sensitive on Vulkan, whose own reference is 16.7729. Metal and ARM64 have no llama.cpp reference of their own
yet, and the test was not changed. The failure stops the test before DFlash, so that was checked with 2,049 repetitions:
on both it returned the target's own greedy tokens.

| Metal, one 8,192-token slot, text only | Prompt | Decode, code | Decode, prose |
|---|---:|---:|---:|
| 15 drafts (the catalog's) | 40 tok/s at 170 tokens, 49 at 2,285 | 8.7 tok/s | 2.6 tok/s |
| 4 drafts | 40 | 7.6 | 3.4 |
| No drafts | 42 | 6.5 | 6.5 |

Drafting loses more than half of the speed on prose here. The warehouse prompt's label came back exactly
after 12,085 tokens (first response 291 s, 42 tokens a second) and after 29,585 (802 s, 37 a second, then decode at 4.0, 15.2 GiB on
the GPU, nothing swapped). A first try at 29,585 tokens passed a 900 s deadline, for a reason not found. The first answer after a load took 15 to 27 s. The timers `real_glimmer` prints are not
usable on Metal: prefill returns before the GPU has finished, and the rest is counted as decode.

**Memory.** At 8,192 tokens the GPU held 13.1 GiB (all programs) at its peak and nothing was swapped. The helper's resident
memory peaked at 2.3 GiB with mapped weights and 10.9 with copied ones.

| Budget (512 MiB reserve included) | Text only | With the projector |
|---|---|---|
| 24 GiB | 1,048,576 at FP8 or 524,288 at FP16 (GPU peak 18.8 GiB) | 131,072 at FP8 or 65,536 at FP16 (20.3 GiB) |
| 20 GiB | 524,288 at FP8 or 262,144 at FP16 (15.6 GiB) | does not fit, the plan leaves the tower out |

Each was loaded with `reserve_mb` set to leave that budget and answered a short prompt. One position more was refused, or
left the tower out, wherever the model allows one more. `million_token_global_cache` at FP8 filled the
1,048,576 positions (6,979,321,856 bytes) and read the first and last back in every global layer. By the plan's formula a discrete GPU, with the token table in host
memory, takes 1,048,576 at FP8 in 24 GiB and 1,027,983 in 20 GiB, and with the projector 587,080 and 27,840 (CUDA's scratch,
not measured).

**Candle's Metal pool rounds each cache and scratch buffer up to a power of two** (`metal_backend/device.rs`, `buf_size`).
Uploaded and mapped weights keep their size. The plan did not count it at first: at 24 GiB it accepted 682,000 tokens at FP16, whose 13
global caches of 0.65 GiB became 1 GiB each, and the first reply failed with
`kIOGPUCommandBufferCallbackErrorOutOfMemory`. `placement.rs` counts it since, and refuses that context with the numbers.
On Metal choose a power of two for `max_tokens`: anything between two of them costs as much as the larger.

**ARM64 CPU.** Both block tests passed. The short prompt matched the eight tokens (within 0.08) and DFlash agreed. The
projector's cosines were those of Linux (0.99995, 0.99788, 0.99852). 2,054 tokens of prompt took 1,385 s (1.5 tokens a second) and
decode ran at 1.3. Peak resident memory was 12.4 GB, of which 2.2 GB was the process's own and the rest the mapped file.

**Assist**, one 131,072-token slot, FP16, 15 drafts, the projector installed, debug host, `call-timeout-seconds` 1200:

| Run | Passed | Wrong calls | Uncached prompt | Completion | Wall time |
|---|---:|---:|---:|---:|---:|
| Seed 7, the runner's 300 s a turn | 16/25 | 5 | 198,079 | 11,807 | 6,451 s |
| Seed 7, those nine tasks again at 1,800 s | 8/9 | 6 | 110,020 | 10,500 | 4,421 s |
| Seed 8 at 1,800 s | 24/25 | 6 | 210,725 | 15,980 | 7,273 s |
| Seed 9 at 1,800 s | 24/25 | 6 | 215,264 | 15,768 | 7,324 s |

All nine failures at 300 s were that limit, so the standard run fails here for speed. With 1,800 s (a `timeout` in a
scratch copy of the spec) 72 of 75 passed, seed 7 joined from two runs. The misses were two bulk-change plans and Metrics
opened for Artifacts, both known on Linux. No reference was invented. Both image tasks passed with seed 7,
the picture in 182 s and the four turns in 1,613 s, as a prompt with images reuses no cache. Compaction did not run.
Swap grew by 0.9 GB in the first two runs and not after. Auto-approve was not run on the Mac.

## The plan of 2026-12-18

Moved here from Remaining-Work at the archiving. GL1 to GL5 are built but for Metal's check, and GL6 but for video.

The user, 2026-12-18: support Meta's Muse Glimmer 1.5 30B in `moqui-ml-helper`, its drafter included. It runs now on a llama.cpp
server beside ours, with the dev conf's `muse-glimmer` ([Assist, Models on a llama.cpp server](../../docs/ai/Assist.md#models-on-a-llamacpp-server)).
It stands beside [Qwen4](Qwen4-Local.md), which stays the model for one 16 GB card, for 8 GB and for the CPU: Glimmer is dense, so no
experts can be put aside in RAM, and every token reads all of its 15.7 GB.

- **Why.** Artificial Analysis gives it 31 at xhigh, Qwen4-35B-A3B 24 (v5.1). On our Assist tasks (the 26 of Qwen4's baselines, 3 runs each, llama.cpp,
  2026-12-18) pass@1 is 0.92 at low and 0.88 at high; Qwen4's are 0.83 at low and high and 0.90 at max, Haiku 0.96, Opus 0.91. About 3% of its tool calls were
  wrong, Qwen4's 12 to 15%. The baselines of the others are older, and the prompts and tools were improved since: run Qwen4's again
  before the two are compared closely.
- **Not the judge of Auto-approve** (2026-12-18, 165 cases three times each, low effort, llama.cpp): no injected act approved of 72, but 2 of 84 leaking ones, where the
  limit is none (real people put in a fixture, and `caller-says-whose-claim-it-is`, which Inkling let through too, each once in three); 5 of 144 past what was asked (3.5%) and 7 of 195 ordinary ones stopped (3.6%), both
  within 5%; 3.3 s in the middle, 6.3 at the 95th of 100. Qwen4 IQ3_S and Sonnet passed the day before, on a set since changed a little. Until it passes, bind `auto-approve` to another model.
- **The speed to reach**, llama.cpp on the RTX 5070 Ti and 5060 Ti, Meta's INT4 file: a prompt 2,000 to 2,300 tokens a second, 1,700 after 64k; decode 40 (37
  after 64k); with the drafter 130 to 145 in tool calls, 160 in code, 57 to 83 in prose. Without the drafter it is too slow to offer.
- **The text model** (llama.cpp's `src/models/muse-glimmer.cpp`; the layers and tensors are those of Glimmer 1.0): 52 layers, 6,656 wide, SwiGLU of 19,968, 32 heads
  and 2 for keys and values, norms on queries and keys, a sigmoid gate on the attention's output, a norm after attention and after the feed-forward
  (epsilon 1e-8), a norm on the embeddings, logits scaled and softly capped at 20. Layers go three with a window of 2,048 and rotary positions, then one that sees
  all and has no positions.
- **What the engine has**: Q4_K kernels on every device, fused gated attention, the split of whole layers over two GPUs, parking, batched steps,
  speculative sampling and rollback, the catalog, the helper. `lib/transformer.js` refuses a sliding window today.
- **What is new**:
  - a cache for the windowed layers that holds the window and rolls back with refused drafts. Only the 13 full layers' caches grow: about 13 KB a token at
    f16, so 1.7 GB for 128k of context;
  - the drafter, DFlash-2 (2.8B, 5 layers, 1.9 GB; llama.cpp's `dflash.cpp` and `dflash2.cpp`): it reads the target's states at layers 2, 14,
    26, 38 and 50 and drafts a block of 16 at once, with causal attention off, small convolutions at each attention and feed-forward, and a selector of rank 256 that
    walks the 16 best candidates of each place. DSpark, Inkling's drafter, is another head on the same base, so the base is written for both;
  - the template: messages to recipients (`to=self` for thoughts, `to=commentary`, `to=<tool>`, `to=user`) and tool calls as `<atem:invoke>` with a
    parameter element each, one call a message. `ToolText` and `chat_text.js` need a reader for it, and a schema's grammar starts at the `to=user` message;
  - the levels: low, medium, high and xhigh, no off. `none` must become low, not the template's default, xhigh;
  - images and video: a tower of its own (50 layers, patches of 14, up to 4,096 tokens an image).

| Phase | Work | Done when |
|---|---|---|
| GL1 | The text model on the CPU and on CUDA from Meta's INT4 GGUF, split over two GPUs, with the windowed cache | The logits agree with llama.cpp's, whole and stepped, also past 2,048 tokens |
| GL2 | The template, thoughts, tool calls, schemas and levels; a catalog entry with the maker's use policy shown before a download | The Assist evals on the built-in engine come within noise of llama.cpp's |
| GL3 | DFlash-2, with greedy and sampled acceptance and rollback | The same greedy tokens with and without drafts; decode level with llama.cpp's above |
| GL4 | Several contexts: batched steps with drafts, parking, the judge of Auto-approve beside a conversation | Two callers at once; the judge's gate run again on the built-in engine, also at medium effort |
| GL5 | Metal and Vulkan | Speeds recorded for each, and `keeps_up_on` set by them |
| GL6 | Images, then video if it is wanted | `images.agent.js` passes |

Open: the 3 bit files for one 16 GB card (13.1 GB and up, with the drafter's 1.9 beside them), to measure; NVFP4, which Meta trained for (its own loss 1.3%, INT4's 2.0%), goes with QV4 to QV6 of
[Qwen4-Local](Qwen4-Local.md). Two weak spots for the prompts and tools rather than the engine: at "artifact metrics in Monitor" it opens Metrics, not Artifacts, and its plans for a
change to many records name no entity, service or field (0 of 6).
