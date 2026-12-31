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

//! Sessions and the engine around them (plans/archive/Machine-Learning.md §2.1.3, §2.1.4; D14): a model in use by one
//! caller, on a thread and a script runtime of its own, behind an interface shaped as messages. Reference:
//! docs/ai/Built-In-Models.md.
//!
//! - **A session** ([`Session`]) is opened by the [`Engine`] for a [`ModelSpec`] and a caller. Its thread makes a
//!   quickjs-oxide runtime with a heap cap and an interrupt (the call's deadline, or a stop that was not heeded),
//!   installs `ec` ([`crate::js::install`]: `ec.ml` and `ec.logger` only), evaluates the model script to its value, an
//!   object of functions, and calls its `load(weights, conf)` once. The runtime, the model `load` gave and a stream's
//!   state live as long as the session.
//! - **The messages** (D14): open (model, mode, options), a request ([`Request`], text or PCM in), chunks back
//!   ([`Chunk`]: speech frames, tokens) and the response ([`Response`]) on the request's own channel ([`Pending`]),
//!   and stop. Nothing in them needs the server, so `ml@isolation` `worker` can later carry them to a child process.
//! - **The contracts** (§2.1.3) are typed at this boundary: texts cross as a JavaScript array, PCM as a
//!   `Float32Array` (or an `Int16Array` when given as 16-bit samples), embeddings and frames come back as
//!   `Float32Array`s copied into `Vec<f32>`; the rest crosses as JSON-shaped values.
//! - **A failure stays in its session.** Every call runs under `catch_unwind` and the call's deadline. An exception or
//!   an interrupt answers that request with an error naming the model and mode, and the session goes on. A panic in an
//!   `ec.ml` binding is rethrown to the script as a catchable error, so it is a script error too; a panic elsewhere in
//!   native code (this module's own, the conversions) poisons the runtime, so that session ends, and no other is
//!   touched.
//! - **The engine** ([`Engine`], [`EngineConfig`]): `ml@max-concurrent` session threads, a bounded queue per mode with a
//!   fair share per caller, `ml@threads` compute threads (rayon's global pool, sized once, at a low priority: see
//!   [`pool`]), admission against free memory and `ml@max-memory-mb` before a load, load at first use, sessions of a
//!   model kept warm for reuse and unloaded after `ml@idle-unload-minutes`.

pub(crate) mod convert;
mod engine;
pub mod pool;
mod reply;
mod worker;

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

pub use crate::catalog::Mode;
pub use engine::{
    DeviceMemory, DownloadPolicy, Engine, EngineConfig, EngineHooks, Fit, FitReport, Isolation, LoadedModel, ModelSpec,
    OnGpu, OpenBounds, Pending, Refusal, Session,
};
pub use moqui_ml_proto::types::{Aside, GpuHeld};

/// PCM samples into a model: 16 kHz mono for speech to text and voice activity.
#[derive(Debug, Clone, PartialEq)]
pub enum Pcm {
    /// Samples in [-1, 1]; crosses as a `Float32Array`.
    F32(Vec<f32>),
    /// 16-bit samples; crosses as an `Int16Array`.
    I16(Vec<i16>),
}

/// Whether texts to embed are queries or documents (an embedder's prefixes differ).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EmbedKind {
    Query,
    Document,
}

impl EmbedKind {
    pub fn name(self) -> &'static str {
        match self {
            EmbedKind::Query => "query",
            EmbedKind::Document => "document",
        }
    }
}

/// A request to a session, by mode (§2.1.3's table). Options a request has no field for go in the session's open
/// options, which every call gets as defaults under its own.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// `embed`: `embed(model, texts, {kind})`.
    Embed { texts: Vec<String>, kind: EmbedKind },
    /// `classify`: `classify(model, text, {labels, schema})`.
    Classify {
        text: String,
        labels: Vec<String>,
        schema: Option<serde_json::Value>,
    },
    /// `classify`: `labels(model)`, for a model with fixed labels.
    Labels,
    /// `stt`: `transcribe(model, pcm16k, {language, timestamps})`.
    Transcribe {
        pcm: Pcm,
        language: Option<String>,
        timestamps: bool,
    },
    /// `stt`, `vad` and `live`: `open(model, opts)`, a stream the session keeps until it is finished or the session ends.
    /// A `live` one's options are its `instructions` and `tools`.
    OpenStream { options: serde_json::Value },
    /// `stt` and `vad`: the stream's `push(pcm)`, about 100 ms at a time.
    Push { pcm: Pcm },
    /// `live`: the stream's `hear(pcm, notes)`: more of what is heard, and what happened since, `{tell, text}` (a message:
    /// `user` for typed text, `tool` for what a tool gave) or `{heard}` (the reply whose speech was played to its end).
    Hear { pcm: Pcm, notes: serde_json::Value },
    /// `live`: the stream's `see(picture)`: what it sees from now on, a picture's file as a `Uint8Array`.
    See { picture: Vec<u8> },
    /// `stt` and `live`: the stream's `finish()`.
    Finish,
    /// `tts`: `voices(model)`.
    Voices,
    /// `tts`: `speak(model, text, {voice, rate}, onFrame)`; each frame comes back as a [`Chunk::Frame`].
    Speak {
        text: String,
        voice: Option<String>,
        rate: Option<f64>,
    },
    /// `chat`: `info(model)`.
    Info,
    /// `chat`: `generate(model, messages, options, onToken)`; each token comes back as a [`Chunk::Token`].
    /// A message's content may be a list of parts, an image's naming one of `images` by its place
    /// ([`moqui_ml_proto::image`]); the script finds their files in `options.images`, each a `Uint8Array`.
    Generate {
        messages: serde_json::Value,
        options: serde_json::Value,
        images: Vec<Vec<u8>>,
    },
    /// `image`: `generate_image(model, prompt, {width, height, steps, seed}, onStep)`; each step comes back as a
    /// [`Chunk::Step`]. The files of the images to edit are the script's `options.images`, as a chat's.
    GenerateImage {
        prompt: String,
        options: serde_json::Value,
        images: Vec<Vec<u8>>,
    },
    /// `video`: `generate_video(model, prompt, {width, height, frames, seed}, onPart)`; each part comes back as a
    /// [`Chunk::Step`] or [`Chunk::Pictures`].
    GenerateVideo { prompt: String, options: serde_json::Value },
}

