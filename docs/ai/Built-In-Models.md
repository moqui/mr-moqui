# Built-in models: the catalog, the store and the engine

The built-in machine learning engine runs models in the server's own process: each model is its publisher's weight
files and a JavaScript model script on `ec.ml` (the [JS-ML](../dev/JS-ML.md) reference). This page is the catalog
format that lists a component's models, the store that keeps their files, the sessions that run them and the engine's
settings. The design is [plans/Machine-Learning.md](../../plans/Machine-Learning.md) (§2.1.3, §2.1.4, §2.3, §2.4).

The code: `crates/moqui-ml/src/catalog` (the catalog), `src/store` (the store, a model added by hand, the memory
estimate), `src/session` (sessions, the engine, the compute pool) and `src/hardware` (detection). Tests:
`cargo test -p moqui-ml`; the opt-in `cargo test -p moqui-ml -- --ignored the_hf_layout` verifies a model downloaded
with `hf` against a catalog entry.

## The catalog

A component lists the models its scripts run in `ml/catalog.json` (found in each component as `skill/` is). Every file
is its publisher's own at a pinned revision: no mirror, no conversion, no script ever downloaded (D6, D15).

```json
{
  "format": 1,
  "models": [
    {
      "id": "qwen3-embedding-0.6b",
      "mode": "embed",
      "name": "Qwen3 Embedding 0.6B",
      "description": "Text embeddings in many languages, for Semantic Find.",
      "script": "component://framework/ml/qwen3_embed.js",
      "settings": {"pooling": "last"},
      "repository": "Qwen/Qwen3-Embedding-0.6B",
      "revision": "97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3",
      "files": [
        {"path": "model.safetensors", "sha256": "0437e45c…", "size": 1191586416},
        {"path": "tokenizer.json", "sha256": "def76fb0…", "size": 11423705},
        {"path": "1_Pooling/config.json", "sha256": "37bf193f…", "size": 313}
      ],
      "licence": {"code": "Apache-2.0", "weights": "Apache-2.0"},
      "attribution": "Qwen3-Embedding by the Qwen team, Alibaba Cloud (Apache-2.0)",
      "languages": ["en", "zh", "de", "fr", "es"],
      "embedding": {"dims": 1024, "query_prefix": "Instruct: …\nQuery:", "document_prefix": ""},
      "working_memory_mb": 512
    }
  ]
}
```

| Field | |
| --- | --- |
| `format` | 1. A file of another format is refused whole. |
| `id` | Lower case letters, digits, `.`, `_` and `-`, at most 64: the model's directory in the store. Unique across all catalogs. |
| `mode` | `embed`, `classify`, `stt`, `tts`, `vad` or `chat`: the contract its script implements (below). |
| `name`, `description` | For System; `name` defaults to the id. |
| `script` | The model script's location (`component://…`), resolved by the framework. |
| `settings` | A JSON object: the `conf` the script's `load(weights, conf)` gets. One script serves a family with different settings. |
| `repository`, `revision` | The Hugging Face repository and a 40-hex commit (never a branch). A file's URL is then `https://huggingface.co/<repository>/resolve/<revision>/<path>`. |
| `files` | Each file's `path` (relative to the model's directory, the repository's own path), `sha256` (lower case hex), `size` in bytes, and `url` when it is not made from the repository (https only). Only safetensors, GGUF and JSON or text files of at most 64 MiB (`.json`, `.txt`, `.jinja`, `.md`, `.model`, `.tiktoken`); a pickle (`.bin`, `.pth`, `.pt`, `.ckpt`, `.pkl`) is code and is refused. |
| `licence` | `code` and `weights`, both required, shown before a download. |
| `attribution` | The credit the licence asks for, shown in System and in the app's notices. |
| `notice` | A publisher's request shown with the model (Kyutai's on its voices). |
| `languages` | Language codes. |
| `voices` | For `tts`: `id`, and optional `name`, `language`, `gender`. |
| `embedding` | For `embed`, required: `dims`, `query_prefix`, `document_prefix`. |
| `dtype` | What the script runs the weights at (`f32`, `f16`, `bf16`); absent is f32 on a CPU and the file's own on a GPU. |
| `working_memory_mb` | The working memory a session needs beyond its weights at the default context (256 when absent). |

An entry that does not parse or check (an unknown field, a floating revision, a pickle, a path with `..`, a repeated id)
is logged and skipped, and the others are kept. A file that is not JSON, or has no `models` array, is an error.

## The store

