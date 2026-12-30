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

//! The bodies of the `type="rust"` services of `org.moqui.code` (component `base/agent-code`): the command
//! dispatcher, the shell snapshot, the settings, the descriptor, and the effect worker with the feed cleanup.

use std::collections::BTreeMap;

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_core::rust_service;
use moqui_db::sql::Condition;
use moqui_lib::error::Error as LibError;
use moqui_lib::json::{from_json, to_json};
use moqui_lib::object::Value;

use crate::support::{
    add_caught, add_error, add_fault, current_user, has_permission, now_millis, out, stamp, text, Parameters,
};
use crate::{
    command, cost_focus, effect, environment, landing, ops, pr, rollout, run_dataset, settings, shell,
    ADMIN_PERMISSION, USE_PERMISSION,
};

type Out = Result<BTreeMap<String, Value>, LibError>;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, dispatch_command)?;
    rust_service!(map, get_shell_snapshot)?;
    rust_service!(map, get_settings)?;
    rust_service!(map, update_settings)?;
    rust_service!(map, get_descriptor)?;
    rust_service!(map, run_effects)?;
    rust_service!(map, clean_feed)?;
    rust_service!(map, recover_harness_sessions)?;
    rust_service!(map, get_landing)?;
    rust_service!(map, cancel_landing)?;
    rust_service!(map, link_merge_request)?;
    rust_service!(map, list_merge_request_links)?;
    rust_service!(map, list_kill_switches)?;
    rust_service!(map, set_kill_switch)?;
    rust_service!(map, clear_kill_switch)?;
    rust_service!(map, get_rollout_status)?;
    rust_service!(map, export_focus_cost)?;
    rust_service!(map, get_cluster_status)?;
    rust_service!(map, list_repo_forges)?;
    rust_service!(map, migrate_repo_forge)?;
    rust_service!(map, record_agent_run)?;
    rust_service!(map, list_agent_runs)?;
    rust_service!(map, get_agent_run)
}

/// The current user when Agent Code is on and they hold `permission`; else an error on the context and `None`.
fn user_with(permission: &str) -> Option<String> {
    if !crate::switched_on() {
        add_error(crate::OFF_MESSAGE);
        return None;
    }
    let Some(user_id) = current_user() else {
        add_error("Agent Code needs a logged-in user");
        return None;
    };
    if !has_permission(permission) {
        add_error(format!("this needs the {permission} permission"));
        return None;
    }
    Some(user_id)
}

fn json_param(parameters: &Parameters, key: &str) -> serde_json::Value {
    match parameters.get(key) {
        Some(Value::String(text)) => serde_json::from_str(text).unwrap_or(serde_json::Value::Null),
        Some(value) => to_json(value),
        None => serde_json::Value::Null,
    }
}

fn runtime_dir() -> std::path::PathBuf {
    ExecutionContext::with_current(|ec| ec.factory().runtime_dir().to_path_buf()).unwrap_or_default()
}

/// `CommandServices.dispatch#Command`: one command (02 section 1). Internal commands are accepted only when the
/// caller passes `internal` true, which a client cannot: the service is `allow-remote="false"`.
fn dispatch_command(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(user_id) = user_with(USE_PERMISSION) else {
        return Ok(BTreeMap::new());
    };
    let command = json_param(parameters, "command");
    let internal = text(parameters, "internal").as_deref() == Some("true");
    match command::dispatch(facade, &user_id, &command, internal) {
        Ok(receipt) => Ok(out([
            ("sequence", receipt.sequence.map_or(Value::Null, Value::I64)),
            ("result", from_json(&receipt.result)),
            ("replayed", Value::Bool(receipt.replayed)),
        ])),
        Err(err) => {
            // a command that failed (a database error) is a fault; the others are refusals the command decided
            if err.code == "failed" {
                add_fault(err.to_string());
            } else {
                add_error(err.to_string());
            }
            Ok(out([("errorCode", Value::string(err.code))]))
        }
    }
}

/// `ShellServices.get#ShellSnapshot`: the user's sidebar and the change number it is at.
fn get_shell_snapshot(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(user_id) = user_with(USE_PERMISSION) else {
        return Ok(BTreeMap::new());
    };
    let snapshot = shell::snapshot(facade, &user_id)?;
    Ok(out([("snapshot", from_json(&snapshot))]))
}

