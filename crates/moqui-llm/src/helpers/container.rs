//! This server's local helper in a container (docs/ai/Built-In-Models.md, "The local helper in a container"): an
//! `ml-helper` instance on this machine that reads the server's own model store and answers the `local` endpoint's chat
//! models while it is ready (`super::pool`). The server's own helper process keeps the other modes, and takes the chat
//! models back when the container is switched off or goes offline.

use super::*;

/// The instance's name, and the helper's.
pub(super) const ID: &str = "local-container";
const HOST: &str = "LocalDocker";
const PORT: &str = "8490";
const INSTANCES: &str = "org.moqui.dev.InstanceServices.";

pub(super) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, get_local_helper)?;
    rust_service!(map, switch_local_helper)
}

fn app(f: &EntityFacade) -> Result<Option<EntityValue>, Error> {
    f.find("moqui.server.instance.AppInstance")?
        .eq("appInstanceId", Value::string(ID))
        .disable_authz()
        .one()
}

/// Whether instance `id` reads this server's own model store, which only its local helper in a container does.
pub(super) fn has_the_servers_store(f: &EntityFacade, id: &str) -> Result<bool, Error> {
    let store = f
        .find("moqui.server.instance.AppInstanceHostConfig")?
        .eq("appInstanceId", Value::string(id))
        .eq("hostConfigName", Value::string("ModelStore"))
        .disable_authz()
        .one()?;
    Ok(store.is_some_and(|row| text_of(&row, "hostConfigValue").as_deref() == Some("server")))
}

