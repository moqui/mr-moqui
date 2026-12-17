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

//! The readiness of the built-in models (plans/archive/Machine-Learning.md §2.6, "Not bound, or not downloaded"): the
//! readiness provider `llm.localModels` (framework data/AdminConfigurationData.xml), whose warnings show under "Needs
//! attention" on the System home. One check per feature bound to a model on the local endpoint (the fake engine's
//! aside): a warning when the model cannot answer (`NOT_BUILT_IN`: no engine in this binary or process;
//! `NOT_IN_CATALOG`: its name is in no component's catalog; `NOT_DOWNLOADED`: its files are not in the store), ready
//! otherwise; and one ready check when no feature is bound to one.

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value, ValueMap};

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;

use super::{engine_for, is_fake, is_local, LocalError};
use crate::registry::Registry;

/// The provider key and the check key of the summary.
pub const PROVIDER: &str = "llm.localModels";

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, LibError>;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, check_local_model_readiness)
}

/// One readiness check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub key: String,
    pub title: String,
    pub state: &'static str,
    pub reason: Option<&'static str>,
    pub message: String,
    pub subject: String,
}

/// The checks of `registry`'s bindings: one per feature bound to a local model, or one saying none is.
pub fn checks(registry: &Registry) -> Vec<Check> {
    let engine = engine_state();
    let mut checks = Vec::new();
    for feature in registry.bindings.keys() {
        let Ok(target) = registry.resolve_feature(feature) else {
            continue;
        };
        if !is_local(&target) || is_fake(&target.model.name) {
            continue;
        }
        let model = &target.model;
        let name = if model.name.is_empty() {
            "(no name)"
        } else {
            model.name.as_str()
        };
        let (state, reason, message) = match (engine_for(model), &engine) {
            (Err(LocalError::Invalid(why)), _) => ("warning", Some("INVALID_NAME"), why),
            (_, Err(why)) => (
                "warning",
                Some("NOT_BUILT_IN"),
                format!("Feature {feature} is bound to {name} on the built-in engine, which cannot answer: {why}"),
            ),
            (Err(error), _) => (
                "warning",
                Some("NOT_BUILT_IN"),
                format!(
                    "Feature {feature} is bound to {name} on the built-in engine, which cannot answer: {}",
                    error.message()
                ),
            ),
            (Ok(local), Ok(arrives)) => {
                let status = local.status(model);
                if !status.built_in {
                    (
                        "warning",
                        Some("NOT_IN_CATALOG"),
                        format!(
                            "Feature {feature} is bound to {name}, which is in no model catalog (a component's ml/catalog.json)"
                        ),
                    )
                } else if !status.downloaded {
                    (
                        "warning",
                        Some("NOT_DOWNLOADED"),
                        match (files_of(name), arrives) {
                            (Files::Refused(why), _) => format!(
                                "Feature {feature} is bound to {name}, which has no files to read until its files \
                                 location is put right or cleared: {why}"
                            ),
                            (Files::Store(dir), Arrives::Copied) => format!(
                                "Feature {feature} is bound to {name}, which is not downloaded; ml@download is \
                                 never, so copy its files into {}",
                                dir.display()
                            ),
                            (Files::Own(dir), Arrives::Copied) => format!(
                                "Feature {feature} is bound to {name}, which is not downloaded; ml@download is \
                                 never, so copy its files into its files location {}",
                                dir.display()
                            ),
                            (Files::Store(_), Arrives::Fetched) => format!(
                                "Feature {feature} is bound to {name}, which is not downloaded: `moqui models fetch {name}` \
                                 (or ml@download auto fetches it at first use)"
                            ),
                            // `moqui models fetch` reads no database: it would write the store, not the location
                            (Files::Own(dir), Arrives::Fetched) => format!(
                                "Feature {feature} is bound to {name}, which is not downloaded into its files location \
                                 {}: Download on System's Built-in page (or ml@download auto fetches it at first use)",
                                dir.display()
                            ),
                        },
                    )
                } else {
                    (
                        "ready",
                        None,
                        format!("Feature {feature} runs on the built-in model {name}"),
                    )
                }
            }
        };
        checks.push(Check {
            key: format!("{PROVIDER}.{feature}"),
            title: format!("Built-in model for {feature}"),
            state,
            reason,
            message,
            subject: format!("Feature {feature}"),
        });
    }
    if checks.is_empty() {
        checks.push(Check {
            key: PROVIDER.to_string(),
            title: "Built-in models".to_string(),
            state: "ready",
            reason: None,
            message: "No feature is bound to a model on the built-in engine".to_string(),
            subject: "Instance".to_string(),
        });
    }
    checks
}

