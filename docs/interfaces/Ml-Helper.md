# Machine learning helper protocol

The server runs the built-in machine learning engine in a **helper**: `moqui-ml-helper`, a program of mr-moqui's own
(CC0, `crates/moqui-ml-helper`) that links the engine (moqui-ml on candle, with Burn too in its Vulkan build) and speaks
length-prefixed frames to the server over its standard input and output
([plans/archive/ML-Helper.md](../../plans/archive/ML-Helper.md) §2.1, H1, H-4). One engine per helper, many sessions
over the one connection. The protocol is `moqui_ml_proto`, which both sides link, so the types have one source; the
engine's own types convert to and from it in `moqui_ml::wire`. The server's side is moqui-llm's `local::remote` ([the
server's side](#the-servers-side)); what an operator sets is in [Built-in models, The helper
process](../ai/Built-In-Models.md#the-helper-process).

Contents: [the boundary](#the-boundary) · [framing](#framing) · [versions](#versions) · [calls](#calls) ·
[messages](#messages) · [samples](#samples) · [errors and the end](#errors-and-the-end) ·
[the server's side](#the-servers-side) · [code and tests](#code-and-tests)

## The boundary

- **The server links no candle or Burn.** Its `ml` feature is the protocol and moqui-helper's supervisor;
  `scripts/check-packages.sh` checks that the packages' trees hold no candle, Burn or gemm. The desktop and Android apps
  keep the engine in their own process (`moqui_client::speech`).
- **The helper reads models and scripts, and writes only its caches** (`src/sandbox.rs`). Once configured, before
  its first session, it holds every one of its threads with Landlock (Linux) to:
  - **reading**, never executing: the models (`ml@models-location`, `ml@model-roots`, and each catalog model's own
    files location, `LlmLocalModel.filesLocation`, resolved and checked by the server, each kept only while it still
    resolves to itself), the components' script libraries and model scripts, its own executable file (not the
    directory it is in), the system's libraries (`/usr`,
    `/lib`, `/lib64`, `/lib32`), a few files of `/etc` (the dynamic linker's `ld.so.*`, `localtime`, and the GPU
    drivers' `nvidia`, `vulkan`, `glvnd`, `OpenCL`, `drirc`), its own `/proc/self`, `/proc`'s `cpuinfo`, `meminfo`,
    `stat`, `devices`, `driver/` and two `sys/vm` values, and `/sys`'s `devices`, `bus`, `class`, `dev`, `module` and
    `fs/cgroup`;
  - **writing** its kernel cache (the models location's `.kernels`, on Burn) and the spill directory (the runtime's
    `tmp/ml-helper`), never executing from them;
  - **the devices** `/dev/null`, `/dev/zero`, `/dev/full`, `/dev/urandom`, `/dev/random` and the GPUs' (`/dev/nvidia*`,
    `/dev/dri`, `/dev/kfd`), read, written and given ioctls.

  So it cannot read the runtime beside the server's binary (`.env`, `conf/`, `db/seal.json`, a database's files), the
  rest of `/etc` (`/etc/moqui`), `/opt` or a home directory, nor another process's `/proc` (the server's `environ`,
  with its `moqui_conf__` settings). It cannot connect or bind TCP, reach an abstract Unix socket or signal a process
  outside itself (Landlock's scopes), and a seccomp filter refuses every new socket (`socket` and `io_uring_setup`), so
  it cannot reach a pathname Unix socket (a local Postgres's) or send UDP; on a kernel with Landlock's ABI 9 Landlock
  refuses a pathname Unix socket too. It writes no core dump. What stays in its reach: the system's libraries and the
  device and system tables above, which every local user can read; what its configure names; and the GPU drivers'
  state and sockets it opened at its hello, before it was held. The directories are its configure's and Landlock cannot
  be widened, so a change of the files locations stops the running helper, and the next is configured with them
  ([Built-In-Models, Where a model's files are](../ai/Built-In-Models.md#where-a-models-files-are)). On a kernel
  without Landlock or seccomp, or on macOS, it reads what its user may: each limit not there is said in its log. A
  download is the server's.
- **Found** by `ml@helper`: `auto` takes a GPU build when one is installed and its hello reports a working GPU of its
  kind: the CUDA build (`moqui-ml-helper-cuda`, candle's), then the Vulkan build (`moqui-ml-helper-vulkan`, Burn's) for
  a GPU its hello says is not integrated, else `moqui-ml-helper`. With `ml@engine` `auto` (the default) the helper
  runs each session on the engine its device needs, so the Vulkan build's CPU sessions are candle's
  (plans/archive/ML-Helper.md H7; a Vulkan build of protocol version 1, from before, is not taken); with `ml@engine`
  `candle` or `burn` only a build whose GPU runs on that engine is taken (a Burn CUDA build packaged under the CUDA name
  serves `burn`; the Vulkan build is never tried for candle, whose sessions would leave its GPU unused). Each is looked
  for beside the server's executable, then on the `PATH` (`moqui_helper::lookup`). A name is looked for in the same
  places; a path is used as it is. The choice is made once for the engine, on a thread of its own, and said in the log.

## Framing

A frame is an 8-byte prefix (the header's length and the payload's, each a little-endian u32), a JSON header of at most
16 MiB, and a raw payload of at most 64 MiB (`moqui_ml_proto::frame`). A frame over a limit is refused before a byte
of it is written or read; a stream that ends inside a frame is an error, one that ends between frames is the end. The
helper's standard output is taken aside for the frames and pointed at its standard error, so a library's print does not
break one. The supervisor reads the helper's output as bytes (`Framing::Bytes`) and frames them as they come.

## Versions

- **The helper speaks first: its `hello`**, its protocol versions (lowest, highest), its version, the source revision
  it was built from (`revision`: the git commit, or `MOQUI_BUILD_REVISION`, as the server's own; left out by a helper
  from before it, which reads as unknown), the tensor engine its GPU runs on (an open name), what it was built with,
  the devices it computes on (the CPU first, then each GPU it opened and probed, with its name, its memory as admission
  measures it and, from H-6, whether it computes in bf16) and the host's memory.
- **The server reads the versions first** (`read_hello`: their place is the same in every version), so a helper of
  another version is refused for its versions however the rest of its hello changed: the server answers `refused` with
  why, says it in its log, and does not use that program until the backoff's longest wait; the helper exits with code
  2. Otherwise the server answers `welcome` with the version agreed (the highest both speak), which the helper checks is
  one of its own, then `configure`. A helper whose version or revision is not the server's (one left from another
  build) is used all the same; the server logs a warning naming both builds and how to rebuild it, once a process.
- **The versions are 1, 2 and 3** (each side speaks each). A new device or engine name reads (kept as it came, passed
  over by a server that does not know it); a changed message or a changed meaning is a new version. Fields and messages
  added within version 1 (H-6: `ask_place`/`placed` and its `note`, a device's `bf16`, an admission refusal's `gpu`;
  `placed`'s `plan`) are optional on both sides. **Version 2** (H-7, plans/archive/ML-Helper.md H7) is a helper that runs each session on
  its device's engine when the configure's `per_device` says so (`ml@engine` `auto`), with a spec's `engine` and a
  device's `integrated`, all optional. At version 1 (a helper from before) the server takes `per_device` as off: every
  session on the configure's engine, a device's engine, GPU and a family's order as before H7, and `ml@helper` `auto`
  does not take a Vulkan helper of version 1 for `ml@engine` `auto` (it would run every session on candle). A helper
  of version 2 with a server of version 1 gets a configure without `per_device`, which means off. **Version 3** is a
  helper that reads the configure's `files_locations` (the catalog models' own files locations) as read roots. One of
  version 2 or 1 ignores them, so the server refuses to open a model whose directory is in one on it, naming the stale
  helper and `./moq build`; a helper of version 3 with a server before it gets a configure without them.

## Calls

- **The server numbers each request** (`call`); every chunk, the answer and a `cancel` of it carry the number. A
  session's messages carry its id (`session`) too.
- **`open`** (a model spec, the caller, the options every call gets as defaults, the bounds: the most it may wait in
  the engine's queue and the conversation it is for) answers `opened` with the new session's id in `session`, or
  `failed`. A `cancel` of an open's call gives up its wait (the engine's `give_up`): it answers `failed` busy.
- **`call`** on a session (a request, its deadline) answers its `chunk`s (speech frames, tokens) as they come, then
  `done` or `failed`. A session's calls run in the order they came, one at a time. A `cancel` stops the call and every
  call of its session before it: the one running now, and each queued one as it starts; with `ask` it asks the script
  to stop and interrupts nothing, so a chat ends with its answer and its kept cache.
- **`close`** lets the session go: what it runs is stopped, a call it has not started answers `failed` closed, and the
  engine keeps the model loaded for the next caller.
- **`ask_fit`** (a model, its need) answers `fit`; **`ask_place`** (a model's spec) answers `placed`: the fit on the
  device the spec would load on, its need there at the dtype it loads at, and that memory's free and total, with a
  `note` of what those figures do not see on one of Burn's GPUs (an estimate blind to other programs since the helper
  started, or no free figure at all), and for a model that places itself (Qwen4) its own `plan` at its settings
  while it is not loaded: the device and its budget, the experts there and in RAM, the first layers on a second GPU,
  the contexts (and whether the plan chose their number) with their caches, or the plan's refusal with its numbers,
  which makes its fit too large (a helper before it answers `error`, and the server asks `ask_fit`);
  **`unload`** (a model) answers `unloaded` with how many sessions went; **`ask_status`** answers `status` (the models
  loaded, the callers waiting by mode, the memory, the devices, each GPU's free memory measured again).
- **A stream is bounded end to end in the helper**: a script's frames and tokens wait for its session's thread at most
  64 at a time (the script's `onFrame`/`onToken` waits for room, a stop, a close or its deadline still ending the wait;
  none is dropped), and that thread waits for room in the writer's data queue, so a server that reads slowly slows the
  script. The server's own side reads every message as it comes into the call's channel.
  These answers, and an `error` for a message not served, go out ahead of the sessions' chunks and answers: a stream
  the server reads slowly does not hold them back, and they are not dropped while it fills the helper's queue.
- **`shutdown`**, or the end of its input, shuts the engine down (sessions stopped, their threads waited for, bounded)
  and the helper exits 0.

## Messages

| Body | From | Carries |
| --- | --- | --- |
| `hello` | helper | versions, version, revision, engine, built with, devices, memory |
| `welcome` / `refused` | server | the version agreed / why |
| `configure` | server, once | engine settings (`ml@*`, `per_device`), script dirs, kernel cache, spill dir |
| `open` → `opened` | server → helper | spec, caller, options, bounds → the session's id |
| `call` → `chunk`…, `done` / `failed` | server → helper | request, deadline → frames, tokens; the response or error |
| `cancel` (`ask`) | server | the call it stops |
| `close` | server | the session |
| `ask_fit` → `fit` | server → helper | model, need → `fits`, `tight`, `too-large` |
| `ask_place` → `placed` | server → helper | spec → fit, device, need, free, total, note, plan |
| `unload` → `unloaded` | server → helper | model → sessions unloaded |
| `ask_status` → `status` | server → helper | loaded, queued, memory, devices |
| `log` | helper | a model script's `ec.logger` line: level, model, text |
| `error` | either | a message not read or not served, with its call when it named one |
| `shutdown` | server | |

The requests, responses, chunks and errors mirror the engine's (`moqui_ml::session`) field for field; enums are
serde's externally tagged form. Numbers cross finite: a NaN as 0, an infinity as the largest finite number of its sign.

## Samples

Samples never cross as JSON numbers. A request's PCM (16 kHz speech to text, as little-endian f32 or i16), a speech
frame (24 kHz f32) and embeddings (f32, with each vector's length in the header) are the frame's payload, described in
the header's `blob`. Past 64 MiB (a whole transcription's input reaches 115 MB) they cross as a new file in the spill
directory, the runtime's `tmp/ml-helper` (made 0700): written without following a link, read only from that
directory, and removed by the reader whether it reads the message or refuses it, and by the sender when the frame was
not written.

## Errors and the end

- **A message not read** (a header that is not a message, a payload that does not match it) is answered `error`, with
  its call when the header named one, and the link goes on; a frame out of step (a prefix over a limit, a stream that
  ended inside a frame) ends it.
- **The engine's errors** cross as `failed`: config, busy, admission (with the numbers, and on a GPU `gpu`: its name
  and free memory), load, script, interrupted,
  panic, contract, closed, each naming the model and the mode, said on the server as the engine says them.
- **The helper's end** fails every call in flight on the server (closed, with the helper's last log lines) and closes
  every session it held; the supervisor starts it again with backoff.

## The server's side

moqui-llm's `local::remote` (feature `ml`; `crates/moqui-llm/src/local/remote/`): `RemoteEngine` has the surface the
facade's `BuiltIn` used of the engine (open a session within its bounds, a session's calls streamed and stopped, a
model's fit, what is loaded and waiting, unload, shut down).

- **Started at need**, at the first open, under moqui-helper's supervisor (`link.rs`, the protocol's layer): the
  scrubbed environment, its own process group, the input written through a bounded queue, the standard error kept as
  its log; started again with backoff (half a second, doubling to 30 s) when it ends. A helper refused or ended before
  its hello makes each open answer why at once. A program not found is not started again by itself: each open answers
  why at once, and the first open a minute later looks for it again. An open waits for the choice of the program (a GPU
  helper probed) no longer than its own wait, and nothing else waits for it.
- **What a caller sees**: a helper not found or refused (or the engine off) is a configuration error, the facade's
  `notBuiltIn`, which a caller does not try again; a helper that ended during a call, was killed as hung or did not
  start in time is `closed`, the facade's `failed`, which a caller may try again, and the helper is started again for
  the next open.
- **The heartbeat**: a status asked every 10 s while it runs; three in a row unanswered take it as hung, and it is
  killed. Every message of the helper counts as an answer. A stream out of step kills it too.
- **Generations**: each end of the helper starts a new generation; a session of an earlier one answers each call
  closed and is not closed again. Every message is sent only to a helper that is ready (after its welcome and
  configure), and a session's only to its own generation, each checked and queued in one step, so none reaches a new
  run before its welcome or a session there of the same number. An `opened` whose caller gave up is closed at once.
- **Stop**: a session's stop is a cancel of its last call, which the helper takes for every call of the session up to
  it: the one running is stopped and those queued behind it stop as they start, as the engine's `Session::stop` does.
- **Idle exit**: `ml@helper-idle-exit-minutes` after the last session was let go and the last call answered, the
  helper is told to shut down and stopped; the next open starts another. A status, a fit or an unload asked meanwhile
  holds the stop off while it waits for its answer, but does not start the idle time again.
- **The Built-in page and `moqui models hardware`** read the helper's hello (`hardware_of`); `moqui models hardware`
  starts the chosen helper to read it (`probe`).

## Code and tests

- `crates/moqui-ml-proto` (the frames and messages; `cargo test -p moqui-ml-proto`), `crates/moqui-ml/src/wire.rs`
  (the conversions; `cargo test -p moqui-ml --lib wire`).
- `crates/moqui-ml-api` (OpenAI's API for the engine's models, no candle: the gateway's reading of requests and
  writing of answers, and `ToolText`, the reading of tool calls from a chat model's text; the helper's serve mode is to
  link it, [Candle-Vulkan](../../plans/Candle-Vulkan.md) §6; `cargo test -p moqui-ml-api`).
- `crates/moqui-ml-helper` (the helper: `src/serve.rs` the loop, `src/hello.rs`, `src/sandbox.rs`, `src/log.rs`;
  `cargo test -p moqui-ml-helper` drives its loop over pipes with the real engine on tiny weights).
- `crates/moqui-llm/src/local/remote` (the server's side; `cargo test -p moqui-llm --features ml --lib local::` runs
  the facade's engine tests through the helper's loop in the test's own process), and `crates/moqui-llm/tests/
  ml_helper.rs` (the built binary: every mode, a cancel, a kill and the start again, a model outside its reach refused
  by its sandbox; `cargo build -p moqui-ml-helper` first, which `cargo test --workspace` does; without one built it
  passes over, and a helper of another version is refused). `MOQUI_ML_HELPER` names a helper built elsewhere, and
  `MOQUI_ML_HELPER_DEVICE` (`cuda`, `vulkan` or `metal`) runs tiny weights on that GPU through a helper of that build,
  under its sandbox (none on macOS), and checks that its hello reports the GPU's free memory as admission reads it
  (candle's CUDA and Metal).
