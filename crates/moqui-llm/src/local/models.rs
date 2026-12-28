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

//! What the built-in engine is set up from (plans/archive/Machine-Learning.md §2.1.4 "Conf", §2.3 "How catalog models
//! arrive"), shared by the server ([`super::engine`]) and `moqui models`: the `ml` conf element as [`MlSettings`], the
//! components' catalogs, model scripts and script libraries as [`Sources`], and the store's downloads over the server's
//! outbound HTTP client as [`HttpFetch`]. Reference: docs/ai/Built-In-Models.md.
//!
//! - **Settings** are the attributes of `<ml/>` (MoquiDefaultConf.xml has each default); a value that does not read is
//!   logged and its default used (failure tolerance).
//! - **Catalogs**: each component's `ml/catalog.json`, the framework's first, merged; a file that does not read, or an
//!   entry that does not check, is logged and skipped.
//! - **Scripts**: a catalog entry's `component://<component>/<path>` is the file in that component, and the script
//!   libraries `ec.ml.require` loads are every component's `ml/` directory, the framework's first. A component built into
//!   the binary (the runtime's embedded files) has no file on disk: its `ml/` is copied out to the runtime's
//!   `tmp/ml-scripts/<component>/ml-<hash of the scripts>/` when first used (written aside and renamed into place),
//!   since a session reads its script as a file.
//! - **A catalog model's own files location** (`LlmLocalModel.filesLocation`) is checked by [`check_files_location`]
//!   and [`files_location_for`] (moqui-ml-meta's `store::location`, which the standalone helper shares) before the
//!   store reads and writes it and the helper may read it.
//! - **Downloads** are moqui-ml-meta's `store::download` (the standalone helper's `pull` shares it) over
//!   [`moqui_core::outbound::open_with_abort`]: one file at a time as a stream, resumed with a `Range` request (a `206`
//!   whose `Content-Range` starts elsewhere is asked again for the whole file); a redirect (Hugging Face's to its CDN)
//!   is followed by hand, https only, at most five, with no header that could identify the server. A download that
//!   brings no byte for [`STALL`], or whose stop flag is set, is closed at once. Internal addresses are refused on a
//!   production instance, as a stored row's are ([`moqui_core::outbound::deny_private_network`]).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use moqui_lib::sync::Abort;
use sha2::{Digest, Sha256};

/// The engine's catalog, store, need and hardware detection (no candle), and the helper protocol's types, for the host
/// (`moqui models`) and its tests.
pub use moqui_ml_meta;
pub use moqui_ml_proto;

use moqui_ml_meta::catalog::Catalog;
use moqui_ml_meta::device::DeviceKind;
use moqui_ml_meta::store::download::{self, Answer, Download, Get, Transport};
use moqui_ml_meta::store::{is_mount_point, location, OwnLocation, Store};
use moqui_ml_proto::types::{DownloadPolicy, EngineConfig, Isolation, DEFAULT_CALL_TIMEOUT_SECONDS};

use moqui_core::context::ExecutionContextFactory;

/// The default of `ml@max-concurrent` (MoquiDefaultConf.xml has the same).
pub const DEFAULT_MAX_CONCURRENT: usize = 4;
/// The default of `ml@idle-unload-minutes` (MoquiDefaultConf.xml has the same).
pub const DEFAULT_IDLE_UNLOAD_MINUTES: u64 = 120;
/// The default of `ml@models-location`, relative to the runtime directory.
pub const DEFAULT_MODELS_LOCATION: &str = "models";
/// The least `ml@call-timeout-seconds`; a smaller one is taken as this.
pub const MIN_CALL_TIMEOUT_SECONDS: u64 = 10;
/// Where the scripts of a component with no files on disk are copied to, in the runtime directory.
pub const SCRIPTS_SCRATCH: &str = "tmp/ml-scripts";
/// The default of `ml@helper-idle-exit-minutes` (MoquiDefaultConf.xml has the same).
pub const DEFAULT_HELPER_IDLE_EXIT_MINUTES: u64 = 120;
/// The directory samples past a frame's payload limit cross to and from the helper through, in the runtime directory.
pub const HELPER_SPILL: &str = "tmp/ml-helper";

