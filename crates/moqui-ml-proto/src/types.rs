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
use moqui_ml_meta::store::need::need_of_files_with;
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

impl TensorEngine {
    /// `candle` or `burn`, as `ml@engine` writes it.
    pub fn name(self) -> &'static str {
        match self {
            TensorEngine::Candle => "candle",
            TensorEngine::Burn => "burn",
        }
    }

    /// `ml@engine`'s value (any case, trimmed).
    pub fn parse(text: &str) -> Result<TensorEngine, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "candle" => Ok(TensorEngine::Candle),
            "burn" => Ok(TensorEngine::Burn),
            other => Err(format!("unknown engine '{other}': candle or burn")),
        }
    }
}

impl std::fmt::Display for TensorEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Which tensor engine a session runs on (`ml@engine`, plans/archive/ML-Helper.md H7): with `per_device` (`auto`, the
/// conf's default) each session on the engine its device needs: the CPU on candle's (where q8_0's quantizing loads are)
/// in any build; CUDA and Metal on the engine this build runs them on (candle's, or Burn's in a build with Burn's
/// alone; `engine` where it has both); Vulkan on candle's where candle's is the build's Vulkan
/// ([`BuiltWith::candle_vulkan`](moqui_ml_meta::device::BuiltWith::candle_vulkan)), else Burn's; else
/// (`candle`, `burn`) every session on `engine`, Burn's CPU being Flex. A model's own engine (`asked`: its row's
/// `burn-cpu`) comes first. `auto` is resolved to a device first; here it answers `engine`.
pub fn session_engine(
    engine: TensorEngine,
    per_device: bool,
    asked: Option<TensorEngine>,
    kind: DeviceKind,
    built: &moqui_ml_meta::device::BuiltWith,
) -> TensorEngine {
    if let Some(asked) = asked {
        return asked;
    }
    if !per_device {
        return engine;
    }
    let either = |candle: bool, burn: bool| match (candle, burn) {
        (true, false) => TensorEngine::Candle,
        (false, true) => TensorEngine::Burn,
        _ => engine,
    };
    match kind {
        DeviceKind::Cpu => TensorEngine::Candle,
        DeviceKind::Vulkan(_) if built.candle_vulkan() => TensorEngine::Candle,
        DeviceKind::Vulkan(_) => TensorEngine::Burn,
        DeviceKind::Cuda(_) => either(built.cuda, built.burn_cuda),
        DeviceKind::Metal(_) => either(built.metal, built.burn_metal),
        DeviceKind::Auto => engine,
    }
}

/// Whether `engine` runs the GPU `kind` at all in a helper `built` so: candle runs Vulkan only where its `vulkan` is
/// the build's Vulkan (a burn-vulkan helper's Vulkan GPUs are Burn's alone); never for the CPU or `auto`.
pub fn runs_gpu(engine: TensorEngine, kind: DeviceKind, built: &moqui_ml_meta::device::BuiltWith) -> bool {
    match (engine, kind) {
        (_, DeviceKind::Cpu | DeviceKind::Auto) => false,
        (TensorEngine::Candle, DeviceKind::Vulkan(_)) => built.candle_vulkan(),
        _ => true,
    }
}

/// A model's device as its `LlmLocalModel` row names it: a device name ([`DeviceKind::parse`]), or one of Burn's named
/// with its engine as the catalog's device classes are (`burn-cpu`, also `flex`: Burn's CPU; `burn-cuda`, `burn-metal`,
/// with an ordinal as `cuda:1`), which asks for that engine whatever `ml@engine` says (plans/archive/ML-Helper.md H7).
///
/// # Errors
///
/// A name that does not read.
pub fn parse_device(text: &str) -> Result<(DeviceKind, Option<TensorEngine>), String> {
    let (kind, engine) = DeviceKind::parse_with_engine(text).map_err(|error| error.to_string())?;
    let engine = engine.map(TensorEngine::parse).transpose()?;
    Ok((kind, engine))
}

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
    pub engine: TensorEngine,
    /// `ml@engine` `auto`: each session on its device's engine ([`session_engine`]); absent (a server from before it)
    /// is every session on `engine`.
    #[serde(default)]
    pub per_device: bool,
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
            idle_unload_minutes: 15,
            engine: TensorEngine::Candle,
            per_device: false,
            device: DeviceKind::Auto,
            isolation: Isolation::InProcess,
            queue_depth: 32,
            caller_queue_share: 4,
            caller_session_share: 0,
            queue_timeout: Duration::from_secs(60),
            call_timeout: Duration::from_secs(120),
            load_timeout: Duration::from_secs(600),
            stop_grace: Duration::from_secs(2),
            heap_floor_mb: 256,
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
    /// The engine its row asks for ([`parse_device`]'s `burn-cpu`); absent is its device's ([`session_engine`]), and
    /// from a server before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<TensorEngine>,
    pub lib_roots: Vec<PathBuf>,
}

