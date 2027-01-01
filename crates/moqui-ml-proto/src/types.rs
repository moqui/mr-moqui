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

//! The engine's types as they cross (plans/archive/ML-Helper.md §2.1): mirrors of `moqui_ml::session`'s requests,
//! responses, chunks and errors and of its engine's settings, model spec and open bounds, field for field, which
//! `moqui_ml::wire` converts to and from. Samples (PCM in, speech frames and embeddings out) are left out of the JSON
//! (`serde(skip)`) and cross as the frame's payload (`message::Envelope::to_frame`).
//!
//! Enums are serde's externally tagged form (`{"embed": {...}}`), which reads without buffering: serde's internally
//! tagged and untagged forms buffer numbers in a way serde_json's `arbitrary_precision` (on in mr-moqui's workspace)
//! does not read back. An `Option` of a JSON value crosses `null` as `None`.
//!
//! Numbers cross finite ([`finite`]): serde_json writes a NaN or an infinity as `null`, which does not read back as an
//! `f64`, so a NaN timing, score or rate crosses as 0 and an infinity as the largest finite number of its sign.
//!
//! What a helper reports of itself (its engine and its devices, in its hello and status) is open ([`EngineName`],
//! [`DeviceName`]): a name this side does not know, a newer helper's backend, is kept as it came, so the hello still
//! reads and the server passes over what it does not know.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

