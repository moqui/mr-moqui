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

//! A built-in model's setup page (System › LLM and Agents › Models › Built-in › Set up; plans/archive/Qwen4-Local.md §6,
//! "Setting up a local model"; the `ml` feature): the settings its catalog entry offers ([`OfferedSetting`]), each
//! shown with its value and set or cleared one at a time, checked as its type says; its own plan at those settings
//! before a load (the helper's `ask_place` answer, [`PlanReport`]) and its last load's refusal with its numbers; the
//! GPU helper build it wants when that is not here; and an `LlmModel` on the local endpoint for agents, made from its
//! catalog entry's `agent` defaults. Reference: docs/ai/Built-In-Models.md, "Setting up a model".

use std::collections::BTreeMap;
use std::time::Duration;

use moqui_ml_meta::catalog::{CatalogEntry, Mode, OfferedSetting, SettingKind};
use moqui_ml_meta::device::DeviceKind;
use moqui_ml_meta::store::need::device_class;
use moqui_ml_meta::store::Status;
use moqui_ml_proto::message::Hello;
use moqui_ml_proto::types::{Fit, FitReport, PlanReport};
use serde_json::Value as Json;

use super::engine_side::Here;
use super::{add_error, EntityFacade, LocalModelRow, Value};
use super::{disable_authz, forget, local_endpoint, map, opt, out, registry, size_text, text, Out, Parameters};
use crate::local::{remote, rows};

/// What the page says of when settings take effect.
pub const APPLIED_TEXT: &str = "The settings are read when the model loads: a change applies at its next load. Unload \
     it on the Built-in page to have its next use load it with them.";

/// The settings a model's row gives (its `settingsJson`) with `name` set to `value`, or taken out with none: `None`
/// when nothing is left.
pub fn with_setting(settings: Option<&Json>, name: &str, value: Option<Json>) -> Option<Json> {
    let mut own = settings.and_then(Json::as_object).cloned().unwrap_or_default();
    match value {
        Some(value) => {
            own.insert(name.to_string(), value);
        }
        None => {
            own.remove(name);
        }
    }
    (!own.is_empty()).then_some(Json::Object(own))
}

