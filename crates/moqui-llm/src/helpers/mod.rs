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

//! Management of standalone ML helpers (plans/archive/Candle-Vulkan.md §7). Each belongs to one server.
//! Only the user-facing status is cached. The two credentials stay in the server's sealed secret store.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use moqui_core::context::ExecutionContext;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;
use moqui_core::seal::secrets::{self, helper_key_name as key_name};
use moqui_lib::error::Error;
use moqui_lib::http::RestClient;
use moqui_lib::json::from_json;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};

use crate::conf::ReasoningLevel;
use crate::{flag_of, text_of};

mod container;
mod placement;
pub(crate) mod pool;
pub(crate) const HELPER: &str = "moqui.llm.LlmHelper";
pub(crate) const MEMBER: &str = "moqui.llm.LlmModelServer";
const MODEL: &str = "moqui.llm.LlmModel";
const ACTION: &str = "moqui.server.instance.InstanceAction";
const VERSION: u64 = 1;
const OPS: &[&str] = &[
    "status",
    "models",
    "log",
    "configure",
    "load",
    "unload",
    "fit",
    "place",
    "compare",
    "try",
    "check",
    "pull",
    "copy",
    "remove",
];

type Params = BTreeMap<String, Value>;
type Out = Result<Params, Error>;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, get_ml_helpers)?;
    rust_service!(map, refresh_ml_helpers)?;
    rust_service!(map, manage_ml_helper)?;
    container::register(map)
}

/// A managed helper's reasoning levels: the OpenAI effort of each. The helper maps it to the model's own options.
fn efforts() -> BTreeMap<ReasoningLevel, Json> {
    [
        (ReasoningLevel::None, "none"),
        (ReasoningLevel::Low, "low"),
        (ReasoningLevel::Medium, "medium"),
        (ReasoningLevel::High, "high"),
        (ReasoningLevel::Max, "xhigh"),
    ]
    .into_iter()
    .map(|(level, effort)| (level, json!({"reasoning_effort": effort})))
    .collect()
}

/// Call a service as a part of this one, whose caller's permissions were checked. A nested call checks its own
/// authorization unless the call itself says not to.
fn inside(name: &str, input: &Params) -> Out {
    let options = moqui_core::service::call::CallOptions {
        disable_authz: true,
        ..Default::default()
    };
    moqui_core::service::call::sync_checked(name, input, &options).map_err(|error| Error::new(error.to_string()))
}

fn param(p: &Params, k: &str) -> Option<String> {
    p.get(k)
        .filter(|v| !v.is_null())
        .map(to_plain_string)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn require(permission: &str) -> Result<(), Error> {
    if moqui_core::user::has_permission(permission).unwrap_or(false) {
        Ok(())
    } else {
        Err(Error::new(format!("Managing ML helpers requires {permission}")))
    }
}

fn service(result: Out) -> Out {
    match result {
        Ok(output) => Ok(output),
        Err(e) => {
            ExecutionContext::with_current(|ec| ec.message().add_error(e.to_string()));
            Ok(Params::new())
        }
    }
}

fn address(raw: &str) -> Result<String, Error> {
    let invalid = || {
        Error::new("Use the helper's HTTPS base URL without credentials, query, path or fragment. HTTP is allowed on loopback only.")
    };
    let u = url::Url::parse(raw).map_err(|_| invalid())?;
    let loopback = match u.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    if !(u.scheme() == "https" || (loopback && u.scheme() == "http"))
        || u.host().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
        || u.path() != "/"
        || raw.len() > 255
    {
        return Err(invalid());
    }
    Ok(u.origin().ascii_serialization())
}

fn request(base: &str, cert: Option<&str>, key: &str, operation: &str, body: &Json) -> Result<Json, Error> {
    let url = format!("{}/moqui/v1/{operation}", address(base)?);
    let client = RestClient::new()
        .redirects(0, false)
        .no_proxy(true)
        .deny_link_local_addresses(true)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(
            if matches!(operation, "pull" | "copy" | "load" | "check" | "configure") {
                3600
            } else {
                30
            },
        ))
        .max_response_bytes(8 * 1024 * 1024);
    let client = match cert {
        Some(pem) => client.only_root_certificates_pem(pem.as_bytes()),
        None => client,
    };
    let call = match operation {
        "status" | "models" | "log" => client.get(url),
        _ => client.post(url).json(body),
    };
    let reply = call
        .header("Authorization", format!("Bearer {key}"))
        .send(false)
        .map_err(|_| {
            Error::new(format!(
                "Could not reach the helper for {operation}. Check its address, TLS and network."
            ))
        })?;
    if !(200..300).contains(&reply.status()) {
        return Err(Error::new(format!(
            "The helper refused {operation} (HTTP {})",
            reply.status()
        )));
    }
    let data = reply.body();
    let payload = data
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("data:").map(str::trim).filter(|s| *s != "[DONE]"))
        .unwrap_or(data);
    serde_json::from_str(payload).map_err(|_| Error::new(format!("Invalid helper response to {operation}")))
}

