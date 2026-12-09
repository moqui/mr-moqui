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

//! The engine's types as they cross (plans/ML-Helper.md §2.1): mirrors of `moqui_ml::session`'s requests, responses,
//! chunks and errors and of its engine's settings, model spec and open bounds, field for field, which `moqui_ml::wire`
//! converts to and from. Samples (PCM in, speech frames and embeddings out) are left out of the JSON (`serde(skip)`)
//! and cross as the frame's payload (`message::Envelope::to_frame`).
//!
//! Enums are serde's externally tagged form (`{"embed": {...}}`), which reads without buffering: serde's internally
//! tagged and untagged forms buffer numbers in a way serde_json's `arbitrary_precision` (on in mr-moqui's workspace)
//! does not read back. An `Option` of a JSON value crosses `null` as `None`.
//!
//! Numbers cross finite ([`finite`]): serde_json writes a NaN or an infinity as `null`, which does not read back as an
//! `f64`, so a NaN timing, score or rate crosses as 0 and an infinity as the largest finite number of its sign.
//!
//! What a helper reports of itself (its engine and its devices, in its hello and status) is open
//! ([`EngineName`], [`DeviceName`]): a name this side does not know, a newer helper's backend, is kept as it came, so the
//! hello still reads and the server passes over what it does not know.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

pub use moqui_ml_meta::catalog::{FileLoad, Mode};
pub use moqui_ml_meta::device::DeviceKind;
pub use moqui_ml_meta::hardware::Memory;
pub use moqui_ml_meta::store::need::Need;

// ---- A session's messages (moqui_ml::session) ----

/// PCM samples into a model: 16 kHz mono for speech to text and voice activity. Crosses as the payload.
#[derive(Debug, Clone, PartialEq)]
pub enum Pcm {
    /// Samples in [-1, 1], as little-endian f32.
    F32(Vec<f32>),
    /// 16-bit samples, as little-endian i16.
    I16(Vec<i16>),
}

impl Default for Pcm {
    fn default() -> Self {
        Pcm::F32(Vec::new())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EmbedKind {
    Query,
    Document,
}

/// A request to a session, by mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    Embed {
        texts: Vec<String>,
        kind: EmbedKind,
    },
    Classify {
        text: String,
        labels: Vec<String>,
        schema: Option<Value>,
    },
    Labels,
    Transcribe {
        #[serde(skip)]
        pcm: Pcm,
        language: Option<String>,
        timestamps: bool,
    },
    OpenStream {
        options: Value,
    },
    Push {
        #[serde(skip)]
        pcm: Pcm,
    },
    Finish,
    Voices,
    Speak {
        text: String,
        voice: Option<String>,
        #[serde(serialize_with = "finite::option")]
        rate: Option<f64>,
    },
    Info,
    Generate {
        messages: Value,
        options: Value,
    },
}

/// A part of a response that streams.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Chunk {
    /// About 80 ms of 24 kHz speech (the payload, f32) and the script's timings.
    Frame {
        #[serde(skip)]
        pcm: Vec<f32>,
        timings: Value,
    },
    Token {
        token: Value,
    },
}

/// What a request answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Response {
    /// The vectors cross as the payload (f32), their lengths in the header.
    Embeddings {
        #[serde(skip)]
        vectors: Vec<Vec<f32>>,
    },
    Classification(Classification),
    Labels(Vec<String>),
    Transcript(Transcript),
    StreamOpened,
    Speech(Vec<SpeechEvent>),
    Voices(Vec<Value>),
    Spoken {
        frames: usize,
        stopped: bool,
    },
    Info(Value),
    Generated {
        tokens: usize,
        stopped: bool,
        result: Value,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Classification {
    pub label: Value,
    #[serde(serialize_with = "finite::map")]
    pub scores: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub language: Option<String>,
    pub segments: Vec<Segment>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    #[serde(serialize_with = "finite::number")]
    pub start: f64,
    #[serde(serialize_with = "finite::number")]
    pub end: f64,
    pub text: String,
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Word {
    #[serde(serialize_with = "finite::number")]
    pub start: f64,
    #[serde(serialize_with = "finite::number")]
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SpeechEvent {
    pub speech: bool,
    #[serde(serialize_with = "finite::number")]
    pub start: f64,
    #[serde(serialize_with = "finite::number")]
    pub end: f64,
}

/// A session's error: it names the model and the mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionError {
    pub model: String,
    pub mode: Mode,
    pub kind: ErrorKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Config(String),
    Busy(String),
    Admission(Refusal),
    Load(String),
    Script(String),
    Interrupted(String),
    Panic(String),
    Contract(String),
    Closed(String),
}

/// Why a model was not admitted: the numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub need: Need,
    pub need_now: u64,
    pub available: Option<u64>,
    pub limit: Option<u64>,
    pub held: u64,
}

// ---- The engine (moqui_ml::session::Engine) ----

/// `ml@engine`: the tensor engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TensorEngine {
    #[default]
    Candle,
    Burn,
}

