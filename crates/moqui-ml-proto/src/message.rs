/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! The messages (plans/archive/ML-Helper.md §2.1): an [`Envelope`] of a [`Body`], a call id and a session id, as one
//! frame.
//!
//! - **The handshake.** The helper's first message is its [`Hello`] (its protocol versions, version and source
//!   revision, engine, build, devices and host memory). The server reads it with [`read_hello`], which agrees on the version both speak
//!   before it reads the rest of the hello, and answers [`Body::Welcome`] with that version, then [`Body::Configure`]
//!   with the engine's settings; or [`Body::Refused`] ([`refusal`]) and ends the link, and the helper exits with
//!   [`crate::EXIT_VERSION`]. The hello's `protocol` and its place (`{"body": {"hello": {"protocol": [1, 1], ...}}}`)
//!   are the same in every version, so a helper of another version is refused for its versions however the rest of
//!   its hello has changed. At the version agreed, the helper's engine and devices are open names ([`EngineName`],
//!   [`DeviceName`]): one the server does not know reads, and the server passes over it. A helper takes only a
//!   welcome within its own versions ([`check_welcome`]).
//! - **Calls.** The server numbers each request it sends (`call`); the answer, the chunks streamed before it and a
//!   [`Body::Cancel`] of it carry that number. [`Body::Open`] answers [`Body::Opened`] with the new session's id
//!   (`session`), which each [`Body::Call`] on it and its [`Body::Close`] carry; a call answers its chunks, then
//!   [`Body::Done`] or [`Body::Failed`].
//! - **The helper's own.** [`Body::Status`] (asked or not), [`Body::Log`] records, [`Body::Error`] for a message it
//!   could not read or serve (with the call, when the header named one).
//! - **Samples.** A body's samples (a request's PCM, a speech frame, embeddings) are the frame's payload, described in
//!   the header (`blob`: f32 or i16, how many, the vectors' lengths). The images of a chat or of an image request cross the same way, their
//!   files one after another (`bytes`, with each one's length), within [`crate::image`]'s limits, which both the sender
//!   and the receiver check. Samples past [`MAX_PAYLOAD`] cross as a file in
//!   a directory under the runtime that the sender writes (a new file, never through a link) and the receiver reads,
//!   held to that directory, and removes, whether it reads the message or refuses it; a sender that does not get the
//!   frame written removes it too.

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::frame::{read_frame, write_frame, Frame, MAX_PAYLOAD};
use crate::types::{
    Chunk, DeviceName, EngineConfig, EngineName, Fit, FitReport, LoadedModel, Memory, Mode, ModelSpec, Need,
    OpenBounds, Pcm, Request, Response, SessionError,
};
use crate::{image, ProtoError, PROTOCOL};

/// The most bytes of samples a file may hold, which are read into memory whole: a whole transcription's input is about
/// 115 MB (half an hour), and all 121 frames of a video of 1280 by 704 at once are 327 MB. More frames go in parts.
pub const MAX_FILE_PAYLOAD: u64 = 512 * 1024 * 1024;

/// The chunks of a call a helper sends beyond those its caller has taken ([`Body::Taken`]): about 5 s of speech.
pub const CHUNKS_AHEAD: u64 = 64;

/// The bytes of samples in the chunks sent beyond those taken, past which no other is sent: a few of a video's
/// frames. A chunk larger than this goes alone.
pub const CHUNK_BYTES_AHEAD: u64 = 16 * 1024 * 1024;

/// A message: its body, the call it belongs to and the session it is about.
#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    /// The request's number, which its answer, its chunks and a cancel of it carry.
    pub call: Option<u64>,
    /// The session (from [`Body::Opened`]) a call, a close or a session's answer is about.
    pub session: Option<u64>,
    pub body: Body,
}