/// The `ml` conf element: `<ml enabled models-location model-roots download download-endpoint threads max-concurrent
/// max-memory-mb idle-unload-minutes call-timeout-seconds parked-mb device isolation helper helper-idle-exit-minutes
/// map-weights/>`.
#[derive(Debug, Clone)]
pub struct MlSettings {
    pub enabled: bool,
    /// The runtime directory the settings were read in.
    pub runtime: PathBuf,
    /// Resolved against the runtime directory.
    pub models_location: PathBuf,
    pub model_roots: Vec<PathBuf>,
    pub download: DownloadPolicy,
    /// `ml@download-endpoint`: where the catalog's Hugging Face files are asked for, a mirror with the same paths, with no
    /// slash at its end.
    pub download_endpoint: String,
    /// Why `ml@download-endpoint` does not read. `download` is `never` then, so nothing falls back to Hugging Face.
    pub download_refusal: Option<String>,
    pub threads: usize,
    pub max_concurrent: usize,
    pub max_memory_mb: u64,
    pub idle_unload_minutes: u64,
    /// `ml@call-timeout-seconds`: how long a call that brings no deadline of its own may take.
    pub call_timeout_seconds: u64,
    /// `ml@parked-mb`: the `parked_mb` of a catalog model that offers it and whose entry sets none (Qwen4's RAM for
    /// conversations parked off its GPUs); a model's row sets its own over it.
    pub parked_mb: u64,
    pub device: DeviceKind,
    pub isolation: Isolation,
    /// `ml@helper`: `auto` (a GPU helper whose GPU works, else the CPU helper), or a program's name or path
    /// (plans/archive/ML-Helper.md §2.1).
    pub helper: String,
    /// `ml@helper-idle-exit-minutes`: the helper is stopped this long after its last session and call, once it holds
    /// no loaded model; 0 never.
    pub helper_idle_exit_minutes: u64,
    /// `ml@map-weights`: a GGUF's CPU tensors mapped from the file rather than copied (on Unix); off for model files on
    /// a network filesystem.
    pub map_weights: bool,
    /// The runtime's `tmp/ml-helper`, which large samples cross through.
    pub spill: PathBuf,
    /// A setting that keeps the engine from starting (an `isolation` that does not read): local models answer
    /// `notBuiltIn` naming it.
    pub refusal: Option<String>,
}