/// `SettingsServices.get#Settings`: `kind` client (the user's), server or schema.
fn get_settings(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if user_with(USE_PERMISSION).is_none() {
        return Ok(BTreeMap::new());
    }
    let settings = match text(parameters, "kind").as_deref().unwrap_or("client") {
        "client" => serde_json::Value::Object(settings::client_settings()),
        "server" => serde_json::Value::Object(settings::server_settings(facade)),
        "schema" => settings::schema_json(),
        other => {
            add_error(format!("{other} is not a settings kind: client, server or schema"));
            return Ok(BTreeMap::new());
        }
    };
    Ok(out([("settings", from_json(&settings))]))
}

/// `SettingsServices.update#Settings`: a `patch` map of names to values; `Null` restores a default. Server settings
/// and policies need `AgentCodeAdmin` and a recent sign-in, as every setting of the instance does (the user's own do not).
fn update_settings(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let kind = text(parameters, "kind").unwrap_or_else(|| "client".into());
    let permission = if kind == "client" {
        USE_PERMISSION
    } else {
        ADMIN_PERMISSION
    };
    let Some(user_id) = user_with(permission) else {
        return Ok(BTreeMap::new());
    };
    let patch = json_param(parameters, "patch");
    let Some(patch) = patch.as_object() else {
        add_error("patch is a map of setting names to values");
        return Ok(BTreeMap::new());
    };
    // here and not only by the entity's rule: a default is restored with authorization off
    if matches!(kind.as_str(), "server" | "policy") && !moqui_core::service::require_recent_auth() {
        return Ok(BTreeMap::new());
    }
    let written = match kind.as_str() {
        "client" => settings::set_client(patch),
        "server" | "policy" => crate::support::in_tx(facade, settings::PREFERENCE, || {
            for (name, value) in patch {
                if kind == "server" {
                    settings::set_server(facade, name, value, &user_id)?;
                } else {
                    settings::set_policy(facade, name, value, &user_id)?;
                }
            }
            Ok(())
        }),
        other => Err(LibError::new(format!(
            "{other} is not a settings kind: client, server or policy"
        ))),
    };
    if let Err(err) = written {
        add_caught(&err);
    }
    Ok(BTreeMap::new())
}

/// `ShellServices.get#Descriptor`: the descriptor of the well-known route (no user data).
fn get_descriptor(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !crate::switched_on() {
        add_error(crate::OFF_MESSAGE);
        return Ok(BTreeMap::new());
    }
    let descriptor = environment::descriptor(facade, &runtime_dir(), false)?;
    Ok(out([("descriptor", from_json(&descriptor))]))
}

fn node_name() -> String {
    ExecutionContext::with_current(|ec| moqui_core::cluster::instance_id(ec.factory()))
        .flatten()
        .unwrap_or_else(|| format!("pid-{}", std::process::id()))
}

/// `EffectServices.run#Effects`: one pass of the effect worker (the `agent_code_effects` job, and the wake after a
/// commit).
fn run_effects(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    let pass = effect::run_due(facade, &node_name())?;
    Ok(out([
        ("done", Value::I64(i64::try_from(pass.done).unwrap_or_default())),
        ("retried", Value::I64(i64::try_from(pass.retried).unwrap_or_default())),
        ("failed", Value::I64(i64::try_from(pass.failed).unwrap_or_default())),
    ]))
}

/// `EffectServices.clean#AgentCodeFeed`: done effects after 7 days, receipts after 7 days, changes after 1 day. Each
/// part logs its own failure and the others go on.
fn clean_feed(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    let effects = effect::clean(facade)
        .map_err(|err| tracing::error!("agent code: the done effects were not cleaned: {err}"))
        .unwrap_or_default();
    let receipts = command::clean_receipts(facade)
        .map_err(|err| tracing::error!("agent code: the command receipts were not cleaned: {err}"))
        .unwrap_or_default();
    let before = now_millis() - 24 * 60 * 60 * 1000;
    let changes = facade
        .find(crate::change::CHANGE)
        .and_then(|find| {
            find.condition(Condition::less("changeDate", stamp(before)))
                .disable_authz()
                .delete_all()
        })
        .map_err(|err| tracing::error!("agent code: the old changes were not cleaned: {err}"))
        .unwrap_or_default();
    let count = |n: usize| Value::I64(i64::try_from(n).unwrap_or_default());
    Ok(out([
        ("effects", count(effects)),
        ("receipts", count(receipts)),
        ("changes", Value::I64(changes)),
    ]))
}

