# Machine learning helper protocol

The server runs the built-in machine learning engine in a **helper**: `moqui-ml-helper`, a program of mr-moqui's own
(CC0, `crates/moqui-ml-helper`) that links the engine (moqui-ml on candle, Burn in its Vulkan build) and speaks
length-prefixed frames to the server over its standard input and output ([plans/ML-Helper.md](../../plans/ML-Helper.md)
§2.1, H1, H-4). One engine per helper, many sessions over the one connection. The protocol is `moqui_ml_proto`, which
both sides link, so the types have one source; the engine's own types convert to and from it in `moqui_ml::wire`. The
server's side is moqui-llm's `local::remote` ([the server's side](#the-servers-side)); what an operator sets is in
[Built-in models, The helper process](../ai/Built-In-Models.md#the-helper-process).

Contents: [the boundary](#the-boundary) · [framing](#framing) · [versions](#versions) · [calls](#calls) ·
[messages](#messages) · [samples](#samples) · [errors and the end](#errors-and-the-end) ·
[the server's side](#the-servers-side) · [code and tests](#code-and-tests)

## The boundary

- **The server links no candle or Burn.** Its `ml` feature is the protocol and moqui-helper's supervisor;
  `scripts/check-packages.sh` checks that the packages' trees hold no candle, Burn or gemm. The desktop and Android apps
  keep the engine in their own process (`moqui_client::speech`).
- **The helper reads models and scripts, and writes only its caches.** Once configured, before its first session, it
  holds itself with Landlock (Linux) to reading the models, the components' script libraries and model scripts and the
  system's files a GPU driver needs, and to writing its kernel cache and the spill directory; no TCP. It writes no core
  dump. It has no database access, no credentials and no network: a download is the server's.
- **Found** by `ml@helper`: `auto` takes the CUDA build (`moqui-ml-helper-cuda`), then the Vulkan build
  (`moqui-ml-helper-vulkan`), when one is installed and its hello reports a working GPU of its kind, else
  `moqui-ml-helper`; each beside the server's executable, then on the `PATH` (`moqui_helper::lookup`). Any other value
  is a program used as it is.

## Framing

A frame is an 8-byte prefix (the header's length and the payload's, each a little-endian u32), a JSON header of at most
16 MiB, and a raw payload of at most 64 MiB (`moqui_ml_proto::frame`). A frame over a limit is refused before a byte
of it is written or read; a stream that ends inside a frame is an error, one that ends between frames is the end. The
helper's standard output is taken aside for the frames and pointed at its standard error, so a library's print does not
break one. The supervisor reads the helper's output as bytes (`Framing::Bytes`) and frames them as they come.

## Versions

- **The helper speaks first: its `hello`**, its protocol versions (lowest, highest), its version, the tensor engine its
  GPU runs on (an open name), what it was built with, the devices it computes on (the CPU first, then each GPU it
  opened and probed, with its name and memory where known) and the host's memory.
- **The server reads the versions first** (`read_hello`: their place is the same in every version), so a helper of
  another version is refused for its versions however the rest of its hello changed: the server answers `refused` with
  why, says it in its log, and does not use that program until the backoff's longest wait; the helper exits with code
  2. Otherwise the server answers `welcome` with the version agreed (the highest both speak), which the helper checks is
  one of its own, then `configure`.
- **The version is 1.** A new device or engine name reads (kept as it came, passed over by a server that does not know
  it); a changed message is a new version.

## Calls

- **The server numbers each request** (`call`); every chunk, the answer and a `cancel` of it carry the number. A
  session's messages carry its id (`session`) too.
- **`open`** (a model spec, the caller, the options every call gets as defaults, the bounds: the most it may wait in
  the engine's queue and the conversation it is for) answers `opened` with the new session's id in `session`, or
  `failed`. A `cancel` of an open's call gives up its wait (the engine's `give_up`): it answers `failed` busy.
- **`call`** on a session (a request, its deadline) answers its `chunk`s (speech frames, tokens) as they come, then
  `done` or `failed`. A session's calls run in the order they came, one at a time. A `cancel` stops the call (and any
  before it on the session); with `ask` it asks the script to stop and interrupts nothing, so a chat ends with its
  answer and its kept cache. A cancel that comes before its call started stops it as it starts.
- **`close`** lets the session go: what it runs is stopped, a call it has not started answers `failed` closed, and the
  engine keeps the model loaded for the next caller.
- **`ask_fit`** (a model, its need) answers `fit`; **`unload`** (a model) answers `unloaded` with how many sessions
  went; **`ask_status`** answers `status` (the models loaded, the callers waiting by mode, the memory, the devices).
- **`shutdown`**, or the end of its input, shuts the engine down (sessions stopped, their threads waited for, bounded)
  and the helper exits 0.

## Messages

| Body | From | Carries |
| --- | --- | --- |
| `hello` | helper | versions, version, engine, built with, devices, memory |
| `welcome` / `refused` | server | the version agreed / why |
| `configure` | server, once | the engine's settings (`ml@*` and the engine's own bounds), the lib and script directories, the kernel cache, the spill directory |
| `open` → `opened` | server → helper | spec, caller, options, bounds → the session's id |
| `call` → `chunk`…, `done` / `failed` | server → helper | request, deadline → frames, tokens; the response or the error |
| `cancel` (`ask`) | server | the call it stops |
| `close` | server | the session |
| `ask_fit` → `fit` | server → helper | model, need → `fits`, `tight`, `too-large` |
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
- **The engine's errors** cross as `failed`: config, busy, admission (with the numbers), load, script, interrupted,
  panic, contract, closed, each naming the model and the mode, said on the server as the engine says them.
- **The helper's end** fails every call in flight on the server (closed, with the helper's last log lines) and closes
  every session it held; the supervisor starts it again with backoff.

## The server's side

moqui-llm's `local::remote` (feature `ml`; `crates/moqui-llm/src/local/remote/`): `RemoteEngine` has the surface the
facade's `BuiltIn` used of the engine (open a session within its bounds, a session's calls streamed and stopped, a
model's fit, what is loaded and waiting, unload, shut down).

- **Started at need**, at the first open, under moqui-helper's supervisor (`link.rs`, the protocol's layer): the
  scrubbed environment, its own process group, the input written through a bounded queue, the standard error kept as
  its log; started again with backoff (half a second, doubling to 30 s) when it ends. A helper not installed, refused
  or ended before its hello makes each open answer why at once.
- **The heartbeat**: a status asked every 10 s while it runs; three in a row unanswered take it as hung, and it is
  killed. Every message of the helper counts as an answer. A stream out of step kills it too.
- **Generations**: each end of the helper starts a new generation; a session of an earlier one answers each call
  closed and is not closed again. An `opened` whose caller gave up is closed at once.
- **Idle exit**: `ml@helper-idle-exit-minutes` after the last session was let go and the last call answered, the
  helper is told to shut down and stopped; the next open starts another.
- **The Built-in page and `moqui models hardware`** read the helper's hello (`hardware_of`); `moqui models hardware`
  starts the chosen helper to read it (`probe`).

## Code and tests

- `crates/moqui-ml-proto` (the frames and messages; `cargo test -p moqui-ml-proto`), `crates/moqui-ml/src/wire.rs`
  (the conversions; `cargo test -p moqui-ml --lib wire`).
- `crates/moqui-ml-helper` (the helper: `src/serve.rs` the loop, `src/hello.rs`, `src/sandbox.rs`, `src/log.rs`;
  `cargo test -p moqui-ml-helper` drives its loop over pipes with the real engine on tiny weights).
- `crates/moqui-llm/src/local/remote` (the server's side; `cargo test -p moqui-llm --features ml --lib local::` runs
  the facade's engine tests through the helper's loop in the test's own process), and `crates/moqui-llm/tests/
  ml_helper.rs` (the built binary: every mode, a cancel, a kill and the start again; `cargo build -p moqui-ml-helper`
  first, which `cargo test --workspace` does).