pub use moqui_ml_meta::catalog::{CatalogEntry, FileLoad, Mode};
pub use moqui_ml_meta::device::DeviceKind;
pub use moqui_ml_meta::hardware::Memory;
use moqui_ml_meta::store::checked::CheckedFile;
use moqui_ml_meta::store::need::{need_of_files_with, Quantized};
pub use moqui_ml_meta::store::need::{HeldOn, Need};
use moqui_ml_meta::store::{Store, StoreError};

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
    /// From [`crate::LIVE`] on: more of what a live conversation hears, and what happened since.
    Hear {
        #[serde(skip)]
        pcm: Pcm,
        notes: Value,
    },
    /// From [`crate::LIVE`] on: what a live conversation sees from now on, a picture's file (the payload).
    See {
        #[serde(skip)]
        picture: Vec<u8>,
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
    /// A message's content is text, or a list of parts of text and of images, each by its place in `images`
    /// ([`crate::image::part`]).
    Generate {
        messages: Value,
        options: Value,
        /// The images' files (the payload), from [`crate::IMAGES`] on.
        #[serde(skip)]
        images: Vec<Vec<u8>>,
    },
    /// From [`crate::MAKES_IMAGES`] on. `options` are the script's (`width`, `height`, `steps`, `seed`).
    GenerateImage {
        prompt: String,
        options: Value,
        /// The files of the images to edit (the payload); none makes a new image.
        #[serde(skip)]
        images: Vec<Vec<u8>>,
    },
    /// From [`crate::MAKES_IMAGES`] on. `options` are the script's (`width`, `height`, `frames`, `seed`).
    GenerateVideo {
        prompt: String,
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
    /// How far an image or a video is (`{step, steps, stage}`).
    Step {
        step: Value,
    },
    /// The next frames of a video, their RGB bytes frame by frame and row by row the payload.
    Pictures {
        frames: u32,
        width: u32,
        height: u32,
        #[serde(skip)]
        pixels: Vec<u8>,
    },
}

impl Chunk {
    /// The bytes of its samples or pixels.
    pub fn payload_bytes(&self) -> u64 {
        match self {
            Chunk::Frame { pcm, .. } => size_of_val(pcm.as_slice()) as u64,
            Chunk::Pictures { pixels, .. } => pixels.len() as u64,
            Chunk::Token { .. } | Chunk::Step { .. } => 0,
        }
    }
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
    /// From [`crate::LIVE`] on: a live conversation's events, as its script gives them, and what it said itself, 24 kHz
    /// speech (the payload).
    Heard {
        said: Value,
        #[serde(skip)]
        pcm: Vec<f32>,
    },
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
    /// An image, `width` by `height`, its RGB bytes row by row the payload: none where it was stopped. `result` is the
    /// rest of what the script gave (the seed, the steps, its times).
    Image {
        #[serde(skip)]
        pixels: Vec<u8>,
        width: u32,
        height: u32,
        stopped: bool,
        result: Value,
    },
    /// A video, whose frames went before it ([`Chunk::Pictures`]). `result` is what the script gave (its size, the seed, its
    /// times).
    Video {
        stopped: bool,
        result: Value,
    },
}

impl Response {
    /// Which answer it is, with none of what it holds: for an error or the log.
    pub fn kind(&self) -> &'static str {
        match self {
            Response::Embeddings { .. } => "embeddings",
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
    /// The GPU it would load on, whose memory `need` is of (plans/archive/ML-Helper.md H-6); absent on a CPU, and from
    /// a helper before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<Box<OnGpu>>,
}

/// The GPU a load would be on (`cuda:0`), and its free memory less what loads under way there will take
/// (`moqui_ml::session::OnGpu`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnGpu {
    pub device: String,
    pub available: Option<u64>,
}

// ---- The engine (moqui_ml::session::Engine) ----

moqui_helper::open_enum! {
    /// A tensor engine, as a helper names its own in its hello and the configure names the one asked for: candle, the
    /// only one there is (a second, Burn's, was removed: plans/archive/ML-Burn-Engine.md). One this side does not know
    /// is kept as `Other`.
    #[derive(Default)]
    EngineName {
        #[default]
        Candle = "candle",
    }
}

impl EngineName {
    /// Whether this side runs the engine.
    pub fn known(&self) -> bool {
        !matches!(self, EngineName::Other(_))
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

/// The default of `ml@call-timeout-seconds` and of a standalone helper's `call-timeout-seconds`.
pub const DEFAULT_CALL_TIMEOUT_SECONDS: u64 = 120;

/// The engine's settings (`moqui_ml::session::EngineConfig`); its defaults are the engine's (a moqui-ml wire test
/// holds them the same).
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
    /// The tensor engine, always candle: a helper before Burn's removal reads it, and finds no `per_device` (each
    /// session on one engine).
    #[serde(default)]
    pub engine: EngineName,
    pub device: DeviceKind,
    pub isolation: Isolation,
    pub queue_depth: usize,
    pub caller_queue_share: usize,
    pub caller_session_share: usize,
    pub queue_timeout: Duration,
    /// `ml@call-timeout-seconds`: how long a call that brings no deadline of its own may take.
    pub call_timeout: Duration,
    pub load_timeout: Duration,
    pub stop_grace: Duration,
    pub heap_floor_mb: u64,
    /// `ml@map-weights`: a GGUF's CPU tensors mapped from the file, not copied; on when a server before it sent none.
    #[serde(default = "map_weights_default")]
    pub map_weights: bool,
}

fn map_weights_default() -> bool {
    true
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            enabled: true,
            models_location: PathBuf::from("models"),
            model_roots: Vec::new(),
            download: DownloadPolicy::Ask,
            threads: 0,
            max_concurrent: 4,
            max_memory_mb: 0,
            idle_unload_minutes: 120,
            engine: EngineName::Candle,
            device: DeviceKind::Auto,
            isolation: Isolation::InProcess,
            queue_depth: 32,
            caller_queue_share: 4,
            caller_session_share: 0,
            queue_timeout: Duration::from_secs(60),
            call_timeout: Duration::from_secs(DEFAULT_CALL_TIMEOUT_SECONDS),
            load_timeout: Duration::from_secs(600),
            stop_grace: Duration::from_secs(2),
            heap_floor_mb: 256,
            map_weights: true,
        }
    }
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

/// Whether a model's `file` is its vision tower, by its name (`ml/qwen4.js` takes it by the same).
pub fn is_tower(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or(file);
    name.starts_with("mmproj") && name.ends_with(".gguf")
}

impl ModelSpec {
    /// Whether the model it opens sees images: its vision tower is among its files and its `vision` setting does not
    /// leave it out (`ml/qwen4.js`).
    pub fn sees(&self) -> bool {
        self.mode == Mode::Chat
            && self.settings.get("vision").and_then(Value::as_bool) != Some(false)
            && self.files.iter().any(|file| is_tower(file))
    }

    /// A catalog model in `store`, run by `script` (its `script` location resolved), its weights held `on`
    /// (`moqui_ml::session::ModelSpec::from_catalog`, which converts this one).
    pub fn from_catalog(
        entry: &CatalogEntry,
        store: &Store,
        script: PathBuf,
        on: HeldOn,
    ) -> Result<ModelSpec, StoreError> {
        // its vision tower with them where it was downloaded too
        let vision = entry.vision.iter().filter(|_| store.has_vision(entry));
        let files: Vec<_> = entry.files.iter().chain(vision).collect();
        // one that computes on the CPU alone is placed and counted there, whatever the engine's device
        let device = entry.cpu_only().then_some(DeviceKind::Cpu);
        let on = if device.is_some() { HeldOn::Cpu } else { on };
        Ok(ModelSpec {
            id: entry.id.clone(),
            mode: entry.mode,
            script,
            script_sha256: None,
            settings: entry.settings.clone(),
            dir: store.model_dir(&entry.id)?,
            files: files.iter().map(|f| f.path.clone()).collect(),
            file_sha256: files.iter().map(|f| (f.path.clone(), f.sha256.clone())).collect(),
            file_loads: entry
                .weight_files()
                .filter(|f| f.load != FileLoad::default())
                .map(|f| (f.path.clone(), f.load.clone()))
                .collect(),
            need: store.need(entry, on),
            dtype: entry.dtype.clone(),
            device,
            lib_roots: Vec::new(),
        })
    }

    /// What a session of catalog model `entry` in `store` runs, by `script` (its `script` location resolved) with the
    /// script libraries `lib_roots`, and `own`'s settings over the entry's when it has some: its settings merged over
    /// the entry's, its device and dtype, and the need measured again from the files where it names either. Its
    /// weights are held where `held_on` says for a device (`None`: the engine's own). The server
    /// builds a spec so from an `LlmLocalModel` row, the standalone helper from its settings file.
    ///
    /// # Errors
    ///
    /// The model's directory is outside the store, its device does not read, or its files' headers do not.
    pub fn from_catalog_own(
        entry: &CatalogEntry,
        store: &Store,
        script: PathBuf,
        lib_roots: Vec<PathBuf>,
        own: Option<&OwnSettings>,
        held_on: &dyn Fn(Option<DeviceKind>) -> HeldOn,
    ) -> Result<ModelSpec, String> {
        let mut spec =
            ModelSpec::from_catalog(entry, store, script, held_on(None)).map_err(|error| error.to_string())?;
        spec.lib_roots = lib_roots;
        let Some(own) = own else {
            return Ok(spec);
        };
        spec.settings = own.merged(&spec.settings);
        let device = own.device()?;
        if !entry.cpu_only() {
            spec.device = device;
        }
        if own.dtype.is_some() {
            spec.dtype.clone_from(&own.dtype);
        }
        if own.dtype.is_some() || own.device.is_some() {
            // measured as the store measures the entry's own (Store::need): each file as it loads, with the settings'
            // `quantize` where the device quantizes
            let weights = weight_files(store, entry, false);
            spec.need = need_of_files_with(
                &weights,
                spec.dtype.as_deref(),
                held_on(spec.device),
                quantizes(&spec.settings),
                spec.need.working_bytes,
            )
            .map_err(|error| error.to_string())?;
        }
        Ok(spec)
    }
}

/// A model's own settings over its catalog entry's: an `LlmLocalModel` row's on a server, a `[[model]]` of the
/// standalone helper's settings file (plans/archive/Candle-Vulkan.md §6, RH3).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnSettings {
    /// A JSON object merged over the entry's settings.
    pub settings: Option<Value>,
    /// The script's `max_tokens`.
    pub context_length: Option<u32>,
    /// A device name as `ml@device` and a row give it ([`DeviceKind::parse`]: `cuda:1`).
    pub device: Option<String>,
    pub dtype: Option<String>,
}