impl MlSettings {
    /// The settings in `runtime`, each attribute's text from `attr` (empty when the conf has none: its default). A value
    /// that does not read is logged and its default used, except where that would open something: an `enabled` that is
    /// not a boolean is off, a `download` or `download-endpoint` that does not read is a `download` of `never`, and an
    /// `isolation` that does not read keeps the engine from starting ([`MlSettings::refusal`]).
    pub fn read(runtime: &Path, attr: impl Fn(&str) -> String) -> MlSettings {
        let text = |name: &str| attr(name).trim().to_string();
        let number = |name: &str, default: u64| -> u64 {
            let value = text(name);
            if value.is_empty() {
                return default;
            }
            value.parse().unwrap_or_else(|_| {
                tracing::error!("ml@{name} is {value:?}, not a whole number; {default} is used");
                default
            })
        };
        let path = |value: &str| {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                path
            } else {
                runtime.join(path)
            }
        };
        let location = text("models-location");
        let (download_endpoint, download_refusal) = match endpoint(&text("download-endpoint")) {
            Ok(endpoint) => (endpoint, None),
            Err(why) => {
                tracing::error!("{why}; ml@download never is used until it reads");
                (moqui_ml_meta::catalog::HUGGING_FACE.to_string(), Some(why))
            }
        };
        let download = match text("download").to_ascii_lowercase().as_str() {
            _ if download_refusal.is_some() => DownloadPolicy::Never,
            "" | "ask" => DownloadPolicy::Ask,
            "auto" => DownloadPolicy::Auto,
            "never" => DownloadPolicy::Never,
            other => {
                tracing::error!("ml@download is {other:?}: ask, auto or never; never is used until it reads");
                DownloadPolicy::Never
            }
        };
        let device_text = text("device");
        let device = if device_text.is_empty() {
            DeviceKind::Auto
        } else {
            DeviceKind::parse(&device_text).unwrap_or_else(|error| {
                tracing::error!("ml@device: {error}; cpu is used");
                DeviceKind::Cpu
            })
        };
        let mut refusal = None;
        let isolation = match text("isolation").as_str() {
            "" | "in-process" => Isolation::InProcess,
            "worker" => Isolation::Worker,
            other => {
                let why = format!(
                    "ml@isolation is {other:?}, which is not in-process (or worker, later), so the built-in engine does \
                     not start"
                );
                tracing::error!("{why}");
                refusal = Some(why);
                Isolation::InProcess
            }
        };
        let enabled_text = text("enabled");
        let enabled = match enabled_text.to_ascii_lowercase().as_str() {
            "" | "true" | "y" | "yes" => true,
            "false" | "n" | "no" => false,
            other => {
                tracing::error!(
                    "ml@enabled is {other:?}, not true or false; the built-in engine is off until it reads"
                );
                false
            }
        };
        let map_text = text("map-weights");
        let map_weights = match map_text.to_ascii_lowercase().as_str() {
            "" | "true" | "y" | "yes" => true,
            "false" | "n" | "no" => false,
            other => {
                tracing::error!("ml@map-weights is {other:?}, not true or false; true is used");
                true
            }
        };
        MlSettings {
            enabled,
            runtime: runtime.to_path_buf(),
            models_location: path(if location.is_empty() {
                DEFAULT_MODELS_LOCATION
            } else {
                &location
            }),
            model_roots: text("model-roots")
                .split(',')
                .map(str::trim)
                .filter(|root| !root.is_empty())
                .map(path)
                .collect(),
            download,
            download_endpoint,
            download_refusal,
            threads: usize::try_from(number("threads", 0)).unwrap_or(0),
            // `auto` (0) is the helper's to compute from its device (plans/archive/ML-Helper.md H-6)
            max_concurrent: if text("max-concurrent").eq_ignore_ascii_case("auto") {
                0
            } else {
                usize::try_from(number("max-concurrent", DEFAULT_MAX_CONCURRENT as u64))
                    .unwrap_or(DEFAULT_MAX_CONCURRENT)
                    .max(1)
            },
            max_memory_mb: number("max-memory-mb", 0),
            idle_unload_minutes: number("idle-unload-minutes", DEFAULT_IDLE_UNLOAD_MINUTES),
            call_timeout_seconds: number("call-timeout-seconds", DEFAULT_CALL_TIMEOUT_SECONDS)
                .max(MIN_CALL_TIMEOUT_SECONDS),
            parked_mb: number("parked-mb", moqui_ml_meta::catalog::DEFAULT_PARKED_MB),
            device,
            isolation,
            helper: match text("helper") {
                helper if helper.is_empty() => "auto".to_string(),
                helper => helper,
            },
            helper_idle_exit_minutes: number("helper-idle-exit-minutes", DEFAULT_HELPER_IDLE_EXIT_MINUTES),
            map_weights,
            spill: runtime.join(HELPER_SPILL),
            refusal,
        }
    }

    /// `ml@helper-idle-exit-minutes` as a time, `None` for 0 (never).
    pub fn helper_idle_exit(&self) -> Option<Duration> {
        (self.helper_idle_exit_minutes > 0)
            .then(|| Duration::from_secs(self.helper_idle_exit_minutes.saturating_mul(60)))
    }

    /// The settings of `factory`'s merged conf.
    pub fn of_factory(factory: &ExecutionContextFactory) -> MlSettings {
        MlSettings::read(factory.runtime_dir(), |name| factory.conf_setting("ml", name))
    }

    /// The engine's configuration: these settings over the engine's own defaults for what has no conf attribute.
    pub fn engine_config(&self) -> EngineConfig {
        EngineConfig {
            enabled: self.enabled,
            models_location: self.models_location.clone(),
            model_roots: self.model_roots.clone(),
            download: self.download,
            threads: self.threads,
            max_concurrent: self.max_concurrent,
            max_memory_mb: self.max_memory_mb,
            idle_unload_minutes: self.idle_unload_minutes,
            call_timeout: Duration::from_secs(self.call_timeout_seconds),
            device: self.device,
            isolation: self.isolation,
            map_weights: self.map_weights,
            ..EngineConfig::default()
        }
    }

    /// The store at `ml@models-location`, with `ml@model-roots`.
    pub fn store(&self) -> Store {
        Store::new(self.models_location.clone(), self.model_roots.clone())
    }

    /// `ml@download` as the conf writes it.
    pub fn download_name(&self) -> &'static str {
        download_name(self.download)
    }

    /// The mirror `ml@download-endpoint` names; none for Hugging Face.
    pub fn download_mirror(&self) -> Option<&str> {
        (self.download_endpoint != moqui_ml_meta::catalog::HUGGING_FACE).then_some(self.download_endpoint.as_str())
    }

    /// `ml@download` for a line that says how the server is set: `ask`, `ask from https://mirror.example`, or `never` and
    /// why when the endpoint does not read.
    pub fn download_text(&self) -> String {
        let name = self.download_name();
        match (&self.download_refusal, self.download_mirror()) {
            (Some(why), _) => format!("{name}, since {why}"),
            (None, Some(mirror)) => format!("{name} from {mirror}"),
            (None, None) => name.to_string(),
        }
    }
}

