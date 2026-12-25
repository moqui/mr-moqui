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

//! A standalone helper's settings (plans/archive/Candle-Vulkan.md §6, RH3; docs/interfaces/Ml-Helper.md, Standalone): a TOML
//! file (`--config helper.toml`) and the command line's flags over it, read by `serve`, `pull` and `list` alike. The
//! names are the server's `ml` conf attributes and `LlmLocalModel` fields, in the conf's kebab case; every setting has
//! a default, so `--models <dir> --model <id>` is enough.
//!
//! ```toml
//! models-location = "/srv/models"   # where models are kept and pull writes; relative paths are the file's directory's
//! model-roots = []                  # other directories the models' files may be in (ml@model-roots)
//! device = "auto"                   # cpu, cuda, cuda:1, metal, vulkan or auto (ml@device)
//! threads = 0                       # compute threads; 0 is candle's own count
//! max-concurrent = 4                # session threads, or "auto" (from the device)
//! max-memory-mb = 0                 # what loaded models may hold in the host's memory; 0 is no limit but the free
//! idle-unload-minutes = 120
//! call-timeout-seconds = 120       # how long a call may take, its prompt included (ml@call-timeout-seconds)
//! parked-mb = 8192                 # a Qwen4 model's RAM for parked conversations, unless its catalog entry sets one
//! map-weights = true                # a GGUF's CPU tensors mapped from the file (ml@map-weights); false on a network fs
//! listen = "127.0.0.1:8090"         # serve's --listen
//! keys = "keys.txt"                 # serve's --keys
//! tls-cert = "cert.pem"             # serve's --tls-cert and --tls-key
//! tls-key = "key.pem"
//! scripts = "/src/mr-moqui/runtime/components/base/framework/ml"   # a script directory in place of the binary's
//! catalogs = ["my-catalog.json"]    # catalogs beside the framework's
//!
//! [[model]]                         # the models offered; none: every catalog model whose files are here
//! id = "qwen3-4b-q4_k_m"
//! context-length = 8192             # the script's max_tokens
//! device = "cuda:1"                 # the model's own device
//! dtype = "bf16"
//! files-location = "/mnt/big/qwen3-4b"   # its files' own directory in place of <models-location>/<id>
//! settings = { temperature = 0.6 }       # merged over the catalog entry's settings
//! ```
//!
//! A setting that does not read, or one not known, keeps the helper from starting, naming it: nothing else is running
//! that a default would serve better.

use std::path::{Path, PathBuf};
use std::time::Duration;

use moqui_ml_meta::device::DeviceKind;
use moqui_ml_proto::types::{DownloadPolicy, EngineConfig, OwnSettings, DEFAULT_CALL_TIMEOUT_SECONDS};
use serde::Deserialize;

/// The default of `max-concurrent` (the server's `ml@max-concurrent`).
pub const DEFAULT_MAX_CONCURRENT: usize = 4;
/// The default of `idle-unload-minutes` (the server's `ml@idle-unload-minutes`).
pub const DEFAULT_IDLE_UNLOAD_MINUTES: u64 = 120;
/// The default models location, in the settings file's directory, else the current one.
pub const DEFAULT_MODELS_LOCATION: &str = "models";

/// The flags `serve`, `pull` and `list` share; each is over the file's setting of the same name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    /// `--config`: the TOML settings file.
    pub config: Option<PathBuf>,
    /// `--models`: the models location.
    pub models: Option<PathBuf>,
    /// `--model`, repeated: models offered besides the file's.
    pub model: Vec<String>,
    /// `--scripts`: a script directory in place of the binary's.
    pub scripts: Option<PathBuf>,
    pub device: Option<String>,
    pub max_memory_mb: Option<String>,
    pub max_concurrent: Option<String>,
}

