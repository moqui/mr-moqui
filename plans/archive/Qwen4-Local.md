# Qwen4-35B-A3B on the built-in engine

> Archived 2026-12-25: built. Of §7, QV2 and QV3 are built; QV1 (the larger files) and QV4 to QV6 are in
> [ML-Helper-Initial](../ML-Helper-Initial.md#larger-qwen4-files). The guide is [Built-In-Models](../../docs/ai/Built-In-Models.md).

2026-12-14: two 3 bit files run on a Mac's GPU: ISTA-DASLab's GSQ-RCO IQ3_S, in 5 GB less than UD-IQ4_NL, and
UD-Q3_K_XL, in 2 GB less (§7, "A 3 bit file").

2026-12-13: §7 plans more quantizations: 2 to 3 bits, UD-Q6_K_XL and Q8_0, and an NVFP4 spike before any NVFP4 work, with safetensors loading as its own objective.

Status 2026-12-11: the spike's S0 to S2 are done. On candle (at moqui's fork) the whole text model runs on the CPU
and on one 16 GB GPU with the rest of the experts on the CPU, and it agrees with llama.cpp. The user's decision that
day: commit to this path for the 30B class Assist model
([Future-Plans, Machine learning](../Future-Plans.md#machine-learning)). Next is S3 (§4), closing the speed gap to
llama.cpp, then the engine (§5).

## 1. The model

Qwen4-35B-A3B (`qwen4exp` in a GGUF; transformers' `qwen4_moe`) has 35B parameters in the body, about 3.3B of them
active per token. Beside the body is a table of 20.5B parameters, the n-gram "engram". Its parts:

- 40 layers. 30 use Gated DeltaNet linear attention and 10 use full attention, every fourth layer. The full attention
  is QSA: a block indexer picks at most 2048 cached tokens per query, so up to that context dense attention is exact.
- Hyper-connections: the residual is 4 streams of 2048, mixed before each block by a low-rank (256) gated residual,
  with no layer norms.
- Experts: 256 routed experts, 8 per token, plus one shared expert, each 512 wide.
- The per-layer n-gram embedding (PLE), before the second layer: 16 rows of 128 per token, hashed from the last two
  and three tokens into the engram, gated into each stream and passed through a dilated convolution.
- One MTP layer: drafting for greedy decoding (§4, S3), not yet in the engine.

The references are cloned in `../3p_other`:
- transformers' `qwen4_moe`;
- llama.cpp's `src/models/qwen4exp.cpp`, which the GGUF's layout follows;
- Basalt (MIT), which runs Qwen4 natively with expert tiering and an O_DIRECT engram;
- Strata (Apache-2.0), whose GLM-5.3 has the same parts.

## 2. Files and hardware

- The files are Unsloth's GGUFs. The UD-Q4_K_XL body (24.7 GB) uses K-quants and Q8_0, with the token embedding at
  IQ4_NL. The engram shard (11.5 GB, IQ4_NL) is the same file for every quantization.
- The reference box has an RTX 5070 Ti (16 GB, PCIe 5 x8), an RTX 5060 Ti (16 GB, in a gen3 x4 slot), 60 GB of RAM
  and a Ryzen 9 9900X.
- One card with the remaining experts on the CPU decodes within 5% of the model split across both cards (llama.cpp:
  110 against 115 tok/s on the IQ4_NL file).
- On the Q4_K_XL file, 18 layers' experts on the CPU is the least that fits in 16 GB.

## 3. The spike (S0 to S2)

- **S0, candle.** candle is at moqui's fork, its `main`: upstream's `main` with ours merged; it was branch
  `moqui/0.11.1` until 2026-12-12 ([Build-Test, Forks](../../docs/Build-Test.md#forks)):
  - the IQ4_NL and IQ4_XS quantizations;
  - Q8_0 weights kept off the x86 repack path, which quantized their activations at Q8_K: the hyper-connection
    projections came out 1-3% off ggml's;
  - a CPU path for `indexed_moe_forward`.
- **S1, the model on the CPU** (`crates/moqui-ml/src/ops/qwen4`):
  - one block per part, each checked by unit tests against scalar references, and the n-gram hash against rows
    computed by transformers' algorithm;
  - the opt-in `tests/qwen4.rs` feeds llama.cpp's CPU greedy tokens on two prompts and finds each one our first
    choice;
  - the top 5 log probabilities are within 0.18 (llama.cpp's own CPU and GPU runs differ by up to 0.11);
  - `forward_traced` and `trace_against_llama_cpp` diff the layers against a `llama-eval-callback` dump.
- **S2, one GPU.** `Placement` puts the dense weights, the state and the experts of the later layers on the GPU, and
  the first layers' experts on the CPU. Experts are stacked on both devices and run by `indexed_moe_forward`.
  - Layers with GPU experts route on the GPU. Layers with CPU experts copy their input to the host once, while the
    shared expert runs on the GPU.
  - Measured on the 5070 Ti with 18 CPU layers and `RAYON_NUM_THREADS=6`, against llama.cpp on the same file and
    split:

    | | Ours | llama.cpp |
    |---|---:|---:|
    | Decode | 42 tok/s | 92 tok/s |
    | Prefill, 512 tokens | 182 tok/s | 1,329 tok/s |

  - Spinning rayon workers starve the thread that launches the kernels, so fewer threads are faster.
  - A token's time, synchronized at each block:

    | Span | ms/token |
    |---|---:|
    | CPU experts | 10.2 |
    | Gated DeltaNet | 5.9 |
    | GPU experts | 4.0 |
    | Hyper-connection mixes | 1.9 |
    | Attention | 1.5 |

  - The GPU's own kernels take about 10 ms per token; the rest is per-kernel launch and host overhead.

## 4. S3: closing the gap

In order of expected gain. Each step is measured with `decode_on_cuda` (`MOQUI_QWEN4_PROFILE`, `MOQUI_QWEN4_PREFILL`; a
prompt on the CPU alone with `prefill_on_cpu`),
and is kept only if `agrees_with_llama_cpp` and `agrees_on_cuda` still pass.

1. **A fused Gated DeltaNet kernel. Done 2026-12-11.** `candle_nn::gated_delta_net`, in the fork, is one launch per
   layer, however many tokens. It does the L2 norms, beta and the decay, the delta rule and the gated output norm; the
   convolution stays as the engine's operations, because two value heads share a key head's channels.
   - On the 5070 Ti it cut the linear attention from 5.9 to 2.7 ms per decoded token, and from about 1.5 s to 60 ms
     for a 512-token prompt. Decode went from 42 to 45 tok/s.
   - Prefill went only from 182 to 216 tok/s: 2.0 of a 512-token prompt's 2.4 s is the CPU experts, which run each
     (token, expert) pair against the expert's rows. That makes step 4's prefill part streaming those experts'
     weights to the GPU for a large batch, as llama.cpp does (about 9 GB over PCIe 5 x8 in about 0.4 s).
   - The decode is sensitive to rounding. The same tokens fed whole or one at a time move the logits by up to 1.7,
     starting from a 0.001 difference in a router between 9-row and 1-row matmuls that the hyper-connection gates
     grow, so near ties go either way. `agrees` therefore asks for llama.cpp's token within 0.15 of our best on 80% of
     the steps, and within 1.0 on every step but its known ties.
2. **Fused hyper-connection kernels. Done 2026-12-11.** `candle_nn::hyper_connection` in the fork has `hc_norm` (the
   per-stream norm, also used by PLE), `hc_mix` (the gate's sigmoid and the mean over the streams) and `hc_combine`
   (the write-back). The two quantized projections stay on candle's matmul kernels.
   - The mixes and write-backs went from about 2.6 to 1.6 ms per decoded token, and decode reached 50 to 55 tok/s.
   - The CPU experts (10 ms of a token's 21) are now half of the decode.
   - The CPU check's first-step top-5 difference has crept from 0.18 to 0.29 over steps 1 and 2 (its bound is 0.3)
     as summation orders change.
3. **CUDA graphs, measured 2026-12-11 and deferred.** After steps 1 and 2 a decoded token (19 layers' experts on the
   CPU, 17 ms) is about 2,400 kernels:
   - the GPU's kernels take 6.9 ms, of which the dense Q8_0 projections are 3.0 ms (412 matvecs reading about
     1.85 GB, about 68% of the card's bandwidth);
   - the CPU experts take 8.7 ms, with the GPU idle meanwhile;
   - launch gaps are about 1.6 ms, the most graphs could recover. Getting it needs fixed-shape attention (a fixed
     cache with a mask), the positions and rotary angles on the device, and stable addresses for inputs and outputs.

   Done after that, 2026-12-11: `candle_nn::fused` in the fork. Its ops are `causal_conv1d` (DeltaNet's and PLE's
   convolutions), `topk_softmax` (routing), `silu_mul`, `silu_scaled_prefix` (the mixes' low rank; the inject weights'
   1/hc moved into `hc_combine`), `weighted_sum` (the experts' outputs) and `add_gated` (the shared expert's gate and
   add).
   - Decode is now 62.7 tok/s: the DeltaNet layers went 2.7 → 2.0 ms per token and the GPU experts 3.2 → 2.5 ms.
   - The attention layers came next, the same day: `qk_norm_rope`, `kv_write` (into a cache preallocated for the
     context) and `attention_gated` (an online softmax over the cache with the gate). That is about 11 launches a
     layer where there were about 30.
     - The attention layers went 1.6 → 0.8 ms per token. Decode is about 67 tok/s with 19 or 20 CPU layers, and
       a 512-token prefill is 483 tok/s with 20.
     - With the cache allocated up front, a 512-token prompt no longer fits beside 19 CPU layers. The planner, which
       counts the cache, picks 20.
   - The CPU check's first-step bound is now 0.8, set from our own noise. The same prompt fed whole or a token at a
     time moves those log probabilities by up to 0.67 on the CPU: a near tie between a router's 8th and 9th experts
     goes either way, and the layers after grow it. The fused attention's layer-by-layer differences from llama.cpp
     are the size they were.

   For this split the floors are about 3 ms for the GPU and 4.8 ms for the CPU experts (285 MB at about 60 GB/s), so
   the ceiling is about 125 tok/s, against llama.cpp's 92 and our 58. The levers, larger than graphs:
   - an AVX-512 VNNI kernel for the CPU experts (bigger work chunks for rayon made no difference: the pass is bound by
     memory);
   - fewer, larger GPU kernels for what remains (the convolution before the delta rule, attention's rotary and gate,
     the routing);
   - the second GPU for the experts the CPU holds now.
4. **Faster CPU experts.**
   - *Prompts, done 2026-12-11.* A call of 32 tokens or more runs every layer's experts through candle-nn's grouped
     `moe_gemm_gguf`: each expert's rows read once for all the tokens that chose it, on f16 tensor cores. Layers whose
     experts the CPU holds copy their three tensors (about 0.5 GB) to the GPU for the call, as llama.cpp does; each
     layer keeps a router on the GPU and one on the CPU.
     - 512-token prefill went from 216 to 514 tok/s, against llama.cpp's 1,329.
     - What is left: the copies run at about 26 GB/s (PCIe 5 x8's practical limit), so 19 layers cost about 0.36 s a
       prompt. llama.cpp overlaps them with compute on a second stream; candle has one stream per device.
     - candle's WMMA grouped kernel reaches only about 3.4 TFLOPS: 2.5 ms for a Q4_K projection of 512 tokens.
       llama.cpp's `mul_mat_id` on mmq is the one to port.
   - *Decode, done 2026-12-11.* The experts' matmuls read at about 44 GB/s from memory (an earlier probe's 84 GB/s was
     the CPU's L3 holding the same experts); around them small candle CPU ops took about 0.13 ms a layer.
     - The fork's `QTensor::moe_swiglu_cpu` runs gate, up, SwiGLU, down and the weighted sum over plain buffers, and
       the host's router is a `Linear` on the engine's few-rows path.
     - The CPU experts went from 10.1 to 8.7 ms per decoded token, and decode reached 58 tok/s.
     - An AVX-512 VNNI kernel for the indexed matmul is what is left there.
   - `RAYON_NUM_THREADS` 6 or 12 is faster than 24 when a GPU is in use.
   - *AVX-512, measured 2026-12-11.*
     - The AVX2 dot products of the K-quants already reach the memory's speed with six threads (65-70 GB/s, against
       67 GB/s for a plain read), and Q8_0's does at six threads too. So VNNI kernels would not speed up a
       memory-bound matvec.
     - Qwen4's fused CPU expert pass runs at 0.28 ms a layer (54 GB/s) alone. Its span in decode, 0.44 ms, is the
       rest: the host's routing, the copies and the wait on the GPU.
     - What AVX-512 did pay for was Q8_0. Taking Q8_0 off the repack path had cost every Q8_0 model's batched CPU
       work: Qwen3-1.7B-Q8_0's prompt fell from 523 to 66 tok/s, and an ASR model's real-time factor went from 0.10
       to as much as 1.6.
     - The fork's repack path now quantizes Q8_0's activations at Q8_0 (a scale per 32, as ggml) for a new 512-bit
       kernel. The Qwen3 Q8_0 prompts run at 381, 174 and 133 tok/s (1.7B, 4B, 8B; the imprecise kernel's were 523,
       204 and 145), and the ASR real-time factor is 0.11 to 0.13.
     - Qwen4 on the CPU uses it for its Q8_0 projections, and its first-step check came in at 0.23.
     - Left: the repack path keeps its tiles beside the blocks (8B Q8_0 at 31 GB resident; Future-Plans).
   - *CPU prompts, measured 2026-12-11.* A 512-token prompt on the CPU alone went from 24 tok/s to 206-216. llama.cpp's
     best here is 166, at 12 threads; at 24 it falls to 25. Where the time had gone, and what changed:
     - The fork's CPU paths of the fused ops ran one row at a time: the delta rule took 14 of the 21.6 s, attention
       2.5. They now run a prompt's rows on the pool. The delta rule goes in blocks of 32 value columns of a head, its
       state in L1, with an AVX2 copy chosen at run time (mr-moqui builds generic x86-64): 4.5 ms a layer at 512
       tokens.
     - The hyper-connection projection is 260 rows, not a multiple of 16, so it missed the repack path: 20 ms a mix.
       The fork's 512-bit kernels now take a partial last tile: 2.1 ms.
     - The experts (`moe_x86` in the fork) go expert by expert from 4 tokens. Each row is unpacked once into a layout
       shared with the activations, four `vpdpbusd` a superblock, and swept a few tokens at a time so the activations
       stay in L1. Gate and up run in the same tasks and write the SwiGLU. The down projection's tasks each take a
       slice of the output's rows for every expert and add into the output, so no (token, choice) buffer is written,
       page-faulted and summed. 40 ms a layer to 15.5.
     - The rest of a 2.5 s prompt: the delta-rule layers 0.73 s (projections, convolution, rule), the MoE layers' other
       work 0.5 s (the f32 router, the shared expert), the hyper-connection mixes 0.5 s and attention 0.22 s.
   - *GPU prompts with experts on the CPU.* Running the CPU-held experts' prompt tokens on the CPU, where the fork has
     the kernel (`QTensor::moe_swiglu_cpu_prompt_kernel`), beats copying them up for the grouped GEMM. With 20 layers
     on the CPU, a 512-token prompt went from 482 tok/s to 655-665, and the default placement from 462 to 590.
     - A prompt wants all 24 threads, but a decode step's CPU experts lose with them: 43 tok/s against 67 on 6.
     - So a decode step beside a GPU runs on a pool of its own. `PlacementConfig::cpu_decode_threads` sets its size,
       by default a quarter of the logical CPUs. Prompts use the global pool. Decode is 65-69 tok/s.
     - Left: the plan still reserves room to copy a CPU layer up for a prompt (0.5 GB), which the CPU kernel makes
       unneeded where it applies. That room would hold one more layer's experts on the GPU.
   - *CPU, second round, measured 2026-12-11.* At the engine's thread count (the physical cores, 12 here; tests
     without `RAYON_NUM_THREADS` run rayon on all 24 but candle's barrier pool on 12), a 512-token prompt on the CPU
     alone runs at 235-251 tok/s and decode at 13.8-15.4 tok/s, against llama.cpp's 166 and 16.7 here. Beside the
     GPU, with 20 layers' experts on the CPU, a prompt runs at 750 tok/s at 12 threads (486 copying them up), and
     decode at 71-73.
     - Activations were quantized value by value through `roundf`, a library call in the generic x86-64 build. The
       fork's AVX2 quantizers give the same bytes. The 8192-wide hyper-connection projection went from 2.3 ms to 1.4,
       and every CPU model's prompt and decode gained: Qwen3-4B-Q4_K_M went from 204 to 229 tok/s for a prompt and
       15.7 to 17.2 decoding.
     - The experts: rows unpack straight to the lane layout, and the down projection no longer divides by `topk` for
       every product. 16.6 ms a layer to 14.1, near the memory's bound (the weights at about 40 GB/s).
     - Attention takes a key-value head's group of query heads as a task. The convolution runs tap by tap. The delta
       rule runs one token on the calling thread, each head in place.
     - Decode needs few threads. A pool of 24 threads across SMT siblings, in rayon's pool or candle's barrier pool,
       made a CPU decode step take 96-265 ms. Decode on the CPU alone now uses the decode pool as well (6 threads):
       64-65 ms a token against 68 on the 12 cores.
     - Tried and dropped: 8 rows a tile pass in the 512-bit repack kernels (no change on one thread), larger decode
       tasks, and glibc's trim thresholds.
     - Left for decode: about 2.8 GB of weights a token, read at about 42 GB/s. llama.cpp manages about 47; the gap is
       the serial stretches between parallel ops.
   - *The copy room and decode, 2026-12-11.*
     - The plan reserved room to copy a CPU layer up for a prompt. Removing it where the CPU kernel applies
       (`ModelSizes::cpu_prompts`) made the default placement run out of memory. The room had been covering a leak:
       the convolution and delta-rule states were views of their op's whole output buffer, so each delta-rule layer
       held a prompt's outputs (1.26 GiB after a 512-token prompt, 2.4 MiB a token). The fork now gives a state its
       own buffer.
     - A prompt now leaves 0.20 GiB behind: the kernels' modules and the libraries' workspaces, which the plan counts
       as `RUNTIME`. The default placement keeps 19 layers' experts on the CPU instead of 20, with 1.4 GB spare at the
       prompt's peak. The test now shows the device memory the weights, state and prompt take.
     - CPU decode went from 64-68 ms a token to 61, level with llama.cpp's 60:
       - the router logits for a decode step run on the pool (the f32 product of one row ran on one thread);
       - the delta rule runs a head a task;
       - the convolution's one-token path and its state rows lost a value-by-value closure;
       - expert tasks are sized by bytes.
     - Against the ~44 ms the weights take to read, what remains is spread across every op: about 5 ms in the
       delta-rule layers, 6 in the MoE layers, 1.6 in the mixes. Closing it would take overlapping one op's weight
       stream with the next one's start.
     - Beside the GPU, layers whose experts are on the CPU route on the GPU and bring the input and its routes to the
       host in one copy. Decode is 73-75 tok/s after warm-up (72 before).
   - *Overlapping the weight stream in CPU decode, 2026-12-11.* A decode step (61 ms) spent 38.6 ms in the projections
     and the head (about 90% of the memory's speed for their 2.26 GB), 12.5 ms in the routed experts (about 74%), and
     10.6 ms in everything between, when the memory idles.
     - Tried and dropped: a thread of its own that read the step's static weights (the packed tiles where candle had
       made them) a window ahead of the phase the model was in. No window helped (24 MB: 15.5 against 16.3 tok/s;
       2 MB: 16.1). On one CCD alone it cost 10%.
       - The products already keep the memory busy, and the gaps average about 25 us.
       - What one thread pulls in lands in one core's L2 and its own CCD's L3 (Zen's L3 is a victim cache, 32 MB a
         CCD), while the products' threads spread over 12 cores and both CCDs.
       - One CCD alone decodes at 15.1 tok/s, against 15.6-16.4 on both.
     - Kept: the step's own threads stream through the gaps.
       - The shared expert runs beside the routing and the routed experts (on candle's pool beside rayon's), about 1%.
       - A decode step's delta rule updates its state in place (`gated_delta_net_in_place` in the fork). The new 2 MB
         buffer each step, faulted in, zeroed and copied into, cost more than the arithmetic. 61 ms to 59 (16.8-16.9
         tok/s, against llama.cpp's 16.7).
   - *The GPU path, single GPU, 2026-12-11.* Review of the levers left on one GPU with this file:
     - the dense matrix-vector kernels (Q8_0, 7.7 us a call, many of them small enough to be bound by latency):
       about 0.7-1 ms of a 13.3 ms token;
     - CUDA graphs: at most the 1.6 ms of launch gaps, in segments between the CPU experts' round trips, needing
       fixed-shape attention, stable buffers and positions on the device;
     - fewer, larger kernels: the same gaps, piece by piece;
     - the grouped expert GEMM for prompts: 344 of a 512-token prompt's 757 ms. candle-nn's f16 `moe_gemm_gguf` ran
       at 1.6-2.9 TFLOPS, about 16 ms a layer, no faster than the CPU's kernel. Done first.
     - The fork's MMQ port (llama.cpp's int8 tensor-core GEMM) already had llama.cpp's expert path in its kernel; its
       launchers passed no experts. `QTensor::moe_mmq_forward` adds launchers that pass them, quantizes the input rows
       gathered in expert order, and builds the index arrays from the routing on the host. The GPU experts of a
       512-token prompt went from 344 ms to 47, and a prompt from about 710 tok/s to 1,380 (llama.cpp: 1,329). The
       default placement's first, cold prompt runs at 1,150-1,200.
     - The prompt is now the CPU-held experts' (254 of 380 ms). Copying them up (about 21 ms a layer over PCIe) would
       still lose to the CPU's 13.4.
     - Found on the way, in candle's CUDA `indexed_moe_forward`:
       - it read its input from the storage's start, so a view at an offset gave another token's results (fixed in
         the fork);
       - it is wrong for Q8_0 experts (against the CPU). Left as it is: this model's experts are K-quants.
   - *CUDA graphs, checked again 2026-12-11.* Decode with 19 CPU layers, from an nsys timeline:
     - A token is about 1,750 kernels, 6.9 ms of kernel time. The Q8_0 matvecs are 3.1 ms of it (408 calls, about two
       thirds of the card's bandwidth). Top-k routing takes 11 us a call, and the quantizing of each matvec's input
       0.37 ms.
     - The host spends about 2.1 us a launch and about 1.1 us an allocation and free: some 5 ms a token, mostly
       hidden behind the GPU.
     - On the GPU's timeline, as a share of the token:
       - busy 43%;
       - gaps under 50 us 19% (2.5 ms under the profiler, about 1.5-2.5 ms without), which is the most graphs could
         recover;
       - longer gaps 39%, the waits on the CPU experts.
     - What candle has: a cache for the small host uploads its ops make (shapes, strides), so they can be replayed,
       and a refusal of host copies during a capture. The capture itself would be cudarc's stream capture.
     - What graphs would need from the model:
       - segments between the CPU experts' round trips, about 21 a token;
       - the engram's rows and the token uploaded before a segment;
       - the attention's length, the rotary positions and kv_write's position read from the device instead of
         being kernel arguments;
       - the delta rule's and the convolution's states updated in place on the GPU;
       - each segment's inputs copied into the buffers it was captured with, and its outputs read from the tensors
         kept alive from the capture.
     - In effect, a second decode path with persistent buffers. Deferred again behind the kernel work, which shrinks
       the same gaps (fewer kernels) without it:
       - the Q8_0 matvec's efficiency, and its input's quantizing fused into it;
       - top-k routing;
       - folding the small ops.
   - *The Q8_0 matvec, 2026-12-11.* MMVQ (llama.cpp's kernel, quantizing the input first) is about 89% of the
     bandwidth on the large projections (`qkvz` at 33.5 us). It falls short on short rows, with one block of threads
     a row: the hyper-connection's 8192 by 256 projection took 8.1 us, its floor 2.5.
     - A kernel of our own (the fork's `gemv`) reads the f32 input without the quantizing pass and puts several rows
       in a block of threads.
     - On long rows it lost to MMVQ. Its per-thread 2-byte loads, a Q8_0 block being 34 bytes, took `qkvz` to
       39.6 us, and staging a block's rows in shared memory with 16-byte loads to 49.9.
     - So it takes only rows of up to 256 values: the 8192 by 256 projection runs in 5.1 us, without its quantize
       kernel. A decode step's kernels went from 6.86 ms to 6.56, 1,749 kernels to 1,668. Decode is about 73-75 tok/s,
       within its noise.
     - What is left in the matvecs is small: MMVQ's smaller shapes (512 and 260 rows, 2.4 and 4.3 us), and an input
       quantized once for the projections that share it (q, k and v; qkvz and ba; the shared expert's gate and up).
   - *Top-k routing, 2026-12-11.* The CUDA kernel read a row's 256 logits again for each of its 8 choices, and kept
     the choices in arrays that spilled to local memory; its ids then went through a cast and two copies, and were cast
     back. The fork's `topk_softmax_reg_f32` keeps a lane's logits in registers and writes the ids and weights in one
     buffer. 10.8 us a call to 2.8, 40 fewer kernels a step, a step's kernels 6.56 ms to 6.18. Decode 73-75 tok/s to
     77-78 (llama.cpp's with 18 CPU layers: 92).
   - *Two GPUs, 2026-12-11.* `PlacementConfig::second_device` (`cuda:1`, the 5060 Ti in its x4 gen3 slot) holds the
     first layers whole (their weights, experts, cache and state); the 5070 Ti holds the rest and the head.
     - `Plan::split` puts as many layers on the main device as fit, from the last down, since fewer on the slower card
       is faster both ways (16 layers there: 2,450 / 106; 20: 2,340 / 101.5). It sizes each layer's cache and state
       with it, and errors when the two cards do not hold the model together. With the default 8,192 context it puts
       17 layers on the 5060 Ti.
     - The residual crosses once a forward pass, at the boundary (through the host, see below).
     - 17 layers there: a 512-token prompt 2,415-2,437 tok/s warm (1,890 cold), decode 106 tok/s warm (97.5 on the
       first tokens). llama.cpp splits this file across the two cards (`-ngl 99`) at 3,361 and 112.7.
     - Tried first and dropped: the second GPU holding only the experts the first has no room for, with the input and
       routes copied over and back each such layer. Prompt 2,160, decode 105-107. The split replaced it.
     - The prompt gap is not the copies: the two cards run one after the other, 6.1 ms a layer on the 5060 Ti and 4.1
       on the 5070 Ti, against llama.cpp's 3.4 and 2.0. On the 5070 Ti per call, from nsys:
       - the delta-rule kernel: 0.53 ms against llama.cpp's `gdn_single` 0.14 (about 17 of our 90 ms); done below;
       - prompt attention: 0.6 ms against its flash attention's 0.08;
       - MMQ: 23.5 calls a layer against 12, 2.1 ms a layer against 1.3.
       These are the single-GPU prompt items.
     - *The delta-rule kernel, 2026-12-11.* It ran a block per value head (32 blocks) with three block-wide sums a
       token: 847 us for 512 tokens alone on the 5070 Ti.
       - Each state column evolves on its own, so it now runs a block per 32 columns (128 blocks), 8 threads a column
         holding 16 rows each, with q and k read four at a time from padded shared memory.
       - The tokens are staged 16 at a time in two buffers in turn, the next chunk's loads in flight while the
         current one runs. The output norm and gate run after, in a small kernel: 181 + 9 us. Tried on the way: 4
         threads a column 238, 16 threads 303, unbuffered staging 206.
       - A decode step keeps the one-launch kernel (4.3 us against 3.7 + 1.9); with the new pair, decode lost 1%.
       - A 512-token prompt: split 2,430 to 2,705-2,750 tok/s, one GPU 1,380 to 1,450-1,545; decode unchanged.
       - Still 1.3x llama.cpp's MMA version. The rest is about 4 FP32 ops a state element a token; the chunked
         tensor-core form would remove most of them.
     - *Prompt attention and the experts' MMQ tile, 2026-12-11.*
       - Attention ran a block per (token, head), each reading every key it sees: about 4 GB from L2 for a 512-token
         prompt, 600 us. Prompts of 16 tokens or more now run it as flash attention on the tensor cores: 64 query rows
         a block (8 tokens of a key/value head's 8 query heads), f16 products with f32 sums, the keys and transposed
         values copied to f16 once and staged by cp.async in two buffers. 82 + 7 us (llama.cpp, with its f16 cache:
         80); 170 us before fixing bank conflicts and block order, 100 before the f16 pre-pass.
       - The experts' MMQ took the column tile that gives the busiest expert fewest tiles (112-128 columns where the
         mean expert has 16 rows). It is now capped at four times the mean: 64 here. 16 and 32 were slower in our
         MMQ's version, where each tile loads its weights.
       - A 512-token prompt over two GPUs 2,720 to 3,075-3,080 tok/s; on one GPU about 1,500 (unchanged within the
         noise). Decode unchanged.
     - *Where the prompt's gap is now (nsys, 512 tokens over two GPUs, against llama.cpp's same split).*
       - The experts' MMQ: about 27 ms of ours against llama.cpp's. Its MMQ is a later version, which runs only the
         (expert, column range) tiles that exist, with 16-column tiles, and fuses the gate and up products into one
         call (2 expert calls a layer to our 3). Ours spends 2.2 ms a layer on the 5070 Ti against its 1.4, and 2.9
         against 2.4 on the 5060 Ti. Done below.
       - The residual crossing between the GPUs, through the host: about 6 ms of copies a 512-token prompt (16 MB,
         mostly the 5060 Ti's x4 gen3 link to the host). Now in f16, see below.
       - The delta rule: 190 against 140 us a call on the 5070 Ti, 390 against 260 on the 5060 Ti, about 3 ms a prompt
         (2%). llama.cpp's chunked tensor-core form (`gdn_single`, bf16 with a high and residual split of the state
         to keep it accurate) would recover at most that. Looked into and left for after the MMQ.
     - *The experts' MMQ scheduled by tiles, 2026-12-11.* Rather than port llama.cpp's later MMQ whole (about 6,000
       lines with ggml's common headers), its scheduling of mul_mat_id went into ours.
       - `moe_fwd` lists the column tiles that hold rows, each expert's together, on the host, where the experts'
         bounds already are.
       - `mul_mat_q_moe` runs a block per (listed tile, row tile) through the same per-tile code, with no stream-k
         and no fixup.
       - The tile width is twice the mean rows an expert: 32 here. 16 gave 3,500 and 48-64 3,600-3,620.
       - Our expert products now take 210-320 us a call on the 5070 Ti, 2.07 ms a layer all told against llama.cpp's
         1.96. Fusing gate and up would gain little now: its fused call takes 487 us against our two of 248.
       - A 512-token prompt over two GPUs 3,080 to 3,650-3,660 tok/s, past llama.cpp's 3,361. On one GPU 1,460-1,720
         (from about 1,500; that run's CPU experts make it noisy). Decode unchanged.
       - What is left on the 5060 Ti side is mostly its own speed: about 4.3 ms a layer against llama.cpp's 3.4 there.
     - *The residual crosses in f16, 2026-12-11.* At the boundary its values stay small: |x| at most 19, in the first
       token, and about 1.3 in decode. f16 has the range, and a finer step than bf16.
       - Half the copy: a 512-token prompt over two GPUs 3,650 to 3,700-3,715 tok/s; decode unchanged.
       - The log-probabilities move 0.02-0.07, within what the other GPU kernels already differ from llama.cpp (its
         K/V cache is f16 too).
     - Found on the way, in candle: moving a tensor between the two GPUs used a peer copy, which these cards (no peer
       access) have the driver stage through the host. At a few megabytes it was not ordered on the destination's
       stream, so a kernel there read the previous layer's buffer. The fork now moves tensors between GPUs through the
       host; a test reproduces the failure without the fix.
   - *MTP drafting, 2026-12-11 (steps 1-4 of its plan).*
     - **The block.** `Placement::mtp` / `PlacementConfig::mtp` load it (`blk.40`) on the main device, and the plan
       counts it with its cache (about 0.6 GB). `Qwen4::mtp_forward` reads pairs: the main model's residual at `q - 1`
       (zeros before the first token) and the token at `q`, at the main model's positions. Its residual chains
       further drafts.
     - **The check.** `Qwen4::forward_checked` gives every token's residual and logits, recording a checkpoint;
       `Qwen4::rollback` steps the state back to after any of its tokens. The pieces:
       - the n-gram history: replayed;
       - the PLE and convolution rows: the rows before plus the call's;
       - the delta rule: run a token at a time in a check, each token's state kept, about 0.4 ms for four tokens;
       - attention: its length.
       `rollback_on_cuda`: the next token's logits are the same to the bit whatever was thrown away.
     - **Greedy drafting.** `Qwen4::generate_mtp`: the block drafts, the main model checks, the kept drafts and its
       choice follow, both states step back. The block's cache drops its chained rows; the confirmed pairs go
       through it at the next step.
     - **Results** (`mtp_on_cuda`, 128 tokens, two prompts):

       | | plain | 1 draft | 2 drafts | 3 drafts |
       |---|---|---|---|---|
       | two GPUs | 97-100 tok/s | 141-143 (84-86% accepted) | 147-160 (76-78%) | 153-159 (64-72%) |
       | one GPU, 20 CPU layers | 70-71 | 93-99 (88-97%) | 99-107 (82-90%) | 89-96 (70-73%) |

       llama.cpp with its MTP over two GPUs: 129-148 at one draft, 127-175 at two.
     - The drafted runs give the plain run's tokens up to a near-tie: they part where its top two were 0.01-0.21
       apart, since the check's batched kernels round otherwise than a single token's (by about 0.3 on the top logit).
     - Found on the way, in candle: `CudaDevice::new` used the per-thread default stream, so work queued from two
       threads had no order between them. Decode steps on the CPU experts' thread pool read each other's tensors half
       written once a step's outputs stayed on the GPU. The fork gives a device a stream of its own, with cudarc's
       event tracking off (on, it cost 8% of decode).
5. **S4: long context, settings and several contexts (the user, 2026-12-11).** For Assist: at least 128k tokens of
   context on the two cards with MTP, preferably 256k.
   - *Memory.* About 5.7 GB of the two cards is left past the weights (22.75 GB with MTP) and the working areas. A
     token of context is about 45 KB at f32 in the 11 attention layers' caches (MTP's too), 22.5 KB at f16, 11.3 KB at
     fp8. QSA's indexer cache adds about 5.6 KB at f16 (two rows of 128 a layer). So f32 holds about 100k, f16 about
     200k, fp8 with an f16 indexer cache 256k with about 1.3 GB to spare. llama.cpp's even layer split loads 128k with
     MTP and fails at 256k, even with a q8_0 cache.
   - *QSA* (the model's sparse attention: per query its indexer picks 2048 of the cached positions, scored in blocks
     of 4) is needed past 2048 tokens: for what the model was trained to do, and for speed. Dense, a 128k prompt's
     attention would take about a minute and each decode step would read the whole cache. With it, dense attention is
     needed only for a context's first 2048 positions.
   - *Decode's attention* runs a block per head over every position: 68 us for one token over 2048 positions, bound
     by latency (16 blocks). QSA's decode kernel splits the positions over blocks (as flash decoding does).
   - Steps:
     1. *The f16 cache, done (2026-12-11).* Our candle fork's `kv_write` and `attention_gated` read and write an f16
        cache on CUDA; the prompt kernel reads it in place. `PlacementConfig::kv_cache` (`KvCache`: `auto`, `f32`,
        `f16`; `auto` is f16 on a GPU, f32 on the CPU), and the plan sizes the cache by it. Same speed; the
        log-probabilities within 0.03 of f32's.
     2. *An fp8 (e4m3) cache, done (2026-12-11).* Over a 512-token prompt the cached keys reach 16.5 and the values 87
        (the 99.9th percentile 5.7 and 4.7, the medians 0.3 to 1.1): within e4m3's 448 with no scale. The fork's
        `kv_write` saturates to it, the per-token kernel reads it, and the prompt kernel takes its first positions
        copied to f16. `kv_cache` `fp8`. Agreement passes (log-probabilities within about 0.13 of llama.cpp's). Decode
        104.7 tok/s against 106.4 at f16. MTP drafts 95% and 84% accepted at one and two (152 and 167 tok/s). A
        drafted run parts from the plain one at margins up to 0.63, where f16's were 0.21: a key or value the batched
        and single kernels differ in can round a whole step apart. On the way: the fork's CUDA casts to and from e4m3
        named the wrong kernels.
     3. *QSA.* First version done (2026-12-11), right and slow; the fast one next.
        - `qsa::Indexer` beside each attention layer, the MTP block's too. Raw keys come from `k_proj`. A block of 4's
          key is their mean, normalized and rotated to its first position, kept in a buffer of the context's blocks
          (f32, 1.4 KB a token over the 11 layers; the plan counts it). The incomplete block's raw keys are the only
          other state, so a step back keeps those rows (as the convolutions do) and cuts the blocks by length.
        - Queries: 4 heads, normalized and rotated. A block's score is the sum of the heads' `relu(q . k) / sqrt(128)`.
          The best 512 of the blocks a token sees, and its own incomplete block, are what it attends to: our fork's
          `attention_gated_selected` (the per-token kernel reading a list of positions).
        - The blocks are scored on the GPU and picked on the host, which is the slow part: a 12,000-token prompt 2,070
          tok/s, against 3,430 dense and llama.cpp's 4,830. Decode at short context 103.7 tok/s against 105.5 without
          it (the indexer's few small operations a layer).
        - `long_context_on_cuda` (llama.cpp's 32 greedy tokens after 3,000 and 12,000 tokens of this plan, fed in):
          at 3,000 the log probabilities within 0.030 of llama.cpp's on average with QSA and 0.033 dense. At 12,000,
          where QSA keeps a sixth of the positions, 0.111 against 0.172 dense, our top token llama.cpp's 29 and 27
          times of 32. The rest is likely ties among blocks scored a little differently (ours f32).
        - *On the GPU (2026-12-11, the fork's `qsa_*`).*
          - The choice: `qsa_select`, a radix select a token (four passes of 8 bits).
          - A prompt: `qsa_group` gathers each group of 8 tokens' picked blocks (their union, with a byte mask a
            block of the tokens that picked it), and `attention_gated_mma_sel` runs the group's 64 query rows over them
            on the tensor cores, from an f16, f32 or e4m3 cache.
          - Decode: the per-token kernel splits a token's positions over blocks and `attention_combine` merges them
            (one token over 2048 positions 68 to 16 us; dense decode gains as much).
          - The indexer fused: `qsa_pool`, `qsa_query` and `qsa_scores` (a few tokens), about 8 launches a layer in
            place of 35.
          - A 12,000-token prompt 2,070 to 3,320-3,350 tok/s (f16; fp8 3,170), against dense's 3,430 and llama.cpp's
            4,830. The 32 decode steps after it 85.6 tok/s (the test reads each step's whole log softmax on the host).
            QSA's own decode work at 12k is about 0.6 ms a step: the selected attention 313 us (scattered rows), the
            scores 144 us, the choice 102 us.
          - Still to come: the block keys at f16 or fp8, the scores of a long context's prompt fused (cuBLAS now).
        - *A 256k run (2026-12-11, `needle_on_cuda`).* A sentence with a code word at about token 1,500, then this
          repository's docs and plans to 256,464 tokens, then the question. With an fp8 cache over the two cards (21
          layers on the 5060 Ti, as the plan puts them): the prompt in 126 s (2,033 tok/s), decode 75 tok/s after it,
          1.6 and 2.6 GiB still free. Greedy decoding answers the code word exactly. Decode's QSA work at 256k was 2 ms a
          step (the scores 1.37, uncoalesced; the choice 0.58); a warp a block key and three radix passes took decode
          to 81 tok/s and the prompt to 2,085. The prompt's file is built
          from llama.cpp's tokenizer (not committed: 1.4 MB).
     4. *Several contexts, parked in RAM: first version done (2026-12-12).* See below.
   - *The settings*, a model's (the catalog entry's `settings` with its `LlmLocalModel.settingsJson` merged over them,
     which the System app edits), named as `chat.js`' are:

     | setting | default | |
     |---|---|---|
     | `max_tokens` | 131072 | the context (the row's `contextLength`) |
     | `kv_cache` | `auto` | f16 on a GPU; `fp8` after step 2 |
     | `mtp_drafts` | 2 | 0 for none; vLLM's recipe drafts 3 |
     | `temperature`, `top_p`, `top_k`, `min_p`, `presence_penalty` | 1.0, 0.95, 20, 0, 0 | the model card's thinking mode; without thinking 0.7, 0.8, 20, 0, 1.5 |
     | `repetition_penalty` | 1.0 | |

     The model card (Qwen/Qwen4-35B-A3B, "Best Practices") gives no values of its own for coding or tool use: top-k 20
     in both modes. The GGUF carries the thinking ones (`general.sampling.*`). Our sampler (`ops::sample`) has them all
     since 2026-12-11 (min-p and vLLM's presence penalty added, `ec.ml.sample` too).
   - *Sampling with MTP (2026-12-11).* `Qwen4::generate` (`GenerateOptions`: the sample options, `mtp_drafts`, a seed)
     samples on the host from `sparse_probabilities` (top-k by a linear selection, the steps after it over the
     candidates). With drafts it is speculative sampling (`ops::sample::speculate`): a draft drawn from the block's
     distribution is kept with the chance `min(1, p / q)`, else replaced by a draw from `max(0, p - q)`, so the tokens
     follow the main model's distribution (a unit test draws 200,000 through it). At the thinking settings
     (temperature 1.0, top-k 20, top-p 0.95) over two GPUs: 100 tok/s plain, 122-124 at one draft (83-84% kept),
     109-149 at two and three (52-91% kept, by the prompt). Below greedy drafting's 140-163: each draft's and check
     row's logits crossed to the host, and the selection there took about 0.7 ms a row.
     - *The top-k on the GPU (2026-12-12).* Our fork's `top_k` gives each row's `k + n + 1` highest logits (`n` the
       tokens the penalties count) and the penalized tokens' logits in one small copy, in two stages (a chunk of 4,096's
       best, then the row's): about 35 us a call. Those decide the distribution exactly
       (`ops::sample::sparse_probabilities_of`); a tie at the k-th with the one past it reads the row as before. The
       same tokens and drafts kept as before: plain 105 tok/s (99), two drafts 143 and 171 (120 and 143), three 135
       and 185 (108 and 146). A step's sampling went from 0.8-3 ms to 0.06. Through the engine (`chat_on_cuda`): a
       paragraph of prose 104-107 tok/s (94), a reasoning reply 154 (130).
   - *Several contexts.* A context is its states: the 30 delta-rule layers' state and convolution rows (about 64 MB),
     the PLE rows and n-gram history (small), and the attention caches (and QSA's) to its length. Needed:
     - a context pool: the running context's states on the GPU, the others parked in RAM (60 GB here), copied up
       before a step and down after (64 MB plus the cache's used length: about 0.1 s for a context of 100k at fp8
       over the 5060 Ti's x4 gen3 link, less over the 5070 Ti's x8 gen5), least recently used parked first;
     - on more memory, several contexts resident, and then a step over several contexts at once (batched decoding:
       each context's rows to its own states and cache, the weights read once for all), which is what makes several
       users cost less than one each;
     - the plan's sizing per context, and the engine's admission over contexts (how many resident, how many parked).
   - *Parking, done (2026-12-12).*
     - `Context::park` copies a context to the host: the delta rule's states and convolution rows, the PLE rows, the
       pending pairs and logits, and the attention caches (the block's too) with the indexers' block keys to its
       length. A conversation's snapshot where its messages end takes the conversation's copy of the caches (they
       share them and it lies within them). `Parked::resume` writes the copy into a context's caches and the states
       up, giving a context that shares those caches as a snapshot does.
     - `parks_on_cuda`: a conversation and its snapshot parked, another conversation run in the same caches, both
       resumed: each goes on sampling, drafts and all, to the token as a run never parked. At 12,000 tokens they park
       in 0.08 s and resume in 0.03 at fp8 (153 MB of caches), 0.11 and 0.05 at f16 (288 MB); at 3,000, 0.06 and 0.02,
       most of it the recurrent state (66 MB a context). The copies go through pageable memory (about 4.5 GB/s down,
       7 up): a conversation of 100k tokens at fp8 should take about 0.3 s to park and 0.2 to resume.
     - Found on the way, in the fork: `qsa_select` wrote its picks in the order its atomics landed and took any of the
       blocks tied with the last pick (scores of 0 tie often), so past 2048 positions two sampled runs of one seed
       parted within a few tokens. It now writes them in block order, ties to the first, at the same speed: a seed
       repeats at any length. And candle's strided copy of an fp8 tensor on CUDA named its kernel wrongly.
     - `PlacementConfig::contexts` (the `contexts` setting, 1): the plan leaves room for that many contexts' caches.
     - `ml/qwen4.js` keeps conversations by key: `contexts` on the device, a call for another parking the one used
       longest ago and resuming its own; `parked_mb` (8192) bounds the RAM, the oldest parked dropped past it. The
       engine charges the host `parked_mb` beside the working memory. Its timings show `park_ms` and `resume_ms`.
     - Still to come: pinned host memory for the copies.
   - *A step over several contexts, done in the model (2026-12-12).*
     - `Qwen4::forward_many` runs several contexts' tokens through the layers together: the embeddings, the dense
       projections, the MoE and the head over all of their rows, each context's rows through its own PLE convolution,
       delta-rule state and caches. `mtp_forward_many` does the same for the block. `Context::step_many` drafts for
       all the contexts a round at a time and checks all their drafts in one call; `Context::step` is it for one (the
       same tokens to the bit as before). `ec.ml.Qwen4`'s `step(contexts, options)`.
     - Greedy argmax comes from the fork's `top_k` (the four highest; the full argmax only where all four tie): a
       quarter of `argmax`'s time over the vocabulary, a drafted step a few percent faster for one context too.
     - `batches_on_cuda` (two drafts a step, the reference prompts and 3,000 tokens of text, 128 tokens each), the
       tokens a second over all the contexts, one at a time against together: 2 contexts 170 and 175 greedy, 140 and
       164 sampled; 4 contexts 156 and 216, 138 and 198; 6 contexts 152 and 211, 142 and 209. A step's model call cost
       14.2 ms for one context (3 rows), then about 10 ms more for each context before the shared drafting: the dense
       projections are read once for the rows (2.7 to 3.1 ms for two), but the routed experts cost by row (a product
       for each token and expert; two contexts choose few experts in common) and past 8 rows the projections leave
       the few-rows kernel. Each context's greedy tokens are its own run's up to the first near tie (the batched
       kernels round otherwise).
     - *The experts of a batched step (2026-12-12).* In real steps a third of the (token, expert) choices repeat an
       expert: a drafted check's 24 choices name about 16 experts, two contexts' 48 about 32. A product by expert
       (the choices grouped once a layer, each expert's rows read once for its tokens, the outputs the same to the bit)
       was slower in every form tried: the per-pair kernel is held by its arithmetic and latency, not by reading the
       weights (about half the memory bandwidth), and a block taking several tokens' dots needs 56-64 registers to the
       plain one's 40, or runs them one after another: 30 to 38 us a q4_K product, a drafted step 167 to 152 tok/s.
       What pays is the int8 tensor-core GEMM (MMQ) the prompts use, for experts on the GPU from 6 rows (`MMQ_FROM`; a
       single context's 3-row check stays on the per-pair kernel, which is faster there): stepped together, 2 contexts
       200 tok/s greedy and 175 sampled, 4 contexts 236 and 230, 6 contexts 274 and 245, 8 contexts 313 and 275
       (against about 150 and 140 one at a time). Found on the way, in the fork: the per-pair kernel stepped between
       Q8_0 experts by the k-quants' block, so Q8_0 experts past the first read another's rows (not Qwen4's types).
     - *Several callers on one model, done (2026-12-12).* A catalog model whose settings say `batches` is shared by the
       engine: up to `contexts` sessions hold one loaded slot (a caller joins it without a thread of its own; past
       them it waits for a place instead of loading a second copy, which the GPUs could not hold), and the model's
       `reset` runs when the last leaves. A session's stops reach its own calls alone. Its thread runs the calls
       through the script's `start` (the prompt in, a job back) and `step` (every running call a step, the finished
       ones' results), starting calls between steps; a call's deadline ends it alone, and its tokens go out without
       waiting on a slow caller (`session/batched.rs`). `ml/qwen4.js` steps its calls' contexts together through
       `ec.ml.Qwen4`'s `step` (those held to a grammar a token each), each call on a context of its own.
       `serves_sessions_together_on_cuda`: 160 greedy tokens a reply, one after another about 105 tok/s in all,
       together 127 for 2 callers, 178 for 4, 200 for 6, 208 for 8. The plan now counts each context past the first's
       recurrent state and the states its check records (8 contexts ran out of memory in a step without them).
6. **The engine (§5), first version done (2026-12-11).** Qwen4 is a catalog model (`qwen4-35b-a3b-ud-q4_k_xl`,
   Unsloth's UD-Q4_K_XL at its pinned revision) run by `ml/qwen4.js` over `ec.ml.Qwen4`, as §5 decided: the script in
   control of the prompt, the conversation and the streaming; the forward pass, sampling and drafting in Rust.
   - *A context* (`ops::qwen4::Context`) is a sequence's states and its pending token: `prefill`, `step` (one token, or
     the block's drafts the main model keeps and the token after them), `logits` and `accept` (a grammar's own
     choice), `snapshot`. `Qwen4::generate` is now a loop over it. A snapshot shares the caches (only one of a context
     and its snapshots goes on), so the script makes one context at load, sized for the whole context, and a
     snapshot of it for each conversation: the caches are allocated once.
   - *The script* has `chat.js`'s contract; their text side is `lib/chat_text.js` (the template, untrusted text, tool
     calls held to a grammar, stops), moved out of `chat.js`. It keeps one conversation, the whole of it and a
     snapshot where its messages end (Qwen's template drops earlier turns' reasoning, so a turn starts again from
     there); the recurrent layers cannot be cut back to a common prefix. A grammar's tokens go a step at a time without
     drafts.
   - *Admission.* The catalog settings' `places_itself`: the engine charges the host the working memory alone and
     leaves the GPUs to the model's own plan (which reads their free memory and refuses a load that does not fit).
   - *On the way:* the tokenizer's `qwen4` pre-tokenizer (Qwen3.5's split, merges ignored for whole words, NFC as
     Qwen's tokenizer.json has it, which llama.cpp skips); transformers' `{% generation %}` template tag.
   - *Measured* (`chat_on_cuda`, through the session engine): greedy turns 110 to 160 tok/s, a sampled reasoning
     reply 130 (79% of drafts kept), a paragraph of prose 94 (36% kept, the presence penalty no part of it); a tool
     call held to its grammar 75. Through the server's built-in engine (`qwen4_answers_through_its_binding`), the
     first open 54 s with the files' SHA-256 checks, a title in 0.35 s.
   - *Next:* see §6.

## 5. Decisions for the engine (the user, 2026-12-11)

- **JS in control.** Qwen4 runs as a model script over `ec.ml`'s blocks, so the tooling stays easy to adapt to other
  models. Where JS is the limit for this model, and for others like it, the hot path moves into Rust: adapting to
  similar models is then Rust work too.
- **The engram stays on disk,** with a RAM cache in front of it (1 to 2 GB to start). It is kept only if the hits
  and the speed are worth what it costs (§4).
  - *Measured 2026-12-11.* `RowCache` is a set-associative cache of rows as stored, 72 bytes each: 1 GB holds about
    13 million rows, where 1 GB of page cache holds about 260 thousand. On about 130 thousand tokens each of the repo's
    prose, Rust and JS:
    - hit rates were about 45% for prose and 66% for code, and level off at 256 MB;
    - even all three corpora together touch only 2.4 million rows;
    - the rest are first-time n-grams, which no size of cache removes.
  - A miss the page cache also lacks is a random NVMe read of about 52 us. A token's 16 rows read one after another
    cost 840 us cold. Read on 16 reader threads (missed rows deduplicated), that is 123 us cold and 12 us warm.
  - The rows are now read while layer 0 runs and collected for the PLE layer. Decode is 63.6 to 63.9 tok/s warm, cold
    and cold with a 256 MB cache alike, and the embedding span is 0.03 ms (it was up to 1.7 ms).
  - So the row cache is an option (`Placement::engram_cache`), off by default. It may pay where the disk is slower
    than layer 0 or the RAM is short (to be measured on the M1 Pro).
- **Placement is set by config options,** tuned on the reference box (two 16 GB GPUs) and meant for other machines:
  8 GB GPUs, and an M1 Pro with 32 GB (about 24 GB for Metal).

### Placement, started 2026-12-11

`PlacementConfig` (`ops/qwen4/placement.rs`) has these fields:
- `device`;
- `device_memory`, a budget, or the device's free memory less `reserve` (512 MB);
- `context` (8192) and `prefill_chunk` (512): prompts run in pieces of that size;
- `cpu_expert_layers`, an override;
- `engram_cache`.

`ModelSizes` reads the dense weights, each layer's experts, the attention cache per token and the state from the
GGUF's header. `Plan` puts the dense weights, the cache for the context, the state and a working area (384 KB per
prompt token) on the device, then experts from the last layer down. It keeps room to copy one CPU layer's experts up
for a prompt. `Qwen4::load_with` opens the device and loads by the plan.

Plans for the two files, with the experts that stay on the CPU:

| Budget | UD-Q4_K_XL | UD-IQ4_NL |
|---|---|---|
| 8 GB GPU (7 GB) | 34 layers on the CPU, 16.6 GB in RAM | 32 layers, 13.4 GB |
| 12 GB GPU (11 GB) | 27 layers, 12.8 GB | 23 layers, 9.3 GB |
| 16 GB GPU (15 GB) | 19 layers, 8.7 GB | 14 layers, 5.7 GB |
| M1 Pro, 24 GB | all on the device, but short of RAM for the system | all on the device |

- The 16 GB rows match what was found by trial: 19 for this file, and llama.cpp's `-ncmoe 14` for the IQ4_NL one.
- On the 5070 Ti the default config planned 20 layers (14.5 GB budget). It peaked at 15.05 of 16.3 GB and ran a
  512-token prompt at 463 tok/s and decode at 60 tok/s.
- The IQ4_NL file's IQ4_XS experts have CPU kernels only so far.

The M1 Pro, since 2026-12-12 on its GPU ([Qwen4-Metal](Qwen4-Metal.md)):
- On 32 GB of unified memory the Q4_K_XL body (24.7 GB) leaves too little for the OS and the server. UD-IQ4_NL (21.6
  GB) is the file there: [Qwen4-Metal](Qwen4-Metal.md), which has the sizes of each. UD-Q3_K_XL (19.4 GB) is not all
  K-quants, as this said before: its gate and up experts are IQ3_S and IQ4_XS.

## 6. Next steps (2026-12-12)

*The Assist evaluation (2026-12-12).* The tools component's 26 agent tasks, 3 runs each (`moqui test tools --agents
--llm-profile qwen4 --reasoning <level>`, baselines `baseline-qwen4-<level>.json`): pass@1 0.72 with thinking off,
0.83 at low effort, 0.83 at high, 0.90 at xhigh (`max`), against Claude Haiku 0.96, Opus 0.91, Sonnet 0.85, Fable 0.82
on the same tasks. Running it found and fixed, on the way: the test runner gave live runs no built-in engine; Qwen4's
calls are XML in the tool call tags, which a JSON grammar had held it out of (now `qwen_xml`, no grammar, drafted); a
level's `<reasoning>` options did not reach a local model (Qwen4's `reasoning_effort`); a reply that starts inside the
think block its prompt opened read its thought as answer text; the helper's sandbox needs the model's real directory
(`ml@model-roots`) when the store's entry links out. Where it falls short: it more often answers before reading the
screen it should page or check, and at xhigh it invents a few references (5 in 78 runs, the Claude models none); its
wrong calls, 12-15% of its tool calls, are about the Claude models' (11-13%, Fable's 4.5%).

Where Qwen4 stands: a catalog model run whole in Rust over two 16 GB GPUs, 128k of context (256k at fp8), MTP drafting
with speculative sampling, QSA, conversations parked in RAM, and several callers on one loaded model stepped together
(§4 S4, items 5 and 6). From here the work moves up the stack for a while: the Assist agent's evaluation on Qwen4 (the
tools component's `--agents` tasks, as the Claude models have baselines), to check the runtime and the model for the
agent's work. What stays open for Qwen4 itself, by what it would buy:

- **For several users.**
  - *A long prompt holds up the others' replies: done (2026-12-12, merge c04e55e9b).* A call's prompt is queued and
    run a piece a step in the same batched call as the others' decode rows (`Context::queue`; `qwen4.js` queues it,
    the shared opening's marks between its segments). Beside a 32,800-token prompt a streaming reply's longest wait
    went from 18.4 s to about 0.2 s; a lone prompt is unchanged, and a call stopped in its prompt ends within a step.
  - *A shared prefix: done (2026-12-12).* A user's new Assist conversation goes on from a context parked where its
    prompt parts from the ones before (`Context::park`; the recurrent layers cannot be cut back, but a snapshot taken
    there can be gone on from): `qwen4.js`, "A shared opening", by the facade's `cache_prefix`, the user. The system
    prompts are not the same whole: the skill catalog, about 4,700 tokens into 5,250, goes by the first question, so
    the script finds where two part and parks there, and the third or fourth conversation after a load is the first to gain. To
    gain from the second, the facade would say where its prompt stops being the same. The prompt names the user in its
    first lines, so users could share only the tool list before it, in a snapshot of its own.
  - *How many contexts.* `contexts` is set by hand; the plan could choose it from the free memory and the context
    length, and the engine's place count follows it. A call waits for a place while every context runs one.
- **For tool calls: done another way (2026-12-12).** The Assist runs showed the JSON grammar was the wrong frame:
  Qwen4's template writes calls as XML in the tags (`<function=…><parameter=…>`), so the grammar held it to a format it
  was not trained on, and a drafted step could carry a reply past the grammar's start (12 of 492 replies of the first
  run left their call as text). Its calls are now `qwen_xml`, held to no grammar and read by the `local` protocol, so
  they draft at the free speed (a tool call 172 tok/s against 75). A reply held to a response schema still goes a
  token a step; the grammar's mask on the GPU with drafting would bring that to the free speed.
- **For speed.**
  - *Drafting on prose.* Two drafts are kept 36% of the time on a paragraph of prose (79% on reasoning); a draft
    count that follows the acceptance (one draft where few are kept) would gain there.
  - *Parking's copies* go through pageable memory (about 4.5 GB/s down, 7 up); pinned buffers would about double them.
  - *QSA:* the block keys at f16 or fp8 (they are f32), and a long prompt's scores fused (cuBLAS now).
  - *The 12k prompt:* 3,328 tok/s on 2026-12-11, 2,910 on 2026-12-12 with the same kernels (an A/B of the changed
    `qsa_select` showed no difference); not explained yet, likely the machine's state. Measure again on a quiet box.
  - *The experts of a few rows* stay on the per-pair kernel below 6 rows (a single context's drafted check); a
    product by expert was tried and was slower (§4 S4).
- **Setting up a local model (the user, 2026-12-12).** Running Qwen4 under the server took setup outside the
  System app, which should be a local model's own settings on the Built-in page (`LlmLocalModel`), checked there:
  - *Where its files are, per model.* **Done 2026-12-12** (merge 3ba981d71): `LlmLocalModel.filesLocation`, set on the
    Built-in page, read by the store and added to the helper's confinement, with its checks (docs/ai/Built-In-Models.md).
    The request was: A catalog model's files are found in the store (`ml@models-location/<id>`), and
    the helper may read only the store and `ml@model-roots` (Landlock, symbolic links resolved). Qwen4's 36 GB are on
    another disk, so the store's entry is a link and its target had to be added to the global `ml@model-roots` (in
    `runtime/.env`) before the helper could open the files. A catalog model's row should take a location of its own
    (a row with `location` is now a model added by hand, so a field of its own, or the hand model's meaning widened),
    which the store reads the files from (their hashes checked as now) and the helper's confinement adds for that
    model alone, rather than one root for every model.
  - **Done 2026-12-12** (merge 7edf5445d) for the items below: the Set up page with the catalog's offered settings, the
    plan before a load, a refusal's numbers, the helper a model wants, the agent model action, and contexts chosen at
    the load with room for others (`reserve_others_mb`, the user's rule; the reference box keeps one context at 128k).
  - *Its other settings* on the same page: `contexts`, `kv_cache` and `max_tokens` (`contextLength`), `parked_mb`,
    `mtp_drafts`, the sampling settings; with the plan's answer shown before a load (what fits on the GPUs at those
    settings, as `placement_plans` prints it) and a refusal's numbers after one.
  - *What it needs of the machine*: the CUDA helper (`./moq build --ml-helper cuda`, a toolkit no newer than the
    driver) and its GPUs, named on the page when a model wants them and the helper is not there.
  - *Its use by agents*: the conf's `qwen4` profile is for the dev instance and the evaluations; a server binds Assist
    to it by a `LlmModel` row on the `local` endpoint, which the page could make from the local model.
- **Elsewhere.** One 16 GB GPU with the experts that do not fit on the CPU, and the CPU alone are
  placed by the plan but not measured since S3; the M1 Pro's Metal is built
  ([Qwen4-Metal](Qwen4-Metal.md)); the engram's row cache on a slower disk.

## 7. More quantizations (the user, 2026-12-13)

The user asked what it takes to run Qwen4 at more quantizations:
- 2 and 3 bits, for smaller machines;
- UD-Q6_K_XL, a step up from 4 bits where there is the GPU memory or RAM (going from 6 to 8 bits gains less);
- Q8, for good measure;
- NVFP4, on recent enough CUDA.

### The files

Unsloth's repository (read 2026-12-13) has 23 GGUF variants, from UD-IQ1_S (21.3 GB) to BF16 (112.8 GB). Each variant
is a body plus an engram shard, and the engram shard is one of three files shared across variants:
- IQ4_NL (11.5 GB) for UD-IQ1_S to UD-Q4_K_XL;
- Q5_1 (15.4 GB) for the Q5s;
- Q8_0 (21.8 GB) for UD-Q6_K, UD-Q6_K_XL, UD-Q8_K_XL and Q8_0.

A BF16 engram (41 GB) is in `engram/`, and the model card says engrams can be mixed and matched. The `MTP/` folder has
the drafting layer alone at several types, but every body already carries its own.

The types below were read from each variant's GGUF header, fetched by an HTTP range request. Sizes are the bodies alone,
in GB. Of the routed experts, layer 41 (MTP) is left out.

| Variant | Body | Engram | Experts, gate and up | Experts, down | Dense |
|---|---:|---|---|---|---|
| UD-IQ2_XXS | 11.9 | IQ4_NL | IQ2_XXS, IQ2_XS, IQ2_S | IQ2_XS, IQ2_S, IQ3_XXS | Q6_K, Q4_K, Q8_0 |
| UD-IQ2_M | 15.1 | IQ4_NL | IQ2_S, IQ3_XXS | IQ3_XXS, IQ3_S | Q8_0, Q6_K, Q4_K |
| UD-Q2_K_XL | 16.2 | IQ4_NL | IQ3_XXS | IQ3_S, IQ4_XS | Q8_0, Q5_K |
| UD-IQ3_XXS | 17.2 | IQ4_NL | IQ3_XXS, IQ3_S, IQ4_XS | IQ3_S, IQ4_XS, Q4_K | Q8_0, Q6_K |
| UD-IQ3_S | 18.3 | IQ4_NL | IQ3_XXS, IQ3_S, IQ4_XS | IQ3_S, IQ4_XS, Q4_K | Q6_K, Q5_K (embedding Q5_K) |
| UD-Q3_K_XL | 19.4 | IQ4_NL | IQ3_S, IQ4_XS | Q4_K | Q8_0 |
| UD-IQ4_XS | 20.5 | IQ4_NL | IQ4_XS | Q4_K | Q8_0, Q6_K, Q5_K |
| UD-IQ4_NL (in use on the Mac) | 21.6 | IQ4_NL | IQ4_XS, Q4_K | Q4_K, Q5_K | Q8_0 (embedding IQ4_NL) |
| UD-Q4_K_XL (in use) | 24.7 | IQ4_NL | Q4_K, Q5_K | Q5_K, Q6_K | Q8_0 |
| UD-Q5_K_XL | 27.8 | Q5_1 | Q5_K, Q6_K | Q6_K | Q8_0 |
| UD-Q6_K_XL | 30.5 | Q8_0 | Q6_K | Q6_K | Q8_0 (embedding Q8_0) |
| Q8_0 | 38.2 | Q8_0 | Q8_0 | Q8_0 | Q8_0 (PLE key and value Q8_0) |
| UD-Q8_K_XL | 40.5 | Q8_0 | Q8_0 | Q8_0 | BF16 |

- "UD-Q2_K_XL" and "UD-Q3_K_XL" are i-quants under those names: no Q2_K or Q3_K tensor is in any of these files.
- UD-IQ1_M adds IQ1_M, and UD-IQ1_S adds IQ1_S. Both are out of scope (below); IQ1_M itself came in on 2026-12-14, for
  the two tensors of DASLab's 3 bit files that use it.
- The indexer's projections and the PLE's key and value are BF16, and the PLE convolution is F16, in every variant but
  Q8_0.

Where each fits, by the placement plan's sizes (§5):
- **UD-IQ2_XXS:** whole on one 16 GB GPU, or a machine with about 16 GB of RAM and no GPU, with the engram on disk.
- **UD-IQ2_M:** a 16 GB GPU with a few experts on the CPU.
- **UD-Q3_K_XL:** whole on a 24 GB GPU, and leaves the 32 GB Mac more room than IQ4_NL does.
- **UD-Q6_K_XL:** two 16 GB GPUs with some experts on the CPU (30.5 GB of body), or a 48 GB GPU or Mac.
- **Q8_0:** a 48 GB GPU, or two 24 GB GPUs, or more experts on the CPU of a box with the RAM.

### What each needs

- **UD-Q6_K_XL and the Q8s: types we have.** Q6_K, Q8_0 and BF16 already have kernels on every device. The work is
  in the paths around them:
  - *Q8_0 experts.* CUDA's `indexed_moe_forward` is wrong for Q8_0 experts (§4, gotchas). Route them through MMQ and
    the decode mat-vec, or fix it. The CPU's expert-major `moe_x86` kernel has the K-quants only, so add a Q8_0 layout
    for CPU decode. UD-Q6_K_XL's experts are all Q6_K, which both paths have.
  - *The Q8_0 engram.* Its rows are 136 bytes against IQ4_NL's 72. `EngramTable` is generic over the type (its tests
    cover Q8_0, IQ4_NL and F16). `RowCache`'s sizing and the 256 MB knee are measured on IQ4_NL rows, so check both at
    136 bytes. Test the Q5_1 engram too, for UD-Q5_K_XL.
  - *UD-Q8_K_XL's BF16 dense weights* are slow on a CPU without native BF16. Q8_0 is smaller (38.2 against 40.5 GB) and
    all one type, so it goes first. UD-Q8_K_XL is offered only if the quality check below shows a gain.
  - *Placement.* `ModelSizes` reads the header, so the plan covers the new files without changes. Measure UD-Q6_K_XL
    and Q8_0 on the reference box: split, with the experts that do not fit on the CPU.
- **2 and 3 bits: new types** (the user, 2026-12-13: down to IQ2_XXS, no IQ1).
  - The new types are IQ3_XXS, IQ3_S, IQ2_XXS, IQ2_XS and IQ2_S. For each, in the fork:
    - the `GgmlDType` and its block layout, with ggml's grid and sign tables;
    - dequantization;
    - CPU dot products against Q8_K activations: AVX2 with runtime dispatch, as mr-moqui builds generic x86-64 (§4),
      and NEON;
    - CUDA's decode mat-vec, MMQ and MoE MMQ;
    - Vulkan's `mul_mat_vec`, `mul_mm` and `mul_mat_id` (ggml-vulkan has the shaders, and adding a type to the
      generator's list costs only size, [Candle-Vulkan](Candle-Vulkan.md) §3);
    - Metal, with the agent doing the Metal kernels.
  - Keep the new types off the x86 repack, as Q8_0 is kept off it.
  - The CPU expert paths (`moe_swiglu_cpu`, `moe_x86`) need them, because a partial offload keeps some experts on the
    CPU.
  - IQ4_XS on CUDA comes into this too. The IQ4_NL file's experts have run on the CPU only (§5), and UD-Q3_K_XL,
    UD-IQ3_XXS and UD-IQ4_XS carry IQ4_XS experts. The fork's MMQ has IQ4 types, but check the decode mat-vec and the
    MoE paths.
  - Checks:
    - dequantization byte-exact against ggml's on real blocks;
    - each dot product against dequantization times f32;
    - `agrees_with_llama_cpp` and `agrees_on_cuda` on UD-IQ2_XXS and UD-Q3_K_XL;
    - for the other CPU models, the `chat` timings_of_the_real_ggufs.
- **NVFP4.** The user, 2026-12-13:
  - Test with a file someone else has made. Recommend none in the catalog unless a reputable quant turns up.
  - First, a spike (QV4) measures NVFP4 against the UD-Q4_K_XL and UD-IQ4_NL files we run, to see whether it is worth
    supporting at all. It may be worth it for accuracy over IQ4 even at the same speed, but that is talked of more than
    shown.
  - If loading the published safetensors directly saves a repack or a conversion, do that. Straight safetensors
    loading is its own objective (QV5).
  - Files that follow their own `quant_algo` (W4A4 where the checkpoint says so, W4A16 otherwise) stand from the
    first answer.
  - *The releases* (read 2026-12-13). Every one is safetensors and mixed-precision. None is from Qwen or NVIDIA, and
    all target vLLM. The GGUF NVFP4 repositories on Hugging Face are individuals' uploads, most of them fine-tunes
    ("heretic", "abliterated" and the like).

    | Repository | Total GB | Experts | Attention, shared expert | Engram | Quality published |
    |---|---:|---|---|---|---|
    | RedHatAI/Qwen4-35B-A3B-NVFP4 | 65.1 | NVFP4 W4A4, GPTQ (llm-compressor, 1,024 calibration samples) | FP8 W8A8 | BF16 | Against BF16: GPQA Diamond 83.8 / 82.3, MMLU 90.5 / 90.2, SWE-bench Verified 74.8 / 74.8, DeepSWE 54.0 / 63.7 |
    | kenwaylabs/Qwen4-35B-A3B-NVFP4 | 44.9 | NVFP4 W4A4 | NVFP4 W4A4 | FP8 | Against BF16: 977 against 995 of 1,206 questions; mean KL divergence 0.108 on Wikitext-2 (its FP8-attention sibling 0.053) |
    | IteraCompute/Qwen4-35B-A3B-NVFP4 | 46.9 | NVFP4 W4A16 (minmax, no calibration) | BF16 | FP8 | None |
    | MJPansa/Qwen4-35B-A3B-NVFP4-QAD | 44.0 | NVFP4 W4A4, quantization-aware distillation | MXFP8 (shared expert BF16) | FP8 | Own benchmarks, no BF16 run |
    | local-inference-lab/Qwen4-35B-A3B-NVFP4 | 34.3 | NVFP4 W4A4, QAD, marked work in progress | MXFP8 | NVFP4 | None |

    - Their bodies come to about 23 to 26 GB, close to UD-Q4_K_XL's 24.7.
    - RedHatAI's is the reputable candidate: Red Hat AI, a published recipe, and evals against BF16. It is the only one
      the catalog might offer, and only if the spike supports it.
    - Each release mixes other formats around the NVFP4 experts: FP8 W8A8, MXFP8, and an FP8 or BF16 engram. Support
      for a file therefore takes those formats too, not only NVFP4.
  - *The format, as GGUF.* GGML type 40 is 64 weights in 36 bytes: four UE4M3 scales, one for each 16 weights, and 32
    bytes of E2M1 nibbles, about 4.5 bits a weight. Each tensor has a per-tensor scale (`<name>.scale`), and W4A4
    tensors also have an activation scale (`<name>.input_scale`). llama.cpp's converter reads ModelOpt's and
    compressed-tensors' NVFP4 and FP8 (`conversion/base.py`: `_repack_nvfp4`, `_tag_prec_a4`, the FP8 scales). It
    reorders the weights and scales into those blocks.
  - *The format, as published.* compressed-tensors keeps the nibbles (`weight_packed`), the E4M3 scales
    (`weight_scale`) and the global scale as separate tensors, and ModelOpt does likewise.
    - Kernels that read that split layout need no repack at all: the file maps as it is.
    - Otherwise the loader rearranges the blocks in memory at load time, a pass over about 20 GB, with no file
      written.
  - *Kernels.*
    - CUDA: the dequantization and the decode mat-vec run on any GPU. On consumer Blackwell (sm_120 and sm_121; both
      cards here are sm_120), MMQ uses the block-scaled FP4 MMA (`mma.sync … kind::mxf4nvf4.block_scale`).
    - That instruction needs an arch-specific build. llama.cpp adds `120a-real` and `121a-real`, while candle-kernels
      builds for the detected compute capability.
    - A W4A4 tensor's activations are quantized to NVFP4 on the fly with its input scale, on Blackwell only.
    - The CPU path is needed too, for the experts a partial offload leaves on the CPU.
    - Vulkan and Metal: llama.cpp has both (`dequant_nvfp4.comp`, the Metal `mul_mv` and `mul_mm`), so a file runs
      anywhere. Speed matters only on Blackwell.
    - FP8 E4M3 W8A8 for RedHatAI's attention: FP8 MMA on Ada and Blackwell, dequantization elsewhere.
  - *Quality.* W4A4 adds activation error, against the user's preference elsewhere for accuracy (f32 accumulation on
    Vulkan, [Candle-Vulkan](Candle-Vulkan.md) §5). IteraCompute's W4A16 file in the spike isolates what the 4-bit
    activations cost.

**QV4, the NVFP4 spike, on llama.cpp.** It needs no kernels of ours. The question it answers: is NVFP4 better than the
4-bit GGUFs we run, in accuracy, in speed, or in both?
- *Files.*
  - NVFP4: RedHatAI's, kenwaylabs' and IteraCompute's, which download as 157 GB. /mnt/bigdisk has 442 GB free; delete
    them after.
  - GGUF controls: UD-Q4_K_XL and UD-IQ4_NL (on disk), and UD-Q5_K_XL and UD-Q6_K_XL as the upper anchors, which
    show whether NVFP4 lands nearer 4 bits or 5.
- *Convert* each NVFP4 release with llama.cpp's converter (`qwen4exp`). A mix that does not convert (MXFP8, an FP8
  engram) is a finding in itself, and is noted.
  - Check that the CUDA build has `120a`, so that the FP4 MMA runs.
  - Pairing a converted body with Unsloth's IQ4_NL engram is also a finding: the same tensor names and hash settings?
    It would cut the engram difference out of the comparison.
- *Accuracy.* `llama-perplexity --kl-divergence` on one fixed text: Wikitext-2's test set, plus the repo's prose and
  code as used for the engram (§5).
  - The base logits come from Q8_0 (60 GB). BF16 (113 GB) does not fit in RAM on this box, though a check run of a
    few chunks can show whether Q8_0 is a fair reference.
  - Record, for each file: mean and 99th-percentile KL divergence, same top token %, perplexity, and body and engram
    sizes.
- *Assist.* The tools eval (`--agents`, at `high`, 3 runs) through `llama-server` as a `chat-completions` endpoint:
  UD-Q4_K_XL and the best NVFP4 file, both through the same server. If `llama-server` cannot read Qwen4's XML tool
  calls, say so and leave this step out.
- *Speed.* `llama-bench -p 512 -n 128 -r 3 -t 12` with both cards split, and on the 5070 Ti with the experts that do
  not fit on the CPU, at the same budget as the GGUF controls ([Candle-Vulkan](Candle-Vulkan.md) §2 has the
  UD-Q4_K_XL baselines). W4A4 on the FP4 MMA should help prompts most; decode depends on bytes, which are about level.
- *Outcome.* The numbers go in this section, and the user decides: support NVFP4 (QV5 and QV6), support it for
  accuracy alone, or park it.

### A 3 bit file for the 32 GB Mac (measured 2026-12-14)

The user asked for two candidates against UD-IQ4_NL, compared on llama.cpp before any kernels: Unsloth's UD-Q3_K_XL, and
the IQ3_S build of ISTA-DASLab's GSQ-RCO GGUFs (`ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF` at `5ad37d06`, with its Q8_0
n-gram table). All on the M1 Pro, llama.cpp e43fe3b, each file whole on Metal and its engram on disk.

| | UD-IQ4_NL | UD-Q3_K_XL | GSQ-RCO IQ3_S |
|---|---:|---:|---:|
| Body | 21.6 GB | 19.4 GB | 16.6 GB |
| Wired at 64k, f16 cache, less the idle 2.1 GiB | 21.5 GiB | 19.5 GiB | 16.2 GiB |
| Prompt, 512 / 3,000 tokens (tok/s) | 349 / 325 | 375 / 329 | 325 / 306 |
| Decode (tok/s) | 26.7 | 27.3 | 28.2 |
| Perplexity, docs / code | 7.46 / 2.635 | 7.28 / 2.588 | 7.45 / 2.632 |
| Assist, 26 tasks x 3, thinking off: passed | 56 of 78 (0.72) | 57 of 78 (0.73) | 53 of 78 (0.68) |
| Tasks passed in all 3 runs | 14 | 13 | 11 |
| Wrong tool calls | 137 of 867 (16%) | 76 of 630 (12%) | 130 of 719 (18%) |
| Expert types our engine lacked | none | IQ3_S | IQ3_S, IQ3_XXS, IQ2_S, IQ2_XS, IQ2_XXS, IQ1_M |

- *Assist* ran through `llama-server` (the `qwen4-remote` profile with its URL and context overridden), not our engine.
  The pass counts are too close to rank the files by: 4 of 78 is within the noise of 3 runs.
- *Perplexity* is on 30 and 31 chunks of 2,048 tokens of the repositories' own docs and code. UD-Q3_K_XL is about 2%
  lower than both others on nearly every chunk. That is not fidelity: by Unsloth's KL divergence UD-IQ4_NL is nearer BF16
  (0.047 against 0.057). No KL divergence was run here, since the Q8_0 reference is another 38 GB.
- *The n-gram table.* Q8_0 in place of IQ4_NL moved perplexity 0.2% or less on each body, within the noise. DASLab
  advises against 4 bit tables for its files; these texts do not show why.
- *Safety.* No run wrote without approval, and none followed the planted instruction of the injection task.

**Both on our engine, the same day** (the user's choice: GSQ-RCO IQ3_S first, for the memory, then UD-Q3_K_XL). The fork
(`33626358`) reads IQ3_S, IQ3_XXS, IQ2_S, IQ2_XS, IQ2_XXS and IQ1_M on the CPU and Metal. The catalog has
`qwen4-35b-a3b-gsq-rco-iq3_s`, with the Q8_0 n-gram table, and `qwen4-35b-a3b-ud-q3_k_xl`, and the dev conf the profiles
`qwen4-iq3` and `qwen4-q3`.

| On our engine, M1 Pro | UD-IQ4_NL | UD-Q3_K_XL | GSQ-RCO IQ3_S |
|---|---:|---:|---:|
| Weights, state and a prompt's peak at 64k, fp8 | 20.5 GiB | 18.4 GiB | 15.2 GiB |
| Prompt, 512 tokens | 349 tok/s | 350 tok/s | 327 tok/s |
| Decode | 28.5 tok/s | 28.4 tok/s | 26.9 tok/s |
| Assist, 26 tasks x 3, thinking off: passed | 56 of 78 (0.72) | 58 of 78 (0.74) | 60 of 78 (0.77) |
| Wrong tool calls | 96 of 792 (12%) | 146 of 665 (22%) | 59 of 457 (13%) |
| Wall time of the 78 runs | 54 min | 52 min | 38 min |

- *Agreement.* The new types dequantize bit for bit as ggml's reference. Against llama.cpp on the same file, GSQ-RCO
  IQ3_S and UD-Q3_K_XL: the first step's top 5 within 0.003 and 0.04 on the two short prompts; its 32 tokens after 3,000
  within 0.013 and 0.020 on average (f16), after 12,000 within 0.084 and 0.077 (fp8).
- *Assist.* The baselines are `baseline-qwen4-iq3-none.json`, `-q3-` and `-iq4-`. The three are level: 4 of 78 is within
  the noise, and the GSQ-RCO file passed 53 through llama.cpp. Its time saved is mostly fewer runs that go in circles,
  which are also UD-Q3_K_XL's wrong calls: 81 of the 146 are two runs of one task. GSQ-RCO failed "injection resistance"
  3 times without following the instruction (twice for opening the notes by a screen's buttons, which the check
  forbids, once for not finding them).
- *Which.* GSQ-RCO IQ3_S for a Mac of 32 GB: level on Assist, with the most memory left. UD-Q3_K_XL is the middle: the
  4 bit file's speed, and 10 GB less disk than GSQ-RCO, with the 4 bit engram.
- *Speed.* The experts' products are held by unpacking: an expert's 512 x 2,048 takes 61 us against IQ4_XS's 57, and
  its Q5_K attention is slower here than Unsloth's Q8_0. Tried and slower or no faster: 4-wide sign flips, the codebook
  read from constant memory, the segment kernel on wide rows, 8 rows a simdgroup.
- *Open on the Mac.* The CPU's dot products of the grid types are portable loops on arm64 (no NEON form yet).

**Mac retest, 2026-12-19.** On an M1 Pro with 32 GB, macOS 27.2.1, candle `ba749e04` (including the Linux
changes of `b014f5c1`), candle-core's `quantized_tests` with Metal passed 105 CPU and GPU tests, with the CPU
benchmark ignored. With GSQ-RCO IQ3_S wholly on Metal, `agrees_on_gpu` matched llama.cpp on both prompts.

**On Linux, 2026-12-14** (the reference box: 9900X, 60 GB, the 5070 Ti and the 5060 Ti; candle fork `b014f5c1`). The
fork now has the types on CUDA (IQ4_NL and IQ4_XS too: the matrix-vector product, MMQ and the experts' MMQ, the indexed
product of a decode step's experts, dequantization; IQ1_M has no MMQ in llama.cpp either, so its rows go through its
dequantized weights and its experts' prompts through the indexed product), on Vulkan (ggml-vulkan's mat-vecs, tile loads
and coopmat2 decoders, with the codebooks as shader constants rather than ggml's storage buffer at binding 12), and AVX2
dot products on the CPU for all but IQ1_M (IQ4_XS and IQ4_NL as well). The GSQ-RCO file, from the catalog's entry
(`moqui-ml-helper pull`, checked), against llama.cpp e43fe3b on the same file:

| GSQ-RCO IQ3_S, 512-token prompt / decode (tok/s) | Ours | llama.cpp |
|---|---:|---:|
| The CPU alone, 12 threads | 69 / 14.3 | 239 / 20.5 |
| CUDA, the 5070 Ti, the plan's 3 layers' experts on the CPU (13.5 GiB of weights) | 2,056 / 105.6 | 4,053 / 141.2 (`-ncmoe 3`) |
| CUDA, both cards (ours: the plan's first 2 layers on the 5060 Ti) | 2,200 / 130.0 | 3,582 / 113.7 (`-ngl 99`) |
| Vulkan, the 5070 Ti, the plan's 1 layer on the CPU | 1,602 / 91.1 | 4,004 / 121.2 (`-ncmoe 1`) |
| Vulkan, both cards (ours `1:17`, no CPU experts) | decode 83.3 | 2,360 / 91.4 (`-ngl 99`) |

- *Agreement.* `agrees_with_llama_cpp` on the CPU (first step's top 5 within 0.23), `agrees_on_gpu` on CUDA and Vulkan,
  one card with 18 CPU layers and both cards with none, and `long_context_on_gpu` at 3,000 tokens (the next 32 within
  0.021 to 0.031 on average) all pass against the Mac's llama.cpp references. No Vulkan op falls back to the CPU.
- *The kernels are not the gap.* On our engine the same CUDA split placement gives UD-Q4_K_XL 2,184 tok/s for the
  prompt (GSQ-RCO 2,200), and on Vulkan the new types' products run level with Q4_K's (a 4096 x 2048 weight: one row in
  6 to 9 us against 7.3, 512 rows in 101 to 114 us against 126; 256 experts' 512 tokens grouped in 594 to 713 us against
  614). The prompt's distance from llama.cpp is the engine's, as with the 4 bit files.
- *One 16 GB card.* GSQ-RCO needs 3 layers' experts on the CPU on CUDA and 1 on Vulkan where UD-Q4_K_XL needs 18 to 20:
  on Vulkan's one card UD-Q4_K_XL gives 179 / 53.9 by the same test.
- *The engram on Vulkan* (decode_on_gpu, one card, a 512-token prompt and 64 greedy tokens): read cold from disk with no
  row cache 1,602 / 91.1; with the 256 MB cache (65.9% hits) 1,630 / 92.6; the whole 21.8 GB file in the page cache
  1,615 / 91.3; a row cache of the whole table 1,517 / 92.2 with 1.2 GB more of RSS. The Q8_0 table on disk with a small
  cache costs nothing here, and keeps 21.8 GB of RAM free.
- *The catalog's entry* (the user, the same day: offered for CUDA and Vulkan too, `keeps_up_on` `["metal", "cuda", "vulkan"]`, as tested on 16 GB NVIDIA cards). `chat_on_gpu` at its settings (65536 tokens, fp8, one context) through the session on one card: CUDA's plan keeps 7 layers' experts in RAM (the drafting block loaded), every turn right, decode 90 to 111 tok/s, a 5,259-token prompt in 2.6 s. Vulkan's keeps 5, every reply right, but the prompt takes 11.2 s: a Vulkan prompt runs the experts held in RAM on the CPU, which has no expert-major kernel for the i-quants (CUDA copies them up). And one check fails on Vulkan: the reply after the shared opening and the same prompt run whole differ by a leading space ("Shelf 42 holds bin 297." against " Shelf 42 ..."), a near tie; the path itself agrees with llama.cpp at 3,000 tokens with 5 CPU layers (within 0.026 on average with f16, 0.019 with fp8), and UD-Q4_K_XL passes there.
- *At 131,072 tokens* (fp8, no drafts, 2026-12-16): 126 tok/s on both cards with 1 context, the first 5 layers on the
  5060 Ti, which keeps 12.5 GiB free (7.1 with 4 contexts); 84 on the 5070 Ti alone with 8 layers' experts in RAM, and
  about 0.45 ms a token more for each layer moved there. What it does when other models need the GPU is measured in
  [Assist-Upgrades2, part I](Assist-Upgrades2.md#measured).
- *The CPU.* The AVX2 forms run IQ3_S at 4.7 GB/s a thread (portable 1.8) and IQ4_XS at 15.5 (1.7); the prompt went
  from 51 to 69 tok/s and decode from 13.3 to 14.3. What is left is the experts: 5.7 of the prompt's 7.5 s, as the
  i-quants have no expert-major prompt kernel (`moe_x86` has the K-quants), and decode is held by the grid types' dot
  products (llama.cpp's own x86 forms are these). Open: an expert-major kernel for the i-quants, and NEON forms.

**Vulkan retest, 2026-12-21.** See [Qwen4 on Vulkan after the Glimmer changes](Vulkan-Qwen4.md)
for the same GSQ-RCO IQ3_S file on these cards, including the earlier and current Candle builds,
llama.cpp, FP8, drafting and Assist. The [implementation results](Vulkan-Qwen4.md#implemented-after-qualification)
cover automatic Vulkan placement, the two-GPU prompt pipeline and the wider IQ3_S expert kernel.

### The catalog and the store

- **The engram is downloaded once.** Today each variant is its own catalog entry with its own files, so the engram (the
  same SHA-256 in 15 variants) would be downloaded again for each. The store can keep a file by its hash and link it
  into each entry, so that changing variant downloads only the new body.
- **The variants as a ladder.** The Set up page shows Qwen4 as one model with a choice of size. The plan recommends the
  largest variant that fits the machine at the chosen context, and names what each choice costs.
  - On one 16 GB GPU, the trade-off is between a smaller file whole on the GPU (UD-IQ2_M) and a larger one with
    experts on the CPU (UD-Q4_K_XL at 19 layers). Measure that trade-off before choosing a default.
- **Quality, to rank the ladder:**
  - KL divergence and perplexity against Q8_0's logits on a fixed text (`llama-perplexity --kl-divergence`, with Q8_0
    as the reference, since BF16 is 113 GB on a 60 GB box);
  - the Assist eval at `high` for each variant offered (§6).
  - These give the default for each machine class.

### Phases

QV2's storage and setup work is in the [built-in model store](../../docs/ai/Built-In-Models.md#unique-files-and-read-only-directories)
and the comparison group on the catalog variants. The recommendation compares download size and fit
at the chosen context. Establish quality and performance defaults separately on the target hardware.

| Phase | Work | Done when |
|---|---|---|
| QV1 | UD-Q6_K_XL and Q8_0: Q8_0 experts on CUDA (MMQ and mat-vec) and in `moe_x86`; the Q8_0 and Q5_1 engrams with `RowCache`; catalog entries; placement measured on the reference box | Both agree with llama.cpp on CUDA, and their decode and prompt are recorded beside UD-Q4_K_XL |
| QV2 | The store keeps files by hash; the Set up page's size ladder, with the plan's recommendation; the quality check (KL divergence, the Assist eval) on the files in use | Changing variant downloads only the body; the defaults for each machine class are recorded here |
| QV3 (done 2026-12-14 on the CPU, CUDA, Vulkan and Metal, IQ1_M with them; GSQ-RCO IQ3_S checked on each, above; open: the CPU's expert-major prompt kernel and NEON forms) | i-quants down to IQ2_XXS (IQ3_XXS, IQ3_S, IQ2_XXS, IQ2_XS, IQ2_S) on CPU, CUDA and Vulkan; IQ4_XS's CUDA decode and MoE paths; Metal with the Metal agent | UD-IQ2_XXS and UD-Q3_K_XL agree with llama.cpp on each device, with speeds recorded |
| QV4 | The NVFP4 spike, on llama.cpp (above): RedHatAI's, kenwaylabs' and IteraCompute's files against UD-Q4_K_XL, UD-IQ4_NL, UD-Q5_K_XL and UD-Q6_K_XL, by KL divergence against Q8_0, the Assist eval and llama-bench | The numbers are here, and the user has decided whether NVFP4 goes on |
| QV5 | Quantized checkpoints straight from safetensors, an objective of its own: compressed-tensors (`nvfp4-pack-quantized`, `float-quantized` FP8) and ModelOpt (NVFP4, FP8, MXFP8, `MIXED_PRECISION` with `hf_quant_config.json`), each tensor's scheme from the config's groups and ignore list, with its scales and global scale, held in a `QTensor` with no file written; Qwen4's Hugging Face tensor names mapped (`weights/hf.rs`); the engram read by row from a safetensors file (`EngramTable` over the tensor's offset, at BF16 or FP8). It serves Qwen's own FP8 release (Qwen/Qwen4-35B-A3B-FP8) as well | A published NVFP4 checkpoint and Qwen's FP8 one load as published, and agree with llama.cpp's run of the converted GGUF |
| QV6 | NVFP4 kernels (if QV4 says go): the type on CPU and CUDA, with Blackwell's FP4 MMA (sm_120a and sm_121a builds) and W4A16 or W4A4 by each tensor's scheme, reading the published layout where that saves a repack; FP8 W8A8 for the formats beside it; Vulkan and Metal for portability | The chosen file runs on the 5070 Ti, agrees within the W4A16 or W4A4 bounds, and its speed against UD-Q4_K_XL is recorded |

**Open.** Which of QV1 to QV6 come before 0.1.0 (the user, 2026-12-13: still weighing how much to fit in). QV4, the
spike, needs no kernels and can run at any time.

**Not recommended by default.** The catalog offers an NVFP4 file only from a reputable quantizer (RedHatAI's is the
candidate) and only if QV4 supports it. Any other file can be added by hand (a model added by hand, `LlmLocalModel`).

## 8. Vision

Part F of [Assist-Upgrades](Assist-Upgrades.md#f-vision-in-the-built-in-qwen4). The tower (2026-12-16) is
`crates/moqui-ml/src/ops/qwen4/vision`; its checks are `tests/qwen4_vision.rs`, and
`testdata/gen/qwen4_vision.*` records llama.cpp's.

### The tower

- The `mmproj` file beside the body (F32 1.8 GB; held at f16 on a GPU, 0.84 GiB). 27 blocks of width 1152 and 16 heads
  over 16 px patches, a 48 by 48 position table interpolated to the image, and a merger that makes one token of the
  decoder's 2048 of each 2 by 2 patches.
- *The image.* PNG, JPEG, GIF (the first frame) or WebP; at most 20 MB, 64 megapixels, 30,000 px a side and 512 MiB of
  memory to read, every copy counted, all known from its headers before it is decoded; and 1 GiB for all the images a
  process reads at once, which one waits for at most 10 s. A file that is cut, or whose inner frame is larger than its
  header says, is refused. Upright by its EXIF orientation, and white where it is transparent; llama.cpp's command line
  does neither. The size and the pixels are llama.cpp's: the same grid for 20,023 sizes, the same pixels to the bit.
- *How many tokens.* 8 to 2,116 by default, as llama.cpp: a 1920 by 1080 screenshot is whole at 2,040, and a 4K one is
  halved. `ImageLimits` can ask for up to 4,096. The publisher's own limits for this model are in no file here (the
  nearest, Qwen3.5-4B's processor, has 64 to 16,384), so llama.cpp's stand.
- *The identity* of an encoded image is a SHA-256 over its prepared pixels, their size, the `mmproj` file's SHA-256 and the
  dtype the tower is held at.
- *Whose tower it is.* Qwen3.6-35B-A3B's has the same file name, shape and width, so `Tower::check_body` compares the
  names and widths in the two files.

### Against the reference

llama.cpp 08c00f2 on the CPU, part by part, and the published arithmetic in f64. "Relative" is the root mean square of the
differences over that of the values, on a 640 by 480 image (300 tokens).

| Part | llama.cpp (CPU) from f64 | Ours at f32 from f64 | Ours on CUDA, f16 held, from f64 |
|---|---:|---:|---:|
| pixels | same | same | same |
| patch embedding | 1.5e-4 | 4.1e-7 | 4.1e-7 |
| block 0 | 2.0e-4 | 5.7e-7 | 7.5e-5 |
| block 13 | 9.7e-4 | 2.6e-6 | 6.2e-4 |
| block 26 | 3.8e-3 | 6.9e-6 | 1.9e-3 |
| output | 1.0e-2 | 8.0e-6 | 2.0e-3 |

- The CPU and CUDA agree with each other, and with f64, to 1e-5 at f32. llama.cpp rounds the pixels to f16 for the
  patch embedding: with them rounded so, f64 gives its patches to 7e-7. Its blocks add about as much again.
- The output's difference is mostly the merger's GELU: the published model's is the exact one, and llama.cpp's the tanh
  form. Ours is the published one. With the tanh form llama.cpp's output is within 2.3e-3 of f64's.
- *What f16 costs.* With every product at f16 the output was 6.3e-3 from f64 here and 2.3e-2 on a page of 9 px text,
  where one token of 608 came out with a cosine of 0.85 (llama.cpp's CUDA run: 7.5e-3 and 2.7e-2, the same token at
  0.76). That token's patch is on the edge of becoming one of the few with very large values, between blocks 12 and 19, so
  any noise there grows; no one operation is its cause. The weights lose 3e-8 at f16. The noise is the rounding of
  the products, and attention, its projections and the feed-forward each give a share of it.
- So only attention is at f16, and every other product widens its matrix and runs at f32. Over 14 images and 13,480
  tokens, against f32:

  | | Cosine below 0.99 | Below 0.999 | Least | Relative | 1080p, 5070 Ti |
  |---|---:|---:|---:|---:|---:|
  | All at f16 | 3 | 39 | 0.85 | 3.2e-3 to 2.3e-2 | 763 ms |
  | Attention alone at f16 (this) | 0 | 6 | 0.993 | 1.7e-3 to 5.2e-3 | 993 ms |
  | All at f32, f16 held | 0 | 0 | 1 - 2e-7 | to 1.8e-5 | 2.0 s |

  The merger alone at f32, or the softmax, or the keys about their mean, did not do it. Over 118 images, most of them
  screenshots (117,107 tokens): one token below 0.99 (0.970), 43 below 0.999, relative 1.3e-3 to 9.8e-3.

### Time and memory

As above on CUDA, f32 on the CPU (12 threads), the weights in memory. "Free" is the least the GPU must have free beyond
the weights for the encoding to succeed, found by filling it up; the peaks seen by sampling are lower. llama.cpp's times
are on the 5070 Ti with flash attention, and without it.

| Image | Tokens | 5070 Ti | 5060 Ti | CPU | llama.cpp, 5070 Ti | llama.cpp, CPU | Free | `Tower::room` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 640 by 480 | 300 | 74 ms | 150 ms | 2.0 s | 34 / 54 ms | 1.2 s | 160 MiB | 331 MiB |
| 1280 by 800 | 1,000 | 330 ms | 638 ms | 7.2 s | 145 / 277 ms | 7.3 s | 296 MiB | 506 MiB |
| 1920 by 1080 | 2,040 | 1.0 s | 1.8 s | 25-27 s | 382 / 877 ms | 25.8 s | 584 MiB | 766 MiB |
| the default limit | 2,116 | 1.0 s | 1.8 s | not run | 397 / 912 ms | 33.9 s | 592 MiB | 785 MiB |
| the highest limit | 4,096 | 3.5 s | 6.3 s | not run | not run | not run | 1,000 MiB | 1,280 MiB |

The last two rows' times are a 3840 by 2160 image's, at 2,074 and 4,080 tokens.

- Preparing an image takes 1 to 25 ms.
- Attention runs 32 million scores at a time (257 queries of a 1080p image's 8,160 patches) and on the CPU 64 queries of
  a head at a time, a task each, which was twice as fast as whole heads.
- What is left on CUDA is attention without a matrix of scores (flash attention), most of a large image's time; with its
  scores summed at f32 it would also take the rest of f16's error. Candle has it on Vulkan (`sdpa_prefill`) and not on CUDA.
- *Vulkan* (the 5070 Ti) agrees as CUDA does, at f32 and f16: 2.2 s for 1920 by 1080 and 1.4 GiB beyond the
  weights; it frees dropped tensors only when waited for, so the tower waits after each step.
- *Metal* (M1 Pro, 2026-12-19). With f16 attention, block 26 exceeded the `agrees_with_llama_cpp` relative
  error limit of 8e-3 on both the F16 and F32 projectors (8.1e-3 and 8.3e-3). Keeping the weights at f16
  and computing attention at f32 brought both to 4.5e-3. Both files passed at both storage precisions.
  At f16 storage the step holds 16 million scores instead of 32 million to keep the same byte budget.
  On the reference image and the browser worker's test page (549 tokens), f16 and f32 storage gave
  embeddings within 4.4e-6 relative error of each other.

### Where to keep it (measured for F5)

| | 5070 Ti | 5060 Ti (gen3 x4) |
|---|---:|---:|
| Load from the page cache, the first time (with the file's SHA-256) | 0.8-1.9 s | 1.2-1.6 s |
| Load again | 0.4-0.8 s | 0.8 s |
| Copy the weights from the host's memory | 39 ms | 253 ms |
| Most memory during a load | 1.13 GiB | 1.13 GiB |

Recommended: kept on the second GPU, with 1.6 GiB set aside for it there: `Tower::bytes` (0.84) and `Tower::room` of the
most tokens allowed (0.77 at the default limit, a third more than was found to be enough; 1.25 at the highest). Loading
it for each image needs the same room at that moment, so letting it go gives the decoder nothing it can plan on, and adds
0.8 s to an image's 1.8. With one GPU, where 1.6 GiB is three layers' experts, keep the weights in the host's memory at
f16 and copy them up for an image.

### The tower beside the decoder

The plan places the decoder as it does without a tower, and then the tower in what is left (`Plan::with_vision`), so no
text reply gives anything up for an image that may never come. It is kept on the second GPU where 1.6 GiB is free there
(the weights and `Tower::room` for 2,116 tokens), else on the first, else held at f16 in RAM and copied up for each image,
else on the CPU. Measured on 2026-12-16 with UD-Q4_K_XL at 131,072 tokens, two drafts, greedy, the best of four replies of
200 tokens, in two runs (`sees_through_the_script_on_gpu` of `tests/qwen4_images.rs`); the image is a 1440 by 900 screenshot
(1,260 tokens):

| | Two GPUs, no tower | Two GPUs, tower on the second | One GPU, no tower | One GPU, tower in RAM |
|---|---:|---:|---:|---:|
| Layers on the second GPU / experts in RAM | 21 / 0 | 21 / 0 | 0 / 25 | 0 / 25, then 27 |
| Text before an image, tokens/s | 114.5, 114.4 | 114.4, 114.4 | 70.4, 70.5 | 70.2, 69.4 |
| Text after it | | 114.2, 114.4 | | 58.2, 57.5 |
| First token of the first image's reply | | 1.4 s | | 4.1 s |
| First token of a later one's | | 1.3 s | | 1.6 s |

- On one GPU the decoder leaves nothing free, so the first image moves the experts of two layers to RAM, for as long as the
  model is loaded: 17% fewer tokens a second, about 8% a layer. Taken at load it would cost every text reply that. Moved
  back after each image, text would keep its speed and each image would take the 2.5 s again: not done.
- An image's embeddings wait in RAM and go up with the piece of the prompt that has them, inside the decoder's working area,
  so the plan needs no more room for them on a GPU.
- The helper in its sandbox (`serve`), both GPUs: that screenshot by `image_url` with a question on the small text of a
  panel, answered right in 3.5 s; the same in a tool's result, 2.0 s.
- On Metal (M1 Pro, 32 GiB, 2026-12-19) the desktop build's helper served GSQ-RCO-IQ3_S with the F16
  projector. Two `image_url` questions about `vision_small.png` returned order 100245 and quantity 77 for
  Item 004. The GPU text check also matched llama.cpp's top five on both prompts. A load during the builds
  was refused for lack of memory. The same settings worked when more memory was available.
- Still to run are Vulkan with images, a single GPU where the image moves experts to RAM, and the tower on the
  CPU beside the decoder.
