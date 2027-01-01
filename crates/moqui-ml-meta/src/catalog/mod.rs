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

//! The model catalog (plans/archive/Machine-Learning.md §2.3, "How catalog models arrive"; D6, D15): a component's
//! `ml/catalog.json`, listing the models the component's scripts run, each with its publisher's files at a pinned
//! revision. Reference: docs/ai/Built-In-Models.md.
//!
//! ```json
//! {
//!   "format": 1,
//!   "models": [
//!     {
//!       "id": "qwen3-embedding-0.6b",
//!       "mode": "embed",
//!       "name": "Qwen3 Embedding 0.6B",
//!       "script": "component://framework/ml/qwen3_embed.js",
//!       "settings": {"pooling": "last"},
//!       "repository": "Qwen/Qwen3-Embedding-0.6B",
//!       "revision": "97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3",
//!       "files": [
//!         {"path": "model.safetensors", "sha256": "0437e4…", "size": 1191586416}
//!       ],
//!       "licence": {"code": "Apache-2.0", "weights": "Apache-2.0"},
//!       "attribution": "Qwen3-Embedding by the Qwen team, Alibaba Cloud (Apache-2.0)",
//!       "languages": ["en", "zh"],
//!       "embedding": {"dims": 1024, "query_prefix": "Instruct: …\nQuery:", "document_prefix": ""},
//!       "working_memory_mb": 512
//!     }
//!   ]
//! }
//! ```
//!
//! - **`id`**: lower case letters, digits, `.`, `_` and `-`, at most 64; the model's directory under
//!   `ml@models-location`. Unique across the catalogs.
//! - **`mode`**: `embed`, `classify`, `stt`, `tts`, `vad` or `chat` (§2.1.3's contracts).
//! - **`script`**: the model script's location as text (`component://…`); the caller resolves it. **`settings`**: any
//!   JSON object, the `conf` its `load(weights, conf)` gets.
//! - **`files`**: each file's path relative to the model's directory (the repository's own path, as
//!   `hf download --local-dir` lays it out), its SHA-256 (lower case hex) and size in bytes. Its `url` is given, or
//!   made from `repository` and `revision` as `https://huggingface.co/<repository>/resolve/<revision>/<path>`; the
//!   revision is then a 40-hex commit, never a branch. Only safetensors, GGUF and small JSON or text files (the
//!   tokenizer's, the configs, `merges.txt`, a chat template): a pickle is refused (it is code). A weight file may say
//!   how its script loads it, for the memory need: `only` (the tensors under a name prefix) and `quantize: false`
//!   (dense, without the entry's `quantize`).
//! - **`vision`**: a chat model's vision tower, one more file as those of `files` and optional: the model answers text
//!   without it and sees images with it. It is never fetched with the model, but by a request of its own
//!   ([`CatalogEntry::of_vision`]).
//! - **`licence`** (`code`, `weights`), **`attribution`** (the credit the licence asks for) and an optional
//!   **`notice`** (a publisher's request shown with the model) are required reading before a download.
//! - **`languages`**, **`voices`** (`id`, optional `name`, `language`, `gender`), and for an embedder **`embedding`**
//!   (`dims`, `query_prefix`, `document_prefix`).
//! - **`dtype`**: what the script runs the weights at (`f32` on a CPU when absent), for the memory estimate;
//!   **`working_memory_mb`**: the working memory a session needs beyond its weights at the default context. A weight
//!   file may say what its script loads it at where that is not `ec.ml.load`'s own rule (the dtype asked, else f32 on
//!   a CPU and the file's on a GPU): `dtype` (always), `dtype_instead` (a dtype asked to the one loaded) and
//!   `dtype_on` (with none asked, on a device class: `vulkan-integrated`), for the memory need on a GPU
//!   (plans/archive/ML-Helper.md H-6).
//! - **`family`** and **`devices`** (plans/archive/ML-Helper.md §2.2, H-6): the models of one family (`qwen3-asr`) are
//!   variants of one model a binding may name by the family, resolved when a session opens: a variant for the GPU
//!   (`devices` `["gpu"]` before one that also runs on a CPU) when the helper has one and it fits, else one for the
//!   CPU. `devices` absent is both. A family is not a model's id, and its variants share a mode. **`keeps_up_on`**
//!   (device classes as `dtype_on` names them; absent is every one): where a variant keeps up live
//!   (plans/archive/ML-Helper.md H3, H7): a family passes over it on a device of another class (one slower than real
//!   time there), unless that leaves the family nothing. A binding of the model's own id runs it
//!   anywhere.
//! - **`settings_offered`** ([`offered`]): the settings of its `settings` an administrator may set on the Built-in
//!   page, each with its type, range or choices and what it does, checked there before they reach the script.
//! - **`agent`** ([`AgentDefaults`]), for a chat model: how the Built-in page makes an `LlmModel` for agents from it
//!   (its tier, its most output tokens, a request patch per reasoning level as its chat template takes them).
//!
//! An entry that does not parse or check is logged and skipped, and the rest are kept (failure tolerance); a file that
//! is not JSON or has no `models` array is an error.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

