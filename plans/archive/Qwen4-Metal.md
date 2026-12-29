# Qwen4-35B-A3B on Metal (M1 Pro, 32 GB)

> Archived 2026-12-25: built. The draft count that follows acceptance is built since; what is open is in
> [ML-Helper-Initial](../ML-Helper-Initial.md#after-010) and the checks on a Mac in [Testing-Needed](../Testing-Needed.md).

Status 2026-12-12: M0 to M5 are built, and M6's first run is done. Qwen4 runs whole on an M1 Pro's GPU with 64k of
context at fp8, and Assist works on it (`qwen4-iq4` in the dev conf). §"Results" has the numbers, §"What is open" the
rest.

## Context

[Qwen4-Local](Qwen4-Local.md) took Qwen4 from a spike to a catalog model that runs Assist on two CUDA GPUs. On a Mac it
ran only on the CPU: the candle fork's fused ops and `indexed_moe_forward` had no Metal kernels. The goal was to run it
on this Mac's GPU with 64k of context and an fp8 cache, well enough to test Assist here. The file has to be chosen first,
because GPU and system share the same 32 GB.

## Decision: UD-IQ4_NL

Sizes are read from each GGUF's header (Unsloth, the revision the catalog already pins). "Needs" is weights, MTP block,
64k fp8 caches with QSA's keys, state, working area and runtime, by `placement.rs`' own formula.

| File | Body (GB) | Needs (GiB) | Left of 32 (GiB) | Expert types | Kernels to add in candle |
|---|---:|---:|---:|---|---|
| UD-Q4_K_XL | 24.7 | 24.1 | 7.9 | Q4_K, Q5_K, Q6_K | none |
| **UD-IQ4_NL** | 21.6 | **21.2** | 10.8 | IQ4_XS, Q4_K, Q5_K | IQ4_XS, wiring only |
| UD-IQ4_XS | 20.5 | 20.1 | 11.9 | IQ4_XS, Q4_K | the same |
| UD-Q3_K_XL | 19.4 | 19.1 | 12.9 | IQ3_S, IQ4_XS, Q4_K | IQ3_S too, with no CPU type yet |

- **This Mac:** M1 Pro, 14 GPU cores. Metal's working set is 25.0 GiB, its largest buffer 20.1 GB. macOS counted
  21.8 GiB as available when checked, with a cargo build, Chrome and Claude running.
- **Q4_K_XL does not fit in practice.** It is inside Metal's limit by 0.9 GiB, but 2.3 GiB over what was available, so
  it would swap once the server and Postgres run too.
- **UD-IQ4_NL fits, with little to spare while other apps are open.** Its dense weights are the same types as
  Q4_K_XL's, and the Linux box can cross-check it. f16 at 64k (21.9 GiB) also fits, so fp8 does not block bring-up.
- **Fallback: UD-IQ4_XS.** It needs no more kernels and the same engram file. 3 bit is the last resort, since it needs a
  new quantization on both the CPU and Metal.
- The kernels for IQ4_XS are already in candle's `quantized.metal` (`mul_mv`, `mul_mm`, `mul_mv_id`, `mul_mm_id`);
  only the dtype mapping refused them.

**Download (33.1 GB, 423 GB free), into `runtime/models/qwen4-35b-a3b-ud-iq4_nl/`**, from
`unsloth/Qwen4-35B-A3B-GGUF` at `3260a77d`, under `UD-IQ4_NL/`:

| File | Bytes | SHA-256 |
|---|---:|---|
| `Qwen4-35B-A3B-UD-IQ4_NL-00001-of-00002.gguf` | 21,581,766,752 | `4bf992f33edca0846495fd2ca4cf2ebd1bebca039447bebeb0d990d816b6d119` |
| `Qwen4-35B-A3B-UD-IQ4_NL-00002-of-00002.gguf` (engram) | 11,520,258,240 | `419b93856e79a6f2338160d98d3b6b75042c57786af92c3010405b7b808dc4b4` |

## Results (M1 Pro, 14 GPU cores, 32 GB; llama.cpp e43fe3b on the same file)

| | Ours | llama.cpp |
|---|---:|---:|
| Prompt, 512 tokens | 333-367 tok/s | - |
| Prompt, 3,000 tokens | 280-286 tok/s | 289 |
| Prompt, 12,000 tokens | 254 tok/s | 284 |
| Prompt, 60,000 tokens | 205 tok/s (fp8) | 241 (f16) |
| Decode | 28-29 tok/s | 24-26 |
| Decode, 2 drafts | 31 tok/s | 36-38 |

- **Memory.** 64k at fp8 takes 20.5 GiB, 21.1 with the MTP block; the plan's numbers match what Metal counts, and its
  constants from the CUDA box hold. A 60,000-token prompt swapped nothing with no server up. Beside the test server and
  Postgres about 2 GB of other programs' pages went to swap, and the tasks ran on. llama.cpp has no fp8 cache for this
  model; at f16 it swapped 90 MB.
- **Mapped weights (2026-12-13; [Candle-Upstream](Candle-Upstream.md) B).** The GPU reads the file's own pages. The
  load takes 1.1 s from the page cache against 6.6 to 8, the process holds 0.9 to 1.9 GB of its own against 21 to 24,
  and prompts, decode and agreement are the same. The weights still need their 19 GB of RAM while the model runs: they
  are the page cache's, which keeps them after the process is gone.
- **Agreement.** The first step's top 5 log probabilities within 0.001 of llama.cpp's on one short prompt and 0.12 on
  the other; its 32 tokens after 3,000 within 0.04 on average at fp8, after 12,000 within 0.10. A code word at about
  token 1,500 comes back exactly after 60,000.
- **Drafting** gains a tenth where most drafts are kept (reasoning, code) and loses a third on prose (a third kept: 17
  against 28 tok/s), so the catalog entry drafts none, which also saves 0.6 GiB.

## What was built

- **The candle fork** (`main`, merged with upstream's own Metal experts, #4068):
  - `fused.metal` and `call_fused`: the 18 fused ops on Metal, each tested against the CPU's;
  - IQ4 products and loading (the GGUF reader refused IQ4 on every device), fp8 casts and copies;
  - a prompt's experts grouped by expert once a layer (`moe_grouped_forward`): 74 to 353 tok/s at 512 tokens;
  - kernels by shape: `kernel_mul_mv_seg` for short and few wide rows, `kernel_mul_mm_few` for 2 to 8 inputs, 8
    simdgroups for `hc_norm` and `add_gated` on a few rows: decode 23 to 28 tok/s.
- **Found on the way, in candle:** a quantized product of several rows read its input from the storage's start, not a
  view's offset; empty tensors failed to upload or dispatch; a device dropped with work still encoding aborted the
  process; the fork's `main` did not compile for Metal after upstream's merge.
- **moqui-ml:** `Plan::shared` (the GPU's memory is the system's: the whole model or a refusal with the numbers), the
  grouped experts and the sampler's `top_k` on Metal, and the `*_on_gpu` tests, which take their device and file from
  the environment.

**What limits decode now.** A token is 34 ms of kernels. The large Q8_0 products are 14 of them, at about 165 GB/s, the
memory's speed. The experts' (8 ms) are held by unpacking their weights. Tried and dropped: unrolling by hand (the
compiler does), longer threadgroups (slower), unpacking by 4-wide byte vectors (twice as slow), and more commands a
buffer (no change).

## Assist (M6)

The tools component's 26 tasks once each with thinking off (`--llm-profile qwen4-iq4 --reasoning none`): 22 passed,
0.85, where UD-Q4_K_XL's baseline over 3 runs is 0.72. One run is too few to rank the files by; it shows the port and
the 4 bit file do the work. Most tasks take 25 to 60 s.

- Failed: "what can you do" (never passed by the baseline either), "a record that is not there" and "headless answer
  from data" (both went on searching, 64 and 81 calls, until the run's 300 s), and "unknown tool recovery" (the wrong
  screen; 3 of 3 when run again).
- "Page on before answering" was cut off by the shell's time limit and passed when run again alone; it is counted so.

In the browser (the dev server with `moqui_conf__llm_facade__default_model=qwen4-iq4`, the drawer's tier at Balanced):
"show me the open tasks assigned to John Doe, and tell me which is due first" opened the Tasks screen on the assigned
list and answered from its data in 6 steps, 135 s with the files' first hash check and the load; a follow-up took 7 s.
The drawer's Fast tier is the conf's `claude-haiku`, not this model.

**A shared opening (2026-12-12; [Qwen4-Local](Qwen4-Local.md) §6).** A new conversation goes on from where its prompt
parts from the user's earlier ones, so it runs about 650 tokens of its first 5,340 rather than all. With the same system
message, a first token in 0.6 s against 20.4 s. Through Assist the prompts part at the skill catalog, which goes by the
first question, 4,697 tokens in: nine different tasks in a row had 0 cached on the first three and 4,697 on the rest,
and the same short task took 8 s against 25. It does not change the work: three tasks, 6 runs each, passed 13 of 18 with
it and 12 of 18 without.

## What is open

- **Assist at `low` and higher efforts**, and 3 runs a task for a baseline file.
- **A draft count that follows the acceptance** (Qwen4-Local §6): without it drafting does not pay here.
- **Prompt attention past 2,048 positions** runs a token at a time; as tiles over a group's blocks, as on CUDA, it would
  bring the long prompts nearer the short ones' speed.
- Left out: 128k or more, vision. 3 bit runs since 2026-12-14 ([Qwen4-Local](Qwen4-Local.md) §7).