fn row(f: &EntityFacade, id: &str) -> Result<Option<EntityValue>, Error> {
    f.find(HELPER)?.eq("helperId", Value::string(id)).disable_authz().one()
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 32
        && id != "local"
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn stamp() -> Value {
    Value::Timestamp(jiff::Timestamp::now())
}

// An instance's certificate is read from the provisioned record only. A caller cannot supply
// a replacement root or pair a helper on another host with this instance's credentials.
fn instance(f: &EntityFacade, instance_id: &str, base: &str) -> Result<EntityValue, Error> {
    let app = f
        .find("moqui.server.instance.AppInstance")?
        .eq("appInstanceId", Value::string(instance_id))
        .disable_authz()
        .one()?
        .filter(|a| text_of(a, "instanceKindId").as_deref() == Some("ml-helper"))
        .ok_or_else(|| Error::new("Unknown ML helper instance"))?;
    let name = text_of(&app, "instanceName").unwrap_or_default();
    let local = crate::int_of(&app, "hostPort").is_some_and(|p| base == format!("https://127.0.0.1:{p}"));
    if !local && base != format!("https://{name}:8090") {
        return Err(Error::new("The address does not match the helper instance"));
    }
    Ok(app)
}

fn check_environment(f: &EntityFacade, instance_id: &str, base: &str) -> Result<(), Error> {
    let app = instance(f, instance_id, base)?;
    let env = text_of(&app, "environmentId").unwrap_or_default();
    check_group(f, &env)
}

fn check_group(f: &EntityFacade, env: &str) -> Result<(), Error> {
    let environment = f
        .find("moqui.server.instance.InstanceEnvironment")?
        .eq("environmentId", Value::string(env))
        .disable_authz()
        .one()?
        .ok_or_else(|| Error::new("Missing helper environment"))?;
    if let Some(group) = text_of(&environment, "approverUserGroupId") {
        if !moqui_core::user::is_in_group(&group).unwrap_or(false) {
            return Err(Error::new(
                "This action requires membership in the instance environment's approver group",
            ));
        }
    }
    Ok(())
}

fn pair(f: &EntityFacade, p: &Params, id: &str) -> Result<EntityValue, Error> {
    if !valid_id(id) {
        return Err(Error::new(
            "Choose a helper name of 1–32 lower-case letters, digits or hyphens. The name local is reserved.",
        ));
    }
    let base = address(&param(p, "baseUrl").unwrap_or_default())?;
    let bootstrap =
        param(p, "adminPassword").ok_or_else(|| Error::new("Enter the helper's current administration key"))?;
    let instance_id = param(p, "appInstanceId");
    let environment_id = param(p, "environmentId");
    if instance_id.is_some() && environment_id.is_some() {
        return Err(Error::new("The instance already determines the recovery environment"));
    }
    let certificate = instance_id
        .as_deref()
        .map(|app| {
            text_of(&instance(f, app, &base)?, "tlsCertificate")
                .ok_or_else(|| Error::new("The helper instance has no TLS certificate"))
        })
        .transpose()?;
    let admin = key_name(id, &base, "admin");
    let inference = key_name(id, &base, "inference");
    let helper = if let Some(existing) = row(f, id)? {
        if text_of(&existing, "appInstanceId") != instance_id
            || text_of(&existing, "environmentId") != environment_id
            || text_of(&existing, "tlsCertificate") != certificate
            || text_of(&existing, "state").as_deref() != Some("pairing")
            || text_of(&existing, "baseUrl").as_deref() != Some(&base)
        {
            return Err(Error::new(
                "This helper is registered. Refresh it or choose another name.",
            ));
        }
        existing
    } else {
        let status = request(&base, certificate.as_deref(), &bootstrap, "status", &Json::Null)?;
        if status["version"].as_u64() != Some(VERSION) || status["paired"] != false {
            return Err(Error::new(
                "The helper is already paired or has an incompatible admin API",
            ));
        }
        let mut helper = f.make_value(HELPER)?;
        helper.set("helperId", Value::string(id));
        helper.set(
            "description",
            Value::string(param(p, "description").unwrap_or_else(|| id.to_string())),
        );
        helper.set("baseUrl", Value::string(&base));
        if let Some(env) = &environment_id {
            helper.set("environmentId", Value::string(env));
        }
        if let (Some(app), Some(cert)) = (&instance_id, &certificate) {
            helper.set("appInstanceId", Value::string(app));
            helper.set("tlsCertificate", Value::string(cert));
        }
        helper.set("state", Value::string("pairing"));
        // An admin chose this machine for the server's local helper, over a loopback port, so it is local by itself.
        let contained = instance_id
            .as_deref()
            .map_or(Ok(false), |app| container::has_the_servers_store(f, app))?;
        helper.set("isLocal", Value::string(if contained { "Y" } else { "N" }));
        if contained {
            helper.set("localRole", Value::string("Y"));
        }
        helper.create(f)?;
        helper
    };
    // Persist the new pair before changing the remote server. After a lost response Refresh can
    // finish discovery with the stored key. A failed preflight never changes the remote keys.
    let ensure = |name: &str| -> Result<String, Error> {
        let generated = secrets::random_password()?;
        ExecutionContext::with_current(|ec| {
            let keeper = ec.factory().seal_keeper().ok_or_else(|| Error::new("No seal keeper"))?;
            secrets::row_or_create(&keeper, f, name, || generated)
                .map(|key| key.to_string())
                .map_err(|e| Error::new(e.to_string()))
        })
        .ok_or_else(|| Error::new("No server context"))?
    };
    let admin_key = ensure(&admin)?;
    let inference_key = ensure(&inference)?;
    if instance_id.is_some() || environment_id.is_some() {
        // The instance service reads the sealed pair. Never put a credential on a service call.
        let mut input = Params::from([("helperId".into(), Value::string(id))]);
        if let Some(app) = instance_id {
            input.insert("appInstanceId".into(), Value::string(app));
        }
        if let Some(env) = environment_id {
            input.insert("environmentId".into(), Value::string(env));
        }
        inside("org.moqui.dev.InstanceServices.deposit#MlHelperRecovery", &input)
        .map_err(|e| {
            Error::new(format!(
                "Could not deposit the recovery keys. Check the operational vault and retry pairing. {e}"
            ))
        })?;
    }
    request(
        &base,
        certificate.as_deref(),
        &bootstrap,
        "pair",
        &json!({"adminKey":admin_key,"inferenceKey":inference_key}),
    )?;
    Ok(helper)
}

fn model_id(name: &str) -> String {
    if name.len() <= 37 {
        format!("mh-{name}")
    } else {
        format!(
            "mh-{:.32}",
            moqui_lib::codec::hex_encode(&Sha256::digest(name.as_bytes()))
        )
    }
}

fn discover(f: &EntityFacade, id: &str, status: &Json) -> Result<(), Error> {
    let models = status["models"]
        .as_array()
        .ok_or_else(|| Error::new("Missing helper model list"))?;
    let previous = f.find(MEMBER)?.eq("helperId", Value::string(id)).list()?;
    let mut served = BTreeSet::new();
    for model in models {
        let Some(name) = model["id"].as_str().filter(|s| crate::local::valid_name(s)) else {
            continue;
        };
        let mid = model_id(name);
        let mode = model["mode"].as_str().unwrap_or("chat");
        if !matches!(mode, "chat" | "embed" | "stt" | "tts" | "image") {
            continue;
        }
        let result = (|| -> Result<(), Error> {
            if let Some(existing) = f.find(MODEL)?.eq("modelId", Value::string(&mid)).one()? {
                if text_of(&existing, "providerModel").as_deref() != Some(name)
                    || text_of(&existing, "llmEndpointId").as_deref() != Some(pool::POOL)
                {
                    return Err(Error::new("The discovered model id belongs to a manual entry"));
                }
            } else {
                let mut item = f.make_value(MODEL)?;
                item.set("modelId", Value::string(&mid));
                item.set("llmEndpointId", Value::string(pool::POOL));
                item.set("providerModel", Value::string(name));
                item.set("description", Value::string(format!("Managed • {name}")));
                item.set("promptCacheKey", Value::string("Y"));
                if let Some(context) = model["contextLength"].as_i64().filter(|v| *v > 0) {
                    item.set("contextWindow", Value::I64(context));
                }
                if mode == "chat" {
                    if let Some(tier) = model["agent"]["tier"]
                        .as_str()
                        .filter(|s| matches!(*s, "fast" | "balanced" | "thorough"))
                    {
                        item.set("tier", Value::string(tier));
                    }
                    if let Some(max) = model["agent"]["max_output"].as_i64().filter(|n| *n > 0) {
                        item.set("maxOutput", Value::I64(max));
                    }
                    let levels: BTreeMap<_, _> = efforts()
                        .into_iter()
                        .map(|(level, patch)| (level.as_str(), patch))
                        .collect();
                    item.set("reasoningJson", Value::string(json!(levels).to_string()));
                }
                item.create(f)?;
            }
            let mut member = f.make_value(MEMBER)?;
            member.set("modelId", Value::string(&mid));
            member.set("helperId", Value::string(id));
            member.set("available", Value::string("Y"));
            member.set("mode", Value::string(mode));
            member.set("vision", Value::string(if model["vision"] == true { "Y" } else { "N" }));
            member.create_or_update(f)?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                served.insert(mid);
            }
            Err(error) => tracing::error!("helper {id} could not register {name}: {error}"),
        }
    }
    let mut failure = None;
    for member in previous.values() {
        if let Some(mid) = text_of(member, "modelId").filter(|m| !served.contains(m)) {
            let mut removed = member.clone();
            removed.set("available", Value::string("N"));
            if let Err(error) = removed.update(f) {
                tracing::error!("helper {id} could not retire {mid}: {error}");
                failure = Some(error);
            }
        }
    }
    failure.map_or(Ok(()), Err)
}

fn refresh_ml_helpers(_: &Params, f: &EntityFacade) -> Out {
    if !ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false) {
        return Err(Error::new("The ML helper health check is a scheduled operation"));
    }
    for row in f.find(HELPER)?.disable_authz().list()?.values() {
        if crate::flag_of(row, "disabled") == Some(true) || text_of(row, "state").as_deref() == Some("pairing") {
            continue;
        }
        let id = text_of(row, "helperId").unwrap_or_default();
        if let Err(error) = update(f, &mut row.clone(), "poll", &Json::Null) {
            tracing::warn!("ML helper {id} refresh failed: {error}");
        }
    }
    Ok(Params::new())
}