impl OwnSettings {
    /// `base` with these settings merged over it, then the context length as `max_tokens` and the dtype as `dtype`.
    pub fn merged(&self, base: &Value) -> Value {
        let mut settings = base.as_object().cloned().unwrap_or_default();
        if let Some(Value::Object(own)) = &self.settings {
            for (key, value) in own {
                settings.insert(key.clone(), value.clone());
            }
        }
        if let Some(tokens) = self.context_length {
            settings.insert("max_tokens".to_string(), Value::from(tokens));
        }
        if let Some(dtype) = &self.dtype {
            settings.insert("dtype".to_string(), Value::from(dtype.clone()));
        }
        Value::Object(settings)
    }

    /// The device it names, `None` for none.
    ///
    /// # Errors
    ///
    /// A device that does not read.
    pub fn device(&self) -> Result<Option<DeviceKind>, String> {
        let Some(text) = self.device.as_deref() else {
            return Ok(None);
        };
        DeviceKind::parse(text)
            .map(Some)
            .map_err(|error| format!("its device {text:?}: {error}"))
    }
}

/// How a model's settings ask its script to quantize (`quantize`, `quantize_gpu`), as the store's need reads them.
pub fn quantizes(settings: &Value) -> Quantized {
    Quantized::of(settings)
}

