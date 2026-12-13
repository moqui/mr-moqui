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

//! The helper with no server to configure it (plans/Candle-Vulkan.md §6, RH3; docs/interfaces/Ml-Helper.md,
//! Standalone): its own settings, the framework's scripts and catalog carried in the binary, and model downloads.
//!
//! - [`settings`]: the TOML settings file and the flags over it.
//! - [`scripts`]: the framework's model scripts and catalog in the binary, written out to a private copy in the user's
//!   cache (else the models location), each model's script pinned to its hash.
//! - [`pull`]: `moqui-ml-helper pull <model>` and `list`, the store's downloads (moqui-ml-meta's, the server's too)
//!   over [`http::Https`]; never reachable from `serve`, whose sandbox refuses every new socket.
//! - [`Standalone`] here: the catalog, the store with each model's own files location checked as the server checks one
//!   (moqui-ml-meta's `store::location`), and the serve mode's [`Config`] built as the server builds a model's spec
//!   (`ModelSpec::from_catalog_own`) and its configure.

use std::path::{Path, PathBuf};

use moqui_ml_meta::catalog::{check_relative_path, Catalog, CatalogEntry};
use moqui_ml_meta::device::DeviceKind;
use moqui_ml_meta::store::location::{check_files_location, own_location};
use moqui_ml_meta::store::need::HeldOn;
use moqui_ml_meta::store::{is_mount_point, Status, Store};
use moqui_ml_proto::message::Configure;
use moqui_ml_proto::types::{ModelSpec, TensorEngine};

use crate::api::config::{Config, SERVED};

pub mod http;
pub mod pull;
pub mod scripts;
pub mod settings;

pub use settings::{Flags, Model, Settings};

/// The component whose scripts a standalone helper has: the framework's (`component://framework/ml/...`).
const FRAMEWORK_ML: &str = "component://framework/ml/";

/// A standalone helper's settings with its catalog and store.
pub struct Standalone {
    pub settings: Settings,
    /// The framework's catalog from the binary, then the settings' catalogs.
    pub catalog: Catalog,
    /// The store at the models location, each named model's own files location set (or its refusal).
    pub store: Store,
}

impl Standalone {
    /// The catalog and the store of `settings`. A catalog of the settings that does not read, and a model's own files
    /// location that is refused, are said in the log and left out (the model then has no files), as the server does.
    ///
    /// # Errors
    ///
    /// The binary's own catalog does not read.
    pub fn open(settings: Settings) -> Result<Standalone, String> {
        let mut catalog = scripts::catalog()?;
        for path in &settings.catalogs {
            let source = path.display().to_string();
            let added = std::fs::read_to_string(path)
                .map_err(|error| error.to_string())
                .and_then(|text| catalog.add(&text, &source).map_err(|error| error.message));
            if let Err(message) = added {
                tracing::error!("the model catalog {source} was not read, and its models are left out: {message}");
            }
        }
        let store = Store::new(
            settings.engine.models_location.clone(),
            settings.engine.model_roots.clone(),
        );
        let standalone = Standalone {
            settings,
            catalog,
            store,
        };
        for model in &standalone.settings.models {
            let (Some(location), Some(entry)) = (&model.files_location, standalone.catalog.get(&model.id)) else {
                continue;
            };
            let checked = standalone.check_location(entry, location);
            if let Err(why) = &checked {
                tracing::error!(model = %model.id, "{why}: the model has no files until it passes");
            }
            standalone.store.set_files_location(entry, Some(checked));
        }
        Ok(standalone)
    }

    /// `location`, catalog model `entry`'s own files location, checked as the server checks a `filesLocation`.
    fn check_location(
        &self,
        entry: &CatalogEntry,
        location: &Path,
    ) -> Result<moqui_ml_meta::store::OwnLocation, String> {
        let real = check_files_location(
            &location.to_string_lossy(),
            None,
            &self.settings.engine.models_location,
            &|_| false,
        )?;
        let mount = is_mount_point(&real);
        own_location(&entry.id, real, None, mount, &self.store, &self.catalog)
    }

    /// The script directory: the settings' own, else the binary's scripts written out to a private copy in the first
    /// of the settings' [`Settings::script_places`] that can hold one.
    ///
    /// # Errors
    ///
    /// The settings' directory is not one, or the binary's were written nowhere.
    pub fn script_dir(&self) -> Result<ScriptDir, String> {
        match &self.settings.scripts {
            Some(dir) if dir.is_dir() => Ok(ScriptDir {
                dir: dir.clone(),
                carried: false,
            }),
            Some(dir) => Err(format!("scripts {} is not a directory", dir.display())),
            None => {
                let dir = scripts::write_out(&self.settings.script_places)?;
                // every library a session requires from the copy runs only as the binary carries it
                moqui_ml::js::pin_libraries(&dir, scripts::pins())
                    .map_err(|error| format!("{}: {error}", dir.display()))?;
                Ok(ScriptDir { dir, carried: true })
            }
        }
    }

    /// The models offered: those the settings name, else every catalog model of a mode the serve mode answers whose
    /// files are here.
    pub fn offered(&self) -> Vec<Model> {
        if !self.settings.models.is_empty() {
            return self.settings.models.clone();
        }
        let models = self.catalog.models.iter();
        let present =
            models.filter(|entry| SERVED.contains(&entry.mode) && self.store.status(entry) == Status::Present);
        present
            .map(|entry| Model {
                id: entry.id.clone(),
                ..Model::default()
            })
            .collect()
    }