/// `ml@download-endpoint` as the files' URLs begin with it, with no slash at its end; empty is Hugging Face. An error
/// for anything but `https://`, a host and maybe a path. A user and password in it are refused too: the conf is shown
/// to administrators and scripts, and a download sends no credentials.
fn endpoint(value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Ok(moqui_ml_meta::catalog::HUGGING_FACE.to_string());
    }
    let endpoint = value.trim_end_matches('/');
    let reads = endpoint.starts_with("https://")
        && !endpoint.contains(['@', '?', '#'])
        && moqui_lib::net::url_parts(endpoint).is_some_and(|parts| parts.host.is_some());
    if reads {
        return Ok(endpoint.to_string());
    }
    // what stands before an @ may be a password
    let shown = if value.contains('@') {
        String::new()
    } else {
        format!(" ({value:?})")
    };
    Err(format!(
        "ml@download-endpoint{shown} is not https://, a host and maybe a path, with no user, password or query"
    ))
}

/// Directories a test's files locations may be in (their scratch directories are under `/tmp` or a home's hidden
/// directory), for the checks of what may be one.
#[cfg(test)]
static TEST_ROOTS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Lets a test's files locations be in `dir` (resolved), whatever [`location::denied`] says of it.
#[cfg(test)]
pub(crate) fn allow_test_root(dir: &Path) {
    moqui_lib::sync::lock(&TEST_ROOTS).push(dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf()));
}

/// Whether `real` is let past [`location::denied`]: in a test, in one of its roots.
fn let_in(real: &Path) -> bool {
    #[cfg(test)]
    if moqui_lib::sync::lock(&TEST_ROOTS)
        .iter()
        .any(|root| real.starts_with(root))
    {
        return true;
    }
    let _ = real;
    false
}

/// `text`, a catalog model's own files location (`LlmLocalModel.filesLocation`), checked and resolved (symbolic links
/// followed) by moqui-ml-meta's [`location::check_files_location`], which the standalone helper's settings share: what
/// the store reads the model's files from and writes its download to, and the helper may read. It must be an absolute
/// path to an existing directory, and either in `models_location` (which the helper reads and the store writes
/// already) or not denied ([`location::denied`]: the system's trees, the temporary ones, the homes and the server
/// user's hidden ones), and not the runtime directory `runtime`, above it or in it other than in `models_location` (the
/// runtime's conf, database and `.env` stay out of the helper's reach). [`Store::check_files_use`] is what the store
/// needs of it besides.
///
/// # Errors
///
/// Why the location is refused, naming it.
pub fn check_files_location(text: &str, runtime: &Path, models_location: &Path) -> Result<PathBuf, String> {
    location::check_files_location(text, Some(runtime), models_location, &let_in)
}