/// A JSON value as the page shows it: a string without its quotes.
fn shown(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// One row of the settings list: the setting, its value set here (else the catalog's, else what an unset one does),
/// what it takes, and the form's value and choices.
pub fn setting_row(id: &str, setting: &OfferedSetting, catalog: &Json, own: Option<&Json>) -> Value {
    let set = own
        .and_then(|own| own.get(&setting.name))
        .filter(|value| !value.is_null());
    let default = catalog.get(&setting.name).filter(|value| !value.is_null());
    let (value_text, source) = match (set, default) {
        (Some(value), _) => (shown(value), "Set here"),
        (None, Some(value)) => (shown(value), "The catalog's"),
        (None, None) => (
            setting.unset.clone().unwrap_or_else(|| "the script's own".to_string()),
            "Not set",
        ),
    };
    let choices: Vec<String> = match setting.kind {
        SettingKind::Choice => setting.choices.clone(),
        SettingKind::Boolean => vec!["true".to_string(), "false".to_string()],
        _ => Vec::new(),
    };
    map([
        ("localModelId", Value::string(id)),
        ("settingName", Value::string(&setting.name)),
        ("title", Value::string(setting.title())),
        ("allowedText", Value::string(setting.allowed_text())),
        ("description", opt(setting.description.as_ref())),
        ("valueText", Value::string(value_text)),
        ("sourceText", Value::string(source)),
        ("storedValue", Value::string(set.map(shown).unwrap_or_default())),
        ("pickValue", Value::Bool(!choices.is_empty())),
        (
            "choiceList",
            Value::List(
                choices
                    .into_iter()
                    .map(|choice| map([("choice", Value::string(choice))]))
                    .collect(),
            ),
        ),
    ])
}

/// The plan's answer as lines for the page: what goes on each device, what stays in RAM, and the contexts with
/// their caches.
pub fn plan_lines(plan: &PlanReport) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(devices) = &plan.glimmer {
        lines.push(format!(
            "{} contexts of {} tokens. Global cache {}, local windows up to 2,048 tokens. Cache totals include all contexts.",
            plan.contexts, plan.context, plan.kv_cache
        ));
        for d in devices {
            let total = d.weights + d.global_kv + d.window_kv + d.drafter + d.vision + d.working;
            lines.push(format!(
                "{} uses {} including weights {}, global cache {}, window cache {}, drafter {}, vision {} and working space {}",
                d.device, size_text(total), size_text(d.weights), size_text(d.global_kv), size_text(d.window_kv),
                size_text(d.drafter), size_text(d.vision), size_text(d.working)
            ));
        }
        return lines;
    }
    if plan.device == "cpu" {
        lines.push(format!(
            "On the CPU: the whole model in RAM, the experts of its {} layers {}",
            plan.layers,
            size_text(plan.host_experts)
        ));
    } else {
        let used = plan.fixed + plan.device_experts + plan.prompt_copy;
        let copy = if plan.prompt_copy > 0 {
            format!(
                ", and {} kept to copy a layer up for a prompt",
                size_text(plan.prompt_copy)
            )
        } else {
            String::new()
        };
        lines.push(format!(
            "On {}: {} of the {} it may use, {} left free: the weights besides the experts, the caches and the \
             working area {}, the experts of {} of its {} layers {}{copy}",
            plan.device,
            size_text(used),
            size_text(plan.budget),
            size_text(plan.device_free),
            size_text(plan.fixed),
            plan.device_layers,
            plan.layers,
            size_text(plan.device_experts)
        ));
    }
    if let Some(second) = &plan.second_device {
        lines.push(format!(
            "On {second}: the first {} layers whole, {} of the {} it may use, {} left free",
            plan.second_layers,
            size_text(plan.second_used),
            size_text(plan.second_budget),
            size_text(plan.second_free)
        ));
    }
    if plan.cpu_layers > 0 && plan.device != "cpu" {
        lines.push(format!(
            "In RAM: the experts of the first {} layers, {}",
            plan.cpu_layers,
            size_text(plan.host_experts)
        ));
    }
    lines.push(format!(
        "{} context{} of {} tokens ({}), their caches {} (the attention cache at {}, QSA's block keys at f32)",
        plan.contexts,
        if plan.contexts == 1 { "" } else { "s" },
        plan.context,
        match (plan.contexts_chosen, plan.reserve_others, &plan.contexts_limit) {
            (false, _, _) => "as set".to_string(),
            (true, 0, Some(limit)) => format!("chosen: {limit}"),
            (true, 0, None) => "chosen from the memory the weights leave".to_string(),
            (true, kept, _) => format!(
                "chosen from the memory the weights leave, keeping {} on each GPU it uses for the other models",
                size_text(kept)
            ),
        },
        size_text(plan.cache),
        plan.kv_cache
    ));
    if let Some(vision) = &plan.vision {
        lines.push(format!("Images: {vision}"));
    }
    lines
}