/// What a message says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Body {
    /// Helper: its first message.
    Hello(Hello),
    /// Server: the version agreed.
    Welcome { protocol: u32 },
    /// Server: the hello is refused, and the link ends.
    Refused { reason: String },
    /// Server: what the helper runs with, once, after the welcome: the engine's settings and the directories it may
    /// reach. A change of settings starts another helper.
    Configure(Configure),
    /// Server, a call: open a session of `spec` for `caller` (`moqui_ml::session::Engine::open_bounded`); `options`
    /// are every call's defaults.
    Open {
        spec: ModelSpec,
        caller: String,
        options: Value,
        bounds: OpenBounds,
    },
    /// Helper: the open's session, in `session`.
    Opened,
    /// Server, a call on `session`: a request, with its deadline when not the engine's.
    Call {
        request: Request,
        timeout: Option<Duration>,
    },
    /// Helper: a chunk of a call's response.
    Chunk(Chunk),
    /// Server: the caller of a call has taken `chunks` of its chunks so far, or wants no more of them held back
    /// (`u64::MAX`: it let the call go). To a helper of [`crate::PACES_CHUNKS`] or later.
    Taken { chunks: u64 },
    /// Helper: a call's response.
    Done(Response),
    /// Helper: an open or a call failed.
    Failed(SessionError),
    /// Server: stop the call `call`, or give up its open's wait (`OpenBounds::give_up`); with `ask`, ask it to stop
    /// and interrupt none (`Session::ask_stop`).
    Cancel { ask: bool },
    /// Server: the caller lets `session` go.
    Close,
    /// Server, a call: how a model with `need` would fit now.
    AskFit { model: String, need: Need },
    /// Helper: the fit.
    Fit(Fit),
    /// Server, a call: how the model `spec` would fit now and where, on the device it would load on at the dtype it
    /// loads at there (plans/archive/ML-Helper.md H-6). A helper before it answers `error`, and the server asks
    /// `AskFit`.
    AskPlace { spec: Box<ModelSpec> },
    /// Helper: the fit, the device and its memory.
    Placed(FitReport),
    /// Server, a call: unload the idle sessions of `model`.
    Unload { model: String },
    /// Helper: how many were unloaded.
    Unloaded { sessions: usize },
    /// Server, a call: the helper's status.
    AskStatus,
    /// Helper: its status, asked (with the call) or not.
    Status(Status),
    /// Helper: a log record (a model script's `ec.logger`, the engine's own).
    Log(LogRecord),
    /// Either side: a message that could not be read or served.
    Error { message: String },
    /// Server: stop everything and exit.
    Shutdown,
}

/// The directory of the kernel cache where CUDA's driver keeps the kernels it compiles, so it does that once on a machine:
/// tens of seconds for a large model, at its first call.
pub const CUDA_KERNELS: &str = "cuda";
/// What names that directory to the driver, which reads it as it starts: before the helper is configured, so in the
/// environment the server starts it with.
pub const CUDA_CACHE_ENV: &str = "CUDA_CACHE_PATH";

/// What the helper runs with ([`Body::Configure`]): the engine's settings, and the directories it reads and writes,
/// which a helper that confines itself (Landlock on Linux) holds itself to before its first session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Configure {
    pub engine: EngineConfig,
    /// Where `ec.ml.require` finds script libraries (each component's `ml/`): read.
    pub lib_roots: Vec<PathBuf>,
    /// The directories of the components' model scripts: read.
    pub script_roots: Vec<PathBuf>,
    /// Where the GPU backends keep what they compile (the models location's `.kernels`: Vulkan's pipeline cache, an
    /// integrated GPU's probe, CUDA's kernels in [`CUDA_KERNELS`]): read and written.
    pub kernel_cache: Option<PathBuf>,
    /// The directory samples past the payload's limit cross through, both ways, and the helper's tmp: read and written.
    pub spill: Option<PathBuf>,
    /// The catalog models' own files locations (`LlmLocalModel.filesLocation`), resolved: read. Read by a helper of
    /// [`crate::FILES_LOCATIONS`] or later; absent from a server before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files_locations: Vec<PathBuf>,
}

impl Configure {
    /// `engine` with no directories but its own.
    pub fn of(engine: EngineConfig) -> Configure {
        Configure {
            engine,
            lib_roots: Vec::new(),
            script_roots: Vec::new(),
            kernel_cache: None,
            spill: None,
            files_locations: Vec::new(),
        }
    }
}