Models are kept under `ml@models-location` (the runtime's `models/` by default; the desktop and the phone use their app
data directory), one directory per id with each file at its repository-relative path. That is exactly what
`hf download <repository> --local-dir <models-location>/<id>` makes, so files copied in by hand on an air-gapped
server are found as they are (`hf`'s own `.cache` directory is ignored).

```
models/
  qwen3-embedding-0.6b/
    model.safetensors
    tokenizer.json
    1_Pooling/config.json
  qwen3-tts-0.6b-customvoice/
    model.safetensors
    speech_tokenizer/model.safetensors
```

- **List** the model directories, their files and sizes, and whether a fetch stopped part way (a `.part` file).
- **Status** of a catalog entry by its files' sizes: missing, partial, present.
- **Verify** each file by size and then SHA-256. A file that does not match is removed, and the model refused naming
  each file and why.
- **Fetch** through the host's HTTP client: the free disk space is checked first; each file streams into
  `<file>.part`, resumes from where it stopped with a `Range` request (a server that ignores the range sends the whole
  file and the part starts over), and is renamed into place only when its SHA-256 matches. A mismatch is removed and
  refused. Progress is reported after each write, and the caller can stop a fetch, keeping what arrived.
- **Remove** a model's directory.
- Every path is held to `ml@models-location` and `ml@model-roots`, with symbolic links resolved: a model directory
  linked elsewhere is refused.

`ml@download` decides when a fetch happens: `ask` (an admin presses Download in System), `auto` (at first use) or
`never` (air-gapped: copy the files in). A download only ever brings the weight files the catalog lists.

### A model added by hand

An admin gives a directory or a weight file under `ml@models-location` or one of `ml@model-roots`, a mode and a script:
one of the components' model scripts, or a `.js` file in the model's own directory. The store finds the safetensors
and GGUF files there (a sharded checkpoint by its `*.safetensors.index.json`), the `.js` files with their SHA-256, and
any pickles, which are never loaded. A script from the model's directory is shown with its SHA-256 and confirmed once;
the model is pinned to that hash, and a changed file is refused until it is confirmed again.

## Sessions

A session is one model in use by one caller: a leg's captions, an agent's voice, a gateway request, an embedding batch.
It has a thread and a script runtime of its own (a runtime cannot move between threads):

1. The runtime is made with a heap cap: the heap floor (256 MiB) plus the model's working memory (the catalog
   entry's `working_memory_mb`, or a quarter of its weights when there is none). The weights are not in it: tensors of
   a loaded, shared state dict declare no bytes to the collector, as admission accounts for them; the tensors a script
   makes as it computes count toward the cap. It has an interrupt that answers the call's deadline, a stop that was
   not heeded within the grace, or the engine closing the session.
2. `ec` is installed with only `ec.ml` and `ec.logger`: no transaction, entity, resource or network access.
3. The script is evaluated; its value is an object of functions, as a script module is written.
4. The catalog's SHA-256 of each file is checked first (once per file identity, so a file copied in by hand is
   checked before its first use), and a script confirmed by an admin must still have its confirmed SHA-256.
5. `load(weights, conf)` runs once, with `weights` as `{dir, files: {"<path>": "<absolute path>"}}` (the model's
   directory and its files by the catalog's names, which `ec.ml.load` and `ec.ml.tokenizer` may open, only inside
   `dir`) and `conf` the entry's `settings`. What it returns is the model, kept with any stream's state for as long as
   the session lives.

The session's interface is messages: open (model, mode, options), a request, chunks back and the response on the
request's own channel, and stop. The options given at open are every call's defaults under its own. A pending request
cannot outlive its session. A stop reaches only the calls sent before it. A session let go stops what it still runs,
and its thread stays counted as busy until that call has ended and the model has a fresh state for the next caller:
the script's `reset(model)` when it has one, `load` again otherwise. A callback a script kept is inert once its call
has returned. The contracts:

| Mode | Script functions | Request → response |
| --- | --- | --- |
| `embed` | `embed(model, texts, {kind})` → `[Float32Array]` | texts (a JavaScript array) → one `Vec<f32>` per text |
| `classify` | `classify(model, text, {labels, schema})` → `{label, scores}`; `labels(model)` | `scores` as an object by label, an array aligned with the labels, or `[{label, score}]` |
| `stt` | `transcribe(model, pcm16k, {language, timestamps})` → `{language, segments: [{start, end, text, words}]}`; `open(model, opts)` → `{push(pcm) → partial, finish() → final}` | PCM in as a `Float32Array`, or an `Int16Array` when given as 16-bit samples |
| `tts` | `voices(model)`; `speak(model, text, {voice, rate}, onFrame)`, `onFrame(pcm24k, timings)` per chunk | each frame streams back (an `Int16Array` frame is made [-1, 1]); `onFrame` answers `false` once the caller stops or goes away |
| `vad` | `open(model)` → `{push(pcm) → [{speech, start, end}]}` | |
| `chat` | `info(model)` → `{context, template}`; `generate(model, messages, opts, onToken)` | each token streams back; `onToken` answers `false` on a stop |