impl ModelSpec {
    /// A catalog model in `store`, run by `script` (its `script` location resolved), its weights held `on`
    /// (`moqui_ml::session::ModelSpec::from_catalog`, which converts this one).
    pub fn from_catalog(
        entry: &CatalogEntry,
        store: &Store,
        script: PathBuf,
        on: HeldOn,
    ) -> Result<ModelSpec, StoreError> {
        Ok(ModelSpec {
            id: entry.id.clone(),
            mode: entry.mode,
            script,
            script_sha256: None,
            settings: entry.settings.clone(),
            dir: store.model_dir(&entry.id)?,
            files: entry.files.iter().map(|f| f.path.clone()).collect(),
            file_sha256: entry.files.iter().map(|f| (f.path.clone(), f.sha256.clone())).collect(),
            file_loads: entry
                .weight_files()
                .filter(|f| f.load != FileLoad::default())
                .map(|f| (f.path.clone(), f.load.clone()))
                .collect(),
            need: store.need(entry, on),
            dtype: entry.dtype.clone(),
            device: None,
            engine: None,
            lib_roots: Vec::new(),
        })
    }

    /// What a session of catalog model `entry` in `store` runs, by `script` (its `script` location resolved) with the
    /// script libraries `lib_roots`, and `own`'s settings over the entry's when it has some: its settings merged over
    /// the entry's, its device and dtype, and the need measured again from the files where it names either. Its
    /// weights are held where `held_on` says for a device (`None`: the engine's own) and an engine asked. The server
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
        held_on: &dyn Fn(Option<DeviceKind>, Option<TensorEngine>) -> HeldOn,
    ) -> Result<ModelSpec, String> {
        let mut spec =
            ModelSpec::from_catalog(entry, store, script, held_on(None, None)).map_err(|error| error.to_string())?;
        spec.lib_roots = lib_roots;
        let Some(own) = own else {
            return Ok(spec);
        };
        spec.settings = own.merged(&spec.settings);
        (spec.device, spec.engine) = own.device()?;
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
                held_on(spec.device, spec.engine),
                quantizes(&spec.settings),
                spec.need.working_bytes,
            )
            .map_err(|error| error.to_string())?;
        }
        Ok(spec)
    }
}

/// A model's own settings over its catalog entry's: an `LlmLocalModel` row's on a server, a `[[model]]` of the
/// standalone helper's settings file (plans/Candle-Vulkan.md §6, RH3).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OwnSettings {
    /// A JSON object merged over the entry's settings.
    pub settings: Option<Value>,
    /// The script's `max_tokens`.
    pub context_length: Option<u32>,
    /// A device name as `ml@device` and a row give it ([`parse_device`]: `cuda:1`, `burn-cpu`).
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

    /// The device it names and the engine that asks for, `None` for none.
    ///
    /// # Errors
    ///
    /// A device that does not read.
    pub fn device(&self) -> Result<(Option<DeviceKind>, Option<TensorEngine>), String> {
        let Some(text) = self.device.as_deref() else {
            return Ok((None, None));
        };
        parse_device(text)
            .map(|(device, engine)| (Some(device), engine))
            .map_err(|error| format!("its device {text:?}: {error}"))
    }
}

/// Whether a model's settings ask its script to quantize (`quantize: "q8_0"`), as the store's need reads them.
pub fn quantizes(settings: &Value) -> bool {
    settings.get("quantize").is_some_and(Value::is_string)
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
/// ([`burn_gpu_note`]), absent from a helper before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FitReport {
    pub fit: Fit,
    pub device: Option<String>,
    pub need: Need,
    pub free: Option<u64>,
    pub total: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// For a model that places itself (Qwen4), its own plan at its settings (plans/Qwen4-Local.md §6): added within
    /// version 1, absent from a helper before it and for every other model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanReport>,
}

/// What a model that places itself would put where at its settings on this machine now, before it loads (the Built-in
/// page's preview; `moqui_ml::ops::qwen4::Plan`): the device and its budget, what it puts there, the layers whose
/// experts stay in RAM, the first layers on a second GPU, and the contexts it holds with their caches. When the plan
/// refuses, `refused` says why with its numbers and the figures are zero.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanReport {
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
    /// The plan in a line, as the model's log says it at a load.
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// What a fit on one of Burn's GPUs does not see (its runtime says nothing of the device's free memory): with `known`,
/// the free memory is an estimate, the system's figure when the helper started less what this helper reserved since,
/// blind to other processes' use since; without, nothing is known and admission does not check the GPU's memory.
pub fn burn_gpu_note(known: bool) -> String {
    if known {
        "an estimate: what the system reported free when the ML helper started, less what it has reserved since; \
         other programs' use of the GPU since then is not seen"
            .to_string()
    } else {
        "the GPU's free memory is not known (the system reported none when the ML helper started), so its memory is \
         not checked before a load"
            .to_string()
    }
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
