# Mistral 5 Nano Preview in the ML helper

First measurements on Linux, 2026-12-22. The [catalog](../runtime/components/base/framework/ml/catalog.json)
pins both LM Studio NemoChonk Nano 95B A7B Preview MXFP4_MOE shards
(51.4 GiB together). Run the [native script](../runtime/components/base/framework/ml/nemochonk.js)
with the `nemochonk` dev profile or use `nemochonk-llama` against llama-server.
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
the primary device with the FP32 cache. The GDP recurrence and router
selection still run on the CPU.

On the [Built-in page](../docs/ai/Built-In-Models.md#the-built-in-page)
find `nemochonk-nano-95b-a7b-preview-mxfp4_moe` and set **Files location**
to the directory holding both shards to use an existing download. Select
`vulkan:0` for the helper and set **Second GPU** to `vulkan:1` on this
machine. It defaults to disabled. The second GPU takes only whole expert
pairs. A single active conversation can retain multiple copy-on-write
prefixes within the parked budget (2,048 MiB by default). See the
[model script API](../docs/dev/JS-ML.md#whole-models-in-rust).
This pass covers text, reasoning and tools. It skips the extra prediction
block and the separate vision projector.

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

## Where to spend the next round

1. Capture a common 512-token prompt and a 2,560-token one that exercises
   index selection. Record the route histograms and time CPU expert
   products, GPU expert products, GDP and transfers separately. Compare
   decode at the same cache depths.
2. Candle already groups CPU rows by expert on long prompts. The generic
   loop still decodes each packed row in each dot product. Try decoding
   it once for multiple activations, following the x86 K-quant path in
   `indexed_matmul_t`. Keep the AVX2 single-token kernel as the control.
3. Time the 32 GPU-to-host GDP transfers per chunk. Prototype a Vulkan
   recurrence with one decay, three ordered writes and a scaled read per
   head. Check full vs incremental outputs, branch isolation and the
   current CPU reference before moving the state.
4. Compare native and llama.cpp on the full Assist suite at the same
   seeds. Save the exact requests for a separate replay. Watch for
   repeated tool calls and track timeouts separately from wrong answers.