A contract function may be `async`; its promise is settled before the response. A failure stays in its session:

- an exception answers the request with the script's error and stack, naming the model and mode, and the session goes
  on;
- the call's deadline (and a stop not heeded within the grace) interrupts the script, and the session goes on;
- a panic inside an `ec.ml` binding is rethrown to the script as a catchable error, so it surfaces as a script error
  and the session goes on;
- a panic elsewhere in native code (the session's own code, the conversions at its boundary) is caught by the
  session's `catch_unwind`: that request is answered, the session ends, and no other is touched;
- an array a script returns may claim at most 16 777 216 elements (a `length` is the script's to set).

## The engine and its settings

```xml
<ml enabled="true" models-location="models" model-roots="" download="ask" threads="0" max-concurrent="4"
    max-memory-mb="0" idle-unload-minutes="15" device="auto" isolation="in-process"/>
```

| Setting | |
| --- | --- |
| `enabled` | Off, every session is refused. |
| `models-location`, `model-roots` | The store, and the other directories a model may be added from by hand. |
| `download` | `ask`, `auto` or `never` (above). |
| `threads` | Compute threads: rayon's global pool, which candle, gemm and tokenizers use, sized once per process. 0 is half the logical cores, leaving the rest for requests and calls' media threads. |
| `max-concurrent` | Session threads, busy or idle. |
| `max-memory-mb` | What loaded models may hold in all; 0 is no limit beyond the free memory. |
| `idle-unload-minutes` | How long a model stays loaded with no caller; 0 unloads at once. |
| `device` | `cpu`, `cuda`, `metal` or `auto` (the best this build has). |
| `isolation` | `in-process`; `worker` (a child process of the same binary) is later. |

- **Queues.** When every session thread is busy, or the caller already holds its share of them (all but one), a
  caller waits in its mode's queue, which has a bounded depth and a share per caller (the key the caller passes: a
  call, a user); past either, or after the queue timeout, it is refused as busy. When a thread frees, the modes take turns, and within a mode the caller holding the fewest sessions
  is served, then the one served longest ago.
- **Admission**, before a load: the model's need (its weights at the dtype it runs in, from the safetensors headers,
  plus its working memory; only the working memory when the same weights at the same dtype and device are already
  loaded, since the weight cache shares them) against the free memory less what loads under way will take, and
  `max-memory-mb` less what loaded models hold. A need estimated before a download is measured again from the files. Idle models are unloaded to make
  room; a model that still does not fit is refused with the numbers. System's fit mark (fits, tight, too large) is the
  same check.
- **Load at first use, shared, unloaded when idle.** A session whose caller lets it go stays loaded for the next caller
  of the same model, script and settings, and is unloaded after `idle-unload-minutes` or when its thread or memory is
  wanted.
- **Low priority.** On Linux the compute threads and the session threads run at a nice value of 10, so a
  transcription does not break a call's audio. macOS and other systems leave the normal priority (macOS's thread QoS
  has no safe binding); there the bounded compute pool is what leaves cores for requests and calls.
- **Shutdown** closes every session for good: a load or call running is interrupted, a later call refused.

## Hardware

System's Built-in page shows what the server found: the CPU's model, physical and logical cores and SIMD features
(AVX2, AVX-512, NEON, dot product, i8mm and the rest, by run-time detection); total and available memory (the
`sysctl` and `vm_stat` commands on macOS, `/proc/meminfo` held to a cgroup v2 limit on Linux); each GPU with its memory
and whether this build uses it (the Metal device in a metal build, Apple's GPU on Apple silicon otherwise, NVIDIA cards by
`nvidia-smi`, the DRM cards of `/sys/class/drm` on Linux); what the binary was built with (`cpu`, `metal`, `cuda`,
`accelerate`); and the hints: an NVIDIA card on a build without CUDA would be used by a CUDA build, an Apple GPU by a
metal build, and an AMD or Intel GPU is not used (candle has no backend for them).