/// A catalog model's weight files in `store` (only those there when `present`), each with how its script loads it.
pub fn weight_files(store: &Store, entry: &CatalogEntry, present: bool) -> Vec<(PathBuf, FileLoad)> {
    entry
        .weight_files()
        .filter_map(|file| {
            let path = store.file_path(&entry.id, &file.path).ok()?;
            (!present || path.is_file()).then(|| (path, file.load.clone()))
        })
        .collect()
}

/// The bounds of an open (`moqui_ml::session::OpenBounds`). Its `give_up` is a `Cancel` of the open's call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenBounds {
    pub wait: Option<Duration>,
    pub affinity: Option<String>,
    /// The files whose hash the server knows: one that still is as it says is not checked again. Absent from a server before
    /// it, and a helper before it checks every file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checked: Vec<CheckedFile>,
}

/// How a model would fit now (System's mark), from best to worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fit {
    Fits,
    Tight,
    TooLarge,
}

/// How a model would fit now and where (`moqui_ml::session::FitReport`): the GPU it would load on (none for the CPU),
/// its need there at the dtype it loads at, and that memory's free and total bytes; and what those figures do not see
/// (`note`: none since Burn's GPUs, whose free memory was an estimate), absent from a helper before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FitReport {
    pub fit: Fit,
    pub device: Option<String>,
    pub need: Need,
    pub free: Option<u64>,
    pub total: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// For a model that places itself (Qwen4), its own plan at its settings (plans/archive/Qwen4-Local.md §6): added within
    /// version 1, absent from a helper before it and for every other model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanReport>,
}

/// The bytes Glimmer would put on one device. The dense model has no routed experts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlimmerDevice {
    pub device: String,
    pub weights: u64,
    pub global_kv: u64,
    pub window_kv: u64,
    pub drafter: u64,
    pub vision: u64,
    pub working: u64,
}

/// What a model that places itself would put where at its settings on this machine now, before it loads (the Built-in
/// page's preview; `moqui_ml::ops::qwen4::Plan`): the device and its budget, what it puts there, the layers whose
/// experts stay in RAM, the first layers on a second GPU, and the contexts it holds with their caches. When the plan
/// refuses, `refused` says why with its numbers and the figures are zero.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glimmer: Option<Vec<GlimmerDevice>>,
    /// The device it would load on (`cuda:0`).
    pub device: String,
    /// What it may use there: its free memory less the reserve, or the configured budget.
    pub budget: u64,
    /// The weights it puts there whatever the experts' placement, the caches, the states, the working area and the
    /// run's own.
    pub fixed: u64,
    /// The routed experts on the device, and on how many of the model's layers.
    pub device_experts: u64,
    pub layers: usize,
    pub device_layers: usize,
    /// The layers, from the first, whose experts stay in RAM, and their bytes.
    pub cpu_layers: usize,
    pub host_experts: u64,
    /// Room kept on the device to copy a layer held in RAM up for a prompt.
    pub prompt_copy: u64,
    /// A second GPU that holds the first layers whole, with their count, what they take there and its budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_device: Option<String>,
    pub second_layers: usize,
    pub second_used: u64,
    pub second_budget: u64,
    /// The tokens a context holds, the contexts on the devices, whether the plan chose their number, their caches'
    /// bytes and the cache's element type (`f16`).
    pub context: usize,
    pub contexts: usize,
    pub contexts_chosen: bool,
    pub cache: u64,
    /// What chosen contexts, more than one, leave free on each GPU the plan uses for the other models (0 when it chose
    /// one, or the contexts were set), and why it chose no more (`a second would move a layer to the second GPU`).
    #[serde(default)]
    pub reserve_others: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contexts_limit: Option<String>,
    /// What the plan leaves free of the device's budget, and of the second GPU's where it puts layers there.
    #[serde(default)]
    pub device_free: u64,
    #[serde(default)]
    pub second_free: u64,
    pub kv_cache: String,
    /// Where its vision tower is and what its first image costs, in words; absent for a model with none, and from a
    /// helper before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision: Option<String>,
    /// The plan in a line, as the model's log says it at a load.
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// A model with sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadedModel {
    pub id: String,
    pub mode: Mode,
    pub busy: usize,
    pub idle: usize,
    pub bytes: u64,
    /// What of `bytes` is on which GPU, and what it moved to RAM for another model: absent from a helper before them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gpus: Vec<GpuHeld>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aside: Option<Aside>,
}

