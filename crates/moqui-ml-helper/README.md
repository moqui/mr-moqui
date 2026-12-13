# moqui-ml-helper

The built-in machine learning engine as a helper process the server starts and supervises
([ML-Helper](../../plans/archive/ML-Helper.md) §2.1, H1, H-4): one [moqui-ml](../moqui-ml/README.md) engine, many
sessions, over its standard input and output in [moqui-ml-proto](../moqui-ml-proto/README.md)'s frames. The server
(moqui-llm's
`local::remote`) links no candle or Burn. The protocol is [Ml-Helper](../../docs/interfaces/Ml-Helper.md); the
settings (`ml@helper`, `ml@helper-idle-exit-minutes`) and what happens when it ends are in
[Built-in models](../../docs/ai/Built-In-Models.md#the-helper-process).

- `src/serve.rs`: the helper's life, a library function the binary and the tests run: its hello, the welcome and the
  configure, then the server's messages read on one thread that never waits on a call (an open on a thread of its
  own, each session's calls on its session's thread, every answer through one writer thread and a bounded queue).
- `src/hello.rs`: the devices this build computes on, each GPU opened and probed, its memory as admission measures it
  (the status measures it again), and an integrated GPU's probe against the CPU, said in the status once the engine is
  ready ([Built-in models, Devices and `auto`](../../docs/ai/Built-In-Models.md#devices-and-auto)).
- `src/sandbox.rs`: no core dump; on Linux Landlock to the configure's directories, its own executable and the few
  system files a CPU or GPU stack reads, and a seccomp filter against new sockets
  ([Ml-Helper, The boundary](../../docs/interfaces/Ml-Helper.md#the-boundary)).
- `src/log.rs`: the engine's own log to standard error, which the server keeps.
- `src/main.rs`: the binary; standard output taken aside for the protocol.
- `src/api/`: the serve mode, `moqui-ml-helper serve --listen <addr:port> [--config <file>] [--keys <file>]
  [--tls-cert <pem> --tls-key <pem>] [--allow-unconfined]`: OpenAI's API over HTTP from this engine (moqui-ml-api's
  reading and writing), for a server on another machine ([Ml-Helper, Serve
  mode](../../docs/interfaces/Ml-Helper.md#serve-mode), [Candle-Vulkan](../../plans/Candle-Vulkan.md) §6).
- `src/standalone/`: the helper with no server
  ([Ml-Helper, Standalone](../../docs/interfaces/Ml-Helper.md#standalone)): its settings (a TOML `--config` and flags
  such as `--models` and `--model`), the framework's model scripts and catalog carried in the binary (`build.rs` lists
  `runtime/components/base/framework/ml`), written out to a private copy in the user's cache and pinned to their
  hashes, and `moqui-ml-helper pull <model>` and `list`, the store's downloads (moqui-ml-meta's, the server's too)
  over reqwest. `pull` runs unconfined; `serve` never downloads.

```sh
moqui-ml-helper pull qwen3-4b-q4_k_m --models /srv/models          # resumed, SHA-256 checked
moqui-ml-helper serve --listen 127.0.0.1:8090 --models /srv/models --model qwen3-4b-q4_k_m
moqui-ml-helper list --verify --models /srv/models
```

## Builds

| Build | Features | Installed as | `./moq build` |
| --- | --- | --- | --- |
| Default: the CPU, with candle's Vulkan where `glslc` is (Metal and Accelerate on macOS) | `vulkan` where `glslc` is found, else none | `moqui-ml-helper` | always, for a package with `ml` |
| candle's CUDA | `cuda` ([A CUDA build](../../docs/Build-Test.md#a-cuda-build)) | `moqui-ml-helper-cuda` | `--ml-helper cuda` |
| Burn's engine, a developer's option | `burn`, `burn-vulkan`, `burn-cuda`, `burn-metal` ([A Burn build](../../docs/Build-Test.md#a-burn-build)) | named in `ml@helper` | no |

Every build makes one binary, `moqui-ml-helper`, which `./moq build` puts beside moqui under its name. Without `glslc`
(`GLSLC`, then the `PATH`) `./moq build` warns, naming the package to install, and builds the default helper without
Vulkan. Where each is
built, what the packages carry, sizes and what each needs at run time:
[Build-Test, The ML helpers](../../docs/Build-Test.md#the-ml-helpers), with the downloads `./moq archive
--ml-helper-downloads` writes of each (the binary, `helper.sample.toml` as `helper.toml`, a README, the licence and the
notices; a test reads the sample as it is and with every setting set); installing one and how the server chooses:
[Built-in models, The helper process](../../docs/ai/Built-In-Models.md#the-helper-process). Its hello carries its
version and the commit it was built from (`build.rs`), which the server compares with its own.

```sh
./moq build                                             # moqui and the default helper (Vulkan where glslc is), target/release
PATH=/usr/local/cuda-13.1/bin:$PATH ./moq build --ml-helper cuda   # and moqui-ml-helper-cuda beside them
cargo build -p moqui-ml-helper                          # the CPU helper alone, beside target/debug/moqui
cargo build -p moqui-ml-helper --features vulkan        # with candle's Vulkan (needs glslc)
cargo build -p moqui-ml-helper --features burn-vulkan   # Burn's Vulkan, a developer's option
```

## Test

```sh
cargo test -p moqui-ml-helper                                       # the loop, serve and standalone, tiny weights
cargo build -p moqui-ml-helper && cargo test -p moqui-llm --features ml --test ml_helper   # the binary, killed and restarted
# a GPU build under its sandbox: tiny weights on its device
MOQUI_ML_HELPER=<target>/debug/moqui-ml-helper MOQUI_ML_HELPER_DEVICE=cuda cargo test -p moqui-llm --features ml --test ml_helper
MOQUI_ML_HELPER=<target>/debug/moqui-ml-helper MOQUI_ML_HELPER_DEVICE=vulkan cargo test -p moqui-llm --features ml --test ml_helper
MOQUI_ML_HELPER_DEVICE=metal cargo test -p moqui-llm --features ml --test ml_helper   # on a Mac, the plain build's Metal
```