/// The helper build a model wants and how to get it, when the helper here has no GPU of its kind: a model meant for a
/// GPU alone (`devices` `["gpu"]`) wants one of the classes it keeps up on (`keeps_up_on`; CUDA when it names none).
/// `gpus` are the device classes of the GPUs the helper's hello named, as `keeps_up_on` names them (an integrated
/// Vulkan GPU is `vulkan-integrated`; `None` before any hello); `installed` says whether a helper program is beside the
/// server or on its `PATH`. Not installed, it is named with how to build it; installed, with where it is and, when the
/// helper running has no such GPU, why that may be. `None` when nothing is wanted or it is here.
pub fn helper_note(entry: &CatalogEntry, gpus: Option<&[&str]>, installed: &dyn Fn(&str) -> bool) -> Option<String> {
    if !entry.gpu_only() {
        return None;
    }
    let wanted: Vec<&str> = if entry.keeps_up_on.is_empty() {
        vec!["cuda"]
    } else {
        entry.keeps_up_on.iter().map(String::as_str).collect()
    };
    let has = |class: &str| gpus.is_some_and(|gpus| gpus.contains(&class));
    if wanted.iter().any(|class| has(class)) {
        return None;
    }
    let mut said = Vec::new();
    for class in &wanted {
        let (what, program, build) = match *class {
            "cuda" => (
                "a CUDA GPU",
                remote::CUDA_HELPER,
                "./moq build --ml-helper cuda, with a CUDA toolkit no newer than the driver's CUDA (nvidia-smi says \
                 the driver's; docs/Build-Test.md, A CUDA build)",
            ),
            "vulkan" => {
                // Vulkan is the default helper's, built where glslc is (plans/archive/Candle-Vulkan.md V6)
                said.push(format!(
                    "{} runs on a GPU through Vulkan, which the default model helper ({}) has when it was built where \
                     glslc is (./moq build says so when it is not; docs/Build-Test.md, The ML helpers) and the \
                     machine has a Vulkan driver for its GPU{}.",
                    entry.name,
                    remote::CPU_HELPER,
                    if gpus.is_some() {
                        ": the helper running has none"
                    } else {
                        ""
                    }
                ));
                continue;
            }
            "metal" => {
                said.push(format!(
                    "{} runs on a Mac's GPU (Metal), which the macOS build of the model helper has",
                    entry.name
                ));
                continue;
            }
            _ => continue,
        };
        let program_path = moqui_helper::lookup::helper_command("", program);
        if !installed(&program_path) {
            said.push(format!(
                "{} runs on {what}, by the model helper's GPU build {program}, which is not beside the server or on \
                 its PATH: build it with {build}. ml@helper auto takes it when its GPU works.",
                entry.name
            ));
        } else if gpus.is_some() {
            said.push(format!(
                "{} runs on {what}, and the model helper running has none: {program} is installed ({program_path}), \
                 but ml@helper names another program or its GPU did not open (the server's log says which).",
                entry.name
            ));
        } else {
            said.push(format!(
                "{} runs on {what}, by the model helper's GPU build {program} ({program_path}), which ml@helper auto \
                 takes when its GPU works; no helper has started yet.",
                entry.name
            ));
        }
    }
    (!said.is_empty()).then(|| said.join(" "))
}

/// The class of each GPU a helper's hello names, as family_order takes it.
fn gpu_classes(hello: &Hello) -> Vec<&'static str> {
    hello
        .devices
        .iter()
        .filter_map(|device| device.kind.known().map(|kind| (kind, device.integrated == Some(true))))
        .filter(|(kind, _)| *kind != DeviceKind::Cpu)
        .filter_map(|(kind, integrated)| device_class(kind, integrated))
        .collect()
}

/// Why catalog model `name` cannot run here now, at its settings: the helper has no GPU of its kind, or there is no room
/// for it. The helper is started to ask, and nothing is loaded. `None` when it can, or it is not a catalog model.
pub fn cannot_run(name: &str) -> Option<String> {
    let here = crate::local::engine::active().ok()?;
    let entry = here.catalog().get(name)?;
    let gpus = here
        .engine()
        .hello_within(Duration::from_secs(30), None)
        .map(|hello| gpu_classes(&hello));
    let loaded = here.engine().loaded().iter().any(|model| model.id == entry.id);
    let report = (!loaded).then(|| here.fit_report(name)).flatten();
    helper_note(entry, gpus.as_deref(), &remote::installed).or_else(|| no_room(&entry.name, report.as_ref()?))
}

/// Why a model does not fit, by its own plan's refusal or the check of its need.
fn no_room(name: &str, report: &FitReport) -> Option<String> {
    if let Some(plan) = &report.plan {
        return plan.refused.clone();
    }
    (report.fit == Fit::TooLarge).then(|| {
        let free = report
            .free
            .map_or_else(String::new, |free| format!(", {} free", size_text(free)));
        format!(
            "{name} does not fit on {}: needs {}{free}",
            report.device.as_deref().unwrap_or("the CPU"),
            size_text(report.need.total())
        )
    })
}

/// How long ago, for the page: `40 s ago`, `12 min ago`, `3 h ago`.
fn ago(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    match seconds {
        0..=59 => format!("{seconds} s ago"),
        60..=5999 => format!("{} min ago", seconds / 60),
        6000..=172_799 => format!("{} h ago", seconds / 3600),
        _ => format!("{} days ago", seconds / 86_400),
    }
}