pub mod offered;

pub use offered::{check_settings, OfferedSetting, SettingKind};

/// The catalog format this code reads.
pub const FORMAT: u64 = 1;

/// A model's mode: which contract its script implements (§2.1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Embed,
    Classify,
    Stt,
    Tts,
    Vad,
    Chat,
    Image,
    Video,
    /// A conversation that hears while it speaks or writes.
    Live,
}

impl Mode {
    pub const ALL: [Mode; 9] = [
        Mode::Embed,
        Mode::Classify,
        Mode::Stt,
        Mode::Tts,
        Mode::Vad,
        Mode::Chat,
        Mode::Image,
        Mode::Video,
        Mode::Live,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Embed => "embed",
            Mode::Classify => "classify",
            Mode::Stt => "stt",
            Mode::Tts => "tts",
            Mode::Vad => "vad",
            Mode::Chat => "chat",
            Mode::Image => "image",
            Mode::Video => "video",
            Mode::Live => "live",
        }
    }

    /// Whether its models are large ones, which step aside or are unloaded for the small (speech, embedding, reranking)
    /// and not the other way.
    pub fn large(self) -> bool {
        matches!(self, Mode::Chat | Mode::Image | Mode::Video)
    }

    pub fn parse(text: &str) -> Option<Mode> {
        Mode::ALL.into_iter().find(|mode| mode.name() == text)
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What a live conversation with a model has beside its ears and its words.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveTraits {
    /// Its replies are said in its own voice; those of a model without are to be spoken by another.
    pub speaks: bool,
    /// It takes pictures of what it is to see.
    pub sees: bool,
}

/// Whether a chat model's `settings` say that it holds live conversations too: `"live": {"speaks": true, "sees": true}`.
pub fn live_beside(settings: &serde_json::Value) -> bool {
    settings.get("live").is_some_and(serde_json::Value::is_object)
}

/// A file of a model, at its pinned revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFile {
    /// Relative to the model's directory, `/`-separated.
    pub path: String,
    pub url: String,
    /// Lower case hex.
    pub sha256: String,
    pub size: u64,
    /// How the script loads it, for the memory need.
    #[serde(default, flatten)]
    pub load: FileLoad,
}

/// How a model's script loads one of its weight files, for the memory need (store/need.rs): the tensors under `only`,
/// with the entry's `quantize` unless `quantize` is false, and at the dtype its dtype rules give where they differ from
/// `ec.ml.load`'s own ([`FileLoad::dtype_for`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLoad {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<String>,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub quantize: bool,
    /// The dtype the script always loads it at, whatever the model's (Qwen3-TTS's codec at f32).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dtype: Option<String>,
    /// A dtype asked for and the one the script loads at instead (Qwen3-TTS: f16 at f32, its code predictor overflows).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dtype_instead: BTreeMap<String, String>,
    /// With no dtype asked, the dtype the script loads at on a device class ([`DEVICE_CLASSES`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dtype_on: BTreeMap<String, String>,
    /// The setting that says where the script loads it: `cpu` there keeps it off the GPU the model runs on (an image
    /// model's text encoder, `encoder_device`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_setting: Option<String>,
}

impl Default for FileLoad {
    fn default() -> Self {
        FileLoad {
            only: None,
            quantize: true,
            dtype: None,
            dtype_instead: BTreeMap::new(),
            dtype_on: BTreeMap::new(),
            device_setting: None,
        }
    }
}

/// The device classes a file's `dtype_on` and an entry's `keeps_up_on` name: `cpu`, `cuda`, `metal`, `vulkan` (a
/// discrete GPU) and `vulkan-integrated` (an integrated one, or any not discrete).
pub const DEVICE_CLASSES: [&str; 5] = ["cpu", "cuda", "metal", "vulkan", "vulkan-integrated"];

