# Muse Glimmer 1.5 30B validation

The native development profile is `glimmer`. The [llama.cpp profile](../docs/ai/Assist.md#models-on-a-llamacpp-server)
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
The native slots were 65,536 tokens each. llama.cpp 08c00f2 used the [unified cache command](../docs/ai/Assist.md#models-on-a-llamacpp-server).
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

Both profiles ran the same 25 Assist tasks three times each at low effort with seed 7, on the
same two GPUs. Use the [Assist commands](../docs/ai/Assist.md#native-glimmer-and-the-llamacpp-reference)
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

## Images and video

Both live tasks in `tools/test/agent/images.agent.js` passed at low effort with seed 7. Reading the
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

The leakage subset of dev-aide's Auto-approve evaluation used the native profile, seed 7 and the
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