/// When the files of catalog model `id` were last found to be the catalog's.
pub fn checked_text(engine: &crate::local::engine::BuiltIn, id: &str) -> String {
    let at = engine.files_checked(id).and_then(|at| u64::try_from(at).ok());
    let since = at.and_then(|at| (std::time::UNIX_EPOCH + Duration::from_millis(at)).elapsed().ok());
    since.map_or_else(
        || "Its files are read whole and checked at its next load.".to_string(),
        |since| {
            format!(
                "Its files were checked against the catalog's SHA-256 {}, and did not change since.",
                ago(since)
            )
        },
    )
}

/// The context window of a chat model for agents: its row's `contextLength`, else its settings' `max_tokens`, else 8192.
pub fn context_window(entry: &CatalogEntry, row: Option<&LocalModelRow>) -> u64 {
    row.and_then(|row| row.context_length)
        .map(u64::from)
        .or_else(|| row.and_then(|r| r.settings.as_ref())?.get("max_tokens")?.as_u64())
        .or_else(|| entry.settings.get("max_tokens").and_then(Json::as_u64))
        .unwrap_or(8192)
}

/// The entry a page's id names, or an error said and `None`.
fn entry_of<'a>(here: &'a Here, id: Option<&str>) -> Option<&'a CatalogEntry> {
    let Some(id) = id else {
        add_error("localModelId is required");
        return None;
    };
    let entry = here.catalog.get(id);
    if entry.is_none() {
        add_error(format!(
            "{id} is in no model catalog: only a catalog model is set up here"
        ));
    }
    entry
}

/// Comparison groups are independent of the runtime's device-based family resolution.
fn variants(
    here: &Here,
    facade: &EntityFacade,
    entry: &CatalogEntry,
    current: Option<&LocalModelRow>,
) -> Result<(Vec<Value>, String), moqui_lib::error::Error> {
    let Some(group) = &entry.comparison_group else {
        return Ok((Vec::new(), String::new()));
    };
    let context = context_window(entry, current);
    let speeds = rows::speeds(facade)?;
    let mut choices = Vec::new();
    let mut list = Vec::new();
    for candidate in here
        .catalog
        .models
        .iter()
        .filter(|c| c.comparison_group.as_ref() == Some(group) && c.mode == entry.mode)
    {
        let mut settings = rows::read(facade, &candidate.id)?.unwrap_or_default();
        settings.context_length = u32::try_from(context).ok();
        let report = match &here.engine {
            Ok(engine) => engine.preview_fit(candidate, &settings, || here.memory()),
            Err(_) => here.fit_of(&candidate.id, Some(&settings)),
        };
        let bytes = candidate.download_bytes();
        let fits = report
            .as_ref()
            .is_some_and(|r| r.fit == Fit::Fits && r.plan.as_ref().is_none_or(|p| p.refused.is_none()));
        choices.push((candidate.name.as_str(), bytes, fits));
        let speed = speeds
            .iter()
            .filter(|s| s.id == candidate.id)
            .map(|s| format!("{:.1} {} ({})", s.rate, s.unit, s.device))
            .collect::<Vec<_>>()
            .join(", ");
        let speed = if speed.is_empty() {
            "Not measured".to_string()
        } else {
            speed
        };
        let mut fields = super::engine_side::fit_fields(report.as_ref()).to_vec();
        fields.extend([
            ("variantId", Value::string(&candidate.id)),
            ("variantName", Value::string(&candidate.name)),
            ("sizeText", Value::string(size_text(bytes))),
            ("lastSpeed", Value::string(speed)),
        ]);
        list.push(map(fields));
    }
    Ok((list,format!("Built-in helper, {context} tokens. Each variant keeps its own device settings. Fit is estimated until the helper can read the model files. {} Your selection is unchanged.",super::comparison_note(&choices))))
}

