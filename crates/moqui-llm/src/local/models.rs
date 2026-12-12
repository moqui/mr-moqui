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
//!   and [`files_location_for`] before the store reads and writes it and the helper may read it.
//! - **Downloads** go through [`moqui_core::outbound::open_with_abort`], one file at a time as a stream, resumed with a
//!   `Range` request (a `206` whose `Content-Range` starts elsewhere is asked again for the whole file); a redirect
//!   (Hugging Face's to its CDN) is followed by hand, https only, at most five, with no header that could identify the
//!   server. A download that brings no byte for [`STALL`], or whose stop flag is set, is closed at once. Internal
//!   addresses are refused on a production instance, as a stored row's are
//!   ([`moqui_core::outbound::deny_private_network`]).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::sync::Abort;
use sha2::{Digest, Sha256};

/// The engine's catalog, store, need and hardware detection (no candle), and the helper protocol's types, for the host
/// (`moqui models`) and its tests.
pub use moqui_ml_meta;
pub use moqui_ml_proto;

use moqui_ml_meta::catalog::Catalog;
use moqui_ml_meta::device::DeviceKind;
use moqui_ml_meta::store::{is_mount_point, Fetch, OwnLocation, Sink, Store};
use moqui_ml_proto::types::{DownloadPolicy, EngineConfig, Isolation, TensorEngine as Engine};

use moqui_core::context::ExecutionContextFactory;

/// The default of `ml@max-concurrent` (MoquiDefaultConf.xml has the same).
pub const DEFAULT_MAX_CONCURRENT: usize = 4;
/// The default of `ml@idle-unload-minutes` (MoquiDefaultConf.xml has the same).
pub const DEFAULT_IDLE_UNLOAD_MINUTES: u64 = 30;
/// The default of `ml@models-location`, relative to the runtime directory.
pub const DEFAULT_MODELS_LOCATION: &str = "models";
/// Where the scripts of a component with no files on disk are copied to, in the runtime directory.
pub const SCRIPTS_SCRATCH: &str = "tmp/ml-scripts";
/// The default of `ml@helper-idle-exit-minutes` (MoquiDefaultConf.xml has the same).
pub const DEFAULT_HELPER_IDLE_EXIT_MINUTES: u64 = 30;
/// The directory samples past a frame's payload limit cross to and from the helper through, in the runtime directory.
pub const HELPER_SPILL: &str = "tmp/ml-helper";

/// The `ml` conf element: `<ml enabled models-location model-roots download threads max-concurrent max-memory-mb
/// idle-unload-minutes engine device isolation helper helper-idle-exit-minutes/>`.
#[derive(Debug, Clone)]
pub struct MlSettings {
    pub enabled: bool,
    /// The runtime directory the settings were read in.
    pub runtime: PathBuf,
    /// Resolved against the runtime directory.
    pub models_location: PathBuf,
    pub model_roots: Vec<PathBuf>,
    pub download: DownloadPolicy,
    pub threads: usize,
    pub max_concurrent: usize,
    pub max_memory_mb: u64,
    pub idle_unload_minutes: u64,
    /// `ml@engine`: `auto` (the default: each session on the engine its device needs, plans/archive/ML-Helper.md H7) is
    /// candle with `per_device`; `candle` or `burn` (plans/ML-Burn-Engine.md §2) every session on it.
    pub engine: Engine,
    /// `ml@engine` `auto`.
    pub per_device: bool,
    pub device: DeviceKind,
    pub isolation: Isolation,
    /// `ml@helper`: `auto` (a GPU helper whose GPU works, else the CPU helper), or a program's name or path
    /// (plans/archive/ML-Helper.md §2.1).
    pub helper: String,
    /// `ml@helper-idle-exit-minutes`: the helper is stopped this long after its last session and call; 0 never.
    pub helper_idle_exit_minutes: u64,
    /// The runtime's `tmp/ml-helper`, which large samples cross through.
    pub spill: PathBuf,
    /// A setting that keeps the engine from starting (an `isolation` that does not read): local models answer
    /// `notBuiltIn` naming it.
    pub refusal: Option<String>,
}