/// `EffectServices.recover#HarnessSessions`: the recovery pass of `run::recovery` for this node. A job and the node
/// start call it; it is not allowed remotely.
fn recover_harness_sessions(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    let node = crate::run::recovery::node();
    let node = if node.is_empty() { node_name() } else { node.to_string() };
    let continue_after = settings::server_value(facade, "continueThreadsAfterServerUpdate")
        .as_bool()
        .unwrap_or(true);
    let report = crate::run::recovery::recover(facade, &node, continue_after)?;
    let expired =
        crate::run::recovery::recover_expired(facade, &node, continue_after, moqui_core::cluster::db_now(facade))?;
    let count = |n: usize| Value::I64(i64::try_from(n).unwrap_or_default());
    Ok(out([
        ("sessions", count(report.sessions + expired.sessions)),
        ("restarted", count(report.restarted + expired.restarted)),
        ("interrupted", count(report.interrupted + expired.interrupted)),
        ("notResumable", count(report.not_resumable + expired.not_resumable)),
    ]))
}

/// `KernelServices.get#Landing`: read one landing request's state, attempt, and candidate commit.
fn get_landing(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if user_with(USE_PERMISSION).is_none() {
        return Ok(BTreeMap::new());
    }
    let Some(id) = text(parameters, "landingId") else {
        add_error("landingId is required");
        return Ok(BTreeMap::new());
    };
    match landing::load(facade, &id) {
        Ok(l) => Ok(out([(
            "landing",
            from_json(&serde_json::json!({
                "landingId": l.landing_id,
                "status": l.status.as_str(),
                "queueSeq": l.queue_seq,
                "attempt": l.attempt,
                "attemptId": l.attempt_id,
                "fenceGeneration": l.fence_generation,
                "predecessor": l.predecessor,
                "expectedBase": l.expected_base,
                "candidateCommit": l.candidate_commit,
                "reason": l.reason,
            })),
        )])),
        Err(err) => {
            add_caught(&err);
            Ok(BTreeMap::new())
        }
    }
}

/// `KernelServices.cancel#Landing`: cancel a landing request before publish begins.
fn cancel_landing(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(user_id) = user_with(USE_PERMISSION) else {
        return Ok(BTreeMap::new());
    };
    let Some(id) = text(parameters, "landingId") else {
        add_error("landingId is required");
        return Ok(BTreeMap::new());
    };
    let is_owner = has_permission(ADMIN_PERMISSION);
    match landing::cancel(facade, &id, &user_id, is_owner, now_millis()) {
        Ok(Ok(requeued)) => Ok(out([
            ("cancelled", Value::Bool(true)),
            ("requeued", from_json(&serde_json::json!(requeued))),
        ])),
        Ok(Err(refusal)) => {
            add_error(format!("cancel refused: {refusal:?}"));
            Ok(out([("cancelled", Value::Bool(false))]))
        }
        Err(err) => {
            add_caught(&err);
            Ok(BTreeMap::new())
        }
    }
}

/// `KernelServices.link#MergeRequest`: link a Smithy (or external read-only) MR/PR URL to a thread.
fn link_merge_request(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if user_with(USE_PERMISSION).is_none() {
        return Ok(BTreeMap::new());
    }
    let Some(thread_id) = text(parameters, "threadId") else {
        add_error("threadId is required");
        return Ok(BTreeMap::new());
    };
    let Some(raw) = text(parameters, "target") else {
        add_error("target is required");
        return Ok(BTreeMap::new());
    };
    let default_host = text(parameters, "defaultHost").unwrap_or_else(|| "smithy.local".into());
    let target = match pr::parse_target(&raw, &default_host) {
        Ok(t) => t,
        Err(e) => {
            add_error(format!("{}: {e:?}", e.code()));
            return Ok(BTreeMap::new());
        }
    };
    let source = text(parameters, "source").unwrap_or_else(|| "manual".into());
    match pr::link(facade, &thread_id, std::slice::from_ref(&target), &source, now_millis())? {
        Ok(linked) => {
            let (seq, created) = linked.first().copied().unwrap_or((0, false));
            Ok(out([
                ("linkSeq", Value::I64(seq)),
                ("created", Value::Bool(created)),
                ("url", Value::string(target.url())),
                ("hostKind", Value::string(target.host_kind)),
            ]))
        }
        Err(refusal) => {
            add_error(format!("{}: {refusal:?}", refusal.code()));
            Ok(BTreeMap::new())
        }
    }
}