/// `get#LocalModelSetup`: catalog model `localModelId`'s setup (AgentAdmin): its settings, its plan or why there is
/// none, its last load's refusal, the helper build it wants, and its `LlmModel` for agents. With `settingName`, that
/// setting's row alone (a drop-down's choices), nothing asked of the engine.
pub(super) fn get(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(here) = Here::of_current() else {
        return Ok(BTreeMap::new());
    };
    let id = text(parameters, "localModelId");
    let Some(entry) = entry_of(&here, id.as_deref()) else {
        return Ok(BTreeMap::new());
    };
    let row = rows::read(facade, &entry.id)?.filter(|row| !row.is_hand());
    let own = row.as_ref().and_then(|row| row.settings.as_ref());
    let only = text(parameters, "settingName");
    let settings: Vec<Value> = entry
        .settings_offered
        .iter()
        .filter(|setting| only.as_ref().is_none_or(|name| *name == setting.name))
        .map(|setting| setting_row(&entry.id, setting, &entry.settings, own))
        .collect();
    if only.is_some() {
        return Ok(out([("settingList", Value::List(settings))]));
    }
    let status = here.store.status(entry);
    let places_itself = entry.settings.get("places_itself").and_then(Json::as_bool) == Some(true);
    let engine = here.engine.as_ref().ok();
    let loaded = engine.is_some_and(|engine| engine.engine().loaded().iter().any(|model| model.id == entry.id));
    let (variants, comparison) = variants(&here, facade, entry, row.as_ref())?;
    let active = engine.filter(|_| loaded).and_then(|eng| eng.opened_settings(&entry.id));
    let own = row.as_ref().map(LocalModelRow::own_settings).unwrap_or_default();
    let saved = (own.device().ok().flatten(), own.merged(&entry.settings));
    let report = here.fit_of(&entry.id, row.as_ref());
    let plan = report.as_ref().and_then(|report| report.plan.as_ref());
    let plan_note = match (plan, &here.engine) {
        _ if !places_itself => String::new(),
        (Some(_), _) => String::new(),
        (None, Err(why)) => format!("The built-in engine is not running, so it plans nothing: {why}"),
        (None, Ok(_)) if loaded => "It is loaded: its plan is worked out again before its next load.".to_string(),
        (None, Ok(_)) if status != Status::Present => {
            "Its plan is worked out from its files' header once they are here (download it from the catalog)."
                .to_string()
        }
        (None, Ok(_)) => {
            "Its plan is the model helper's answer, and the helper is not running: it starts at the first \
             use of a built-in model (Load or Try it on the Built-in page), and the plan shows here then."
                .to_string()
        }
    };
    let refused = engine.and_then(|engine| engine.refusal(&entry.id)).map(|refused| {
        format!(
            "Its last load, {}, was refused: {}",
            ago(refused.at.elapsed()),
            refused.message
        )
    });
    let gpus = engine
        .and_then(|engine| engine.engine().hello())
        .map(|hello| gpu_classes(&hello));
    let helper = helper_note(entry, gpus.as_deref(), &remote::installed);
    let fit_text = report.as_ref().map_or_else(String::new, |report| {
        let free = match (report.free, report.total) {
            (Some(free), Some(total)) => format!(", {} of {} free", size_text(free), size_text(total)),
            _ => String::new(),
        };
        format!(
            "{}: needs {}{free}",
            report
                .device
                .as_deref()
                .map_or("In memory".to_string(), |d| format!("On {d}")),
            size_text(report.need.total())
        )
    });
    // its LlmModel for agents: one on the local endpoint that names it
    let registry = registry(facade);
    let endpoint = registry.as_ref().and_then(local_endpoint);
    let agent_model = match (&registry, &endpoint) {
        (Some(registry), Some(endpoint)) => registry
            .models
            .values()
            .find(|model| &model.conf.endpoint == endpoint && model.conf.name == entry.id)
            .map(|model| model.conf.id.clone()),
        _ => None,
    };
    let chat = entry.mode == Mode::Chat;
    let agent_text = match (&agent_model, chat, &endpoint) {
        (_, false, _) => String::new(),
        (Some(model), true, _) => format!(
            "Agents use it as model {model} on the local endpoint: bind Assist or another feature to it on the Models \
             page, or with Bind on the Built-in page."
        ),
        (None, true, None) => "There is no endpoint of protocol local to make a model for agents on.".to_string(),
        (None, true, Some(_)) => {
            "No model on the local endpoint names it yet: make one for agents to bind Assist and the other features \
             to it."
                .to_string()
        }
    };
    let plan_lines: Vec<Value> = plan
        .filter(|plan| plan.refused.is_none())
        .map(plan_lines)
        .unwrap_or_default()
        .into_iter()
        .map(|line| map([("line", Value::string(line))]))
        .collect();
    Ok(out([
        ("localModelId", Value::string(&entry.id)),
        ("name", Value::string(&entry.name)),
        ("mode", Value::string(entry.mode.name())),
        ("description", opt(entry.description.as_ref())),
        ("installed", Value::Bool(status == Status::Present)),
        ("loaded", Value::Bool(loaded)),
        ("appliedText", Value::string(APPLIED_TEXT)),
        ("variantList", Value::List(variants)),
        ("comparisonText", Value::string(comparison)),
        (
            "activeText",
            Value::string(match active {
                Some(current) if current == saved => "The last open used these settings.".to_string(),
                Some((device, current)) => format!(
                    "Pending changes. The last open used {} with {current}",
                    device.unwrap_or(here.settings.device).name()
                ),
                None if loaded => "The model is loaded. Its active settings are unavailable.".to_string(),
                None => "The model is unloaded. Saved settings apply at the next load.".to_string(),
            }),
        ),
        (
            "checkedText",
            opt(engine
                .filter(|_| status == Status::Present)
                .map(|engine| checked_text(engine, &entry.id))),
        ),
        ("settingList", Value::List(settings)),
        ("placesItself", Value::Bool(places_itself)),
        ("planList", Value::List(plan_lines)),
        (
            "planText",
            opt(plan.filter(|plan| plan.refused.is_none()).map(|plan| &plan.text)),
        ),
        (
            "planRefused",
            opt(plan
                .and_then(|plan| plan.refused.as_ref())
                .map(|why| format!("At these settings the plan refuses it: {why}"))),
        ),
        ("planNote", Value::string(plan_note)),
        ("fitText", Value::string(fit_text)),
        ("refusedText", opt(refused)),
        ("helperText", opt(helper)),
        ("agentModelId", opt(agent_model.as_ref())),
        ("agentText", Value::string(agent_text)),
        (
            "canMakeAgent",
            Value::Bool(chat && agent_model.is_none() && endpoint.is_some()),
        ),
    ]))
}