    /// The serve mode's settings: the `configure` the server would send (the engine's settings, the script directory,
    /// the kernel cache, the models' own files locations), a spec of each model offered, and a chat model's options at
    /// each reasoning level (its catalog entry's `agent.reasoning`). A model that cannot be offered (not in a catalog,
    /// its files not here) is said in the log and left out.
    ///
    /// # Errors
    ///
    /// The script directory is not there, or no model is left to offer.
    pub fn config(&self) -> Result<Config, String> {
        let scripts = self.script_dir()?;
        let mut models = Vec::new();
        let mut reasoning = std::collections::BTreeMap::new();
        for model in self.offered() {
            match self.spec(&model, &scripts) {
                Ok(spec) => {
                    // a chat model's options at each reasoning level, as the server's conf gives them a local model
                    let levels = self.catalog.get(&model.id).and_then(|entry| entry.agent.as_ref());
                    if let Some(levels) = levels.filter(|agent| !agent.reasoning.is_empty()) {
                        reasoning.insert(spec.id.clone(), levels.reasoning.clone().into_iter().collect());
                    }
                    models.push(spec);
                }
                Err(why) => tracing::error!(model = %model.id, "{why}; it is not offered"),
            }
        }
        if models.is_empty() {
            return Err(format!(
                "no model to offer: name one with --model or a [[model]] (moqui-ml-helper list shows the catalog), \
                 and download it with moqui-ml-helper pull <id> into {}",
                self.settings.engine.models_location.display()
            ));
        }
        let engine = self.settings.engine.clone();
        let configure = Configure {
            kernel_cache: Some(engine.models_location.join(".kernels")),
            lib_roots: vec![scripts.dir.clone()],
            script_roots: vec![scripts.dir],
            spill: None,
            files_locations: self.store.files_locations(),
            engine,
        };
        Ok(Config {
            configure,
            models,
            reasoning,
        })
    }

    /// The spec of `model` with the scripts in `scripts`: a carried script pinned to the binary's hash of it, which the
    /// session checks on the bytes it runs.
    ///
    /// # Errors
    ///
    /// Why it cannot be offered.
    pub fn spec(&self, model: &Model, scripts: &ScriptDir) -> Result<ModelSpec, String> {
        let entry = self
            .catalog
            .get(&model.id)
            .ok_or_else(|| format!("model {} is in no catalog (moqui-ml-helper list shows them)", model.id))?;
        if !SERVED.contains(&entry.mode) {
            return Err(format!(
                "model {} is a {} model, which the serve mode does not answer",
                model.id, entry.mode
            ));
        }
        if let Some(why) = self.store.files_refused(&entry.id) {
            return Err(format!("model {} has no files to read: {why}", model.id));
        }
        match self.store.status(entry) {
            Status::Present => {}
            Status::Missing => {
                return Err(format!(
                    "model {} is not downloaded: moqui-ml-helper pull {}",
                    model.id, model.id
                ))
            }
            Status::Partial { .. } => {
                return Err(format!(
                    "model {} is partly downloaded: moqui-ml-helper pull {} resumes it",
                    model.id, model.id
                ))
            }
        }
        let script = script_of(&entry.script, &scripts.dir)?;
        let engine = &self.settings.engine;
        let held_on = |device: Option<DeviceKind>, asked: Option<TensorEngine>| {
            held_on(engine.engine, engine.per_device, asked, device.unwrap_or(engine.device))
        };
        let mut spec = ModelSpec::from_catalog_own(
            entry,
            &self.store,
            script,
            vec![scripts.dir.clone()],
            Some(&model.own),
            &held_on,
        )
        .map_err(|why| format!("model {}: {why}", model.id))?;
        if scripts.carried {
            let carried = entry.script.strip_prefix(FRAMEWORK_ML).and_then(scripts::file);
            let bytes = carried.ok_or_else(|| format!("model {}: the binary carries no {}", model.id, entry.script))?;
            spec.script_sha256 = Some(scripts::sha256_hex(bytes));
        }
        Ok(spec)
    }
}

/// The directory a standalone helper's model scripts are read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptDir {
    pub dir: PathBuf,
    /// The binary's own scripts written out ([`scripts`]), not a directory the settings name.
    pub carried: bool,
}

/// The file of a catalog entry's script `location` in `scripts`, the framework's `ml/` directory: a standalone helper
/// has the framework's scripts alone.
///
/// # Errors
///
/// A script of another component, a path that leaves the directory, or no such file.
pub fn script_of(location: &str, scripts: &Path) -> Result<PathBuf, String> {
    let path = location.strip_prefix(FRAMEWORK_ML).ok_or_else(|| {
        format!(
            "its script {location} is not the framework's ({FRAMEWORK_ML}...), the only scripts a standalone helper \
             has"
        )
    })?;
    check_relative_path(path).map_err(|why| format!("its script {location}: {why}"))?;
    let file = scripts.join(path);
    if !file.is_file() {
        return Err(format!("its script {location} is not there ({})", file.display()));
    }
    Ok(file)
}

/// Where a session on `kind` holds its weights, as the engine places it ([`moqui_ml::device::session_device`]); that
/// engine's CPU when the device does not open (as the session then runs or fails).
fn held_on(engine: TensorEngine, per_device: bool, asked: Option<TensorEngine>, kind: DeviceKind) -> HeldOn {
    use moqui_ml::store::need::{held_on, held_on_device};
    match moqui_ml::device::session_device(engine.into(), per_device, asked.map(Into::into), kind) {
        Ok(device) => held_on_device(&device),
        Err(_) => held_on(asked.unwrap_or(engine).into(), kind),
    }
}

#[cfg(test)]
mod tests;