/// What an entry's `requires` may name: the engine's small speech models, whole in Rust (moqui-ml's feature of the name),
/// which the ML helper has and the desktop and phone apps' own engine does not.
pub const SMALL_SPEECH: &str = "small-speech";

/// A dtype as the catalog writes it (`f32`, `f16`, `bf16`), from any of the names scripts take (`float16`, `half`).
pub fn dtype_name(dtype: &str) -> Option<&'static str> {
    match dtype.trim().to_ascii_lowercase().as_str() {
        "f32" | "float32" | "float" => Some("f32"),
        "f16" | "float16" | "half" => Some("f16"),
        "bf16" | "bfloat16" => Some("bf16"),
        _ => None,
    }
}

impl FileLoad {
    /// Whether the script loads the file on the CPU though the model runs on a GPU, by the model's `settings`.
    pub fn on_cpu(&self, settings: &serde_json::Value) -> bool {
        self.device_setting
            .as_ref()
            .and_then(|name| settings.get(name))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|device| device == "cpu")
    }

    /// What the script loads the file at with `asked` (the model's dtype) on a device of `class`: its own `dtype`, else
    /// `asked` (or what `dtype_instead` gives for it), else `dtype_on`'s for the class; `None` is `ec.ml.load`'s own
    /// rule (f32 on a CPU, the file's own on a GPU).
    pub fn dtype_for(&self, asked: Option<&str>, class: Option<&str>) -> Option<String> {
        if let Some(dtype) = &self.dtype {
            return Some(dtype.clone());
        }
        match asked {
            Some(asked) => {
                let name = dtype_name(asked).unwrap_or(asked);
                Some(
                    self.dtype_instead
                        .get(name)
                        .cloned()
                        .unwrap_or_else(|| name.to_string()),
                )
            }
            None => class.and_then(|class| self.dtype_on.get(class).cloned()),
        }
    }
}

/// A hint of the devices a model is meant for, among its family's variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceHint {
    Gpu,
    Cpu,
}

fn yes() -> bool {
    true
}