/// `store#LocalModelSetting`: one offered setting of catalog model `localModelId` (AgentAdmin), `value` read as its
/// type and checked; empty clears it. It goes on the row's `settingsJson`, read at the model's next load.
pub(super) fn store(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(here) = Here::of_current() else {
        return Ok(BTreeMap::new());
    };
    let Some(entry) = entry_of(&here, text(parameters, "localModelId").as_deref()) else {
        return Ok(BTreeMap::new());
    };
    let Some(name) = text(parameters, "settingName") else {
        add_error("settingName is required");
        return Ok(BTreeMap::new());
    };
    let Some(setting) = entry.settings_offered.iter().find(|setting| setting.name == name) else {
        add_error(format!(
            "{} offers no setting {name}: set it in the JSON of its settings",
            entry.id
        ));
        return Ok(BTreeMap::new());
    };
    let value = match setting.read(&text(parameters, "value").unwrap_or_default()) {
        Ok(value) => value,
        Err(why) => {
            add_error(why);
            return Ok(BTreeMap::new());
        }
    };
    let _authz = disable_authz();
    let mut row = match facade
        .find(rows::LOCAL_MODEL)?
        .eq("localModelId", Value::string(&entry.id))
        .use_cache(false)
        .disable_authz()
        .one()?
    {
        Some(row) => row,
        None => {
            let mut row = facade.make_value(rows::LOCAL_MODEL)?;
            row.set("localModelId", Value::string(&entry.id));
            row
        }
    };
    let current = LocalModelRow::of_value(&row);
    let settings = with_setting(current.settings.as_ref(), &name, value.clone());
    row.set("settingsJson", opt(settings.as_ref().map(Json::to_string)));
    row.create_or_update(facade)?;
    forget(&entry.id);
    Ok(out([(
        "valueText",
        Value::string(value.as_ref().map_or_else(|| "cleared".to_string(), shown)),
    )]))
}