/// The helper's hello.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    /// The protocol versions it speaks, `(lowest, highest)`.
    pub protocol: (u32, u32),
    /// The helper binary's version.
    pub version: String,
    /// The source revision it was built from (the git commit, as the server's own `moqui version` says it), read after
    /// the versions are agreed: with [`Hello::version`], its build, which the server compares with its own and warns
    /// of when they differ (a helper left from an older build). `None` from a helper before it, read as unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The tensor engine its sessions run on.
    pub engine: EngineName,
    /// What it was built with (`moqui_ml_meta::device::BuiltWith::names`).
    pub built_with: Vec<String>,
    /// The devices it can compute on, the CPU first.
    pub devices: Vec<DeviceInfo>,
    /// The host's memory.
    pub memory: Memory,
}

impl Hello {
    /// A hello of this side's [`PROTOCOL`].
    pub fn new(version: &str) -> Hello {
        Hello {
            protocol: PROTOCOL,
            version: version.to_string(),
            revision: None,
            engine: EngineName::Candle,
            built_with: Vec::new(),
            devices: Vec::new(),
            memory: Memory::default(),
        }
    }
}

/// A device a helper can compute on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub kind: DeviceName,
    /// As the system names it (`NVIDIA GeForce RTX 4090`, `Apple M1 Pro`).
    pub name: String,
    pub total_bytes: Option<u64>,
    /// Measured as admission measures it (`moqui_ml::device::gpu_memory`), again at each status.
    pub free_bytes: Option<u64>,
    /// Whether it computes in bf16 (NVIDIA's Vulkan does not, and loads a bf16 file at f32); absent is unknown, and from
    /// a helper before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bf16: Option<bool>,
    /// Whether it is an integrated GPU (Vulkan tells); absent is unknown, and from a helper before
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integrated: Option<bool>,
    /// An integrated GPU's probe against the CPU (plans/archive/Candle-Vulkan.md VK4): whether it won, so `ml@device` `auto`
    /// takes it. Said in the status once the engine is ready ([`crate::READY_STATUS`]); absent where it was not
    /// weighed (a discrete GPU, an integrated one beside a better GPU or with `ml@device` named), and in the hello.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beats_cpu: Option<bool>,
}

/// What a helper holds and waits on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub loaded: Vec<LoadedModel>,
    /// The callers waiting in each mode's queue (the modes with any).
    pub queued: Vec<Queued>,
    pub memory: Memory,
    pub devices: Vec<DeviceInfo>,
    /// How the system holds the helper to its directories and from new sockets, in words for an administrator; absent
    /// from a helper before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queued {
    pub mode: Mode,
    pub waiting: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

/// A line of the helper's log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogRecord {
    pub level: LogLevel,
    /// The model whose script logged it, or none for the engine's own.
    pub model: Option<String>,
    pub message: String,
}

/// The server's side of the handshake: the version both speak, or why the hello is refused.
pub fn agree(hello: &Hello) -> Result<u32, ProtoError> {
    agree_range(hello.protocol)
}

/// Whether a helper that said `hello` reads the configure's `files_locations`: at the version agreed,
/// [`crate::FILES_LOCATIONS`] or later. One before it ignores them, so it cannot read a model kept in one.
pub fn reads_files_locations(hello: &Hello) -> bool {
    agree(hello).is_ok_and(|version| version >= crate::FILES_LOCATIONS)
}

/// Whether a helper welcomed to `protocol` takes the images of a chat request ([`crate::IMAGES`]).
pub fn takes_images(protocol: u32) -> bool {
    protocol >= crate::IMAGES
}

/// Whether a helper welcomed to `protocol` makes images ([`crate::MAKES_IMAGES`]).
pub fn makes_images(protocol: u32) -> bool {
    protocol >= crate::MAKES_IMAGES
}

/// Whether a helper welcomed to `protocol` has live conversations ([`crate::LIVE`]).
pub fn converses(protocol: u32) -> bool {
    protocol >= crate::LIVE
}

/// Whether a helper welcomed to `protocol` says its status, unasked, once its engine is ready after the configure
/// ([`crate::READY_STATUS`]); one before it does not, and the server takes it as ready once the configure is sent.
pub fn says_ready_status(protocol: u32) -> bool {
    protocol >= crate::READY_STATUS
}