/// Whether `dir` is a mount point ([`is_mount_point`]; in a test, also one it says is).
pub fn mount_point(dir: &Path) -> bool {
    #[cfg(test)]
    if moqui_lib::sync::lock(&TEST_MOUNTS).iter().any(|mount| mount == dir) {
        return true;
    }
    is_mount_point(dir)
}

/// Directories a test says are mount points.
#[cfg(test)]
static TEST_MOUNTS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Says (or with `false` no longer says) `dir` is a mount point, for a test.
#[cfg(test)]
pub(crate) fn set_test_mount(dir: &Path, mounted: bool) {
    let mut mounts = moqui_lib::sync::lock(&TEST_MOUNTS);
    mounts.retain(|mount| mount != dir);
    if mounted {
        mounts.push(dir.to_path_buf());
    }
}

/// [`check_files_location`] for catalog model `id` of `catalog` in `store`, with what the store needs of it
/// ([`Store::check_files_use`]: clear of the store's other models and of the other models' own locations), and its
/// disk: `mounted` `None` as it is set (whether it is a mount point now is recorded), `Some(was)` as a row is taken
/// (one that was a mount point when it was set is refused while nothing is mounted on it, an unmounted disk's empty
/// directory).
///
/// # Errors
///
/// Why the location is refused, naming it.
pub fn files_location_for(
    id: &str,
    text: &str,
    mounted: Option<bool>,
    runtime: &Path,
    store: &Store,
    catalog: &Catalog,
) -> Result<OwnLocation, String> {
    let real = check_files_location(text, runtime, store.location())?;
    let mount = mount_point(&real);
    location::own_location(id, real, mounted, mount, store, catalog)
}

/// `ask`, `auto` or `never`.
pub fn download_name(policy: DownloadPolicy) -> &'static str {
    match policy {
        DownloadPolicy::Ask => "ask",
        DownloadPolicy::Auto => "auto",
        DownloadPolicy::Never => "never",
    }
}

/// The components' model files: catalogs, scripts and script libraries, the framework's first.
#[derive(Debug, Clone)]
pub struct Sources {
    /// Each component's name and directory, the framework first, each directory once.
    components: Vec<(String, PathBuf)>,
    /// Where a component's `ml/` is copied when it has no files on disk.
    scratch: PathBuf,
}

impl Sources {
    /// The components `framework` and `components` (name and directory), with `scratch` for the scripts of a component
    /// built into the binary.
    pub fn new(framework: &Path, components: &[(String, PathBuf)], scratch: PathBuf) -> Sources {
        let mut list: Vec<(String, PathBuf)> = vec![("framework".to_string(), framework.to_path_buf())];
        for (name, dir) in components {
            if !list.iter().any(|(_, known)| known == dir) && !list.iter().any(|(known, _)| known == name) {
                list.push((name.clone(), dir.clone()));
            }
        }
        Sources {
            components: list,
            scratch,
        }
    }

    /// The factory's components.
    pub fn of_factory(factory: &ExecutionContextFactory) -> Sources {
        let components: Vec<(String, PathBuf)> = factory
            .components()
            .iter()
            .map(|component| (component.name.clone(), component.location.clone()))
            .collect();
        Sources::new(
            factory.framework_dir(),
            &components,
            factory.runtime_dir().join(SCRIPTS_SCRATCH),
        )
    }

    /// The component names and directories, the framework first.
    pub fn components(&self) -> &[(String, PathBuf)] {
        &self.components
    }