impl MlSettings {
    /// The settings in `runtime`, each attribute's text from `attr` (empty when the conf has none: its default). A value
    /// that does not read is logged and its default used, except where that would open something: an `enabled` that is
    /// not a boolean is off, a `download` that does not read is `never`, and an `isolation` that does not read keeps
    /// the engine from starting ([`MlSettings::refusal`]).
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
        let download = match text("download").to_ascii_lowercase().as_str() {
            "" | "ask" => DownloadPolicy::Ask,
            "auto" => DownloadPolicy::Auto,
            "never" => DownloadPolicy::Never,
            other => {
                tracing::error!("ml@download is {other:?}: ask, auto or never; never is used until it reads");
                DownloadPolicy::Never
            }
        };
        let engine_text = text("engine");
        // whether the helper was built with it is the helper's to say: a session there fails naming it
        let (engine, per_device) = if engine_text.is_empty() || engine_text.eq_ignore_ascii_case("auto") {
            (Engine::Candle, true)
        } else {
            Engine::parse(&engine_text).map_or_else(
                |error| {
                    tracing::error!("ml@engine: {error} (or auto); auto is used");
                    (Engine::Candle, true)
                },
                |engine| (engine, false),
            )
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
            engine,
            per_device,
            device,
            isolation,
            helper: match text("helper") {
                helper if helper.is_empty() => "auto".to_string(),
                helper => helper,
            },
            helper_idle_exit_minutes: number("helper-idle-exit-minutes", DEFAULT_HELPER_IDLE_EXIT_MINUTES),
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
            engine: self.engine,
            per_device: self.per_device,
            device: self.device,
            isolation: self.isolation,
            ..EngineConfig::default()
        }
    }

    /// `ml@engine` as the conf writes it: `auto`, `candle` or `burn`.
    pub fn engine_name(&self) -> &'static str {
        if self.per_device {
            "auto"
        } else {
            self.engine.name()
        }
    }

    /// `ml@engine` as the helper's choice reads it (`ml@helper` `auto`).
    pub fn engine_choice(&self) -> super::remote::EngineChoice {
        super::remote::EngineChoice {
            engine: self.engine,
            per_device: self.per_device,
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
}

/// The system's own trees, and the shared and temporary ones, a catalog model's files location may be neither in nor
/// above: Linux's and macOS's (whose `/etc`, `/var` and `/tmp` are under `/private`). `/var` is [`VAR_ALLOWED`]'s.
const SYSTEM_TREES: &[&str] = &[
    "/etc",
    "/proc",
    "/sys",
    "/dev",
    "/boot",
    "/run",
    "/usr",
    "/bin",
    "/sbin",
    "/root",
    "/tmp",
    "/private/etc",
    "/private/var",
    "/private/tmp",
    "/System",
    "/Library",
];

/// What of `/var` may hold a files location: an ostree system's homes and mounts (where its `/home`, `/mnt`, `/srv`,
/// `/opt` and `/media` lead), and each only where `/<name>` does lead there (elsewhere `/var/opt` holds GitLab's
/// secrets or SQL Server's data). Nothing else there may (`/var` itself, its system trees, and an ostree system's
/// `/var/roothome` and `/var/usrlocal`, which are its `/root` and `/usr/local`).
const VAR_ALLOWED: &[&str] = &["home", "mnt", "srv", "opt", "media"];

/// The system's library directories at the top of the file system.
const SYSTEM_LIBS: &[&str] = &["lib", "lib32", "lib64", "libx32"];

/// The directories of the users' homes (an ostree system's `/home` leads to `/var/home`).
const HOMES: &[&str] = &["/home", "/Users", "/var/home"];

/// Why `real`, a resolved directory, may not be a files location the helper reads and the store writes: `/`, a system
/// tree or one above it, `/var` but for [`VAR_ALLOWED`], a library directory, the homes' directory or a user's home
/// itself, a hidden directory anywhere under the homes (`~/.ssh`, `/home/.ecryptfs`) or a macOS user's `~/Library`,
/// and the same of `home` (the server's user's) when it is elsewhere, or one above it. `None` when it may.
fn denied(real: &Path, home: Option<&Path>) -> Option<String> {
    denied_with(real, home, &|name| {
        Path::new("/")
            .join(name)
            .canonicalize()
            .is_ok_and(|led| led == Path::new("/var").join(name))
    })
}

/// [`denied`], with `leads_to_var` saying whether `/<name>` leads to `/var/<name>` (an ostree system).
fn denied_with(real: &Path, home: Option<&Path>, leads_to_var: &dyn Fn(&str) -> bool) -> Option<String> {
    if real.parent().is_none() {
        return Some("is the whole file system".to_string());
    }
    if let Some(tree) = SYSTEM_TREES
        .iter()
        .map(Path::new)
        .find(|tree| real.starts_with(tree) || tree.starts_with(real))
    {
        return Some(format!("is in or holds the system's {}", tree.display()));
    }
    if let Ok(inside) = real.strip_prefix("/var") {
        let first = inside
            .components()
            .next()
            .map(|part| part.as_os_str().to_string_lossy().to_string());
        if !first
            .as_deref()
            .is_some_and(|first| VAR_ALLOWED.contains(&first) && leads_to_var(first))
        {
            return Some(
                "is in or holds the system's /var (of it only an ostree system's home, mnt, srv, opt and media, where \
                 /home, /mnt, /srv, /opt and /media lead, may)"
                    .to_string(),
            );
        }
    }
    let top = real
        .components()
        .nth(1)
        .map(|top| top.as_os_str().to_string_lossy().to_string());
    if top.as_deref().is_some_and(|top| SYSTEM_LIBS.contains(&top)) {
        return Some("is in the system's libraries".to_string());
    }
    let hidden = |inside: &Path| {
        inside
            .components()
            .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
    };
    for homes in HOMES.iter().map(Path::new) {
        if homes.starts_with(real) {
            return Some(format!(
                "is or holds all the users' home directories ({})",
                homes.display()
            ));
        }
        let Ok(inside) = real.strip_prefix(homes) else {
            continue;
        };
        // a hidden directory anywhere below the homes' directory (a user's `.ssh`, `/home/.ecryptfs`)
        if hidden(inside) {
            return Some("is in a hidden directory of the users' home directories".to_string());
        }
        let mut parts = inside.components();
        let user = parts.next();
        let below: PathBuf = parts.collect();
        if below.as_os_str().is_empty() {
            return Some("is a user's home directory".to_string());
        }
        if homes == Path::new("/Users") && below.starts_with("Library") {
            return Some(format!(
                "is in the Library of {}",
                user.map(|user| user.as_os_str().to_string_lossy().to_string())
                    .unwrap_or_default()
            ));
        }
    }
    if let Some(home) = home.filter(|home| home.parent().is_some()) {
        if home.starts_with(real) {
            return Some(format!(
                "is the server user's home directory {} or holds it",
                home.display()
            ));
        }
        if real.strip_prefix(home).is_ok_and(hidden) {
            return Some(format!(
                "is in a hidden directory of the server user's home directory {}",
                home.display()
            ));
        }
    }
    None
}

/// The server's user's home directory, resolved.
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .map(|home| home.canonicalize().unwrap_or(home))
}