fn update(f: &EntityFacade, helper: &mut EntityValue, op: &str, body: &Json) -> Result<Json, Error> {
    let id = text_of(helper, "helperId").unwrap_or_default();
    let base = text_of(helper, "baseUrl").unwrap_or_default();
    let key = secrets::named(&key_name(&id, &base, "admin"))
        .ok_or_else(|| Error::new("Missing administration key for this helper address"))?;
    let certificate = text_of(helper, "tlsCertificate");
    let status = || request(&base, certificate.as_deref(), &key, "status", &Json::Null);
    let initial = match status() {
        Ok(s) if s["version"].as_u64() == Some(VERSION) && s["paired"] == true => s,
        other => {
            let state = if other.is_err() { "offline" } else { "incompatible" };
            if text_of(helper, "state").as_deref() != Some("pairing") {
                helper.set("state", Value::string(state));
                helper.update(f)?;
            }
            return Err(other
                .err()
                .unwrap_or_else(|| Error::new("The helper has a different API version or has lost its pairing")));
        }
    };
    let (status, result) = if matches!(op, "status" | "poll") {
        (initial, Json::Null)
    } else {
        let result = request(&base, certificate.as_deref(), &key, op, body)?;
        (status()?, result)
    };
    let catalog = if op == "poll" {
        Json::Null
    } else if op == "models" {
        result.clone()
    } else {
        request(&base, certificate.as_deref(), &key, "models", &Json::Null)?
    };
    // The local helper in a container answers the `local` endpoint's own models: it has no pool members.
    if flag_of(helper, "localRole") != Some(true) {
        discover(f, &id, &status)?;
    }
    helper.set("state", Value::string("ready"));
    helper.set("statusJson", Value::string(status.to_string()));
    if !catalog.is_null() {
        helper.set("catalogJson", Value::string(catalog.to_string()));
    }
    helper.set("lastSeen", stamp());
    helper.update(f)?;
    Ok(result)
}