/// Whether a helper welcomed to `protocol` sends a call's chunks as its caller takes them
/// ([`crate::PACES_CHUNKS`]).
pub fn paces_chunks(protocol: u32) -> bool {
    protocol >= crate::PACES_CHUNKS
}

fn agree_range(theirs: (u32, u32)) -> Result<u32, ProtoError> {
    moqui_helper::proto::negotiate(PROTOCOL, theirs).ok_or(ProtoError::Version { ours: PROTOCOL, theirs })
}

/// The server's side of the handshake, from the helper's first frame: its hello and the version both speak. The
/// hello's versions are read and agreed on before the rest of it, so a helper of another version is a
/// [`ProtoError::Version`] however the rest of its hello has changed. On an error the server answers [`refusal`] and
/// ends the link.
pub fn read_hello(frame: &Frame) -> Result<(Hello, u32), ProtoError> {
    if let Some(theirs) = hello_range(&frame.header) {
        agree_range(theirs)?;
    }
    match Envelope::from_frame(frame, None)? {
        Envelope {
            body: Body::Hello(hello),
            ..
        } => {
            let agreed = agree(&hello)?;
            Ok((hello, agreed))
        }
        message => Err(ProtoError::Message {
            call: message.call,
            message: "the helper's first message is not its hello".to_string(),
        }),
    }
}

/// The server's answer to a hello it does not take (`error` from [`read_hello`]), before it ends the link.
pub fn refusal(error: &ProtoError) -> Body {
    Body::Refused {
        reason: error.to_string(),
    }
}

/// A hello's protocol versions, the one part of it every version keeps where it is.
#[derive(Deserialize)]
struct HelloRange {
    body: HelloOnly,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum HelloOnly {
    Hello { protocol: (u32, u32) },
}

/// The protocol versions of `header` when it is a hello.
fn hello_range(header: &[u8]) -> Option<(u32, u32)> {
    let HelloOnly::Hello { protocol } = serde_json::from_slice::<HelloRange>(header).ok()?.body;
    Some(protocol)
}

/// The helper's side: the welcome's version when it is one of this side's.
pub fn check_welcome(protocol: u32) -> Result<u32, ProtoError> {
    moqui_helper::proto::agreed(protocol, PROTOCOL).ok_or(ProtoError::Version {
        ours: PROTOCOL,
        theirs: (protocol, protocol),
    })
}

// ---- Samples ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SampleKind {
    F32,
    I16,
    /// Files as they are.
    Bytes,
}

impl SampleKind {
    fn size(self) -> u64 {
        match self {
            SampleKind::F32 => 4,
            SampleKind::I16 => 2,
            SampleKind::Bytes => 1,
        }
    }
}

/// The header's description of the payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Blob {
    kind: SampleKind,
    /// Samples, all rows together.
    len: u64,
    /// The vectors' lengths, for embeddings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rows: Option<Vec<u64>>,
    /// The file the samples are in, when not the payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<PathBuf>,
}