    /// Every component's `ml/catalog.json`, merged in order, with the defaults of `ml`'s settings (`parked-mb`) for
    /// the entries that set none and its Hugging Face files at `download-endpoint`. A file that does not read is logged
    /// and skipped; an entry that does not check, or repeats an id, is logged and skipped by the catalog.
    pub fn catalog(&self, ml: &MlSettings) -> Catalog {
        let mut catalog = Catalog::default();
        for (name, dir) in &self.components {
            let file = dir.join("ml").join("catalog.json");
            if !moqui_lib::vfs::is_file(&file) {
                continue;
            }
            let source = format!("component://{name}/ml/catalog.json");
            let added = moqui_lib::vfs::read_to_string(&file)
                .map_err(|error| error.to_string())
                .and_then(|text| catalog.add(&text, &source).map_err(|error| error.message));
            if let Err(message) = added {
                tracing::error!("the model catalog {source} was not read, and its models are left out: {message}");
            }
        }
        catalog.default_setting("parked_mb", &serde_json::json!(ml.parked_mb));
        catalog.download_endpoint(&ml.download_endpoint);
        catalog
    }

    /// Every component's `ml/` directory that exists, as a directory on disk (copied out for a component built into the
    /// binary), the framework's first: where `ec.ml.require` finds script libraries.
    pub fn lib_roots(&self) -> Vec<PathBuf> {
        self.components
            .iter()
            .filter_map(|(name, dir)| self.on_disk(name, &dir.join("ml")))
            .collect()
    }

    /// The file of a model script at `location`, `component://<component>/<path>`.
    ///
    /// # Errors
    ///
    /// A location that is not a component's, a path that leaves the component, or no such file.
    pub fn script(&self, location: &str) -> Result<PathBuf, String> {
        let rest = location
            .strip_prefix("component://")
            .ok_or_else(|| format!("the script {location} is not a component:// location"))?;
        let (component, path) = rest
            .split_once('/')
            .ok_or_else(|| format!("the script {location} names no file in its component"))?;
        moqui_ml_meta::catalog::check_relative_path(path).map_err(|why| format!("the script {location}: {why}"))?;
        let (name, dir) = self
            .components
            .iter()
            .find(|(name, _)| name == component)
            .ok_or_else(|| format!("the script {location} is in component {component}, which is not loaded"))?;
        let file = dir.join(path);
        if file.is_file() {
            return Ok(file);
        }
        if !moqui_lib::vfs::is_file(&file) {
            return Err(format!("the script {location} is not there ({})", file.display()));
        }
        // built into the binary: its component's ml/ copied out, the script with it when it is there
        let ml = dir.join("ml");
        if let (Ok(inside), Some(copied)) = (file.strip_prefix(&ml), self.on_disk(name, &ml)) {
            let script = copied.join(inside);
            if script.is_file() {
                return Ok(script);
            }
        }
        let target = self.scratch.join(name).join(path);
        let _one = moqui_lib::sync::lock(&COPYING);
        copy_out(&file, &target).map_err(|why| format!("the script {location}: {why}"))?;
        Ok(target)
    }

    /// `dir` as a directory on disk: itself, or for one only in the runtime built into the binary a copy of its
    /// scripts in the scratch directory, named for their contents (`ml-<hash>`): a binary with other scripts gets a
    /// fresh directory, with nothing left of the old one in it. `None` when there is no such directory.
    fn on_disk(&self, component: &str, dir: &Path) -> Option<PathBuf> {
        if dir.is_dir() {
            return Some(dir.to_path_buf());
        }
        if !moqui_lib::vfs::is_dir(dir) {
            return None;
        }
        let _one = moqui_lib::sync::lock(&COPYING);
        let copied = (|| {
            let mut files = Vec::new();
            gather(dir, Path::new(""), &mut files)?;
            files.sort();
            let mut digest = Sha256::new();
            for (path, bytes) in &files {
                digest.update(path.to_string_lossy().as_bytes());
                digest.update([0u8]);
                digest.update((bytes.len() as u64).to_le_bytes());
                digest.update(bytes);
            }
            let hash: String = digest
                .finalize()
                .iter()
                .take(8)
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let target = self.scratch.join(component).join(format!("ml-{hash}"));
            if target.is_dir() {
                return Ok(target);
            }
            let temp = self
                .scratch
                .join(component)
                .join(format!(".ml-{hash}.{}.tmp", std::process::id()));
            let _ = std::fs::remove_dir_all(&temp);
            for (path, bytes) in &files {
                let file = temp.join(path);
                if let Some(parent) = file.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
                }
                std::fs::write(&file, bytes).map_err(|error| format!("{}: {error}", file.display()))?;
            }
            std::fs::create_dir_all(&temp).map_err(|error| format!("{}: {error}", temp.display()))?;
            if let Err(error) = std::fs::rename(&temp, &target) {
                let _ = std::fs::remove_dir_all(&temp);
                // another process made the same copy first
                if !target.is_dir() {
                    return Err(format!("{}: {error}", target.display()));
                }
            }
            Ok(target)
        })();
        match copied {
            Ok(target) => Some(target),
            Err(why) => {
                tracing::error!(
                    "the model scripts of component {component} were not copied out to {}, so they are left out: {why}",
                    self.scratch.join(component).display()
                );
                None
            }
        }
    }
}