fn is_yes(value: &bool) -> bool {
    *value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Licence {
    pub code: String,
    pub weights: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Voice {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Embedding {
    pub dims: usize,
    #[serde(default)]
    pub query_prefix: String,
    #[serde(default)]
    pub document_prefix: String,
}

/// How the Built-in page makes an `LlmModel` for agents from a chat model (its `agent`): what the conf's `model`
/// element would say of it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentDefaults {
    /// `fast`, `balanced` or `thorough`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    /// The most tokens a reply may take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<u64>,
    /// A JSON object merged into the request per reasoning level (`none`, `low`, `medium`, `high`, `max`), the levels
    /// its chat template takes: `{"none": {"reasoning_effort": "off"}, "high": {"reasoning_effort": "high"}}`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reasoning: BTreeMap<String, serde_json::Value>,
}

/// The reasoning levels an `agent`'s `reasoning` may name (the conf's `reasoning` levels).
pub const REASONING_LEVELS: [&str; 5] = ["none", "low", "medium", "high", "max"];

impl AgentDefaults {
    fn check(&self) -> Result<(), String> {
        if let Some(tier) = self
            .tier
            .as_deref()
            .filter(|t| !matches!(*t, "fast" | "balanced" | "thorough"))
        {
            return Err(format!("agent: tier '{tier}': fast, balanced or thorough"));
        }
        if self.max_output == Some(0) {
            return Err("agent: max_output is 0".to_string());
        }
        for (level, patch) in &self.reasoning {
            if !REASONING_LEVELS.contains(&level.as_str()) {
                return Err(format!(
                    "agent: reasoning level '{level}': one of {}",
                    REASONING_LEVELS.join(", ")
                ));
            }
            if !patch.is_object() {
                return Err(format!("agent: reasoning level '{level}' is not a JSON object"));
            }
        }
        Ok(())
    }
}

/// One model of a catalog, checked.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogEntry {
    pub id: String,
    pub mode: Mode,
    pub name: String,
    pub description: Option<String>,
    /// The script's location as text (`component://framework/ml/qwen3_embed.js`).
    pub script: String,
    /// The `conf` the script's `load(weights, conf)` gets: a JSON object.
    pub settings: serde_json::Value,
    pub repository: Option<String>,
    pub revision: Option<String>,
    pub files: Vec<ModelFile>,
    /// Its vision tower, which is optional.
    pub vision: Option<ModelFile>,
    pub licence: Licence,
    pub attribution: String,
    pub notice: Option<String>,
    pub languages: Vec<String>,
    pub voices: Vec<Voice>,
    pub embedding: Option<Embedding>,
    /// What the weights run at, as `ec.ml` names a dtype (`f32`, `f16`, `bf16`); `None` is f32 on a CPU and the file's
    /// own on a GPU.
    pub dtype: Option<String>,
    /// Working memory a session needs beyond the weights, in bytes.
    pub working_bytes: u64,
    /// The family it is a variant of (plans/archive/ML-Helper.md §2.2): a binding naming the family resolves to a
    /// variant.
    pub family: Option<String>,
    /// Groups comparable choices on the setup screen only. Never used for runtime resolution.
    pub comparison_group: Option<String>,
    /// The devices it is meant for among its family's variants; empty is both.
    pub devices: Vec<DeviceHint>,
    /// The device classes ([`DEVICE_CLASSES`]) it keeps up on, for its family; empty is every one.
    pub keeps_up_on: Vec<String>,
    /// The parts of the engine it needs that not every build has ([`SMALL_SPEECH`]).
    pub requires: Vec<String>,
    /// The settings an administrator may set ([`offered`]).
    pub settings_offered: Vec<OfferedSetting>,
    /// How an `LlmModel` for agents is made from it (a chat model's).
    pub agent: Option<AgentDefaults>,
    /// Which catalog it came from (the caller's name for it: a component's `ml/catalog.json`).
    pub source: String,
}

impl CatalogEntry {
    /// The weight files (safetensors and GGUF), which the memory estimate counts.
    pub fn weight_files(&self) -> impl Iterator<Item = &ModelFile> {
        self.files
            .iter()
            .filter(|f| matches!(extension(&f.path).as_str(), "safetensors" | "gguf"))
    }

    /// The entry with its vision tower for its only file: the store fetches, checks and measures it as a model of its
    /// own in the same directory. `None` for a model that has none.
    pub fn of_vision(&self) -> Option<CatalogEntry> {
        let vision = self.vision.clone()?;
        Some(CatalogEntry {
            name: format!("{}, vision", self.name),
            files: vec![vision],
            vision: None,
            ..self.clone()
        })
    }

    /// What a live conversation with it has; `None` for a model that holds none.
    pub fn live(&self) -> Option<LiveTraits> {
        let said = self.settings.get("live");
        match self.mode {
            Mode::Live => Some(LiveTraits::default()),
            Mode::Chat if live_beside(&self.settings) => said.and_then(|t| serde_json::from_value(t.clone()).ok()),
            _ => None,
        }
    }

    /// Whether it takes calls of `mode`: its own, and a chat model that holds live conversations takes those too.
    pub fn takes(&self, mode: Mode) -> bool {
        self.mode == mode || (mode == Mode::Live && self.live().is_some())
    }

    /// The bytes of all its files, its vision tower not among them.
    pub fn download_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// Whether it is meant for a GPU (its `devices` name one, or none).
    pub fn for_gpu(&self) -> bool {
        self.devices.is_empty() || self.devices.contains(&DeviceHint::Gpu)
    }

    /// Whether it is meant for a CPU.
    pub fn for_cpu(&self) -> bool {
        self.devices.is_empty() || self.devices.contains(&DeviceHint::Cpu)
    }

    /// Whether it computes on the CPU alone, whatever the engine's device: it is then loaded there and takes nothing of a
    /// GPU.
    pub fn cpu_only(&self) -> bool {
        self.devices == [DeviceHint::Cpu]
    }

    /// Whether it is meant for a GPU alone (a family's GPU variant, preferred there).
    pub fn gpu_only(&self) -> bool {
        self.devices == [DeviceHint::Gpu]
    }

    /// Whether its family may resolve to it on a device of `class` ([`DEVICE_CLASSES`]; `None`, not known yet, is any):
    /// its `keeps_up_on` names the class, or nothing.
    pub fn keeps_up_on(&self, class: Option<&str>) -> bool {
        self.keeps_up_on.is_empty() || class.is_none_or(|class| self.keeps_up_on.iter().any(|c| c == class))
    }
}

/// A problem with one entry of a catalog, which was skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub source: String,
    /// The entry's position in `models`.
    pub index: usize,
    pub id: Option<String>,
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.id {
            Some(id) => write!(f, "{}: model {} ('{id}'): {}", self.source, self.index, self.message),
            None => write!(f, "{}: model {}: {}", self.source, self.index, self.message),
        }
    }
}