/// A body's samples.
enum Samples<'a> {
    F32(&'a [f32]),
    I16(&'a [i16]),
    Rows(&'a [Vec<f32>]),
    Files(&'a [Vec<u8>]),
    Bytes(&'a [u8]),
}

impl Body {
    /// The samples this body carries out of its JSON, when it is a kind that carries any.
    fn samples(&self) -> Option<Samples<'_>> {
        match self {
            Body::Call {
                request: Request::Transcribe { pcm, .. } | Request::Push { pcm } | Request::Hear { pcm, .. },
                ..
            } => Some(match pcm {
                Pcm::F32(samples) => Samples::F32(samples),
                Pcm::I16(samples) => Samples::I16(samples),
            }),
            Body::Chunk(Chunk::Frame { pcm, .. }) => Some(Samples::F32(pcm)),
            Body::Done(Response::Heard { pcm, .. }) if !pcm.is_empty() => Some(Samples::F32(pcm)),
            Body::Call {
                request: Request::See { picture },
                ..
            } => Some(Samples::Bytes(picture)),
            Body::Done(Response::Embeddings { vectors }) => Some(Samples::Rows(vectors)),
            Body::Done(Response::Image { pixels, .. }) | Body::Chunk(Chunk::Pictures { pixels, .. }) => {
                Some(Samples::Bytes(pixels))
            }
            Body::Call {
                request: Request::Generate { images, .. } | Request::GenerateImage { images, .. },
                ..
            } if !images.is_empty() => Some(Samples::Files(images)),
            _ => None,
        }
    }

    /// Puts decoded samples back where [`Body::samples`] took them from.
    fn put_samples(&mut self, kind: SampleKind, samples: Decoded, rows: Option<&[u64]>) -> Result<(), String> {
        let wrong = |what: &str| format!("{what} cannot take {kind:?} samples");
        match self {
            Body::Call {
                request: Request::Transcribe { pcm, .. } | Request::Push { pcm } | Request::Hear { pcm, .. },
                ..
            } => {
                *pcm = match samples {
                    Decoded::F32(samples) => Pcm::F32(samples),
                    Decoded::I16(samples) => Pcm::I16(samples),
                    Decoded::Bytes(_) => return Err(wrong("speech")),
                };
            }
            Body::Call {
                request: Request::Generate { images, .. } | Request::GenerateImage { images, .. },
                ..
            } => {
                let Decoded::Bytes(files) = samples else {
                    return Err(wrong("a request's images"));
                };
                let sizes = rows.ok_or("images without their lengths")?;
                image::check(sizes.iter().map(|n| usize::try_from(*n).unwrap_or(usize::MAX)))?;
                *images = split_rows(files, sizes)?;
            }
            Body::Call {
                request: Request::See { picture },
                ..
            } => {
                let Decoded::Bytes(file) = samples else {
                    return Err(wrong("a picture"));
                };
                image::check([file.len()])?;
                *picture = file;
            }
            Body::Chunk(Chunk::Frame { pcm, .. }) | Body::Done(Response::Heard { pcm, .. }) => match samples {
                Decoded::F32(samples) => *pcm = samples,
                Decoded::I16(_) | Decoded::Bytes(_) => return Err(wrong("a speech frame")),
            },
            Body::Done(Response::Embeddings { vectors }) => {
                let Decoded::F32(samples) = samples else {
                    return Err(wrong("embeddings"));
                };
                let rows = rows.ok_or("embeddings without their lengths")?;
                *vectors = split_rows(samples, rows)?;
            }
            Body::Done(Response::Image { pixels, .. }) | Body::Chunk(Chunk::Pictures { pixels, .. }) => match samples {
                Decoded::Bytes(bytes) => *pixels = bytes,
                Decoded::F32(_) | Decoded::I16(_) => return Err(wrong("an image")),
            },
            _ => return Err("a body with no samples has a payload".to_string()),
        }
        Ok(())
    }
}

enum Decoded {
    F32(Vec<f32>),
    I16(Vec<i16>),
    Bytes(Vec<u8>),
}

fn split_rows<T: Copy>(samples: Vec<T>, rows: &[u64]) -> Result<Vec<Vec<T>>, String> {
    let total = rows.iter().try_fold(0u64, |sum, n| sum.checked_add(*n));
    if total != Some(samples.len() as u64) {
        return Err(format!("the lengths do not add up to the {} samples", samples.len()));
    }
    let mut rest = samples.as_slice();
    let mut vectors = Vec::with_capacity(rows.len());
    for n in rows {
        // each length is within the total checked above
        let n = usize::try_from(*n).map_err(|e| e.to_string())?;
        let (row, tail) = rest.split_at(n);
        vectors.push(row.to_vec());
        rest = tail;
    }
    Ok(vectors)
}

fn encode_samples(samples: &Samples<'_>) -> (SampleKind, u64, Option<Vec<u64>>, Vec<u8>) {
    match samples {
        Samples::F32(samples) => (SampleKind::F32, samples.len() as u64, None, f32_bytes(samples.iter())),
        Samples::I16(samples) => {
            let mut bytes = Vec::with_capacity(samples.len() * 2);
            for sample in *samples {
                bytes.extend_from_slice(&sample.to_le_bytes());
            }
            (SampleKind::I16, samples.len() as u64, None, bytes)
        }
        Samples::Rows(vectors) => {
            let rows: Vec<u64> = vectors.iter().map(|v| v.len() as u64).collect();
            let len = rows.iter().sum();
            (SampleKind::F32, len, Some(rows), f32_bytes(vectors.iter().flatten()))
        }
        Samples::Files(files) => {
            let sizes: Vec<u64> = files.iter().map(|f| f.len() as u64).collect();
            (SampleKind::Bytes, sizes.iter().sum(), Some(sizes), files.concat())
        }
        Samples::Bytes(bytes) => (SampleKind::Bytes, bytes.len() as u64, None, bytes.to_vec()),
    }
}

fn f32_bytes<'a>(samples: impl Iterator<Item = &'a f32>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(samples.size_hint().0 * 4);
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}

fn decode_samples(kind: SampleKind, bytes: &[u8]) -> Decoded {
    match kind {
        SampleKind::F32 => Decoded::F32(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect(),
        ),
        SampleKind::I16 => Decoded::I16(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b))
                .collect(),
        ),
        SampleKind::Bytes => Decoded::Bytes(bytes.to_vec()),
    }
}