/// `create#LocalModelAgentModel`: an `LlmModel` on the local endpoint for catalog chat model `localModelId`
/// (AgentAdmin), so agents and the other features can bind it: its id the model's (else `local-<id>`), its tier, most
/// output and reasoning levels its catalog entry's `agent` (else `fast`, a quarter of its context at most 4096, none),
/// its context window its context length. Refused for a model that is not a chat model and when a model on the local
/// endpoint names it already.
pub(super) fn create_agent_model(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(here) = Here::of_current() else {
        return Ok(BTreeMap::new());
    };
    let Some(entry) = entry_of(&here, text(parameters, "localModelId").as_deref()) else {
        return Ok(BTreeMap::new());
    };
    if entry.mode != Mode::Chat {
        add_error(format!(
            "{} is not a chat model (its mode is {}): a model for agents is a chat model",
            entry.id, entry.mode
        ));
        return Ok(BTreeMap::new());
    }
    let Some(registry) = registry(facade) else {
        return Ok(BTreeMap::new());
    };
    let Some(endpoint) = local_endpoint(&registry) else {
        add_error("There is no endpoint of protocol local in the llm-facade conf or the LlmEndpoint rows");
        return Ok(BTreeMap::new());
    };
    let naming = registry
        .models
        .values()
        .find(|model| model.conf.endpoint == endpoint && model.conf.name == entry.id);
    if let Some(model) = naming {
        add_error(format!(
            "Model {} on the local endpoint names {} already: change it on the Models page",
            model.conf.id, entry.id
        ));
        return Ok(BTreeMap::new());
    }
    let Some(model_id) = [entry.id.clone(), format!("local-{}", entry.id)]
        .into_iter()
        .find(|id| id.len() <= rows::MAX_ID && !registry.models.contains_key(id))
    else {
        add_error(format!(
            "The ids {0} and local-{0} are other models': add one on the Models page",
            entry.id
        ));
        return Ok(BTreeMap::new());
    };
    let row_settings = rows::read(facade, &entry.id)?.filter(|row| !row.is_hand());
    let context = context_window(entry, row_settings.as_ref());
    let _authz = disable_authz();
    let mut row = facade.make_value("moqui.llm.LlmModel")?;
    row.set("modelId", Value::string(&model_id));
    row.set("llmEndpointId", Value::string(&endpoint));
    row.set("providerModel", Value::string(&entry.id));
    row.set("description", Value::string(format!("Built-in model {}", entry.name)));
    apply_defaults(&mut row, entry, context);
    row.create(facade)?;
    Ok(out([("modelId", Value::string(model_id))]))
}

/// Shared by Bind and Make a model for agents, only for a newly created catalog chat model.
pub(super) fn apply_defaults(row: &mut moqui_core::entity::EntityValue, entry: &CatalogEntry, context: u64) {
    let defaults = entry.agent.clone().unwrap_or_default();
    let max_output = defaults.max_output.unwrap_or((context / 4).min(4096));
    row.set("tier", Value::string(defaults.tier.as_deref().unwrap_or("fast")));
    row.set("contextWindow", Value::I64(i64::try_from(context).unwrap_or(i64::MAX)));
    row.set("maxOutput", Value::I64(i64::try_from(max_output).unwrap_or(i64::MAX)));
    if !defaults.reasoning.is_empty() {
        let reasoning: serde_json::Map<String, Json> = defaults.reasoning.into_iter().collect();
        row.set("reasoningJson", Value::string(Json::Object(reasoning).to_string()));
    }
}

/// The problems of a catalog model's `settingsJson` against the settings its entry offers (none for another model).
pub(super) fn offered_problems(id: &str, settings: &serde_json::Map<String, Json>) -> Vec<String> {
    Here::of_current()
        .and_then(|here| {
            here.catalog
                .get(id)
                .map(|entry| moqui_ml_meta::catalog::check_settings(&entry.settings_offered, settings))
        })
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "admin_setup_tests.rs"]
mod tests;