/// Give the container the settings the models have on the Built-in page, then let the server's own helper unload the
/// chat models the container answers, so that they do not hold the GPU's memory twice. A model whose settings do not
/// apply there keeps its catalog's, with an error in the log.
pub(super) fn take_over(f: &EntityFacade, helper: &mut EntityValue) -> Result<(), Error> {
    let status: Json = text_of(helper, "statusJson")
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let served: Vec<&str> = status["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["mode"] == "chat")
        .filter_map(|model| model["id"].as_str())
        .collect();
    let base = text_of(helper, "baseUrl").unwrap_or_default();
    let key = secrets::named(&key_name(ID, &base, "admin"))
        .ok_or_else(|| Error::new("Missing administration key for this helper address"))?;
    let certificate = text_of(helper, "tlsCertificate");
    let mut changed = false;
    for name in &served {
        let row = match crate::local::rows::read(f, name) {
            Ok(row) => row.filter(|row| !row.is_hand()),
            Err(error) => {
                tracing::error!("the settings of {name} were not read for the helper {ID}: {error}");
                continue;
            }
        };
        let row = row.unwrap_or_default();
        let body = json!({"model": name, "contextLength": row.context_length, "device": row.device,
            "dtype": row.dtype, "settings": row.settings});
        match request(&base, certificate.as_deref(), &key, "configure", &body) {
            Ok(_) => changed = true,
            Err(error) => tracing::error!("the helper {ID} did not take the settings of {name}: {error}"),
        }
    }
    if changed {
        update(f, helper, "status", &Json::Null)?;
    }
    #[cfg(feature = "ml")]
    if let Ok(engine) = crate::local::engine::active() {
        for name in &served {
            engine.unload(name);
        }
    }
    Ok(())
}

fn call(name: &str, input: &Params) -> Out {
    inside(&format!("{INSTANCES}{name}"), input)
}

fn act(action: &str) -> Out {
    call(
        "request#InstanceAction",
        &Params::from([
            ("appInstanceId".into(), Value::string(ID)),
            ("actionEnumId".into(), Value::string(action)),
        ]),
    )
}

/// Make and provision the instance, or start the one that is there. A provision that waits for its lease pairs, and
/// takes over, once an approver opens it.
fn switch_on(f: &EntityFacade, p: &Params) -> Result<String, Error> {
    needs_sealed_storage()?;
    let there = app(f)?;
    let made = there.as_ref().is_some_and(|app| text_of(app, "instanceUuid").is_some());
    if there.is_none() {
        let mut input = Params::from([
            ("appInstanceId".into(), Value::string(ID)),
            ("instanceName".into(), Value::string(ID)),
            ("instanceHostId".into(), Value::string(HOST)),
            ("helperModelStore".into(), Value::string("server")),
            (
                "hostPort".into(),
                Value::string(param(p, "hostPort").unwrap_or_else(|| PORT.to_string())),
            ),
        ]);
        for name in ["instanceImageId", "environmentId"] {
            let value = param(p, name).ok_or_else(|| Error::new("Choose the helper's image and its environment"))?;
            input.insert(name.into(), Value::string(value));
        }
        if let Some(gpu) = param(p, "helperGpu") {
            input.insert("helperGpu".into(), Value::string(gpu));
        }
        call("create#AppInstance", &input)?;
    }
    let asked = act(if made { "IatStart" } else { "IatProvision" })?;
    if asked.get("statusId").map(to_plain_string).as_deref() == Some("IasWaiting") {
        return Ok(
            "Waiting for an approver to open its lease in System \u{203a} Vaults. The server's own helper answers until then."
                .to_string(),
        );
    }
    let Some(mut helper) = row(f, ID)? else {
        return Err(Error::new(
            "The container is there but not paired. See its action's report in System \u{203a} Instances.",
        ));
    };
    if made {
        helper.set("disabled", Value::string("N"));
        helper.update(f)?;
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while let Err(error) = update(f, &mut helper, "status", &Json::Null) {
            if std::time::Instant::now() > deadline {
                return Err(error);
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        take_over(f, &mut helper)?;
    } else if text_of(&helper, "state").as_deref() != Some("ready") {
        return Err(Error::new(
            "The container runs, but its pairing did not finish: the server log says why. Choose Switch back, then Run in the container, to try again. The server's own helper answers until then.",
        ));
    }
    Ok("The local helper runs in a container: it answers the chat models".to_string())
}

/// The server's own helper answers at once, before the container is stopped. The instance and its keys stay for the
/// next time.
fn switch_off(f: &EntityFacade) -> Result<String, Error> {
    if let Some(mut helper) = row(f, ID)? {
        helper.set("disabled", Value::string("Y"));
        helper.update(f)?;
    }
    if app(f)?.is_some_and(|app| text_of(&app, "instanceUuid").is_some()) {
        act("IatStop").map_err(|error| {
            Error::new(format!(
                "The server's own helper answers again, but the container was not stopped: {error}"
            ))
        })?;
    }
    Ok("The server's own helper answers again".to_string())
}

fn switch_local_helper(p: &Params, f: &EntityFacade) -> Out {
    service((|| {
        for permission in ["AgentAdmin", "INSTANCE_ADMIN", "ML_MODEL_ADMIN"] {
            require(permission)?;
        }
        if let Some(env) = app(f)?.and_then(|app| text_of(&app, "environmentId")) {
            check_group(f, &env)?;
        }
        let on = match param(p, "container").as_deref() {
            Some("Y") => true,
            Some("N") => false,
            _ => return Err(Error::new("container is Y or N")),
        };
        if let Some(env) = param(p, "environmentId").filter(|_| on) {
            check_group(f, &env)?;
        }
        let _guard = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let text = if on { switch_on(f, p)? } else { switch_off(f)? };
        Ok(Params::from([("resultText".into(), Value::string(text))]))
    })())
}

/// The state of the local helper for the Built-in page, with what its form offers. No secret and no request to the
/// helper.
fn get_local_helper(_: &Params, f: &EntityFacade) -> Out {
    service((|| {
        require("AgentAdmin")?;
        let helper = row(f, ID)?;
        let app = app(f)?;
        let on = helper
            .as_ref()
            .is_some_and(|row| flag_of(row, "disabled") != Some(true) && flag_of(row, "localRole") == Some(true));
        let state = helper
            .as_ref()
            .and_then(|row| text_of(row, "state"))
            .unwrap_or_default();
        let list = |entity: &str, id: &str, kind: Option<&str>| -> Result<Value, Error> {
            let mut find = f.find(entity)?.disable_authz().order_by(id, false);
            if let Some(kind) = kind {
                find = find.eq("instanceKindId", Value::string(kind));
            }
            let rows = find.list()?;
            Ok(Value::List(
                rows.values()
                    .iter()
                    .map(|row| {
                        let key = text_of(row, id).unwrap_or_default();
                        let label = text_of(row, if kind.is_some() { "imageName" } else { "environmentName" });
                        from_json(&json!({"id": key, "label": label.unwrap_or_else(|| key.clone())}))
                    })
                    .collect(),
            ))
        };
        let may_switch = ["ML_MODEL_ADMIN", "INSTANCE_ADMIN"]
            .iter()
            .all(|permission| moqui_core::user::has_permission(permission).unwrap_or(false));
        Ok(Params::from([
            ("container".into(), Value::Bool(on)),
            ("answers".into(), Value::Bool(on && state == "ready")),
            ("state".into(), Value::string(state)),
            ("made".into(), Value::Bool(app.is_some())),
            ("maySwitch".into(), Value::Bool(may_switch)),
            (
                "images".into(),
                list(
                    "moqui.server.instance.InstanceImage",
                    "instanceImageId",
                    Some("ml-helper"),
                )?,
            ),
            (
                "environments".into(),
                list("moqui.server.instance.InstanceEnvironment", "environmentId", None)?,
            ),
        ]))
    })())
}

#[cfg(test)]
#[path = "container_tests.rs"]
mod tests;