impl Request {
    /// The modes the request belongs to.
    pub fn modes(&self) -> &'static [Mode] {
        match self {
            Request::Embed { .. } => &[Mode::Embed],
            Request::Classify { .. } | Request::Labels => &[Mode::Classify],
            Request::Transcribe { .. } => &[Mode::Stt],
            Request::Finish => &[Mode::Stt, Mode::Live],
            Request::OpenStream { .. } => &[Mode::Stt, Mode::Vad, Mode::Live],
            Request::Push { .. } => &[Mode::Stt, Mode::Vad],
            Request::Hear { .. } | Request::See { .. } => &[Mode::Live],
            Request::Voices | Request::Speak { .. } => &[Mode::Tts],
            Request::Info | Request::Generate { .. } => &[Mode::Chat],
            Request::GenerateImage { .. } => &[Mode::Image],
            Request::GenerateVideo { .. } => &[Mode::Video],
        }
    }

    /// Whether a model of `mode` with these `settings` takes it: a chat model whose settings say `live` holds conversations
    /// too, on the contexts it has for its chats.
    pub fn is_for(&self, mode: Mode, settings: &serde_json::Value) -> bool {
        let modes = self.modes();
        modes.contains(&mode)
            || (mode == Mode::Chat && modes.contains(&Mode::Live) && moqui_ml_meta::catalog::live_beside(settings))
    }

    /// The contract function it calls (`push`, `hear`, `see` and `finish` on the stream).
    pub fn function(&self) -> &'static str {
        match self {
            Request::Embed { .. } => "embed",
            Request::Classify { .. } => "classify",
            Request::Labels => "labels",
            Request::Transcribe { .. } => "transcribe",
            Request::OpenStream { .. } => "open",
            Request::Push { .. } => "push",
            Request::Hear { .. } => "hear",
            Request::See { .. } => "see",
            Request::Finish => "finish",
            Request::Voices => "voices",
            Request::Speak { .. } => "speak",
            Request::Info => "info",
            Request::Generate { .. } => "generate",
            Request::GenerateImage { .. } => "generate_image",
            Request::GenerateVideo { .. } => "generate_video",
        }
    }
}

/// A part of a response that streams: a frame of speech, a token, a step of an image or a video, a video's frames.
#[derive(Debug, Clone, PartialEq)]
pub enum Chunk {
    /// `onFrame(pcm24k, timings)`: about 80 ms of 24 kHz speech, and the script's timings (words, visemes) as given.
    Frame { pcm: Vec<f32>, timings: serde_json::Value },
    /// `onToken(token)`: the text of a token, or whatever the script passed (a tool call, logprobs), as given.
    Token { token: serde_json::Value },
    /// `onStep({step, steps, stage})`: how far an image or a video is, as given.
    Step { step: serde_json::Value },
    /// `onPart({pixels, frames, width, height})`: the next frames of a video, their RGB bytes frame by frame.
    Pictures {
        pixels: Vec<u8>,
        frames: u32,
        width: u32,
        height: u32,
    },
}

/// What a request answers.
#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    Embeddings(Vec<Vec<f32>>),
    Classification(Classification),
    Labels(Vec<String>),
    /// A whole transcript (`transcribe`, `finish`) or a stream's partial (`push`).
    Transcript(Transcript),
    StreamOpened,
    /// A voice activity stream's `push`.
    Speech(Vec<SpeechEvent>),
    /// A live stream's `hear`, `see` and `finish`: `{events, slots, used}` as the script gives it, and its `pcm`, what a
    /// model with a voice of its own said: 24 kHz, the `samples` of its `speech` events one after the other.
    Heard {
        said: serde_json::Value,
        pcm: Vec<f32>,
    },
    Voices(Vec<serde_json::Value>),
    /// `speak` returned: how many frames it sent, and whether it was stopped (a callback answered `false`).
    Spoken {
        frames: usize,
        stopped: bool,
    },
    Info(serde_json::Value),
    /// `generate` returned its value (the whole text, a finish reason, usage, as the script gives it).
    Generated {
        tokens: usize,
        stopped: bool,
        result: serde_json::Value,
    },
    /// `generate_image` returned: the RGB bytes row by row (none where it was stopped), and the rest of what it gave (the
    /// seed, the steps, its times).
    Image {
        pixels: Vec<u8>,
        width: u32,
        height: u32,
        stopped: bool,
        result: serde_json::Value,
    },
    /// `generate_video` returned, its frames sent before.
    Video {
        stopped: bool,
        result: serde_json::Value,
    },
}