/// One copy of scripts out of the runtime built into the binary at a time.
static COPYING: Mutex<()> = Mutex::new(());

/// The scripts and their data (`.js`, `.json`, `.txt`) under `dir` (read through the runtime's files), by path
/// relative to it.
fn gather(dir: &Path, relative: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<(), String> {
    for entry in moqui_lib::vfs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))? {
        let name = entry.file_name();
        let path = relative.join(&name);
        if entry.is_dir() {
            gather(&entry.path(), &path, files)?;
        } else if Path::new(&name)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| matches!(ext, "js" | "json" | "txt"))
        {
            let bytes = moqui_lib::vfs::read(entry.path()).map_err(|error| format!("{}: {error}", path.display()))?;
            files.push((path, bytes));
        }
    }
    Ok(())
}

/// `from` (read through the runtime's files) into `to`, written to a temporary file and renamed into place.
fn copy_out(from: &Path, to: &Path) -> Result<(), String> {
    let bytes = moqui_lib::vfs::read(from).map_err(|error| format!("{}: {error}", from.display()))?;
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    if std::fs::read(to).is_ok_and(|have| have == bytes) {
        return Ok(());
    }
    let temp = to.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&temp, bytes).map_err(|error| format!("{}: {error}", temp.display()))?;
    std::fs::rename(&temp, to).map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        format!("{}: {error}", to.display())
    })
}

/// A download that brings no byte for this long is stopped (and resumes at the next fetch).
pub const STALL: Duration = download::STALL;

/// The store's downloads over the server's outbound HTTP client ([`moqui_core::outbound::open_with_abort`]):
/// moqui-ml-meta's [`Download`], which the standalone helper's `pull` shares, on [`Outbound`]. A stream per file, stopped
/// when no byte comes for [`STALL`] or when its stop flag is set (the engine's shutdown, [`HttpFetch::stopped_by`]),
/// and then the connection is closed. It runs on a thread with no trace context of a request, so no `traceparent` goes
/// to the model's host.
pub type HttpFetch = Download<Outbound>;

/// The server's outbound HTTP client as a download's transport: no redirect followed (the download follows them, https
/// only), internal addresses refused on a production instance ([`moqui_core::outbound::deny_private_network`]), stopped
/// by the download's abort.
#[derive(Debug, Clone, Copy, Default)]
pub struct Outbound;

impl Transport for Outbound {
    fn get(&self, get: Get) -> Result<Answer, String> {
        use moqui_core::outbound::{self, Method, OpenRequest};
        let abort = get.abort;
        let response = outbound::open_with_abort(
            OpenRequest {
                method: Method::Get,
                url: get.url,
                headers: get.headers,
                body: None,
                timeout: Some(get.timeout),
                follow_redirects: false,
                deny_internal: outbound::deny_private_network(""),
                connect_timeout: None,
            },
            Some(&Abort::new(move || abort())),
        )
        .map_err(|error| error.to_string())?;
        Ok(Answer {
            status: response.status,
            headers: response.headers,
            reader: response.reader,
        })
    }

    fn redacted(&self, url: &str) -> String {
        moqui_core::outbound::redacted(url)
    }

    fn reason(&self, status: u16) -> &'static str {
        moqui_core::outbound::reason_phrase(status)
    }
}

#[cfg(test)]
#[path = "models_tests.rs"]
mod tests;