/// `KernelServices.list#MergeRequestLinks`: list linked MRs/PRs on a thread.
fn list_merge_request_links(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if user_with(USE_PERMISSION).is_none() {
        return Ok(BTreeMap::new());
    }
    let Some(thread_id) = text(parameters, "threadId") else {
        add_error("threadId is required");
        return Ok(BTreeMap::new());
    };
    let (items, next) = pr::list(facade, &thread_id, &[], 0, pr::PAGE_MAX)?;
    let list_json: Vec<serde_json::Value> = items
        .iter()
        .map(|l| {
            serde_json::json!({
                "linkSeq": l.link_seq,
                "url": l.target.url(),
                "displayKey": l.target.display_key(),
                "hostKind": l.target.host_kind,
                "state": l.state,
                "watch": l.watch,
            })
        })
        .collect();
    Ok(out([
        ("links", from_json(&serde_json::Value::Array(list_json))),
        ("nextCursor", next.map_or(Value::Null, Value::I64)),
    ]))
}

fn parse_switch_scope(raw: &str) -> Option<ops::SwitchScope> {
    ops::SwitchScope::parse(raw)
}

/// `KernelServices.list#KillSwitches`: list active operational kill switches.
fn list_kill_switches(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    if user_with(USE_PERMISSION).is_none() {
        return Ok(BTreeMap::new());
    }
    let switches = ops::active(facade)?;
    let generation = ops::generation(facade)?;
    let rows: Vec<serde_json::Value> = switches
        .iter()
        .map(|s| {
            serde_json::json!({
                "scope": s.scope.as_str(),
                "scopeId": s.scope_id,
                "reason": s.reason,
                "setBy": s.set_by,
                "incidentId": s.incident_id,
            })
        })
        .collect();
    Ok(out([
        ("generation", Value::I64(generation)),
        ("switches", from_json(&serde_json::Value::Array(rows))),
    ]))
}

/// `KernelServices.set#KillSwitch`: set an operational kill switch (`AgentCodeAdmin`).
fn set_kill_switch(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(user_id) = user_with(ADMIN_PERMISSION) else {
        return Ok(BTreeMap::new());
    };
    let scope_str = text(parameters, "scope").unwrap_or_default();
    let Some(scope) = parse_switch_scope(&scope_str) else {
        add_error("scope must be cell, project, provider, model, driver, route, or adapter");
        return Ok(BTreeMap::new());
    };
    let id = text(parameters, "scopeId").unwrap_or_else(|| "*".into());
    let reason = text(parameters, "reason").unwrap_or_else(|| "operator-set".into());
    match ops::set_switch(
        facade,
        &ops::Actor::Operator(user_id),
        scope,
        &id,
        &reason,
        now_millis(),
    )? {
        Ok(gen) => Ok(out([("generation", Value::I64(gen))])),
        Err(refusal) => {
            add_error(format!("kill switch refused: {refusal:?}"));
            Ok(BTreeMap::new())
        }
    }
}

/// `KernelServices.clear#KillSwitch`: clear an operational kill switch (`AgentCodeAdmin`).
fn clear_kill_switch(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(user_id) = user_with(ADMIN_PERMISSION) else {
        return Ok(BTreeMap::new());
    };
    let scope_str = text(parameters, "scope").unwrap_or_default();
    let Some(scope) = parse_switch_scope(&scope_str) else {
        add_error("scope must be cell, project, provider, model, driver, route, or adapter");
        return Ok(BTreeMap::new());
    };
    let id = text(parameters, "scopeId").unwrap_or_else(|| "*".into());
    match ops::clear_switch(facade, &ops::Actor::Operator(user_id), scope, &id, now_millis())? {
        Ok(gen) => Ok(out([("generation", Value::I64(gen))])),
        Err(refusal) => {
            add_error(format!("clear kill switch refused: {refusal:?}"));
            Ok(BTreeMap::new())
        }
    }
}

