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

//! The Built-in page's services that need the engine (plans/archive/Machine-Learning.md §2.4, D13; the `ml` feature):
//! the page's lists, a model added from disk and its confirmed script, Download, Remove, Load and Unload. The catalog,
//! the store and the settings are the running engine's, else read from the factory as `moqui models` reads them, so the
//! page shows the hardware, the catalog and the store when the engine is off; the fit mark is then the same check
//! against the free memory with nothing loaded.

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use moqui_ml_meta::catalog::{Catalog, CatalogEntry, Mode};
use moqui_ml_meta::device::DeviceKind;
use moqui_ml_meta::hardware::{self, Hardware};
use moqui_ml_meta::store::{Status, Store};
use moqui_ml_proto::types::{Aside, Fit, FitReport, LoadedModel};

use super::{add_error, EntityFacade, ExecutionContext, LocalModelRow, Value};
use super::{
    count, current_user, disable_authz, ensure_model, forget, local_endpoint, map, model_conf_for, opt, out, permitted,
    registry, size_text, text, valid_hand_id, Out, Parameters, ADMIN_CALL, FEATURES, ML_MODEL_ADMIN,
};
use crate::local::engine::{self, own_script_path, BuiltIn, FetchState};
use crate::local::models::{files_location_for, MlSettings, Sources};
use crate::local::remote;
use crate::local::{rows, with_permit, Call};

/// The engine's catalog, store and settings: the running engine's, else the factory's.
pub(crate) struct Here {
    pub settings: MlSettings,
    pub sources: Sources,
    pub catalog: Catalog,
    pub store: Store,
    pub engine: Result<Arc<BuiltIn>, String>,
    /// One reading for this service call's estimates. On macOS each reading runs vm_stat.
    memory: OnceCell<hardware::Memory>,
}

impl Here {
    pub(crate) fn of_current() -> Option<Here> {
        ExecutionContext::with_current(|ec| {
            let factory = ec.factory();
            let settings = MlSettings::of_factory(factory);
            match engine::active() {
                Ok(engine) => Here {
                    catalog: engine.catalog().clone(),
                    store: engine.store().clone(),
                    sources: engine.sources().clone(),
                    settings,
                    engine: Ok(engine),
                    memory: OnceCell::new(),
                },
                Err(why) => {
                    let sources = Sources::of_factory(factory);
                    let catalog = sources.catalog(&settings);
                    // the catalog models' own files locations, checked as the engine checks them
                    let store = settings.store();
                    let rows = factory.entity().map(|entity| rows::list(&entity)).transpose();
                    for row in rows.ok().flatten().unwrap_or_default() {
                        let Some(location) = row.files_location.as_deref().filter(|_| !row.is_hand()) else {
                            continue;
                        };
                        if let Some(entry) = catalog.get(&row.id) {
                            let checked = files_location_for(
                                &row.id,
                                location,
                                row.files_mounted,
                                &settings.runtime,
                                &store,
                                &catalog,
                            );
                            if row.files_in_place {
                                store.set_files_in_place(entry, Some(checked));
                            } else {
                                store.set_files_location(entry, Some(checked));
                            }
                        }
                    }
                    Here {
                        catalog,
                        store,
                        sources,
                        settings,
                        engine: Err(why),
                        memory: OnceCell::new(),
                    }
                }
            }
        })
    }

    pub(super) fn memory(&self) -> hardware::Memory {
        *self.memory.get_or_init(hardware::memory)
    }

    /// The fit of `name` and where (its budget, plans/archive/ML-Helper.md H-6), or none (its files cannot be
    /// measured).
    pub(crate) fn fit_of(&self, name: &str, row: Option<&LocalModelRow>) -> Option<FitReport> {
        if let Ok(engine) = &self.engine {
            return engine.fit_report_with(name, || self.memory());
        }
        // as the engine would: the row's device, dtype and working memory (on the CPU: no helper has said what GPUs
        // it has)
        let device = self.settings.device;
        let need = engine::need_for(&self.store, &self.catalog, name, row, &|kind| {
            remote::held_on(kind.unwrap_or(device), None)
        })?;
        let memory = self.memory();
        Some(FitReport {
            fit: remote::fit_unloaded(&self.settings.engine_config(), &need, memory),
            device: None,
            need,
            free: memory.available_bytes,
            total: memory.total_bytes,
            note: None,
            plan: None,
        })
    }

    /// Where a catalog model's files are read from, for the page: its own files location, the store's directory, or
    /// nowhere when its location is refused (and why).
    fn files_text(&self, id: &str) -> String {
        if let Some(own) = self.store.files_location(id) {
            if self.store.is_in_place(id) {
                return format!("{} (used in place, read-only)", own.display());
            }
            return format!("{} (its own location)", own.display());
        }
        if let Some(why) = self.store.files_refused(id) {
            return format!("nowhere: it cannot be used until its files location is put right or cleared ({why})");
        }
        format!("{} (the store)", self.store.location().join(id).display())
    }

    /// What a catalog model's family says on the page: the family, and where its sessions last opened: the GPUs that
    /// hold it while it is `loaded`.
    fn family_text(&self, entry: &CatalogEntry, loaded: Option<&LoadedModel>) -> String {
        let Some(family) = &entry.family else {
            return String::new();
        };
        let resolved = self.engine.as_ref().ok().and_then(|engine| engine.resolution(family));
        match resolved {
            Some(resolved) if resolved.model == entry.id => {
                let fell_back = resolved
                    .fallback
                    .map(|why| format!("; fell back: {why}"))
                    .unwrap_or_default();
                let on = sessions_on(resolved.device, self.settings.device, loaded);
                format!("family {family}, its sessions on {on}{fell_back}")
            }
            Some(resolved) => format!("family {family}, its sessions on {}", resolved.model),
            None => format!("family {family}"),
        }
    }

    /// The hardware report: with what the engine's helper said of itself, once one did.
    fn hardware(&self) -> Hardware {
        let hello = self.engine.as_ref().ok().and_then(|engine| engine.engine().hello());
        remote::hardware_of(hello.as_ref())
    }
}

/// `cpu`, `metal`, `metal:1`, `cuda`, `cuda:1`, `vulkan`, `vulkan:1` or `auto`.
pub(crate) fn device_name(kind: DeviceKind) -> String {
    match kind {
        DeviceKind::Cpu => "cpu".to_string(),
        DeviceKind::Metal(0) => "metal".to_string(),
        DeviceKind::Metal(n) => format!("metal:{n}"),
        DeviceKind::Cuda(0) => "cuda".to_string(),
        DeviceKind::Cuda(n) => format!("cuda:{n}"),
        DeviceKind::Vulkan(0) => "vulkan".to_string(),
        DeviceKind::Vulkan(n) => format!("vulkan:{n}"),
        DeviceKind::Auto => "auto".to_string(),
    }
}

