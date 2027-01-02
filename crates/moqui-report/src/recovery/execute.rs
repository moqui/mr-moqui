//! Carrying out a recovery action (plans/archive/Monitoring.md, Later: Recovery). The action row is saved before
//! anything runs, keyed by an idempotency key, while the action holds its scope's lease, so one action is active per
//! scope and a retried run reaches the controller with the same key. An in-process action is done at once and keeps
//! what reverting it restores; a webhook posts a signed request to a deployment controller, which answers at once or
//! reports back on `/v1/recovery` (or is polled at its `statusUrl`); a manual action waits for an operator; an instance
//! action runs through this server's own actions on a managed instance (plans/archive/Vault-Instances.md §4.8), and one that
//! waits for its vault lease is followed on its `InstanceAction`. An action past its deadline is timed out and
//! escalated.

use super::policy::{Action, AdapterKind};
use super::{fail, Error, ExecutionContext, Value};
use crate::incident;
use crate::regression::{field, millis, stamp};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;
use serde_json::{json, Value as Json};

pub(crate) const ACTION: &str = "moqui.monitor.RecoveryAction";
pub(crate) const ADAPTER: &str = "moqui.monitor.RecoveryAdapter";
/// Statuses of an action that holds its scope.
pub(crate) const ACTIVE: [&str; 3] = ["RcaPersisted", "RcaRunning", "RcaAwaitingOperator"];
/// Webhook attempts before an action waits only for its deadline.
const MAX_ATTEMPTS: i64 = 5;
/// The route of System › Monitor, where an incident opens.
const MONITOR_PATH: &str = "/apps/system/Monitor";

/// A RecoveryAdapter row, read.
#[derive(Clone, Debug)]
pub(crate) struct Adapter {
    pub id: String,
    pub kind: AdapterKind,
    pub url: String,
    pub status_url: String,
    pub secret_property: String,
    pub headers: Vec<(String, String)>,
    pub allow_internal: bool,
    pub instructions: String,
}

/// The prefix of a process property an adapter may read without the conf's list.
const PROPERTY_PREFIX: &str = "recovery_";
/// The conf's list (comma-separated) of other process properties an adapter may read, secret ones among them.
const PROPERTY_LIST: &str = "telemetry/recovery@properties";

/// Whether an adapter may read the process property `name`: one the conf's `telemetry/recovery@properties` lists, or one
/// whose name starts with `recovery_` and, when its value is `sent` (a header or the URL), that the conf does not mark
/// secret. A recovery administrator would otherwise send any property the process holds (a generated secret, a conf
/// password) to a URL of their choosing (SEC-TLS-12). The HMAC key (`secretProperty`) is not sent, so a secret is
/// what it should be.
pub(crate) fn property_allowed(name: &str, sent: bool) -> Result<(), String> {
    let listed = moqui_core::context::conf_env::setting(PROPERTY_LIST)
        .split(',')
        .any(|entry| entry.trim() == name);
    if listed {
        return Ok(());
    }
    let plain_name = name.len() <= 128 && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c));
    if !name.starts_with(PROPERTY_PREFIX) || !plain_name {
        return Err(format!(
            "property {name} is not a recovery property: name one that starts with {PROPERTY_PREFIX}, or list it in \
             {PROPERTY_LIST}"
        ));
    }
    let secret = moqui_core::context::ExecutionContext::with_current(|ec| ec.factory().conf_property_is_secret(name))
        .unwrap_or(true);
    if sent && secret {
        return Err(format!(
            "property {name} holds a secret by its name; list it in {PROPERTY_LIST} to send it"
        ));
    }
    Ok(())
}