/// The keys of a helper are kept in the sealed store, which must outlast this process.
fn needs_sealed_storage() -> Result<(), Error> {
    let kept = ExecutionContext::with_current(|ec| ec.factory().seal_keeper().is_some_and(|s| !s.is_ephemeral()));
    if kept.unwrap_or(false) {
        Ok(())
    } else {
        Err(Error::new(
            "Initialize persistent sealed storage before pairing helpers",
        ))
    }
}

fn perform(f: &EntityFacade, p: &Params, id: &str, op: &str) -> Result<Json, Error> {
    if op == "pair" {
        needs_sealed_storage()?;
        let mut helper = pair(f, p, id)?;
        let status = update(f, &mut helper, "status", &Json::Null)?;
        if flag_of(&helper, "localRole") == Some(true) {
            container::take_over(f, &mut helper)?;
        }
        return Ok(status);
    }
    let mut helper = row(f, id)?.ok_or_else(|| Error::new("Unknown ML helper"))?;
    match op {
        "local" | "remote" | "enable" | "disable" => {
            let field = if matches!(op, "local" | "remote") {
                "isLocal"
            } else {
                "disabled"
            };
            let yes = matches!(op, "local" | "disable");
            helper.set(field, Value::string(if yes { "Y" } else { "N" }));
            helper.update(f)?;
            Ok(Json::Null)
        }
        "member" => {
            let mid = param(p, "modelId").ok_or_else(|| Error::new("Pick a model"))?;
            let mut member = f
                .find(MEMBER)?
                .eq("helperId", Value::string(id))
                .eq("modelId", Value::string(mid))
                .one()?
                .ok_or_else(|| Error::new("Model not offered by this helper"))?;
            for field in ["priority", "weight"] {
                let n = param(p, field)
                    .and_then(|v| v.parse::<i64>().ok())
                    .filter(|n| (1..=1000).contains(n))
                    .ok_or_else(|| Error::new("Priority and weight must be from 1 to 1000"))?;
                member.set(field, Value::I64(n));
            }
            member.set(
                "disabled",
                Value::string(if param(p, "disabled").as_deref() == Some("Y") {
                    "Y"
                } else {
                    "N"
                }),
            );
            member.update(f)?;
            Ok(Json::Null)
        }
        _ => {
            let mut body = json!({});
            if !matches!(op, "status" | "models" | "log") {
                let model = param(p, "model")
                    .filter(|s| crate::local::valid_name(s))
                    .ok_or_else(|| Error::new("Select a model"))?;
                if op == "try" {
                    return placement::try_chat(f, id, &model, param(p, "prompt"));
                }
                body["model"] = json!(model);
                for field in ["device", "dtype", "source", "filesLocation"] {
                    if let Some(value) = param(p, field) {
                        body[field] = json!(value);
                    }
                }
                if param(p, "detach").as_deref() == Some("Y") {
                    body["filesLocation"] = Json::Null;
                }
                if let Some(n) = param(p, "contextLength") {
                    body["contextLength"] =
                        json!(n.parse::<u64>().map_err(|_| Error::new("Invalid context length"))?);
                }
                if let Some(raw) = param(p, "settingsJson") {
                    body["settings"] = serde_json::from_str::<Json>(&raw)
                        .ok()
                        .filter(Json::is_object)
                        .ok_or_else(|| Error::new("Settings must be a JSON object"))?;
                }
                if op == "configure" && param(p, "resetSettings").as_deref() == Some("Y") {
                    for key in ["device", "dtype", "settings", "contextLength"] {
                        body[key] = Json::Null;
                    }
                }
                if param(p, "vision").as_deref() == Some("Y") {
                    body["vision"] = json!(true);
                }
            }
            if op == "compare" {
                return placement::compare(f, &helper, &body);
            }
            let reply = update(f, &mut helper, op, &body)?;
            if matches!(op, "fit" | "place") {
                return Ok(json!(placement::explanation(&reply)));
            }
            Ok(reply)
        }
    }
}

