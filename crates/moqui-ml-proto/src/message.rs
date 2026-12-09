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

//! The messages (plans/ML-Helper.md §2.1): an [`Envelope`] of a [`Body`], a call id and a session id, as one frame.
//!
//! - **The handshake.** The helper's first message is its [`Hello`] (its protocol versions, version, engine, build,
//!   devices and host memory). The server answers [`Body::Welcome`] with the version both speak ([`agree`]), then
//!   [`Body::Configure`] with the engine's settings; or [`Body::Refused`] and ends the link, and the helper exits with
//!   [`crate::EXIT_VERSION`]. A helper takes only a welcome within its own versions ([`check_welcome`]).
//! - **Calls.** The server numbers each request it sends (`call`); the answer, the chunks streamed before it and a
//!   [`Body::Cancel`] of it carry that number. [`Body::Open`] answers [`Body::Opened`] with the new session's id
//!   (`session`), which each [`Body::Call`] on it and its [`Body::Close`] carry; a call answers its chunks, then
//!   [`Body::Done`] or [`Body::Failed`].
//! - **The helper's own.** [`Body::Status`] (asked or not), [`Body::Log`] records, [`Body::Error`] for a message it
//!   could not read or serve (with the call, when the header named one).
//! - **Samples.** A body's samples (a request's PCM, a speech frame, embeddings) are the frame's payload, described in
//!   the header (`blob`: f32 or i16, how many, the vectors' lengths). Samples past [`MAX_PAYLOAD`] cross as a file in
//!   a directory under the runtime that the sender writes and the receiver reads, held to that directory, and removes.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::frame::{read_frame, write_frame, Frame, MAX_PAYLOAD};
use crate::types::{
    Chunk, DeviceKind, EngineConfig, Fit, LoadedModel, Memory, Mode, ModelSpec, Need, OpenBounds, Pcm, Request,
    Response, SessionError, TensorEngine,
};
use crate::{ProtoError, PROTOCOL};

/// The most bytes of samples a file may hold (a whole transcription's input is about 115 MB).
pub const MAX_FILE_PAYLOAD: u64 = 4 * 1024 * 1024 * 1024;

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
    /// Server: the engine's settings, after the welcome and at each change.
    Configure(EngineConfig),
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

/// The helper's hello.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    /// The protocol versions it speaks, `(lowest, highest)`.
    pub protocol: (u32, u32),
    /// The helper binary's version.
    pub version: String,
    /// The tensor engine its sessions run on.
    pub engine: TensorEngine,
    /// What it was built with (`moqui_ml_meta::device::BuiltWith::names`).
    pub built_with: Vec<String>,
    /// The devices it can compute on, the CPU first.
    pub devices: Vec<DeviceInfo>,
    /// The host's memory.
    pub memory: Memory,
}

impl Hello {
    /// A hello of this side's [`PROTOCOL`].
    pub fn new(version: &str, engine: TensorEngine) -> Hello {
        Hello {
            protocol: PROTOCOL,
            version: version.to_string(),
            engine,
            built_with: Vec::new(),
            devices: Vec::new(),
            memory: Memory::default(),
        }
    }
}

/// A device a helper can compute on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub kind: DeviceKind,
    /// As the system names it (`NVIDIA GeForce RTX 4090`, `Apple M1 Pro`).
    pub name: String,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
}

/// What a helper holds and waits on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub loaded: Vec<LoadedModel>,
    /// The callers waiting in each mode's queue (the modes with any).
    pub queued: Vec<Queued>,
    pub memory: Memory,
    pub devices: Vec<DeviceInfo>,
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
    moqui_helper::proto::negotiate(PROTOCOL, hello.protocol).ok_or(ProtoError::Version {
        ours: PROTOCOL,
        theirs: hello.protocol,
    })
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
}