impl Flags {
    /// Takes `name` with its `value` when it is one of these flags: whether it was.
    ///
    /// # Errors
    ///
    /// A flag of these without its value.
    pub fn take(&mut self, name: &str, value: &mut dyn FnMut() -> Result<String, String>) -> Result<bool, String> {
        match name {
            "--config" => self.config = Some(PathBuf::from(value()?)),
            "--models" => self.models = Some(PathBuf::from(value()?)),
            "--model" => self.model.push(value()?),
            "--scripts" => self.scripts = Some(PathBuf::from(value()?)),
            "--device" => self.device = Some(value()?),
            "--max-memory-mb" => self.max_memory_mb = Some(value()?),
            "--max-concurrent" => self.max_concurrent = Some(value()?),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Whether any flag but `--config` is given (the raw JSON settings take none).
    pub fn any_but_config(&self) -> bool {
        Flags {
            config: None,
            ..self.clone()
        } != Flags::default()
    }
}

/// A whole number or a word (`max-concurrent`'s `auto`).
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum Count {
    Number(u64),
    Text(String),
}

/// The settings file as written.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct File {
    models_location: Option<PathBuf>,
    #[serde(default)]
    model_roots: Vec<PathBuf>,
    device: Option<String>,
    threads: Option<u64>,
    max_concurrent: Option<Count>,
    max_memory_mb: Option<u64>,
    idle_unload_minutes: Option<u64>,
    call_timeout_seconds: Option<u64>,
    parked_mb: Option<u64>,
    map_weights: Option<bool>,
    listen: Option<String>,
    keys: Option<PathBuf>,
    tls_cert: Option<PathBuf>,
    tls_key: Option<PathBuf>,
    scripts: Option<PathBuf>,
    #[serde(default)]
    catalogs: Vec<PathBuf>,
    #[serde(default, rename = "model")]
    models: Vec<FileModel>,
}

/// A `[[model]]` as written.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct FileModel {
    id: String,
    settings: Option<serde_json::Value>,
    context_length: Option<u32>,
    device: Option<String>,
    dtype: Option<String>,
    files_location: Option<PathBuf>,
}

/// A model offered, by its catalog id, with its own settings.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub own: OwnSettings,
    /// Its files' own directory in place of `<models location>/<id>`, checked as the server checks a
    /// `filesLocation` (moqui-ml-meta's `store::location`) before it is used.
    pub files_location: Option<PathBuf>,
}

/// The settings, read and resolved.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The engine's settings, its models location and roots resolved.
    pub engine: EngineConfig,
    /// A script directory in place of the binary's (development).
    pub scripts: Option<PathBuf>,
    /// Where the binary's scripts may be written out, in order ([`super::scripts::places`]: the user's cache, then the
    /// models location's `.scripts`).
    pub script_places: Vec<PathBuf>,
    /// Where compiled kernels are kept when the models location cannot be written: in the user's cache.
    pub own_kernels: Option<PathBuf>,
    /// Catalogs beside the framework's.
    pub catalogs: Vec<PathBuf>,
    /// The `parked_mb` of a catalog model that offers it and whose entry sets none (the server's `ml@parked-mb`).
    pub parked_mb: u64,
    /// The models named; none offers every catalog model whose files are here.
    pub models: Vec<Model>,
    pub listen: Option<String>,
    pub keys: Option<PathBuf>,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
}

/// The settings of `flags` and the file they name.
///
/// # Errors
///
/// The file does not read, or a setting is not known or does not read.
pub fn read(flags: &Flags) -> Result<Settings, String> {
    let (file, base) = match &flags.config {
        Some(path) => {
            let text =
                std::fs::read_to_string(path).map_err(|error| format!("{} did not read: {error}", path.display()))?;
            let file = parse_file(&text).map_err(|error| format!("{}: {error}", path.display()))?;
            // absolute, so what the file names relative to itself does not depend on the current directory later
            let base = path
                .parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
            let base = base.canonicalize().unwrap_or_else(|_| absolute(base));
            (file, base)
        }
        None => (File::default(), absolute(PathBuf::from("."))),
    };
    resolve(file, &base, flags)
}

/// The settings of `text`, a TOML file whose relative paths are in `base`, with `flags` over them.
///
/// # Errors
///
/// As [`read`].
pub fn parse(text: &str, base: &Path, flags: &Flags) -> Result<Settings, String> {
    resolve(parse_file(text)?, &absolute(base.to_path_buf()), flags)
}

fn parse_file(text: &str) -> Result<File, String> {
    toml::from_str(text).map_err(|error| error.to_string().trim_end().to_string())
}

