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

//! Status is cheap enough to poll during a transfer. A change takes just its model out
//! of circulation, refusing to replace files or settings under an active session.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use moqui_ml_meta::catalog::{self, CatalogEntry, Mode};
use moqui_ml_meta::device::DeviceKind;
use moqui_ml_meta::store::{is_mount_point, location::own_location, OwnLocation, Status};
use moqui_ml_proto::{
    message::Queued,
    types::{FitReport, ModelSpec},
};
use serde_json::{json, Value as Json};

use super::{lock, transfer::Job, Admin, Model, Standalone, State, VERSION};
use crate::api::{config::SERVED, Offered};

pub(super) fn rooted(standalone: &Standalone, path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() || !path.is_dir() {
        return Err("the source must be an absolute directory on this helper".into());
    }
    let real = path.canonicalize().map_err(|e| e.to_string())?;
    if !standalone.store.roots().iter().any(|root| real.starts_with(root)) {
        return Err("the directory must be under one of the helper's model-roots".into());
    }
    Ok(real)
}

pub(super) fn location(standalone: &Standalone, entry: &CatalogEntry, path: &Path) -> Result<OwnLocation, String> {
    let real = rooted(standalone, path)?;
    let mount = is_mount_point(&real);
    own_location(&entry.id, real, None, mount, &standalone.store, &standalone.catalog)
}

impl Admin {
    pub(super) fn status(&self, state: &State) -> Json {
        let mut devices = state.hello.devices.clone();
        for device in &mut devices {
            if let Some(memory) = device
                .kind
                .known()
                .filter(|kind| *kind != DeviceKind::Cpu)
                .and_then(|kind| state.engine.device_memory(kind))
            {
                device.total_bytes = memory.total_bytes.or(device.total_bytes);
                device.free_bytes = memory.available_bytes;
            }
        }
        let queued: Vec<_> = Mode::ALL
            .into_iter()
            .filter_map(|mode| {
                let waiting = state.engine.queued(mode);
                (waiting > 0).then_some(Queued { mode, waiting })
            })
            .collect();
        let loaded = state.engine.loaded();
        let (models, in_flight) = {
            let offered = lock(&state.models);
            let in_flight: usize = offered.iter().map(|model| Arc::strong_count(model) - 1).sum();
            let models: Vec<_> = offered
                .iter()
                .map(|model| {
                    let spec = &model.spec;
                    let context = lock(&model.info)
                        .as_ref()
                        .and_then(|info| info.context)
                        .or_else(|| spec.settings["max_tokens"].as_u64());
                    let agent = self
                        .standalone
                        .catalog
                        .get(&spec.id)
                        .and_then(|entry| entry.agent.as_ref());
                    json!({"id":spec.id,"mode":spec.mode,"contextLength":context,"vision":model.sees,
                    "agent":agent,"settings":spec.settings})
                })
                .collect();
            (models, in_flight)
        };
        json!({"version":VERSION, "release":state.hello.version,"revision":state.hello.revision,"build":state.hello.built_with,
               "paired":lock(&self.owner).is_some(),"devices":devices,"memory":state.engine.host_memory(),
               "loaded":loaded,"queued":queued,"models":models,"inFlight":in_flight,
               "maxConcurrent":state.engine.config().max_concurrent,"progress":*lock(&self.progress)})
    }

    pub(super) fn catalog(&self, state: &State) -> Json {
        let selected = lock(&self.models).clone();
        let store = &self.standalone.store;
        let models: Vec<_> = self
            .standalone
            .catalog
            .models
            .iter()
            .filter(|item| SERVED.contains(&item.mode))
            .map(|entry| {
                let model = selected.iter().find(|m| m.id == entry.id);
                json!({"id":entry.id,"name":entry.name,"mode":entry.mode,"bytes":entry.download_bytes(),
                "status":store.status(entry),"offered":state.model(&entry.id).is_some(),
                "vision":store.has_vision(entry),"visionBytes":entry.vision.as_ref().map(|v|v.size),
                "inPlace":store.is_in_place(&entry.id),"filesLocation":model.and_then(|m|m.files_location.as_ref()),
                "refused":store.files_refused(&entry.id),"own":model.map(|m|m.own.clone()).unwrap_or_default(),
                "settingsOffered":entry.settings_offered,"defaults":entry.settings,"agent":entry.agent,
                "comparisonGroup":entry.comparison_group,
                "licence":entry.licence,"attribution":entry.attribution,"notice":entry.notice})
            })
            .collect();
        json!({"version":VERSION,"models":models})
    }