impl SampleKind {
    fn size(self) -> u64 {
        match self {
            SampleKind::F32 => 4,
            SampleKind::I16 => 2,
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
}

impl Body {
    /// The samples this body carries out of its JSON, when it is a kind that carries any.
    fn samples(&self) -> Option<Samples<'_>> {
        match self {
            Body::Call {
                request: Request::Transcribe { pcm, .. } | Request::Push { pcm },
                ..
            } => Some(match pcm {
                Pcm::F32(samples) => Samples::F32(samples),
                Pcm::I16(samples) => Samples::I16(samples),
            }),
            Body::Chunk(Chunk::Frame { pcm, .. }) => Some(Samples::F32(pcm)),
            Body::Done(Response::Embeddings { vectors }) => Some(Samples::Rows(vectors)),
            _ => None,
        }
    }

    /// Puts decoded samples back where [`Body::samples`] took them from.
    fn put_samples(&mut self, kind: SampleKind, samples: Decoded, rows: Option<&[u64]>) -> Result<(), String> {
        let wrong = |what: &str| format!("{what} cannot take {kind:?} samples");
        match self {
            Body::Call {
                request: Request::Transcribe { pcm, .. } | Request::Push { pcm },
                ..
            } => {
                *pcm = match samples {
                    Decoded::F32(samples) => Pcm::F32(samples),
                    Decoded::I16(samples) => Pcm::I16(samples),
                };
            }
            Body::Chunk(Chunk::Frame { pcm, .. }) => match samples {
                Decoded::F32(samples) => *pcm = samples,
                Decoded::I16(_) => return Err(wrong("a speech frame")),
            },
            Body::Done(Response::Embeddings { vectors }) => {
                let Decoded::F32(samples) = samples else {
                    return Err(wrong("embeddings"));
                };
                let rows = rows.ok_or("embeddings without their lengths")?;
                *vectors = split_rows(samples, rows)?;
            }
            _ => return Err("a body with no samples has a payload".to_string()),
        }
        Ok(())
    }
}

enum Decoded {
    F32(Vec<f32>),
    I16(Vec<i16>),
}

fn split_rows(samples: Vec<f32>, rows: &[u64]) -> Result<Vec<Vec<f32>>, String> {
    let total = rows.iter().try_fold(0u64, |sum, n| sum.checked_add(*n));
    if total != Some(samples.len() as u64) {
        return Err(format!(
            "the vectors' lengths do not add up to the {} samples",
            samples.len()
        ));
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
    /// to a file in `spill` (a directory under the runtime the other side reads) and named in the header; without
    /// `spill` they are refused.
    pub fn to_frame(&self, spill: Option<&Path>) -> Result<Frame, ProtoError> {
        self.to_frame_within(spill, MAX_PAYLOAD)
    }

    /// [`Envelope::to_frame`] with samples spilled past `limit` bytes (the tests' smaller limit).
    fn to_frame_within(&self, spill: Option<&Path>, limit: usize) -> Result<Frame, ProtoError> {
        let refused = |message: String| ProtoError::Message {
            call: self.call,
            message,
        };
        let (blob, payload) = match self.body.samples() {
            None => (None, Vec::new()),
            Some(samples) => {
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
                            "{} bytes of samples are over {MAX_FILE_PAYLOAD}",
                            bytes.len()
                        )));
                    }
                    let path = spill_path(dir);
                    std::fs::write(&path, &bytes).map_err(|e| ProtoError::File {
                        path: path.clone(),
                        message: e.to_string(),
                    })?;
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
        let header = HeaderOut {
            call: self.call,
            session: self.session,
            body: &self.body,
            blob,
        };
        let header = serde_json::to_vec(&header).map_err(|e| refused(e.to_string()))?;
        Ok(Frame { header, payload })
    }

    /// The message of `frame`. Samples in a file are read from `files`, the directory the other side spills to (a
    /// file outside it is refused), and the file removed; without `files` they are refused.
    pub fn from_frame(frame: &Frame, files: Option<&Path>) -> Result<Envelope, ProtoError> {
        let header: HeaderIn = serde_json::from_slice(&frame.header).map_err(|e| ProtoError::Message {
            call: serde_json::from_slice::<Ids>(&frame.header)
                .ok()
                .and_then(|ids| ids.call),
            message: e.to_string(),
        })?;
        let call = header.call;
        let refused = |message: String| ProtoError::Message { call, message };
        let mut body = header.body;
        let carries = body.samples().is_some();
        match header.blob {
            None if frame.payload.is_empty() && !carries => {}
            None if carries => return Err(refused("a body with samples has no blob".to_string())),
            None => return Err(refused("a payload with no blob".to_string())),
            Some(blob) => {
                let expected = blob
                    .len
                    .checked_mul(blob.kind.size())
                    .ok_or_else(|| refused("a blob too large".into()))?;
                let bytes = match &blob.file {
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
                    Some(path) => {
                        if !frame.payload.is_empty() {
                            return Err(refused("samples in a file and a payload too".to_string()));
                        }
                        let bytes = read_spilled(path, files, expected)?;
                        decode_samples(blob.kind, &bytes)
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

/// A new file in `dir` for samples past the payload's limit.
fn spill_path(dir: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("ml-samples-{}-{n}.bin", std::process::id()))
}

/// The bytes of a spilled file at `path`, held to `files`, of exactly `expected` bytes; the file is removed.
fn read_spilled(path: &Path, files: Option<&Path>, expected: u64) -> Result<Vec<u8>, ProtoError> {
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
    if expected > MAX_FILE_PAYLOAD {
        return Err(fail(format!("{expected} bytes of samples are over {MAX_FILE_PAYLOAD}")));
    }
    let len = std::fs::metadata(&real).map_err(|e| fail(e.to_string()))?.len();
    if len != expected {
        return Err(fail(format!("{len} bytes, not the {expected} its header says")));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&real)
        .and_then(|mut file| file.read_to_end(&mut bytes))
        .map_err(|e| fail(e.to_string()))?;
    // it was written for this one message: a removal that fails leaves it to the runtime's tmp cleanup
    let _ = std::fs::remove_file(&real);
    if bytes.len() as u64 != expected {
        return Err(fail(format!(
            "{} bytes, not the {expected} its header says",
            bytes.len()
        )));
    }
    Ok(bytes)
}

/// Writes `message` as a frame (its samples spilled to `spill` past the payload's limit).
pub fn write_message<W: Write>(out: &mut W, message: &Envelope, spill: Option<&Path>) -> Result<(), ProtoError> {
    let frame = message.to_frame(spill)?;
    write_frame(out, &frame.header, &frame.payload)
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