/// A catalog file that cannot be read at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogError {
    pub source: String,
    pub message: String,
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.source, self.message)
    }
}

impl std::error::Error for CatalogError {}

/// The models of one or more catalog files, and the entries that were skipped.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub models: Vec<CatalogEntry>,
    pub problems: Vec<Problem>,
}

impl Catalog {
    /// Parses one catalog file's text; `source` names it in errors and in each entry. Each bad entry is logged and
    /// skipped.
    pub fn parse(text: &str, source: &str) -> Result<Catalog, CatalogError> {
        let mut catalog = Catalog::default();
        catalog.add(text, source)?;
        Ok(catalog)
    }

    /// Adds another catalog file's models; an id already present is a problem and the later entry is skipped.
    pub fn add(&mut self, text: &str, source: &str) -> Result<(), CatalogError> {
        let fail = |message: String| CatalogError {
            source: source.to_string(),
            message,
        };
        let root: serde_json::Value = serde_json::from_str(text).map_err(|e| fail(format!("not JSON: {e}")))?;
        let Some(object) = root.as_object() else {
            return Err(fail("not a JSON object".to_string()));
        };
        if let Some(format) = object.get("format") {
            match format.as_u64() {
                Some(FORMAT) => {}
                _ => return Err(fail(format!("format {format} is not one this server reads ({FORMAT})"))),
            }
        }
        let Some(models) = object.get("models").and_then(serde_json::Value::as_array) else {
            return Err(fail("no \"models\" array".to_string()));
        };
        let mut ids: BTreeSet<String> = self.models.iter().map(|m| m.id.clone()).collect();
        for (index, raw) in models.iter().enumerate() {
            let id = raw.get("id").and_then(serde_json::Value::as_str).map(str::to_string);
            let problem = |message: String| Problem {
                source: source.to_string(),
                index,
                id: id.clone(),
                message,
            };
            let entry = match parse_entry(raw, source) {
                Ok(entry) if ids.contains(&entry.id) => Err(problem(format!(
                    "the id '{}' is already in the catalog; this entry is skipped",
                    entry.id
                ))),
                Ok(entry) => match self.family_problem(&entry) {
                    Some(message) => Err(problem(message)),
                    None => Ok(entry),
                },
                Err(message) => Err(problem(message)),
            };
            match entry {
                Ok(entry) => {
                    ids.insert(entry.id.clone());
                    self.models.push(entry);
                }
                Err(problem) => {
                    tracing::error!("model catalog entry skipped: {problem}");
                    self.problems.push(problem);
                }
            }
        }
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&CatalogEntry> {
        self.models.iter().find(|m| m.id == id)
    }

    /// `value` as setting `name` of each entry that offers it (`settings_offered`) and sets none of its own: a default
    /// of the conf's, such as `ml@parked-mb` for `parked_mb`. A model's row still sets it over the entry.
    pub fn default_setting(&mut self, name: &str, value: &serde_json::Value) {
        for entry in &mut self.models {
            if !entry.settings_offered.iter().any(|offered| offered.name == name) {
                continue;
            }
            if let Some(settings) = entry.settings.as_object_mut() {
                settings.entry(name).or_insert_with(|| value.clone());
            }
        }
    }

    /// Every file of Hugging Face's at `endpoint` in its place (`ml@download-endpoint`, with no slash at its end), a mirror
    /// with the same paths: `<endpoint>/<repository>/resolve/<revision>/<path>`. A file of another host stays where it is,
    /// and each file's size and SHA-256 are the catalog's wherever it comes from.
    pub fn download_endpoint(&mut self, endpoint: &str) {
        for entry in &mut self.models {
            for file in entry.files.iter_mut().chain(entry.vision.as_mut()) {
                if let Some(path) = file.url.strip_prefix(HUGGING_FACE).filter(|path| path.starts_with('/')) {
                    file.url = format!("{endpoint}{path}");
                }
            }
        }
    }

    /// The variants of family `name`, in the catalogs' order; none when it is no family.
    pub fn family(&self, name: &str) -> Vec<&CatalogEntry> {
        self.models
            .iter()
            .filter(|m| m.family.as_deref() == Some(name))
            .collect()
    }

    /// Whether `name` is a family (and so no model's id).
    pub fn is_family(&self, name: &str) -> bool {
        self.models.iter().any(|m| m.family.as_deref() == Some(name))
    }

    /// Why `entry` cannot join the catalog as its family stands: a family that is a model's id, an id that is a family,
    /// or a variant of another mode than the family's.
    fn family_problem(&self, entry: &CatalogEntry) -> Option<String> {
        if self.is_family(&entry.id) {
            return Some(format!(
                "the id '{}' is a family's name in the catalog; this entry is skipped",
                entry.id
            ));
        }
        let family = entry.family.as_deref()?;
        if family == entry.id || self.get(family).is_some() {
            return Some(format!("the family '{family}' is a model's id; this entry is skipped"));
        }
        match self.family(family).first() {
            Some(first) if first.mode != entry.mode => Some(format!(
                "the family '{family}' is of {} models, and this one is {}; this entry is skipped",
                first.mode, entry.mode
            )),
            _ => None,
        }
    }
}

/// An entry as written, before its checks.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    id: String,
    mode: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    script: String,
    #[serde(default)]
    settings: Option<serde_json::Value>,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    revision: Option<String>,
    files: Vec<RawFile>,
    #[serde(default)]
    vision: Option<RawFile>,
    licence: Licence,
    attribution: String,
    #[serde(default)]
    notice: Option<String>,
    #[serde(default)]
    languages: Vec<String>,
    #[serde(default)]
    voices: Vec<Voice>,
    #[serde(default)]
    embedding: Option<Embedding>,
    #[serde(default)]
    dtype: Option<String>,
    #[serde(default)]
    working_memory_mb: Option<u64>,
    #[serde(default)]
    family: Option<String>,
    #[serde(default)]
    comparison_group: Option<String>,
    #[serde(default)]
    devices: Vec<DeviceHint>,
    #[serde(default)]
    keeps_up_on: Vec<String>,
    #[serde(default)]
    requires: Vec<String>,
    #[serde(default)]
    settings_offered: Vec<OfferedSetting>,
    #[serde(default)]
    agent: Option<AgentDefaults>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    path: String,
    #[serde(default)]
    url: Option<String>,
    sha256: String,
    size: u64,
    #[serde(default)]
    only: Option<String>,
    #[serde(default = "yes")]
    quantize: bool,
    #[serde(default)]
    dtype: Option<String>,
    #[serde(default)]
    dtype_instead: BTreeMap<String, String>,
    #[serde(default)]
    dtype_on: BTreeMap<String, String>,
    #[serde(default)]
    device_setting: Option<String>,
}

