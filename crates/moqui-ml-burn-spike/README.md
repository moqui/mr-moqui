# moqui-ml-burn-spike

The Burn spike ([plans/Machine-Learning.md §8](../../plans/Machine-Learning.md#8-burn-spike)): Qwen3-Embedding-0.6B's
transformer on candle (moqui-ml's fused layer) and on Burn 0.22, timed and compared on the same weights, and a check
that `ec.ml`'s run-time-ranked tensors can sit on Burn's dispatch backend. Not part of the workspace: its own lockfile,
built and run only by hand.

```sh
cd crates/moqui-ml-burn-spike
cargo build --release --features flex,vulkan,burn-cuda,persist   # burn-cpu (LLVM), candle-cuda (nvcc) as needed
target/release/moqui-ml-burn-spike candle cpu --out ref.f32       # the reference
target/release/moqui-ml-burn-spike burn flex --ref ref.f32         # flex, cpu, cuda, vulkan[:n], vulkan-integrated
target/release/moqui-ml-burn-spike burn cuda --dtype f16 --ref ref.f32
target/release/moqui-ml-burn-spike dyn vulkan:0                    # the run-time rank check
```

Options: `--dtype f32|f16|bf16`, `--batch 5`, `--tokens 253`, `--runs 5`. The model is
`runtime/models/qwen3-embedding-0.6b` (`moqui models fetch qwen3-embedding-0.6b`), or `MOQUI_SPIKE_MODEL`. Each run prints
one `SPIKE {...}` line.
