# Media helper protocol

Media the framework cannot decode itself (video, most audio) is handled by a **helper**: `mr-gpl-helper media`, a
program of its own that links FFmpeg and speaks JSON lines to mr-moqui ([plans/Media.md](../../plans/Media.md) §2.2,
M2). The protocol is mr-moqui's (CC0): `moqui_media::proto` (moqui-media's feature `helper-proto`), which the helper
links too, so the types have one source. It is defined and tested here against a fake helper of mr-moqui's own; the
helper's `media` subcommand and the server's side (the job runner, the services) are not built yet.

Contents: [the boundary](#the-boundary) · [the supervisor](#the-supervisor) · [framing](#framing) ·
[versions](#versions) · [jobs](#jobs) · [commands](#commands) · [answers and progress](#answers-and-progress) ·
[values](#values) · [errors](#errors) · [code and tests](#code-and-tests)

## The boundary

- **mr-moqui never links FFmpeg or GPL code.** The helper is a separate process from its own GPL-3.0 repository
  (github.com/moqui/mr-gpl-helper), as the mesh's is ([Mesh-Helper](Mesh-Helper.md#the-boundary)); `./moq build`
  builds it beside `moqui` ([Build-Test](../Build-Test.md#the-gpl-helper)).
- **The helper links mr-moqui's protocol crate**, moqui-media with default features off and `helper-proto` on, which
  brings only serde, serde_json and moqui-helper's framing. `./moq build` patches it to the checkout's own
  `crates/moqui-media` once the helper names it.
- **The server finds the helper** by `media@helper-command`, as the mesh's by `chat/mesh@helper-command`: by default
  `mr-gpl-helper` beside its own executable, then on the `PATH`; any other value is used as it is
  (`moqui_helper::lookup`).
- **No request carries an FFmpeg option, a filter or a URL.** An app names a preset; an admin's own preset comes from
  the conf only, in the hello. The helper reads and writes only files under the directories each job declares, and
  holds itself to them (Landlock on Linux, plans/Media.md D27). It has no database access, no credentials and no
  network.

## The supervisor

The server's side of either helper is a layer over one supervisor, moqui-helper's `process` (plans/Media.md §2.3): the
process started with the server's `PATH`, `HOME`, `LANG`, `LC_*` and `RUST_LOG` only, in a process group of its own;
its input written by a thread of its own through a bounded queue; its output read a bounded line at a time; its
standard error kept as its log; started again with backoff when it ends, and killed with its group when the layer's
watchdog takes it as hung. The mesh's watchdog counts commands in a row with no answer; the media layer's is
`ProgressWatch`, keyed by the job: a job that sends no event for its quiet time is stuck, whatever its length. The
layer notes a job started before it writes the request, since the answer may come first.

## Framing

As the mesh's ([Mesh-Helper, Framing](Mesh-Helper.md#framing)), from the same code: a line is one JSON object in
UTF-8 ended by `\n`, at most 64 KiB (`MAX_LINE`), read by a bounded reader; every line has a `type`; fields a reader
does not know are passed over; a `type` it does not know decodes as `Unknown`, kept, never an error that ends the link.
Each line is checked after it is read and refused as a field error when it breaks a rule ([Values](#values)).

## Versions

- **The first line is mr-moqui's `hello`**: the highest and lowest protocol versions it speaks, its name and version,
  and how the helper is to run: the hardware accelerations it may use (`hwaccel`, from `media@hwaccel`), its memory
  limit (`memory_limit_mb`, above 0, which it sets on itself where the system allows) and the admin's presets.
- **The helper answers `hello`**: the version agreed on (the highest both speak), its name and version, its FFmpeg's
  version, the decoders and encoders its build has, the hardware accelerations it found working of those allowed, and
  the presets it makes. When the ranges do not meet it answers an `error` of code `version` and ends with exit code 2.
- **mr-moqui checks the version agreed** is one it speaks (`HelperHello::agreed`); a hello with another ends the link.
- **The version is 1.** A new optional field, a new line type or a new value of an open set does not change it.

## Jobs

- **Every request carries a `job`**, a number mr-moqui gives, unique on the link; every answer, progress line and
  error of a job carries it. The helper runs one job at a time; a second while one runs is answered `busy`. The server
  runs a pool of helpers (`media@workers`).
- **A job declares its directories** (`dirs`): `inputs`, read only (a `file://` resource read in place, the server's
  spool of the others), and `work`, the job's own directory, read and written. Each is absolute, with no `..`, and not
  the root.
- **Every path of a job is absolute, with no `..`, inside its directories**: an input in `inputs` or `work`, an output
  in `work`. A line that names another is refused as it is read (`bad_request`). The helper checks the files again when
  it opens them (a link out of a directory), and Landlock holds it there whatever it is asked.
- **A job sends progress** as it goes, at least every few seconds; the server takes a job with no event for
  its quiet time as stuck, kills the helper and starts another. A job past its time limit (`media@job-timeout-seconds`)
  is ended the same way; one whose helper says its memory is over the limit (on macOS, which does not enforce one) too.

## Commands

mr-moqui to the helper, each with its `job`:

| `type` | Fields | Answered by |
|---|---|---|
| `hello` | `protocol`, `min_protocol`, `client`, `client_version`, `hwaccel`, `memory_limit_mb`, `presets` | `hello`, or `error` `version` |
| `probe` | `dirs`, `input` | `probed` |
| `thumbnail` | `dirs`, `input`, `at` (`{"time_ms": n}` or `{"best_of_ms": n}`), `max_width`, `max_height`, `format` (`webp`, `jpeg`), `output` | `thumbnailed` |
| `transcode` | `dirs`, `input`, `preset`, `params`, `output` | `encoded` |
| `compose` | `dirs`, `periods`, `audio`, `width`, `height`, `preset`, `params`, `output` | `encoded` |
| `waveform` | `dirs`, `input`, `peaks` (at most 4,000) | `peaks` |
| `pcm` | `dirs`, `input`, `output` | `encoded`: 16 kHz mono signed 16-bit little-endian, no header |
| `cancel` | (the job to cancel is its `job`) | none; the job ends with `error` `cancelled` |
| `shutdown` | | `accepted`; the helper ends |

- **`params`** of a transcode are typed and each optional: `max_width` and `max_height` (a box, the aspect kept, never
  scaled up), `video_kbps`, `audio_kbps`, `start_ms` and `end_ms` (a trim), `web_format` (`webm` or `mp4`, for
  `web-video` and `web-audio`), `sample_rate` (8 to 192 kHz, `phone-wav`'s), `loudness` (EBU R128, phone audio).
- **`compose`** lays out a recording from the manifest `find#Recordings` answers (plans/Media.md §2.4): each period's
  `duration_ms`, `layout` (`grid`, or `screen_large`: a screen share large, the cameras in a strip) and `segments`, each
  with its `input`, `kind` (`camera`, `screen`, `audio`), `name`, `start_offset_ms`, `duration_ms`, and the PNGs the
  server made for it: `label` (the name under the tile) and `avatar` (the card shown in a gap). `audio` is the mixed
  sound. The size is even.

## Answers and progress

The helper to mr-moqui:

| `type` | Fields | What |
|---|---|---|
| `hello` | `job`, `protocol`, `helper`, `helper_version`, `ffmpeg`, `decoders`, `encoders`, `hwaccels`, `presets` | The answer to `hello` |
| `progress` | `job`, `fraction` (0 to 1, where known), `processed_ms`, `memory_bytes` | A job's progress |
| `probed` | `job`, `info`: `container`, `duration_ms`, `bit_rate`, `streams`, `tags`, `chapters`, `cover_art` | What a file is |
| `thumbnailed` | `job`, `output`, `width`, `height`, `at_ms`, `bytes` | The picture made |
| `encoded` | `job`, `output`, `bytes`, `duration_ms`, `width`, `height`, `container`, `video_codec`, `audio_codec` | The file made |
| `peaks` | `job`, `peaks` (each 0 to 255), `duration_ms` | A waveform |
| `accepted` | `job` | The answer to `shutdown` |
| `error` | `job`, `code`, `message` | A job failed (with its `job`), or a fault of the helper's own (none) |

- **A stream** has its `index`, `kind` (`video`, `audio`, `subtitle`, `data`, `attachment`, or another kept as it
  came), `codec` (FFmpeg's name), and where they apply `width`, `height`, `rotation` (a multiple of 90), `frame_rate`,
  `sample_rate`, `channels`, `bit_rate`, `duration_ms`, `language`.
- **An output path is the helper's word**: the server checks the `output` of `thumbnailed` and `encoded` is the path
  it asked for, inside the job's work directory (`JobDirs::holds_output`), before it reads or stores the file.
- **A probe's answer is fitted to the line**: the helper leaves out chapters, then tags, until it is within 64 KiB
  (`Probed::fit`). The streams are kept whole.

## Values

- **Presets** are strings: the built-ins `web-video` (WebM with VP9 and Opus; MP4 with H.264 and AAC where the helper
  has them and `web_format` is `mp4`), `web-audio` (MP3; M4A where the helper has AAC), `voice-ogg` (Ogg Opus),
  `phone-wav` (16-bit PCM WAV), `poster` (one frame); and `admin:<name>`, an admin's preset by its name in the conf
  (letters, digits, `-`, `_`). A preset this side does not know is refused as the line is read (`bad_request`),
  never run as another; so is a value of a closed set it does not know (a `format`, a `layout`, a segment's `kind`).
- **An admin's preset** (in the hello) has its `name`, `container`, `video_codec`, `audio_codec`, `options` (at most 32,
  names of letters, digits, `-`, `_`, `:`; values at most 256 bytes) and `filter` (at most 1,024 bytes). The helper
  applies them through FFmpeg's typed option calls, held to the codecs and protocols it was built with.
- **Bounds**, each checked when a line is read: a name (a helper, a container, a tag's key, a person's name, a language)
  at most 64 bytes, a codec's name 32, a tag's value or a chapter's title 256, an error's message 1,024, a path 4,096,
  none with a control character; at most 16 input directories, 256 codecs of each kind, 64 presets or accelerations,
  64 streams, 64 tags, 128 chapters, 64 periods and 256 segments, 4,000 peaks; a picture's side at most 7,680, a
  bitrate at most 100,000 kbps, a fraction 0 to 1, a frame rate above 0 and at most 1,000.
- **Times** are milliseconds of media time.

## Errors

- **An `error` of a job** carries its `job`, a `code` and a `message` for the log. The codes: `bad_request` (a line it
  could not read: a field missing or of the wrong kind, a preset or a closed set's value it does not know, a path
  outside the job's directories), `version`, `busy`, `refused` (its sandbox, a playlist in a
  file, a protocol it does not open), `timeout`, `not_available` (an encoder or acceleration its build lacks),
  `bad_input` (the file is not media it can read), `unsupported` (a command, preset or parameter it does not offer),
  `cancelled`, `internal`. A code a reader does not know is kept as it came and treated as `internal`.
- **A log never holds a line's content**: errors name the rule broken or the field missing, never the value (a path, a
  name); at most 64 bytes of an unknown `type` are kept.
- **The helper ending** (its output closed, or the process gone) fails its running job; the server starts it again
  with backoff. Exit code 2 is a version the server does not speak.

## Code and tests

- `crates/moqui-media/src/proto.rs` (feature `helper-proto`): the types, `Request` and `FromHelper` with their `encode`
  and `decode`, `JobDirs` and the path checks, `Preset`, `Probed::fit`, and the checks of each line; the framing is
  moqui-helper's, re-exported. `crates/moqui-media/src/proto_tests.rs`: every command and line round-tripped, the wire
  form, unknown fields and types, paths held to the job's directories, the bounds of each message, a probe fitted to
  the line, errors that echo no values (`cargo test -p moqui-media --features helper-proto --lib proto`).
- `crates/moqui-media/src/fake/` (feature `fake`): a fake media helper over in-memory pipes, started through
  moqui-helper's `Spawn`: canned probes and thumbnails, progress, one job at a time, `cancel`, a hang, a crash, a memory
  figure over the limit, a version refused, outputs written on request; its tests drive it directly and under the
  supervisor with a progress watchdog (`cargo test -p moqui-media --features fake --lib fake`).
- `crates/moqui-helper/` (features `proto` and `process`): the framing, the version agreement, the lookup of the
  helper's program, and the supervisor with its watchdogs (`cargo test -p moqui-helper`).
- The helper's side is in mr-gpl-helper.