pub(crate) fn adapters(entity: &EntityFacade) -> Result<Vec<Adapter>, Error> {
    let rows = entity.find(ADAPTER)?.list()?;
    Ok(rows
        .values()
        .iter()
        .filter_map(|row| {
            let kind = AdapterKind::parse(&field(row, "adapterType"))?;
            // a property no longer allowed (a row from before the rule, or a conf changed since) is not read: the
            // adapter then has no URL and fails
            let url = match field(row, "urlProperty") {
                property if !property.is_empty() => match property_allowed(&property, true) {
                    Ok(()) => moqui_lib::env::get_property(&property).unwrap_or_default(),
                    Err(why) => {
                        tracing::warn!(target: crate::incident::AUDIT, adapter = %field(row, "recoveryAdapterId"), "{why}");
                        String::new()
                    }
                },
                _ => field(row, "url"),
            };
            let headers = serde_json::from_str::<serde_json::Map<String, Json>>(&field(row, "headerPropertiesJson"))
                .map(|map| {
                    map.into_iter()
                        .filter_map(|(header, property)| Some((header, property.as_str()?.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            Some(Adapter {
                id: field(row, "recoveryAdapterId"),
                kind,
                url,
                status_url: field(row, "statusUrl"),
                secret_property: field(row, "secretProperty"),
                headers,
                allow_internal: field(row, "allowInternal") == "Y",
                instructions: field(row, "instructions"),
            })
        })
        .collect())
}

fn sha256(text: &str) -> String {
    use sha2::{Digest, Sha256};
    moqui_lib::codec::hex_encode(&Sha256::digest(text.as_bytes()))
}

/// What one run of an action's adapter did.
enum Ran {
    Succeeded {
        undo: Option<Json>,
        state: String,
    },
    Running {
        external: Option<String>,
        note: String,
    },
    AwaitingOperator,
    Failed(String),
    /// The controller could not be reached or refused: tried again by a later pass, until the deadline.
    Retry(String),
}

/// Start the action a decision chose: the existing action when this decision already started one, None when another
/// action holds the scope. The action is saved before its adapter runs.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start(
    ec: &ExecutionContext,
    entity: &EntityFacade,
    decision: &EntityValue,
    incident: &EntityValue,
    contact: &Json,
    deadline: i64,
    verify_after: i64,
    now: i64,
) -> Result<Option<EntityValue>, Error> {
    let _authz = ec.disable_authz();
    let decision_id = field(decision, "recoveryDecisionId");
    let key = sha256(&format!("recovery-action\n{decision_id}"));
    if let Some(existing) = entity.find(ACTION)?.eq("idempotencyKey", Value::string(&key)).one()? {
        return Ok(Some(existing));
    }
    let scope = field(decision, "scopeKey");
    let action = field(decision, "action");
    // Escalation changes nothing, so it does not hold the scope.
    let lease = if action == Action::Escalate.as_str() {
        None
    } else {
        match crate::lock::claim(ec, entity, &scope, deadline.max(60_000))? {
            Some(lease) => Some(lease),
            None => return Ok(None),
        }
    };
    let token = moqui_core::user::random_string(32).map_err(fail)?;
    let tx = entity.transactions_for(ACTION)?;
    // the key is unique (MON_ACTION_IDEM_UQ): of two members persisting one decision's action at once (an escalation
    // takes no lease), the second's insert fails and it answers the first's row (plans/archive/Data-Model-Review.md, fault T5)
    let created = tx.run(TransactionAttribute::ForceNew, None, || {
        let mut row = entity.make_value(ACTION)?;
        row.set_sequenced_id_primary(entity)?;
        for name in [
            "recoveryDecisionId",
            "monitorIncidentId",
            "action",
            "target",
            "recoveryAdapterId",
            "scopeKey",
        ] {
            row.set(name, decision.get(name).cloned().unwrap_or(Value::Null));
        }
        row.set("idempotencyKey", Value::string(&key));
        row.set("callbackTokenHash", Value::String(sha256(&token)));
        row.set("leaseToken", lease.clone().map_or(Value::Null, Value::String));
        row.set("statusId", Value::string("RcaPersisted"));
        row.set("attempts", Value::I64(0));
        row.set("createdDate", stamp(now));
        row.set("deadlineDate", stamp(now + deadline));
        row.set("verifyAfterDate", stamp(now + verify_after));
        row.create(entity)?;
        Ok(row)
    });
    let mut row = match created {
        Ok(row) => row,
        Err(err) => {
            if let Some(existing) = entity.find(ACTION)?.eq("idempotencyKey", Value::string(&key)).one()? {
                return Ok(Some(existing));
            }
            return Err(err);
        }
    };
    incident::add_evidence(
        entity,
        &field(&row, "monitorIncidentId"),
        now,
        "action",
        &field(&row, "recoveryActionId"),
        &format!("{action} {} started", field(&row, "target")),
        None,
    )?;
    attempt(ec, entity, &mut row, incident, contact, Some(&token), now)?;
    Ok(Some(row))
}

/// Run (or run again) a persisted action's adapter and save what it did.
pub(crate) fn attempt(
    ec: &ExecutionContext,
    entity: &EntityFacade,
    row: &mut EntityValue,
    incident: &EntityValue,
    contact: &Json,
    token: Option<&str>,
    now: i64,
) -> Result<(), Error> {
    let _authz = ec.disable_authz();
    let action = Action::parse(&field(row, "action")).ok_or_else(|| fail("unknown recovery action"))?;
    let adapter_id = field(row, "recoveryAdapterId");
    let adapter = adapters(entity)?.into_iter().find(|adapter| adapter.id == adapter_id);
    let attempts = millis(row.get("attempts")).unwrap_or(0) + 1;
    row.set("attempts", Value::I64(attempts));
    let ran = match (action, adapter.as_ref().map(|adapter| adapter.kind)) {
        (Action::Escalate, _) => escalate(incident, contact, "Incident needs attention"),
        (_, Some(AdapterKind::InProcess)) => in_process(
            ec,
            entity,
            action,
            &field(row, "target"),
            &field(row, "recoveryActionId"),
        ),
        (_, Some(AdapterKind::Manual)) => {
            if let Some(adapter) = &adapter {
                row.set(
                    "requestJson",
                    Value::String(json!({"instructions": adapter.instructions}).to_string()),
                );
            }
            Ran::AwaitingOperator
        }
        (_, Some(AdapterKind::Webhook)) => {
            let adapter = adapter.as_ref().expect("a webhook kind came from an adapter");
            webhook(adapter, row, incident, token)
        }
        (_, Some(AdapterKind::Instance)) => instance(row, incident),
        (_, None) => Ran::Failed(format!("adapter {adapter_id} does not exist")),
    };
    apply(ec, entity, row, ran, now, attempts)
}

/// Save what a run did; an action that ended gives its scope back.
fn apply(
    ec: &ExecutionContext,
    entity: &EntityFacade,
    row: &mut EntityValue,
    ran: Ran,
    now: i64,
    attempts: i64,
) -> Result<(), Error> {
    let incident_id = field(row, "monitorIncidentId");
    let action_id = field(row, "recoveryActionId");
    let summary = match ran {
        Ran::Succeeded { undo, state } => {
            row.set("statusId", Value::string("RcaSucceeded"));
            row.set("effectiveDate", stamp(now));
            if let Some(undo) = undo {
                row.set("undoJson", Value::String(undo.to_string()));
            }
            row.set("resultingState", Value::string(&state));
            finish(ec, entity, row, now);
            format!("{} {} took effect: {state}", field(row, "action"), field(row, "target"))
        }
        Ran::Running { external, note } => {
            row.set("statusId", Value::string("RcaRunning"));
            if let Some(external) = external {
                row.set("externalId", Value::String(external));
            }
            row.set("responseText", Value::string(&note));
            format!("{} accepted by the controller", field(row, "action"))
        }
        Ran::AwaitingOperator => {
            row.set("statusId", Value::string("RcaAwaitingOperator"));
            format!("{} waits for an operator to carry it out", field(row, "action"))
        }
        Ran::Failed(reason) => {
            row.set("statusId", Value::string("RcaFailed"));
            row.set("responseText", Value::string(&reason));
            finish(ec, entity, row, now);
            format!("{} failed: {reason}", field(row, "action"))
        }
        Ran::Retry(reason) => {
            row.set("responseText", Value::string(&reason));
            format!(
                "{} attempt {attempts} did not reach the controller: {reason}",
                field(row, "action")
            )
        }
    };
    row.update(entity)?;
    incident::add_evidence(entity, &incident_id, now, "action", &action_id, &summary, None)?;
    tracing::info!(target: incident::AUDIT, action = %action_id, status = %field(row, "statusId"), "recovery action run");
    Ok(())
}

/// An action ended: its finish time, and its scope given back.
fn finish(ec: &ExecutionContext, entity: &EntityFacade, row: &mut EntityValue, now: i64) {
    row.set("finishedDate", stamp(now));
    let lease = field(row, "leaseToken");
    if !lease.is_empty() {
        crate::lock::release(ec, entity, &field(row, "scopeKey"), &lease);
    }
}

fn escalate(incident: &EntityValue, contact: &Json, title: &str) -> Ran {
    let id = field(incident, "monitorIncidentId");
    let payload = json!({
        "title": format!("{title}: {}", field(incident, "title")),
        "link": format!("{MONITOR_PATH}/IncidentDetail?incidentId={id}"),
        "incidentId": id,
        "severity": field(incident, "severity"),
        "status": field(incident, "statusId"),
        "serviceName": field(incident, "serviceName"),
    });
    match crate::alert::send_contact(contact, &payload) {
        Ok(()) => Ran::Succeeded {
            undo: None,
            state: "escalated".into(),
        },
        Err(error) => Ran::Failed(format!("escalation was not delivered: {error}")),
    }
}

/// Tell the policy's contact point about an incident, logging a failure: approval requests and timeouts.
pub(crate) fn notify(incident: &EntityValue, contact: &Json, title: &str) {
    if let Ran::Failed(error) = escalate(incident, contact, title) {
        tracing::error!(incident = %field(incident, "monitorIncidentId"), %error, "could not send a recovery notification");
    }
}

/// The actions MR Moqui can do itself, each with what reverting it restores.
fn in_process(ec: &ExecutionContext, entity: &EntityFacade, action: Action, target: &str, action_id: &str) -> Ran {
    let done = (|| -> Result<Ran, Error> {
        Ok(match action {
            Action::PauseJob => {
                let mut job = entity
                    .find("moqui.service.job.ServiceJob")?
                    .eq("jobName", Value::string(target))
                    .one()?
                    .ok_or_else(|| fail(format!("no ServiceJob {target}")))?;
                let was = field(&job, "paused");
                job.set("paused", Value::string("Y"));
                job.update(entity)?;
                Ran::Succeeded {
                    undo: Some(json!({"jobName": target, "paused": if was.is_empty() { "N" } else { was.as_str() }})),
                    state: format!("job {target} paused"),
                }
            }
            Action::PauseAlertRule => {
                let mut rule = entity
                    .find("moqui.report.ReportDefinition")?
                    .eq("definitionId", Value::string(target))
                    .one()?
                    .ok_or_else(|| fail(format!("no alert rule {target}")))?;
                let mut body: Json = serde_json::from_str(&field(&rule, "bodyJson")).unwrap_or_else(|_| json!({}));
                let was = body["paused"].as_bool().unwrap_or(false);
                body["paused"] = json!(true);
                rule.set("bodyJson", Value::String(body.to_string()));
                rule.update(entity)?;
                Ran::Succeeded {
                    undo: Some(json!({"definitionId": target, "paused": was})),
                    state: format!("alert rule {target} paused"),
                }
            }
            Action::DisableArtifact => {
                if entity
                    .find("moqui.security.ArtifactGroup")?
                    .eq("artifactGroupId", Value::string(target))
                    .one()?
                    .is_none()
                {
                    return Ok(Ran::Failed(format!("no artifact group {target}")));
                }
                let authz_id = format!("RECOVERY_{action_id}");
                let mut authz = entity.make_value("moqui.security.ArtifactAuthz")?;
                authz.set("artifactAuthzId", Value::string(&authz_id));
                authz.set("artifactGroupId", Value::string(target));
                authz.set("userGroupId", Value::string("ALL_USERS"));
                authz.set("authzTypeEnumId", Value::string("AUTHZT_DENY"));
                authz.set("authzActionEnumId", Value::string("AUTHZA_ALL"));
                authz.create(entity)?;
                Ran::Succeeded {
                    undo: Some(json!({"artifactAuthzId": authz_id})),
                    state: format!("artifact group {target} denied to all users"),
                }
            }
            Action::IsolateInstance => {
                moqui_core::drain::set_drained(
                    ec.factory(),
                    target,
                    true,
                    &format!("recovery action {action_id}"),
                    Some(action_id),
                )?;
                Ran::Succeeded {
                    undo: Some(json!({"instanceId": target})),
                    state: format!("instance {target} drained"),
                }
            }
            other => Ran::Failed(format!("{} is not done in process", other.as_str())),
        })
    })();
    done.unwrap_or_else(|error| Ran::Failed(error.to_string()))
}

/// Undo what an in-process action did.
pub(crate) fn revert(ec: &ExecutionContext, entity: &EntityFacade, row: &EntityValue) -> Result<String, Error> {
    let undo: Json =
        serde_json::from_str(&field(row, "undoJson")).map_err(|_| fail("this action has nothing to revert"))?;
    match Action::parse(&field(row, "action")) {
        Some(Action::PauseJob) => {
            let name = undo["jobName"].as_str().unwrap_or("");
            let mut job = entity
                .find("moqui.service.job.ServiceJob")?
                .eq("jobName", Value::string(name))
                .one()?
                .ok_or_else(|| fail(format!("no ServiceJob {name}")))?;
            job.set("paused", Value::string(undo["paused"].as_str().unwrap_or("N")));
            job.update(entity)?;
            Ok(format!("job {name} restored"))
        }
        Some(Action::PauseAlertRule) => {
            let id = undo["definitionId"].as_str().unwrap_or("");
            let mut rule = entity
                .find("moqui.report.ReportDefinition")?
                .eq("definitionId", Value::string(id))
                .one()?
                .ok_or_else(|| fail(format!("no alert rule {id}")))?;
            let mut body: Json = serde_json::from_str(&field(&rule, "bodyJson")).unwrap_or_else(|_| json!({}));
            body["paused"] = undo["paused"].clone();
            rule.set("bodyJson", Value::String(body.to_string()));
            rule.update(entity)?;
            Ok(format!("alert rule {id} restored"))
        }
        Some(Action::DisableArtifact) => {
            let id = undo["artifactAuthzId"].as_str().unwrap_or("");
            if let Some(authz) = entity
                .find("moqui.security.ArtifactAuthz")?
                .eq("artifactAuthzId", Value::string(id))
                .one()?
            {
                authz.delete(entity)?;
            }
            Ok(format!("authorization {id} removed"))
        }
        Some(Action::IsolateInstance) => {
            let instance = undo["instanceId"].as_str().unwrap_or("");
            moqui_core::drain::set_drained(ec.factory(), instance, false, "recovery action reverted", None)?;
            Ok(format!("instance {instance} back in service"))
        }
        _ => Err(fail(
            "only in-process actions can be reverted here; ask the controller to undo the others",
        )),
    }
}

/// The signed request a deployment controller gets.
fn webhook(adapter: &Adapter, row: &EntityValue, incident: &EntityValue, token: Option<&str>) -> Ran {
    if adapter.url.is_empty() {
        return Ran::Failed(format!("webhook adapter {} has no URL", adapter.id));
    }
    let mut body = json!({
        "actionId": field(row, "recoveryActionId"),
        "idempotencyKey": field(row, "idempotencyKey"),
        "incidentId": field(row, "monitorIncidentId"),
        "action": field(row, "action"),
        "target": field(row, "target"),
        "serviceName": field(incident, "serviceName"),
        "version": field(incident, "version"),
        "callbackPath": "/v1/recovery",
    });
    // The token goes only with the first attempt; a retry carries the same idempotency key, and the controller keeps
    // the token it was sent.
    if let Some(token) = token {
        body["callbackToken"] = json!(token);
    }
    let text = body.to_string();
    let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
    for (property, sent) in adapter
        .headers
        .iter()
        .map(|(_, property)| (property, true))
        .chain((!adapter.secret_property.is_empty()).then_some((&adapter.secret_property, false)))
    {
        if let Err(why) = property_allowed(property, sent) {
            return Ran::Failed(why);
        }
    }
    if !adapter.secret_property.is_empty() {
        let Some(secret) = moqui_lib::env::get_property(&adapter.secret_property) else {
            return Ran::Failed(format!("secret property {} is not set", adapter.secret_property));
        };
        use hmac::{KeyInit, Mac};
        let Ok(mut mac) = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()) else {
            return Ran::Failed("the webhook secret cannot key an HMAC".into());
        };
        mac.update(text.as_bytes());
        let signature: String = mac
            .finalize()
            .into_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        headers.push(("x-moqui-signature".into(), format!("sha256={signature}")));
    }
    for (header, property) in &adapter.headers {
        match moqui_lib::env::get_property(property) {
            Some(value) if !value.contains(['\r', '\n']) => headers.push((header.clone(), value)),
            _ => return Ran::Failed(format!("header property {property} is not set")),
        }
    }
    // an adapter may allow the private network, never a host that the deployer's list leaves out
    let response = moqui_core::outbound::check_listed(&adapter.url).and_then(|()| {
        let _suppressed = moqui_core::telemetry::suppress();
        moqui_core::outbound::send(moqui_core::outbound::Request {
            method: moqui_core::outbound::Method::Post,
            url: adapter.url.clone(),
            headers,
            body: Some(text),
            timeout: Some(std::time::Duration::from_secs(10)),
            deny_internal: !adapter.allow_internal,
        })
    });
    match response {
        Err(error) => Ran::Retry(error.to_string()),
        Ok(response) if !(200..300).contains(&response.status) => {
            Ran::Retry(format!("the controller answered {}", response.status))
        }
        Ok(response) => controller_status(&response.body),
    }
}

/// The manager's service an `instance` adapter's action runs through, called by name: moqui-report does not depend on
/// moqui-instance, and a server without the `instances` feature answers that it is not built.
pub(crate) const INSTANCE_RECOVERY: &str = "org.moqui.dev.InstanceServices.run#InstanceRecovery";
/// The manager's service that ends what an `instance` action waits on, when it is cancelled or timed out.
const INSTANCE_CANCEL: &str = "org.moqui.dev.InstanceServices.cancel#InstanceRecovery";

/// An `instance` adapter's action that ended here before the manager's (cancelled, timed out): the manager ends the
/// instance action it waits on and that action's lease, so it does not run later. A failure is logged.
fn cancel_on_manager(entity: &EntityFacade, row: &EntityValue, why: &str) {
    let adapter_id = field(row, "recoveryAdapterId");
    let instance_kind = adapters(entity)
        .map(|adapters| {
            adapters
                .iter()
                .any(|adapter| adapter.id == adapter_id && adapter.kind == AdapterKind::Instance)
        })
        .unwrap_or(false);
    if !instance_kind || field(row, "externalId").is_empty() {
        return;
    }
    let parameters: std::collections::BTreeMap<String, Value> = [
        ("recoveryActionId", field(row, "recoveryActionId")),
        ("reason", why.to_string()),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_string(), Value::String(value)))
    .collect();
    if let Err(error) = call_by_name(INSTANCE_CANCEL, &parameters) {
        tracing::error!(action = %field(row, "recoveryActionId"), %error, "the manager's waiting instance action was not ended");
    }
}
/// The manager's record of an instance action, which a waiting `instance` action is followed on.
const INSTANCE_ACTION: &str = "moqui.server.instance.InstanceAction";

/// Calls a service by name with authorization as the caller has it; the errors it recorded are taken from the message
/// facade and returned.
fn call_by_name(
    name: &str,
    parameters: &std::collections::BTreeMap<String, Value>,
) -> Result<std::collections::BTreeMap<String, Value>, String> {
    let answer = moqui_core::service::sync(name, parameters);
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("; ");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    match answer {
        Err(error) => Err(format!("{error} {errors}").trim().to_string()),
        Ok(_) if !errors.is_empty() => Err(errors),
        Ok(out) => Ok(out),
    }
}

/// An `instance` adapter's action: the manager's own action on the managed instance (restart, rollback,
/// isolate-instance, pause-rollout, promote), named by this action's id alone: the manager reads the step, its approval
/// and the instance from the rows, and checks the approver against the instance's environment, or for an automatic
/// policy's decision the environment's automatic recovery and machine access. One that waits for its vault lease is
/// Running, with the `InstanceAction` as its external id and the lease named, until [`instance_status`] sees it end.
/// Nothing here is reverted from Monitor: the manager's actions are its own.
fn instance(row: &mut EntityValue, incident: &EntityValue) -> Ran {
    let parameters: std::collections::BTreeMap<String, Value> = [(
        "recoveryActionId".to_string(),
        Value::string(field(row, "recoveryActionId")),
    )]
    .into_iter()
    .collect();
    row.set(
        "requestJson",
        Value::String(
            json!({"service": INSTANCE_RECOVERY, "action": field(row, "action"), "target": field(row, "target"),
                   "incidentInstanceId": field(incident, "instanceId")})
            .to_string(),
        ),
    );
    match call_by_name(INSTANCE_RECOVERY, &parameters) {
        Err(error) => Ran::Failed(error),
        Ok(out) => {
            let text = |name: &str| {
                out.get(name)
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            };
            let action_id = text("instanceActionId");
            let lease = text("leaseId");
            if !lease.is_empty() {
                row.set("vaultLeaseId", Value::string(&lease));
            }
            if !action_id.is_empty() {
                row.set("externalId", Value::string(&action_id));
            }
            if text("status") == "waiting" {
                Ran::Running {
                    external: Some(action_id).filter(|id| !id.is_empty()),
                    note: text("state"),
                }
            } else {
                Ran::Succeeded {
                    undo: None,
                    state: text("state"),
                }
            }
        }
    }
}

/// How a waiting `instance` action's `InstanceAction` ended, or None while it waits or runs.
fn instance_status(entity: &EntityFacade, row: &EntityValue) -> Result<Option<Ran>, Error> {
    let id = field(row, "externalId");
    if id.is_empty() {
        return Ok(Some(Ran::Failed(
            "the instance action names no InstanceAction".to_string(),
        )));
    }
    let Some(action) = entity
        .find(INSTANCE_ACTION)?
        .eq("instanceActionId", Value::string(&id))
        .one()?
    else {
        return Ok(Some(Ran::Failed(format!("InstanceAction {id} is gone"))));
    };
    let report = field(&action, "report");
    Ok(match field(&action, "statusId").as_str() {
        "IasDone" => Some(Ran::Succeeded {
            undo: None,
            state: format!("InstanceAction {id} done: {report}"),
        }),
        "IasFailed" | "IasRefused" => Some(Ran::Failed(format!("InstanceAction {id} failed: {report}"))),
        _ => None,
    })
}

/// A controller's answer: `{status, externalId, message}`, `succeeded` or `failed` when it is done, else running.
fn controller_status(body: &str) -> Ran {
    let answer: Json = serde_json::from_str(body).unwrap_or(Json::Null);
    let message = answer["message"].as_str().unwrap_or("").to_string();
    match answer["status"].as_str().unwrap_or("") {
        "succeeded" | "done" => Ran::Succeeded {
            undo: None,
            state: if message.is_empty() {
                "done by the controller".into()
            } else {
                message
            },
        },
        "failed" => Ran::Failed(if message.is_empty() {
            "the controller failed it".into()
        } else {
            message
        }),
        _ => Ran::Running {
            external: answer["externalId"].as_str().map(str::to_string),
            note: message,
        },
    }
}

/// Why the decision an action names does not allow it to run, or None when it does: the decision is of the same
/// incident, action, target and adapter, and Approved (by an operator, or by an automatic policy); a Blocked decision
/// allows only what changes nothing (escalation).
fn refused_by_decision(
    entity: &EntityFacade,
    row: &EntityValue,
    action: Option<Action>,
) -> Result<Option<String>, Error> {
    let decision_id = field(row, "recoveryDecisionId");
    let decision = if decision_id.is_empty() {
        None
    } else {
        entity
            .find(super::DECISION)?
            .eq("recoveryDecisionId", Value::string(&decision_id))
            .one()?
    };
    let Some(decision) = decision else {
        return Ok(Some("the action names no recovery decision".to_string()));
    };
    if ["monitorIncidentId", "action", "target", "recoveryAdapterId"]
        .iter()
        .any(|name| field(&decision, name) != field(row, name))
    {
        return Ok(Some(format!("the action is not the one decision {decision_id} chose")));
    }
    let allowed = match field(&decision, "statusId").as_str() {
        "RcdApproved" => true,
        "RcdBlocked" => !action.is_some_and(Action::changes_system),
        _ => false,
    };
    Ok((!allowed).then(|| format!("decision {decision_id} is not approved")))
}

/// Whether an adapter's status URL may be asked, at its store and before each poll: its answer settles the action, so it is
/// an https URL without credentials, or an http one for an adapter that may reach private addresses. Empty is none.
pub(super) fn check_status_url(url: &str, allow_internal: bool) -> Result<(), Error> {
    if url.is_empty() {
        return Ok(());
    }
    let parts = moqui_lib::net::url_parts(url).filter(|parts| parts.host.is_some() && parts.user_info.is_none());
    match parts.as_ref().map(|parts| parts.scheme.as_str()) {
        Some("https") => Ok(()),
        Some("http") if allow_internal => Ok(()),
        Some("http") => Err(fail(
            "statusUrl is an https URL, as its answer says whether the action succeeded; http is for an adapter that \
             allows private addresses",
        )),
        _ => Err(fail("statusUrl is an https URL without credentials")),
    }
}

/// Move an active action on: try a webhook again, poll a controller's status, time out past the deadline.
pub(crate) fn advance(
    ec: &ExecutionContext,
    entity: &EntityFacade,
    row: &mut EntityValue,
    incident: &EntityValue,
    contact: &Json,
    now: i64,
) -> Result<(), Error> {
    let status = field(row, "statusId");
    if millis(row.get("deadlineDate")).is_some_and(|deadline| now > deadline) {
        row.set("statusId", Value::string("RcaTimedOut"));
        cancel_on_manager(entity, row, "timed out");
        finish(ec, entity, row, now);
        row.update(entity)?;
        let summary = format!("{} {} timed out", field(row, "action"), field(row, "target"));
        incident::add_evidence(
            entity,
            &field(row, "monitorIncidentId"),
            now,
            "action",
            &field(row, "recoveryActionId"),
            &summary,
            None,
        )?;
        notify(incident, contact, "Recovery action timed out");
        return Ok(());
    }
    let attempts = millis(row.get("attempts")).unwrap_or(0);
    match status.as_str() {
        "RcaPersisted" if attempts < MAX_ATTEMPTS => {
            // a row written around the services (a generic write, a load) has no decision that allows it, and an
            // allowed one does not run while the emergency stop is on (plans/archive/Security-Review-Medium.md SEC-TLS-11)
            let action = Action::parse(&field(row, "action"));
            if let Some(refused) = refused_by_decision(entity, row, action)? {
                return apply(ec, entity, row, Ran::Failed(refused), now, attempts);
            }
            if action.is_some_and(Action::changes_system) && super::stopped(entity)? {
                return Ok(());
            }
            attempt(ec, entity, row, incident, contact, None, now)
        }
        "RcaRunning" => {
            let adapter_id = field(row, "recoveryAdapterId");
            let Some(adapter) = adapters(entity)?.into_iter().find(|adapter| adapter.id == adapter_id) else {
                return Ok(());
            };
            if adapter.kind == AdapterKind::Instance {
                return match instance_status(entity, row)? {
                    Some(done) => apply(ec, entity, row, done, now, attempts),
                    None => Ok(()),
                };
            }
            if adapter.status_url.is_empty() {
                return Ok(());
            }
            let separator = if adapter.status_url.contains('?') { '&' } else { '?' };
            let url = format!(
                "{}{separator}actionId={}&idempotencyKey={}",
                adapter.status_url,
                field(row, "recoveryActionId"),
                field(row, "idempotencyKey")
            );
            let asked = check_status_url(&adapter.status_url, adapter.allow_internal)
                .and_then(|()| moqui_core::outbound::check_listed(&url));
            let response = asked.and_then(|()| {
                let _suppressed = moqui_core::telemetry::suppress();
                moqui_core::outbound::send(moqui_core::outbound::Request {
                    method: moqui_core::outbound::Method::Get,
                    url,
                    headers: Vec::new(),
                    body: None,
                    timeout: Some(std::time::Duration::from_secs(10)),
                    deny_internal: !adapter.allow_internal,
                })
            });
            match response {
                Ok(response) if (200..300).contains(&response.status) => match controller_status(&response.body) {
                    Ran::Running { .. } => Ok(()),
                    done => apply(ec, entity, row, done, now, attempts),
                },
                Ok(response) => {
                    tracing::warn!(action = %field(row, "recoveryActionId"), status = response.status, "recovery status poll refused");
                    Ok(())
                }
                Err(error) => {
                    tracing::warn!(action = %field(row, "recoveryActionId"), %error, "recovery status poll failed");
                    Ok(())
                }
            }
        }
        _ => Ok(()),
    }
}

/// The answer to a controller's report that is refused: one for an unknown action, a wrong token and an action that is no
/// longer active (SEC-TLS-19).
pub(crate) const CALLBACK_REFUSED: &str =
    "the recovery action is unknown, no longer active, or the callback token does not match";

/// What a controller or an operator says about an action.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Report<'a> {
    /// The action's callback token, which a controller must give; None for an operator.
    pub token: Option<&'a str>,
    pub status: &'a str,
    pub external: Option<&'a str>,
    pub message: &'a str,
}

/// A controller's report on `/v1/recovery`, or an operator marking a manual action: `succeeded`, `failed` or
/// `running`. A controller proves itself with the action's callback token.
pub(crate) fn report(
    ec: &ExecutionContext,
    entity: &EntityFacade,
    action_id: &str,
    report: &Report<'_>,
    now: i64,
) -> Result<EntityValue, Error> {
    let Report {
        token,
        status,
        external,
        message,
    } = *report;
    let _authz = ec.disable_authz();
    let found = entity
        .find(ACTION)?
        .eq("recoveryActionId", Value::string(action_id))
        .one()?;
    // a controller gets one refusal whether the action is unknown, its token wrong or the action no longer active, so
    // its answers tell nothing of the actions, and the hashes are compared in constant time (SEC-TLS-19)
    if let Some(token) = token {
        let matches = found.as_ref().is_some_and(|row| {
            moqui_lib::codec::constant_time_eq(sha256(token).as_bytes(), field(row, "callbackTokenHash").as_bytes())
                && ACTIVE.contains(&field(row, "statusId").as_str())
        });
        if !matches {
            return Err(fail(CALLBACK_REFUSED));
        }
    }
    let mut row = found.ok_or_else(|| fail(format!("no recovery action {action_id}")))?;
    if !ACTIVE.contains(&field(&row, "statusId").as_str()) {
        return Err(fail(format!(
            "recovery action {action_id} is {}, not active",
            field(&row, "statusId")
        )));
    }
    if let Some(external) = external.filter(|external| !external.is_empty()) {
        row.set("externalId", Value::string(external));
    }
    let ran = match status {
        "succeeded" | "done" => Ran::Succeeded {
            undo: None,
            state: if message.is_empty() {
                "done".into()
            } else {
                message.to_string()
            },
        },
        "failed" => Ran::Failed(if message.is_empty() {
            "reported failed".into()
        } else {
            message.to_string()
        }),
        "running" => Ran::Running {
            external: None,
            note: message.to_string(),
        },
        other => return Err(fail(format!("status {other} is not succeeded, failed or running"))),
    };
    let attempts = millis(row.get("attempts")).unwrap_or(0);
    apply(ec, entity, &mut row, ran, now, attempts)?;
    Ok(row)
}

/// Cancel an active action, giving its scope back. A webhook controller is not told: cancel it there too.
pub(crate) fn cancel(
    ec: &ExecutionContext,
    entity: &EntityFacade,
    row: &mut EntityValue,
    now: i64,
) -> Result<(), Error> {
    if !ACTIVE.contains(&field(row, "statusId").as_str()) {
        return Err(fail("only an active action can be cancelled"));
    }
    row.set("statusId", Value::string("RcaCancelled"));
    cancel_on_manager(entity, row, "cancelled");
    finish(ec, entity, row, now);
    row.update(entity)
}

#[cfg(test)]
#[path = "execute_tests.rs"]
mod tests;