// ---- Headers ----

#[derive(Serialize)]
struct HeaderOut<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    call: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<u64>,
    body: &'a Body,
    #[serde(skip_serializing_if = "Option::is_none")]
    blob: Option<Blob>,
}

#[derive(Deserialize)]
struct HeaderIn {
    #[serde(default)]
    call: Option<u64>,
    #[serde(default)]
    session: Option<u64>,
    body: Body,
    #[serde(default)]
    blob: Option<Blob>,
}

/// The ids of a header whose body does not read, to answer its error to.
#[derive(Deserialize)]
struct Ids {
    #[serde(default)]
    call: Option<u64>,
}

impl Envelope {
    pub fn new(body: Body) -> Envelope {
        Envelope {
            call: None,
            session: None,
            body,
        }
    }

    /// A message of call `call`.
    pub fn of_call(call: u64, body: Body) -> Envelope {
        Envelope {
            call: Some(call),
            session: None,
            body,
        }
    }

    /// A message of call `call` on `session`.
    pub fn on_session(call: Option<u64>, session: u64, body: Body) -> Envelope {
        Envelope {
            call,
            session: Some(session),
            body,
        }
    }

    /// This message as a frame: its header, and its samples as the payload. Samples past [`MAX_PAYLOAD`] are written
    /// to a new file in `spill` (a directory under the runtime the other side reads) and named in the header; without
    /// `spill` they are refused. A caller that writes the frame itself and does not get it written removes the file
    /// with [`discard`] ([`write_message`] does).
    pub fn to_frame(&self, spill: Option<&Path>) -> Result<Frame, ProtoError> {
        self.to_frame_within(spill, MAX_PAYLOAD).map(|(frame, _)| frame)
    }

    /// [`Envelope::to_frame`] with samples spilled past `limit` bytes (the tests' smaller limit), and the file spilled
    /// to.
    fn to_frame_within(&self, spill: Option<&Path>, limit: usize) -> Result<(Frame, Option<PathBuf>), ProtoError> {
        let refused = |message: String| ProtoError::Message {
            call: self.call,
            message,
        };
        let (blob, payload) = match self.body.samples() {
            None => (None, Vec::new()),
            Some(samples) => {
                if let Samples::Files(files) = &samples {
                    image::check(files.iter().map(Vec::len)).map_err(refused)?;
                }
                let (kind, len, rows, bytes) = encode_samples(&samples);
                if bytes.len() <= limit {
                    let blob = Blob {
                        kind,
                        len,
                        rows,
                        file: None,
                    };
                    (Some(blob), bytes)
                } else {
                    let Some(dir) = spill else {
                        return Err(ProtoError::TooLarge {
                            part: "payload",
                            len: bytes.len() as u64,
                            max: limit as u64,
                        });
                    };
                    if bytes.len() as u64 > MAX_FILE_PAYLOAD {
                        return Err(refused(format!(
                            "{} bytes of samples are over the {MAX_FILE_PAYLOAD} of one message; send them in parts",
                            bytes.len()
                        )));
                    }
                    let path = spill_into(&bytes, std::iter::repeat_with(|| spill_path(dir)).take(SPILL_TRIES))?;
                    let blob = Blob {
                        kind,
                        len,
                        rows,
                        file: Some(path),
                    };
                    (Some(blob), Vec::new())
                }
            }
        };
        let file = blob.as_ref().and_then(|blob| blob.file.clone());
        let header = HeaderOut {
            call: self.call,
            session: self.session,
            body: &self.body,
            blob,
        };
        let header = match serde_json::to_vec(&header) {
            Ok(header) => header,
            Err(e) => {
                remove_unsent(file.as_deref());
                return Err(refused(e.to_string()));
            }
        };
        Ok((Frame { header, payload }, file))
    }