/// `KernelServices.get#RolloutStatus`: read blue/green or canary rollout status.
fn get_rollout_status(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if user_with(USE_PERMISSION).is_none() {
        return Ok(BTreeMap::new());
    }
    let Some(rollout_id) = text(parameters, "rolloutId") else {
        add_error("rolloutId is required");
        return Ok(BTreeMap::new());
    };
    let Some(r) = rollout::load(facade, &rollout_id)? else {
        add_error(format!("no rollout {rollout_id}"));
        return Ok(BTreeMap::new());
    };
    let weight_bp = rollout::STEPS.get(r.step).map_or(0, |s| s.weight_bp);
    Ok(out([(
        "rollout",
        from_json(&serde_json::json!({
            "rolloutId": r.id,
            "cell": r.cell,
            "kind": format!("{:?}", r.kind),
            "status": format!("{:?}", r.status),
            "weightBp": weight_bp,
            "stepIndex": r.step,
        })),
    )]))
}

/// `KernelServices.export#FocusCost`: export one UTC day of FOCUS 1.4 cost rows (`CO-FOCUS`).
fn export_focus_cost(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if user_with(ADMIN_PERMISSION).is_none() {
        return Ok(BTreeMap::new());
    }
    let day_ms = text(parameters, "dayMillis")
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or_else(now_millis);
    let rows = cost_focus::export_day(facade, day_ms, &[])?;
    let faults = cost_focus::validate(&rows);
    Ok(out([
        ("rows", from_json(&serde_json::Value::Array(rows))),
        ("faults", from_json(&serde_json::json!(faults))),
    ]))
}

/// `KernelServices.get#ClusterStatus`: read live Kubernetes node inventory, UIDs, heavy slots, and GPUs (`D100`).
fn get_cluster_status(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    if user_with(ADMIN_PERMISSION).is_none() {
        return Ok(BTreeMap::new());
    }
    let context = text(parameters, "context");
    let kube_cfg = match moqui_kube::KubeConfig::detect(context.as_deref()) {
        Ok(c) => c,
        Err(e) => {
            add_error(format!("kube config: {e}"));
            return Ok(BTreeMap::new());
        }
    };
    let client = match moqui_kube::HttpKubeClient::new(kube_cfg) {
        Ok(c) => c,
        Err(e) => {
            add_error(format!("kube client: {e}"));
            return Ok(BTreeMap::new());
        }
    };
    let nodes = match moqui_kube::KubeApi::list_nodes(&client) {
        Ok(n) => n,
        Err(e) => {
            add_error(format!("kube list_nodes: {e}"));
            return Ok(BTreeMap::new());
        }
    };
    let items: Vec<serde_json::Value> = nodes
        .iter()
        .map(|n| {
            serde_json::json!({
                "name": n.name,
                "uid": n.uid,
                "ready": n.is_ready(),
                "heavy": n.capacity.get("moqui.org/heavy"),
                "gpus": n.allocatable_gpus(),
            })
        })
        .collect();
    Ok(out([("nodes", from_json(&serde_json::Value::Array(items)))]))
}

/// `KernelServices.list#RepoForges`: list per-repo GitHub <-> Smithy migration stages (plan 17 SC-1).
fn list_repo_forges(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    if user_with(USE_PERMISSION).is_none() {
        return Ok(BTreeMap::new());
    }
    let repos = crate::egress::forge::list_repo_forges(facade)?;
    let items: Vec<serde_json::Value> = repos
        .iter()
        .map(crate::egress::forge::RepoForgePolicy::to_json)
        .collect();
    Ok(out([("repos", from_json(&serde_json::Value::Array(items)))]))
}