    pub(super) fn apply(&self, state: &State, action: &str, body: &Json) -> Result<Json, String> {
        let id = body["model"].as_str().ok_or("name a model")?;
        let entry = self
            .standalone
            .catalog
            .get(id)
            .filter(|item| SERVED.contains(&item.mode))
            .ok_or("unknown or unsupported catalog model")?;
        let mut model = lock(&self.models)
            .iter()
            .find(|model| model.id == id)
            .cloned()
            .unwrap_or_else(|| Model {
                id: id.to_string(),
                ..Default::default()
            });
        if matches!(action, "configure" | "fit" | "place") {
            settings(&mut model, entry, body, state)?;
        }
        if matches!(action, "fit" | "place") {
            let script = crate::standalone::script_of(&entry.script, &self.scripts.dir)?;
            let device = state.engine.config().device;
            let spec = ModelSpec::from_catalog_own(
                entry,
                &self.standalone.store,
                script,
                vec![self.scripts.dir.clone()],
                Some(&model.own),
                &|kind| moqui_ml::store::need::held_on(kind.unwrap_or(device)),
            )?;
            let report: FitReport = state.engine.fit_spec(&spec.into()).into();
            return Ok(json!(report));
        }
        if action == "load" {
            let offered = state.model(id).ok_or("configure or download this model first")?;
            let session = state
                .engine
                .open(&offered.spec, "manager", json!({}))
                .map_err(|e| e.to_string())?;
            if entry.mode == Mode::Chat {
                super::super::calls::chat_info(&offered, &session);
            }
            return Ok(json!({"model":id,"loaded":true}));
        }
        let old = {
            let mut offered = lock(&state.models);
            if let Some(index) = offered.iter().position(|item| item.spec.id == id) {
                if Arc::strong_count(&offered[index]) > 1 {
                    return Err("the model has active calls".into());
                }
                Some(offered.remove(index))
            } else {
                None
            }
        };
        let result = self.change(state, entry, model, action, body);
        *lock(&self.progress) = Json::Null;
        // A failed change restores the old offer only when its files are still
        // present. The engine checks their hashes at open.
        let restore = match &result {
            Ok((next, _)) if action != "unload" => next.clone(),
            _ => old.filter(|_| self.standalone.store.status(entry) == Status::Present),
        };
        if let Some(model) = restore {
            lock(&state.models).push(model);
        }
        result.map(|(_, answer)| answer)
    }

    fn change(
        &self,
        state: &State,
        entry: &CatalogEntry,
        mut model: Model,
        action: &str,
        body: &Json,
    ) -> Result<(Option<Arc<Offered>>, Json), String> {
        let id = &entry.id;
        let store = &self.standalone.store;
        let unloaded = state.engine.unload(id);
        if state.engine.loaded().iter().any(|loaded| loaded.id == *id) {
            return Err("the model is still in use, try again when it is idle".into());
        }
        if action == "unload" {
            return Ok((None, json!({"model":id,"unloaded":unloaded})));
        }

        let was_external = model.files_location.is_some();
        if action == "configure" {
            if let Some(path) = body.get("filesLocation") {
                model.files_location = serde_json::from_value(path.clone()).map_err(|_| "invalid filesLocation")?;
            }
        }
        let remove = action == "remove";
        if remove {
            model.files_location = None;
        }
        if matches!(action, "pull" | "copy") && was_external {
            return Err("detach the read-only directory first".into());
        }
        if (matches!(action, "pull" | "copy" | "remove" | "check")) && !was_external {
            let source = if action == "copy" {
                Some(
                    body["source"]
                        .as_str()
                        .ok_or("copy needs a source directory or mirror")?
                        .to_string(),
                )
            } else {
                None
            };
            let job = Job {
                action: action.to_owned(),
                model: id.clone(),
                source,
                vision: body["vision"].as_bool().unwrap_or(false),
            };
            *lock(&self.progress) = json!({"id":id,"action":action,"done":0});
            lock(&self.worker).run(&job, &self.progress)?;
        }
        let previous = store
            .own_location(id)
            .map(Ok)
            .or_else(|| store.files_refused(id).map(Err));
        let own = model
            .files_location
            .as_deref()
            .map(|path| location(&self.standalone, entry, path))
            .transpose()?;
        model.files_location = own.as_ref().map(|location| location.dir.clone());
        let changed = store.set_files_in_place(entry, own.map(Ok));
        let result = (|| {
            if model.files_location.is_some() && (changed || action == "check") {
                store.verify(entry).map_err(|e| e.to_string())?;
            }
            let offered = if !remove && store.status(entry) == Status::Present {
                let spec = self.standalone.spec(&model, &self.scripts)?;
                let reasoning = entry
                    .agent
                    .as_ref()
                    .filter(|agent| !agent.reasoning.is_empty())
                    .map(|agent| agent.reasoning.clone().into_iter().collect());
                Some(Arc::new(Offered {
                    sees: spec.sees(),
                    spec: spec.into(),
                    reasoning,
                    info: Mutex::new(None),
                }))
            } else {
                None
            };
            let mut models = lock(&self.models).clone();
            models.retain(|m| m.id != *id);
            if !remove {
                models.push(model);
            }
            let owner = lock(&self.owner).clone().ok_or("pair the helper first")?;
            self.save(owner, models.clone())?;
            *lock(&self.models) = models;
            let answer = json!({"model":id,"offered":offered.is_some(),"detached":was_external&&remove,"status":store.status(entry)});
            Ok((offered, answer))
        })();
        if result.is_err() && changed {
            store.set_files_in_place(entry, previous);
        }
        result
    }
}

fn settings(model: &mut Model, entry: &CatalogEntry, body: &Json, state: &State) -> Result<(), String> {
    let mut own = json!(model.own);
    for name in ["device", "dtype", "contextLength", "settings"] {
        if let Some(value) = body.get(name) {
            own[name] = value.clone();
        }
    }
    model.own = serde_json::from_value(own).map_err(|_| "invalid model settings")?;
    let own = &model.own;
    if let Some(device) = own.device()? {
        if device != DeviceKind::Auto && !state.hello.devices.iter().any(|d| d.kind.known() == Some(device)) {
            return Err("the helper has no such device".into());
        }
    }
    if own
        .dtype
        .as_ref()
        .is_some_and(|dtype| catalog::dtype_name(dtype).is_none())
    {
        return Err("dtype must be f32, f16 or bf16".into());
    }
    if own.context_length == Some(0) {
        return Err("contextLength must be positive".into());
    }
    if let Some(settings) = &own.settings {
        if !settings.is_object() {
            return Err("settings must be an object".into());
        }
    }
    if let Json::Object(merged) = own.merged(&entry.settings) {
        if let Some(error) = catalog::check_settings(&entry.settings_offered, &merged)
            .into_iter()
            .next()
        {
            return Err(error);
        }
    }
    Ok(())
}