    /// The message of `frame`. Samples in a file are read from `files`, the directory the other side spills to (a
    /// file outside it is refused and left alone), and the file removed, whether the message reads or is refused;
    /// without `files` they are refused. A hello whose versions do not meet this side's is a [`ProtoError::Version`]
    /// however the rest of it reads.
    pub fn from_frame(frame: &Frame, files: Option<&Path>) -> Result<Envelope, ProtoError> {
        let header: HeaderIn = match serde_json::from_slice(&frame.header) {
            Ok(header) => header,
            Err(e) => {
                if let Some(files) = files {
                    discard(frame, files);
                }
                if let Some(theirs) = hello_range(&frame.header) {
                    agree_range(theirs)?;
                }
                return Err(ProtoError::Message {
                    call: serde_json::from_slice::<Ids>(&frame.header)
                        .ok()
                        .and_then(|ids| ids.call),
                    message: e.to_string(),
                });
            }
        };
        let call = header.call;
        let refused = |message: String| ProtoError::Message { call, message };
        let mut body = header.body;
        let carries = body.samples().is_some();
        match header.blob {
            None if frame.payload.is_empty() && !carries => {}
            None if carries => return Err(refused("a body with samples has no blob".to_string())),
            None => return Err(refused("a payload with no blob".to_string())),
            Some(blob) => {
                // a file in the directory was written for this message alone: removed when this drops, read or not
                let spilled = blob
                    .file
                    .as_deref()
                    .map(|path| Spilled::take(path, files))
                    .transpose()?;
                let expected = blob
                    .len
                    .checked_mul(blob.kind.size())
                    .ok_or_else(|| refused("a blob too large".into()))?;
                let bytes = match &spilled {
                    None => {
                        if frame.payload.len() as u64 != expected {
                            return Err(refused(format!(
                                "a payload of {} bytes for {} {:?} samples",
                                frame.payload.len(),
                                blob.len,
                                blob.kind
                            )));
                        }
                        decode_samples(blob.kind, &frame.payload)
                    }
                    Some(spilled) => {
                        if !frame.payload.is_empty() {
                            return Err(refused("samples in a file and a payload too".to_string()));
                        }
                        decode_samples(blob.kind, &spilled.read(expected)?)
                    }
                };
                body.put_samples(blob.kind, bytes, blob.rows.as_deref())
                    .map_err(refused)?;
            }
        }
        Ok(Envelope {
            call,
            session: header.session,
            body,
        })
    }
}

/// How many names a spill tries before it gives up (each taken by a file already there).
const SPILL_TRIES: usize = 16;

/// A new file in `dir` for samples past the payload's limit.
fn spill_path(dir: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("ml-samples-{}-{n}.bin", std::process::id()))
}

/// `bytes` in a new file at the first of `names` not taken: never through a link or over a file already there (a
/// stale one, or one planted). A file not written whole is removed.
fn spill_into(bytes: &[u8], names: impl Iterator<Item = PathBuf>) -> Result<PathBuf, ProtoError> {
    let fail = |path: &Path, message: String| ProtoError::File {
        path: path.to_path_buf(),
        message,
    };
    let mut taken = None;
    for path in names {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes) {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err(fail(&path, e.to_string()));
                }
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => taken = Some(path),
            Err(e) => return Err(fail(&path, e.to_string())),
        }
    }
    let path = taken.unwrap_or_default();
    Err(fail(
        &path,
        format!("no new file to spill to after {SPILL_TRIES} names taken"),
    ))
}

/// Removes a file this side spilled for a frame it did not get written; one that will not go is left to the
/// runtime's tmp cleanup.
fn remove_unsent(file: Option<&Path>) {
    if let Some(file) = file {
        let _ = std::fs::remove_file(file);
    }
}

