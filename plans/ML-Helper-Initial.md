# The ML helper and Candle for 0.1.0

Status 2026-12-25: approved, under way. The one list of what is in and out of 0.1.0 for the built-in engine
(`moqui-ml`, `moqui-ml-helper`) and our Candle fork. It gathers what [Qwen4-Local](Qwen4-Local.md),
[Qwen4-Metal](Qwen4-Metal.md), [Vulkan-Qwen4](Vulkan-Qwen4.md), [Glimmer-Validation](Glimmer-Validation.md),
[Vulkan-Glimmer](Vulkan-Glimmer.md), [NemoChonk](NemoChonk.md), [Candle-Vulkan](Candle-Vulkan.md),
[Candle-Upstream](Candle-Upstream.md), [ML-Helper-Validation](ML-Helper-Validation.md) and
[Image-Generation](Image-Generation.md) left open; they are archived when the work below is done.

## Decisions (the user, 2026-12-25)

- In: faster i-quant experts on the CPU, a draft count that follows acceptance, the local helper in a container.
- Larger Qwen4 files (UD-Q6_K_XL, Q8_0) are planned and deferred: the user tests them later on a machine with 48 GB
  of GPU memory.
- NemoChonk ships as a preview with the MXFP4 and Q3_K files. IQ1_M goes: it passed 1 of 25 Assist tasks.
- One bounded round of GPU speed work on two gaps, then the fork takes only correctness and memory fixes until 0.1.0.
- Assist's evaluation checks are corrected and screens described in the search results before the local models are
  measured again.

## In 0.1.0

| Work | State |
|---|---|
| A setting for how long a call may take, on every kind of helper | done: a 125,658-token prompt to Glimmer IQ3_XXS on a standalone Vulkan helper took 226 s (2026-12-25) |
| The CPU's repacked weights counted when a model is admitted | done |
| What the server holds of a helper's answers bounded | done |
| Free memory read on Android and Windows | done; compiled for both, and to be read once on Windows ([Testing-Needed](Testing-Needed.md)) |
| Qwen4 on one Vulkan card with four contexts or 32k: a context that does not fit refused, not out of memory | done: the plan counts every context's caches since; four contexts of 16k and two of 32k ran on the 5070 Ti alone with 10 GB of experts in RAM, and 16 of 256k are refused with the numbers (2026-12-25) |
| The tests recorded as failing on Vulkan fixed or explained | done: two pass now, one is of a CPU's time limit, and the logits differ by 0.0022 where NVIDIA's cooperative matrices multiply f32 at f16 |
| The kernel cache kept where the models' folder cannot be written | done |
| A video canceled from Assist | done |
| Candle: `half_matmul.rs` without slices of unwritten memory; conv2d's kernel widened once | done |
| Candle: Metal's conv2d in blocks (needs the Mac) | open; until then the docs say `vae_tile` 512 |
| NemoChonk without IQ1_M, labelled as a preview | done |
| The i-quants' expert kernels for a CPU prompt, x86 and arm64 | done, IQ1_M's too: Qwen4 IQ3_S's 512-token prompt on the CPU went from 60 to 150 tok/s, and one of 5,251 tokens on one Vulkan card, 5 layers' experts in RAM, from 9.0 to 2.4 s (2026-12-25). The arm64 form is compiled, not run ([Testing-Needed](Testing-Needed.md)) |
| The draft count that follows acceptance | done, on in UD-Q4_K_XL. Tokens a second on two Vulkan cards with no drafts, two always, and up to three as they pay: prose 102, 93, 110; code 103, 143, 144; a list 104, 162, 169; reasoning 103, 140, 141. GSQ-RCO IQ3_S keeps none by default: prose 104 to 101 on two cards, and 94 to 81 on one, where the block moves three layers' experts to RAM. Nano keeps none, as its block takes 1.6 to 1.9 GiB (2026-12-25) |
| One round each: Glimmer IQ3's 512-token prompt and Nano Q3_K's decode, on Vulkan | done (2026-12-25). Nano: the router's scores and the experts' input come to the host in one read, 40.5 to 41.4 tokens a second with the same logits (llama.cpp 42.3). Glimmer: no change, at 1,362 tokens a second. llama.cpp's 1,804 comes from products that add up in FP16, which reached 1,483 here and changed the logits; FP16 inputs shared by gate and up could give 0.5% at most, as converting them takes 16 us a layer. The kernels now take only fixes until 0.1.0 |
| The local helper in a container, from the Built-in page | done: on Docker, an administrator switched the chat models to a container and back twice on the page, and the server's own helper kept the embeddings (2026-12-25). `auto` takes the CPU over this machine's integrated GPU; with the GPU named, the image answered on it. NVIDIA and Podman are in [Testing-Needed](Testing-Needed.md) |
| Assist's checks corrected, screens described in search, new baselines, a chat model guide | open |
| The helper's images published to GitHub's registry, which the seed data names (a release step, the user's) | open |
| A last look at upstream Candle | open |

## After 0.1.0

- **Larger Qwen4 files**, on the 48 GB machine: [the plan](#larger-qwen4-files).
- NVFP4 (QV4 to QV6) and quantized checkpoints read straight from safetensors.
- NemoChonk: images, CUDA and Metal. Glimmer: video.
- Speed: drafting under a schema, pinned memory for parked conversations, smaller sparse-attention keys, CUDA graphs,
  grouped FP8 attention past 128k, a group norm kernel on Vulkan.
- Video from a first image, and pages for images and videos for people who are not administrators.
- A helper set up over SSH without a container, routing by group, placement of models across helpers by itself.
- [Upstream Candle's open work](Candle-Upstream.md), a watch list.

### Larger Qwen4 files

UD-Q6_K_XL (30.5 GB) and Q8_0 (38.2 GB), each with the Q8_0 n-gram table (21.8 GB), from the catalog's pinned
repository. Every type they use has kernels already.

1. Check Q8_0 experts on CUDA (the indexed product and MMQ) against the CPU, and add their layout to the CPU's
   expert-major kernel. UD-Q6_K_XL's experts are all Q6_K, which both have, so it goes first.
2. Measure the row cache of the n-gram table at 136 bytes a row (IQ4_NL's are 72). The Q5_1 table goes with
   UD-Q5_K_XL.
3. Add the catalog entries to Qwen4's group, so that the Set up page offers them by what fits.
4. On the 48 GB machine: `agrees_on_gpu` and `long_context_on_gpu`, a 512-token prompt and decode, and the Assist
   evaluation beside UD-Q4_K_XL's.
5. Keep an entry only where it does better than UD-Q4_K_XL on the evaluation.