/// The fit mark's fields: `fit` (`fits`, `tight`, `too-large` or empty), its label, its color and its budget's text
/// (`fitText`: where it would load, what it needs there and what is free).
pub(super) fn fit_fields(report: Option<&FitReport>) -> [(&'static str, Value); 4] {
    let text = report.map_or_else(String::new, |report| {
        let place = report
            .device
            .as_ref()
            .map_or_else(|| "in memory".to_string(), |device| format!("on {device}"));
        let free = match (report.free, report.total) {
            (Some(free), Some(total)) => format!(", {} of {} free", size_text(free), size_text(total)),
            (Some(free), None) => format!(", {} free", size_text(free)),
            _ => String::new(),
        };
        let note = report
            .note
            .as_ref()
            .map_or_else(String::new, |note| format!(" ({note})"));
        format!("{place}: needs {}{free}{note}", size_text(report.need.total()))
    });
    let (key, label, color) = match report.map(|report| report.fit) {
        Some(Fit::Fits) => ("fits", "Fits", "positive"),
        Some(Fit::Tight) => ("tight", "Tight", "warning"),
        Some(Fit::TooLarge) => ("too-large", "Too large", "negative"),
        None => ("", "Unknown", "grey"),
    };
    [
        ("fit", Value::string(key)),
        ("fitLabel", Value::string(label)),
        ("fitColor", Value::string(color)),
        ("fitText", Value::string(text)),
    ]
}

/// What the page shows of each model besides its own fields.
struct Shared {
    device: String,
    loaded: HashMap<String, LoadedModel>,
    features: HashMap<String, Vec<String>>,
    speeds: HashMap<String, Vec<String>>,
}

impl Shared {
    fn of(&self, id: &str) -> Vec<(&'static str, Value)> {
        let loaded = self.loaded.get(id);
        vec![
            ("loaded", Value::Bool(loaded.is_some())),
            (
                "loadedLabel",
                Value::string(if loaded.is_some() { "Loaded" } else { "Not loaded" }),
            ),
            ("memoryText", opt(loaded.map(held_text))),
            (
                "asideText",
                opt(loaded.and_then(|model| model.aside.as_ref()).map(aside_text)),
            ),
            (
                "featuresText",
                Value::string(self.features.get(id).map(|f| f.join(", ")).unwrap_or_default()),
            ),
            (
                "speedText",
                Value::string(self.speeds.get(id).map(|s| s.join("; ")).unwrap_or_default()),
            ),
            ("liveText", opt(live_text(id))),
            ("failureText", opt(super::super::engine::last_failure(id))),
        ]
    }
}

/// How the live conversations with model `id` keep up, one a line.
fn live_text(id: &str) -> Option<String> {
    let live = super::super::live::now().into_iter().filter(|(model, _)| model == id);
    let lines: Vec<String> = live.map(|(_, pace)| pace.text()).collect();
    (!lines.is_empty()).then(|| format!("In conversation: {}", lines.join("; ")))
}

/// Where a family's sessions are, opened last on `device`: the GPUs that hold the model while it is `loaded`, as under
/// `ml@device` `auto` the engine may have taken another with room; not loaded, no one GPU is named for it then.
pub(super) fn sessions_on(device: DeviceKind, ml_device: DeviceKind, loaded: Option<&LoadedModel>) -> String {
    let gpus: Vec<&str> = loaded
        .iter()
        .flat_map(|model| &model.gpus)
        .map(|gpu| gpu.device.as_str())
        .collect();
    match device {
        DeviceKind::Cpu => device.name(),
        _ if !gpus.is_empty() => gpus.join(" and "),
        _ if ml_device == DeviceKind::Auto => "a GPU".to_string(),
        _ => device.name(),
    }
}

/// What a loaded model holds, and where of it on GPUs: `17.1 GiB: 14.1 GiB on cuda:0, 2.0 GiB on cuda:1`.
pub(super) fn held_text(model: &LoadedModel) -> String {
    let gpus: Vec<String> = model
        .gpus
        .iter()
        .map(|gpu| format!("{} on {}", size_text(gpu.bytes), gpu.device))
        .collect();
    if gpus.is_empty() {
        return size_text(model.bytes);
    }
    format!("{}: {}", size_text(model.bytes), gpus.join(", "))
}

/// What a loaded model keeps in RAM for want of room on its GPUs, for which model, and what that costs its replies.
pub(super) fn aside_text(aside: &Aside) -> String {
    let why = match &aside.model {
        Some(model) => format!("to make room for {model}"),
        None => "for want of room on its GPU".to_string(),
    };
    let cost = match (aside.rate, aside.rate_before) {
        (Some(now), Some(before)) => format!("{now} tokens a second, {before} before"),
        _ => "its replies are slower for it".to_string(),
    };
    let (layers, of) = (aside.layers, aside.of);
    format!("The experts of {layers} of its {of} layers are in RAM {why}: {cost}")
}

/// The settings fields of a model's row.
fn settings_fields(row: Option<&LocalModelRow>, default_device: &str) -> Vec<(&'static str, Value)> {
    vec![
        ("contextLength", opt(row.and_then(|row| row.context_length))),
        ("idleUnloadMinutes", opt(row.and_then(|row| row.idle_unload_minutes))),
        ("device", opt(row.and_then(|row| row.device.clone()))),
        ("dtype", opt(row.and_then(|row| row.dtype.clone()))),
        (
            "settingsJson",
            opt(row
                .and_then(|row| row.settings.as_ref())
                .map(serde_json::Value::to_string)),
        ),
        (
            "deviceText",
            Value::string(
                row.and_then(|row| row.device.clone())
                    .unwrap_or_else(|| default_device.to_string()),
            ),
        ),
    ]
}

fn hardware_map(hardware: &Hardware) -> Value {
    let memory = |bytes: Option<u64>| bytes.map_or_else(|| "not known".to_string(), size_text);
    map([
        ("os", Value::string(&hardware.os)),
        ("arch", Value::string(&hardware.arch)),
        (
            "cpuModel",
            Value::string(hardware.cpu.model.clone().unwrap_or_else(|| "not known".to_string())),
        ),
        (
            "coresText",
            Value::string(match hardware.cpu.physical_cores {
                Some(physical) => format!("{physical} physical, {} logical", hardware.cpu.logical_cores),
                None => format!("{} logical", hardware.cpu.logical_cores),
            }),
        ),
        ("featuresText", Value::string(hardware.cpu.features.join(", "))),
        ("totalMemoryText", Value::string(memory(hardware.memory.total_bytes))),
        (
            "availableMemoryText",
            Value::string(memory(hardware.memory.available_bytes)),
        ),
        ("builtWithText", Value::string(hardware.built_with.join(", "))),
        (
            "gpuList",
            Value::List(
                hardware
                    .gpus
                    .iter()
                    .map(|gpu| {
                        map([
                            ("name", Value::string(&gpu.name)),
                            ("vendor", Value::string(format!("{:?}", gpu.vendor))),
                            ("totalText", Value::string(memory(gpu.total_bytes))),
                            ("freeText", Value::string(memory(gpu.free_bytes))),
                            (
                                "usedText",
                                Value::string(if gpu.used { "Used by this build" } else { "Not used" }),
                            ),
                            ("source", Value::string(&gpu.source)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "hintList",
            Value::List(
                hardware
                    .hints
                    .iter()
                    .map(|hint| map([("hint", Value::string(hint))]))
                    .collect(),
            ),
        ),
    ])
}

/// The quantization or dtype of a catalog model: GGUF, else the dtype its row or entry names.
fn dtype_text(entry: Option<&CatalogEntry>, row: Option<&LocalModelRow>, gguf: bool) -> String {
    if gguf {
        return "GGUF".to_string();
    }
    row.and_then(|row| row.dtype.clone())
        .or_else(|| entry.and_then(|entry| entry.dtype.clone()))
        .unwrap_or_else(|| "f32 (CPU), the file's own (GPU)".to_string())
}

/// The most bytes of a script of a model's own directory that is shown or confirmed.
const MAX_SCRIPT_BYTES: usize = 4 * 1024 * 1024;
/// The most of it the Confirm dialog shows.
const SHOWN_SCRIPT_BYTES: usize = 64 * 1024;

/// A model's own script read once: its path, its bytes and their SHA-256, so what is shown and what is pinned are the
/// same read.
fn read_script(store: &Store, dir: &Path, location: &str) -> Result<(std::path::PathBuf, Vec<u8>, String), String> {
    use sha2::{Digest, Sha256};
    let path = own_script_path(store, dir, location)?;
    let size = std::fs::metadata(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .len();
    if size > MAX_SCRIPT_BYTES as u64 {
        return Err(format!(
            "the script {} is {}, more than the {} a script of a model's directory may be",
            path.display(),
            size_text(size),
            size_text(MAX_SCRIPT_BYTES as u64)
        ));
    }
    let bytes = std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() > MAX_SCRIPT_BYTES {
        return Err(format!(
            "the script {} grew past its limit as it was read",
            path.display()
        ));
    }
    let hash: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((path, bytes, hash))
}

/// How a model added from disk's script stands, for the page.
struct ScriptState {
    label: String,
    color: &'static str,
    needs_confirm: bool,
    /// The SHA-256 of the bytes read now (of [`ScriptState::source`]'s read).
    hash: Option<String>,
    /// Its text, at most [`SHOWN_SCRIPT_BYTES`], for the Confirm dialog.
    source: Option<String>,
    truncated: bool,
}

impl ScriptState {
    fn plain(label: impl Into<String>, color: &'static str) -> ScriptState {
        ScriptState {
            label: label.into(),
            color,
            needs_confirm: false,
            hash: None,
            source: None,
            truncated: false,
        }
    }
}

/// The state of a model added from disk's script; for one of its own directory, its text and hash from one read.
fn script_state(here: &Here, row: &LocalModelRow, dir: Option<&Path>) -> ScriptState {
    let Some(location) = row.script_location.as_deref() else {
        return ScriptState::plain("No script", "negative");
    };
    if !row.own_script() {
        return match here.sources.script(location) {
            Ok(_) => ScriptState::plain("Component script", "positive"),
            Err(why) => ScriptState::plain(why, "negative"),
        };
    }
    let Some(dir) = dir else {
        return ScriptState::plain("Its directory is not there", "negative");
    };
    let (_, bytes, now) = match read_script(&here.store, dir, location) {
        Ok(read) => read,
        Err(why) => return ScriptState::plain(why, "negative"),
    };
    let shown = &bytes[..bytes.len().min(SHOWN_SCRIPT_BYTES)];
    let (label, color, needs_confirm) = if !row.confirmed() {
        ("Not confirmed".to_string(), "warning", true)
    } else if row.script_sha256.as_deref() == Some(now.as_str()) {
        (
            format!(
                "Confirmed{}",
                row.confirmed_by
                    .as_deref()
                    .map(|by| format!(" by {by}"))
                    .unwrap_or_default()
            ),
            "positive",
            false,
        )
    } else {
        ("Changed since it was confirmed".to_string(), "negative", true)
    };
    ScriptState {
        label,
        color,
        needs_confirm,
        hash: Some(now),
        source: needs_confirm.then(|| String::from_utf8_lossy(shown).into_owned()),
        truncated: bytes.len() > SHOWN_SCRIPT_BYTES,
    }
}

/// The components' model scripts: the `.js` files directly in each component's `ml/`.
fn component_scripts(sources: &Sources) -> Vec<String> {
    let mut scripts = Vec::new();
    for (name, dir) in sources.components() {
        let Ok(entries) = moqui_lib::vfs::read_dir(dir.join("ml")) else {
            continue;
        };
        for entry in entries {
            let file = entry.file_name().to_string_lossy().to_string();
            if entry.is_file() && file.ends_with(".js") && !file.starts_with('.') {
                scripts.push(format!("component://{name}/ml/{file}"));
            }
        }
    }
    scripts.sort();
    scripts
}

pub(super) fn get(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(here) = Here::of_current() else {
        return Ok(BTreeMap::new());
    };
    let registry = registry(facade);
    let endpoint = registry.as_ref().and_then(local_endpoint);
    let all_rows = rows::list(facade).unwrap_or_else(|error| {
        tracing::error!("the LlmLocalModel rows were not read: {error}");
        Vec::new()
    });
    let device = device_name(here.settings.device);
    let mut devices = BTreeMap::new();
    // Preserve a saved ordinal even when the helper is asleep or the board is disconnected.
    for choice in all_rows
        .iter()
        .filter_map(|r| r.device.as_ref())
        .filter(|d| d.contains(':'))
    {
        devices.insert(choice.clone(), format!("{choice} (saved)"));
    }
    if let Some(hello) = here.engine.as_ref().ok().and_then(|engine| engine.engine().hello()) {
        for gpu in hello.devices {
            if let Some(kind) = gpu.kind.known().filter(|kind| kind.name().contains(':')) {
                devices.insert(kind.name(), format!("{} ({})", kind.name(), gpu.name));
            }
        }
    }
    let mut shared = Shared {
        device: device.clone(),
        loaded: HashMap::new(),
        features: HashMap::new(),
        speeds: HashMap::new(),
    };
    if let Ok(engine) = &here.engine {
        for loaded in engine.engine().loaded() {
            shared.loaded.insert(loaded.id.clone(), loaded);
        }
    }
    if let (Some(registry), Some(endpoint)) = (&registry, &endpoint) {
        for feature in registry.bindings.keys() {
            if let Ok(target) = registry.resolve_feature(feature) {
                if &target.endpoint.id == endpoint {
                    shared
                        .features
                        .entry(target.model.name.clone())
                        .or_default()
                        .push(feature.clone());
                }
            }
        }
    }
    for speed in rows::speeds(facade).unwrap_or_default() {
        shared
            .speeds
            .entry(speed.id)
            .or_default()
            .push(format!("{:.1} {} ({})", speed.rate, speed.unit, speed.device));
    }
    let row_of = |id: &str| all_rows.iter().find(|row| row.id == id);

    let hardware = here.hardware();
    let _ = here.memory.set(hardware.memory);
    let mut installed = Vec::new();
    let mut catalog_list = Vec::new();
    for entry in &here.catalog.models {
        let row = row_of(&entry.id).filter(|row| !row.is_hand());
        // a row changed since the engine took it (another server, a data load) is taken now, as a use would
        if let Ok(engine) = &here.engine {
            engine.apply_files_location(&entry.id, row);
        }
        let status = here.store.status(entry);
        let in_place = row.is_some_and(|row| row.files_in_place && row.files_location.is_some());
        // with its files location refused, what is left in its store directory is still shown (and Remove takes it)
        let left = here
            .store
            .files_refused(&entry.id)
            .map(|_| here.store.status_in_store(entry))
            .filter(|left| *left != Status::Missing);
        let fit = here.fit_of(&entry.id, row);
        let gguf = entry.files.iter().any(|file| file.path.ends_with(".gguf"));
        if status != Status::Missing || left.is_some() {
            let (size, state) = match left.unwrap_or(status) {
                Status::Partial { have, .. } if left.is_some() => (
                    have,
                    "Partly left in the store, not read while its files location is refused".to_string(),
                ),
                _ if left.is_some() => (
                    entry.download_bytes(),
                    "Left in the store, not read while its files location is refused".to_string(),
                ),
                Status::Partial { have, need } => (
                    have,
                    format!("Partly downloaded ({} of {})", size_text(have), size_text(need)),
                ),
                _ => (entry.download_bytes(), "Downloaded".to_string()),
            };
            let mut fields = vec![
                ("localModelId", Value::string(&entry.id)),
                ("name", Value::string(&entry.name)),
                ("source", Value::string("Catalog")),
                ("mode", Value::string(entry.mode.name())),
                ("sizeText", Value::string(size_text(size))),
                ("stateText", Value::string(state)),
                ("dtypeText", Value::string(dtype_text(Some(entry), row, gguf))),
                ("scriptText", Value::string(&entry.script)),
                ("scriptState", Value::string("Component script")),
                ("scriptColor", Value::string("positive")),
                ("needsConfirm", Value::Bool(false)),
                ("canTry", Value::Bool(status == Status::Present)),
                ("isHand", Value::Bool(false)),
                ("inPlace", Value::Bool(in_place)),
            ];
            fields.extend(shared.of(&entry.id));
            fields.extend(settings_fields(row, &device));
            fields.extend(fit_fields(fit.as_ref()));
            let loaded = shared.loaded.get(&entry.id);
            fields.push(("familyText", Value::string(here.family_text(entry, loaded))));
            installed.push(map(fields));
        }
        let fetch = here
            .engine
            .as_ref()
            .ok()
            .and_then(|engine| engine.fetch_state(&entry.id));
        let (state, label, color) = match (&fetch, status) {
            (Some(FetchState::Running(_)), _) => ("downloading", "Downloading", "info"),
            (_, Status::Present) => ("present", "Downloaded", "positive"),
            (Some(FetchState::Failed { .. }), _) => ("failed", "Download failed", "negative"),
            (None, Status::Partial { .. }) => ("partial", "Partly downloaded", "warning"),
            (None, _) => ("missing", "Not downloaded", "grey"),
        };
        let (progress_text, percent) = match &fetch {
            Some(FetchState::Running(Some(progress))) if progress.total > 0 => (
                format!(
                    "{} of {} ({})",
                    size_text(progress.done),
                    size_text(progress.total),
                    progress.file
                ),
                Some(progress.done.saturating_mul(100) / progress.total),
            ),
            Some(FetchState::Running(_)) => ("Starting".to_string(), Some(0)),
            _ => (String::new(), None),
        };
        let failed_text = match &fetch {
            Some(FetchState::Failed { message, retry_in }) => match retry_in {
                Some(wait) => format!("{message} (tried again by itself in {} s)", wait.as_secs().max(1)),
                None => message.clone(),
            },
            _ => String::new(),
        };
        let mut fields = vec![
            ("localModelId", Value::string(&entry.id)),
            ("name", Value::string(&entry.name)),
            ("description", opt(entry.description.as_ref())),
            ("mode", Value::string(entry.mode.name())),
            ("sizeText", Value::string(size_text(entry.download_bytes()))),
            (
                "licenceText",
                Value::string(format!(
                    "code {}, weights {}",
                    entry.licence.code, entry.licence.weights
                )),
            ),
            ("attribution", Value::string(&entry.attribution)),
            ("notice", opt(entry.notice.as_ref())),
            ("languagesText", Value::string(entry.languages.join(", "))),
            ("repository", opt(entry.repository.as_ref())),
            ("state", Value::string(state)),
            ("stateLabel", Value::string(label)),
            ("stateColor", Value::string(color)),
            ("progressText", Value::string(progress_text)),
            ("progressPercent", percent.map_or(Value::Null, count)),
            ("failedText", Value::string(failed_text)),
            (
                "canDownload",
                Value::Bool(
                    !in_place
                        && matches!(state, "missing" | "partial" | "failed")
                        && here.settings.download != moqui_ml_proto::types::DownloadPolicy::Never,
                ),
            ),
            ("retry", Value::Bool(state == "failed")),
            (
                "familyText",
                Value::string(here.family_text(entry, shared.loaded.get(&entry.id))),
            ),
            ("filesLocation", opt(row.and_then(|row| row.files_location.as_ref()))),
            (
                "filesInPlace",
                Value::string(
                    if in_place || row.and_then(|row| row.files_location.as_ref()).is_none() {
                        "Y"
                    } else {
                        "N"
                    },
                ),
            ),
            ("filesText", Value::string(here.files_text(&entry.id))),
        ];
        fields.extend(fit_fields(fit.as_ref()));
        fields.extend(vision_fields(&here, entry));
        catalog_list.push(map(fields));
    }
    for row in all_rows.iter().filter(|row| row.is_hand()) {
        let location = row.location.clone().unwrap_or_default();
        let found = here.store.inspect_hand_model(Path::new(&location));
        let (size, problem, gguf, dir) = match &found {
            Ok(found) => {
                let size: u64 = std::fs::read_dir(&found.dir)
                    .map(|entries| {
                        entries
                            .filter_map(Result::ok)
                            .filter(|entry| {
                                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                                (found.path == found.dir || entry.path() == found.path)
                                    && (name.ends_with(".safetensors") || name.ends_with(".gguf"))
                            })
                            .filter_map(|entry| entry.metadata().ok())
                            .map(|meta| meta.len())
                            .sum()
                    })
                    .unwrap_or(0);
                let gguf = found
                    .weights
                    .iter()
                    .any(|w| w.to_string_lossy().to_ascii_lowercase().ends_with(".gguf"));
                (size, String::new(), gguf, Some(found.dir.clone()))
            }
            Err(error) => (0, error.to_string(), false, None),
        };
        let script = script_state(&here, row, dir.as_deref());
        let needs_confirm = script.needs_confirm;
        let mut fields = vec![
            ("localModelId", Value::string(&row.id)),
            (
                "name",
                Value::string(row.description.clone().unwrap_or_else(|| row.id.clone())),
            ),
            ("source", Value::string("Added from disk")),
            ("mode", opt(row.mode.as_ref())),
            ("sizeText", Value::string(size_text(size))),
            (
                "stateText",
                Value::string(if problem.is_empty() { location.clone() } else { problem }),
            ),
            ("location", Value::string(location)),
            ("dtypeText", Value::string(dtype_text(None, Some(row), gguf))),
            ("scriptText", opt(row.script_location.as_ref())),
            ("scriptState", Value::string(&script.label)),
            ("scriptColor", Value::string(script.color)),
            ("needsConfirm", Value::Bool(needs_confirm)),
            ("scriptHash", opt(script.hash)),
            ("scriptSource", opt(script.source)),
            ("scriptTruncated", Value::Bool(script.truncated)),
            ("canTry", Value::Bool(dir.is_some() && !needs_confirm)),
            ("isHand", Value::Bool(true)),
            ("inPlace", Value::Bool(false)),
        ];
        fields.extend(shared.of(&row.id));
        fields.extend(settings_fields(Some(row), &device));
        fields.extend(fit_fields(here.fit_of(&row.id, Some(row)).as_ref()));
        installed.push(map(fields));
    }

    let mut features: Vec<String> = FEATURES.iter().map(|feature| (*feature).to_string()).collect();
    if let Some(registry) = &registry {
        for feature in registry.bindings.keys() {
            if !features.contains(feature) {
                features.push(feature.clone());
            }
        }
    }
    let held = here
        .engine
        .as_ref()
        .ok()
        .and_then(|engine| engine.engine().status())
        .and_then(|status| status.held);
    let engine_text = match &here.engine {
        Ok(engine) => format!(
            "The built-in engine is running: {} catalog models, the store in {}, ml@download {}",
            engine.catalog().models.len(),
            here.settings.models_location.display(),
            here.settings.download_text()
        ),
        Err(why) => why.clone(),
    };
    Ok(out([
        ("builtIn", Value::Bool(true)),
        ("running", Value::Bool(here.engine.is_ok())),
        ("engineText", Value::string(engine_text)),
        ("heldText", opt(held)),
        ("downloadPolicy", Value::string(here.settings.download_name())),
        (
            "modelsLocation",
            Value::string(here.settings.models_location.display().to_string()),
        ),
        (
            "modelRootsText",
            Value::string(
                here.settings
                    .model_roots
                    .iter()
                    .map(|root| root.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
        ),
        ("defaultDevice", Value::string(shared.device.clone())),
        (
            "deviceList",
            Value::List(
                devices
                    .into_iter()
                    .map(|(kind, label)| map([("kind", Value::string(kind)), ("label", Value::string(label))]))
                    .collect(),
            ),
        ),
        ("endpointId", opt(endpoint)),
        ("mayManage", Value::Bool(permitted(ML_MODEL_ADMIN))),
        ("hardware", hardware_map(&hardware)),
        ("installedList", Value::List(installed)),
        ("catalogList", Value::List(catalog_list)),
        (
            "scriptList",
            Value::List(
                component_scripts(&here.sources)
                    .into_iter()
                    .map(|script| map([("scriptLocation", Value::string(script))]))
                    .collect(),
            ),
        ),
        (
            "featureList",
            Value::List(
                features
                    .into_iter()
                    .map(|feature| map([("featureId", Value::string(feature))]))
                    .collect(),
            ),
        ),
    ]))
}

pub(super) fn add(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(here) = Here::of_current() else {
        return Ok(BTreeMap::new());
    };
    let (Some(id), Some(location), Some(mode_text), Some(script)) = (
        text(parameters, "localModelId"),
        text(parameters, "location"),
        text(parameters, "mode"),
        text(parameters, "scriptLocation"),
    ) else {
        add_error("localModelId, location, mode and scriptLocation are required");
        return Ok(BTreeMap::new());
    };
    if !valid_hand_id(&id) {
        add_error(format!(
            "{id} cannot name a model: lower case letters, digits, '.', '_' and '-', at most {}",
            rows::MAX_ID
        ));
        return Ok(BTreeMap::new());
    }
    let Some(mode) = Mode::parse(&mode_text) else {
        add_error(format!(
            "mode {mode_text} is not embed, classify, stt, tts, vad or chat"
        ));
        return Ok(BTreeMap::new());
    };
    if here.catalog.get(&id).is_some() {
        add_error(format!("{id} is a catalog model's id: choose another"));
        return Ok(BTreeMap::new());
    }
    if rows::read(facade, &id)?.is_some() {
        add_error(format!("A built-in model {id} is here already"));
        return Ok(BTreeMap::new());
    }
    let Some(registry) = registry(facade) else {
        return Ok(BTreeMap::new());
    };
    let Some(endpoint) = local_endpoint(&registry) else {
        add_error("There is no endpoint of protocol local in the llm-facade conf or the LlmEndpoint rows");
        return Ok(BTreeMap::new());
    };
    if registry.models.contains_key(&id) {
        add_error(format!("A model of id {id} exists already: choose another"));
        return Ok(BTreeMap::new());
    }
    let found = match here.store.inspect_hand_model(Path::new(&location)) {
        Ok(found) => found,
        Err(error) => {
            add_error(format!("{location}: {error}"));
            return Ok(BTreeMap::new());
        }
    };
    let (script_location, hash) = if script.starts_with("component://") {
        if let Err(why) = here.sources.script(&script) {
            add_error(why);
            return Ok(BTreeMap::new());
        }
        (script, None)
    } else {
        let hashed = own_script_path(&here.store, &found.dir, &script)
            .and_then(|path| Ok((here.store.hash_script(&path).map_err(|e| e.to_string())?, path)));
        match hashed {
            Ok((hash, path)) => (path.display().to_string(), Some(hash)),
            Err(why) => {
                add_error(why);
                return Ok(BTreeMap::new());
            }
        }
    };
    let shown = text(parameters, "scriptHash").map(|hash| hash.to_ascii_lowercase());
    let confirmed = match (&hash, &shown) {
        (Some(now), Some(shown)) if now == shown => true,
        (Some(now), Some(shown)) => {
            add_error(format!(
                "The script {script_location} is now SHA-256 {now}, not the {shown} shown: look at it again"
            ));
            return Ok(BTreeMap::new());
        }
        _ => false,
    };
    let _authz = disable_authz();
    let mut row = facade.make_value(rows::LOCAL_MODEL)?;
    row.set("localModelId", Value::string(&id));
    row.set("description", opt(text(parameters, "description")));
    row.set("location", Value::string(found.path.display().to_string()));
    row.set("mode", Value::string(mode.name()));
    row.set("scriptLocation", Value::string(&script_location));
    if confirmed {
        row.set("scriptHash", opt(hash.clone()));
        row.set("confirmedByUserId", opt(current_user()));
        row.set("confirmedDate", moqui_core::user::now_value());
    }
    row.create(facade)?;
    let description = text(parameters, "description");
    let model_id = match ensure_model(facade, &registry, &endpoint, &id, description.as_deref())? {
        Ok(model_id) => model_id,
        Err(why) => {
            add_error(why);
            return Ok(BTreeMap::new());
        }
    };
    forget(&id);
    Ok(out([
        ("localModelId", Value::string(&id)),
        ("modelId", Value::string(model_id)),
        ("scriptHash", opt(hash)),
        ("confirmed", Value::Bool(confirmed)),
        ("weightCount", count(found.weights.len() as u64)),
    ]))
}

pub(super) fn confirm(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(here) = Here::of_current() else {
        return Ok(BTreeMap::new());
    };
    let (Some(id), Some(shown)) = (text(parameters, "localModelId"), text(parameters, "scriptHash")) else {
        add_error("localModelId and scriptHash are required");
        return Ok(BTreeMap::new());
    };
    let shown = shown.to_ascii_lowercase();
    let Some(row) = rows::read(facade, &id)?.filter(|row| row.is_hand() && row.own_script()) else {
        add_error(format!(
            "{id} is not a model added from disk with a script of its own directory"
        ));
        return Ok(BTreeMap::new());
    };
    let found = match here
        .store
        .inspect_hand_model(Path::new(row.location.as_deref().unwrap_or_default()))
    {
        Ok(found) => found,
        Err(error) => {
            add_error(format!("{id}: {error}"));
            return Ok(BTreeMap::new());
        }
    };
    let script = row.script_location.as_deref().unwrap_or_default();
    // the bytes read now are what is pinned: the hash shown with them on the page must be theirs
    let now = match read_script(&here.store, &found.dir, script) {
        Ok((_, _, now)) => now,
        Err(why) => {
            add_error(format!("{id}: {why}"));
            return Ok(BTreeMap::new());
        }
    };
    if now != shown {
        add_error(format!(
            "The script {script} is now SHA-256 {now}, not the {shown} shown: look at it again before confirming"
        ));
        return Ok(BTreeMap::new());
    }
    let _authz = disable_authz();
    let updated = facade
        .find(rows::LOCAL_MODEL)?
        .eq("localModelId", Value::string(&id))
        .disable_authz()
        .update_all([
            ("scriptHash".to_string(), Value::string(&now)),
            ("confirmedByUserId".to_string(), opt(current_user())),
            ("confirmedDate".to_string(), moqui_core::user::now_value()),
        ])?;
    if updated == 0 {
        add_error(format!("{id} is not here any more"));
        return Ok(BTreeMap::new());
    }
    forget(&id);
    Ok(out([
        ("confirmed", Value::Bool(true)),
        ("scriptHash", Value::string(now)),
    ]))
}

/// Whether files of model `id` are being downloaded, its own or its vision tower.
fn downloading(engine: &BuiltIn, id: &str) -> bool {
    [id.to_string(), engine::vision_key(id)]
        .iter()
        .any(|key| matches!(engine.fetch_state(key), Some(FetchState::Running(_))))
}

/// A catalog model's vision tower on its row: `visionText` (its size and how it stands; empty for a model with none) and
/// `canDownloadVision`, offered once the model itself is here.
fn vision_fields(here: &Here, entry: &CatalogEntry) -> [(&'static str, Value); 3] {
    let tower = entry.of_vision();
    let size = tower
        .as_ref()
        .map(|tower| size_text(tower.download_bytes()))
        .unwrap_or_default();
    let engine = here.engine.as_ref().ok();
    let fetch = engine.and_then(|engine| engine.fetch_state(&engine::vision_key(&entry.id)));
    let (text, offered) = match tower.as_ref().map(|tower| (here.store.status(tower), fetch)) {
        None => (String::new(), false),
        // as a call finds it: its setting, the helper and how it loaded, where the engine runs
        Some((Status::Present, _)) => {
            let model = crate::conf::ModelConf::new(&entry.id, "", &entry.id);
            let why = engine.and_then(|engine| crate::local::LocalEngine::blind(&**engine, &model));
            let text = why.map_or("Sees images".to_string(), |why| format!("Sees no images now: {why}"));
            (text, false)
        }
        Some((_, Some(FetchState::Running(progress)))) => {
            let percent = progress.map_or(0, |p| p.done.saturating_mul(100).checked_div(p.total).unwrap_or(0));
            (format!("Its vision file is downloading ({percent}% of {size})"), false)
        }
        Some((_, Some(FetchState::Failed { message, .. }))) => {
            (format!("Its vision file's download failed: {message}"), true)
        }
        Some((_, None)) => (format!("Can see images with its vision file ({size})"), true),
    };
    let offered = offered
        && here.store.status(entry) == Status::Present
        && here.settings.download != moqui_ml_proto::types::DownloadPolicy::Never;
    [
        ("visionText", Value::string(text)),
        ("visionSize", Value::string(size)),
        (
            "canDownloadVision",
            Value::Bool(offered && !here.store.is_in_place(&entry.id)),
        ),
    ]
}

pub(super) fn download(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(here) = Here::of_current() else {
        return Ok(BTreeMap::new());
    };
    let Some(id) = text(parameters, "localModelId") else {
        add_error("localModelId is required");
        return Ok(BTreeMap::new());
    };
    if here.catalog.get(&id).is_none() {
        add_error(format!(
            "{id} is in no model catalog (a component's ml/catalog.json), so there is nothing to download"
        ));
        return Ok(BTreeMap::new());
    }
    if rows::read(facade, &id)?.is_some_and(|row| row.files_in_place && row.files_location.is_some()) {
        add_error(format!(
            "{id} uses a read-only directory. Detach it before downloading."
        ));
        return Ok(BTreeMap::new());
    }
    let engine = match &here.engine {
        Ok(engine) => engine,
        Err(why) => {
            add_error(format!(
                "The built-in engine is not running, so it downloads nothing: {why}"
            ));
            return Ok(BTreeMap::new());
        }
    };
    let started = match matches!(parameters.get("vision"), Some(Value::Bool(true))) {
        true => engine.start_vision_download(&id),
        false => engine.start_download(&id),
    };
    match started {
        Ok(state) => Ok(out([("stateText", Value::string(state))])),
        Err(why) => {
            add_error(why);
            Ok(BTreeMap::new())
        }
    }
}

/// What a catalog model's removal leaves using it, said after "Removed the files of {id}": the bindings and aliases of
/// the local models named `id` (which answer that it is not downloaded until it is fetched again), and of those named
/// its `family` (which open another of its variants meanwhile, plans/archive/ML-Helper.md H-6). Empty when nothing
/// does.
fn still_using(facade: &EntityFacade, id: &str, family: Option<&str>) -> Result<String, moqui_lib::error::Error> {
    let Some(endpoint) = registry(facade).and_then(|registry| local_endpoint(&registry)) else {
        return Ok(String::new());
    };
    let mut said = String::new();
    let direct = references(facade, &model_rows_naming(facade, &endpoint, id)?)?;
    if !direct.is_empty() {
        said.push_str(&format!(
            "; {} still {} it, answering that it is not downloaded until it is fetched again",
            direct.join(", "),
            if direct.len() == 1 { "uses" } else { "use" }
        ));
    }
    if let Some(family) = family {
        let through = references(facade, &model_rows_naming(facade, &endpoint, family)?)?;
        if !through.is_empty() {
            said.push_str(&format!(
                "; {} {} its family {family}, which opens another of its variants meanwhile",
                through.join(", "),
                if through.len() == 1 { "uses" } else { "use" }
            ));
        }
    }
    Ok(said)
}

/// The ids of the `LlmModel` rows on `endpoint` that name `id` (a model's id, or a family's).
fn model_rows_naming(facade: &EntityFacade, endpoint: &str, id: &str) -> Result<Vec<String>, moqui_lib::error::Error> {
    Ok(facade
        .find("moqui.llm.LlmModel")?
        .eq("llmEndpointId", Value::string(endpoint))
        .eq("providerModel", Value::string(id))
        .use_cache(false)
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| crate::text_of(row, "modelId"))
        .collect())
}

/// What refers to the model rows `model_ids` by their rows: feature bindings (as the model or the fallback) and gateway
/// aliases, each named.
fn references(facade: &EntityFacade, model_ids: &[String]) -> Result<Vec<String>, moqui_lib::error::Error> {
    let mut found = Vec::new();
    for model_id in model_ids {
        for (entity, field, key, what, after) in [
            ("moqui.llm.LlmFeatureBinding", "modelId", "featureId", "feature", ""),
            (
                "moqui.llm.LlmFeatureBinding",
                "fallbackModelId",
                "featureId",
                "feature",
                " (as its fallback)",
            ),
            ("moqui.llm.LlmModelAlias", "modelId", "alias", "gateway alias", ""),
        ] {
            for row in facade
                .find(entity)?
                .eq(field, Value::string(model_id))
                .use_cache(false)
                .disable_authz()
                .list()?
                .values()
            {
                if let Some(name) = crate::text_of(row, key) {
                    found.push(format!("{what} {name}{after}"));
                }
            }
        }
    }
    Ok(found)
}

/// The other models added from disk whose location is `dir` or inside it, whose files a removal of `dir` would take.
fn sharing(here: &Here, all: &[LocalModelRow], id: &str, dir: &Path) -> Vec<String> {
    all.iter()
        .filter(|row| row.is_hand() && row.id != id)
        .filter(|row| {
            let location = Path::new(row.location.as_deref().unwrap_or_default());
            let real = location.canonicalize().unwrap_or_else(|_| location.to_path_buf());
            real.starts_with(dir)
                || here
                    .store
                    .inspect_hand_model(location)
                    .is_ok_and(|found| found.dir.starts_with(dir))
        })
        .map(|row| row.id.clone())
        .collect()
}

pub(super) fn remove(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(here) = Here::of_current() else {
        return Ok(BTreeMap::new());
    };
    let Some(id) = text(parameters, "localModelId") else {
        add_error("localModelId is required");
        return Ok(BTreeMap::new());
    };
    let _authz = disable_authz();
    let all = rows::list(facade)?;
    let unload = || {
        if let Ok(engine) = &here.engine {
            engine.unload(&id);
            engine.forget(&id);
        }
    };
    let speeds = |facade: &EntityFacade| -> Result<(), moqui_lib::error::Error> {
        facade
            .find(rows::LOCAL_MODEL_SPEED)?
            .eq("localModelId", Value::string(&id))
            .disable_authz()
            .delete_all()?;
        Ok(())
    };
    if here.catalog.get(&id).is_some() {
        if let Ok(engine) = &here.engine {
            if downloading(engine, &id) {
                add_error(format!(
                    "{id} is being downloaded: remove it once its download has ended"
                ));
                return Ok(BTreeMap::new());
            }
        }
        if all
            .iter()
            .any(|row| row.id == id && row.files_in_place && row.files_location.is_some())
        {
            let clear = BTreeMap::from([("localModelId".to_string(), Value::string(&id))]);
            files_location(&clear, facade)?;
            speeds(facade)?;
            return Ok(out([(
                "removedText",
                Value::string(format!("Detached {id}. Its files are unchanged.")),
            )]));
        }
        if let Some(dir) = here.store.model_dir(&id).ok().and_then(|dir| dir.canonicalize().ok()) {
            let shared = sharing(&here, &all, &id, &dir);
            if !shared.is_empty() {
                add_error(format!(
                    "{} added from disk {} in the directory of {id}: remove {} first",
                    shared.join(", "),
                    if shared.len() == 1 { "is" } else { "are" },
                    if shared.len() == 1 { "it" } else { "them" }
                ));
                return Ok(BTreeMap::new());
            }
        }
        let family = here.catalog.get(&id).and_then(|entry| entry.family.clone());
        let still = still_using(facade, &id, family.as_deref())?;
        unload();
        let removed = match here.catalog.get(&id) {
            Some(entry) => here.store.remove_entry(entry),
            None => here.store.remove(&id).map(|()| Vec::new()),
        };
        let kept = match removed {
            Ok(kept) => kept,
            Err(error) => {
                add_error(format!("The files of {id} were not removed: {error}"));
                return Ok(BTreeMap::new());
            }
        };
        speeds(facade)?;
        let kept = if kept.is_empty() {
            String::new()
        } else {
            format!(
                "; left in its files location, not being the catalog's: {}",
                kept.iter()
                    .map(|(file, why)| format!("{file} ({why})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        return Ok(out([(
            "removedText",
            Value::string(format!("Removed the files of {id}{kept}{still}")),
        )]));
    }
    let Some(row) = all.iter().find(|row| row.id == id && row.is_hand()).cloned() else {
        add_error(format!("{id} is in no model catalog and was not added from disk"));
        return Ok(BTreeMap::new());
    };
    let Some(registry) = registry(facade) else {
        return Ok(BTreeMap::new());
    };
    let endpoint = local_endpoint(&registry).unwrap_or_default();
    let model_ids = model_rows_naming(facade, &endpoint, &id)?;
    let referred = references(facade, &model_ids)?;
    if !referred.is_empty() {
        add_error(format!(
            "{id} is used by {}: point {} at another model first",
            referred.join(", "),
            if referred.len() == 1 { "it" } else { "them" }
        ));
        return Ok(BTreeMap::new());
    }
    // its files go only when its directory is one of the store's own, no catalog model's, and no other model's
    let found = here
        .store
        .inspect_hand_model(Path::new(row.location.as_deref().unwrap_or_default()))
        .ok();
    let store_dir = here.store.location().canonicalize().ok();
    let own = found.as_ref().and_then(|found| {
        let name = found.dir.file_name()?.to_str()?.to_string();
        (found.dir.parent() == store_dir.as_deref()
            && moqui_ml_meta::catalog::check_id(&name).is_ok()
            && here.catalog.get(&name).is_none())
        .then_some(name)
    });
    if let (Some(_), Some(found)) = (&own, &found) {
        let shared = sharing(&here, &all, &id, &found.dir);
        if !shared.is_empty() {
            add_error(format!(
                "{} added from disk {} in the directory of {id}, whose files a removal would take: remove {} first",
                shared.join(", "),
                if shared.len() == 1 { "is" } else { "are" },
                if shared.len() == 1 { "it" } else { "them" }
            ));
            return Ok(BTreeMap::new());
        }
    }
    unload();
    for model_id in &model_ids {
        for entity in ["moqui.llm.LlmModelCapability", "moqui.llm.LlmModel"] {
            facade
                .find(entity)?
                .eq("modelId", Value::string(model_id))
                .disable_authz()
                .delete_all()?;
        }
    }
    facade
        .find(rows::LOCAL_MODEL)?
        .eq("localModelId", Value::string(&id))
        .disable_authz()
        .delete_all()?;
    speeds(facade)?;
    let removed = match (own, &found) {
        (Some(name), _) => match here.store.remove(&name) {
            Ok(()) => format!("Removed {id} and its files"),
            Err(error) => format!("Removed {id}; its files were not removed: {error}"),
        },
        (None, Some(found)) => format!(
            "Removed {id}; its files in {} are left where they are (not one of ml@models-location's own directories, \
             or a catalog model's)",
            found.dir.display()
        ),
        (None, None) => format!("Removed {id}"),
    };
    Ok(out([("removedText", Value::string(removed))]))
}

pub(super) fn load(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(id) = text(parameters, "localModelId") else {
        add_error("localModelId is required");
        return Ok(BTreeMap::new());
    };
    let engine = match engine::active() {
        Ok(engine) => engine,
        Err(why) => {
            add_error(format!("The built-in engine is not running: {why}"));
            return Ok(BTreeMap::new());
        }
    };
    let Some(registry) = registry(facade) else {
        return Ok(BTreeMap::new());
    };
    let endpoint = local_endpoint(&registry).unwrap_or_else(|| "local".to_string());
    let model = model_conf_for(&registry, &endpoint, &id);
    let call = Call::within(ADMIN_CALL);
    if let Err(error) = with_permit(&call, || engine.warm(&model, &call)) {
        add_error(format!("{id}: {}", error.message()));
    }
    Ok(BTreeMap::new())
}

pub(super) fn check_files(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let Some(id) = text(parameters, "localModelId") else {
        add_error("localModelId is required");
        return Ok(BTreeMap::new());
    };
    let engine = match engine::active() {
        Ok(engine) => engine,
        Err(why) => {
            add_error(format!("The built-in engine is not running: {why}"));
            return Ok(BTreeMap::new());
        }
    };
    match engine.check_files(&id, &Call::within(ADMIN_CALL)) {
        Ok(wrong) if wrong.is_empty() => {}
        Ok(wrong) => add_error(format!(
            "{id}: not the catalog's, so it does not load: {}. Remove the model and download it again",
            wrong.join(", ")
        )),
        Err(error) => add_error(format!("{id}: {}", error.message())),
    }
    Ok(out([(
        "checkedText",
        Value::string(super::setup::checked_text(&engine, &id)),
    )]))
}

pub(super) fn unload(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let Some(id) = text(parameters, "localModelId") else {
        add_error("localModelId is required");
        return Ok(BTreeMap::new());
    };
    let engine = match engine::active() {
        Ok(engine) => engine,
        Err(why) => {
            add_error(format!("The built-in engine is not running: {why}"));
            return Ok(BTreeMap::new());
        }
    };
    Ok(out([("unloaded", count(engine.unload(&id) as u64))]))
}

/// `store#LocalModelFilesLocation` (AgentAdmin and ML_MODEL_ADMIN, checked by the caller): where catalog model
/// `localModelId`'s files are read from, `filesLocation` checked ([`check_files_location`]) and kept resolved on its
/// row, an empty one cleared (the store again); the running engine takes it at once, restarting its helper when what
/// the helper reads changed. Refuses a model in no catalog and one being downloaded. Out: `filesLocation`, `filesText`.
pub(super) fn files_location(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(here) = Here::of_current() else {
        return Ok(BTreeMap::new());
    };
    let Some(id) = text(parameters, "localModelId") else {
        add_error("localModelId is required");
        return Ok(BTreeMap::new());
    };
    if here.catalog.get(&id).is_none() {
        add_error(format!(
            "{id} is in no model catalog: a files location is a catalog model's (one added from disk is read from its \
             own location)"
        ));
        return Ok(BTreeMap::new());
    }
    if let Ok(engine) = &here.engine {
        if downloading(engine, &id) {
            add_error(format!(
                "{id} is being downloaded: change where its files are once its download has ended"
            ));
            return Ok(BTreeMap::new());
        }
    }
    // whether it is a mount point is recorded now, so a disk not mounted later is refused, never written beneath
    let checked = match text(parameters, "filesLocation") {
        None => None,
        Some(location) => {
            match files_location_for(&id, &location, None, &here.settings.runtime, &here.store, &here.catalog) {
                Ok(own) => Some(own),
                Err(why) => {
                    add_error(why);
                    return Ok(BTreeMap::new());
                }
            }
        }
    };
    let resolved = checked.as_ref().map(|own| own.dir.display().to_string());
    let mounted = checked.as_ref().is_some_and(|own| own.mount);
    let _authz = disable_authz();
    let mut row = match facade
        .find(rows::LOCAL_MODEL)?
        .eq("localModelId", Value::string(&id))
        .use_cache(false)
        .disable_authz()
        .one()?
    {
        Some(row) => row,
        None => {
            let mut row = facade.make_value(rows::LOCAL_MODEL)?;
            row.set("localModelId", Value::string(&id));
            row
        }
    };
    let in_place = resolved.is_some()
        && match text(parameters, "filesInPlace").as_deref() {
            Some("Y") => true,
            Some("N") => false,
            None => row
                .get("filesInPlace")
                .is_some_and(|value| moqui_lib::object::to_plain_string(value) == "Y"),
            _ => {
                add_error("Choose use in place (Y) or a writable download directory (N)");
                return Ok(BTreeMap::new());
            }
        };
    row.set(
        "filesInPlace",
        opt(resolved.as_ref().map(|_| if in_place { "Y" } else { "N" })),
    );
    row.set("filesLocation", opt(resolved.as_ref()));
    row.set(
        "filesMounted",
        opt(resolved.as_ref().map(|_| if mounted { "Y" } else { "N" })),
    );
    row.create_or_update(facade)?;
    match (&here.engine, here.catalog.get(&id)) {
        (Ok(engine), _) => {
            let taken = LocalModelRow {
                id: id.clone(),
                files_location: resolved.clone(),
                files_mounted: Some(mounted),
                files_in_place: in_place,
                ..LocalModelRow::default()
            };
            engine.apply_files_location(&id, Some(&taken));
        }
        (Err(_), Some(entry)) => {
            if in_place {
                here.store.set_files_in_place(entry, checked.map(Ok));
            } else {
                here.store.set_files_location(entry, checked.map(Ok));
            }
        }
        (Err(_), None) => {}
    }
    Ok(out([
        ("filesLocation", opt(resolved)),
        ("filesMounted", Value::Bool(mounted)),
        ("filesText", Value::string(here.files_text(&id))),
    ]))
}
