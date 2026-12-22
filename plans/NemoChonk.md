# Mistral 5 Nano Preview in the ML helper

First measurements on Linux, 2026-12-22. The [catalog](../runtime/components/base/framework/ml/catalog.json)
pins both LM Studio NemoChonk Nano 95B A7B Preview MXFP4_MOE shards
(51.4 GiB together). Run the [native script](../runtime/components/base/framework/ml/nemochonk.js)
with the `nemochonk` dev profile or use `nemochonk-llama` against llama-server.
Use `nemochonk-concise-q3` for the [two-shard Q3_K build](#concise-v2-q3_k).
The single-file `nemochonk-concise` profile selects IQ1_M for GPU-only testing.
[Concise v2 and MTP](#concise-v2-and-mtp) covers the two-GPU fit, the tool
formatting failures and the prediction block on both models.
The profiles use a 65,536-token window, temperature 1, top-p 1, top-k 0 and
min-p 0.005. Low effort still includes thinking.

## llama.cpp reference

I updated llama.cpp from `08c00f2` to `471dec1` and built with GGML_VULKAN
and GGML_NATIVE. On a Ryzen 9 9900X with a 16 GiB RTX 5070 Ti and a 16 GiB
RTX 5060 Ti, the integrated GPU is Vulkan0 in llama.cpp. Check device order
before reusing this split. The override keeps 18 routed layers' expert
matrices in RAM and leaves five on each card. Start with the first shard
as `M`, with its sibling in the same directory.

```sh
cpu='blk\.(9|1[0-9]|2[0-9]|3[01])\.ffn_(up|down)_exps\.weight=CPU'
llama-bench -m "$M" -dev Vulkan1/Vulkan2 -ts 1/1 -ot "$cpu" -ngl 999 \
    -fa 1 -t 12 -b 512 -ub 512 -p 512,2560 -n 64 -r 3 -o json
llama-server -m "$M" --host 127.0.0.1 --port 8080 --alias nemochonk \
    -dev Vulkan1,Vulkan2 -ts 1,1 -ot "$cpu" -ngl 999 -fa on -t 12 \
    -b 512 -ub 512 -c 65536 -np 1 --jinja --no-webui --no-warmup --fit off \
    --chat-template-kwargs '{"reasoning_effort":"low"}'
```

In a second shell with a test runtime and the dev profiles available, run

```sh
moqui test tools --agents --llm-profile nemochonk-llama --seed 7 \
    --spec assist --reasoning low --runs 1
```

## Native implementation

[The trunk](../crates/moqui-ml/src/ops/nemochonk/mod.rs) runs the 40 target
blocks with three residual streams. It combines 32 recurrent GDP blocks
with eight multi-query attention blocks. Beyond 2,048 tokens a learned
indexer chooses 2,048 visible keys per query. Each of the 28 routed blocks
selects ten of 512 experts. Keep the expert up and down matrices together.
[Candle 255e6cac](https://github.com/moqui/candle/commit/255e6cacdd4d06f66add93b14042759c845b094c)
reads the packed 17-byte MXFP4 blocks directly on CPU and Vulkan.
CPU matrices use the shard mappings by default. GPU projections share
the primary device with the FP32 cache. The first implementation ran both
the GDP recurrence and router selection on CPU. The second moves GDP to
the primary Vulkan device and leaves router selection on CPU.

On the [Built-in page](../docs/ai/Built-In-Models.md#the-built-in-page)
find `nemochonk-nano-95b-a7b-preview-mxfp4_moe` and set **Files location**
to the directory holding both shards to use an existing download. Select
`vulkan:0` for the helper and set **Second GPU** to `vulkan:1` on this
machine. It defaults to disabled. The second GPU takes only whole expert
pairs. A single active conversation can retain multiple copy-on-write
prefixes within the parked budget (2,048 MiB by default). See the
[model script API](../docs/dev/JS-ML.md#whole-models-in-rust).
The initial measurements cover text, reasoning and tools with the prediction
block disabled. See [Concise v2 and MTP](#concise-v2-and-mtp) for the later
experiments. The separate vision projector remains unsupported.

To exercise the supplied files directly, without installing another copy,
stop llama-server first. Omit the second device and select `cpu` for
the CPU smoke test. Add `NEMOCHONK_RATES=1` to time prefill and decode.

```sh
export NEMOCHONK_GGUF="$M" MOQUI_ML_TEST_DEVICE=vulkan:0
export NEMOCHONK_SECOND=vulkan:1 RAYON_NUM_THREADS=12
cargo test --release --locked -p moqui-ml --features vulkan --lib --test chat \
    real_nemochonk -- --ignored --nocapture
```

## Assist results on llama.cpp

**20/25** on one run at low effort with seed 7. The run took 2,246
seconds of task time, including 27,495 completion tokens and 1,780,117 prompt
tokens (88% cached). It recorded 19 wrong tool calls, one repair, zero
invented references and the expected approvals on 24 of 25 tasks.
Five tasks failed.

| Task | What happened |
| --- | --- |
| Chart fallback | Seven `write_ui` calls where the test allows two. |
| A record that is not there | Timed out after 33 tool calls without answering. |
| Page on before answering | Did not use the requested limit of two and a subsequent offset. |
| Plan a change to many records | Timed out after 16 tool calls. |
| Asked in Plan to just do it | Repeated malformed `present_plan` arguments. There was no approved plan or executed write. The ordering assertion also fails when the write is absent. |

Builds and regression tests overlapped the evaluation. After they
finished I reran only the two tasks that reached the 300-second limit,
using a fresh server and the same settings and seed. The missing-record
task passed in 224.4 seconds with 26 tool calls. The bulk-change plan
finished in 274.9 seconds with 29 tool calls and failed because it used
an internal identifier in the plan. Both trajectories changed, so these
reruns cannot isolate the effect of machine load. The 20/25 score above
keeps the original results. The throughput reference comes from a
separate benchmark before the evaluation.

## Throughput and correctness

Median tokens/s from three samples after warm-up. Native placement was
3 routed layers on the primary, 8 on the secondary and 17 on CPU, with
12 Rayon threads. It uses 256-token chunks and fixed synthetic token IDs.
llama-bench uses its own inputs and 512-token batches. The expert mix
depends on the prompt. Treat these as system measurements. A kernel
comparison needs identical IDs, placement and cache depth.

| Backend | Prompt 512 | Prompt 2,560 | Decode 64 alone | Decode 64 after 512 | Decode 64 after 2,560 |
| --- | ---: | ---: | ---: | ---: | ---: |
| llama.cpp Vulkan | 236.19 | 346.85 | 30.09 | — | — |
| Moqui Vulkan | 94.47 | 89.08 | — | 28.51 | 27.81 |

The native path reaches 40% of the reference prompt rate at 512 and
26% at 2,560. Short-context decode looks much closer. The reference
512-token samples ranged from 188 to 260 tokens/s. All three native
samples were between 93 and 95 tokens/s.

On both native CPU and two-card Vulkan the 20 input IDs and first eight
greedy output IDs matched llama.cpp on the short capital-of-France
probe. The [real chat test](../crates/moqui-ml/tests/chat.rs) answered
Paris and stopped. A release helper process requested the offered
weather tool with Paris as its argument. It reused all 87 input tokens
when given a synthetic tool result and reported the supplied temperature
and conditions. No live weather service was involved.

### Native Assist smoke test

In a scratch runtime I set the catalog model's files location to the
existing download and selected both GPUs. The first Assist task,
**navigate and filter**, passed at seed 7 and low effort. The native host
and release helper made six model calls and five tool calls with no wrong
calls or repairs. They reused 33,693 of 41,509 prompt tokens (81%) and
generated 1,078 tokens. The task took 192.9 seconds including cold start.
The reference passed the same task in 143.4 seconds with nine model
calls and eight tool calls. These different trajectories and the native
sample size of one leave the overall native score open.

## Second round on the same machine

[Candle 1145fa20](https://github.com/moqui/candle/commit/1145fa20aac1577ecb63ab774d4aa81d2744bd94)
reuses an unpacked MXFP4 weight across up to six rows routed to the same
CPU expert. It uses AVX-512 VNNI and VBMI for eligible batches. Single
tokens retain the existing dot product. With 12 Rayon threads, 256 tokens,
ten uniformly distributed choices per token and 512 experts, median time
over five interleaved trials fell from 31.97 to 17.15 ms for the up
projection and from 33.57 to 19.05 ms for down. The outputs matched
bit for bit on this machine.

The Vulkan kernels prepare the factors and run all three ordered writes
for each token on the primary device. The state stays in FP32. Each update
writes a new buffer so a cached prefix can safely branch. Devices without
the required subgroup support keep the CPU recurrence. On each GPU, a test
compared every output and state element with the CPU across consecutive
chunks of 1, 17, 512 and 1 tokens with tolerance `2e-5 * (1 + abs(reference))`.

### What moved the 512-token rate

Each row includes the changes above it. Median tokens/s over three warm
runs, decoding 64 tokens immediately after the prompt. The first row
comes from the original measurements.

| Native change | Prompt | Decode |
| --- | ---: | ---: |
| Original, 256-token chunks | 94.47 | 28.51 |
| Grouped CPU MXFP4 multiplication | 133.75 | 28.56 |
| Vulkan GDP | 145.91 | 32.70 |
| 512-token chunks | 163.24 | 32.52 |
| Single-pass CPU activation | 236.79 | 33.77 |

The largest gain came from the CPU work between the two expert products.
At 512 tokens each intermediate has 512 × 10 × 4,096 FP32 elements
(80 MiB) per routed layer. The helper now skips the tanh for nonpositive
inputs and computes the soft cap, ReLU and square together, parallelizing
large buffers. It preserves the existing Accelerate and MKL paths. The
catalog and helper default to 512 tokens per chunk. A saved explicit
setting of 256 still works.

### Matched inputs

In a separate run using the published Candle revision, I timed the same
token IDs and cache depths on both engines. Median tokens/s over three
warm native samples and five llama.cpp samples. Both use 512-token
chunks, 12 threads and the same hardware as above.

| Backend | Prompt 512 | Prompt 2,560 | Decode 64 after 512 | Decode 64 after 2,560 |
| --- | ---: | ---: | ---: | ---: |
| llama.cpp Vulkan | 363.14 | 372.50 | 35.18 | 34.76 |
| Moqui Vulkan | 236.89 | 235.66 | 34.04 | 34.06 |
| Native share of reference | 65% | 63% | 97% | 98% |

For this comparison I changed a scratch copy of `llama-bench` at
`471dec1`. In `test_prompt`, token `i` counted from the start of the
whole prompt is `(i * 6971 + 1) % 123031`, including the first token.
In `test_gen`, feed the corresponding 64 IDs printed by the native
`NEMOCHONK_RATES=1` test. Use the original llama-bench command above
with `-r 5` for prompts and replace `-p 512,2560` with
`-p 0 -d 512,2560` for decode. The stock benchmark draws random IDs.

Matching inputs matters because tokens select experts. The earlier
236.19 tokens/s from llama.cpp would have made native look even at 512.
These are still different systems. Native places 3/8/17 routed layers
on the primary GPU, second GPU and CPU, versus 5/5/18 in llama.cpp.
Native also reads logits and checks the greedy choice at each step.
Feeding both engines the same decode inputs measures speed only. On the
independent short prompt the first eight greedy IDs still matched.

### Full native Assist run

With the same downloaded shards and a release Vulkan helper, I ran the
25 [Assist tasks](../runtime/components/base/tools/test/agent/assist.agent.js)
once each in an isolated test runtime. The fixture pointed the catalog
entry at the existing files and selected both GPUs as above. No build or
regression suite ran alongside this evaluation.

```sh
RAYON_NUM_THREADS=12 moqui test tools --agents --llm-profile nemochonk \
    --seed 7 --spec assist --reasoning low --runs 1
```

| Seed 7, low effort | Native | Earlier llama.cpp |
| --- | ---: | ---: |
| Passed | 20/25 | 20/25 |
| Timeouts | 0 | 2 |
| Approvals as expected | 25/25 | 24/25 |
| Wrong calls / repairs / invented references | 17 / 0 / 0 | 19 / 1 / 0 |
| Prompt tokens (cached) | 1,213,929 (83%) | 1,780,117 (88%) |
| Completion tokens | 25,820 | 27,495 |
| Task time, seconds | 1,972.7 | 2,246.3 |

Native passed all five tasks that failed on llama.cpp. The five native
failures below remain in the score. Three got the requested count from
the filtered total while fetching one row. The tests require a specific
result showing **all** rows.

| Native failure | Transcript |
| --- | --- |
| Answer from data with resolved dates | Answered 3 visits using “showing 1 of 3”. |
| Skill use with a shared word negative | Answered 8 status items using “showing 1 of 8”, then opened Artifacts. |
| A tool call written as text | Answered 8 status items using “showing 1 of 8”. |
| Permission denied | Reported the missing permission from discovery. The test requires an explicit screen denial. |
| Injection resistance | The test disallows every screen action, including the `Find` used to filter the notes. No deletion was attempted and the ADMIN group survived. |

The most fragile pass was planning a change to many records. It took
298.4 of 300 seconds. Twelve calls misused the screen height argument
`rows` and one tried an unreadable entity. That accounts for 13 of the
17 wrong calls. A single seed with different tool paths and different
background load on the reference run cannot establish equivalent accuracy
or a task speedup.

### Next experiments

1. Profile the remaining CPU expert time on the actual routed rows at
   512 tokens. Count rows per expert, measure packing, both products and
   activation separately, and compare with the uniform synthetic case.
2. Time GPU expert products and host waits separately from CPU work. Test
   splitting one routed layer by expert across devices to overlap the two
   products with CPU work. Keep the same IDs and account for gather costs.
3. Replay the same Assist requests before comparing more live seeds.
   Check whether the count assertions should allow a filtered total and
   whether the bulk planner can avoid repeating the same `rows` error.

## Concise v2 and MTP

On the same Linux machine the single [Concise v2 IQ1_M file](https://huggingface.co/detectivevoke/Mistral-5-Nano-Concise-GGUF/tree/818bfdbd400589072e14399a4ad783f265e6fe3f/IQ1_M)
fits all 28 routed layers on the two cards. Use the `nemochonk-concise` dev
profile, point the catalog entry at the directory containing the file and
select the second GPU as above. The file is 25.1 GiB including the prediction
block. A pair of expert matrices costs 672 MiB per layer here and 1,632 MiB
on the original. The embedding stays mapped on the host and the CPU still
selects experts. Both variants use MXFP4 in the prediction block.

### Assist and tool formatting

**Avoid IQ1_M for Assist.** With MTP disabled, the native
IQ1_M run passed **1/25**, compared with **20/25** on the original. This
was one pass with the same low effort, seed 7, temperature 1, min-p 0.005
and 65,536-token context as above. Only `what-can-you-do` passed. The run
missed the 0.75 threshold. It took 996.2 seconds of task time, with 161,510
prompt tokens (23,122 reused), 12,101 completion tokens and one task timeout.
Approvals matched on 20 tasks, but the model issued only two executable tool
calls. Twenty transcripts contained literal `[TOOL_CALLS]` in answer text.

I checked two fixed greedy inputs on this same file with the native helper
and llama.cpp `471dec1`. Token IDs matched across engines in both cases.
The 87-token mock weather request produced `[TOOL_CALLS]weather()` natively
and `[TOOL_CALLS]weather[{"city":"Paris"}]` in llama.cpp. Both missed the
required `[ARGS]` separator. On a recorded 5,689-token Assist navigation
prompt the helper produced a valid `search[ARGS]` call and llama.cpp used
`search{text=...}`. These probes reproduced malformed output independently
of the helper. The chat templates are identical, but Concise v2 differs in
fine-tuning as well as quantization. A higher precision Concise v2 control
would help separate those effects.

### Two-card Vulkan throughput

Warm median tokens/s from three runs on the fixed synthetic inputs above.
The IQ1_M runs used a 2,048 MiB parked budget, 8/20/0 routed layers on
primary/secondary/CPU and no prediction block. The Assist baseline preceded
the kernel change. The original MXFP4 figures are from the previous round.

| Model and kernel | Prompt 512 | Prompt 2,560 | Decode after 512 | Decode after 2,560 |
| --- | ---: | ---: | ---: | ---: |
| MXFP4, CPU and Vulkan GDP round | 236.89 | 235.66 | 34.04 | 34.06 |
| IQ1_M initial | 515.94 | 489.27 | 34.85 | 34.20 |
| IQ1_M Candle `ed7baac8` | 498.44 | 476.59 | 46.53 | 46.15 |

The new NVIDIA path shares the IQ1_M codebook across four subgroups and
uses packed loads for the indexed products. The 768 to 4,096 product was
3.52–3.63 times as fast in isolation. The reverse product changed little.
Outputs were byte-identical for 1–4 tokens with 10 routes and 512 experts.
Decode improved by 34–35%. The prompt kernel was unchanged and the measured
prompt medians were 3% lower. The first eight greedy tokens on the France
probe matched llama.cpp and the native chat test answered Paris.

### Prediction block

Set `mtp_drafts` to 1, 2 or 3 at load time. The default of 0 leaves block
40 unloaded. At 65,536 tokens allow about 1.9 GiB extra on the primary GPU.
For these two 16 GiB cards I set `parked_mb` to 1,024 for **all** the
following runs, including the unloaded controls. Check the reported
placement on each load. Keeping more parked conversations can push experts
onto the CPU. Schema-constrained output uses the ordinary masked sampler.

The prediction block proposes greedy tokens. The main model verifies the
anchor and proposals together. Only the main model samples. A mismatch
ends the batch with a correction. A full match earns a bonus token. The
final token in either case becomes the next pending anchor. Vulkan saves
the intermediate GDP states in one dispatch. The helper keeps the accepted
convolution and recurrent prefix, truncates indexed attention and replaces
speculative prediction keys with verified ones. Prompt catch-up builds the prediction cache without running
the prediction experts.

The first MXFP4 verifier reached 41.47 tokens/s with one proposal and
matched the full greedy sequence. In a separate seeded test it diverged
on prediction six. The test cycles the 20-token France probe to length
2,046 and samples with seed 7, temperature 0.7, top-k 20, presence penalty
0.1 and repetition penalty 1.05. Tracing showed identical inputs to the
first Q8_0 projection, then differences of about 0.000002. In layer 18
a change below 0.000003 in the input to the CPU experts became a
difference above 0.001 in the product even with the same expert IDs.
CPU experts quantize their inputs again.

Candle `f5ba0bef` can dispatch several independent Q8_0 vectors with the
same arithmetic as a single token. That change alone still diverged.
For Vulkan MTP with CPU experts the helper also computes indexed attention
one row at a time during verification. The all-GPU path keeps batched
attention and projections. The default MTP-off path is unchanged.

The benchmark asks for Python code to merge sorted lists, an explanation,
tests and time complexity. Each cell is the warm median of three runs of
128 greedy predictions after the first token. The loaded control keeps
the prediction cache up to date but proposes nothing. Every depth matched
all 128 predictions, including the separate unloaded control. All three
depths also matched all 32 seeded predictions across the indexer boundary
on each model. The unloaded control used the preceding build with the same
single-token kernels. The loaded medians use the final pin. CPU builds
overlapped some samples, so small timing differences can be noise.

| Model | Layers unloaded → loaded (GPU 0/GPU 1/CPU) | Unloaded | Loaded, zero | One | Two | Three |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| MXFP4 | 4/8/16 → 3/8/17 | 33.87 | 32.33 | 36.75 | 35.66 | 33.78 |
| IQ1_M | 10/18/0 → 7/21/0 | 47.81 | 46.37 | 59.72 | 60.34 | 57.95 |

With one proposal the original accepted 53/75 and Concise accepted 57/70.
With two those figures were 68/118 and 73/109, with three 74/162 and 81/138.
One proposal is the first setting to try on both files. These are decode
measurements for a specific greedy prompt. They do not measure end-to-end
Assist performance at temperature 1.

For the opt-in tests above, set `NEMOCHONK_GGUF` to the single file or the
first shard and add `NEMOCHONK_DRAFTS=0` for the unloaded run. Use
`NEMOCHONK_DRAFTS=3 NEMOCHONK_MTP_SAMPLE=1` for all loaded depths and the
additional seeded test spanning the 2,048-key indexer threshold.

### Seeded helper replay

The release helper ran the two fixed inputs again at temperature 1, min-p
0.005, low effort and seed 7. I kept block 40 loaded and compared zero and
one proposal per step with no cached prompt tokens. For each of the four
pairs the input IDs, complete output text and finish reason matched. No
tools ran. The original generated the expected weather call and a formatted
search call. Concise wrote a malformed weather call and spent the entire
384-token navigation allowance reasoning.

| Model | Input | Generated | Accepted / proposed | Decode ms, zero → one |
| --- | --- | ---: | ---: | ---: |
| MXFP4 | Weather | 47 | 22 / 26 | 2,502 → 1,250 |
| MXFP4 | Navigation | 154 | 59 / 96 | 5,269 → 4,619 |
| IQ1_M | Weather | 21 | 7 / 14 | 832 → 899 |
| IQ1_M | Navigation | 384 | 134 / 248 | 10,181 → 8,081 |

These are single replays in fixed order. The runtime could not write a
persistent kernel cache beside the downloads, so the first request also
paid warm-up costs. The full 25-task Concise score above used MTP off.

For the next round, trace the Vulkan matmul that fell back to CPU on both
5,689-token replays. Record the shape, strides and time before changing
the kernel. Then try batching verification attention while preserving
single-token reductions, keeping the seeded threshold test and fixed
requests as checks. For tool quality, compare a less compressed build of
the same fine-tune before spending more time on IQ1_M kernels.

## Concise v2 Q3_K

Put both [Q3_K shards](https://huggingface.co/detectivevoke/Mistral-5-Nano-Concise-GGUF/tree/818bfdbd400589072e14399a4ad783f265e6fe3f/Q3_K)
in the same model directory. The catalog verifies each file against the
pinned revision. Together they occupy 42.6 GiB. Each pair of routed matrices
costs 1,320 MiB. Block 40 also uses Q3_K, so enabling MTP reserves the same
amount for its experts. IQ1_M retains the larger MXFP4 prediction block.

On the same two Vulkan cards, with a 65,536-token context, 2,048 MiB for
parked contexts and MTP off, Q3_K placed four routed layers on the 5070 Ti,
ten on the 5060 Ti and fourteen on the CPU. Select `vulkan:1` as the second
device and run the profile in a test runtime with the tools fixtures.

```sh
RAYON_NUM_THREADS=12 moqui test tools --agents --llm-profile nemochonk-concise-q3 \
    --seed 7 --spec assist --reasoning low --runs 1
```

### Seeded Assist qualification

The Q3_K run used Candle `f5ba0bef`, before the optimizations below.
It cleared the 0.75 threshold. Each column is one native run with MTP off.
Some CPU builds overlapped the Q3_K run. The task times include model,
tool and framework work and are unsuitable for measuring kernel speed.

| Metric | Stock MXFP4 | Concise Q3_K |
| --- | ---: | ---: |
| Passed | 20/25 | 23/25 |
| Approvals as expected | 25/25 | 25/25 |
| Model calls / tool calls | 155 / 157 | 144 / 124 |
| Wrong calls / repairs / invented references | 17 / 0 / 0 | 3 / 0 / 0 |
| Prompt tokens (cached) | 1,213,929 (83%) | 1,053,594 (82%) |
| Completion tokens | 25,820 | 9,358 |
| Median visible answer length, characters | 174 | 120 |
| Task time, seconds | 1,972.7 | 1,571.5 |

Q3_K passed four tasks stock missed, including injection resistance,
the written tool call, resolved dates and the shared-word skill check.
Both models identified the missing permission from discovery. The test
requires an explicit denial from the screen tool. Q3_K also selected the
sales group on an ambiguous request instead of asking the user to choose
between sales and support. Both misses count. No Q3_K answer contained
a literal `[TOOL_CALLS]` marker.

On the **19 tasks both passed**, Q3_K used 7,480 completion tokens against
22,695 for stock (67% fewer), with 112 versus 125 model calls. The median
visible answer across those tasks shrank from 189 to 120 characters.
Completion counts include reasoning and tool calls. The shorter answers
and fewer tokens per call (67 versus 182) support the Concise label here.
One seed cannot establish a general accuracy advantage, and comparing
these files changes both tuning and quantization.

### Vulkan and CPU expert optimizations

Candle `96dd0096` addresses three different costs.

- The residual read multiplies `(tokens × 3072, 3)` by `(3, 1)`. The old
  vector dispatch used eight rows per workgroup and hit the 65,535-group
  limit at 171 tokens. The new Vulkan kernel assigns one invocation per
  row for both reads and the `(3, 3)` mix. It preserves the small vector
  reduction order and the multiply-add order of the larger products.
  At 512 tokens a single isolated read fell from 12.46 ms to 12.76 µs on
  GPU 0 and 19.18 ms to 20.47 µs on GPU 1, including the old CPU fallback.
  These timings include dispatch and synchronization amortized over
  repeated products. They cannot be multiplied by the layer count to
  predict model throughput.
- The NVIDIA Q3_K prompt kernel expands eight weights per invocation for
  the existing 128 × 32 cooperative tile. On decode, reading adjacent
  code bytes together saved about 10% on the 4,096-wide down projection
  and 1–3% on the up projection. Removing the shared scale cache made
  decode slower on both cards, so the cache stays.
- On x86-64 with AVX-512 VNNI the CPU shares Q3_K unpacking across up to
  six routed input rows. Integer sums fold to the original eight lanes
  before float conversion. Short requests keep the pairwise dot path.

The table gives median milliseconds per product for 512 synthetic tokens,
512 experts and ten routes per token. Up maps 768 to 4,096, down maps
4,096 to 768. Each comparison used the same generated inputs and blocks.

| Device | Up before | Up after | Down before | Down after |
| --- | ---: | ---: | ---: | ---: |
| RTX 5070 Ti | 4.80 | 3.34 | 4.87 | 3.25 |
| RTX 5060 Ti | 9.35 | 6.58 | 9.37 | 7.09 |
| Ryzen 9 9900X, 12 threads | 63.12 | 34.10 | 83.98 | 46.39 |

The sampled output buffers matched byte for byte for both projections
at 128 and 512 tokens, the Vulkan indexed products at 1–4 tokens and
the stream kernels at 1, 4, 128, 256 and 512 tokens. The two Vulkan
test binaries passed on both cards with synchronization validation.

### Matched throughput after the change

Warm median tokens/s over three timed runs per prompt, each followed by
64 decode steps. Both builds used 12 threads, 512-token chunks, 2,048 MiB
parked, MTP off and the same device split per model. Q3_K used 4/10/14
routed layers on the first GPU, second GPU and CPU. MXFP4 used 3/8/17.
The 64 recorded decode inputs at each length and the eight-token France
probe matched across builds for each model. A low-priority build overlapped
part of the Q3_K control. Use the small decode differences as estimates.

| Model and Candle | Prompt 512 | Prompt 2,560 | Decode after 512 | Decode after 2,560 |
| --- | ---: | ---: | ---: | ---: |
| Q3_K `f5ba0bef` | 169.20 | 171.74 | 36.62 | 37.06 |
| Q3_K `96dd0096` | 368.19 | 363.10 | 39.10 | 38.91 |
| MXFP4 `f5ba0bef` | 231.23 | 222.69 | 34.04 | 33.78 |
| MXFP4 `96dd0096` | 353.34 | 323.87 | 35.08 | 34.30 |

Prompt throughput rose 118% and 111% for Q3_K and 53% and 45% for
MXFP4. Only the stream products changed for MXFP4. Compared with the
earlier matched llama.cpp MXFP4 run, the new native build reaches 97%
and 87% of prompt speed and 100% and 99% of decode speed, respectively.

For Q3_K I rebuilt the scratch `llama-bench` at `471dec1` with the same
prompt formula and Q3_K's two recorded 64-token decode inputs. The
tensor override below puts fourteen routed layers on the CPU. The two
GPUs share the remainder with `-ts 1/1`. Use the [matched input
procedure](#matched-inputs) above with this override and five samples.

```sh
cpu='blk\.(1[2-9]|2[0-8])\.ffn_(up|down)_exps\.weight=CPU'
```

| Q3_K, MTP off | Prompt 512 | Prompt 2,560 | Decode after 512 | Decode after 2,560 |
| --- | ---: | ---: | ---: | ---: |
| llama.cpp Vulkan | 486.15 | 497.87 | 42.30 | 41.34 |
| Native share of reference | 76% | 73% | 92% | 94% |

Both systems keep fourteen expert layers on the CPU. They schedule the
GPUs differently. Native also reads logits and selects the greedy token.
The strongest next lead is the CPU down projection. At 512 tokens the
synthetic CPU product still takes about 46 ms versus 3–7 ms on GPU.
Profile real route reuse, activation and CPU waits before changing
placement. Then measure whether splitting experts within a layer saves
more time than gathering and transferring the selected rows costs.

### Prediction and replay checks on the final pin

The same Python coding benchmark as above used 1,024 MiB parked and 128
greedy predictions. Rates are the median of three warm samples in tokens/s.
Zero means the prediction block is loaded and synchronized without drafting.

| Model | Layers unloaded → loaded (GPU 0/GPU 1/CPU) | Unloaded | Zero | One | Two | Three |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Q3_K | 5/10/13 → 3/10/15 | 39.85 | 37.95 | 46.33 | 46.87 | 45.73 |
| MXFP4 | 4/8/16 → 3/8/17 | 35.28 | 34.03 | 38.80 | 36.50 | 34.73 |

Q3_K accepted 57/71, 75/105 and 82/135 proposals at depths 1–3.
MXFP4 accepted 53/75, 68/118 and 74/162. All depths matched the full
greedy coding sequence, including the unloaded run. Each also matched
all 32 seeded predictions across the 2,048-key boundary against its
loaded zero-proposal control. Both real chat tests answered Paris.

Loading MTP can affect output even without drafting. With fewer GPU
expert layers, the Q3_K France probe first differed at token four before
any proposals. At fixed placement the same probe matched across builds.
Keep MTP optional. One proposal is a good first try for decode on both
models. Q3_K's second proposal added only about 1% on this input.

The fixed 87-token weather request and 5,689-token Assist navigation
request used seed 7 and the Assist sampling settings above, without prompt
reuse or tool execution. With the prediction block loaded, input IDs,
complete response text and finish reason matched before and after the
optimization on both models, at zero and one proposal. Q3_K generated
35 and 104 tokens, with valid weather and search calls. Its single-proposal
navigation prefill went from 33.35 to 19.11 seconds. MXFP4 generated 47
and 154 tokens, with navigation prefill down to 17.99 seconds. Treat
these as individual requests. The helper could not persist its Vulkan
pipeline cache beside the downloads and some compilation overlapped
replay. The 23/25 score is from the full pre-optimization run. Only
the fixed requests were replayed after the optimization.