/// Directories a test's files locations may be in (their scratch directories are under `/tmp` or a home's hidden
/// directory), for the checks of what may be one.
#[cfg(test)]
static TEST_ROOTS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Lets a test's files locations be in `dir` (resolved), whatever [`denied`] says of it.
#[cfg(test)]
pub(crate) fn allow_test_root(dir: &Path) {
    moqui_lib::sync::lock(&TEST_ROOTS).push(dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf()));
}

/// `text`, a catalog model's own files location (`LlmLocalModel.filesLocation`), checked and resolved (symbolic links
/// followed): what the store reads the model's files from and writes its download to, and the helper may read. It must
/// be an absolute path to an existing directory, and either in `models_location` (which the helper reads and the store
/// writes already) or not denied ([`denied`]: the system's trees, the temporary ones, the homes and the server user's
/// hidden ones), and not the runtime directory `runtime`, above it or in it other than in `models_location` (the
/// runtime's conf, database and `.env` stay out of the helper's reach). [`Store::check_files_use`] is what the store
/// needs of it besides.
///
/// # Errors
///
/// Why the location is refused, naming it.
pub fn check_files_location(text: &str, runtime: &Path, models_location: &Path) -> Result<PathBuf, String> {
    let text = text.trim();
    let given = Path::new(text);
    if !given.is_absolute() {
        return Err(format!("the files location {text:?} is not an absolute path"));
    }
    let real = given
        .canonicalize()
        .map_err(|error| format!("the files location {text} is not there: {error}"))?;
    if !real.is_dir() {
        return Err(format!("the files location {text} is not a directory"));
    }
    let shown = if real == given {
        text.to_string()
    } else {
        format!("{text} ({})", real.display())
    };
    let runtime = runtime.canonicalize().unwrap_or_else(|_| runtime.to_path_buf());
    let models = models_location
        .canonicalize()
        .unwrap_or_else(|_| models_location.to_path_buf());
    let in_models = real.starts_with(&models) && real != models;
    #[cfg(test)]
    let in_models = in_models
        || moqui_lib::sync::lock(&TEST_ROOTS)
            .iter()
            .any(|root| real.starts_with(root));
    if real.parent().is_none() {
        return Err(format!("the files location {shown} is the whole file system"));
    }
    if runtime.starts_with(&real) || (real.starts_with(&runtime) && !real.starts_with(&models)) {
        return Err(format!(
            "the files location {shown} is the runtime directory {}, holds it or is in it outside {}: its conf, \
             database and .env stay out of the model helper's reach",
            runtime.display(),
            models.display()
        ));
    }
    if !in_models {
        if let Some(why) = denied(&real, home_dir().as_deref()) {
            return Err(format!("the files location {shown} {why}"));
        }
    }
    Ok(real)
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
    store.check_files_use(id, &real, |other| catalog.get(other).is_some())?;
    let mount = mount_point(&real);
    if mounted == Some(true) && !mount {
        return Err(format!(
            "the files location {} was another disk's mount point when it was set, and nothing is mounted on it now",
            real.display()
        ));
    }
    Ok(OwnLocation {
        dir: real,
        mount: mounted.unwrap_or(mount),
    })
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

    /// Every component's `ml/catalog.json`, merged in order. A file that does not read is logged and skipped; an entry
    /// that does not check, or repeats an id, is logged and skipped by the catalog.
    pub fn catalog(&self) -> Catalog {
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

/// The most redirects a download follows.
const MAX_REDIRECTS: usize = 5;
/// The longest one file's download may take; a fetch stopped by it resumes where it stopped.
const FILE_TIMEOUT: Duration = Duration::from_secs(6 * 3600);
/// A download that brings no byte for this long is stopped (and resumes at the next fetch).
pub const STALL: Duration = Duration::from_secs(60);

/// The store's downloads over the server's outbound HTTP client ([`moqui_core::outbound::open_with_abort`]): a
/// stream per file, stopped when no byte comes for [`HttpFetch::stall`] or when its stop flag is set (the engine's
/// shutdown), and then the connection is closed. It runs on a thread with no trace context of a request, so no
/// `traceparent` goes to the model's host.
#[derive(Debug, Clone)]
pub struct HttpFetch {
    stop: Option<Arc<AtomicBool>>,
    stall: Duration,
}

impl Default for HttpFetch {
    fn default() -> Self {
        HttpFetch {
            stop: None,
            stall: STALL,
        }
    }
}

impl HttpFetch {
    /// A fetch that stops once `stop` is set.
    pub fn stopped_by(stop: Arc<AtomicBool>) -> HttpFetch {
        HttpFetch {
            stop: Some(stop),
            ..HttpFetch::default()
        }
    }
}

/// When a download is stopped: its stop flag, or no byte since `last` for `stall`.
fn download_abort(stop: Option<Arc<AtomicBool>>, stall: Duration, last: Arc<Mutex<Instant>>) -> Abort {
    Abort::new(move || {
        stop.as_ref().is_some_and(|stop| stop.load(Ordering::SeqCst)) || moqui_lib::sync::lock(&last).elapsed() >= stall
    })
}

/// The first byte of a `Content-Range: bytes <first>-<last>/<size>`.
fn range_start(headers: &[(String, String)]) -> Option<u64> {
    let value = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-range"))
        .map(|(_, value)| value.trim())?;
    value.strip_prefix("bytes ")?.split('-').next()?.trim().parse().ok()
}

impl Fetch for HttpFetch {
    fn get(&self, url: &str, offset: u64, sink: &mut dyn Sink) -> Result<(), String> {
        use moqui_core::outbound::{self, Method, OpenRequest};
        let mut at = url.to_string();
        let mut offset = offset;
        let deny_internal = outbound::deny_private_network("");
        let last = Arc::new(Mutex::new(Instant::now()));
        let abort = download_abort(self.stop.clone(), self.stall, Arc::clone(&last));
        let why = |what: String| {
            if self.stop.as_ref().is_some_and(|stop| stop.load(Ordering::SeqCst)) {
                format!("{what}: the download was stopped (the engine stopped)")
            } else if moqui_lib::sync::lock(&last).elapsed() >= self.stall {
                format!(
                    "{what}: no data came for {} s; fetch again to resume",
                    self.stall.as_secs()
                )
            } else {
                what
            }
        };
        for _ in 0..=MAX_REDIRECTS + 1 {
            if !at.starts_with("https://") {
                return Err(format!("{} is not https", outbound::redacted(&at)));
            }
            let mut headers = Vec::new();
            if offset > 0 {
                headers.push(("Range".to_string(), format!("bytes={offset}-")));
            }
            *moqui_lib::sync::lock(&last) = Instant::now();
            let response = outbound::open_with_abort(
                OpenRequest {
                    method: Method::Get,
                    url: at.clone(),
                    headers,
                    body: None,
                    timeout: Some(FILE_TIMEOUT),
                    follow_redirects: false,
                    deny_internal,
                },
                Some(&abort),
            )
            .map_err(|error| why(error.to_string()))?;
            match response.status {
                206 if range_start(&response.headers) != Some(offset) => {
                    // a range other than the one asked for: ask again for the whole file
                    offset = 0;
                }
                200 | 206 => {
                    sink.begin(if response.status == 206 { offset } else { 0 })
                        .map_err(|error| error.to_string())?;
                    let mut reader = response.reader;
                    let mut buffer = vec![0u8; 256 * 1024];
                    loop {
                        let read = reader
                            .read(&mut buffer)
                            .map_err(|error| why(format!("{} stopped: {error}", outbound::redacted(&at))))?;
                        if read == 0 {
                            return Ok(());
                        }
                        *moqui_lib::sync::lock(&last) = Instant::now();
                        sink.write(&buffer[..read]).map_err(|error| error.to_string())?;
                    }
                }
                301 | 302 | 303 | 307 | 308 => {
                    let location = response
                        .headers
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case("location"))
                        .map(|(_, value)| value.trim().to_string())
                        .ok_or_else(|| format!("{} redirected with no Location", outbound::redacted(&at)))?;
                    at = joined(&at, &location)?;
                }
                status => {
                    return Err(format!(
                        "{} answered {status} {}",
                        outbound::redacted(&at),
                        outbound::reason_phrase(status)
                    ))
                }
            }
        }
        Err(format!(
            "{} redirected more than {MAX_REDIRECTS} times",
            outbound::redacted(url)
        ))
    }
}

/// A redirect's `Location` against the URL it came from.
fn joined(base: &str, location: &str) -> Result<String, String> {
    let base = url::Url::parse(base).map_err(|error| format!("{base}: {error}"))?;
    base.join(location)
        .map(String::from)
        .map_err(|error| format!("the redirect to {location}: {error}"))
}

#[cfg(test)]
#[path = "models_tests.rs"]
mod tests;