/// `path` in `base` when it is relative.
fn within(base: &Path, path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

fn resolve(file: File, base: &Path, flags: &Flags) -> Result<Settings, String> {
    let here = Path::new(".");
    let models_location = match (&flags.models, file.models_location) {
        (Some(flag), _) => within(here, flag.clone()),
        (None, Some(path)) => within(base, path),
        (None, None) => base.join(DEFAULT_MODELS_LOCATION),
    };
    let device_text = flags.device.clone().or(file.device).unwrap_or_default();
    let device = if device_text.trim().is_empty() {
        DeviceKind::Auto
    } else {
        DeviceKind::parse(&device_text).map_err(|error| format!("device: {error}"))?
    };
    let max_concurrent = match flags.max_concurrent.clone().map(Count::Text).or(file.max_concurrent) {
        None => DEFAULT_MAX_CONCURRENT,
        Some(count) => max_concurrent_of(count)?,
    };
    let max_memory_mb = match &flags.max_memory_mb {
        Some(text) => text
            .trim()
            .parse()
            .map_err(|_| format!("max-memory-mb is {text:?}, not a whole number"))?,
        None => file.max_memory_mb.unwrap_or(0),
    };
    let threads = usize::try_from(file.threads.unwrap_or(0)).map_err(|_| "threads is too large".to_string())?;
    let models_location = absolute(models_location);
    let script_places = super::scripts::places(&models_location);
    let call_timeout_seconds = file.call_timeout_seconds.unwrap_or(DEFAULT_CALL_TIMEOUT_SECONDS);
    if call_timeout_seconds == 0 {
        return Err("call-timeout-seconds is 0: a call needs some time".to_string());
    }
    let engine = EngineConfig {
        enabled: true,
        models_location,
        model_roots: file
            .model_roots
            .into_iter()
            .map(|root| absolute(within(base, root)))
            .collect(),
        // the helper never downloads on its own: `pull` does, before it serves
        download: DownloadPolicy::Never,
        threads,
        max_concurrent,
        max_memory_mb,
        idle_unload_minutes: file.idle_unload_minutes.unwrap_or(DEFAULT_IDLE_UNLOAD_MINUTES),
        call_timeout: Duration::from_secs(call_timeout_seconds),
        device,
        map_weights: file.map_weights.unwrap_or(true),
        ..EngineConfig::default()
    };
    let mut models: Vec<Model> = Vec::new();
    for model in file.models {
        if models.iter().any(|other| other.id == model.id) {
            return Err(format!("model {} is named twice", model.id));
        }
        if let Some(settings) = &model.settings {
            if !settings.is_object() {
                return Err(format!("model {}: its settings are not a table", model.id));
            }
        }
        let own = OwnSettings {
            settings: model.settings,
            context_length: model.context_length,
            device: model.device,
            dtype: model.dtype,
        };
        own.device().map_err(|error| format!("model {}: {error}", model.id))?;
        models.push(Model {
            id: model.id,
            own,
            files_location: model.files_location.map(|path| absolute(within(base, path))),
        });
    }
    for id in &flags.model {
        if !models.iter().any(|model| model.id == *id) {
            models.push(Model {
                id: id.clone(),
                ..Model::default()
            });
        }
    }
    Ok(Settings {
        engine,
        script_places,
        own_kernels: super::scripts::user_cache().map(|cache| cache.join("kernels")),
        scripts: flags
            .scripts
            .clone()
            .map(|path| within(here, path))
            .or_else(|| file.scripts.map(|path| within(base, path)))
            .map(absolute),
        catalogs: file
            .catalogs
            .into_iter()
            .map(|path| absolute(within(base, path)))
            .collect(),
        parked_mb: file.parked_mb.unwrap_or(moqui_ml_meta::catalog::DEFAULT_PARKED_MB),
        models,
        listen: file.listen,
        keys: file.keys.map(|path| absolute(within(base, path))),
        tls_cert: file.tls_cert.map(|path| absolute(within(base, path))),
        tls_key: file.tls_key.map(|path| absolute(within(base, path))),
    })
}

/// `path` made absolute against the current directory (the sandbox's rules and the store's checks take absolute
/// paths).
fn absolute(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

/// `max-concurrent`: at least 1, or `auto` (0, the engine's to compute from its device).
fn max_concurrent_of(count: Count) -> Result<usize, String> {
    let number = match count {
        Count::Number(number) => number,
        Count::Text(text) if text.trim().eq_ignore_ascii_case("auto") => return Ok(0),
        Count::Text(text) => text
            .trim()
            .parse()
            .map_err(|_| format!("max-concurrent is {text:?}: a whole number or auto"))?,
    };
    let number = usize::try_from(number).map_err(|_| "max-concurrent is too large".to_string())?;
    if number == 0 {
        return Err("max-concurrent is 0: at least 1, or auto".to_string());
    }
    Ok(number)
}
