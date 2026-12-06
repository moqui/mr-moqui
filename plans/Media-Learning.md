# Media and machine learning

Status 2026-12-05: plan, not built. The direction is the user's of 2026-12-05 (§5, D1 to D4, D9 and D10):

- HEIC and HEIF read by a pure-Rust decoder in the main binary.
- FFmpeg in `mr-gpl-helper`, used at once for call recordings and general business media, and later for streaming in
  mr-home.
- Local text to speech and speech to text on the server, in the desktop app and in the mobile app, for Assist in calls
  and for private transcripts of calls kept in Knowledge or Files.
- candle as the only inference runtime (the spike's binary size is in §2.7.1), in a crate `moqui-ml`, with each model
  a JavaScript model script on `ec.ml`, an API with PyTorch's names (§2.7.2, §2.7.3).
- The Signal adapter stays in [Future-Plans](Future-Plans.md#comms) (D4).

The other decisions are proposed (§5). The model defaults (§2.8) are proposed from the research of 2026-12-05 and wait
for M0's measurements and the user's own listening.

The goal: a file, a photo, a recording or a voice is something the framework can show, play, convert, hear and speak,
with no service the operator installs and no audio that leaves the deployment unless an admin points it elsewhere.

Sections: [1 what is there](#1-what-is-there) · [2 design](#2-design)
([2.1 HEIC](#21-heic-and-heif-in-moqui-image), [2.2 media helper](#22-the-media-helper-ffmpeg-in-mr-gpl-helper),
[2.3 media jobs](#23-media-jobs-on-the-server), [2.4 recordings](#24-call-recordings),
[2.5 business media](#25-general-business-media), [2.6 streaming](#26-groundwork-for-streaming-in-mr-home),
[2.7 ML engine](#27-the-ml-engine-moqui-ml-and-ecml), [2.8 models](#28-models-the-defaults-and-how-they-arrive),
[2.9 speech on the server](#29-speech-on-the-server), [2.10 speech worker](#210-the-built-in-speech-worker),
[2.11 Assist in calls](#211-assist-in-calls), [2.12 transcripts](#212-transcripts-of-calls-in-knowledge-or-files),
[2.13 desktop and mobile](#213-desktop-and-mobile)) · [3 phases](#3-phases) · [4 tests](#4-tests) ·
[5 decisions](#5-decisions) · [6 open points](#6-open-points) · [7 later and not in scope](#7-later-and-not-in-scope)

## 1. What is there

Read from the code on 2026-12-05.

| Area | Now | Where |
| --- | --- | --- |
| Images | `moqui-image` reads and writes jpg, png, gif, tiff, webp and bmp through `image` 0.25, within the decoder limits (no side over 30,000 px, a pixel cap read from the header, a concurrency slot; SEC-SCR-85). HEIC is not read: a chat attachment goes as it is and most browsers cannot show it; Files has no thumbnail. iMessage photos come as JPEG because BlueBubbles converts them. `moxcms` is already linked through `image`. | `crates/moqui-core/src/service/images.rs`; `chat_bridge_web.rs:80`; [Comms](../docs/tools/Comms.md) (HEIC "as they are"); [iMessage](../docs/interfaces/iMessage.md) |
| File previews | `get#Preview`: an image thumbnail, a PDF's first page drawn by the PDF engine's Chromium, a spreadsheet's first rows, a text excerpt. Nothing for audio or video. | `FileServices.xml` `get#Preview` |
| Call recording | Each track as sent, with no transcoding (Opus in Ogg, VP8 in WebM), and the mixed audio as Ogg Opus. Playback plays the tracks together in the browser. No composited video export: Comms-Framework §6.4 left it to "ffmpeg or a browser recorder process … with its own license review". | `crates/moqui-rtc/src/record/`; [Call-Recording](../docs/interfaces/Call-Recording.md); [Future-Plans](Future-Plans.md#comms) |
| Phone audio | Voicemail is Ogg Opus (`convert#GreetingAudio`, moqui-rtc's Ogg writer and the Opus codec, `opus-rs`). Voicemail prompts must be 16-bit PCM WAV; hold music WAV or Ogg Opus. | [Voicemail](../docs/interfaces/Voicemail.md#prompts); [SIP](../docs/interfaces/SIP.md) |
| FFmpeg | Only the test client's video runs an installed `ffmpeg` (frames to VP8 WebM). | `crates/moqui-host/src/test_client/video.rs` |
| The GPL helper | `mr-gpl-helper`, GPL-3.0, one binary with a subcommand per helper; `meshtastic` only. JSON lines over stdin and stdout, with types from a CC0 crate of mr-moqui (`moqui-mesh` `helper-proto`). `./moq build` builds it for the packages with the mesh. mr-moqui's tests use a fake helper. | `helpers/mr-gpl-helper`; [Build-Test, The GPL helper](../docs/Build-Test.md#the-gpl-helper); [Mesh-Helper](../docs/interfaces/Mesh-Helper.md) |
| Speech to text | The `transcribe` binding: an OpenAI-compatible `/v1/audio/transcriptions` endpoint. It serves Assist's dictation, live captions and voicemail transcripts. `speech-local` (Whisper on candle) is a stub that answers `notBuiltIn`, its feature off in every package. | `crates/moqui-llm/src/speech.rs`; `crates/moqui-core/src/llm_hooks.rs`; `crates/moqui-host/src/speech_local.rs`; [WebRTC, Captions](../docs/interfaces/WebRTC.md#captions) |
| Text to speech | None. Phone prompts, the IVR and queue places are tones or the admin's recordings. | [Future-Plans](Future-Plans.md#comms) |
| Voice agents | A `CltAgent` leg joins a call and talks to an external speech worker over `ws://` (the agent bridge): the room's audio at 16 kHz in, PCM at 24 kHz out, `say` and `clear`, visemes, barge-in, the played clock. No worker ships. | [Call-Agent](../docs/interfaces/Call-Agent.md); `crates/moqui-host/src/rtc/agent.rs` |
| Assist in calls | The presenter is built (AP1 to AP3). Voice (AP7) is not: spoken requests from directors' captions, the `speak` binding and the speech worker. | [Assist-Presenter §2.13](archive/Assist-Presenter.md#213-voice); [Future-Plans](Future-Plans.md#assist-presenter) |
| Transcripts | `CallTranscript` rows from captions when `calls/captions@store` is true, and voicemail transcripts. Nothing transcribes a call recording, and no transcript becomes a document. | `CallEntities.xml` `CallTranscript` |
| Local models | None in process. Semantic Find's embedder runs in an external `llama-server`. No inference crate in the workspace. | [Semantic-Find](../docs/ui/Semantic-Find.md) |
| Desktop and mobile | The desktop app runs a node in process or is a client of a server; the Android app is a client, its shell a Rust core with host commands. Offline map packages show the download pattern (asked, Wi-Fi only on the phone, removable). | [Desktop-Client](../docs/ui/Desktop-Client.md); [Mobile-Client](../docs/ui/Mobile-Client.md#offline-map-packages) |
| mr-home Media | Design only: direct playback first; "compatibility conversion, adaptive streaming and hardware-assisted transcoding can follow"; derived content keyed to the source revision, through ResourceFacade. | mr-home `plan/initial-design.md` §3.2 |
| Knowledge and Files | Knowledge is the wiki's spaces (`WikiServices.xml`); Files is the drives (`FileServices.xml` `upload#Resource`). Both are indexed for search. | [Revision-Management](../docs/data/Revision-Management.md) |

## 2. Design

### 2.1 HEIC and HEIF in moqui-image

D1. A pure-Rust decoder, MIT or Apache-2.0, in the main binary's static graph. No libheif or libde265 (LGPL C).

- **Candidates** (crates.io, read 2026-12-05; all MIT OR Apache-2.0, all new): `heic-rs` 0.1.5 (its own HEVC decoder, no
  unsafe), `zune-heic` 0.5.1 (its own HEVC decoder; also Zlib), `heifer-hevc-dec` 1.0.0 (released 2026-12-05),
  `heif-oxide` 0.2.0 (HEVC through `rust_h265`, licence to check). M0a picks one.
- **M0a measures them** against a corpus we keep outside the repository: iPhone photos from several iOS versions (grid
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
  - The Exif item's date taken and position, read as other formats' EXIF is (to check: what reads EXIF today).
- **Where it shows:**
  - `get#Preview` thumbnails.
  - Chat: a JPEG rendition for browsers that cannot show HEIC; the original is kept and downloads as it came.
  - `convert#Image`, product images uploaded from a phone, and mr-home's Photos.
  - The Android app needs nothing: Android decodes HEIC itself.
- **Feature:** `heic` in every server package and the desktop app. The decoder is fuzzed input's first stop, so it
  decodes in the image slot with the same limits and a `catch_unwind` around the call.

### 2.2 The media helper: FFmpeg in mr-gpl-helper

D2. A `media` subcommand of `mr-gpl-helper` (cargo feature `media`) links FFmpeg's libraries (`libavformat`,
`libavcodec`, `libavfilter`, `libswscale`, `libswresample`) through `ffmpeg-next` (WTFPL) and `ffmpeg-sys-next`.

- **Why the helper.**
  - FFmpeg is LGPL at best and GPL with x264. Neither goes in moqui's static graph ([License-Review](archive/License-Review.md)).
  - FFmpeg is a large C codebase that parses untrusted files. In a process of its own, a crash or a hang ends a job,
    not the server, and the process has its own limits.
- **Why not the `ffmpeg` command.** A pinned build with known codecs, a typed protocol with progress and cancel, no
  shell or argument strings, and no dependency on the distribution's FFmpeg.
- **The build** (D5): FFmpeg 8.0.x from a pinned tarball and sha256, `--enable-gpl --enable-version3`, static, with:
  - x264 (GPL-2.0-or-later) for H.264;
  - libvpx (BSD) for VP8 and VP9, libopus (BSD), dav1d (BSD) to decode AV1, SVT-AV1 (BSD) to encode it;
  - FFmpeg's own AAC encoder (fdk-aac is non-free and out), and LAME (LGPL) for MP3;
  - no x265 at first (HEVC encoding is not needed);
  - hardware video through VAAPI (libva, MIT, loaded at run time), NVENC and NVDEC (nv-codec-headers, loaded at run
    time) and VideoToolbox on macOS, each used only when `media@hwaccel` allows and the device answers.

  `./moq build` builds FFmpeg once into `target/gpl-helper/ffmpeg-<version>` (it needs nasm and a C toolchain), and
  rebuilds it only when the pin moves. A packager may build the helper against the system's FFmpeg libraries instead
  (`system-ffmpeg` feature, for [Debian-Packaging](Debian-Packaging.md)).
- **The protocol** is mr-moqui's, CC0: a new crate `moqui-media` with a `helper-proto` feature, as `moqui-mesh` has.
  The helper links it; nothing flows back. The messages:
  - `hello`: versions, the codecs and hardware it has.
  - `probe`: container, duration, streams (codec, size, rotation, rate, channels), tags, chapters, cover art.
  - `thumbnail`: a frame at a time or the best of the first seconds, at a size, as WebP or JPEG.
  - `transcode`: a preset by name with a few typed parameters (size, bitrate, trim, start).
  - `compose`: a recording's tracks laid out into one video (§2.4).
  - `waveform`: peaks for an audio player.
  - `pcm`: any audio to 16 kHz mono PCM for speech to text.
  - `hls`: segments of a stream (§2.6).
  - Progress events, `cancel` and `shutdown`.
- **Presets, not FFmpeg options** (D5). An app names a preset (`web-mp4`, `web-audio`, `voice-ogg`, `phone-wav`,
  `poster`); the presets are in mr-moqui's code. No user text reaches a filter graph: `movie=` and `amovie=` read
  files. The helper limits protocols to `file` and `pipe` and demuxers to a list, so a playlist in a file (HLS or
  concat inside an AVI, the known file-read attack) is refused.
- **Files in and out.**
  - The helper reads a local path and writes into a job directory the server made. It has no database access, no
    credentials and no network.
  - A `file://` resource is read in place. Any other resource is spooled first to a scoped temporary file under
    `runtime://tmp/media` (mr-home's "controlled seekable handle").
  - The server stores the output through ResourceFacade and removes the job directory.
- **Processes.**
  - A small pool of long-running helpers (`media@workers`), one job each at a time.
  - Every job has a time limit and a memory limit (`setrlimit` in the helper). A job past either, or a crash, ends that
    process, and a new one starts.
  - Landlock on Linux to hold the helper to its job directories is an open point (§6).
- **Licence.** The helper stays GPL-3.0, and FFmpeg built `version3` is GPLv3. `plans/archive/License-Review.md` gets a
  row beside the Meshtastic one. Where the helper ships in a package (§6, open point 1), the source offer covers the
  helper repository at its revision and the pinned FFmpeg and x264 tarballs.

### 2.3 Media jobs on the server

- **A module `media` in moqui-host** starts and supervises the helpers, queues jobs (`media@queue`, bounded; past it a
  job is refused `busy`), and answers each job's progress to whoever asked. The System › Monitoring screen shows the
  helper's health beside the mesh's: found or not, its version, codecs, hardware, and jobs running and failed.
- **Services** `org.moqui.media.MediaServices` (internal unless named): `probe#Media`, `make#Thumbnail`,
  `transcode#Media` (a preset), `compose#Recording`, `get#MediaVariant`.
  - `get#MediaVariant` answers a derived file for a resource, its version and a preset, made once and kept under
    `media@variant-location` for `media@variant-days`. A new version gets a new variant.
  - Each checks the caller's access to the source resource first, as `get#Preview` does.
- **Conf** (`MoquiDefaultConf.xml`, its XSD and the conf schema, as the rules ask):
  `<media enabled helper-command workers threads queue job-timeout-seconds max-input-mb hwaccel variant-location variant-days/>`.
  `helper-command` defaults to `mr-gpl-helper`, found beside the binary and then on the `PATH`, as
  `chat/mesh@helper-command` is.
- **Without the helper** everything still works as it does today. A preview or variant that needs it answers that media
  processing is not available, and the readiness check names it once.

### 2.4 Call recordings

The first use of the helper.

- **Audio export.** The mixed Ogg Opus as M4A (AAC) or MP3, to download or share.
- **Video export** (`compose#Recording`), as MP4 (H.264 and AAC) or, by choice, WebM (VP9 and Opus):
  - each period's camera tracks in a grid, or a screen share large with the cameras in a strip, and names under the
    tiles;
  - aligned on the granule positions and WebM timestamps, a gap shown as the person's avatar card, never filled with
    made-up frames;
  - the mixed audio as the sound.

  The export is an async job with its progress in the Recordings screen. Its file goes to the requester's Files and
  counts against their quota. Only the one who recorded and the call's hosts may export, as for playing.
- **Playback where Ogg Opus or VP8 does not play** (older Safari; to check which versions): the player asks for a
  `web-mp4` or `web-audio` variant, made on demand.
- **Transcripts of a recording**: §2.12.
- **Deleting** a recording deletes its variants and exports still held by the job. A file already saved to someone's
  Files stays theirs; the delete dialog says so.

### 2.5 General business media

- **Files.**
  - `get#Preview` gains `video` (a poster frame, duration, size) and `audio` (duration, waveform peaks).
  - `list#Folder` shows duration and size for media.
  - A video the browser cannot play (HEVC in `.mov`, AVI, WMV, MKV with codecs it lacks) plays through a `web-mp4`
    variant made on demand, or at upload where `media@variants-at-upload` says so. The original stays the download.
  - "Transcribe" on an audio or video file uses `pcm` and then speech to text (§2.9), saving the text beside it or into
    Knowledge.
- **Phone audio.** Voicemail greetings, voicemail and IVR prompts, queue messages and hold music accept any audio file.
  It is converted with loudness made even (EBU R128) to what each needs (16-bit PCM WAV at the rate the engine uses, or
  Ogg Opus). The "must be WAV" rule goes from [Voicemail](../docs/interfaces/Voicemail.md#prompts).
- **Chat.**
  - A video attachment gets a poster and duration; an audio one a duration and waveform.
  - Voice notes (Comms phase 7) come from the browser as WebM or MP4: Safari records AAC. They are kept as Ogg Opus
    with their peaks.
  - MMS media browsers cannot play (AMR audio, 3GP video) gets a variant ([SMS](../docs/interfaces/SMS.md)).
- **Business content.** Product and marketing videos (mr-mantle and mr-boss content) get a faststart `web-mp4` variant
  and a poster through the same services; the apps call them and keep no media code of their own.
- **The test client's video** keeps running an installed `ffmpeg`; it is a developer tool. It may move to the helper
  later.

### 2.6 Groundwork for streaming in mr-home

M10, when mr-home's Media starts; mr-home's own plan decides the library and the players.

- **`hls`.** fMP4 HLS segments made on demand.
  - Streams the client can play are copied, not transcoded.
  - A stream it cannot play is transcoded to a profile (bitrate ladder rungs as presets), with hardware encoding where
    `media@hwaccel` allows.
  - Subtitles go out as WebVTT, with the audio track of the viewer's choice.
- **The segment cache** is keyed to the source revision and profile, bounded in bytes, and served through
  ResourceFacade's range streaming with the source's access checks. Concurrent sessions are bounded
  (`media@stream-sessions`).
- **Music.** FLAC and ALAC to Opus or AAC for a phone on a metered network; tags and cover art from `probe`.

### 2.7 The ML engine: moqui-ml and `ec.ml`

D3, D9 and D10.

- **The crate.** A new crate `moqui-ml` (CC0, permissive dependencies only) in the static graph of the server, the
  desktop app and the Android app.
- **What is native.** The compiled part is candle and a small set of native operations around it.
- **What is script.** Each model's wiring is a JavaScript model script in a component, written against `ec.ml`, an API
  with PyTorch's names. A new model, or a fix to one, is a script and its weights, not a new binary.
- **Users.** Speech is the first. Embeddings for Semantic Find (now an external `llama-server`), small chat models for
  Assist's cheap features, and image models for mr-home's photo search can follow on the same engine (§7).

#### 2.7.1 What is native and what is a script

| Native, in `moqui-ml` | Script, in a component's `ml/` |
| --- | --- |
| candle's tensors and operations on CPU (CUDA and Metal in GPU builds), quantized matrix multiplies | Each model's architecture: which layers, in what order, with which settings |
| Fused blocks where a script would make too many calls: attention with a key/value cache, RoPE, RMSNorm and LayerNorm, softmax, sampling | The weight names (a checkpoint's own, read as they are) |
| Audio in and out: WAV and Ogg Opus decoding, mel spectrogram, STFT and inverse STFT, resampling | Decoding loops: greedy, beam, transducer, codebook and flow steps; streaming state |
| Tokenizers (`tokenizer.json`), the safetensors and GGUF loaders, the model store (§2.8) | Text and audio before and after: prompt templates, normalizing numbers for speech, joining segments |
| The ML thread pool, the call worker's audio frames, voice-activity gating | The mode's contract (§2.7.3) |

- **No GPL in the path.** A text to speech model that needs espeak-ng (GPL-3.0) for grapheme to phoneme is not a
  default, and espeak-ng is not linked or run. If a needed language has no other way, that model's phonemizer is a
  later `mr-gpl-helper` subcommand, decided then.
- **Inference: candle only** (D9). `candle-core`, `candle-nn` and `candle-transformers` 0.11 (MIT OR Apache-2.0, pure
  Rust, by Hugging Face).
  - **No other runtime.** No ONNX Runtime (`ort`), burn or tract, and no native library to ship on any platform.
  - **candle-transformers** is used for its loaders and quantized layers. Its models are references for writing
    scripts, not code we call.
  - **Hardware.** The packages build candle's CPU path (its own SIMD matrix code, `gemm`, threads on rayon).
  - **GPU builds.** CUDA (`cuda`) and Metal (`metal`) are build features for GPU builds: Metal on the macOS desktop
    app; CUDA for a server build made where the toolkit is.
  - **Never MKL.** Intel MKL (`mkl`) is never on: its licence is Intel's, not an open one.
  - **Tokenizers.** `tokenizers` 0.23 with `fancy-regex` only, as candle-core itself takes it: no Oniguruma, and no
    C++ for the SentencePiece trainer.
  - **The spike of 2026-12-05.** `speech_local::transcribe` was made a real greedy Whisper decode in Rust, full
    precision and quantized GGUF, with the tokenizer, behind `speech-local`. It was then built in the release package
    (Maximal with the dev tools) and reverted; the patch is kept outside the repository. Against the same build
    without it:

    | | Before | With candle | Added |
    | --- | --- | --- | --- |
    | `target/release/moqui` | 241.1 MiB | 247.1 MiB | +6.0 MiB (+2.5%) |
    | Stripped | 190.0 MiB | 194.5 MiB | +4.6 MiB (+2.4%) |
    | Stripped, gzipped | 84.4 MiB | 86.1 MiB | +1.7 MiB |

    - The build took 2 min 36 s, compiling candle and relinking.
    - The tree gained about 60 crates: candle, `gemm` and `pulp`, `safetensors`, `tokenizers`, `rayon`, `float8` and
      small helpers. `cargo deny check licenses` passed with the repository's `deny.toml`.
    - Most of the cost is candle-core's kernels (the k-quant types among them) and the tokenizer, paid once.
    - With the models in scripts, the binary carries `ec.ml`'s bindings in place of the model code. M0b measures the
      size again.

#### 2.7.2 `ec.ml`: PyTorch's names on candle

D10.

- **The rules:**
  1. **PyTorch's names and meaning**, where PyTorch has the operation. That means its broadcasting, `dim` and negative
     dims, `keepdim`, and `torch.nn.functional`'s names, so a reference implementation in Python ports line by line.
     - The names are PyTorch's own, snake_case included (`index_select`, `log_softmax`,
       `scaled_dot_product_attention`), not camelCase versions (D11, proposed).
     - Our additions, which PyTorch lacks, use the same style.
  2. **What candle lacks is added natively**, never emulated in a script: a loop over elements in the interpreter is
     far too slow.
  3. **Inference only.** No autograd and no optimizer; training is not in scope (§7).
  4. **Methods, not operators**: JavaScript has no operator overloading, so `a.add(b)` and `a.matmul(b)`.
  5. **Data crosses only at the edges**, as typed arrays (`Float32Array`, `Int32Array`, `Uint8Array`), never element
     by element.
  6. **An error names the operation, the shapes and the dtypes**, and is a JavaScript exception the script can catch.
- **The surface.** A sketch; `docs/dev/JS-ML.md` will be the reference, with `moqui-host.d.ts` and the typegen golden as
  AGENTS.md asks.

  | Area | `ec.ml` | PyTorch |
  | --- | --- | --- |
  | Making tensors | `tensor(data, {dtype, device})` from a typed array or nested arrays; `zeros`, `ones`, `full`, `arange`, `linspace`, `randn` (seeded), `cat`, `stack`, `where` | `torch.*` |
  | A tensor | `shape`, `dtype`, `device`, `dim()`, `size(d)`, `to(dtype or device)`, `float()`, `contiguous()` | `Tensor.*` |
  | Shape | `view`, `reshape`, `transpose`, `permute`, `unsqueeze`, `squeeze`, `expand`, `repeat`, `flatten`, `chunk`, `split` | the same |
  | Indexing | `narrow`, `select`, `slice(dim, start, end, step)` for `x[:, a:b]`, `index_select`, `gather`, `masked_fill`, `tril`, `triu` | the same; `slice` ours |
  | Math | `add`, `sub`, `mul`, `div`, `pow`, `matmul`, `exp`, `log`, `sqrt`, `rsqrt`, `tanh`, `sigmoid`, `abs`, `neg`, `clamp`, `sum`, `mean`, `max`, `min`, `argmax`, `cumsum`, `softmax`, `log_softmax`, `topk`, `sort`, `eq`, `gt`, `lt` | the same |
  | Out | `toArray()` (a typed array), `item()`, `tolist()` | `numpy()`, `item()`, `tolist()` |
  | `ec.ml.F` | `linear`, `conv1d`, `conv2d`, `conv_transpose1d`, `layer_norm`, `rms_norm`, `group_norm`, `embedding`, `gelu`, `silu`, `relu`, `elu`, `leaky_relu`, `glu`, `pad`, `interpolate`, `scaled_dot_product_attention` (fused: causal, a mask, grouped-query), `rope` (ours: the rotation styles in use) | `torch.nn.functional` |
  | `ec.ml.nn` | `Linear`, `Conv1d`, `ConvTranspose1d`, `Conv2d`, `Embedding`, `LayerNorm`, `RMSNorm`, `GroupNorm`, each made from a weight prefix; a quantized checkpoint's weights give quantized layers without the script asking; weight norm (`weight_g`, `weight_v`, common in audio codecs) folded at load | `torch.nn` with `load_state_dict` |
  | Weights | `load(files, {dtype, device})` gives a state dict: `get(name)`, `prefix(p)`, `has(name)`, `keys()`, `meta()` (GGUF's). Safetensors, sharded or not, and GGUF; loaded once per process by file and hash, and shared by every session | `load_file`, `state_dict` |
  | Generating | `KVCache`, `sample(logits, {temperature, top_k, top_p, repetition_penalty, seed})` | transformers' `generate` pieces |
  | Audio | `audio.decode(bytes)` (WAV, Ogg Opus), `audio.mel_spectrogram`, `audio.mel_filterbank`, `audio.stft`, `audio.istft`, `audio.resample` | torchaudio |
  | Tokens | `tokenizer(file)`: `encode(text, {add_special_tokens})`, `decode(ids, {skip_special_tokens})`, `token_to_id`. SentencePiece `.model` files through a small pure-Rust reader, or converted to `tokenizer.json` by the catalog (M0b) | Hugging Face tokenizers |
  | Memory | `scope(fn)`: the tensors made inside are freed when it returns, all but what it returns. Refcounting frees the rest when the last name lets go. `memory()` gives the counts | `tf.tidy` (TensorFlow.js) |

- **Where `ec.ml` is.**
  - The bindings are in `moqui-ml`, against the script engine's own crate. The server's `ec` gets them through
    moqui-core.
  - The desktop and Android apps, which do not link moqui-core, make a bare context with only `ec.ml` and a logger.
  - A model script uses only those two, so it runs the same in all three.

#### 2.7.3 Model scripts

- **What one is.** A model script is a script module ([JS-Service-Scripts, Script modules](../docs/dev/JS-Service-Scripts.md#script-modules)):
  a file whose value is an object of functions, in a component's `ml/` directory (`component://framework/ml/whisper.js`).
- **It is component code.** It is reviewed and versioned in git, and never downloaded with the weights. Weights are
  data; a script is never fetched beside them (Hugging Face's `trust_remote_code` is the case this rules out).
- **The contract by mode.** Every model has `load(weights, conf) -> model`, the files found by the catalog's names and
  its settings. Then:

  | Mode | Functions |
  | --- | --- |
  | `stt` | `transcribe(model, pcm16k, {language, timestamps}) -> {language, segments: [{start, end, text, words}]}`; to stream, `open(model, opts)` giving `push(pcm) -> partial` and `finish() -> final` |
  | `tts` | `voices(model)`; `speak(model, text, {voice, rate}, onFrame)`, `onFrame(pcm24k, timings)` once per chunk |
  | `vad` | `open(model)` giving `push(pcm) -> [{speech, start, end}]` |
  | `chat` | `generate(model, messages, {max_tokens, temperature, stop}, onToken)` |
  | `embed` | `embed(model, texts) -> [Float32Array]` |

- **Shared libraries.** Families share code: `ml/lib/transformer.js` is a decoder-only transformer with settings
  (attention kind, norm, RoPE scaling, experts), and `ml/lib/codec/` holds the audio codecs. A new Llama-like model is
  a settings object, not a new script.
- **Where it runs.**
  - Each session runs its script in a script context of its own on the ML pool (`ml@threads`), never the service
    pool.
  - The context has `ec.ml` and the logger only: no transaction and no entity or resource access. A model computes; it
    does not reach data.
  - The engine calls the contract once per chunk: a captions chunk, a text to speech frame of about 80 ms, a token.
    Never per 20 ms media frame.
- **When a script is too slow.** If M0b shows a script's calls cost too much in a hot path, the fix is a general
  native operation in `ec.ml` (a fused block), never a native model. Every model stays a script.
- **Tests without downloads.** A regression spec builds tiny random weights in the test, with the real names and
  small shapes, and runs the script. Shapes and wiring are checked in milliseconds. A real model's numbers are an
  opt-in test (§4).

#### 2.7.4 Speech on the engine

- **The interface for the framework's own callers.** Captions, the call worker, voicemail and dictation use Rust
  traits: `Stt`, `Tts`, `Vad`. Each has three implementations:
  - a model script through its contract;
  - an endpoint provider (the `transcribe` and `speak` bindings);
  - a fake for tests.
- **Output.** Text to speech gives 24 kHz PCM with word or phoneme timings where the model has them.
- **Threads.**
  - Inference runs on the ML pool (`ml@threads`), never on the service pool or a media thread.
  - Each mode has a bounded queue, and each call or user its share (`ml@max-concurrent`).
  - A model loads at first use, is shared, and unloads after `ml@idle-unload-minutes`.

### 2.8 Models: the defaults and how they arrive

**The defaults, proposed.** These come from the web research of 2026-12-05 (model cards, READMEs and leaderboards
read that day). Sizes, speeds and licences are as published and are checked again in M0b. The user's own listening
decides (open point 4).

Each model is a model script (§2.7.3). The last column names the script and what it is ported from. Almost always that
is the model's own PyTorch reference, with any Rust port (candle-transformers, Kyutai's `moshi`) read beside it.

| Role | Model | Size | Licence (code / weights) | Why | Script, ported from |
| --- | --- | --- | --- | --- | --- |
| Text to speech, default | Kyutai **Pocket TTS** (100M) | 236 MB safetensors; int8 option | MIT / CC-BY-4.0 (gated download) | No grapheme-to-phoneme step: it takes SentencePiece text tokens, so no espeak-ng. It streams, about 200 ms to first audio and 2.3–6x real time on 2–4 CPU cores. Seven European languages; voices from a WAV | `ml/pocket_tts.js`, from Kyutai's PyTorch, with the community candle port beside it |
| Text to speech, small (phone) | Pocket TTS's small English variants (18M, 6.9M) | under 100 MB | as Pocket TTS | The same script as the default, with other settings | `ml/pocket_tts.js` |
| Text to speech, quality (2–4 GB) | **Qwen3-TTS 1.7B** | about 3.8 GB bf16 | Apache / Apache | Ten languages, 3 s voice cloning, text tokens. About 0.2x real time on an M4 CPU, so it needs a GPU in a live call: files and prompts on CPU, calls on GPU | `ml/qwen3_tts.js`, from Qwen's PyTorch, with the candle ports (`qwen_tts`, `any-tts`) beside it |
| Speech to text, default | OpenAI **Whisper large-v3-turbo** | q5 574 MB, q8 874 MB GGUF | MIT / MIT | 99 languages; candle-transformers has it, full and quantized (the spike's code, the reference for M0b's script). It does not stream, and the captions' path already cuts speech into chunks at pauses, which suits it | `ml/whisper.js`, from candle-transformers and OpenAI's PyTorch |
| Speech to text, small (phone) | Whisper **base** or **small**, quantized | about 60 to 250 MB | MIT / MIT | The same script as the default | `ml/whisper.js` |
| Speech to text, candidate default | NVIDIA **Parakeet TDT 0.6B v3** | about 670 MB int8; about 2 GB RAM | CC-BY-4.0 | 25 European languages, word timestamps, about 1.3 WER points better than Whisper turbo and faster on CPU. It replaces Whisper as the default only if M0b's script (a FastConformer encoder and a TDT decoder) holds its accuracy and speed | `ml/parakeet.js`, from NeMo's PyTorch |
| Speech to text, streaming | Kyutai **STT 1B** (English and French) | about 1 GB | Apache code / CC-BY-4.0 weights | True streaming (0.5 s delay) with its own voice activity, for live captions and Assist's turns in English and French | `ml/kyutai_stt.js`, from Kyutai's Rust (`moshi`, on candle) and PyTorch |
| Speech to text, quality (2–4 GB) | **Qwen3-ASR 1.7B** | 1.7B | Apache | 30 languages, about 5.5 WER | `ml/qwen3_asr.js`, from Qwen's PyTorch, with the `qwen3-asr` candle crate beside it |
| Voice activity | **Silero VAD** (to check: version and licence, MIT as known) | about 2 MB | MIT | Small and standard: turn ends for captions and the worker | `ml/silero_vad.js`, from its PyTorch source; it is published as TorchScript and ONNX, so the weights need a safetensors copy (open point 9) |

**Not first in line** under D9 and D10: Kokoro-82M (espeak-ng outside English), Nemotron 3.5 streaming, Moonshine,
Phonon 31M and Granite Speech. Each was proposed for a runtime we no longer use. Any of them can come later as a model
script, its weights in safetensors or GGUF, if M0b or a user finds it worth having.

**Not defaults, and why** (the same research):

- **Piper** is now `piper1-gpl`, GPL-3.0 with espeak-ng inside.
- **Kitten TTS 2:** the licence of its small models' weights is disputed (issue #203, open), and the 1.7B model is under
  a community licence.
- **Non-commercial or restricted weights:** Supertonic (OpenRAIL-M), OmniVoice, F5-TTS, Spark-TTS, XTTS-v2, IndexTTS,
  Fish S2, VibeVoice ("research only") and Phonon 40M.
- **Retired:** Chatterbox, since August 2026.
- **Wrapper crates that link espeak-ng or a port of it:** `kokoroxide`, `kokoro-micro`, `kokoro-tiny`, `kittentts`, and
  sherpa-onnx before 2.0.
- **Speaker attribution in calls:** each leg is its own track, so calls need no diarization model; a single-microphone
  room is open point 7.

**How they arrive** (D6):

- **Never in the binary or a repository.** A catalog in the framework lists each model:
  - its files and their URLs (Hugging Face at a pinned revision) with sha256 and size;
  - its licences and the attribution its licence asks for;
  - its languages and voices.
- **Kept** in `ml@models-location`, `models/` in the runtime by default; the desktop and the phone use their app
  data directory.
- **Fetched:**
  - `ml@download` is `ask` (the default: an admin presses Download in System › Models), `auto` (at first use), or
    `never` (air-gapped: copy the files in);
  - `moqui models list|fetch|verify|remove` does the same from the command line, and a container image can fetch in a
    build stage;
  - a file whose hash does not match is removed and refused.
- **Notices.** The installed models and their attributions show in System › Models and in the app's notices (a
  CC-BY-4.0 model must be credited where it is used).

### 2.9 Speech on the server

- **`speech-local` is built**, in Maximal, Enterprise and Debug. Lite is open point 5.
  - `calls/captions@provider` `local`, `voicemail@transcribe` and Assist's dictation use the local engine when the
    `transcribe` feature has no endpoint model bound, or when an admin binds it to `local`.
  - The captions notice already says `local`.
- **A `speak` binding** for text to speech, beside `transcribe`: an endpoint model (`POST /v1/audio/speech`) or `local`.
  `llm-facade` gets `<bind feature="speak"/>` the way the others bind.
- **The gateway** (`/llm/v1`) answers `/audio/transcriptions` and `/audio/speech` from the local models too. A desktop
  in client mode, an agent or another server can then use this server's speech with its account's key and quotas.
- **Services** `org.moqui.speech.SpeechServices`: `transcribe#Audio` (a resource or bytes, a language) and `speak#Text`
  (text, voice, format: Ogg Opus, WAV or PCM). A screen gets spoken audio from a transition that streams it.
- **Prompts from text.** A voicemail or IVR prompt, a queue message and a recording notice may be text: it is spoken by
  `speak#Text` into the WAV the phone engine plays, cached by text, voice and model, and made again when the model
  changes.
- **Conf:**
  - `<ml models-location download threads max-concurrent idle-unload-minutes device/>` for the engine. `device` is
    `cpu`, `cuda`, `metal` or `auto`.
  - `<speech stt-model tts-model tts-voice vad-model/>` for the models speech uses, each a catalog name.

### 2.10 The built-in speech worker

- **The bridge in process.** `calls/agent@url` `local:` runs the agent bridge's worker in the media node's process
  instead of over `ws://`, with the same messages and events as [Call-Agent](../docs/interfaces/Call-Agent.md), so the
  apps' agent services do not change. An external `ws://` worker stays supported.
- **Per agent leg:**
  - the room's 16 kHz audio (less the agent) goes through voice activity, then turns, then speech to text, and comes
    out as `turn.final`;
  - `say { id, text, opts }` is spoken sentence by sentence as 24 kHz frames, with `say.first_audio` and `say.done`;
  - `say.visemes` come from the model's phoneme timings, else from the audio's energy;
  - speech starting while the agent talks is barge-in: `clear` and `barge`.
- **Targets to measure in M0b:**
  - first audio within 500 ms of `say` for a short sentence on a 4-core server CPU;
  - `turn.final` within 1 s of the end of a 5 s turn;
  - at least 4 agent legs on that CPU.

### 2.11 Assist in calls

This takes over [Assist-Presenter](archive/Assist-Presenter.md) AP7 (§2.13, D14) and widens it: Assist as a voice in a
call, with or without the presenter's stage.

- **Hearing** goes through the captions' path, which cuts each speaker's audio and names the leg, so a request is
  attributed (D14). A caption from a director that starts with the agent's name ("Assist, …") is a request; others are
  ignored.
  - With the presenter, the directors are the presenter's.
  - Without it, they are the host and the people the host names.
- **Speaking** goes through a `CltAgent` leg with `say` on the built-in worker. Answers are streamed from the model
  sentence by sentence into `say`, and are also posted as text in the call's chat.
- **Who it acts as.** The director's own Assist: their permissions, their quota, the Constitution and their tools'
  approvals. A request that needs an approval asks the director on their screen, never by voice.
- **Notice.** Every leg is told that Assist is listening, with the captions' notice naming the provider.
- **Refused** in an end-to-end encrypted call (the server cannot hear it), as captions are.

### 2.12 Transcripts of calls in Knowledge or Files

- **Kept live.** A host turns on "Keep a transcript" in a call, or a room or call link turns it on by default. It runs
  captions with `store` (local by default). Every leg gets a notice that a transcript is kept and who keeps it. The
  notice and consent follow the recording's (D7): `calls/transcript@ack-required`, acknowledging and withdrawing, a
  phone's tone and its key 1.
- **Made from a recording.** "Transcribe" on a recording runs speech to text on each leg's own track, which gives the
  speaker without diarization, and merges the turns by time. It is not live, so it may use the quality model.
- **The document:**
  - the call, room, date and duration, and the people;
  - turns as `hh:mm:ss Name: text`;
  - optionally a summary, decisions and action items by Assist (the `summarize` binding; when that model is not local,
    the host is told before it runs).
- **Saved** where the host picks: a page in a Knowledge space (`WikiServices`), or a Markdown file in their Files
  (`Calls/<date> <room>.md` by default).
  - Private to the host by default (D8). Sharing it is the host's choice, through the space's or the file's own sharing.
  - It is indexed for search as any page or file is.
- **Retention.** `CallTranscript` rows follow the recording's retention and go with a deleted recording. A saved
  document is the host's thereafter; deleting the recording does not delete it, and the dialog says so.
- **Refused** in an end-to-end encrypted call, as captions are.

### 2.13 Desktop and mobile

- **Desktop with its own node:** everything above runs in process. The media helper beside it is open point 1.
- **Desktop as a client, and the Android app:** `moqui-ml` in the app's Rust core, with the framework's model scripts
  bundled in the app as its screens are (versioned with the app; only the weights are downloaded), and host commands:
  - `speech_transcribe`: dictation in Assist's drawer and the chat composer, on the device;
  - `speech_speak`: reading Assist's answers and messages aloud, also for accessibility;
  - `speech_models`: list, download (asked; on the phone over Wi-Fi or another unmetered network only, as map
    packages are) and remove.
- **The shell's `moqui.speech`** has the same calls, and the drawer picks in order:
  1. the device's model;
  2. the server's local speech (through the gateway);
  3. an endpoint;
  4. the browser's or the platform's speech API, only where the conf allows it (`browser-dictation`, off by default:
     the audio may go to the vendor).
- **The phone** uses the small models, on the CPU, while the app is in front.
- iOS comes with the iOS app (§7).

## 3. Phases

M0 first; M1 stands alone; M2 before M3, M4 and M10; M5 before M5b, and M5b before M6 to M9. Each phase's commit has its own regression
tests (§4), and `./moq test-framework` runs once at the end of a batch.

| Phase | What | Done when |
| --- | --- | --- |
| M0 | Spikes, measured and written here. M0a: the HEIC decoders on the corpus. M0b: the text to speech and speech to text candidates on candle, on a server CPU, a desktop and a mid-range Android phone (real-time factor, first audio, memory, a listening test); the third-party candle ports read for quality and licence; a prototype of `ec.ml` with enough of the API for Whisper, and `ml/whisper.js` on it, against the spike's Rust Whisper on the same audio: speed, peak memory, the native calls per decoded token, and the binary's size; the native calls per 80 ms frame of a first cut of Pocket TTS; a first cut of Parakeet and Silero, to see their cost; SentencePiece's `.model` read in Rust. M0c: the static FFmpeg and x264 build in `mr-gpl-helper` on Linux x86-64 and aarch64, macOS and Windows: time, size, codecs. | A pick for each, with numbers, in §2.1, §2.8 and §6 |
| M1 | HEIC and HEIF in `moqui-image` (§2.1): read, orientation, P3 to sRGB, previews, chat renditions; licence review rows | HEIC fixtures decode, previews show, hostile files are refused within limits |
| M2 | The media helper (§2.2, §2.3): `moqui-media` `helper-proto`, the `media` subcommand (`hello`, `probe`, `thumbnail`, `transcode` with the first presets, `pcm`, `waveform`), the build in `./moq build`, the job runner, conf, monitoring, licence review row | The fake helper's protocol tests and the helper's own tests pass; a real probe and thumbnail pass in an opt-in test with the built helper |
| M3 | Business media (§2.5): video and audio previews, playback variants, phone audio from any file, chat posters, voice notes kept as Ogg Opus, MMS variants | Each use through the fake helper in the regression suite; one acceptance walk with the real helper |
| M4 | Recordings (§2.4): audio export, `compose` and the video export, playback variants | An export of a three-person recording with a screen share plays in Chromium |
| M5 | The ML engine (§2.7): `moqui-ml`, `ec.ml` with `docs/dev/JS-ML.md`, its typings and the typegen golden, the bare context for the apps, the catalog, the model store and `moqui models`, System › Models | Each operation against values PyTorch computed (fixtures made once, outside the tests); a transformer script on tiny random weights; the size of the release binary recorded |
| M5b | Speech on the engine (§2.7.4 to §2.9): `ml/whisper.js`, `ml/pocket_tts.js`, `ml/silero_vad.js`, `ml/lib/`, local `transcribe`, the `speak` binding, the gateway's audio routes, prompts from text | Each script on tiny random weights in the regression suite; one opt-in test per real model |
| M6 | The built-in speech worker (§2.10) | An agent leg on `local:` answers `say` and `turn.final` in a call, meeting §2.10's targets in an acceptance spec |
| M7 | Assist in calls (§2.11) | A director's spoken request runs and is answered aloud; a non-director's is ignored |
| M8 | Transcripts (§2.12): live and from a recording, notice and consent, the document, saving to Knowledge or Files | A transcript of a two-person call lands in the host's Files and in a Knowledge space, private |
| M9 | Desktop and Android (§2.13) | Dictation and read-aloud work offline on both, with models downloaded under the network rule |
| M10 | Streaming groundwork (§2.6), when mr-home's Media starts | A 4K HEVC file plays in Chromium over HLS, transcoded with VAAPI where present |

## 4. Tests

- **Regression.**
  - `moqui-image`: small HEIC fixtures made for the repository (a grid, a rotated one, 10-bit, one with alpha, a
    truncated one).
  - mr-moqui's side of the helper: a fake media helper, as the mesh has, for the protocol, the queue, time and memory
    limits, a crash, a refused path and a missing helper.
  - The helper's own cargo tests, with tiny media fixtures, among them the hostile playlist inside an AVI, which must be
    refused.
  - `ec.ml`: each operation against values PyTorch computed for the same inputs, kept as small fixtures made once
    outside the test run (PyTorch is not a test dependency).
  - Model scripts: each on tiny random weights with its real names and small shapes, built in the test.
  - Speech: a fake engine behind the traits for captions, the worker's events, barge-in, transcripts and the gateway
    routes.
  - No regression test downloads a model.
- **Opt-in** (`#[ignore = "..."]` or an opt-in `[[test]]`, run by `./moq accept-all`): each real model on a fixed WAV,
  for text within a word error bound, and spoken audio of the expected length.
- **Acceptance**, one per walk, added with its phase:
  - a recording exported to MP4 and played;
  - the voice agent on `local:`;
  - Assist in a call;
  - a transcript saved to Files and to Knowledge.

  Each runs alone when added (`./moq accept <component> --spec Name`).
- **Security.** Every service checks access to the source resource, the helper's protocol and demuxer lists hold, and
  no request names a model URL or a helper path. A proof only where an ASVS requirement fits (V12, files).

## 5. Decisions

| # | Decision | Whose |
| --- | --- | --- |
| D1 | HEIC and HEIF by a pure-Rust, MIT or Apache decoder in the main binary; no libheif | The user's, 2026-12-05 |
| D2 | FFmpeg in `mr-gpl-helper`'s `media` subcommand, for recordings and business media now and mr-home's streaming later | The user's, 2026-12-05 |
| D3 | Local text to speech and speech to text in a permissive crate (`moqui-ml`) in the server, desktop and Android builds, for Assist in calls and transcripts; no espeak-ng or other GPL in the speech path | The user's direction, 2026-12-05; "no GPL in the path" proposed |
| D4 | The Signal adapter waits, in Future-Plans, for community interest | The user's, 2026-12-05 |
| D5 | FFmpeg built `--enable-gpl --enable-version3` with x264, from pinned tarballs; apps name presets, never FFmpeg options; the helper's protocols and demuxers are listed | Proposed |
| D6 | Model weights are fetched by a catalog with pinned revisions and hashes, never shipped in a binary or repository; `ask` by default | Proposed |
| D7 | A kept transcript has the recording's notice and consent | Proposed |
| D8 | A saved transcript is private to the host until they share it | Proposed |
| D9 | candle is the only inference runtime: no ONNX Runtime, burn or tract | The user's, 2026-12-05 |
| D10 | `moqui-ml` holds candle and the native operations; each model is a model script in a component on `ec.ml`, an API with PyTorch's names and meaning, so a model changes without a new binary; model scripts are component code, never downloaded with weights | The user's, 2026-12-05; "never downloaded" proposed |
| D11 | `ec.ml` uses PyTorch's own names, snake_case included, not camelCase versions | Proposed |

## 6. Open points

1. **The helper in packages.** Bundle `mr-gpl-helper` with the desktop app and the server archives (an aggregate, with
   its source offer), or keep it a separate install as today? Bundling is what makes "no operator installs" true for
   media.
2. **Codec patents.** H.264 and AAC encoding (x264, FFmpeg's AAC) and HEVC decoding (HEIC) in binaries we distribute.
   The alternative output is AV1 and Opus (royalty-free; Safari plays AV1 only with hardware decode) or OpenH264
   (Cisco's binary). This needs a legal read, not a technical one.
3. **Scripts to keep.** Each model is a script we keep up with its upstream: Whisper, Pocket TTS and Silero first,
   then Qwen3-TTS, Qwen3-ASR, Kyutai STT and Parakeet if M0b keeps it. Two things to decide with M0b's numbers:
   - Is the script overhead in a hot path small enough with the fused blocks of §2.7.1?
   - Which further operations go native?
4. **The model defaults** (§2.8), after M0b and the user's listening. Pocket TTS's weights are a gated download on
   Hugging Face (terms accepted at download time). CC-BY-4.0 allows a mirror with attribution, and `ml@download`
   needs one or a token.
5. **Lite.** Do speech and media belong in the Lite package?
6. **Landlock and seccomp** for the media helper on Linux.
7. **One microphone, several people.** Diarization for a room of people around one device; each leg is one speaker
   today.
8. **Windows.** FFmpeg's static build under MSVC for the helper, and its place in `windows.yml`.
9. **Weights only as safetensors or GGUF.** A pickle (`.pth`, `.bin`) is code and is never loaded. A model published
   only as a pickle, TorchScript or ONNX (Silero) needs a safetensors copy. Where? Options:
   - a mirror under the project's own Hugging Face or GitHub account, with the licence's attribution;
   - a conversion `moqui models` runs: ONNX's weights read in Rust; a pickle never is.
10. **`ec.ml` in server scripts at large.** Should services and screens also have `ec.ml` (to run a model inline, or
    compute on tensors), or only model scripts in their own contexts? Proposed: only model scripts at first; services
    call models through the speech and model services, which queue and share.

## 7. Later and not in scope

- The Signal adapter ([Future-Plans](Future-Plans.md#comms), D4).
- Captions in an end-to-end encrypted call made on each device from its own microphone and shared in the encrypted
  room.
- The iOS app.
- Voice cloning, and a person's own voice for Assist: consent and misuse need their own design first.
- Translated captions.
- More of the engine's users, each a plan of its own:
  - embeddings for Semantic Find in process (EmbeddingGemma-300M as a script, in place of the external `llama-server`);
  - small chat models for Assist's cheap features (title, classify, summarize) and offline use on the desktop and the
    phone; large Assist models stay on an endpoint, where llama.cpp or vLLM outrun candle on a CPU;
  - image models for mr-home's photo search and tags (CLIP-like), and OCR.
- Training and fine-tuning: `ec.ml` has no autograd.
- Not pursued from the 2026-12-05 research: MuPDF for previews (Chromium and pdf.js stay), and libclamav in the
  helper (GPL-2.0 does not combine with GPL-3.0; a scanner would talk to `clamd` over its socket).