fn manage_ml_helper(p: &Params, f: &EntityFacade) -> Out {
    service((|| {
        let op = param(p, "operation").unwrap_or_default();
        let id = param(p, "helperId").unwrap_or_default();
        let provision = op == "pair"
            && param(p, "appInstanceId").is_some()
            && ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false);
        if !provision {
            require("AgentAdmin")?;
            require("INSTANCE_ADMIN")?;
            require("ML_MODEL_ADMIN")?;
        }
        let (app, base, environment) = if op == "pair" {
            (
                param(p, "appInstanceId"),
                param(p, "baseUrl"),
                param(p, "environmentId"),
            )
        } else {
            let current = row(f, &id)?.ok_or_else(|| Error::new("Unknown ML helper"))?;
            (
                text_of(&current, "appInstanceId"),
                text_of(&current, "baseUrl"),
                text_of(&current, "environmentId"),
            )
        };
        if let Some(env) = environment {
            check_group(f, &env)?;
        }
        if let Some(app_id) = app.as_deref().filter(|_| !provision) {
            check_environment(f, app_id, base.as_deref().unwrap_or_default())?;
        }
        if !valid_id(&id) {
            return Err(Error::new(
                "Choose a remote helper name of 1–32 lower-case letters, digits or hyphens.",
            ));
        }
        if !OPS.contains(&op.as_str())
            && !matches!(
                op.as_str(),
                "local" | "remote" | "enable" | "disable" | "member" | "pair"
            )
        {
            return Err(Error::new("Unknown ML helper operation"));
        }
        let _guard = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let mut audit = f.make_value(ACTION)?;
        audit.set_sequenced_id_primary(f)?;
        audit.set("actionEnumId", Value::string("IatMlHelper"));
        audit.set("helperId", Value::string(&id));
        if let Some(app) = app {
            audit.set("appInstanceId", Value::string(app));
        }
        audit.set("startDate", stamp());
        audit.set(
            "userId",
            moqui_core::user::current_user_id()?.map_or(Value::Null, Value::string),
        );
        audit.set("statusId", Value::string("IasRunning"));
        audit.set("report", Value::string(format!("ML helper {id}: {op}")));
        audit.create(f)?;
        let result = perform(f, p, &id, &op);
        audit.set("endDate", stamp());
        audit.set(
            "statusId",
            Value::string(if result.is_ok() { "IasDone" } else { "IasFailed" }),
        );
        audit.update(f)?;
        let result = result?;
        let summary = if let Some(text) = result.as_str() {
            text.to_string()
        } else if result.is_null() {
            format!("{id} • {op} complete")
        } else {
            serde_json::to_string_pretty(&result).unwrap_or_default()
        };
        Ok(Params::from([("helperResult".into(), Value::string(summary))]))
    })())
}

