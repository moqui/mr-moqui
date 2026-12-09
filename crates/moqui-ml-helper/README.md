# moqui-ml-helper

The built-in machine learning engine as a helper process the server starts and supervises
([ML-Helper](../../plans/ML-Helper.md) §2.1, H1, H-4): one [moqui-ml](../moqui-ml/README.md) engine, many sessions,
over its standard input and output in [moqui-ml-proto](../moqui-ml-proto/README.md)'s frames. The server (moqui-llm's
`local::remote`) links no candle or Burn. The protocol is [Ml-Helper](../../docs/interfaces/Ml-Helper.md); the
settings (`ml@helper`, `ml@helper-idle-exit-minutes`) and what happens when it ends are in
[Built-in models](../../docs/ai/Built-In-Models.md#the-helper-process).

- `src/serve.rs`: the helper's life, a library function the binary and the tests run: its hello, the welcome and the
  configure, then the server's messages read on one thread that never waits on a call (an open on a thread of its
  own, each session's calls on its session's thread, every answer through one writer thread and a bounded queue).
- `src/hello.rs`: the devices this build computes on, each GPU opened and probed.
- `src/sandbox.rs`: no core dump; on Linux Landlock to the configure's directories, its own executable and the few
  system files a CPU or GPU stack reads, and a seccomp filter against new sockets
  ([Ml-Helper, The boundary](../../docs/interfaces/Ml-Helper.md#the-boundary)).
- `src/log.rs`: the engine's own log to standard error, which the server keeps.
- `src/main.rs`: the binary; standard output taken aside for the protocol.

## Builds

| Build | Features | Packaged as (H-5) |
| --- | --- | --- |
| CPU (Metal and Accelerate on macOS) | none | `moqui-ml-helper` |
| candle's CUDA | `cuda` (nvcc on the `PATH`, no newer than the driver: [A CUDA build](../../docs/Build-Test.md#a-cuda-build)) | `moqui-ml-helper-cuda` |
| Burn's Vulkan | `burn-vulkan` ([A Burn build](../../docs/Build-Test.md#a-burn-build)) | `moqui-ml-helper-vulkan` |

Every build makes one binary, `moqui-ml-helper` (`target/<profile>/moqui-ml-helper`); packaging gives the GPU builds
their names (plans/ML-Helper.md H-5), which `ml@helper` `auto` looks for beside the server's binary and on the `PATH`.

```sh
cargo build -p moqui-ml-helper                          # the CPU helper, beside target/debug/moqui
PATH=/usr/local/cuda-13.1/bin:$PATH cargo build --release -p moqui-ml-helper --features cuda
cargo build --release -p moqui-ml-helper --features burn-vulkan
```

## Test

```sh
cargo test -p moqui-ml-helper                                       # its loop over pipes, the real engine, tiny weights
cargo build -p moqui-ml-helper && cargo test -p moqui-llm --features ml --test ml_helper   # the binary, killed and restarted
# a GPU build under its sandbox: tiny weights on its device
MOQUI_ML_HELPER=<target>/debug/moqui-ml-helper MOQUI_ML_HELPER_DEVICE=cuda cargo test -p moqui-llm --features ml --test ml_helper
```
