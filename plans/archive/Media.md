# Media

Status 2026-12-10: done and archived. M0a, M0c, M1, M2, M3 and M4 are built (§2.1 to §2.5): HEIC in the image module;
the media helper with its job runner (`moqui-helper`, `moqui-media`, `crates/moqui-host/src/media/`, the GPL helper's
`media`, [Media-Helper](../../docs/interfaces/Media-Helper.md)); media in Files, chat and phone audio; recording exports.
Measured on macOS arm64 (2026-12-08) and Linux x86-64 (2026-12-10, §2.2, §2.4). The GPL helper's executable is
`moqui-gpl-helper` (its repository and crate are still `mr-gpl-helper`), and the packages carry it by default with
its source offer, the source release its source (D30). M10, the codec-patent read, aarch64, Windows and the rest of §7
are in [Future-Plans](../Future-Plans.md#media).

This is the media half of the first pass of 2026-12-05; the other half is
[Machine-Learning](Machine-Learning.md). It was split and corrected the same day after a review against the
code. The direction and the decisions of §5 are the user's of 2026-12-05:

- HEIC and HEIF read by a pure-Rust decoder in the main binary.
- FFmpeg in `moqui-gpl-helper`, used at once for call recordings and general business media, and later for streaming in
  mr-home.
- The helper ships in the packages, and what it makes is royalty-free by default (D21, D22).
- The Signal adapter stays in [Future-Plans](../Future-Plans.md#comms) (D4).

The goal: a file, a photo or a recording is something the framework can show, play and convert, with no service the
operator installs.

Sections: [1 what is there](#1-what-is-there) · [2 design](#2-design)
([2.1 HEIC](#21-heic-and-heif-in-the-image-module), [2.2 media helper](#22-the-media-helper-ffmpeg-in-moqui-gpl-helper),
[2.3 media jobs](#23-media-jobs-on-the-server), [2.4 recordings](#24-call-recordings),
[2.5 business media](#25-general-business-media), [2.6 streaming](#26-groundwork-for-streaming-in-mr-home)) ·
[3 phases](#3-phases) · [4 tests](#4-tests) · [5 decisions](#5-decisions) · [6 open points](#6-open-points) ·
[7 later and not in scope](#7-later-and-not-in-scope)

## 1. What is there

Read from the code on 2026-12-05.

| Area | Now | Where |
| --- | --- | --- |
| Images | The image module reads and writes jpg, png, gif, tiff, webp and bmp through `image` 0.25, behind moqui-core's `image` feature (Enterprise, Maximal and Debug; not Lite). Decoder limits: no side over 30,000 px, at most 64 MP read from the header before any decode, a concurrency slot (SEC-SCR-85). HEIC is not read: a chat attachment goes as it is and most browsers cannot show it; Files has no thumbnail. (As of 2026-12-05; M1 changed the HEIC part and put `image` in Lite, §2.1 and §3.) iMessage photos come as JPEG because BlueBubbles converts them. `moxcms` is already linked through `image`. Of EXIF only the orientation is read; rich-text uploads strip EXIF and XMP on purpose (SEC-CLI-96). | `crates/moqui-core/src/service/images.rs`; `chat_bridge_web.rs:80`; [Comms](../../docs/tools/Comms.md) (HEIC "as they are"); [iMessage](../../docs/interfaces/iMessage.md) |
| File previews | `get#Preview`: an image thumbnail, a PDF's first page drawn by the PDF engine's Chromium, a spreadsheet's first rows, a text excerpt. Nothing for audio or video. It checks the caller's view access to the drive first. | `FileServices.xml` `get#Preview` |
| Call recording | Each track as sent, with no transcoding (Opus in Ogg, VP8 in WebM), and the mixed audio as Ogg Opus. Media time starts at each segment's first frame; `CallRecordingSegment.startOffsetMs` places a segment in its period. `find#Recordings` answers the segments by period with their source, name, offset and duration. Playback plays the tracks together in the browser. No composited video export: Comms-Framework §6.4 left it to "ffmpeg or a browser recorder process … with its own license review". | `crates/moqui-rtc/src/record/` (its Ogg writer in `crates/moqui-audio/src/ogg.rs`); `CallRecordingServices.xml`; [Call-Recording](../../docs/interfaces/Call-Recording.md); [Future-Plans](../Future-Plans.md#comms) |
| Phone audio | Voicemail is Ogg Opus (`convert#GreetingAudio`, moqui-audio's Ogg writer and reader and the Opus codec, `opus-rs`). Greetings and IVR prompts are uploaded as WAV or Ogg Opus; the files of `voicemail@prompt-location` must be 16-bit PCM WAV; hold music is WAV or Ogg Opus. | `crates/moqui-host/src/sip/audio.rs`, `crates/moqui-audio/`; [Voicemail](../../docs/interfaces/Voicemail.md#prompts); [SIP](../../docs/interfaces/SIP.md) |
| FFmpeg | Only the test client's video runs an installed `ffmpeg` (frames to VP8 WebM). | `crates/moqui-host/src/test_client/video.rs` |
| The GPL helper | `moqui-gpl-helper`, GPL-3.0, one binary with a subcommand per helper; `meshtastic` only. JSON lines over stdin and stdout, with types from a CC0 module of mr-moqui (`moqui-mesh` `helper-proto`). The supervisor is moqui-mesh's `helper` feature (`helper/network.rs`: the hello and version check, restart with backoff, a hung helper killed, the process group, a scrubbed environment); the lookup beside the binary and then on the `PATH` is in moqui-channels. `./moq build` builds the helper for the packages with the mesh. mr-moqui's tests use a fake helper. Its health shows per radio on System › Chat Bridges. | `helpers/mr-gpl-helper`; `crates/moqui-mesh/src/helper/`; [Build-Test, The GPL helper](../../docs/Build-Test.md#the-gpl-helper); [Mesh-Helper](../../docs/interfaces/Mesh-Helper.md) |
| Files and quotas | Files is the drives (`FileServices.xml` `upload#Resource`, `save#Text`). A quota is a drive's (`ResourceDrive.quotaBytes`); a personal drive has none unless an admin sets one. | [Revision-Management](../../docs/data/Revision-Management.md) |
| mr-home Media | Design only: direct playback first; "compatibility conversion, adaptive streaming and hardware-assisted transcoding can follow"; derived content keyed to the source revision, through ResourceFacade. | mr-home `plan/initial-design.md` §3.2 |

## 2. Design

### 2.1 HEIC and HEIF in the image module

D1. A pure-Rust decoder, MIT or Apache-2.0, in the main binary's static graph. No libheif or libde265 (LGPL C).

- **Candidates** (crates.io, read 2026-12-05; all MIT OR Apache-2.0, all new): `heic-rs` 0.1.5 (its own HEVC decoder, no
  unsafe), `zune-heic` 0.5.1 (its own HEVC decoder; also Zlib), `heifer-hevc-dec` 1.0.0 (released 2026-12-05),
  `heif-oxide` 0.2.0 (HEVC through `rust_h265`, licence to check). M0a picks one.
- **M0a's pick** (2026-12-08): **heifer 1.2.0**, `default-features = false, features = ["heic"]` (heifer,
  heifer-isobmff and heifer-hevc-dec; all `forbid(unsafe_code)`; MIT OR Apache-2.0), pinned `=1.2.0` since it releases
  often; runner-up heic-decoder 0.1.1. Measured on 216 public files (conformance suites, other decoders' tests, camera
  photos from iPhone 7 to a 2026 iOS, Samsung, Xiaomi, Sony 10-bit), against macOS ImageIO renders by PSNR, each
  decoder's output taken to sRGB through moxcms with the profile it hands over:

  | | heic-rs 0.1.5 | heic-decoder 0.1.1 | heifer 1.2.0 |
  | --- | --- | --- | --- |
  | Decoded, of 171 with a reference | 144 | 161 | 152 (+11 sequences) |
  | Median PSNR: all / 35 camera photos | 48.2 / 49.3 dB | 49.9 / 50.6 dB | 51.0 / 51.8 dB |
  | 12 MP iPhone: all cores, one thread, peak memory | 133 ms, 418 ms, 153 MB | 139 ms, 495 ms, 247 MB | 64 ms, 264 ms, 77 MB |
  | 48 MP: time, peak memory | 263 ms, 387 MB | 349 ms, 855 MB | 180 ms, 246 MB |
  | Added to the stripped binary | 422 KB | 388 KB | 923 KB |
  | Mutation fuzzing (truncation, bit flips, box lengths) | 142k runs, nothing | 1.04M runs, nothing | 1.92M runs, nothing |

  - heifer's `read_info` gives the size after crop, rotation and mirror, the bit depth and alpha in about 1 ms with no
    pixels decoded, from the coded stream (a forged `ispe` is not trusted); it has `max_pixels`, `max_memory_bytes`,
    `max_threads` and a cancel. It applies `irot`, `imir` and `clap` in file order, renders `iovl` and `iden`, decodes
    10-bit, 4:2:2, 4:4:4, monochrome and alpha, hands over the ICC profile, and ignores the gain map.
  - Use `decode_rgba8` and moxcms, not its `decode_srgb*` (25 to 29 dB on Samsung files with no colour box). It
    refuses a file one byte short, grids with tiles of unequal size, and an alpha plane smaller than the image.
  - EXIF orientation applies only when a file has no `irot` or `imir`, as ImageIO does (iOS 11 files); recent iPhone
    files carry both, and are not turned twice.
  - Dropped: `heic` 0.1.6 (AGPL or commercial); `gamut-heic` (a container parser only); `zune-heic` (no 10-bit, no
    `iden`/`iovl`, 42 panics in 4 places and 3 hangs in 10 minutes of fuzzing, trusts a forged `ispe`: 6.3 GB
    allocated); `heif-oxide` (4:2:0 only on most paths, wrong alpha, no ICC profile, unsafe in `rust_h265`).
- **M0a measured them** against a corpus we keep outside the repository: iPhone photos from several iOS versions (grid
  tiles, 10-bit with an HDR gain map, `irot`/`imir`/`clap`, alpha and depth auxiliary images, a Live Photo still, a
  burst), Samsung and Pixel HEIC, and a few broken and hostile files. The checks are:
  - correctness against a libheif reference render (PSNR; run outside the repository);
  - time and peak memory for a 12 MP and a 48 MP photo;
  - panics and hangs under a few hours of `cargo fuzz`;
  - whether the dimensions are read before any decode, so the limits of SEC-SCR-85 still hold.
- **What it adds:**
  - `heic` and `heif` read only, with `image/heic`, `image/heif` and the first image of `image/heic-sequence`.
    Writing stays jpg, png, webp and the rest; a HEIC never becomes the output format.
  - Orientation from `irot` and `imir`.
  - Display P3 converted to sRGB through `moxcms`, already linked. The gain map is ignored: the SDR base image is shown.
- **EXIF fields are not part of this.** Nothing reads a photo's date taken or position today, for any format. That is
  mr-home's Photos to design ([Future-Plans](../Future-Plans.md#media)). The JPEG rendition made for chat carries no EXIF,
  as rich-text uploads carry none.
- **Where it shows:**
  - `get#Preview` thumbnails.
  - Chat: a JPEG rendition for browsers that cannot show HEIC; the original is kept and downloads as it came.
  - `convert#Image`, product images uploaded from a phone, and mr-home's Photos.
  - The Android app needs nothing: Android decodes HEIC itself.
- **Feature:** `heic` in moqui-core beside `image`, in every package. Lite has no `image` feature today; it gains
  `image` and `heic` (D23), since phone photos are as common in a small install as in a large one. The decoder is
  fuzzed input's first stop, so it decodes in the image slot with the same limits and a `catch_unwind` around the
  call.

### 2.2 The media helper: FFmpeg in moqui-gpl-helper

D2. A `media` subcommand of `moqui-gpl-helper` (cargo feature `media`) links FFmpeg's libraries (`libavformat`,
`libavcodec`, `libavfilter`, `libswscale`, `libswresample`) through `ffmpeg-next` and `ffmpeg-sys-next`.

- **Why the helper.**
  - FFmpeg is LGPL at best and GPL with x264. Neither goes in moqui's static graph
    ([License-Review](License-Review.md)).
  - FFmpeg is a large C codebase that parses untrusted files. In a process of its own, a crash or a hang ends a job,
    not the server, and the process has its own limits.
- **Why not the `ffmpeg` command.** A pinned build with known codecs, a typed protocol with progress and cancel, no
  shell or argument strings, and no dependency on the distribution's FFmpeg.
- **The build** (D5): FFmpeg 8.0.x from a pinned tarball and sha256, `--enable-version3`, static.
  - **What the shipped helper encodes is royalty-free** (D22): libvpx (BSD) for VP8 and VP9, SVT-AV1 (BSD) for AV1,
    libopus (BSD), and LAME (LGPL) for MP3, whose patents have run out. No x264 and no AAC encoder. With no GPL part in
    it, that FFmpeg is LGPLv3, inside a GPL-3.0 helper.
  - **What it decodes** is what people upload: H.264, HEVC and AAC among the rest, with dav1d (BSD) for AV1. Decoding
    those in a binary we ship is part of open point 1.
  - **H.264 and AAC encoding is an operator's build**: a cargo feature `h264` of the helper adds x264
    (GPL-2.0-or-later, so `--enable-gpl`) and FFmpeg's own AAC encoder (fdk-aac is non-free and out). `hello` reports
    the codecs a helper has, and the server offers MP4 only when they are there.
  - No x265 (HEVC encoding is not needed).
  - Hardware video through VAAPI (libva, MIT, loaded at run time), NVENC and NVDEC (nv-codec-headers, loaded at run
    time) and VideoToolbox on macOS, each used only when `media@hwaccel` allows and the device answers, and only for
    the codecs that build encodes.

  The build starts from `--disable-everything` and enables by name the demuxers, parsers, decoders, filters, encoders
  and muxers the presets use, and the `file` and `pipe` protocols. What is not on the list is not in the helper, so
  the list is the attack surface.

  **Measured** (M0c, 2026-12-08, macOS arm64, `scripts/build-ffmpeg.sh` in the helper repository): FFmpeg 8.0.4,
  libvpx 1.17.0, SVT-AV1 4.3.0, dav1d 1.5.5, Opus 1.6.1, LAME 3.100, and x264 (stable b35605ac) with `--h264`, each by
  sha256. The shipped build takes 163 s at `-j4` and 20.4 MB of static libraries (a release test binary 15.2 MB),
  and reports "LGPL version 3 or later"; `--h264` 193 s, 22.4 MB, "GPL version 3 or later". Peak memory per job on
  720p: a thumbnail 22 MB, PCM 16 MB, a composed frame 27 MB, HEVC to VP9 171 MB.
  - The enable list: the `file` and `pipe` protocols; demuxers mov, matroska, avi, asf, ogg, wav, mp3, flac, aac,
    amr, mpegts, mpegps, mpegvideo, aiff, caf, and the PNG pipe (not image2, whose patterns read files); decoders for
    H.264, HEVC, VP8, VP9, AV1 (dav1d), MPEG-1, 2 and 4, H.263, MS-MPEG4, WMV, VC-1, MJPEG, PNG, AAC, MP3, MP2, AC-3,
    E-AC-3, Opus, Vorbis, FLAC, ALAC, AMR, WMA, PCM and the telephony ADPCM and GSM; encoders libvpx VP8 and VP9,
    SVT-AV1, Opus, LAME, PCM, mjpeg and png (no WebP encoder: posters are JPEG or PNG, and the server's image module
    makes WebP); muxers webm, matroska, ogg, opus, mp3, wav, mp4, ipod, image2, mjpeg, raw PCM. No hls, concat or
    ffconcat demuxer, no network protocol, no drawtext, movie or amovie. Hostile AVI files (an HLS playlist, an
    ffconcat list, `concat:`/`subfile` URLs, a GAB2 chunk with a playlist) open nothing else.
  - VideoToolbox decoding is in both builds and the H.264 VideoToolbox encoder in `--h264`; VAAPI and NVENC are not
    built yet.
  - `ffmpeg-next` 9.1.0 and `ffmpeg-sys-next` 9.1.1 link the prefix through pkg-config (`default-features = false`
    plus codec, filter, format, software-resampling, software-scaling, static). Probe, decode, scale, encode, filter
    graphs, `Dictionary` options and whitelists all work in safe code. Gaps: hardware decoding needs unsafe (left
    out; hardware encoders that take ordinary frames work); the interrupt callback does not stop local reads, so
    cancel is a flag checked between packets; FFmpeg's log goes to standard error with only its level set; inputs
    are opened as `file:` plus an absolute path with `protocol_whitelist=file`; a NUL in a string panics, so the helper
    refuses one first; the mov demuxer is opened with `enable_drefs=0`. `ffmpeg-sys-next` copies the static libraries
    into its own build, so a rebuilt prefix needs `cargo clean -p ffmpeg-sys-next`.
  - On macOS the server reads the helper's resident memory with `sysinfo` (18 µs a read).

  **Measured on Linux** (2026-12-10, x86-64, 24 cores, GCC 15, kernel 7.0): the shipped build takes 169 s at `-j4`
  (with `--programs`), 36.3 MB of static libraries (x86-64's assembly included), and reports "LGPL version 3 or later";
  the release helper is 30.1 MB (26.9 MB stripped).
  - The first Linux build linked no SVT-AV1 symbol: SVT-AV1's CMake turns LTO on, so with GCC its archive held
    objects of GCC's LTO bytecode, which rust-lld cannot read. `scripts/build-ffmpeg.sh` builds it with
    `-DSVT_AV1_LTO=OFF`; no other library had LTO objects.
  - Landlock and `setrlimit` ran for the first time: the helper's log says Landlock holds it to its root ("fully
    enforced"), `/proc/<pid>/limits` shows the hello's limit as its address-space limit, and a web-video transcode
    that succeeds under 4 GiB ends in an error answer under 256 MiB, while the hello fits in 64 MiB (the helper's
    `on_linux_the_program_is_held_to_its_root_and_its_memory_limit`). The limit is of address space, which thread
    stacks and glibc's per-thread arenas count against, so it reads higher than resident memory and grows with the
    cores FFmpeg's threads follow (`media@threads`): a 10 s 1080p HEVC and AAC clip to `web-video` took 12.3 s, a
    peak of 1155 MiB of address space and 368 MiB resident with 55 threads, and succeeded under the default
    `media@memory-limit-mb` of 4096; under 1024 it ended in an error answer.
  - The helper's own tests (119, with media), the opt-in real-helper tests of moqui-host and moqui-mesh, and the
    acceptance walks `MediaFiles` and `RecordingExportWalk` pass.
  - An offline build of the source release in a container with no network built FFmpeg from its vendored tarballs
    and the helper from its vendored crates.

  `./moq build` builds FFmpeg once into `target/gpl-helper/ffmpeg-<version>` (it needs pkg-config, meson, cmake, a C
  toolchain, and nasm on x86-64), and
  rebuilds it only when the pin moves. A packager may build the helper against the system's FFmpeg libraries instead
  (`system-ffmpeg` feature, for [Debian-Packaging](../Debian-Packaging.md)); the helper then also sets its protocol,
  demuxer and decoder lists at run time, since that FFmpeg has everything.
- **Text in a composed video.** `compose` puts names under the tiles (§2.4), which needs text drawing the build above
  does not have. **M0c's choice: labels and avatar cards the server makes as PNG images**, passed as inputs and laid
  on with `overlay` (one frame of a PNG holds for the whole video); a two-tile compose with labels, a gap card and
  mixed sound ran in 0.23 s for 3 s of 1280x360. `drawtext` would have added libfreetype and harfbuzz to the attack
  surface.
- **The protocol** is mr-moqui's, CC0: a new crate `moqui-media` with a `helper-proto` feature, as `moqui-mesh` has.
  The helper links it; nothing flows back. The messages:
  - `hello`: versions, the codecs and hardware it has.
  - `probe`: container, duration, streams (codec, size, rotation, rate, channels), tags, chapters, cover art.
  - `thumbnail`: a frame at a time or the best of the first seconds, at a size, as WebP or JPEG.
  - `transcode`: a preset by name with a few typed parameters (size, bitrate, trim, start).
  - `compose`: a recording's tracks laid out into one video (§2.4).
  - `waveform`: peaks for an audio player.
  - `pcm`: any audio to 16 kHz mono PCM for speech to text.
  - `hls`: segments of a stream (§2.6, in Future-Plans).
  - Progress events, `cancel` and `shutdown`.
- **Presets, not FFmpeg options** (D5). An app names a preset (`web-video`, `web-audio`, `voice-ogg`,
  `phone-wav`, `poster`); the presets are in mr-moqui's code. `web-video` is WebM with VP9 and Opus, and `web-audio`
  is MP3, unless `media@web-format` is `mp4` and the helper has H.264 and AAC. No user text reaches a filter graph:
  `movie=` and `amovie=` read files. With only `file` and `pipe` and the listed demuxers, a playlist in a file (HLS
  or concat inside an AVI, the known file-read attack) is refused.
- **An admin's own preset** (D5). The conf may define a preset from FFmpeg's own options:
  `<media><preset name container video-codec audio-codec options filter/></media>`.
  - It is set in the conf only: never from a request, a screen or a database row, so no user text becomes an option.
  - It names no input or output; the helper supplies those, as for a built-in preset.
  - It is held to the codecs and protocols the helper was built with. A filter that reads a file is held to the job's
    directories by Landlock (below).
  - The helper applies the options through FFmpeg's typed option calls, not a command line.
- **Files in and out.**
  - The helper reads a local path and writes into a job directory the server made. It has no database access, no
    credentials and no network.
  - Every source is copied into the job's input directory, a `file://` one too, once a helper is free for it (M2):
    the helper is held by Landlock to its root, so a file read in place outside it would be refused, and a copy keeps
    every other directory of the server out of its reach. A large file costs its bytes once more on disk, bounded by
    the workers and checked against the free space first (mr-home's "controlled seekable handle").
  - The server stores the output through ResourceFacade and removes the job directory.
- **Processes.**
  - A small pool of long-running helpers (`media@workers`), one job each at a time.
  - Every job has a time limit and a memory limit. A job past either, or a crash, ends that process, and a new one
    starts.
  - The memory limit is per system: `setrlimit` in the helper on Linux; a job object on Windows; on macOS, which does
    not enforce an address-space limit, the supervisor watches the helper's resident memory and kills it.
  - On Linux the helper holds itself with Landlock, from M2 (D27), to the root it is started with
    (`moqui-gpl-helper media --root <dir>`). Landlock cannot widen per job, so each helper of the pool has a root of its
    own, `runtime/tmp/media/w<N>`, with its jobs' directories under it: no helper reaches another's jobs. A seccomp
    filter waits (§7): hardware video makes one hard to get right.
- **Platforms** (D28). The helper ships on Linux and macOS first. M0c tries the static build on Windows under MSVC
  and records what it takes; Windows follows when that build is sound, with its job in `windows.yml`. Until then a
  Windows server or desktop answers that media processing is not available.
- **Licence.**
  - The helper stays GPL-3.0. The FFmpeg in the shipped helper is LGPLv3; with the `h264` feature it is GPLv3.
    `plans/archive/License-Review.md` gets a paragraph beside the Meshtastic one.
  - `ffmpeg-next` and `ffmpeg-sys-next` are WTFPL, which neither `deny.toml` allows today. The helper's `deny.toml`
    gets a named exception for the two.
  - **The helper ships in the packages** (D21): beside `moqui` in the server archives and in the desktop app, as an
    aggregate of separate programs. The source offer covers the helper repository at its revision and the pinned
    tarballs of FFmpeg and each library built into it. `./moq archive` and the desktop bundle gain it in M2.

### 2.3 Media jobs on the server

- **One supervisor.** The process supervisor the mesh helper has (moqui-mesh's `helper/network.rs`) and the lookup of
  the helper's command (moqui-channels) move to a small crate both helpers use; M2 places it by
  [Crate-Split](Crate-Split.md)'s rules. The media helper does not get a second supervisor, and it does not
  depend on `channels`, which Lite lacks.
- **A module `media` in moqui-host** queues jobs (`media@queue`, bounded; past it a job is refused `busy`), gives each
  to a helper of the pool, and answers each job's progress to whoever asked. Each helper has its own Landlock root
  (`runtime/tmp/media/w<N>`); a job's files are made under the root of the helper it is given, once it is given one.
- **Its state** (found or not, version, codecs, hardware, jobs running and failed) shows in System › Monitor. With
  `media@enabled` and no helper found, a readiness check under "Needs attention" on the System home names it.
- **Services** `org.moqui.media.MediaServices` (internal unless named): `probe#Media`, `make#Thumbnail`,
  `transcode#Media` (a preset), `compose#Recording`, `get#MediaVariant`.
  - `get#MediaVariant` answers a derived file for a resource, its version and a preset, made once and kept under
    `media@variant-location` for `media@variant-days`. A new version gets a new variant.
  - Each checks the caller's access to the source resource first, as `get#Preview` does.
- **Conf** (`MoquiDefaultConf.xml`, its XSD and the conf schema, as the rules ask):
  `<media enabled helper-command workers threads queue job-timeout-seconds max-input-mb hwaccel web-format variant-location variant-days variants-at-upload stream-sessions/>`.
  It has `preset` children for an admin's own presets (§2.2). `helper-command` defaults to `moqui-gpl-helper`, found
  beside the binary and then on the `PATH`, as `chat/mesh@helper-command` is.
- **Without the helper** (Lite, Windows at first, or a build of one's own that leaves it out) everything still works
  as it does today. A preview or variant that needs it answers that media processing is not available.

### 2.4 Call recordings

The first use of the helper.

- **Audio export.** The mixed Ogg Opus as MP3, to download or share; as M4A (AAC) where the helper has it.
- **Video export** (`compose#Recording`), as WebM (VP9 and Opus); as MP4 (H.264 and AAC) where the helper has them:
  - each period's camera tracks in a grid, or a screen share large with the cameras in a strip, and names under the
    tiles;
  - laid out from the manifest `find#Recordings` already answers: each segment's source, name, `startOffsetMs` and
    duration. A segment is placed by its offset in the period plus the time inside its file (Ogg granule positions,
    WebM block times). Tracks have no common clock beyond that, so M4 measures how far sound and picture drift.
    **Measured** (M4, 2026-12-08, macOS arm64, the release helper and Chromium, `RecordingExportWalk`): a white flash in
    a camera track and a 1 kHz tone in the mix at the same media time, in each of two periods of a three-person
    recording (the second with a screen share), exported to WebM (VP9, Opus, 1280 x 720, 30 fps) and read back in
    Chromium (frames by seeking a video element and drawing it to a canvas in 1/30 s steps; the sound by Web Audio's
    `decodeAudioData`, its first sample over a quarter of full scale): the flash's frame at 2.000 s and 7.500 s, the
    tone at 1.9996 s and 7.4996 s, so 0.4 ms apart, well inside a frame (33 ms), with no drift from the first period to
    the second; the video 10.008 s and its sound 9.9995 s for a 10 s recording. The helper's own test, decoding with
    FFmpeg, finds the tone 14 ms after the flash in both periods (Opus's own onset: the same in each period, so not the
    placement). On Linux x86-64 (2026-12-10) the walk read the same: the flash at 2.000 s and 7.500 s, the tone at
    1.9996 s and 7.4996 s, the video 10.008 s. This measures the composing: tracks whose own clocks drifted while recorded (RTP time of different
    senders) are composed as their timestamps say, and that drift is not corrected;
  - a gap shown as the person's avatar card, never filled with made-up frames;
  - the mixed audio as the sound.

  The export is an async job with its progress in the Recordings screen. Its file goes to the requester's Files and
  counts against their personal drive's quota, when it has one. Only the one who recorded and the call's hosts may
  export, as for playing.
- **Playback where Ogg Opus or VP8 does not play** (older Safari; to check which versions): the player asks for a
  `web-audio` variant (MP3 plays everywhere) or a `web-video` one, made on demand. A Safari too old for VP9 plays the
  video only from a helper with H.264; otherwise the page says so and offers the download.
- **Transcripts of a recording** are in
  [Machine-Learning §2.9](Machine-Learning.md#29-transcripts-of-calls-in-knowledge-or-files). They need no
  helper: the tracks are Ogg Opus, which the server decodes itself.
- **Deleting** a recording deletes its variants and exports still held by the job. A file already saved to someone's
  Files stays theirs; the delete dialog says so.

### 2.5 General business media

- **Files.**
  - `get#Preview` gains `video` (a poster frame, duration, size) and `audio` (duration, waveform peaks).
  - `list#Folder` shows duration and size for media, read only from the probe cache (a probe kept by version beside
    the variants, written when a preview or an upload probes the file): listing never runs a job.
  - A video or audio file the browser cannot play (HEVC in `.mov`, AVI, WMV, MKV with codecs it lacks, AMR) plays
    through a `web-video` or `web-audio` variant made on demand on a service worker, never in the request
    (`get#PlaybackVariant`; the Files screen's `playPrepare` starts it and `play` serves it once kept), or at upload
    where `media@variants-at-upload` says so (after the upload commits, by the file's type and probed codecs). The
    original stays the download. A file the helper cannot read is answered so for a few hours with no job.
  - "Transcribe" on an audio or video file is in
    [Machine-Learning §2.9](Machine-Learning.md#29-transcripts-of-calls-in-knowledge-or-files) (M8). It uses
    this helper's `phone-wav` at 16 kHz (`SpeechServices.prepare#SpeechAudio`) for any format but WAV and Ogg Opus,
    which are read in process; without a helper only those two are taken (`notAvailable`).
- **Phone audio.** Voicemail greetings, voicemail and IVR prompts, queue messages and hold music accept any audio file
  when the helper is there. It is converted with loudness made even (EBU R128) to what each needs (16-bit PCM WAV at
  the rate the engine uses, or Ogg Opus). Without the helper the rule stays as it is today: WAV or Ogg Opus, converted
  in process, and the screens say so. As built (M3b): every upload (greetings, IVR prompts, hold music and position
  prompts) is kept as Ogg Opus, which the engine decodes, so the helper makes `voice-ogg` with `loudness`, the first
  minute, and `phone-wav` is not needed; WAV and Ogg Opus uploads keep the in-process path. `voicemail@prompt-location`
  and `calls/queue@prompt-location` are the deployment's own files, not uploaded, so nothing converts them.
- **Chat.**
  - A video attachment gets a poster and duration; an audio one a duration and waveform.
  - Voice notes (Comms phase 7) come from the browser as WebM or MP4: Safari records AAC. They are kept as Ogg Opus
    with their peaks.
  - MMS media browsers cannot play (AMR audio, 3GP video) gets a variant ([SMS](../../docs/interfaces/SMS.md)).
  - As built (M3b): `ChatServices.make#AttachmentMedia` (moqui-host `chat_media`), after the upload's commit; a voice
    note's in-process work (a WebM remuxed by moqui-audio's `webm`, a WAV's or Ogg Opus file's waveform by its
    `peaks`) at once, which its message then carries, and anything needing the helper (Safari's MP4) after the commit;
    a voice note is at most 15 minutes, longer is an ordinary sound. The peaks are 64, kept as base64 of their bytes;
    the poster and a variant are copies beside the file under the chat root (`posterLocation`, `variantLocation`),
    counted in `mediaSize` against the day's bytes, and what the helper kept under `media@variant-location` is taken
    away once they are made and when the file goes (`media::forget`), so nothing of a chat file outlives it there.
- **Business content.** The services are there for product and marketing videos (`get#MediaVariant` for a `web-video`
  variant, `make#Thumbnail` for a poster, `get#MediaPeaks` for audio); an app calls them and keeps no media code of its
  own. mr-mantle and mr-boss have no product video type yet, so M3 changes no business app: it changes only mr-boss's
  Files screen (the Files app), which previews and plays drives' files as above.
- **The test client's video** keeps running an installed `ffmpeg`; it is a developer tool. It may move to the helper
  later.

### 2.6 Groundwork for streaming in mr-home

Moved to [Future-Plans, Media](../Future-Plans.md#media) on 2026-12-09 with M10, for when mr-home's Media starts: HLS
segments made on demand, their cache, and music for a phone. The `media@stream-sessions` setting is there already.

## 3. Phases

M0a before M1; M0c before M2; M2 before M3 and M4 (and M10, now in Future-Plans). M1 stands alone. The ids are those of
the first pass; M0b and M5 to M9 are in [Machine-Learning](Machine-Learning.md#3-phases). Each phase's commit
has its own regression tests (§4), and `./moq test-framework` runs once at the end of a batch.

| Phase | What | Done when |
| --- | --- | --- |
| M0a | **Done 2026-12-08**: heifer 1.2.0, with the numbers in §2.1. Spike, measured and written here: the HEIC decoders on the corpus (§2.1). | A pick, with numbers, in §2.1 |
| M0c | **Done 2026-12-08 on macOS arm64**: the script, the enable list and the numbers in §2.2, PNG labels for `compose`, `sysinfo` for the memory on macOS; Linux and Windows are open point 3. Spike, measured and written here: the static FFmpeg and x264 build in `moqui-gpl-helper` from `--disable-everything` and the enable list, on Linux x86-64 and aarch64, macOS and Windows, as shipped and with the `h264` feature: time, size, codecs; the text choice for `compose` (§2.2); the memory limit on each system. | The build's numbers, the enable list and the text choice in §2.2 and §6 |
| M1 | **Done 2026-12-08**: heifer 1.2.0 behind moqui-core's `heic` (`images_heic.rs`, an off stub without it), found by its `ftyp` brand; the size checked against the input limits before the decode, which runs in the image slot inside `catch_unwind`; the ICC profile to sRGB with moxcms; EXIF orientation for every format (a HEIC's only without `irot`/`imir`); heic and heif in the reader lists only, a HEIC never written (jpg, or png with alpha); `image/heic` and `image/heif` in the MIME tables (with tiff and bmp), so `get#Preview` thumbnails them; a chat JPEG rendition (`make#AttachmentRendition`, `ChatAttachment.renditionLocation` and `renditionSize`) for uploads, bridged files, forwards, XMPP uploads and view-once photos, counted against the daily chat bytes, which the room shows and the original downloads; `image` and `heic` in Lite, `heic` in Enterprise; licence rows. Tests: four fixtures in `crates/moqui-core/src/service/testdata/heic`, `ChatRendition.spec.js`, the HEIC preview in moqui-git's `files_tests.rs`. | HEIC fixtures decode, previews show, hostile files are refused within limits |
| M2 | **Done 2026-12-08** (macOS; Landlock and `setrlimit` compiled, first run on Linux, open point 3): `moqui-helper` (the supervisor both helpers share, the hang policy the layer's) and `moqui-media` (the protocol, a fake helper); moqui-gpl-helper's `media` (FFmpeg 8.0.4 static, inputs opened by the helper itself, admin presets held to lists, hostile files refused); `crates/moqui-host/src/media/` (a pool of helpers each held to its own root, a bounded queue, time, progress and memory limits, variants written then renamed and named by a keyed hash, a sweep that follows no link), `org.moqui.media.MediaServices`, the `<media>` conf with admin presets, System › Monitor › Media and the `media.helper` readiness check, `./moq build` with the FFmpeg step, packaging only with `--with-gpl-helper` (open point 1), the licence paragraph and the `deny.toml` exceptions; the opt-in real-helper test passed. The media helper (§2.2, §2.3): the shared supervisor, `moqui-media` `helper-proto`, the `media` subcommand on Linux and macOS, held by Landlock on Linux (`hello`, `probe`, `thumbnail`, `transcode` with the first presets, `pcm`, `waveform`), the build in `./moq build`, the helper in `./moq archive` and the desktop bundle with its source offer, the job runner, conf with an admin's presets, System › Monitor and the readiness check, the licence review paragraph and the `deny.toml` exception | The fake helper's protocol tests and the helper's own tests pass; the mesh helper's tests still pass on the shared supervisor; a real probe and thumbnail pass in an opt-in test with the built helper |
| M3 | **Done 2026-12-08**: Files (`get#Preview` video and audio kinds, durations in `list#Folder` from a probe cache, variants at upload after commit, `get#PlaybackVariant` started on request and polled, never transcoded in a request; mr-boss Files plays the original first, the variant on failure), `get#MediaPeaks`, failure marks and single-flight probes; phone audio from any file through `voice-ogg` with loudness, converted in the upload's own transaction; chat posters, durations and waveforms (`chat_media`), voice notes kept as Ogg Opus (WebM remuxed in process by moqui-audio, others after commit), MMS AMR/3GP copies, derived files removed with the attachment and from the media cache (`media::forget`); the `MediaFiles` acceptance walk passed with the real helper. Business media (§2.5): video and audio previews, playback variants, phone audio from any file, chat posters, voice notes kept as Ogg Opus, MMS variants | Each use through the fake helper in the regression suite; one acceptance walk with the real helper |
| M4 | **Done 2026-12-08**: the protocol's `compose` with a segment's `participant` (a tile per person, a screen share its own), a `mix` kind, `frame_rate` and `MAX_TILES` 16 (moqui-media, still version 1); moqui-gpl-helper's `compose` (`src/media/compose.rs`: each segment placed at its offset plus its own pts, a grid or a screen share large with the cameras in a strip, the server's label PNGs at the foot of each picture and the person's card PNG in every gap, never made-up frames; the mix made continuous by `aresample`'s compensation; WebM VP9 and Opus, MP4 H.264 and AAC only from the `h264` build, or the sound alone with `web-audio`; cancel before every frame, an unreadable segment logged and shown as the card, every timestamp saturating); moqui-host's labels and cards drawn with ab_glyph and Atkinson Hyperlegible Next (`media/cards.rs`, the font's TTF and OFL licence in `media/fonts`), the request built from the manifest (`media/compose.rs`), `compose#Recording` (its job on a thread while it reports to the caller's progress service, which may cancel it: the pool's `run_cancellable`) and `remove#MediaVariants`; `CallRecordingServices` `export#Recording` (video or audio, the recording's read access, refused up front for no room in the requester's personal drive, no helper, no H.264), `run#RecordingExport` (async after the commit, saved to the requester's Files under Call recordings by `upload#Resource`, counted against the quota), `get#RecordingExports`, `get#ExportFile`, `get#RecordingVariant`, and `delete#Recording` removing the variants and exports (a saved file stays); the `CallRecordingExport` entity; Recordings' Export video and Export audio with progress and the saved file's download, playback through `web-audio` and `web-video` variants where the browser cannot play Ogg Opus or VP8, and a notice with the downloads where that fails; licence rows. Tests: the helper's (tiles, cards in a gap, the share large, the sound alone, cancel, a refused path, the flash within a frame of its tone), `media::compose`, `media::cards` and the cancel on the fake helper, `RecordingExport.spec.js` (access, quota, no helper, delete), and the acceptance walk `RecordingExportWalk` (basic-comms, the real helper and Chromium; drift in §2.4). After the review: the exports run from a drain of their own (`media/drain.rs`, at most `media@workers`, never a service worker, one per user), a failure or a stale export marked failed (`expire#Recordings`), tiles only for people with a camera or a screen share (`tooManyPeople` past 16; microphones not sent), the periods in a file of the job (`periods_file`, `MAX_SEGMENTS` 1,024), a time limit scaled to the recording (`tooLong` past 7 h 58 min), the export streamed into the drive, avatars at most 256 KB, names without control characters, cancel in the queue and between the files copied in. Recordings (§2.4): audio export, `compose` from the manifest and the video export, playback variants | A WebM export of a three-person recording with a screen share plays in Chromium, with the drift between sound and picture measured |
| M10 | **Moved to [Future-Plans](../Future-Plans.md#media) 2026-12-09.** Streaming groundwork (§2.6), when mr-home's Media starts | A 4K HEVC file plays in Chromium over HLS, transcoded to a royalty-free profile, with VAAPI where present |

## 4. Tests

- **Regression.**
  - The image module: small HEIC fixtures made for the repository (a grid, a rotated one, 10-bit, one with alpha, a
    truncated one).
  - mr-moqui's side of the helper: a fake media helper, as the mesh has, for the protocol, the queue, time and memory
    limits, a crash, a refused path and a missing helper.
  - The helper's own cargo tests, with tiny media fixtures, among them the hostile playlist inside an AVI, which must be
    refused.
- **Opt-in** (`#[ignore = "..."]` or an opt-in `[[test]]`, run by `./moq accept-all`): a real probe and thumbnail with
  the built helper.
- **Acceptance**, one per walk, added with its phase and run alone when added
  (`./moq accept <component> --spec Name`): business media with the real helper; a recording exported to WebM and
  played.
- **Security.** Every service checks access to the source resource, the helper has only the listed protocols, demuxers
  and decoders, no request names a helper path or an FFmpeg option, and an admin's preset cannot read outside the
  job's directories. A proof only where an ASVS requirement fits (V5, file handling).

## 5. Decisions

The numbers are those of the first pass, with D21 to D23, D27 and D28 added; D3, D6 to D20, D24 to D26 and D29 are in
[Machine-Learning](Machine-Learning.md#5-decisions).

| # | Decision | Whose |
| --- | --- | --- |
| D1 | HEIC and HEIF by a pure-Rust, MIT or Apache decoder in the main binary; no libheif | The user's, 2026-12-05 |
| D2 | FFmpeg in `moqui-gpl-helper`'s `media` subcommand, for recordings and business media now and mr-home's streaming later | The user's, 2026-12-05 |
| D4 | The Signal adapter waits, in Future-Plans, for community interest | The user's, 2026-12-05 |
| D5 | FFmpeg built from pinned tarballs, starting from `--disable-everything` with an enable list; apps name presets, never FFmpeg options; an admin may define a preset from FFmpeg options in the conf | The user's, 2026-12-05 |
| D21 | `moqui-gpl-helper` ships in the server archives and the desktop app, as an aggregate with its source offer | The user's, 2026-12-05 |
| D22 | What the shipped helper encodes is royalty-free by default (VP9, AV1, Opus, MP3); H.264 and AAC encoding is a build the operator makes and turns on | The user's, 2026-12-05 |
| D23 | Lite gains the `image` feature and HEIC; the media helper and its jobs stay out of Lite | The user's, 2026-12-05 |
| D27 | The helper holds itself with Landlock on Linux from M2, to a root per worker (`runtime/tmp/media/w<N>`); a seccomp filter comes later | The user's, 2026-12-05; the root per worker of the M2 review, 2026-12-08 |
| D28 | The helper ships on Linux and macOS first; Windows follows when its static build is sound | The user's, 2026-12-05 |
| D30 | The packages carry the GPL helper by default (`./moq archive`, `--binary`, the desktop app), built with its media subcommand, as `moqui-gpl-helper` beside `moqui` with its source offer; `--no-gpl-helper` leaves it out. `./moq source-archive` carries its source, its crates and every FFmpeg tarball, as its Corresponding Source. This settles open point 1 for the packages; the legal read stays before a public release | The user's, 2026-12-10 |

## 6. Open points

All closed on 2026-12-10:

1. **Codec patents.** With encoding royalty-free by default (D22), what is left is decoding: H.264, AAC and HEVC in
   the helper, and HEVC in the main binary for HEIC, in binaries we distribute. The user decided the packages carry
   the helper (D30); the legal read, not a technical one, is in [Future-Plans](../Future-Plans.md#media) before a
   public release.
2. **Mirrors for the source offer.** libvpx, SVT-AV1 and x264 come from archives their hosts generate on request,
   whose bytes may change. Done by the source release instead of mirrors: `./moq source-archive` carries every
   tarball the helper's FFmpeg is built from (`scripts/build-ffmpeg.sh --fetch`, each checked by its SHA-256), and
   the source offer names it.
3. **The build on Linux and Windows** (D28). Linux x86-64 is measured (§2.2), Landlock and `setrlimit` with it;
   aarch64 and Windows are in [Future-Plans](../Future-Plans.md#media).

## 7. Later and not in scope

- Moved to [Future-Plans, Media](../Future-Plans.md#media): on 2026-12-09, M10 and a photo's date taken and position
  from EXIF; on 2026-12-10, the codec-patent read, the helper on Linux aarch64 and on Windows (D28), VAAPI and NVENC in
  its build, a seccomp filter (D27), the test client's video on the helper, and the helper in the container images.
  The Signal adapter was there already ([Comms](../Future-Plans.md#comms), D4).
- Not pursued from the 2026-12-05 research: MuPDF for previews (Chromium and pdf.js stay), and libclamav in the
  helper (GPL-2.0 does not combine with GPL-3.0; a scanner would talk to `clamd` over its socket).