/// Removes the file a frame's header names, when it is in `dir`: a sender's frame it did not get written, or a
/// receiver's it refused.
pub fn discard(frame: &Frame, dir: &Path) {
    #[derive(Deserialize)]
    struct BlobFile {
        blob: Option<FileOnly>,
    }
    #[derive(Deserialize)]
    struct FileOnly {
        file: Option<PathBuf>,
    }
    let Ok(BlobFile {
        blob: Some(FileOnly { file: Some(path) }),
    }) = serde_json::from_slice(&frame.header)
    else {
        return;
    };
    // the guard removes it as it drops
    let _ = Spilled::take(&path, Some(dir));
}

/// A spilled file in the directory it crosses through, removed when this drops: it was written for one message,
/// which takes it whether it reads or is refused.
struct Spilled {
    /// Its real path, within the directory.
    real: PathBuf,
    path: PathBuf,
}

impl Spilled {
    /// The file at `path`, held to `files`: one outside it (or with no directory to read from) is refused and left
    /// alone.
    fn take(path: &Path, files: Option<&Path>) -> Result<Spilled, ProtoError> {
        let fail = |message: String| ProtoError::File {
            path: path.to_path_buf(),
            message,
        };
        let Some(files) = files else {
            return Err(fail(
                "samples in a file, and no directory to read them from".to_string(),
            ));
        };
        let root = files
            .canonicalize()
            .map_err(|e| fail(format!("{}: {e}", files.display())))?;
        let real = path.canonicalize().map_err(|e| fail(e.to_string()))?;
        if !real.starts_with(&root) || real == root {
            return Err(fail(format!("not in {}", root.display())));
        }
        Ok(Spilled {
            real,
            path: path.to_path_buf(),
        })
    }

    /// Its bytes, exactly `expected` of them.
    fn read(&self, expected: u64) -> Result<Vec<u8>, ProtoError> {
        let fail = |message: String| ProtoError::File {
            path: self.path.clone(),
            message,
        };
        if expected > MAX_FILE_PAYLOAD {
            return Err(fail(format!("{expected} bytes of samples are over {MAX_FILE_PAYLOAD}")));
        }
        let len = std::fs::metadata(&self.real).map_err(|e| fail(e.to_string()))?.len();
        if len != expected {
            return Err(fail(format!("{len} bytes, not the {expected} its header says")));
        }
        let mut bytes = Vec::new();
        std::fs::File::open(&self.real)
            // no further than it was measured to be, however much is written to it meanwhile
            .and_then(|file| file.take(expected.saturating_add(1)).read_to_end(&mut bytes))
            .map_err(|e| fail(e.to_string()))?;
        if bytes.len() as u64 != expected {
            return Err(fail(format!(
                "{} bytes, not the {expected} its header says",
                bytes.len()
            )));
        }
        Ok(bytes)
    }
}

impl Drop for Spilled {
    fn drop(&mut self) {
        // a removal that fails leaves it to the runtime's tmp cleanup
        let _ = std::fs::remove_file(&self.real);
    }
}

/// Writes `message` as a frame (its samples spilled to `spill` past the payload's limit); a file spilled for a frame
/// that is not written is removed.
pub fn write_message<W: Write>(out: &mut W, message: &Envelope, spill: Option<&Path>) -> Result<(), ProtoError> {
    write_message_within(out, message, spill, MAX_PAYLOAD)
}

fn write_message_within<W: Write>(
    out: &mut W,
    message: &Envelope,
    spill: Option<&Path>,
    limit: usize,
) -> Result<(), ProtoError> {
    let (frame, file) = message.to_frame_within(spill, limit)?;
    write_frame(out, &frame.header, &frame.payload).inspect_err(|_| remove_unsent(file.as_deref()))
}

/// The next message, or `None` when the stream ends between frames (samples in a file read from `files`).
pub fn read_message<R: Read>(input: &mut R, files: Option<&Path>) -> Result<Option<Envelope>, ProtoError> {
    match read_frame(input)? {
        Some(frame) => Envelope::from_frame(&frame, files).map(Some),
        None => Ok(None),
    }
}

#[cfg(test)]
#[path = "message_tests.rs"]
mod tests;