/// How a model that is not downloaded arrives (a build without the engine has none).
#[cfg_attr(not(feature = "ml"), allow(dead_code))]
enum Arrives {
    /// Fetched by an administrator, or at first use with `ml@download` `auto`.
    Fetched,
    /// Copied in by hand: `ml@download` `never`.
    Copied,
}

/// Where a model's files are (a build without the engine has none).
#[cfg_attr(not(feature = "ml"), allow(dead_code))]
enum Files {
    /// Its directory in the store.
    Store(std::path::PathBuf),
    /// Its own files location.
    Own(std::path::PathBuf),
    /// Nowhere: its files location is refused, and why.
    Refused(String),
}

/// Where model `name`'s files are with the engine of this process.
fn files_of(name: &str) -> Files {
    #[cfg(feature = "ml")]
    if let Ok(engine) = super::engine::active() {
        let store = engine.store();
        if let Some(why) = store.files_refused(name) {
            return Files::Refused(why);
        }
        if let Some(dir) = store.files_location(name) {
            return Files::Own(dir);
        }
        return Files::Store(store.location().join(name));
    }
    Files::Store(std::path::PathBuf::from(name))
}

/// How models arrive with the engine of this process, or why there is no engine (off, failed, not built in).
fn engine_state() -> Result<Arrives, String> {
    #[cfg(feature = "ml")]
    {
        super::engine::active().map(|engine| {
            if engine.download() == moqui_ml_proto::types::DownloadPolicy::Never {
                Arrives::Copied
            } else {
                Arrives::Fetched
            }
        })
    }
    #[cfg(not(feature = "ml"))]
    {
        Err("this binary has no built-in engine (the ml feature)".to_string())
    }
}

/// `check#LocalModelReadiness`, the readiness provider `llm.localModels` (`ADMIN_OVERVIEW_VIEW` or `AgentAdmin`).
pub(crate) fn check_local_model_readiness(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let key = parameters.get("providerKey").map(to_plain_string).unwrap_or_default();
    if key != PROVIDER {
        return Err(LibError::new(format!("Unknown built-in model readiness check {key}")));
    }
    let permitted = |name: &str| moqui_core::user::has_permission(name).unwrap_or(false);
    if !permitted("ADMIN_OVERVIEW_VIEW") && !permitted("AgentAdmin") {
        // a refusal of the caller (403), not a fault; Readiness.js reads its reason code
        return Err(moqui_core::context::Error::of_kind(
            moqui_core::context::ErrorKind::Unauthorized,
            "PERMISSION_DENIED: ADMIN_OVERVIEW_VIEW is required",
        )
        .into());
    }
    let llm = ExecutionContext::with_current(|ec| crate::facade(ec.factory()))
        .ok_or_else(|| LibError::new("no execution context"))?;
    let registry = llm.registry(facade);
    let list = checks(&registry)
        .into_iter()
        .map(|check| {
            let mut map = ValueMap::default();
            map.insert("checkKey".to_string(), Value::string(check.key));
            map.insert("title".to_string(), Value::string(check.title));
            map.insert("state".to_string(), Value::string(check.state));
            map.insert(
                "reasonCode".to_string(),
                check.reason.map_or(Value::Null, Value::string),
            );
            map.insert("message".to_string(), Value::string(check.message));
            map.insert("subject".to_string(), Value::string(check.subject));
            Value::Map(map)
        })
        .collect();
    Ok(BTreeMap::from([("checks".to_string(), Value::List(list))]))
}

#[cfg(test)]
#[path = "readiness_tests.rs"]
mod tests;