/// The working memory assumed when an entry gives none.
pub const DEFAULT_WORKING_MB: u64 = 256;

/// Where the files of a catalog's `repository` are, and the default of `ml@download-endpoint` (MoquiDefaultConf.xml has
/// the same).
pub const HUGGING_FACE: &str = "https://huggingface.co";

/// The default of `ml@parked-mb` (MoquiDefaultConf.xml has the same): the RAM, in MiB, a model that parks conversations
/// off its GPUs (Qwen4) may park them in, where its catalog entry and its row set none.
pub const DEFAULT_PARKED_MB: u64 = 8192;

fn parse_entry(raw: &serde_json::Value, source: &str) -> Result<CatalogEntry, String> {
    let raw: RawEntry = serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
    check_id(&raw.id)?;
    let mode = Mode::parse(&raw.mode)
        .ok_or_else(|| format!("unknown mode '{}': embed, classify, stt, tts, vad or chat", raw.mode))?;
    if raw.script.trim().is_empty() {
        return Err("no script".to_string());
    }
    let settings = raw.settings.unwrap_or_else(|| serde_json::json!({}));
    if !settings.is_object() {
        return Err("settings is not an object".to_string());
    }
    if let Some(revision) = &raw.revision {
        if !is_hex(revision, 40) {
            return Err(format!("revision '{revision}' is not a pinned commit (40 hex digits)"));
        }
    }
    if raw.files.is_empty() {
        return Err("no files".to_string());
    }
    if raw.vision.is_some() && mode != Mode::Chat {
        return Err(format!("\"vision\" on a {mode} model: it is a chat model's"));
    }
    let mut files = Vec::with_capacity(raw.files.len() + 1);
    let mut paths = BTreeSet::new();
    // the tower is checked as the files are, and taken off them after
    let has_vision = raw.vision.is_some();
    for file in raw.files.into_iter().chain(raw.vision) {
        check_relative_path(&file.path).map_err(|e| format!("file '{}': {e}", file.path))?;
        check_file_kind(&file.path, file.size).map_err(|e| format!("file '{}': {e}", file.path))?;
        check_dtype_rules(&file).map_err(|e| format!("file '{}': {e}", file.path))?;
        if !paths.insert(file.path.clone()) {
            return Err(format!("file '{}' is listed twice", file.path));
        }
        if !is_hex(&file.sha256, 64) {
            return Err(format!("file '{}': sha256 is not 64 lower case hex digits", file.path));
        }
        if file.size == 0 {
            return Err(format!("file '{}': size is 0", file.path));
        }
        let url = match (file.url, &raw.repository, &raw.revision) {
            (Some(url), _, _) => {
                if !url.starts_with("https://") {
                    return Err(format!("file '{}': its url is not https", file.path));
                }
                url
            }
            (None, Some(repository), Some(revision)) => {
                format!("{HUGGING_FACE}/{repository}/resolve/{revision}/{}", file.path)
            }
            (None, _, _) => {
                return Err(format!(
                    "file '{}' has no url, and the entry no repository and revision to make one",
                    file.path
                ))
            }
        };
        let weights = matches!(extension(&file.path).as_str(), "safetensors" | "gguf");
        let dtyped = file.dtype.is_some() || !file.dtype_instead.is_empty() || !file.dtype_on.is_empty();
        if !weights && (file.only.is_some() || !file.quantize || dtyped || file.device_setting.is_some()) {
            return Err(format!(
                "file '{}': only, quantize, device_setting and the dtype rules are for a weight file",
                file.path
            ));
        }
        files.push(ModelFile {
            path: file.path,
            url,
            sha256: file.sha256,
            size: file.size,
            load: FileLoad {
                only: file.only,
                quantize: file.quantize,
                dtype: file.dtype.as_deref().and_then(dtype_name).map(str::to_string),
                dtype_instead: names(&file.dtype_instead),
                dtype_on: file
                    .dtype_on
                    .iter()
                    .map(|(class, dtype)| (class.clone(), dtype_name(dtype).unwrap_or_default().to_string()))
                    .collect(),
                device_setting: file.device_setting,
            },
        });
    }
    let vision = if has_vision { files.pop() } else { None };
    if let Some(file) = vision.as_ref().filter(|f| extension(&f.path) != "gguf") {
        return Err(format!("vision '{}': it is a GGUF", file.path));
    }
    if raw.licence.code.trim().is_empty() || raw.licence.weights.trim().is_empty() {
        return Err("licence needs both code and weights".to_string());
    }
    if raw.attribution.trim().is_empty() {
        return Err("no attribution".to_string());
    }
    match (&raw.embedding, mode) {
        (None, Mode::Embed) => return Err("an embed model needs \"embedding\" with its dims".to_string()),
        (Some(e), Mode::Embed) if e.dims == 0 => return Err("embedding dims is 0".to_string()),
        (Some(_), m) if m != Mode::Embed => return Err(format!("\"embedding\" on a {m} model")),
        _ => {}
    }
    if let Some(dtype) = &raw.dtype {
        if !matches!(dtype.as_str(), "f32" | "f16" | "bf16") {
            return Err(format!("dtype '{dtype}': f32, f16 or bf16"));
        }
    }
    if let Some(group) = &raw.comparison_group {
        check_id(group).map_err(|e| format!("comparison_group: {e}"))?;
    }
    if let Some(family) = &raw.family {
        check_id(family).map_err(|e| format!("family: {e}"))?;
    }
    let mut devices = raw.devices;
    devices.sort();
    devices.dedup();
    let mut keeps_up_on = raw.keeps_up_on;
    if let Some(class) = keeps_up_on.iter().find(|c| !DEVICE_CLASSES.contains(&c.as_str())) {
        return Err(format!("keeps_up_on '{class}': one of {}", DEVICE_CLASSES.join(", ")));
    }
    keeps_up_on.sort();
    keeps_up_on.dedup();
    if let Some(part) = raw.requires.iter().find(|part| *part != SMALL_SPEECH) {
        return Err(format!("requires '{part}': only {SMALL_SPEECH}"));
    }
    offered::check_offered(&raw.settings_offered, &settings)?;
    if let Some(agent) = &raw.agent {
        if mode != Mode::Chat {
            return Err(format!("\"agent\" on a {mode} model: it is a chat model's"));
        }
        agent.check()?;
    }
    Ok(CatalogEntry {
        name: raw.name.unwrap_or_else(|| raw.id.clone()),
        id: raw.id,
        mode,
        description: raw.description,
        script: raw.script,
        settings,
        repository: raw.repository,
        revision: raw.revision,
        files,
        vision,
        licence: raw.licence,
        attribution: raw.attribution,
        notice: raw.notice,
        languages: raw.languages,
        voices: raw.voices,
        embedding: raw.embedding,
        dtype: raw.dtype,
        working_bytes: raw
            .working_memory_mb
            .unwrap_or(DEFAULT_WORKING_MB)
            .saturating_mul(1024 * 1024),
        family: raw.family,
        comparison_group: raw.comparison_group,
        devices,
        keeps_up_on,
        requires: raw.requires,
        settings_offered: raw.settings_offered,
        agent: raw.agent,
        source: source.to_string(),
    })
}