impl Response {
    /// Which answer it is, with none of what it holds: for an error or the log.
    pub fn kind(&self) -> &'static str {
        match self {
            Response::Embeddings(_) => "embeddings",
            Response::Classification(_) => "a classification",
            Response::Labels(_) => "labels",
            Response::Transcript(_) => "a transcript",
            Response::StreamOpened => "a stream",
            Response::Speech(_) => "speech events",
            Response::Heard { .. } => "what it heard",
            Response::Voices(_) => "voices",
            Response::Spoken { .. } => "speech",
            Response::Info(_) => "its info",
            Response::Generated { .. } => "a text",
            Response::Image { .. } => "an image",
            Response::Video { .. } => "a video",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Classification {
    /// One of the labels, or a value of the schema (a yes or no, a number in a range).
    pub label: serde_json::Value,
    /// A score for each label.
    pub scores: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub segments: Vec<Segment>,
    /// The whole text, when the script gives it apart from the segments.
    #[serde(default)]
    pub text: Option<String>,
}

impl Transcript {
    /// The text: the script's own, or the segments' joined.
    pub fn full_text(&self) -> String {
        match &self.text {
            Some(text) => text.clone(),
            None => {
                let parts: Vec<&str> = self.segments.iter().map(|s| s.text.trim()).collect();
                parts.join(" ")
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub end: f64,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Word {
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub end: f64,
    #[serde(default)]
    pub text: String,
}

/// A span a voice activity script found: speech or not, in seconds from the stream's start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SpeechEvent {
    #[serde(default)]
    pub speech: bool,
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub end: f64,
}

/// What came back on a request's channel.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Chunk(Chunk),
    Done(Result<Response, SessionError>),
}

/// A session's error: it names the model and the mode.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionError {
    pub model: String,
    pub mode: Mode,
    pub kind: ErrorKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ErrorKind {
    /// The engine is off, or a setting cannot be used.
    Config(String),
    /// The queue for the mode is full, the caller has its share queued, or the wait ran out.
    Busy(String),
    /// The model does not fit in memory.
    Admission(Refusal),
    /// The script would not evaluate or its `load` failed.
    Load(String),
    /// The script threw: its error and stack.
    Script(String),
    /// The call's deadline passed, or a stop was not heeded in time; the script was interrupted.
    Interrupted(String),
    /// Native code panicked; the session has ended.
    Panic(String),
    /// The request does not fit the contract: a request of another mode, a missing function, a result of the wrong
    /// shape.
    Contract(String),
    /// The session has ended (after a panic, or the engine shut down).
    Closed(String),
}

impl SessionError {
    pub(crate) fn new(model: &str, mode: Mode, kind: ErrorKind) -> SessionError {
        SessionError {
            model: model.to_string(),
            mode,
            kind,
        }
    }

    /// The line in which the model or its script refuses what it was asked, as
    /// [`moqui_ml_proto::types::SessionError::refusal_line`] of this error.
    #[must_use]
    pub fn refusal_line(&self) -> Option<&str> {
        let (ErrorKind::Script(said) | ErrorKind::Load(said) | ErrorKind::Contract(said)) = &self.kind else {
            return None;
        };
        moqui_ml_proto::types::refusal_in(said)
    }

    /// Why the script refuses the request, where that is what [`SessionError::refusal_line`] is.
    #[must_use]
    pub fn request_refusal(&self) -> Option<&str> {
        self.refusal_line()?
            .strip_prefix(moqui_ml_proto::types::REQUEST_REFUSED)
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "model '{}' ({}): ", self.model, self.mode)?;
        match &self.kind {
            ErrorKind::Config(m) => write!(f, "{m}"),
            ErrorKind::Busy(m) => write!(f, "busy: {m}"),
            ErrorKind::Admission(refusal) => write!(f, "{refusal}"),
            ErrorKind::Load(m) => write!(f, "load failed: {m}"),
            ErrorKind::Script(m) => write!(f, "{m}"),
            ErrorKind::Interrupted(m) => write!(f, "interrupted: {m}"),
            ErrorKind::Panic(m) => write!(f, "panicked, the session has ended: {m}"),
            ErrorKind::Contract(m) => write!(f, "{m}"),
            ErrorKind::Closed(m) => write!(f, "the session has ended: {m}"),
        }
    }
}

impl std::error::Error for SessionError {}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
