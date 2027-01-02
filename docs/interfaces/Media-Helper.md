# Media helper protocol

Media the framework cannot decode itself (video, most audio) is handled by a **helper**: `moqui-gpl-helper media`, a
program of its own that links FFmpeg and speaks JSON lines to mr-moqui ([plans/archive/Media.md](../../plans/archive/Media.md) §2.2,
M2). The protocol is mr-moqui's (CC0): `moqui_media::proto` (moqui-media's feature `helper-proto`), which the helper
links too, so the types have one source. It is defined and tested here against a fake helper of mr-moqui's own; the
helper's `media` subcommand is in moqui-gpl-helper, and the server's side is moqui-host's `media` module
([the server's side](#the-servers-side)).

Contents: [the boundary](#the-boundary) · [the supervisor](#the-supervisor) · [framing](#framing) ·
[versions](#versions) · [jobs](#jobs) · [sources in windows](#sources-in-windows) · [commands](#commands) ·
[answers and progress](#answers-and-progress) · [values](#values) · [errors](#errors) · [the server's side](#the-servers-side) · [photos](#photos) ·
[a copy without metadata](#a-copy-without-metadata) · [frames for a model](#frames-for-a-model) · [derived pictures](#derived-pictures) · [code and tests](#code-and-tests)

## The boundary

- **mr-moqui never links FFmpeg or GPL code.** The helper is a separate process from its own GPL-3.0 repository
  (github.com/moqui/mr-gpl-helper), as the mesh's is ([Mesh-Helper](Mesh-Helper.md#the-boundary)); `./moq build`
  builds it beside `moqui`, and the archives and the desktop app carry it there with its source offer
  ([Build-Test](../Build-Test.md#the-gpl-helper)).
- **The helper links mr-moqui's protocol crate**, moqui-media with default features off and `helper-proto` on, which
  brings only serde, serde_json and moqui-helper's framing. `./moq build` patches it to the checkout's own
  `crates/moqui-media` once the helper names it.
- **The server finds the helper** by `media@helper-command`, as the mesh's by `chat/mesh@helper-command`: by default
  `moqui-gpl-helper` beside its own executable, then on the `PATH`; any other value is used as it is
  (`moqui_helper::lookup`).
- **No request carries an FFmpeg option, a filter or a URL.** An app names a preset; an admin's own preset comes from
  the conf only, in the hello. The helper reads and writes only files under the directories each job declares. It
  is started as `moqui-gpl-helper media --root <dir>` (the option repeats) and on Linux holds itself to its roots with
  Landlock before it reads the hello (plans/archive/Media.md D27); every job's directories lie inside a root. Landlock cannot
  widen per job, so the server gives each helper of its pool a root of its own, `runtime/tmp/media/w<N>`, makes that
  helper's job directories under it, and gives the job its source there, the parts it asks for or a copy ([Sources in
  windows](#sources-in-windows)): no helper reaches another helper's jobs or any other directory of the server. It has no database access, no credentials and no network: on
  64-bit Linux a seccomp filter refuses it any new socket, and Landlock holds it from TCP and, on a kernel that has the
  rules, from Unix sockets and from signalling other processes. On any Unix it writes no core file, which would hold a
  user's file, and on Linux it is not dumpable, so the system hands no core to a crash program either (`core_pattern`
  with a `|`) and no other process of its user reads its memory. What the system does not have is a warning in its log, and it goes on with the rest, unless
  the conf's `media@require-sandbox` is on (`--require-sandbox`, off by default): then a helper that Landlock or the
  seccomp filter does not hold answers its hello with `refused` and the reason and ends (exit status 4), and media
  processing is unavailable there, as it always is on macOS and Windows with the setting on. A kernel that has a part of
  Landlock's rules counts as having it. A helper older than the option ends before its hello, so it converts nothing either.

## The supervisor

The server's side of either helper is a layer over one supervisor, moqui-helper's `process` (plans/archive/Media.md §2.3): the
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
  limit (`memory_limit_mb`, above 0, which it sets on itself where the system allows), the threads a job may use
  (`threads`, 1 to 256, from `media@threads`; left out for FFmpeg's own count) and the admin's presets.
- **The helper answers `hello`**: the version agreed on (the highest both speak), its name and version, its FFmpeg's
  version, the decoders and encoders its build has, the hardware accelerations it found working of those allowed,
  the presets it makes, and `missing`, what of its limits on itself does not hold on this system (Landlock, the seccomp filter,
  core dumps, the memory limit), which the readiness check tells and warns of in production. When the ranges do not meet
  it answers an `error` of code `version` and ends with exit code 2.
- **mr-moqui checks the version agreed** is one it speaks (`HelperHello::agreed`); a hello with another ends the link.
- **The version is 6**, and 1 to 5 are still spoken. A new optional field, a new line type or a new value of an open set
  does not change it, unless mr-moqui must know that the helper heeds it: 2 is a transcode's `tags`, 3 a source in windows
  (`HelperHello::reads_windows`; an older helper is given a copy), 4 the command `strip` (`HelperHello::strips`), 5 the command `subtitles`, a transcode's
  `keep_video` and `keep_audio`, and what a probe says of a stream for a player (`HelperHello::has_subtitles`), 6 the command `frames` and the part of a `pcm` (`HelperHello::has_frames`).

## Jobs

- **Every request carries a `job`**, a number mr-moqui gives, unique on the link; every answer, progress line and
  error of a job carries it. The helper runs one job at a time; a second while one runs is answered `busy`. The server
  runs a pool of helpers (`media@workers`).
- **A job declares its directories** (`dirs`): `inputs`, read only (the server's copy of the source, or its window file),
  `work`, the job's own directory, read and written, `max_input_bytes`, the most a copied input may be (from
  `media@max-input-mb`; the helper refuses a larger one), `windowed` for [a source in windows](#sources-in-windows), and
  `max_output_bytes`, the most the job may write (the helper writes no byte past it, leaves no file and answers
  `unsupported`; the server looks at the directory's size too as the job runs). Each directory is absolute, with no `..`,
  not the root, and inside one of the helper's roots.
- **The helper opens inputs itself** through FFmpeg's custom I/O, so no path reaches FFmpeg, and writes an output to
  a temporary name in the work directory and renames it when done. An MP4 is written without faststart (its index at
  the end).
- **Every path of a job is absolute, with no `..`, inside its directories**: an input in `inputs` or `work`, an output
  in `work`. A line that names another is refused as it is read (`bad_request`). The helper checks the files again when
  it opens them (a link out of a directory), and Landlock holds it there whatever it is asked.
- **A job sends progress** as it goes, at least every few seconds; the server takes a job with no event for
  its quiet time as stuck, kills the helper and starts another. A job past its time limit (`media@job-timeout-seconds`)
  is ended the same way; one whose helper says its memory is over the limit (on macOS, which does not enforce one) too.

## Sources in windows

A source is not copied for a job: the helper asks for the parts of it that FFmpeg reads, and the server reads those from
its `ByteSource`. A probe of a film of 3 GB reads 1 to 2 MB of it, its index and first frames, in some 20 ms where a copy
took 2 to 3 s. A sound whose file does not say how long it is (an MP3 without a count of its frames, or
with one of fewer bytes than it has, as two files put together) is the exception: it is read, for two seconds at the most, and its frames are counted, once for its version. Where that is
not enough `durationMs` is a guess, and the audio stream has none. A transcode takes as long as from a copy, or less, and needs no disk for one.

- **A job says so** with `dirs.windowed`: `input`, the path the command names as its input, at which there is no file;
  `bytes`, the size of the whole; and `file`, the job's window file, which lies in its input directory and is there before
  the job is sent.
- **The helper asks**, `read`: a number of its own (`read`), an `offset` and `bytes`, 1 to 1 MiB (`MAX_WINDOW`). The
  server writes them to the start of the window file and answers `window` with that `read` and the `bytes` there are, fewer
  only at the source's end. A job asks for one window at a time: a helper that asks for the next before it has the last is
  ended. The bytes are never on a line, so the limit of a line holds and no log can have them.
- **Without its `bytes`** a `window` says that the source could not be read or is no longer what it was. The helper fails the
  job (`internal`) and leaves no output, and the server gives the caller its own reason, whatever the helper answered.
- **Nothing waits for the other.** The server's reader of the helper's lines only passes a `read` on; the thread that waits
  for the job reads the source, since one in the database needs that thread's context. The helper's loop hands a `window` to
  the job's thread and reads on, so a `cancel` ends a wait. A helper waiting for a window is ended as any other is, by the
  job's time limit, or after the quiet time as a source that gave nothing.
- **The sandbox is as it was**: the window file is a file under the helper's root, on every system. The server opens it as it
  makes it and writes through that handle alone, so a helper that puts a link in its place is not followed.
- **What the helper asks for**: 64 KiB somewhere new, and twice the last window where it reads on, up to 1 MiB; it keeps the
  last four windows, since a file may have its sound and its picture in two places.

A window file was chosen over base64 lines after a trial: 1 GB in windows of 1 MiB passed at 13.6 GB/s against 1.0 GB/s, and a
window of 48 KiB took 9 µs against 72 µs. A second pipe needs `unsafe` code to hand over, and a socket a wider sandbox.

## Commands

mr-moqui to the helper, each with its `job`:

| `type` | Fields | Answered by |
|---|---|---|
| `hello` | `protocol`, `min_protocol`, `client`, `client_version`, `hwaccel`, `memory_limit_mb`, `threads`, `presets` | `hello`, or `error` `version` |
| `probe` | `dirs`, `input` | `probed` |
| `thumbnail` | `dirs`, `input`, `at` (`{"time_ms": n}` or `{"best_of_ms": n}`), `max_width`, `max_height`, `format` (`jpeg`, the default, `png` or `webp`; the shipped build has no WebP encoder and answers `not_available`), `output` | `thumbnailed` |
| `transcode` | `dirs`, `input`, `preset`, `params`, `output` | `encoded` |
| `compose` | `dirs`, `periods` or `periods_file`, `audio`, `width`, `height`, `frame_rate`, `preset`, `params`, `output` | `encoded` |
| `waveform` | `dirs`, `input`, `peaks` (at most 4,000) | `peaks` |
| `pcm` | `dirs`, `input`, `output`, `start_ms`, `end_ms` (a part, from version 6; each may be left out) | `encoded`: 16 kHz mono signed 16-bit little-endian, no header |
| `frames` | `dirs`, `input`, `times_ms`, or `count` with `start_ms` and `end_ms`; `max_width`, `max_height`, `output` | `framed`: the frames of a film as JPEGs ([Frames for a model](#frames-for-a-model)) |
| `strip` | `dirs`, `input`, `output` | `encoded`, its `container` saying what the copy is: `mp4`, `m4a`, `webm`, `matroska`, `ogg`, `wav` or `mp3` ([A copy without metadata](#a-copy-without-metadata)) |
| `subtitles` | `dirs`, `input`, `output` | `encoded`, its `container` `subtitles`: every text track of a film, a JSON line for each cue ([The subtitles of a film](#the-subtitles-of-a-film)) |
| `window` | `read`, `bytes` (left out: the source could not be read) | none; it answers the job's `read` |
| `cancel` | (the job to cancel is its `job`) | none; the job ends with `error` `cancelled` |
| `shutdown` | | `accepted`; the helper ends |

- **`params`** of a transcode are typed and each optional: `max_width` and `max_height` (a box, the aspect kept, never
  scaled up), `video_kbps`, `audio_kbps`, `start_ms` and `end_ms` (a trim), `web_format` (`webm` or `mp4`, for
  `web-video` and `web-audio`), `sample_rate` (8 to 192 kHz, `phone-wav`'s), `loudness` (EBU R128, phone audio),
  `tags` (words for the output's own metadata by name, such as `comment`: at most 8 of 500 characters, no control
  characters). They need version 2: a helper of version 1 passes them over without a word, so mr-moqui refuses such a
  transcode with one (`notAvailable`). `keep_video` and `keep_audio` (version 5, `web-video` only, no trim) copy the
  picture or the sound as it is coded into `web_format`'s container: MP4 holds H.264, HEVC, AV1 and VP9 with AAC, MP3, Opus,
  FLAC and AC-3, WebM holds VP8, VP9 and AV1 with Opus and Vorbis; `unsupported` for any other.
- **`compose`** lays out a call recording (plans/archive/Media.md §2.4): each period's `duration_ms`, `layout` (`grid`, or
  `screen_large`: a screen share large, the cameras in a strip on the right; a grid where the period has no share) and
  `segments`, each with its `input`, `kind` (`camera`, `screen`, `audio`, or `mix`: the mixed sound, the video's
  sound), `name`, `participant` (segments with the same participant are one tile: a person's camera, cut or not, and
  microphone; a screen share is a tile of its own; left out, the name), `start_offset_ms`, `duration_ms`, and the PNGs
  the server made for it: `label` (the name, laid at the foot of the tile's picture) and `avatar` (the person's card,
  shown wherever they have no picture). `audio` is the mixed sound as one file from the video's start, for a request
  whose periods have no `mix` segment. The periods follow one another; a frame is shown at its period's start plus its
  segment's offset plus its own time in its file (its pts from the stream's first timestamp). A person with no
  picture (before their first frame, a camera's last frame two seconds old, a microphone with no camera) shows their
  card, never made-up frames; a screen share holds its last frame to its segment's end. The sound is made continuous
  (silence in its gaps, to the video's end). The size is even (at most 3840 x 2160, at most 16 tiles a period
  (`MAX_TILES`), a day long); `frame_rate` 1 to 60, 30 when left out. `preset` is `web-video` (WebM, VP9 and Opus; MP4,
  H.264 and AAC with `web_format` `mp4` in the `h264` build) or an admin's video preset; `web-audio` makes the sound
  alone (MP3, or M4A) and the size is not used. An input that cannot be decoded is logged by its place and its tile
  shows the card (its sound is silence); a path refused fails the job. Cancel is checked before every frame. A long
  recording's periods do not fit a line (64 KiB): `periods_file` names a JSON array of them in the job's inputs, at
  most 4 MiB (`MAX_PERIODS_FILE`), with `periods` empty; the helper reads it through its own handle and checks the
  whole request as a line's is checked (`Compose::load_periods`). The server always sends them so.

## Answers and progress

The helper to mr-moqui:

| `type` | Fields | What |
|---|---|---|
| `hello` | `job`, `protocol`, `helper`, `helper_version`, `ffmpeg`, `decoders`, `encoders`, `hwaccels`, `presets`, `missing` | The answer to `hello` |
| `progress` | `job`, `fraction` (0 to 1, where known), `processed_ms`, `memory_bytes` | A job's progress |
| `read` | `job`, `read`, `offset`, `bytes` | A part of the job's [source in windows](#sources-in-windows) is asked for |
| `probed` | `job`, `info`: `container`, `duration_ms`, `bit_rate`, `streams`, `tags`, `chapters`, `cover_art` | What a file is |
| `thumbnailed` | `job`, `output`, `width`, `height`, `at_ms`, `bytes` | The picture made |
| `framed` | `job`, `output`, `frames` (each `at_ms`, `width`, `height`, `bytes`), `duration_ms` | The pictures made, one after the other in one file |
| `encoded` | `job`, `output`, `bytes`, `duration_ms`, `width`, `height`, `container`, `video_codec`, `audio_codec` | The file made |
| `peaks` | `job`, `peaks` (each 0 to 255), `duration_ms` | A waveform |
| `accepted` | `job` | The answer to `shutdown` |
| `error` | `job`, `code`, `message` | A job failed (with its `job`), or a fault of the helper's own (none) |

- **A stream** has its `index`, `kind` (`video`, `audio`, `subtitle`, `data`, `attachment`, or another kept as it
  came), `codec` (FFmpeg's name), and where they apply `width`, `height`, `rotation` (a multiple of 90), `frame_rate`,
  `sample_rate`, `channels`, `bit_rate`, `duration_ms`, `language`; and from version 5 `title`, `is_default`, `is_forced`,
  `is_hearing_impaired`, and `codec_string`, its codec as a browser is asked for it (RFC 6381: `avc1.640028`), at most 32 letters,
  digits, `.` and `-`.
- **Tags** go by FFmpeg's names in lower case (`album_artist`), in the answer of `probe#Media` too. They are the container's, and for a file with no video (cover art is none) also those its audio stream alone has, where
  Ogg and Opus keep them; the container's win, and the stream's `language`, `handler_name` and `vendor_id` are left out.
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
  64 streams, 64 tags, 128 chapters, 64 periods, 1,024 segments and 16 tiles a period, 4,000 peaks; a picture's side at
  most 7,680, a window 1 MiB, a bitrate at most 100,000 kbps, a fraction 0 to 1, a frame rate above 0 and at most 1,000 (a composed
  video's 1 to 60).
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

## The server's side

moqui-host's `media` module (feature `media`: Maximal and Enterprise, not Lite; `crates/moqui-host/src/media/`),
with its settings on the conf's `media` element ([Run-Deploy](../Run-Deploy.md#settings-and-the-environment)).

- **The pool** (`pool.rs`): `media@workers` helpers, each a layer over moqui-helper's supervisor with a root of its own
  (`runtime/tmp/media/w<N>`, its `--root`), one job at a time. A caller waits in a bounded queue for a free helper
  (`media@queue`; past it `busy`, and one user's callers, or those with no user, take at most half of it, the rest of theirs waiting beside it, 16 at most and the next `busy`; a request that waits lends its worker's place to the other requests, and is `busy` when as many as may wait so do: as many as the request pool has workers, a quarter of that of those that hold a database connection), at most its own `queueWaitSeconds` (30 by default, held to the job time limit; past
  it `busy`: a long job is run asynchronously by its caller). Each job has its time limit
  (`media@job-timeout-seconds`), the `ProgressWatch` (a minute with no event is stuck; armed before the request is
  written) and the memory limit (`media@memory-limit-mb`: in the hello, which the helper sets on itself on Linux; a
  `progress` whose `memory_bytes` is over it; and on macOS the helper's resident memory, read with `sysinfo` each
  second while a job runs). Each second the pool also looks at the files in the job's work directory, which may be four
  times the source and 1 GiB, or what an administrator's preset says (`max-output-mb`; a compose 1 MiB for each second and 1 GiB, a picture 64 MiB; past it `unsupported`), and at
  the disk (`noSpace` with less than 64 MiB free). Past any of them, or on a crash, the helper is killed, its job fails, and the supervisor
  starts it again with backoff; a helper whose caller stopped waiting is not given to another until it is replaced. A
  helper not installed, refused at its hello, or that ends before its hello makes the pool unavailable: a job is
  answered `notAvailable` at once, never left waiting. The pool is started at boot when `media@enabled`, and again
  when what it runs with changes (the helper's program, the workers, the limits, the presets).
- **A helper without the subcommand** (`subcommand.rs`): before the pool starts, the helper's program is asked
  `media --help` once. A moqui-gpl-helper built without FFmpeg answers `Unrecognized argument: media`, and then no
  pool is started, so nothing starts it again and again with backoff. The startup report says "Media helpers failed:
  moqui-gpl-helper has no media subcommand (built without FFmpeg)", one warning names the program, and
  `get#MediaStatus`, the readiness check and every job answer unavailable with that reason. The program is asked
  again when its file changes (path, size or time), so a helper built again with media is found without a restart.
  Any other answer (not installed, another failure, no answer in 5 seconds) is left to the pool.
- **A job** (`jobs.rs`, `jobdir.rs`, `window.rs`, `resources.rs`): a helper is held first, so a caller refused `busy` or
  waiting copies nothing and the disk the jobs take is bounded by the workers; then the free disk space under the helper's
  root is checked (what is copied and 256 MiB; `noSpace` below it, where the system says it: Unix); then the job's directories
  `<root>/job-<pid>-<n>/{in,work}` are made and its source given: in [windows](#sources-in-windows), of any size, or for a
  helper of an older protocol copied into `in`, at most `media@max-input-mb`. A probe, a thumbnail, peaks and a transcode read
  in windows; a recording's many short segments are copied (below). What a job may write is counted of a source of
  `media@max-input-mb` at most. The output the helper names
  is taken only when it is the path asked for (`JobDirs::holds_output`), a plain file and no link, and is named by
  what it is (the answer's `container`, else the file's first bytes), not by what was asked: a poster is the helper's
  JPEG, and a PNG asked of a helper that makes JPEG is kept as a JPEG. It is stored through the resource facade, and
  the job's directory removed, done or failed.
- **One version of the source** (`window.rs`): each part read, for a window or a copy, is checked to be of the content the job
  began with, by the source's size and tag, and for a local file by the file being the one opened, with its size and time. A
  source that is written to, ends early or cannot be read fails the job (`failed`), with nothing kept of it and no failure
  mark; so does one that is no longer the version the answer would be kept under when it is opened. A file put in the place
  of a local one does not disturb a job that reads the old one.
- **Variants** (`variant.rs`): a thumbnail or a preset's output of a source, kept under `media@variant-location`
  (`runtime://tmp/media-variant` by default) as `<first two>/<key>.<extension>`, the key 40 hex digits of an
  HMAC-SHA-256, keyed from the server's own secret, of the source's location, its version (the version name, else its
  size and time) and what was made. A caller with authorization disabled may say the content instead (`define#KnownContent`:
  `contentName`, while the source has `contentTag`): then the variant is of that name wherever the file is, equal files share it, and
  a job first compares what it opened with `quickTag`. A new version gets a new variant; requests for one being made share its job: each
  waits for it at most its `queueWaitSeconds`, 16 of one user's at once, and is `busy` past either. A
  variant is written under a temporary name (`.part-`) in its folder and renamed into place, so a reader never takes a
  half-written one. A WebP thumbnail is refused (`unsupported`) before any job when the helper's encoders have no
  WebP, as the shipped builds have none.
- **Peaks** (`get#MediaPeaks`, `moqui_host::media::peaks`): a waveform for a player, `count` peaks (16 to 2,000, 200
  by default) each 0 to 255 and the duration, from the helper's `waveform`, kept like a variant (its keyed name with
  the count, `.json` holding `durationMs` and `peaks`) and expired by the same sweep; `made` is false when kept.
- **The probe cache** (`probe_cache.rs`): what `probe` found of a source's version, kept like a variant (its keyed name
  with `probe`, `.json` holding the answer and its figures) and expired by the same sweep. A version probed before is
  answered from it with no job (its name changes when a probe says more than it did, or by other names), and requests for one being made share its job; `get#CachedProbes` reads it alone for a list of sources (location, version name, size
  and time, as the resource facade's change says them) and never runs a job, so `list#Folder` shows a duration only
  once something probed the file. Without the feature it answers nothing kept.
- **Failure marks** (`probe_cache.rs`): a probe or a variant whose job failed in a way a retry would not mend
  (`bad_input`, `unsupported`) is answered that failure again for six hours with no job, so a bad file is not
  read again on every open; the mark is kept like a variant (its keyed name with `failed` and what was asked) and
  swept with them. `get#MediaVariant` with `keptOnly` runs no job: the variant kept, or `preparing` (being made here),
  `notReady`, or why it cannot be made (`moqui_host::media::variant_state`).
- **Files** (`FileServices.xml`, plans/archive/Media.md §2.5): `get#Preview` answers a video's poster (`make#Thumbnail`, at least
  320 px), duration and size and an audio file's duration and 200 peaks, kept under `runtime://tmp/preview` as the
  other kinds; without a helper, or when a job fails, kind `none` with no error. `get#PlaybackVariant` answers the
  state of the `web-video` or `web-audio` variant of a file a browser cannot play (`ready` with its location,
  `preparing`, `notReady`, `unavailable` with the reason), its access checked as `get#Preview`'s, and never transcodes
  in the request: with `start` it starts the job on a service worker (requests for one variant share its job). The
  Files screen starts it with `playPrepare` (a POST with the session token, so no cross-site link starts one), asks
  `play` with `check` until it is ready, and plays it from `play`, which sends only a variant kept; the original stays
  the download. With `media@variants-at-upload`, `upload#Resource` registers `make#DriveMediaVariant` for each video or
  audio file to run once its change commits (never after a rollback): the file probed, and given its variant unless
  its type and codecs are ones browsers play (types WebM, MP4, M4A, AAC, Ogg, MP3, WAV, FLAC; codecs H.264, VP8, VP9,
  AV1, AAC, Opus, Vorbis, MP3, FLAC, PCM). It waits at most five seconds for a helper, so uploads do not hold a
  person's preview back: busy leaves the variant to the first play; a failure is logged and the upload never waits.
- **The sweep**, `expire#MediaVariants` (daily, in Rust, `expire.rs`): variants made more than `media@variant-days`
  ago, and temporary names and job directories a crash left (a day old). The helpers may write under their roots, so
  the sweep reads every entry without following it, passes over links, and removes only the names it makes (`w<N>`
  roots' `job-*` directories; `<2 hex>` folders' variants by their key).
- **The services**, `org.moqui.media.MediaServices` (`MediaServices.xml`, `services.rs`; internal): `probe#Media`,
  `make#Thumbnail`, `transcode#Media` (to an `outputLocation` an internal caller names), `get#MediaVariant`,
  `prepare#WebVideo` and `prepare#Subtitles` ([What a player waits for](#what-a-player-waits-for)),
  `get#MediaPeaks`, `get#CachedProbes` (`probe_cache.rs`), `get#MediaStatus` (System › Monitor › Media),
  `check#MediaReadiness` (the readiness provider `media.helper`) and `expire#MediaVariants`, with `compose#Recording`
  and `remove#MediaVariants` for call recordings (below). Each names its source by `driveId` and `path`, the caller's
  view access checked first as `get#Preview` checks it, or by `location` from a caller with authorization disabled. A
  refusal of the request adds an
  error; a job that could not run or failed answers `reasonCode` and a fixed message with no error. The detail (which
  may name a path or carry the helper's words) is in the log and the Monitor's failures only. Without the feature the
  same services (`media_off.rs`) check access and answer `notAvailable`.
- **A call recording** (`compose.rs`, `cards.rs`, `drain.rs`): `compose#Recording` (for a caller with authorization
  disabled: CallRecordingServices' export) takes the recording's manifest (its periods' cameras, screen shares and
  mix with their locations, names, participants and offsets, and the names and small avatars of the people with a
  tile; microphones are heard in the mix, and a person has a tile only with a camera or a screen share; names lose
  their control characters), draws a label PNG for each name (white on a
  translucent bar) and a card PNG for each person (their avatar in a circle, else their initials, on a colour of their
  name, the name under it) with ab_glyph and the Atkinson Hyperlegible Next TTF of `src/media/fonts` (SIL OFL-1.1),
  copies every segment into the job's directory once a helper is free (the disk for them all checked first), writes
  the periods to a file of the job, runs `compose` and streams the output to `outputLocation`, refused when it is
  over `maxBytes`. It waits a minute at most for a helper (`busy` past it); its time limit is three times the
  recording's length and five minutes, at least `media@job-timeout-seconds`, at most a day, and a longer recording
  (over 7 h 58 min) is refused. The job runs on a framework thread of its own while the service calls its caller's
  `progressService` with `fraction` every two seconds; an answer `cancel: true` cancels it in the queue, between the
  files copied in, or at the helper's next progress line (the pool's `run_cancellable`, which also takes the job's own
  time limit). `drain#RecordingExports` wakes the exports' drain: one thread of the process that claims the waiting
  exports oldest first, one running for each user, and runs each on a framework thread as its requester, at most
  `media@workers` at once, never on a service worker; an export the helpers were too busy for waits again.
  `remove#MediaVariants` (authorization disabled) removes the variants `get#MediaVariant` made of a source with given
  presets through `media::forget` (a recording's playback variants, when it is deleted). The font's licence travels with the binary
  (`media::FONT_LICENSE`).
- **Photos** need no helper: `read#ImageInfo` and `copy#ImageWithoutMetadata` of the same `MediaServices` are in moqui-core
  and in every package ([Photos](#photos)), as `read#SoundInfo` is ([Sound files](#sound-files)) and `read#Subtitles`
  ([Subtitles](#subtitles)).
- **For code of the server**, the same in process: `moqui_host::media::{probe, thumbnail, variant, transcode, peaks,
  compose, forget, status, available, web_video, subtitles}`, which check no access.

## Photos

`crates/moqui-core/src/service/photo/`, with no helper and no `media` feature. Both services name their source as the others
do, and answer `unsupported`, `notAvailable`, `badInput`, `refused` or `failed` with no error for a file they cannot read
or copy. MediaServices.xml has each parameter.

- **`read#ImageInfo`** says what a photo's metadata says (EXIF, XMP and IPTC of a jpeg, png, webp, tiff or HEIC): when it was
  taken, where, with what camera, lens and exposure, its size as shown, rating, keywords, title and caption, and for each
  which place it came from. No pixel is decoded. The server finds the blocks of metadata, and a process of its own reads
  them; of a file on a far storage only those parts are fetched, but for a HEIC, which is read whole.
  - **A date** is the clock's where the photo was taken. `takenDay` and `takenLocal` are right without a zone; `takenDate`,
    the instant, is there only when the file says the zone, which many cameras do not. EXIF's original date goes first,
    then XMP's and IPTC's, and EXIF's date of change last.
  - **Words** go the other way: XMP first, then IPTC, then EXIF, as programs for photos write XMP.
  - A raw file that is a tiff inside (DNG, NEF, ARW, CR2) gives its date, place and camera, and no size.
- **`copy#ImageWithoutMetadata`** writes a copy that says nothing of the photo and holds no preview, for a viewer who may
  not see where it was taken. The color profile and the way up stay. A jpeg, png or webp keeps its picture bit for bit. A HEIC
  or tiff is drawn again as a jpeg of quality 93, at most 64 megapixels: taking the metadata off a HEIC's own picture would
  leave its previews, depth and gain maps and a film beside it. The copy is read again before it is written. A caller
  gives out `outputLocation` only, and never the photo when there is none.

## Sound files

`read#SoundInfo` (`crates/moqui-core/src/service/sound/`) says what a sound file says of itself, with no helper and no `media` feature: its
length, title, artist, album, album artist, composer, genre, date, track, disc and compilation, its chapters, and whether there is a cover in it.
It reads MP3, MP4 (M4A, M4B), FLAC, Ogg with Vorbis or Opus, WAV and AIFF. The answer is shaped as the `info` of `probe#Media`, with the
same names of tags, so a caller asks this first and the helper for every other kind.

- **What is read**: the server finds the blocks of metadata by the file's own table of parts and a window of 16 KB, and a process of
  its own reads them. A song costs some kilobytes of its storage. A cover is passed over and not fetched, but of an Ogg, whose comments have it among them,
  and of an ID3 tag that was made safe as a whole.
- **The file is anyone's.** However its parts are in one another, a file is looked into 20,000 times at most, and 4,096 blocks of 4 MB together are taken
  (beside them 24 MB of tags that have to be read whole). A tag in a WAV or AIFF ends with its chunk. All of it, the other process too, has 30 seconds, after which the
  answer is `failed`.
- **Texts** are in the encoding that the file names. One that says Latin-1 and is UTF-8 is read as UTF-8, and other bytes with no encoding as Windows has them in the west.
- **The first that says a thing counts**: the newer ID3 tag before an APE tag at the end of an MP3, and that before the 128 bytes of old, a tag in a WAV before its own list.
- **The cover** is what `get#DerivedPicture` makes its pictures of: the front cover where a picture says that it is, else the first, at most 16 MB.

## A copy without metadata

`MediaServices.copy#MediaWithoutMetadata` (moqui-host's `media::plain`, the helper's `strip`) makes a copy of a video or sound file
for who may play it and not see where it was made. For photos see [`copy#ImageWithoutMetadata`](#photos).

- **The picture and the sound are the file's own**, not coded again. The copy is an MP4 (M4A for sound alone) where that takes them,
  a WebM, Ogg, WAV or MP3 of one of those, and else Matroska, which not every browser plays (old cameras' sound, AVI, WMV).
- **What stays**: how the picture is turned, its color and HDR (Dolby Vision too), the languages of the sound, and where chapters begin
  and end, without their names. Of a sound file that names an artist or an album the title, artist, album and track stay. A title
  alone goes: a recorder names its recording by the place.
- **What goes**: every other word of the file, its streams and chapters, all dates, every stream of data (a phone's or an action camera's
  track of places), subtitles (a drone writes its position there), attachments, covers, a second film. What is inside
  the picture's own data is overwritten in place, but for a list of what a decoder or a screen needs: H.264 and HEVC units and messages (camcorders write
  date and place there), AV1 units and metadata, the units and user data of MPEG-1, 2 and 4 and VC-1, the segments of Motion JPEG. The private data of a
  codec is made anew of what is known of it, and what FFmpeg has beside a packet is dropped, but for how much of its sound is silence.
- **Sound is held to its frames.** MP3, AAC with ADTS headers, FLAC, AC-3 and AMR say how long each frame is (FLAC by its checksum), and what is no frame, as a tag
  between two joined files, is left out. Of Opus, Vorbis, ALAC, WMA, PCM and the AAC of an MP4 the container says it, so the copy has each packet as it was. A WAV that
  does not say how long its sound is, or says it wrong, ends where the chunks after it begin. In a file of nothing but frames (MP3, ADTS, AMR) a frame that no other
  and not the file's end follows goes too, as one that was cut off takes a part of the tag after it along: the last frame before a tag, some hundredths of a second. The end of an AMR file, and the last frame of an MP3 or ADTS file,
  may lose what could be text.
- **A trimmed film** still has what was cut away, and the copy has less of it: nothing after the end but a picture or two that the last ones need, which are then shown,
  and before the start the pictures from the last whole one on, often up to 5 seconds or more, and up to 0.1 second of sound, **marked as not shown but there** for who looks into the file. To begin at the
  start itself the film would have to be coded again.
- **What a copy still says**: that FFmpeg wrote it, but no version; the file's name, which the caller gives; how it was coded, which can hint at a kind of
  camera; a clock's time of day where a stream's timing has one (H.264 picture timing, the groups of MPEG-2), without a date; the name of an MPEG-4, ProRes, MP3 or
  AAC encoder within its data; what an encoder put inside a frame of sound beside the sound (AAC, MP3, AC-3 and ALAC have room for it), which takes decoding
  to tell; closed captions; and what is seen and heard.
- **Read again**: the helper reads the finished copy to its end by the same rules. One that says more, is turned another way, shows what was not shown, lacks a stream or a part, or ends
  at another time is removed and the job is `unsupported`.
- **Not made** (`unsupported`): of a codec that nobody has looked into, such as DV, whose tapes have the date and place in each picture, or DTS; of an old QuickTime film whose index is compressed; of a film made of
  several pieces of its file, or trimmed at the start where the copy cannot be an MP4; of one that changes how it is coded on the way; of a WAV without a length whose
  end cannot be told, or that has over 64 MiB and no chunks after its sound; of files joined to one whose times begin anew (Ogg). Never made
  is a copy of a file over the store's limit (`refused`), or without a helper, or with one older than protocol 4 (`notAvailable`).

**It never waits.** The answer is `copyLocation`, or `preparing` while a thread of the server has the copy made (one for a file, however many ask), so a page asks
again in a few seconds. At most 16 are made or wait at a time, and 4 for a user; the next is `busy`. A failure is answered again for ten minutes, or six hours
when it is the file's.

**The store** (`media/plain-copies`, 20 GB, a folder of the server's disk) names a copy as a [variant](#the-servers-side) is named, by the place and version of its file or by its content.
A copy is as large as its file, so the limit is held over the whole folder before one is added: what was not played for longest goes. While a copy is made, the
disk needs twice its size and the margin of a job; `noSpace` says that it has not.

**Measured** (release build, NVMe disk): a phone's film of 4.8 GB, 78 minutes, was copied and read again in 3 to 5 s with 81 MB of the helper's memory, which holds the
index of the copy. An audiobook of 4 hours took 0.5 s.

## What a player waits for

`prepare#WebVideo` and `prepare#Subtitles` (moqui-host's `media::wanted`), for a player whose browser does not play a film, or
that shows the subtitles inside one. MediaServices.xml has each parameter and reason code.

- **They never wait.** The answer is where the file is, or `preparing` with `isWaiting` while other films go before it and
  `fraction` once it is known how far it is. The player asks again every few seconds. One job makes it for all who ask.
- **`prepare#WebVideo`** makes the `web-video` that `get#MediaVariant` makes and answers. With `keepVideo` or `keepAudio` that part stays as it
  is coded, for a player that can play it: a film in Matroska, or with a sound that the browser lacks, is ready in the time of reading
  it, in place of hours. The container is MP4 or WebM by the picture. What none holds is converted, and so is all of a film
  whose streams the helper could not keep after all.
- **A few at a time.** Of `media@conversions` (1) films the picture is made anew at once, always fewer than `media@workers` where those are 2 or
  more, so that pictures and lengths go on. The others wait in their order, and a film that keeps its picture waits for none of them.
  At most 16 wait or are made, and 4 for a user; the next is `busy`.
- **Broken off** when nobody asked for `media@conversion-idle-minutes` (10). What was made of it goes, and the next ask begins anew. A conversion
  may take a day.
- **Kept** as variants are, for `media@variant-days`; a failure is answered again for ten minutes, or six hours when it is the file's.

**Measured** (debug build of the helper): twenty seconds of H.264 with AC-3 in Matroska were an MP4 with Opus in 0.1 s.

## The subtitles of a film

The helper's `subtitles` reads a film once and writes the text of every track that is text (SubRip, WebVTT, ASS, and those of MP4), as lines of
JSON in the order of the film: `{"s": 2, "b": 1000, "e": 3000, "t": "<i>Good morning</i>\nBob"}`, the stream's `index`, the times in
milliseconds and the text as SubRip has it (`moqui-media`'s `SubtitleCue`). At most 64 MiB, 8 KiB a cue. The events of ASS lose their
styles and drawings; bold, slanted, underlined and a place stay. Those of a DVD or a Blu-ray are pictures and are passed over.
`prepare#Subtitles` keeps the file, and `read#Subtitles` reads one track of it.

## Frames for a model

A model that sees pictures is shown a film as frames of it, each with its time (`get#VideoFrames`). They are asked by their
times, or as a count (`MAX_FRAMES`, 64) evenly over a part: each from the middle of its share, so neither the black first
frame nor the last is among them. The frame of a time is the one shown then, the last that is not after it, and is given
once where two times fall on it. All are turned as they are shown, within a box of 672 pixels unless the caller says
another, up to 1280.

The helper seeks to the keyframe before a time where that is ahead of what it read, so a few frames of a long film are read
in little of it. In a film whose seeks go back, for want of an index or of keyframes, it reads through once. The pictures are in one
file, so that a job has one output, and the server takes them apart by their lengths. Nothing of them is kept: they are asked again.

An agent's read tool writes nothing, so under the read fence a probe is answered and not kept, and nothing is begun
(`prepare#Subtitles`). `DocumentSourceServices.prepare#Film` does both as the user sends the film.

A model that hears is given the sound of a part too (`get#SoundPart`): the job `pcm` with `start_ms` and `end_ms`, five minutes at
most, cut by the server into WAV files of 10 seconds, so that each has its time: a model tells which piece it heard a thing in,
and no closer. A helper older than version 6 would give the sound of the whole film, so it is not asked. Nothing is kept of it either.

## Subtitles

`read#Subtitles` (`crates/moqui-core/src/service/subtitle.rs`), in every package and with no helper, makes a file of SubRip or WebVTT, or a
track [out of a film](#the-subtitles-of-a-film), into WebVTT, which a browser shows over a video.

- **It is written anew.** What stays is when a text is shown, its lines, `<b>`, `<i>`, `<u>`, and its place (WebVTT's settings, each checked, or
  `{\an8}`). Other tags of subtitles go without a trace: fonts and colors, who speaks, classes, languages, the times of words. So do styles,
  regions and notes. Everything else is text, with `&`, `<` and `>` written by their names.
- **Letters**: by the mark at the file's start, as UTF-16 where every other byte is 0, as UTF-8 where the bytes are that; else as the systems of
  `languageTag`'s language wrote them (Windows-1251 of Russian, Shift JIS of Japanese), or Windows-1252.
- **Limits**: 8 MB, read and written, 50,000 cues, 2,000 characters a cue, a hundred hours. Each line is read once. A file with no subtitle in it is `badInput`.

## Derived pictures

What is read of an e-book's package ([Books](Books.md)) is kept in the same store, by the same names and limit.

`crates/moqui-core/src/service/derived/`, in every package that reads images, with no helper but for a video's poster: the
pictures that a page of many photos, videos or covers shows. `get#DerivedPicture` answers where the picture of a file is that
fits 320, 960 or 2048 pixels, with its width and height, a `placeholder` to paint before it is there, and the file's own size.
MediaServices.xml has each parameter and reason code. The other two are `make#DerivedPictures` (one file ahead, for a job) and
`remove#DerivedPictures` (a file that is deleted for good).

- **What it is made of**: a picture of a kind the image module reads, a cover's image file, the cover in a [sound file](#sound-files) or in an EPUB, a PDF's first page by the
  browser that makes PDFs ([Books](Books.md#what-the-server-says-of-a-pdf)), or a video's poster by `make#Thumbnail`. It is upright, in sRGB, with none of the file's metadata, and never larger than the file's own. The
  process that decodes the photo scales it too, so the server holds the file and the small pictures, and never the whole canvas.
- **Its name** is the content's SHA-256, under a keyed hash. So a file that moves keeps its pictures, and equal files have them
  once. The tag that a storage gives a content (`dbresource://`, `git://`) leads there without the file being read. The size
  and time of a file on a disk are no such tag, as two files may share them: they hold for that path alone, and a file moved
  on a disk is read once more, found by its hash and not decoded. Where the disk keeps no mark of a file (FAT, and FUSE and SMB on
  Linux) its first and last 64 KiB are read each time too. A video there has its poster made again.
- **Access**: the store answers nobody. The services check it as the others here do, before anything is looked for, and a
  caller's `contentTag` chooses nothing: which content a file is of is what its storage answers now.
- **The limit** (`media/derived-pictures@max-mb`) is held for each of the store's 256 folders with an even part of it, by who
  adds a file: it lists that folder and removes what was not used for longest, of one day's the largest first. So it holds with
  any number of workers, and of servers that share the folder, with nothing counted elsewhere. What was made or used in the last
  ten minutes goes last. The daily `expire#MediaVariants` does the same for every folder, for a limit that was lowered.
- **Last used** is the file's access time, set by a view only when it is over a day old. The time of change stays, so
  browsers keep what they have. A tool that reads every file of the store (a backup) spoils the order, and none needs to.
- **Failures** (`badInput`, `unsupported`, `refused`) are answered again for six hours without another try. `busy`, a helper or
  a storage that is not there, and a process that did not start are not remembered.
- **Many at once** (`turns.rs`): a page of 60 photos over an empty store asks for all of them together. Pictures are made at one
  place fewer than `resource-facade@image-max-concurrent` (one, of its two), so other work on images goes on. Who asks for one
  that is being made waits for that work. Six requests wait at most, each for `queueWaitSeconds` (10); any other is `busy` at
  once, and the page shows the placeholder and asks again in a second or two. So a page holds at most seven of the server's
  request workers. A job waits behind every person.

**Formats, measured** with the made-up photos of 12 and 48 megapixels that the choice was made on (detailed ones of 1.4 to 4.5 MB
at 12 megapixels; a release build, one core, the longest side in pixels):

| | 320 | 960 | 2048 | The three |
| --- | --- | --- | --- | --- |
| JPEG, quality 75 (used) | 15 to 32 KB, 1 ms | 89 to 265 KB, 11 ms | 298 to 1,056 KB, 48 ms | 0.4 to 1.3 MB, 60 ms |
| Lossy WebP, quality 75 | 7 to 25 KB, 7 ms | 36 to 202 KB, 53 ms | 102 to 733 KB, 230 ms | 0.15 to 0.95 MB, 290 ms |
| Lossless WebP (used where a picture is transparent) | 115 to 170 KB | 0.8 to 1.5 MB | | |

Lossy WebP takes some 60% of the bytes, and only a C library writes it, which [new dependencies may not
bring](../Build-Test.md#native-code-and-c-libraries).

**Time and memory** of the process that decodes and scales, its start and the pixels it hands back included, all sizes of one
call from one decode (the server holds the photo's file and those pixels, 12 MB for the three, beside it, and the encoding above
comes on top: a whole call takes 70 to 90 ms for the small size of 12 megapixels and some 250 ms for the three). A cold page of 60 photos of 12 megapixels at 320 so takes some five seconds of its one place.

| | 320 | 320 and 960 | The three |
| --- | --- | --- | --- |
| 12 megapixels | 60 to 80 ms, 95 MB | 85 to 105 ms, 125 MB | 150 to 175 ms, 185 MB |
| 48 megapixels | 250 to 280 ms, 240 MB | 275 to 305 ms, 300 MB | 370 to 395 ms, 400 MB |

**What 5 GB hold.** 40,000 photos at all three sizes would take some 36 GB as these JPEGs, and 22 GB as lossy WebP: a picture of
2048 pixels alone is some 0.7 MB. At 320 pixels they take 1.2 GB, and at 320 and 960 some 8 GB. So a job makes the small size ahead
(the default of `make#DerivedPictures`), and the larger ones are made when a photo is opened and go first when room is needed.

## Code and tests

- `crates/moqui-media/src/proto.rs` (feature `helper-proto`): the types, `Request` and `FromHelper` with their `encode`
  and `decode`, `JobDirs` and the path checks, `Preset`, `Probed::fit`, and the checks of each line; the framing is
  moqui-helper's, re-exported. `crates/moqui-media/src/proto_tests.rs`: every command and line round-tripped, the wire
  form, unknown fields and types, paths held to the job's directories, the bounds of each message, a probe fitted to
  the line, errors that echo no values (`cargo test -p moqui-media --features helper-proto --lib proto`).
- `crates/moqui-media/src/fake/` (feature `fake`): a fake media helper over in-memory pipes, started through
  moqui-helper's `Spawn`: canned probes and thumbnails, progress, one job at a time, `cancel`, a hang, a crash, a memory
  figure over the limit, a version refused, outputs written on request, windows asked for and kept; its tests drive it directly and under the
  supervisor with a progress watchdog (`cargo test -p moqui-media --features fake --lib fake`).
- `crates/moqui-helper/` (features `proto` and `process`): the framing, the version agreement, the lookup of the
  helper's program, and the supervisor with its watchdogs (`cargo test -p moqui-helper`).
- `crates/moqui-host/src/media/tests.rs`: the pool, the jobs and the variants on the fake helper: the hello's
  settings, a full queue refused `busy`, the time limit, a job stuck with no progress, the memory limit by progress
  and by resident memory, a crash and the restart, a helper not installed or not speaking the protocol answered not
  available, an output outside the work directory refused, a copied source bounded, the job directories removed, a
  variant made once and a new version's made again (`cargo test -p moqui-host --lib media`); and, opt in, a real probe
  and thumbnail with the built helper (`MOQUI_GPL_HELPER=<path> cargo test -p moqui-host --lib media -- --ignored`).
  `runtime/components/base/framework/test/MediaServices.spec.js`: access refused and not available without a helper.
- `crates/moqui-host/src/media/window_tests.rs`: a source too large to copy read in the parts asked for, one that changes
  failing its job with nothing stored, a local file read as the version opened, a source that gives nothing held to the
  quiet time and the time limit, two windows asked for at once refused (`cargo test -p moqui-host --lib media::window`).
- `crates/moqui-host/src/media/subcommand_tests.rs`: shell scripts as the helper, one with the subcommand, one
  without it (asked again once the file changes), and one that fails another way or is not there
  (`cargo test -p moqui-host --lib media::subcommand`, unix only).
- `crates/moqui-host/src/media/probe_cache_tests.rs`: a probe on the fake helper kept and answered again with no job,
  two at once sharing one job, a file the helper cannot read marked and answered so for a while, the name a listing
  computes the one a probe writes, both swept as variants. `runtime/components/base/framework/test/FilePreviewMedia.spec.js`:
  the Files side without a helper (previews kind `none`, playback `unavailable` with `notAvailable` and nothing started,
  no durations listed, an upload with variants at upload not held up) and its access. The acceptance spec
  `test/acceptance/MediaFiles.spec.js` walks it with the real helper: an upload of a WebM and an MP3, the poster,
  durations and peaks, a playback variant `notReady` until started and then `ready`, the web variants by their first
  bytes, a variant made at upload (`./moq accept framework --spec MediaFiles`).
- `crates/moqui-host/src/media/compose_tests.rs`: the `compose` request built from a recording's manifest (periods,
  offsets, tiles by participant, a screen share, an empty period left out, the sound alone), and `cards_tests.rs`: the
  labels and cards drawn (`cargo test -p moqui-host --lib media::`). `runtime/components/base/framework/test/
  RecordingExport.spec.js`: an export's access, quota and no-helper refusals, and the delete.
- The helper's side of windows is in moqui-gpl-helper (`src/media/window.rs`; `tests/media.rs`: each job answers on windows
  what it answers on the file, a probe and a poster of a film of 3 GB ask for at most 512 KiB, its index at the front or at the
  end, a window not to be had, a cancel while waiting).
- The helper's side of a recording is in moqui-gpl-helper (`src/media/compose.rs`; its tests make tiny VP8, Ogg Opus and PNG inputs and
  measure the output: tiles, cards in a gap, the screen share large, the sound alone, cancel, a refused path, and a
  flash in the picture within a frame of its tone in the sound).
- `crates/moqui-host/src/media/plain_tests.rs`: a copy without metadata on the fake helper: kept under what the helper made, the store's limit, one job for a
  copy and a few for a user (`cargo test -p moqui-host --lib media::plain`). What a copy says is tested in moqui-gpl-helper (`src/media/scrub_tests.rs`;
  `tests/media.rs`: a phone's film with a track of places, music and a recording, from windows, cancelled), and who gets one in mr-mantle's `MediaAccess.spec.js`.
- `crates/moqui-core/src/service/derived/tests.rs`: derived pictures: the sizes upright and with nothing said of the photo, one
  made once and kept when its file moves, two files of a disk with one size and time told apart, failures remembered, the
  limit with one writer and with several, a page of 60 in turn with a place left to other work, a person before a job
  (`cargo test -p moqui-core --lib service::derived`). Their access is in `runtime/components/base/framework/test/PhotoInfo.spec.js`.
