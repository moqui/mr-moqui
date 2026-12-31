# Machine learning helper protocol

The server runs the built-in machine learning engine in a **helper**: `moqui-ml-helper`, a program of mr-moqui's own
(CC0, `crates/moqui-ml-helper`) that links the engine (moqui-ml on candle) and speaks length-prefixed frames to the
server over its standard input and output ([plans/archive/ML-Helper.md](../../plans/archive/ML-Helper.md) §2.1, H1,
H-4). One engine per helper, many sessions over the one connection. The protocol is `moqui_ml_proto`, which both sides
link, so the types have one source; the engine's own types convert to and from it in `moqui_ml::wire`. The server's side
is moqui-llm's `local::remote` ([the server's side](#the-servers-side)); what an operator sets is in [Built-in models,
The helper process](../ai/Built-In-Models.md#the-helper-process).

Contents: [the boundary](#the-boundary) · [framing](#framing) · [versions](#versions) · [calls](#calls) ·
[messages](#messages) · [samples](#samples) · [errors and the end](#errors-and-the-end) ·
[the server's side](#the-servers-side) · [serve mode](#serve-mode) · [code and tests](#code-and-tests)

## The boundary

- **The server links no candle.** Its `ml` feature is the protocol and moqui-helper's supervisor;
  `scripts/check-packages.sh` checks that the packages' trees hold no candle or gemm. The desktop and Android apps
  keep the engine in their own process (`moqui_client::speech`).
- **The helper reads models and scripts, and writes only its caches** (`src/sandbox.rs`). Once configured, before
  its first session, it holds its process with Landlock (Linux; on a kernel before Landlock's ABI 8 not the threads a GPU
  driver has started by then, which its log, its status and System › LLM › Built-in say) to:
  - **reading**, never executing: the models (`ml@models-location`, `ml@model-roots`, and each catalog model's own
    files location, `LlmLocalModel.filesLocation`, resolved and checked by the server, each kept only while it still
    resolves to itself), the components' script libraries and model scripts, its own executable file (not the
    directory it is in), the system's libraries (`/usr`,
    `/lib`, `/lib64`, `/lib32`), a few files of `/etc` (the dynamic linker's `ld.so.*`, `localtime`, and the GPU
    drivers' `nvidia`, `vulkan`, `glvnd`, `OpenCL`, `drirc`), its own `/proc/self`, `/proc`'s `cpuinfo`, `meminfo`,
    `stat`, `devices`, `driver/` and two `sys/vm` values, and `/sys`'s `devices`, `bus`, `class`, `dev`, `module` and
    `fs/cgroup`;
  - **writing** its kernel cache (the models location's `.kernels`, or [another](../ai/Built-In-Models.md#the-store) where that cannot be written: candle's Vulkan pipeline cache,
    `candle-vulkan-pipelines.bin`, loaded when the engine starts and written at shutdown, and the integrated GPU's
    probe, `device-probe.json`; a CUDA helper only its `cuda` directory, where NVIDIA's driver keeps the kernels it compiles,
    named to it by `CUDA_CACHE_PATH`) and the spill directory (the runtime's `tmp/ml-helper`), never executing from them;
  - **the devices** `/dev/null`, `/dev/zero`, `/dev/full`, `/dev/urandom`, `/dev/random` and the GPUs' (`/dev/nvidia*`,
    `/dev/dri`, `/dev/kfd`), read, written and given ioctls.

  So it cannot read the runtime beside the server's binary (`.env`, `conf/`, `db/seal.json`, a database's files), the
  rest of `/etc` (`/etc/moqui`), `/opt` or a home directory, nor another process's `/proc` (the server's `environ`,
  with its `moqui_conf__` settings). It cannot connect or bind TCP, reach an abstract Unix socket or signal a process
  outside itself (Landlock's scopes), and a seccomp filter refuses every new socket (`socket` and `io_uring_setup`), so
  it cannot reach a pathname Unix socket (a local Postgres's) or send UDP; on a kernel with Landlock's ABI 9 Landlock
  refuses a pathname Unix socket too. It writes no core file, and on Linux it is not dumpable: a program the system
  hands crashes to gets none, and no other process of its user reads its memory. What stays in its reach: the system's
  libraries and the device and system tables above, which every local user can read; what its configure names; and the
  GPU drivers' state and sockets it opened at its hello, before it was held. The directories are its configure's and Landlock cannot
  be widened, so a change of the files locations stops the running helper, and the next is configured with them
  ([Built-In-Models, Where a model's files are](../ai/Built-In-Models.md#where-a-models-files-are)). On a kernel
  without Landlock or seccomp, or on macOS, it reads what its user may: each limit not there is said in its log. A
  download is the server's.
- **Found** by `ml@helper` (plans/archive/Candle-Vulkan.md V6): `auto` takes the CUDA build (`moqui-ml-helper-cuda`,
  candle's) when it is installed and its hello reports a working CUDA GPU, else `moqui-ml-helper`, the default helper:
  the CPU, Metal on macOS, and candle's Vulkan where it was built with `glslc`, whose own `ml@device` `auto` then takes
  a discrete Vulkan GPU, else an integrated one that won its probe against the CPU, else the CPU. So the order a
  session's device is taken in is CUDA, Metal, a discrete Vulkan GPU, an integrated Vulkan GPU that won its probe, the
  CPU. `auto` passes over a helper whose hello names an engine other than `candle`. Each is looked for beside the
  server's executable, then on the `PATH` (`moqui_helper::lookup`). A name is looked for in the same places; a path is
  used as it is. The choice is made once for the engine, on a thread of its own, and said in the log.

## Framing

A frame is an 8-byte prefix (the header's length and the payload's, each a little-endian u32), a JSON header of at most
16 MiB, and a raw payload of at most 64 MiB (`moqui_ml_proto::frame`). A frame over a limit is refused before a byte
of it is written or read; a stream that ends inside a frame is an error, one that ends between frames is the end. The
helper's standard output is taken aside for the frames and pointed at its standard error, so a library's print does not
break one. The supervisor reads the helper's output as bytes (`Framing::Bytes`) and frames them as they come.

## Versions

- **The helper speaks first: its `hello`**, its protocol versions (lowest, highest), its version, the source revision
  it was built from (`revision`: the git commit, or `MOQUI_BUILD_REVISION`, as the server's own; left out by a helper
  from before it, which reads as unknown), the tensor engine it runs on (an open name: `candle`), what it was built with,
  the devices it computes on (the CPU first, then each GPU it opened and probed, with its name, its memory as admission
  measures it and, from H-6, whether it computes in bf16) and the host's memory.
- **The server reads the versions first** (`read_hello`: their place is the same in every version), so a helper of
  another version is refused for its versions however the rest of its hello changed: the server answers `refused` with
  why, says it in its log, and does not use that program until the backoff's longest wait; the helper exits with code
  2. Otherwise the server answers `welcome` with the version agreed (the highest both speak), which the helper checks is
  one of its own, then `configure`. A helper whose version or revision is not the server's (one left from another
  build) is used all the same; the server logs a warning naming both builds and how to rebuild it, once a process.
- **The versions are 1 to 8** (each side speaks each). A new device or engine name reads (kept as it came, passed
  over by a server that does not know it); a changed message or a changed meaning is a new version. Fields and messages
  added within version 1 (H-6: `ask_place`/`placed` and its `note`, a device's `bf16`, an admission refusal's `gpu`;
  `placed`'s `plan`) are optional on both sides. **Version 2** (H-7, plans/archive/ML-Helper.md H7) added a device's
  `integrated`, optional, and a choice of engine per session (the configure's `per_device`, a spec's `engine`) that the
  server does not make: its configure's engine is always `candle`, which a helper of any version runs every session
  on. **Version 3** is a helper that reads the configure's `files_locations` (the catalog models' own files locations)
  as read roots. One of version 2 or 1 ignores them, so the server refuses to open a model whose directory is in one
  on it, naming the stale helper and `./moq build`; a helper of version 3 with a server before it gets a configure
  without them. **Version 4** is a helper that says its `status`, unasked (no call), once its engine is ready after the
  configure: its devices as `ml@device` `auto` weighs them, an integrated GPU with `beats_cpu`, whether it won its probe
  against the CPU (plans/archive/Candle-Vulkan.md VK4: run by the engine as it starts with `ml@device` `auto` when an integrated
  Vulkan GPU is the only GPU, kept in the kernel cache's `device-probe.json`). The server waits for that status (as long
  as for the hello) before it takes the helper as ready, and takes `beats_cpu` into the hello's devices, so its
  placement takes the integrated GPU where the helper's `auto` does. Welcomed to version 3 or earlier, the helper says
  no such status and the server does not wait for one. **Version 5** is a helper that takes the images of a chat
  request ([Images](#images)). To one welcomed to version 4 or earlier the server sends none: it says so to the caller,
  naming the helper's build and `./moq build`, and text goes on as before: the server's scripts ask for what is new before
  they use it. **Version 6** is a helper that makes images and videos, which the server asks of no earlier one.
  **Version 7** is a helper that sends a call's chunks as its caller takes them (`taken`, [Calls](#calls)); to an earlier
  one the server sends no `taken`. **Version 8** is a helper that holds live conversations (`hear` and `see`, with a
  model of mode `live` or a chat model that holds them too,
  [Built-In-Models, Live conversation](../ai/Built-In-Models.md#live-conversation)); the server opens none on an earlier one.

## Calls

- **The server numbers each request** (`call`); every chunk, the answer and a `cancel` of it carry the number. A
  session's messages carry its id (`session`) too.
- **`open`** (a model spec, the caller, the options every call gets as defaults, the bounds: the most it may wait in
  the engine's queue, the conversation it is for, and `checked`, the files the server found to have the catalog's SHA-256
  with what each was then, its device, inode, size and times, which the helper takes while its own look at each finds the
  same, and checks any other) answers `opened` with the new session's id in `session`, or
  `failed`. A `cancel` of an open's call gives up its wait (the engine's `give_up`): it answers `failed` busy.
- **`call`** on a session (a request, its deadline) answers its `chunk`s (speech frames, tokens) as they come, then
  `done` or `failed`. A session's calls run in the order they came, one at a time. A `cancel` stops the call and every
  call of its session before it: the one running now, and each queued one as it starts; with `ask` it asks the script
  to stop and interrupts nothing, so a chat ends with its answer and its kept cache.
- **`close`** lets the session go: what it runs is stopped, a call it has not started answers `failed` closed, and the
  engine keeps the model loaded for the next caller.
- **`ask_fit`** (a model, its need) answers `fit`; **`ask_place`** (a model's spec) answers `placed`: the fit on the
  device the spec would load on, its need there at the dtype it loads at, and that memory's free and total, with a
  `note` of what those figures do not see (optional; candle's devices give none), and for a model that places itself
  (Qwen4) its own `plan` at its settings while it is not loaded: the device and its budget, the experts there and in
  RAM, the first layers on a second GPU, the contexts (and whether the plan chose their number) with their caches, or
  the plan's refusal with its numbers, which makes its fit too large (a helper before it answers `error`, and the server
  asks `ask_fit`);
  **`unload`** (a model) answers `unloaded` with how many sessions went; **`ask_status`** answers `status` (the models
  loaded, the callers waiting by mode, the memory, the devices, each GPU's free memory measured again).
- **A stream is bounded end to end in the helper**: a script's frames and tokens wait for its session's thread at most
  64 at a time (the script's `onFrame`/`onToken` waits for room, a stop, a close or its deadline still ending the wait;
  none is dropped), and that thread waits for room in the writer's data queue, so a server that reads slowly slows the
  script.
- **And in the server**: it reads every message as it comes into the call's channel, and says `taken` (how many of the
  call's chunks its caller took, in all) every 16 chunks or 4 MiB. The helper sends at most 64 chunks, or 16 MiB of
  samples, beyond those taken, and the script waits. A caller that lets its call go says it wants none held back. A
  helper that sends 256 chunks or 256 MiB beyond them (4,096 chunks for one before version 7) is out of step, and the
  call fails. One answer's samples are at most 1 GiB.
- These answers, and an `error` for a message not served, go out ahead of the sessions' chunks and answers: a stream
  the server reads slowly does not hold them back, and they are not dropped while it fills the helper's queue.
- **`shutdown`**, or the end of its input, shuts the engine down (sessions stopped, their threads waited for, bounded)
  and the helper exits 0.
- **A GPU that takes no more work** ends it too, with exit code 4. After a fault in a kernel CUDA answers every later
  call of the process with the same error, and a Vulkan device whose work was lost does the same; a GPU is opened once
  a process, so only another process can use it again. The helper looks at its GPUs after a call that failed (its answer
  goes out first) and says in its log which one it was; the server starts the next helper as after any other end.

## Messages

| Body | From | Carries |
| --- | --- | --- |
| `hello` | helper | versions, version, revision, engine, built with, devices, memory |
| `welcome` / `refused` | server | the version agreed / why |
| `configure` | server, once | engine settings (`ml@*`, the engine `candle`), script dirs, kernel cache, spill dir |
| `open` → `opened` | server → helper | spec, caller, options, bounds → the session's id |
| `call` → `chunk`…, `done` / `failed` | server → helper | request, deadline → frames, tokens; the response or error |
| `cancel` (`ask`) | server | the call it stops |
| `close` | server | the session |
| `ask_fit` → `fit` | server → helper | model, need → `fits`, `tight`, `too-large` |
| `ask_place` → `placed` | server → helper | spec → fit, device, need, free, total, note, plan |
| `unload` → `unloaded` | server → helper | model → sessions unloaded |
| `ask_status` → `status` | server → helper | loaded, queued, memory, devices, and how its process is held (`held`, below; absent from an older helper) |
| `log` | helper | a model script's `ec.logger` line: level, model, text |
| `error` | either | a message not read or not served, with its call when it named one |
| `shutdown` | server | |

The requests, responses, chunks and errors mirror the engine's (`moqui_ml::session`) field for field; enums are
serde's externally tagged form. Numbers cross finite: a NaN as 0, an infinity as the largest finite number of its sign.

## Samples

Samples never cross as JSON numbers. A request's PCM (16 kHz speech to text, as little-endian f32 or i16), a speech
frame (24 kHz f32), what a live conversation's own voice said (`heard`, 24 kHz f32), a picture it is shown (`see`, its
file) and embeddings (f32, with each vector's length in the header) are the frame's payload, described in the header's
`blob`. Past 64 MiB (a whole transcription's input reaches 115 MB) they cross as a new file in the spill
directory, the runtime's `tmp/ml-helper` (made 0700): written without following a link, read only from that
directory, and removed by the reader whether it reads the message or refuses it, and by the sender when the frame was
not written.

## Images

A chat's `call` may have images (`moqui_ml_proto::image`). Their files cross as they are, one after another in the
frame's payload, with each one's length in the header's `blob` (kind `bytes`), never as base64 in the JSON. A message's
content is then a list of parts, `{"type": "text", "text"}` and `{"type": "image", "image": n}`, `n` the image's place in
the request. For a model that hears, whose script says so (`hears`), a sound is one more of the request's files, named by
`{"type": "audio", "audio": n}`, and a video is frames and a sound of them, `{"type": "video", "frames": [n, ...], "audio": n,
"every": seconds}`. Any other model refuses a message with one: a template would leave it out in silence.

- **Limits**, in that one module for the server, the helper's API, the frame's reader and the vision tower: 100 images a
  request, 20 MiB each and 23 MiB together, checked by both sides before anything is decoded; 64 megapixels and 30,000
  pixels a side, checked from the file's header before its pixels are. As base64, 23 MiB is what a body of 32 MiB holds,
  the most a chat's may be to the helper's API; through the server's gateway a body is at most 16 MiB, about 11 MiB of images.
- **Nothing is an image by its shape.** Before a script runs, a part that is an image or has one must name a file of its
  own request by a whole number, and what a request's options call `images` is dropped. A script's own image is a host
  object that no JSON makes.
- **The waiting.** Images are read and encoded on their model's thread, one at a time and in turns with the steps of the
  other calls, and a stop is looked at between turns. A call's deadline runs by the clock meanwhile
  ([Built-In-Models, Images](../ai/Built-In-Models.md#images) says how long that is, and what a tower on the CPU refuses).
- **A bad image is its request's fault.** It is decoded in the helper's sandbox. One that does not
  read is answered as invalid, saying which it is; the calls beside it go on.
- **Its tokens** are the engine's own rule, which the server counts a window by too (`image::tokens`): about one for
  each 32 by 32 pixels, 8 to 2,116 an image. A 1920 by 1080 screenshot is 2,040.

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
- **Idle exit**: `ml@helper-idle-exit-minutes` after the last session was let go and the last call answered, once
  its status lists no loaded model (each goes at its own `ml@idle-unload-minutes`), the helper is told to shut down
  and stopped; the next open starts another. A status, a fit or an unload asked meanwhile
  holds the stop off while it waits for its answer, but does not start the idle time again.
- **The Built-in page and `moqui models hardware`** read the helper's hello (`hardware_of`); `moqui models hardware`
  starts the chosen helper to read it (`probe`).

## Serve mode

`moqui-ml-helper serve` is the helper as an HTTP server speaking OpenAI's API from its own engine, so a machine with a
GPU serves a server or a desktop on another ([Candle-Vulkan](../../plans/archive/Candle-Vulkan.md) §6, RH2;
`crates/moqui-ml-helper/src/api`). The API is `crates/moqui-ml-api`'s, which the server's
[gateway](../ai/Gateway.md) speaks too: the same reading of requests, with the same bounds, and the same answers.

```sh
moqui-ml-helper pull qwen3-4b-q4_k_m --models /srv/models
moqui-ml-helper serve --listen 0.0.0.0:8090 --models /srv/models --model qwen3-4b-q4_k_m --keys keys.txt \
    --tls-cert cert.pem --tls-key key.pem
```

- **The settings** (`src/api/config.rs`) are a standalone helper's ([Standalone](#standalone)): a TOML file
  (`--config helper.toml`) and flags, naming catalog models by id, built into the `configure` and model specs the
  server would send. Or, with `--config <file>.json`, the raw form: the `configure` itself as JSON (the engine's
  settings, `lib_roots`, `script_roots`, `kernel_cache`, `spill`) and the models offered, each the engine's model spec
  (`moqui_ml_proto::types::ModelSpec`), with a chat model's options at each reasoning level by its id (optional; a
  standalone helper takes its catalog entry's `agent.reasoning`): `{"configure": {...}, "models": [{...}, ...],
  "reasoning": {"<id>": {"high": {...}}}}`, no other setting flag beside it. Either way a model is named by its `id`; one of voice activity is not offered (said in the log), one offered
  twice is refused.
- **Keys** (`--keys`): one a line (blank lines, `#` lines and a byte order mark passed over), each at least 16
  characters, held only as its SHA-256; a file its group or others may read is said in the log. A request's
  `Authorization: Bearer <key>` is compared with every key in constant time, before anything else: a missing or wrong
  key is one 401 `invalid_api_key` (with `WWW-Authenticate: Bearer`, whatever the path), and its connection is closed.
  The key's number in the file is the caller the engine shares its sessions by, and a chat's cache namespace. A key is
  required unless the listener is on loopback: off loopback without `--keys` the helper does not start (exit 2).
- **No keys** (loopback only, and said in the log): any program on the machine can use the engine, so a reverse proxy
  on the same host that publishes the helper still needs `--keys`. Web pages are held off: a request's `Host` must be
  `localhost` or a loopback address (any port), and an `Origin`, when it has one, the same (`null` is refused), each
  given once, else 403 `host_not_allowed`, `origin_not_allowed` or `duplicate_header` and the connection closed; so neither a blind cross-site request nor
  a name a page rebinds to 127.0.0.1 reaches it.
- **Types**: every route but the transcription's and the image edit's takes `application/json` alone (415 `unsupported_media_type`), keys
  or not, so a cross-site "simple" request (a form, `text/plain`) reaches none without a preflight.
- **TLS** (`--tls-cert`, `--tls-key`, PEM, the chain's leaf first): rustls on aws-lc, TLS 1.2 and 1.3, HTTP/1.1.
  Without them off loopback the log says to put a reverse proxy that terminates TLS in front of it.
- **Routes** (model names are the engine's model ids; one not offered is 404 `model_not_found`, one of another mode 400
  `unsupported_model`):

  | Route | Mode | |
  | --- | --- | --- |
  | `GET /v1/models`, `GET /v1/models/{id}` | any | a chat model's `context_length` once its script's `info` said it |
  | `POST /v1/chat/completions`, `POST /v1/responses` | chat | whole or streamed, as the gateway's chat on the built-in engine; the request's effort gives the model its options for that level ([A server on a remote helper](#a-server-on-a-remote-helper)), else thinks at medium or more, none asked none; the output limit the request's, else 1,024, at most the script's context; images as below |
  | `POST /v1/embeddings` | embed | text input, `float` or `base64`, `dimensions` only the model's own |
  | `POST /v1/audio/transcriptions` | stt | a `multipart/form-data` form, WAV or Ogg Opus, at most 10 minutes |
  | `POST /v1/audio/speech` | tts | `wav` (the default) and `opus` whole, `pcm` streamed as it is spoken |
  | `POST /v1/images/generations` | image | the gateway's body ([Gateway](../ai/Gateway.md#images)); a size over the model's own is 400 |
  | `POST /v1/images/edits` | image | the gateway's `multipart/form-data` form ([Gateway](../ai/Gateway.md#images)), for a model that takes images; more than its `max_images` is 400 |
  | `POST /v1/rerank` | classify | llama.cpp's and vLLM's shape; each document's score is the model's P(yes) to the query (a boolean classify with the query as its instruction, and the reranker's retrieval task unless the model's settings name one) |

- **Calls** run each on a thread of their own through the engine's sessions, as the stdin mode's do: the engine's
  queue, shares, admission and batching apply, and a chat opens on the session that keeps its conversation's cache. A
  client that goes away (its connection closed, or closed as stalled) gives up its open's wait and stops its call: a
  chat is asked to stop and keeps its cache. Refusals are OpenAI's shape: busy 503 `model_busy`, a model that does
  not fit or load 503 `model_not_available`, a call past `call_timeout` 504, a prompt over the context 400
  `context_length_exceeded`; the engine's detail is in the log, not the answer. A stream that fails after it started
  ends with the API's error frame; PCM speech is left unended.
- **Connections** (`src/api/server.rs`): at most 64 at once. A connection is *pending* until a request on it passes
  the key (or, with no keys, the Host and Origin checks), and counted in its address's group: an IPv4 address; a NAT64
  peer by the IPv4 address it carries (`64:ff9b::/96`, and the local-use `64:ff9b:1::/48`); an IPv6 /64; or a
  link-local IPv6 address itself. Only when a new connection needs a slot is one evicted: a pending one of the group
  with the most pending, its oldest that has had 3 s to send its request (a TLS handshake, a slow link), or any of its
  own when that group holds more pending than its cap. A group's cap is its share of the pool pending connections can
  hold (the slots not held by connections past their key, over the groups pending), at most half the pool; for a group
  with a connection past its key, half the pool (rounded up), so a keyed client's burst stands. A newcomer of a group with a connection
  past its key may also take, at once, a pending slot of a group with none, while its own group is under its cap. When
  none may go the newcomer is answered 503 `too_many_connections` and closed (just closed, with TLS). Connections past
  their key are never evicted. So clients with no key churning connections cannot keep out a keyed client, whose
  connection is young in a small group or a keyed one and passes its key at once, nor its bursts of up to half the pool,
  which a flood of groups does not evict (each accepted connection reads the head it sent before the next is taken). What still can:
  - an attacker with at least as many groups as the pool has slots, each connection renewed within the 3 s, keeps out
    a newcomer of a group with no connection past its key; an IPv6 attacker with a /56 or a /48 has 256 or 65,536
    groups;
  - a client with no key in a keyed client's group (behind the same NAT, in the same /64) is a group that showed a
    key: it may hold up to half the pool of pending connections, and take slots of other groups' young pending
    connections while under that;
  - on the local link, a host can make as many link-local addresses as it likes, each its own group: grouping does not
    bound it.

  There is no cap per address on connections past the key: a server calling from one address uses as many as its
  calls.
- **Images**: an `image_url` part (Chat Completions) or an `input_image` (Responses), in a user's message or a tool's
  result, for a model whose vision file is here ([Standalone](#standalone)). The image is in the request, as a `data:`
  URL of a PNG, JPEG, GIF or WebP in base64. Nothing is fetched and no file is read: another URL is a 400
  `unsupported_image_url`, and one that does not read a 400 `invalid_image`. [Images](#images) has the limits.
- **Sounds**: an `input_audio` part of Chat Completions, its `data` a WAV or Ogg Opus file in base64 (`format` `wav` or
  `opus`), for a model that hears ([Built-In-Models](../ai/Built-In-Models.md#a-model-that-hears-too)). They count among the
  images' limits. MP3 is a 400 `unsupported_audio`.
- **Limits** (`src/api/mod.rs` `Limits`): moqui-ml-api's bounds on every route; a JSON body at most 8 MiB (a chat's 32
  MiB where a model served sees images) and a
  transcription's audio 10 MiB (413 past either, by `Content-Length` before a byte is read); a pending connection's
  first request that passes its key within 10 s (its TLS handshake within that, and within 10 s itself); each request's
  head within 30 s, which also closes a keep-alive connection idle that long; its body within 120 s (408). A client
  that has taken none of its answer for 60 s is closed. A streamed chat that has said nothing for 15 s (a long prompt)
  sends a comment, `: working`, so a client or a proxy does not take the silence for a lost connection. A call waits to hand a piece to a client reading slowly only
  until the engine's `call_timeout` and 5 s more from when its engine call was sent (the queue's wait and a model's
  load do not count), then is stopped and lets its session go; a streamed answer not taken within 60 s of its call's
  end is cut and its connection closed. A stream ends as whole only when its call returned: a chat that fails after
  it started sends the API's error frame and then ends cleanly, without `[DONE]`; a stream that was stopped or cut, PCM
  speech that failed, and a call that panicked are left without their last chunk.
- **The sandbox**: the settings, keys and certificate are read and the listener bound first; the devices are opened
  and probed as the stdin mode's hello does. Then Landlock holds it as above, with the offered models' scripts,
  directories and libraries read too and no TCP port at all: it binds and connects nowhere (Landlock's ABI 4), and
  accepting on the listener bound before needs no right. Accepting makes no new socket, so the seccomp filter refuses
  `socket` as in the stdin mode. On a kernel before ABI 4 Landlock has no TCP rules, and the seccomp filter alone keeps
  it from opening a socket to connect or bind with. Its log says what is held and what is not. Off loopback it serves
  only when both Landlock and seccomp hold it (Landlock at least partly; else it says why and exits 3), unless
  `--allow-unconfined` (an old kernel, macOS, Windows); on loopback it warns and serves.

### Standalone

A helper with no server to configure it ([Candle-Vulkan](../../plans/archive/Candle-Vulkan.md) §6, RH3;
`crates/moqui-ml-helper/src/standalone`) has its own settings, carries the framework's model scripts and catalog, and
downloads models itself. It needs nothing else of MR Moqui, so it comes as a download of its own (RH5): see
[Installing from a download](#installing-from-a-download).

```sh
moqui-ml-helper list [--verify] [--config helper.toml] [--models <dir>]
moqui-ml-helper pull <model-id>... [--config helper.toml] [--models <dir>]
moqui-ml-helper serve --listen 127.0.0.1:8090 [--config helper.toml] [--models <dir>] [--model <id>]... \
    [--scripts <dir>] [--device <name>] [--max-memory-mb <n>] [--max-concurrent <n|auto>]
```

- **Settings** (`settings.rs`): a TOML file and the flags over it. The names are the server's `ml` conf attributes and
  `LlmLocalModel` fields, and each has the conf's default, so `serve --models <dir> --model <id> --listen <address>`
  needs nothing else. Relative paths in the file are its directory's; a setting not known, or one that does not read,
  stops the start naming it.

  ```toml
  models-location = "/srv/models"   # default: models, in the file's directory (the current one with no file)
  model-roots = []                  # ml@model-roots
  device = "auto"                   # ml@device: cpu, cuda, cuda:1, metal, vulkan or auto
  threads = 0                       # ml@threads
  max-concurrent = 4                # ml@max-concurrent, or "auto"
  max-memory-mb = 0                 # ml@max-memory-mb
  idle-unload-minutes = 120         # ml@idle-unload-minutes
  call-timeout-seconds = 120        # ml@call-timeout-seconds: a call's time, its prompt included
  parked-mb = 8192                  # ml@parked-mb
  map-weights = true                # ml@map-weights: false for model files on a network filesystem
  listen = "127.0.0.1:8090"         # serve's --listen, --keys, --tls-cert and --tls-key, which override these
  keys = "keys.txt"
  tls-cert = "cert.pem"
  tls-key = "key.pem"
  scripts = "/src/mr-moqui/runtime/components/base/framework/ml"   # development: in place of the carried scripts
  catalogs = ["mine.json"]          # catalogs beside the framework's, as a component's ml/catalog.json

  [[model]]                         # the models offered; none: every catalog model whose files are here
  id = "qwen3-4b-q4_k_m"
  context-length = 8192             # LlmLocalModel's contextLength, settingsJson, device, dtype, filesLocation
  settings = { temperature = 0.6 }
  device = "cuda:1"
  dtype = "bf16"
  files-location = "/mnt/big/qwen3-4b"
  ```

  Each model's spec is built as the server builds one from its `LlmLocalModel` row (`ModelSpec::from_catalog_own`):
  the catalog entry's settings with the model's merged over them, its device and dtype, its need measured again from
  its files where it names either. A `files-location` is checked as the server checks a `filesLocation`
  ([Built-in models, Where a model's files are](../ai/Built-In-Models.md#where-a-models-files-are);
  moqui-ml-meta's `store::location`), with no runtime directory to keep out. A model not in a catalog, not
  downloaded, or whose files location is refused is said in the log and not offered; with none left the helper does
  not start.
- **Scripts** (`scripts.rs`): the binary carries `runtime/components/base/framework/ml` (the catalog, the model
  scripts and `lib/`; `build.rs` lists them). A session reads its script and `ec.ml.require` its libraries as files
  (the engine takes no script text), so with no `scripts` set they are written out to a private copy, `ml-<hash>/` in
  the user's cache (`$XDG_CACHE_HOME` or `~/.cache`, `~/Library/Caches` on macOS, `%LOCALAPPDATA%` on Windows, then
  `moqui-ml-helper/`), else in the models location's `.scripts/` (a read-only or shared models location is no
  obstacle while the cache can be used; with neither, the helper says to give `--scripts`). The scripts run in the
  helper and answer its clients, so:
  - **At start** a place is used only when it is the user's alone and every directory above it is safe (OpenSSH's
    rule: owned by the user or root, written by no one else unless sticky), and the copy only when it is exactly the
    binary's files and nothing else, every entry a real directory or file of the user's alone (on Unix made 0700,
    files 0600). Group write is allowed only for a group that is the user's alone, as Debian's OpenSSH takes a user
    private group: the user is not root and the group not root's, the user is in it (its primary group, or a named
    member), every `/etc/group` line of the gid names no member but the user, and no other account in `/etc/passwd`
    has it as its primary group. Members only a name service knows (LDAP, SSSD) are not seen, and files with NIS compat
    lines (`+`, `-`) allow none: where groups come from one, keep the directories above the copy free of group write. A copy that is not
    right is written again: under a new name, renamed into place, and only when a copy is there and still not right,
    that one moved aside first (a link itself, never what it points to, is removed). Two starts can each find the
    other's copy not right at the same moment and both replace it; the last rename stands, a whole copy either way.
  - **At use** each model's script is pinned to its SHA-256, which the session checks on the bytes it runs, and every
    library of the copy too: `ec.ml.require` runs a library from it only when its bytes are the binary's, refuses a
    name the binary does not carry, and refuses the copy altogether once its path resolves anywhere but where it did
    at the start (`moqui_ml::js::pin_libraries`; the server pins nothing). The copy is named by its resolved path
    everywhere (the pins, the configure's script and library roots, each spec), so no link on its path is followed
    later.
  - A serving helper holds a shared lock on `ml-<hash>.lock` beside its copy for as long as it runs (`flock` on Unix,
    `LockFileEx` on Windows), kept only when the file it locked is still the one at that path (a cleanup may have
    removed it; on Windows lock files are never removed). Another build's copy is removed only when it has not been
    used for 30 days and its lock can be taken alone; the copies in a later place (an older `.scripts`) as soon as
    their locks can. Work directories the user left, over an hour old, are removed. The locks hold among the helpers
    of one machine on a local file system: on a network or user-space one (NFS, SMB, FUSE, AFS and kAFS, 9P, Ceph,
    Lustre, GPFS; found with `statfs` on Linux) nothing is cleaned up, and on other systems a copy one machine shares with another
    should be given as `--scripts` instead.

  The sandbox reads the script directory as the configure's script and library roots. A catalog entry's script must
  be the framework's (`component://framework/ml/...`), the only scripts a standalone helper has; `scripts` points
  them at a directory of one's own (development), which is neither checked nor pinned.
- **Downloads** (`pull.rs`, `http.rs`): `pull` fetches through the store's fetch and moqui-ml-meta's `Download`, the
  server's own downloads ([`moqui models`](../ai/Built-In-Models.md#moqui-models)): each file streamed into
  `<file>.part`, resumed with a `Range` request, put in place only when its SHA-256 is the catalog's; redirects
  followed https only, at most five; no byte for 60 s stops it (pull again to resume). It shows the licence,
  attribution and notice first, and writes into a model's `files-location` when the settings give one. Its client is
  reqwest's on rustls, checked against the OS trust store, with no header but the range. `pull` runs before and
  without any sandbox, as a command of its own: `serve` never downloads, and once confined cannot open a socket.
  `list` shows each catalog model, its size and whether its files are here (by size; `--verify` hashes them, changing
  nothing).

#### Installing from a download

A release's helpers are downloads of their own, written by `./moq archive --ml-helper-downloads`
([Build-Test, The ML helpers](../Build-Test.md#the-ml-helpers)): `moqui-ml-helper-<version>-<os>-<arch>-<kind>.tar.gz`
(`.zip` on Windows), the kind `vulkan`, `metal` or `cuda`, each with `<file>.sha256` beside it. One expands to a
directory of its name holding the binary (`moqui-ml-helper`, or `moqui-ml-helper-cuda`), `helper.toml` (these
settings, each commented with its default or an example: `crates/moqui-ml-helper/helper.sample.toml`), `README.txt`,
`LICENSE.md` and `THIRD-PARTY-NOTICES.txt` (the crates it links, candle and ggml's shaders among them, with their
licences):

```sh
sha256sum -c moqui-ml-helper-0.1.0-linux-x86_64-vulkan.tar.gz.sha256     # macOS: shasum -a 256 -c
tar -xzf moqui-ml-helper-0.1.0-linux-x86_64-vulkan.tar.gz
cd moqui-ml-helper-0.1.0-linux-x86_64-vulkan
./moqui-ml-helper --version                       # its version, commit and what it was built with
./moqui-ml-helper list --config helper.toml       # helper.toml's models location is models/, beside it
./moqui-ml-helper pull qwen3-4b-q4_k_m --config helper.toml
./moqui-ml-helper serve --config helper.toml      # 127.0.0.1:8090 until helper.toml's listen says otherwise
```

Edit `helper.toml` first: the models location, the `[[model]]`s to offer (none offers every model whose files are
there), the device, and for another machine `listen` off loopback with `keys` and `tls-cert` and `tls-key` (above).
The server's side is [A server on a remote helper](#a-server-on-a-remote-helper).

### Pairing with a managing server

Managed mode requires Linux with Landlock ABI 4 or later for the transfer worker, even on
loopback. Off loopback it also requires TLS and seccomp and refuses `--allow-unconfined`.
Serve mode is inference-only unless the operator supplies `--admin-key`. Start with two different
random bearer keys in private files, one key in the administration file. On a GPU host with an
existing TLS key and certificate and the standalone distribution's catalog and scripts, run

```sh
moqui-ml-helper serve --listen 0.0.0.0:8090 --models /srv/ml/models \
  --keys /srv/ml/keys/inference --admin-key /srv/ml/keys/bootstrap \
  --admin-state /srv/ml/state --tls-cert /srv/ml/tls/server.pem --tls-key /srv/ml/tls/key.pem
```

The initial model list may be empty. Keep the administration directory private (0700), persistent
and separate from the store and every read-only `model-roots` directory. Use `--copy-from` for
each exact mirror base the operator trusts. The worker handles transfers under its own confinement.
For a test on the same host bind to `127.0.0.1:8090` and omit both TLS arguments.

In **System › LLM and Agents › Helpers**, choose **Add helper**. Give it a permanent short name,
the HTTPS origin without a path and the initial administration key. HTTP requires a numeric loopback
address. A hand-installed server needs a trusted certificate. A provisioned instance uses its recorded
certificate. The manager requires persistent, unsealed storage. It saves two independent replacement
keys as sealed `SecretValue` rows bound to the helper name and origin before sending the handover.
For a provisioned helper it also deposits recovery copies in the environment's operational vault.
For a hand-installed helper, supply **Recovery environment** to request that deposit. Keep that
environment's approver group and deposit key current. The helper persists key hashes and model selections. The bootstrap and original inference keys stop
working. Only one manager owns the helper. Other servers can use that manager's [gateway](../ai/Gateway.md).

If the response is lost, **Refresh** first. If the helper is still unpaired, repeat **Add helper** with
the same name, URL and bootstrap key. For a provisioned helper also supply its instance ID and use the
environment vault's bootstrap item. Preserve the manager's seal and database and the helper state volume
together when moving or restoring a pair. Losing the active keys requires a controlled re-enrollment.
Disable the old registration and isolate the old helper before bringing up a fresh identity.

#### Management protocol

Send the administration bearer key to `/moqui/v1/`. An inference credential works only on `/v1`.
Check `version: 1` and `paired` in status. Before handover the bootstrap key can only read status and pair.
POST operations take JSON objects up to 64 KiB. A concurrent change can return HTTP 409.

| Method and path after the prefix | Request or result |
|---|---|
| GET `status` | Build, devices, free memory, queues, active sessions, offered models and transfer progress |
| POST `pair` | `adminKey` and `inferenceKey`, both fresh and different |
| GET `models`, GET `log` | Catalog with file state and overrides, or the recent helper log |
| POST `fit`, `place` | `model`, optional `device`, `dtype`, `contextLength`, `settings`. Preview without a load |
| POST `configure` | Persist the same settings. `filesLocation` selects a read-only directory. Null detaches it |
| POST `load`, `unload` | `model` selects a configured session |
| POST `pull`, `copy`, `check`, `remove` | `model`, optional `vision`. Copy takes `source`, a permitted directory or exact approved mirror base |

The file operations accept `Accept: text/event-stream` for progress and a final `done` or `error` event.
Disconnecting the observer leaves the transfer running. Check status before retrying.

### A server on a remote helper

A server uses a serving helper ([Candle-Vulkan](../../plans/archive/Candle-Vulkan.md) §6, RH4) as it uses any OpenAI-compatible
model server: an `llm-facade` endpoint of the `chat-completions` protocol, its URL the helper's root (the protocol adds
`/v1/chat/completions`, embeddings `/v1/embeddings`, speech `/v1/audio/transcriptions` and `/v1/audio/speech`), a
`model` for each model it offers (`name` is the helper's model id), and features bound to them as to any model
([Assist](../ai/Assist.md), [the gateway](../ai/Gateway.md)). Nothing about the helper is asked: it places its own
models, and the server's Built-in page and `moqui models` do not see them.

```xml
<llm-facade>
    <endpoint id="gpu-box" protocol="chat-completions" url="https://gpu-box.lan:8090" allow-private-network="true"
            api-key=""/>
    <model id="qwen4-remote" endpoint="gpu-box" name="qwen4-35b-a3b-ud-q4_k_xl" tier="balanced"
            context-window="131072" max-output="16000" prompt-cache-key="true">
        <reasoning level="none">{"reasoning_effort":"none"}</reasoning>
        <reasoning level="low">{"reasoning_effort":"low"}</reasoning>
        <reasoning level="medium">{"reasoning_effort":"medium"}</reasoning>
        <reasoning level="high">{"reasoning_effort":"high"}</reasoning>
        <reasoning level="max">{"reasoning_effort":"xhigh"}</reasoning>
    </model>
    <model id="embed-remote" endpoint="gpu-box" name="qwen3-embedding-0.6b" tier="fast"/>
    <model id="asr-remote" endpoint="gpu-box" name="qwen3-asr-1.7b" tier="fast"/>
    <model id="tts-remote" endpoint="gpu-box" name="qwen3-tts-1.7b-customvoice" tier="fast"/>
    <bind feature="assist" model="qwen4-remote" reasoning="high"/>
    <bind feature="embed" model="embed-remote"/>
    <bind feature="transcribe" model="asr-remote"/>
    <bind feature="speak" model="tts-remote"/>
</llm-facade>
```

- **The key** is the endpoint's, set as any endpoint's: by the environment (`moqui_conf__llm_facade__endpoint__GPU_BOX__api_key`
  in `runtime/.env`), `api-key-env`, or an `LlmEndpoint` row's encrypted key; it is one of the helper's `--keys` lines.
  Give each server its own key: the helper keeps conversations apart by the key's line and the conversation's id, so
  two servers on one key whose ids meet share those conversations' caches. A helper on loopback may run without keys.
  Off this machine: HTTPS (the helper's `--tls-cert` and `--tls-key`, or a proxy in front of it; a key over plain
  `http://` off loopback is a problem the conf logs at boot), and `allow-private-network` for a private address
  (loopback needs none). With `local="true"`
  its models are also where a call goes when its own model's endpoint cannot be reached ([Assist](../ai/Assist.md)).
- **Chat** (Assist, titles, summaries, classification, the other chat features): streamed Chat Completions with the
  usage asked for (`stream_options.include_usage`), so each call's tokens, cached tokens included, are counted as a
  hosted model's. Tools are offered as functions; the helper reads the calls out of the model's text as the built-in
  engine does, and they come back as `tool_calls`. Reasoning comes back as `reasoning_content`.
- **Reasoning levels.** A remote model's `<reasoning>` patches send OpenAI's `reasoning_effort` by OpenAI's names
  (`none`, `minimal`, `low`, `medium`, `high`, `xhigh`), not the model's own (Qwen4's `off` is refused, 400
  `invalid_value`); the helper takes the effort as its level (`xhigh` and `max` are `max`) and gives the model's script
  its catalog entry's options for that level (`agent.reasoning`, which the Built-in page puts on a local model's
  `<reasoning>` too): Qwen4's `reasoning_effort` `off`, `low`, `low`, `high` and `xhigh`. So a level sends the model
  what a local model of the same catalog entry is sent. A model with no levels in its catalog thinks at medium or more.
- **The prompt cache.** The model's `prompt-cache-key="true"` (an `LlmModel`'s `promptCacheKey` Y) sends each
  conversation's id as `prompt_cache_key`, and the helper keeps each conversation's cache, and the engine session
  that holds it, by it. Without it every conversation of the server is one namespace on one session. The id goes in
  the clear; it is hashed (`sha256:` and 32 hex digits) only when it has characters the field does not take, or is
  already shaped as such a hash, so that it fits the field, not to hide it. Chat Completions sends it only when asked,
  since some model servers refuse a field they do not know (Responses sends it unless `prompt-cache-key="false"`); it
  is the provider's, not a body field (a boolean `prompt_cache_key` in an `api-config` is taken out, a problem of the
  conf). The gateway puts a client's own `prompt_cache_key` to such a model in the caller's namespace (a hash of the
  caller's user, client and key), so it never meets another caller's or one of the server's conversations
  ([Gateway](../ai/Gateway.md#chat-on-the-built-in-engine)). A `prompt-cache-key` other than `true` or `false` is a
  problem of the conf, and the protocol's own is used.
- **The fields.** The helper refuses a field it does not take (400 `unsupported_parameter`): an `api-config` holds only
  OpenAI's (the sampling: `temperature`, `top_p`, `seed`, `stop`). A model's own settings (`top_k`, `contexts`,
  `kv_cache`) are the helper's ([Standalone](#standalone), a `[[model]]`'s `settings`).
- **The context window and the output.** As the conf declares them (`context-window`, `max-output`); the helper's
  `/v1/models` says a chat model's `context_length` once loaded, which the server does not read. The output limit sent
  is the call's, held by the helper to the model's context.
- **Embeddings** (semantic search, the knowledge and skill retrieval): `POST /v1/embeddings` of 64 texts at most a
  request, embedded as the built-in engine embeds documents; bind `embed`, or `search-facade` `embedder="llm:<model>"`.
- **Speech.** Transcription (`transcribe`, `transcribe-live`: Calls' captions and voicemail, Assist's dictation) posts
  the audio as a form, WAV or Ogg Opus, what the built-in engine reads too. Speech (`speak`) posts
  `/v1/audio/speech` for `wav`, or with `{"response_format":"pcm"}` in the model's `api-config` streams 24 kHz PCM as
  it is spoken; a voice is the model's (`voice` in the `api-config` for its default).
- **Rerank.** The helper answers `POST /v1/rerank`, but the server has no rerank client: nothing on the server reranks
  through an endpoint.

**The agent eval on a remote helper.** Assist's agent eval runs on a remote helper as on the local one. The dev conf
has the endpoint `local-remote` (`http://127.0.0.1:8090`) and its model `qwen4-remote`: Qwen4 35B-A3B
(`qwen4-35b-a3b-ud-q4_k_xl`) with `qwen4`'s window and output. On the machine with the GPUs, the CUDA helper
([Build-Test, The ML helpers](../Build-Test.md#the-ml-helpers)) serves it from the runtime's models, its files where
they are:

```sh
PATH=/usr/local/cuda-13.1/bin:$PATH ./moq build --ml-helper cuda     # moqui-ml-helper-cuda beside moqui
cat > runtime/qwen4-helper.toml <<'TOML'
models-location = "models"                                # runtime/models: paths are the file's directory's
device = "cuda"
listen = "127.0.0.1:8090"

[[model]]
id = "qwen4-35b-a3b-ud-q4_k_xl"
context-length = 131072                                   # the dev conf's context-window
# files-location = "/path/to/qwen4-35b-a3b-ud-q4_k_xl"    # when its files are not in models/<id>
TOML
target/release/moqui-ml-helper-cuda list --config runtime/qwen4-helper.toml   # the model's files are here
target/release/moqui-ml-helper-cuda serve --config runtime/qwen4-helper.toml
```

and then, in another shell, the eval as for the local `qwen4` profile:

```sh
moqui test tools --agents --llm-profile qwen4-remote --reasoning high --runs 3
```

Its profile is `qwen4-remote-high`, so the run looks for `test/agent/baseline-qwen4-remote-high.json`, which is not
there: compare its pass@1 with the local run's (`test/agent/baseline-qwen4-high.json`) by hand, or `--compare` the two
runs' directories under `runtime/log/agent-eval/` to set them side by side. The helper's log
says the model's plan when it loads; a setting the Built-in page gave the local model (`contexts`, `kv_cache`) goes in
the `[[model]]`'s `settings`. A dev server whose own engine holds the GPUs (`qwen4` loaded) leaves the helper no room:
stop it first.

## Code and tests

- `crates/moqui-ml-proto` (the frames and messages; `cargo test -p moqui-ml-proto`), `crates/moqui-ml/src/wire.rs`
  (the conversions; `cargo test -p moqui-ml --lib wire`).
- `crates/moqui-ml-api` (OpenAI's API for the engine's models, no candle: the gateway's reading of requests and
  writing of answers, `ToolText`, the reading of tool calls from a chat model's text, and `script`, a chat script's reply
  read; the helper's serve mode links it, [Candle-Vulkan](../../plans/archive/Candle-Vulkan.md) §6; `cargo test -p
  moqui-ml-api`).
- `crates/moqui-ml-helper` (the helper: `src/serve.rs` the loop, `src/hello.rs`, `src/sandbox.rs`, `src/log.rs`, and
  `src/api` the serve mode, `src/standalone` its settings, carried scripts and `pull`; `cargo test -p moqui-ml-helper`
  drives its loop over pipes with the real engine on tiny weights, serves every route of the serve mode on loopback in
  its own process (a stream, a tool call, the keys, the bounds, a cancel on disconnect, HTTPS), pulls from an HTTPS
  server on loopback (resumed, a mismatch refused), and runs the built binary's serve mode under its sandbox, from raw
  and standalone settings).
- `crates/moqui-llm/src/local/remote` (the server's side; `cargo test -p moqui-llm --features ml --lib local::` runs
  the facade's engine tests through the helper's loop in the test's own process), and `crates/moqui-llm/tests/
  ml_helper.rs` (the built binary: every mode, a cancel, a kill and the start again, a model outside its reach refused
  by its sandbox; `cargo build -p moqui-ml-helper` first, which `cargo test --workspace` does; without one built it
  passes over, and a helper of another version is refused). `MOQUI_ML_HELPER` names a helper built elsewhere, and
  `MOQUI_ML_HELPER_DEVICE` (`cuda`, `vulkan` or `metal`) runs tiny weights on that GPU through a helper of that build,
  under its sandbox (none on macOS), and checks that its hello reports the GPU's free memory as admission reads it
  (candle's CUDA and Metal).
- `crates/moqui-llm/src/provider/remote_helper_tests.rs` (the server on a remote helper: a serve-mode helper on
  loopback in the test's own process, configured as the conf names one, through which the provider's chat with a tool
  offered comes back as a tool call with the conf's level given as the catalog's, each conversation keeps its own
  cache, and texts embed, audio is transcribed and text spoken; `cargo test -p moqui-llm --lib remote_helper`).