fn get_ml_helpers(p: &Params, f: &EntityFacade) -> Out {
    service((|| {
        require("AgentAdmin")?;
        let selected = param(p, "helperId");
        let may_manage = moqui_core::user::has_permission("ML_MODEL_ADMIN").unwrap_or(false)
            && moqui_core::user::has_permission("INSTANCE_ADMIN").unwrap_or(false);
        let mut helpers = Vec::new();
        let mut models = Vec::new();
        let mut members = Vec::new();
        let all = f.find(HELPER)?.disable_authz().order_by("helperId", false).list()?;
        for helper in all.values() {
            let id = text_of(helper, "helperId").unwrap_or_default();
            let read = |key| {
                text_of(helper, key)
                    .and_then(|s| serde_json::from_str::<Json>(&s).ok())
                    .unwrap_or_default()
            };
            let status = read("statusJson");
            let mut info = json!({"helperId":id,"description":text_of(helper,"description"),"baseUrl":text_of(helper,"baseUrl"),
                "state":text_of(helper,"state"),"isLocal":text_of(helper,"isLocal"),"localRole":text_of(helper,"localRole"),"disabled":text_of(helper,"disabled").unwrap_or_else(||"N".into()),
                "build":status["build"],"inFlight":status["inFlight"],"maxConcurrent":status["maxConcurrent"],
                "devices":status["devices"],"loaded":status["loaded"],"queued":status["queued"],"progress":status["progress"]});
            if let Some(last) = text_of(helper, "lastSeen") {
                info["lastSeen"] = json!(last);
            }
            helpers.push(from_json(&info));
            if selected.as_ref() != Some(&id) {
                continue;
            }
            let may_manage = may_manage
                && text_of(helper, "environmentId").is_none_or(|env| check_group(f, &env).is_ok())
                && text_of(helper, "appInstanceId").is_none_or(|app| {
                    check_environment(f, &app, &text_of(helper, "baseUrl").unwrap_or_default()).is_ok()
                });
            if let Some(catalog) = read("catalogJson")["models"].as_array() {
                for entry in catalog {
                    let mut item = json!({"model":entry["id"],"name":entry["name"],"mode":entry["mode"],"fileState":entry["status"]["state"],
                        "offered":entry["offered"],"vision":entry["vision"],"inPlace":entry["inPlace"],"bytes":entry["bytes"]});
                    item["notice"] = entry["notice"].clone();
                    if may_manage {
                        item["filesLocation"] = entry["filesLocation"].clone();
                        item["settingsJson"] = json!(entry["own"]["settings"]
                            .as_object()
                            .map(|_| entry["own"]["settings"].to_string())
                            .unwrap_or_default());
                        item["contextLength"] = entry["own"]["contextLength"].clone();
                        item["device"] = entry["own"]["device"].clone();
                        item["dtype"] = entry["own"]["dtype"].clone();
                    }
                    models.push(from_json(&item));
                }
            }
            let rows = f
                .find(MEMBER)?
                .disable_authz()
                .eq("helperId", Value::string(&id))
                .list()?;
            for member in rows.values() {
                members.push(from_json(&json!({"modelId":text_of(member,"modelId"),"helperId":id,
                    "priority":crate::int_of(member,"priority").unwrap_or(1),"weight":crate::int_of(member,"weight").unwrap_or(1),
                    "disabled":if flag_of(member,"disabled")==Some(true){"Y"}else{"N"},"available":text_of(member,"available")})));
            }
        }
        Ok(Params::from([
            ("helpers".into(), Value::List(helpers)),
            ("remoteModels".into(), Value::List(models)),
            ("members".into(), Value::List(members)),
            ("mayManageHelpers".into(), Value::Bool(may_manage)),
        ]))
    })())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pair_tests;