moqui_helper::open_enum! {
    /// A tensor engine as a helper names it in its hello: one this side does not know is kept as `Other`.
    EngineName {
        Candle = "candle",
        Burn = "burn",
    }
}

impl EngineName {
    /// The engine, when it is one this side runs.
    pub fn known(&self) -> Option<TensorEngine> {
        match self {
            EngineName::Candle => Some(TensorEngine::Candle),
            EngineName::Burn => Some(TensorEngine::Burn),
            EngineName::Other(_) => None,
        }
    }
}

impl From<TensorEngine> for EngineName {
    fn from(engine: TensorEngine) -> Self {
        match engine {
            TensorEngine::Candle => EngineName::Candle,
            TensorEngine::Burn => EngineName::Burn,
        }
    }
}

/// A device's kind as a helper reports it (its hello and status), written and read as its name (`cuda:0`): one this
/// side does not know (`rocm:0`) is kept as `Other`, so the message still reads and the server passes over the
/// device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceName {
    Known(DeviceKind),
    /// A name [`DeviceKind::parse`] does not read.
    Other(String),
}

impl DeviceName {
    pub fn parse(text: &str) -> DeviceName {
        DeviceKind::parse(text).map_or_else(|_| DeviceName::Other(text.to_string()), DeviceName::Known)
    }

    /// The device, when it is one this side knows.
    pub fn known(&self) -> Option<DeviceKind> {
        match self {
            DeviceName::Known(kind) => Some(*kind),
            DeviceName::Other(_) => None,
        }
    }

    pub fn name(&self) -> String {
        match self {
            DeviceName::Known(kind) => kind.name(),
            DeviceName::Other(text) => text.clone(),
        }
    }
}

impl From<DeviceKind> for DeviceName {
    fn from(kind: DeviceKind) -> Self {
        DeviceName::Known(kind)
    }
}

impl Serialize for DeviceName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.name())
    }
}

impl<'de> Deserialize<'de> for DeviceName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(|text| DeviceName::parse(&text))
    }
}

/// `ml@download`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadPolicy {
    #[default]
    Ask,
    Auto,
    Never,
}

/// `ml@isolation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Isolation {
    #[default]
    InProcess,
    Worker,
}

/// The engine's settings (`moqui_ml::session::EngineConfig`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineConfig {
    pub enabled: bool,
    pub models_location: PathBuf,
    pub model_roots: Vec<PathBuf>,
    pub download: DownloadPolicy,
    pub threads: usize,
    pub max_concurrent: usize,
    pub max_memory_mb: u64,
    pub idle_unload_minutes: u64,
    pub engine: TensorEngine,
    pub device: DeviceKind,
    pub isolation: Isolation,
    pub queue_depth: usize,
    pub caller_queue_share: usize,
    pub caller_session_share: usize,
    pub queue_timeout: Duration,
    pub call_timeout: Duration,
    pub load_timeout: Duration,
    pub stop_grace: Duration,
    pub heap_floor_mb: u64,
}

/// A model as the engine runs it (`moqui_ml::session::ModelSpec`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelSpec {
    pub id: String,
    pub mode: Mode,
    pub script: PathBuf,
    pub script_sha256: Option<String>,
    pub settings: Value,
    pub dir: PathBuf,
    pub files: Vec<String>,
    pub file_sha256: Vec<(String, String)>,
    pub file_loads: Vec<(String, FileLoad)>,
    pub need: Need,
    pub dtype: Option<String>,
    pub device: Option<DeviceKind>,
    pub lib_roots: Vec<PathBuf>,
}

/// The bounds of an open (`moqui_ml::session::OpenBounds`). Its `give_up` is a `Cancel` of the open's call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenBounds {
    pub wait: Option<Duration>,
    pub affinity: Option<String>,
}

/// How a model would fit now (System's mark).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fit {
    Fits,
    Tight,
    TooLarge,
}

/// A model with sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadedModel {
    pub id: String,
    pub mode: Mode,
    pub busy: usize,
    pub idle: usize,
    pub bytes: u64,
}

/// Numbers as they cross: finite, as JSON holds them (serde_json writes a NaN or an infinity as `null`, which does not
/// read back as an `f64`). A NaN crosses as 0 and an infinity as the largest finite number of its sign.
pub mod finite {
    use std::collections::BTreeMap;

    use serde::Serializer;

    /// `number` as it crosses.
    pub fn of(number: f64) -> f64 {
        if number.is_nan() {
            0.0
        } else {
            number.clamp(f64::MIN, f64::MAX)
        }
    }

    pub fn number<S: Serializer>(number: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(of(*number))
    }

    pub fn option<S: Serializer>(number: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
        match number {
            Some(number) => serializer.serialize_some(&of(*number)),
            None => serializer.serialize_none(),
        }
    }

    pub fn map<S: Serializer>(numbers: &BTreeMap<String, f64>, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(numbers.iter().map(|(key, number)| (key, of(*number))))
    }
}