/// `KernelServices.migrate#RepoForge`: set, promote, or roll back one repo's forge stage (`AgentCodeAdmin`).
fn migrate_repo_forge(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if user_with(ADMIN_PERMISSION).is_none() {
        return Ok(BTreeMap::new());
    }
    let Some(repo) = text(parameters, "repo") else {
        add_error("repo is required");
        return Ok(BTreeMap::new());
    };
    let action = text(parameters, "action").unwrap_or_else(|| "promote".into());
    let router = crate::egress::forge::ForgeRouter::default();
    for existing in crate::egress::forge::list_repo_forges(facade)? {
        router.set_stage(&existing.repo, existing.stage, existing.mirror_url, existing.updated_ms);
    }
    let now = now_millis();
    let res = match action.as_str() {
        "set" => {
            let stage_str = text(parameters, "stage").unwrap_or_else(|| "github".into());
            crate::egress::forge::ForgeStage::parse(&stage_str)
                .map(|stage| router.set_stage(&repo, stage, text(parameters, "mirrorUrl"), now))
        }
        "promote" => {
            let lag = parameters
                .get("mirrorLagCommits")
                .and_then(|v| to_json(v).as_u64())
                .unwrap_or(0);
            let ci = parameters
                .get("targetCiGreen")
                .and_then(|v| to_json(v).as_bool())
                .unwrap_or(true);
            router.promote(
                &repo,
                &crate::egress::forge::MigrationPreflight {
                    mirror_lag_commits: lag,
                    target_ci_green: ci,
                },
                now,
            )
        }
        "rollback" => router.rollback(&repo, now),
        other => Err(format!("unknown migrate action: {other}")),
    };
    match res {
        Ok(policy) => {
            crate::egress::forge::save_repo_forge(facade, &policy)?;
            Ok(out([("policy", from_json(&policy.to_json()))]))
        }
        Err(msg) => {
            add_error(msg);
            Ok(BTreeMap::new())
        }
    }
}

/// `RunDatasetServices.record#AgentRun`: persist one canonical run record and its direct outputs once.
fn record_agent_run(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(user_id) = user_with(USE_PERMISSION) else {
        return Ok(BTreeMap::new());
    };
    let payload = json_param(parameters, "run");
    match run_dataset::record_run(facade, &user_id, &payload) {
        Ok(recorded) => Ok(out([
            ("runId", Value::string(recorded.run_id)),
            ("storedOutputs", Value::I64(recorded.stored_outputs)),
            ("skippedDuplicates", Value::I64(recorded.skipped_duplicates)),
        ])),
        Err(err) => {
            add_error(err.to_string());
            Ok(BTreeMap::new())
        }
    }
}

/// `RunDatasetServices.list#AgentRuns`: list recorded runs newest first.
fn list_agent_runs(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(user_id) = user_with(USE_PERMISSION) else {
        return Ok(BTreeMap::new());
    };
    let owner = (!has_permission(ADMIN_PERMISSION)).then_some(user_id.as_str());
    let limit = parameters
        .get("limit")
        .and_then(|value| match value {
            Value::I64(n) => usize::try_from(*n).ok(),
            Value::I32(n) => usize::try_from(*n).ok(),
            _ => None,
        })
        .unwrap_or(50);
    let runs = run_dataset::list_runs(
        facade,
        owner,
        text(parameters, "projectId").as_deref(),
        text(parameters, "conversationId").as_deref(),
        text(parameters, "statusId").as_deref(),
        limit,
    )?;
    Ok(out([("runs", from_json(&serde_json::Value::Array(runs)))]))
}

/// `RunDatasetServices.get#AgentRun`: fetch one run record with all of its direct outputs.
fn get_agent_run(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(user_id) = user_with(USE_PERMISSION) else {
        return Ok(BTreeMap::new());
    };
    let owner = (!has_permission(ADMIN_PERMISSION)).then_some(user_id.as_str());
    let Some(run_id) = text(parameters, "runId") else {
        add_error("runId is required");
        return Ok(BTreeMap::new());
    };
    match run_dataset::get_run(facade, owner, &run_id)? {
        Some((run, outputs)) => Ok(out([
            ("run", from_json(&run)),
            ("outputs", from_json(&serde_json::Value::Array(outputs))),
        ])),
        None => {
            add_error(format!("run {run_id} not found"));
            Ok(BTreeMap::new())
        }
    }
}