/// A file's dtype rules name dtypes (`f32`, `f16`, `bf16` or a script's name of one) and device classes
/// ([`DEVICE_CLASSES`]).
fn check_dtype_rules(file: &RawFile) -> Result<(), String> {
    let dtype = |text: &str| {
        dtype_name(text)
            .map(|_| ())
            .ok_or_else(|| format!("dtype '{text}': f32, f16 or bf16"))
    };
    if let Some(text) = &file.dtype {
        dtype(text)?;
    }
    for (asked, loaded) in &file.dtype_instead {
        dtype(asked)?;
        dtype(loaded)?;
    }
    for (class, loaded) in &file.dtype_on {
        if !DEVICE_CLASSES.contains(&class.as_str()) {
            return Err(format!("dtype_on '{class}': one of {}", DEVICE_CLASSES.join(", ")));
        }
        dtype(loaded)?;
    }
    Ok(())
}

/// Dtype rules with each dtype as the catalog writes it.
fn names(rules: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    rules
        .iter()
        .map(|(asked, loaded)| {
            (
                dtype_name(asked).unwrap_or_default().to_string(),
                dtype_name(loaded).unwrap_or_default().to_string(),
            )
        })
        .collect()
}

/// A model id: lower case letters, digits, `.`, `_` and `-`, starting with a letter or digit, at most 64.
pub fn check_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "id '{id}': lower case letters, digits, '.', '_' and '-' only, at most 64"
        ))
    }
}