/// What a loaded model holds on a GPU (`cuda:0`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuHeld {
    pub device: String,
    pub bytes: u64,
    /// What it can free there for another model by moving a part to RAM (Qwen4's experts); 0 for one that cannot.
    #[serde(default)]
    pub movable: u64,
    /// What its steps need free there beside that.
    #[serde(default)]
    pub steps: u64,
    /// What must be free there for the next of what it moved to come back; 0 when nothing is to.
    #[serde(default)]
    pub back: u64,
}

/// What a loaded model keeps in RAM for want of room on its GPUs, and what that costs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Aside {
    /// The layers whose experts are in RAM, of how many.
    pub layers: usize,
    pub of: usize,
    /// Its tokens a second in a reply since, and in one before, when there was one of each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_before: Option<u64>,
    /// The model it last made room for; `None` for layers its load had no room for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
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

/// As the engine's own says it (`moqui_ml::session::SessionError`; a moqui-ml wire test holds them the same).
impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "model '{}' ({}): ", self.model, self.mode)?;
        match &self.kind {
            ErrorKind::Config(m) | ErrorKind::Script(m) | ErrorKind::Contract(m) => write!(f, "{m}"),
            ErrorKind::Busy(m) => write!(f, "busy: {m}"),
            ErrorKind::Admission(refusal) => write!(f, "{refusal}"),
            ErrorKind::Load(m) => write!(f, "load failed: {m}"),
            ErrorKind::Interrupted(m) => write!(f, "interrupted: {m}"),
            ErrorKind::Panic(m) => write!(f, "panicked, the session has ended: {m}"),
            ErrorKind::Closed(m) => write!(f, "the session has ended: {m}"),
        }
    }
}

impl std::error::Error for SessionError {}

/// What a script's error begins with that refuses what the request asks for (a voice the model lacks, a text too long), so
/// that its caller is told why, and not that the model failed.
pub const REQUEST_REFUSED: &str = "request refused: ";

impl SessionError {
    /// The line in which the model or its script refuses what it was asked, from its mark on ([`REQUEST_REFUSED`],
    /// [`crate::image`]): looked for in what a script may say, not in the log's lines that the end of a helper comes with.
    #[must_use]
    pub fn refusal_line(&self) -> Option<&str> {
        let (ErrorKind::Script(said) | ErrorKind::Load(said) | ErrorKind::Contract(said)) = &self.kind else {
            return None;
        };
        refusal_in(said)
    }

    /// Why the script refuses the request, where that is what [`SessionError::refusal_line`] is.
    #[must_use]
    pub fn request_refusal(&self) -> Option<&str> {
        self.refusal_line()?.strip_prefix(REQUEST_REFUSED)
    }
}

/// The line of a script's error `said` that begins with a mark of a refusal.
#[must_use]
pub fn refusal_in(said: &str) -> Option<&str> {
    use crate::image::{BUSY, MAKING_REFUSED, REFUSED};
    let at = [REFUSED, MAKING_REFUSED, BUSY, REQUEST_REFUSED]
        .iter()
        .find_map(|mark| said.find(mark))?;
    said[at..].lines().next()
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use moqui_ml_meta::store::mib;
        match &self.gpu {
            Some(gpu) => write!(f, "does not fit on {}", gpu.device)?,
            None => write!(f, "does not fit in memory")?,
        }
        write!(
            f,
            ": it needs {} ({} of weights and {} of working memory)",
            mib(self.need.total()),
            mib(self.need.weights_bytes),
            mib(self.need.working_bytes)
        )?;
        if self.need_now != self.need.total() {
            write!(f, ", {} now as its weights are loaded", mib(self.need_now))?;
        }
        if let Some(OnGpu {
            device,
            available: Some(available),
        }) = self.gpu.as_deref()
        {
            write!(f, "; {} of {device}'s memory is free", mib(*available))?;
        }
        if let Some(available) = self.available {
            match self.gpu {
                Some(_) => write!(f, "; {} of the host's memory is available", mib(available))?,
                None => write!(f, "; {} is available", mib(available))?,
            }
        }
        if let Some(limit) = self.limit {
            write!(
                f,
                "; ml@max-memory-mb allows {} and loaded models hold {}",
                mib(limit),
                mib(self.held)
            )?;
        }
        Ok(())
    }
}

impl Transcript {
    /// The text: the script's own, or the segments' joined (`moqui_ml::session::Transcript::full_text`).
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

#[cfg(test)]
#[path = "types_tests.rs"]
mod tests;