/// A relative, `/`-separated path with no empty, `.` or `..` part, no hidden part and no backslash.
pub fn check_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') || path.contains(':') {
        return Err("not a plain relative path".to_string());
    }
    for part in path.split('/') {
        if part.is_empty() || part.starts_with('.') {
            return Err("not a plain relative path: a part is empty or starts with '.'".to_string());
        }
    }
    Ok(())
}

/// The largest JSON or text file a model may bring (a tokenizer.json is about 11 MB).
pub const MAX_TEXT_FILE: u64 = 64 * 1024 * 1024;

/// TinyASR's files, gzipped as they are published: its recognizers (`.tzf.gz`), Silero's voice activity detector and
/// TinyLID, which has no kind of its own. Its own reader takes them (moqui-ml's src/speech), and it runs nothing of theirs.
fn is_tiny_asr(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.ends_with(".tzf.gz") || name.ends_with(".onnx.gz") || name == "tinylid.bin.gz"
}

/// Only safetensors and GGUF, TinyASR's gzipped files, and small JSON and text files; a pickle is refused, as is anything
/// else.
pub fn check_file_kind(path: &str, size: u64) -> Result<(), String> {
    let ext = extension(path);
    match ext.as_str() {
        "safetensors" | "gguf" => Ok(()),
        "gz" if is_tiny_asr(path) => Ok(()),
        "json" | "txt" | "jinja" | "md" | "model" | "tiktoken" if size <= MAX_TEXT_FILE => Ok(()),
        "json" | "txt" | "jinja" | "md" | "model" | "tiktoken" => {
            Err(format!("a .{ext} file over {} MiB", MAX_TEXT_FILE >> 20))
        }
        "pth" | "pt" | "bin" | "ckpt" | "pkl" | "pickle" | "npy" | "npz" => Err(format!(
            "a .{ext} file may be a pickle, which runs code when loaded: refused"
        )),
        _ => Err(format!(
            "a .{ext} file: only safetensors, GGUF and small JSON or text files"
        )),
    }
}

/// A file's extension, lower case (`safetensors`, `gguf`, `json`), or empty.
pub fn extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((_, ext)) => ext.to_ascii_lowercase(),
        None => String::new(),
    }
}

fn is_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
