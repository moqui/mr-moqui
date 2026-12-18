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

//! The run commands of a harness thread (plans/agent-code/02-Orchestration.md sections 4 and 5): `message.dispatch`
//! with its dispatch modes, `run.interrupt`, `runtime-request.respond`, the queue commands and
//! `provider-session.detach`. Each writes its rows under the thread lock and leaves the harness work to an effect
//! ([`crate::run::effects`]).
//!
//! Dispatch rules (section 4.1, the policy of T3's `CommandPolicy.ts` for harnesses that declare active steering,
//! as Claude and Codex do):
//!
//! | `dispatchMode` | With an active run | With none |
//! |---|---|---|
//! | `start_immediately` | queued first | started |
//! | `queue_after_active` | queued last | started, unless runs wait or the queue is held |
//! | `steer_active` | steer input on the target run | started |
//! | `restart_active` | target interrupted, run queued first | started |
//! | `defer_start` | prepared | prepared |
//!
//! With no `dispatchMode` the client setting `followUpBehavior` picks: `steer` (default) or `queue`.

use moqui_core::entity::EntityValue;
use moqui_db::sql::Condition;
use moqui_lib::object::Value;
use serde_json::json;

use super::{Call, CommandError, CommandType, Outcome};
use crate::change::ChangeSpec;
use crate::effect::EffectSpec;
use crate::order_key;
use crate::run::mirror::{new_message, new_part};
use crate::run::{
    effects, is_active, ACTIVE, APPROVAL, ATTEMPT, CANCELED, COMPLETED, INPUT, INTERRUPTED, PREPARED, QUEUED,
    ROLLED_BACK, RUN, SUBMITTED,
};
use crate::support::text_of;

/// The longest message text (2 MiB).
pub const TEXT_MAX: usize = 2 * 1024 * 1024;

const fn client(name: &'static str, handler: super::Handler) -> CommandType {
    CommandType {
        name,
        handler,
        internal: false,
        creates_thread: false,
    }
}

pub(super) const TYPES: &[CommandType] = &[
    client("message.dispatch", dispatch),
    client("run.interrupt", interrupt),
    client("runtime-request.respond", respond),
    client("prepared-run.release", release),
    client("queue.resume", queue_resume),
    client("queued-run.cancel", queued_cancel),
    client("queued-run.start", queued_start),
    client("queued-run.reorder", queued_reorder),
    client("provider-session.detach", detach),
    client("checkpoint.rollback", rollback),
];

fn failed(err: &moqui_lib::error::Error) -> CommandError {
    CommandError::failed(err)
}

/// A dispatch mode as its wire name and `AgentDispatchMode` enum id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Start,
    Queue,
    Steer,
    Restart,
    Defer,
}

impl Mode {
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "start_immediately" => Self::Start,
            "queue_after_active" => Self::Queue,
            "steer_active" => Self::Steer,
            "restart_active" => Self::Restart,
            "defer_start" => Self::Defer,
            _ => return None,
        })
    }

    #[must_use]
    pub fn enum_id(self) -> &'static str {
        match self {
            Self::Start => "AgdmStart",
            Self::Queue => "AgdmQueue",
            Self::Steer => "AgdmSteer",
            Self::Restart => "AgdmInterrupt",
            Self::Defer => "AgdmDefer",
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Start => "start_immediately",
            Self::Queue => "queue_after_active",
            Self::Steer => "steer_active",
            Self::Restart => "restart_active",
            Self::Defer => "defer_start",
        }
    }
}

/// What a dispatch does, from the mode and the thread's runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// A new run, submitted, and its start effect.
    Start,
    /// A new run in the queue; `first` puts it before the runs that wait.
    Enqueue { first: bool },
    /// Steer input on the run.
    Steer(String),
    /// Interrupt the run, then queue the new run first.
    Restart(String),
    /// A new run that waits for its launch.
    Prepare,
}

/// The plan of a dispatch. `active` is the thread's active run, `waiting` whether runs wait in the queue, `held`
/// whether the queue is held.
#[must_use]
pub fn plan(mode: Mode, active: Option<&str>, target: Option<&str>, waiting: bool, held: bool) -> Plan {
    let target = target.or(active).map(str::to_string);
    match (mode, active) {
        (Mode::Defer, _) => Plan::Prepare,
        (Mode::Start, Some(_)) => Plan::Enqueue { first: true },
        (Mode::Queue, Some(_)) => Plan::Enqueue { first: false },
        (Mode::Queue, None) if waiting || held => Plan::Enqueue { first: false },
        (Mode::Steer, Some(_)) => target.map_or(Plan::Enqueue { first: false }, Plan::Steer),
        (Mode::Restart, Some(_)) => target.map_or(Plan::Enqueue { first: true }, Plan::Restart),
        _ => Plan::Start,
    }
}

fn runs(call: &Call<'_>, statuses: &[&str]) -> Result<Vec<EntityValue>, CommandError> {
    let rows = call
        .facade
        .find(RUN)
        .and_then(|find| {
            find.eq("conversationId", Value::string(call.thread_id()))
                .condition(Condition::is_null("parentRunId"))
                .condition(Condition::is_in(
                    "statusId",
                    statuses.iter().map(|status| Value::string(*status)).collect(),
                ))
                .order_by("queueOrderKey", false)
                .disable_authz()
                .list()
        })
        .map_err(|err| failed(&err))?;
    Ok(rows.iter().cloned().collect())
}

fn run_of_thread(call: &Call<'_>, run_id: &str) -> Result<EntityValue, CommandError> {
    call.facade
        .find(RUN)
        .and_then(|find| {
            find.eq("agentRunId", Value::string(run_id))
                .eq("conversationId", Value::string(call.thread_id()))
                .for_update(true)
                .disable_authz()
                .one()
        })
        .map_err(|err| failed(&err))?
        .ok_or_else(|| CommandError::not_found(format!("thread {} has no run {run_id}", call.thread_id())))
}

fn run_changed(call: &Call<'_>, run_id: &str, status: &str) -> ChangeSpec {
    ChangeSpec {
        change_type: "run.updated".into(),
        conversation_id: Some(call.thread_id()),
        project_id: None,
        user_id: Some(call.user_id.to_string()),
        payload: json!({"runId": run_id, "threadId": call.thread_id(), "status": status}),
    }
}

fn effect(call: &Call<'_>, effect_type: &str, payload: serde_json::Value) -> EffectSpec {
    EffectSpec {
        effect_type: effect_type.to_string(),
        conversation_id: Some(call.thread_id()),
        payload,
    }
}

fn queue_key(call: &Call<'_>, first: bool) -> Result<String, CommandError> {
    let queued = runs(call, &[QUEUED])?;
    let keys: Vec<String> = queued.iter().filter_map(|row| text_of(row, "queueOrderKey")).collect();
    let (before, after) = if first {
        (None, keys.first().map(String::as_str))
    } else {
        (keys.last().map(String::as_str), None)
    };
    order_key::key_between(before, after).map_err(|err| CommandError::invalid(err.to_string()))
}

/// Keep string modes for existing callers. A malformed tagged mode must never select the default.
fn dispatch_options(command: &serde_json::Value) -> Result<(Mode, Option<String>), CommandError> {
    if command.get("freshContext").is_some_and(|v| v != &json!(false))
        || command.get("outputSchema").is_some_and(|v| !v.is_null())
    {
        return Err(CommandError::invalid(
            "this harness cannot guarantee a fresh context or structured output",
        ));
    }
    if command
        .get("attachments")
        .is_some_and(|items| items.as_array().is_none_or(|items| !items.is_empty()))
    {
        return Err(CommandError::invalid("this harness cannot deliver attachments"));
    }
    let requested = command.get("dispatchMode");
    let tagged = requested.is_some_and(serde_json::Value::is_object);
    let mode = if let Some(value) = requested {
        let name = if tagged { value.get("type") } else { Some(value) };
        name.and_then(serde_json::Value::as_str)
            .and_then(Mode::parse)
            .ok_or_else(|| CommandError::invalid("invalid dispatch mode"))?
    } else {
        let follow = crate::settings::client_settings().remove("followUpBehavior");
        if follow.as_ref().and_then(serde_json::Value::as_str) == Some("queue") {
            Mode::Queue
        } else {
            Mode::Steer
        }
    };
    let source = requested.filter(|value| value.is_object()).unwrap_or(command);
    if tagged && (command.get("targetRunId").is_some() || source.get("workspaceStrategy").is_some()) {
        return Err(CommandError::invalid("unsupported or ambiguous dispatch options"));
    }
    let target = source
        .get("targetRunId")
        .map(|value| {
            value
                .as_str()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| CommandError::invalid("invalid targetRunId"))
        })
        .transpose()?;
    if tagged && matches!(mode, Mode::Restart | Mode::Steer) != target.is_some() {
        return Err(CommandError::invalid(
            "targetRunId is required only for steer and restart",
        ));
    }
    if let Some(explicit) = command.get("explicitQueue") {
        if explicit.as_bool() != Some(true)
            || !matches!(mode, Mode::Queue | Mode::Start)
            || target.is_some()
            || command.get("deliveryIntent").is_some()
        {
            return Err(CommandError::invalid("conflicting explicit queue options"));
        }
        return Ok((Mode::Queue, None));
    }
    if let Some(intent) = command.get("deliveryIntent") {
        match intent.as_str() {
            // No live provider capabilities have been established for an automatic steer.
            Some("auto") if mode != Mode::Defer => return Ok((Mode::Queue, target)),
            Some("steer") if mode == Mode::Steer => {}
            Some("restart") if mode == Mode::Restart => {}
            _ => {
                return Err(CommandError::invalid(
                    "unsupported delivery intent for this dispatch mode",
                ))
            }
        }
    }
    Ok((mode, target))
}

fn record_client_message(call: &Call<'_>, message_id: &str) -> Result<(), CommandError> {
    let facade = call.facade;
    if let Some(client_id) = call.text("messageId") {
        let mut message = facade
            .find(crate::run::MESSAGE)
            .and_then(|find| {
                find.eq("agentMessageId", Value::string(message_id))
                    .disable_authz()
                    .one()
            })
            .map_err(|err| failed(&err))?
            .ok_or_else(|| CommandError::invalid("the message row is missing"))?;
        message.set("clientMessageId", Value::string(client_id));
        message.update(facade).map_err(|err| failed(&err))?;
    }
    Ok(())
}

fn check_execution_mode(thread: &EntityValue) -> Result<(), CommandError> {
    if text_of(thread, "runtimeModeEnumId").as_deref() == Some("AgrmFull")
        && crate::support::current_user().is_some()
        && !crate::support::has_permission(crate::HOST_PERMISSION)
    {
        return Err(CommandError::forbidden(crate::HOST_PERMISSION));
    }
    Ok(())
}

pub(super) fn dispatch(call: &mut Call<'_>) -> Result<Outcome, CommandError> {
    let thread = call.thread()?.clone();
    check_execution_mode(&thread)?;
    if text_of(&thread, "statusId").as_deref() != Some("AgcActive") {
        return Err(CommandError::conflict("the thread is archived"));
    }
    let text = call
        .command
        .get("text")
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| CommandError::invalid("the message needs text"))?
        .to_string();
    if text.len() > TEXT_MAX {
        return Err(CommandError::invalid("the message text is over 2 MiB"));
    }
    let (mode, target) = dispatch_options(call.command)?;
    // only this thread's own top-level runs hold the queue; a child run (parentRunId) never does (plan NC-1)
    let active = runs(call, ACTIVE)?;
    let active_id = active.first().and_then(|row| text_of(row, "agentRunId"));
    let queued = runs(call, &[QUEUED])?;
    let held = queued
        .iter()
        .any(|row| text_of(row, "queueHeld").as_deref() == Some("Y"));
    if let Some(target) = &target {
        if active_id.as_ref() != Some(target) {
            return Err(CommandError::conflict("the target is not the current top-level run"));
        }
        let row = run_of_thread(call, target)?;
        if !is_active(&text_of(&row, "statusId").unwrap_or_default()) {
            return Err(CommandError::conflict(format!("run {target} is not active")));
        }
    }
    let plan = plan(mode, active_id.as_deref(), target.as_deref(), !queued.is_empty(), held);
    match text_of(&thread, "engineEnumId").as_deref() {
        Some("AgengNative") => {
            if !matches!(plan, Plan::Start)
                || !active.is_empty()
                || !queued.is_empty()
                || target.is_some()
                || matches!(mode, Mode::Restart | Mode::Defer)
            {
                return Err(CommandError::conflict(
                    "Assist needs an idle conversation and an immediate start",
                ));
            }
            return start_native(call, &text);
        }
        Some("AgengHarness") => {}
        _ => return Err(CommandError::invalid("unknown execution engine")),
    }
    let facade = call.facade;
    let thread_id = call.thread_id();

    if let Plan::Steer(run_id) = &plan {
        let message_id = new_message(facade, &thread_id, Some(run_id), "user", Some(call.user_id), call.now)
            .map_err(|err| failed(&err))?;
        new_part(facade, &message_id, 1, "AgpkText", &text, None).map_err(|err| failed(&err))?;
        record_client_message(call, &message_id)?;
        let mut input = facade.make_value(INPUT).map_err(|err| failed(&err))?;
        input.set_sequenced_id_primary(facade).map_err(|err| failed(&err))?;
        input.set("agentRunId", Value::string(run_id));
        input.set("inputKindEnumId", Value::string("AgikSteer"));
        input.set("userId", Value::string(call.user_id));
        input.set("messageText", Value::string(&text));
        input.set("receivedDate", crate::support::stamp(call.now));
        if let Some(client_id) = call.text("messageId") {
            input.set("clientMessageId", Value::string(client_id));
        }
        input.create(facade).map_err(|err| failed(&err))?;
        let input_id = text_of(&input, "inputId").unwrap_or_default();
        return Ok(Outcome {
            result: json!({"threadId": thread_id, "messageId": message_id, "runId": run_id, "inputId": input_id,
                           "dispatchMode": Mode::Steer.name()}),
            changes: Vec::new(),
            effects: vec![effect(
                call,
                effects::STEER,
                json!({"runId": run_id, "inputId": input_id, "messageId": message_id}),
            )],
        });
    }

    let (status, key, mut effects_out) = match &plan {
        Plan::Start => (SUBMITTED, None, Vec::new()),
        Plan::Enqueue { first } => (QUEUED, Some(queue_key(call, *first)?), Vec::new()),
        Plan::Restart(target) => {
            let mut row = run_of_thread(call, target)?;
            row.set("cancelRequested", Value::string("Y"));
            row.update(facade).map_err(|err| failed(&err))?;
            (
                QUEUED,
                Some(queue_key(call, true)?),
                vec![effect(call, effects::INTERRUPT, json!({"runId": target}))],
            )
        }
        Plan::Prepare => (PREPARED, None, Vec::new()),
        Plan::Steer(_) => unreachable!("handled above"),
    };
    let ordinal = call
        .facade
        .find(RUN)
        .and_then(|find| {
            find.eq("conversationId", Value::string(&thread_id))
                .disable_authz()
                .count()
        })
        .map_err(|err| failed(&err))?
        + 1;
    let mut run = facade.make_value(RUN).map_err(|err| failed(&err))?;
    run.set_sequenced_id_primary(facade).map_err(|err| failed(&err))?;
    let run_id = text_of(&run, "agentRunId").unwrap_or_default();
    run.set("conversationId", Value::string(&thread_id));
    run.set("userId", Value::string(call.user_id));
    run.set("runAsUserId", Value::string(call.user_id));
    run.set("surfaceEnumId", Value::string(crate::shell::SURFACE));
    run.set("statusId", Value::string(status));
    run.set("runOrdinal", Value::I64(ordinal));
    run.set("dispatchModeEnumId", Value::string(mode.enum_id()));
    run.set("cancelRequested", Value::string("N"));
    run.set("lastEventSeq", Value::I64(0));
    run.set("submittedDate", crate::support::stamp(call.now));
    for field in [
        "providerInstanceId",
        "harnessThreadId",
        "harnessModel",
        "reasoningLevel",
        "runtimeModeEnumId",
        "interactionModeEnumId",
    ] {
        if let Some(value) = text_of(&thread, field) {
            run.set(field, Value::string(value));
        }
    }
    // the external-harness marker that moqui-llm's usage writer checks
    if let Some(instance) = text_of(&thread, "providerInstanceId") {
        run.set("externalHarnessId", Value::string(instance));
    }
    if let Some(key) = &key {
        run.set("queueOrderKey", Value::string(key));
    }
    if let Some(client_id) = call.text("messageId") {
        run.set("clientRequestId", Value::string(client_id));
    }
    run.create(facade).map_err(|err| failed(&err))?;
    let message_id = new_message(facade, &thread_id, Some(&run_id), "user", Some(call.user_id), call.now)
        .map_err(|err| failed(&err))?;
    new_part(facade, &message_id, 1, "AgpkText", &text, None).map_err(|err| failed(&err))?;
    record_client_message(call, &message_id)?;
    if status == SUBMITTED {
        effects_out.push(effect(call, effects::START, json!({"runId": run_id})));
    }
    let used = match &plan {
        Plan::Start => mode,
        Plan::Enqueue { .. } => Mode::Queue,
        Plan::Restart(_) => Mode::Restart,
        Plan::Prepare => Mode::Defer,
        Plan::Steer(_) => Mode::Steer,
    };
    Ok(Outcome {
        result: json!({"threadId": thread_id, "messageId": message_id, "runId": run_id, "status": status,
                       "dispatchMode": used.name()}),
        changes: vec![run_changed(call, &run_id, status)],
        effects: effects_out,
    })
}

fn start_native(call: &Call<'_>, text: &str) -> Result<Outcome, CommandError> {
    let thread = call.thread()?;
    let field = |name| text_of(thread, name);
    if field("agentId").as_deref() != Some(crate::native::AGENT)
        || field("runtimeModeEnumId").as_deref() != Some("AgrmApproval")
        || field("interactionModeEnumId").as_deref() != Some("AgimDefault")
        || field("workRootId").is_some()
        || field("parentRunId").is_some()
        || field("providerInstanceId").is_some()
        || field("activeRunId").is_some()
        || field("reasoningLevel").is_some()
        || field("modelOptionsJson").is_some_and(|v| v != "{}")
    {
        return Err(CommandError::invalid(
            "Assist requires a root workspace, manual approval and the configured model",
        ));
    }
    let project = field("projectId").ok_or_else(|| CommandError::invalid("Assist requires a project"))?;
    if !super::thread::may_work_in(call, &project)? {
        return Err(CommandError::not_found("unknown project"));
    }
    let command = call
        .text("commandId")
        .ok_or_else(|| CommandError::invalid("missing commandId"))?;
    let message = call
        .text("messageId")
        .ok_or_else(|| CommandError::invalid("missing messageId"))?;
    let thread_id = call.thread_id();
    let turn = crate::native::Turn {
        user: call.user_id,
        thread: &thread_id,
        request: &command,
        message: &message,
        text,
    };
    let (run_id, status) = crate::native::start(call.facade, &turn).map_err(|err| failed(&err))?;
    // The caller holds the conversation lock. Assign the same ordinal used by the browser's history.
    let ordinal = call
        .facade
        .find(RUN)
        .and_then(|find| {
            find.eq("conversationId", Value::string(&thread_id))
                .disable_authz()
                .count()
        })
        .map_err(|err| failed(&err))?;
    let mut run = run_of_thread(call, &run_id)?;
    run.set("runOrdinal", Value::I64(ordinal));
    run.set("dispatchModeEnumId", Value::string(Mode::Start.enum_id()));
    run.update(call.facade).map_err(|err| failed(&err))?;
    Ok(Outcome {
        result: json!({"threadId":thread_id,"runId":run_id,"messageId":message,"status":status,"dispatchMode":Mode::Start.name()}),
        changes: vec![run_changed(call, &run_id, status)],
        effects: Vec::new(),
    })
}

fn interrupt(call: &mut Call<'_>) -> Result<Outcome, CommandError> {
    let run_id = call
        .text("runId")
        .ok_or_else(|| CommandError::invalid("run.interrupt needs a runId"))?;
    let mut run = run_of_thread(call, &run_id)?;
    let status = text_of(&run, "statusId").unwrap_or_default();
    if text_of(call.thread()?, "engineEnumId").as_deref() == Some("AgengNative") {
        if text_of(&run, "userId").as_deref() != Some(call.user_id)
            || text_of(&run, "surfaceEnumId").as_deref() != Some(crate::shell::SURFACE)
            || text_of(&run, "externalHarnessId").is_some()
            || text_of(&run, "parentRunId").is_some()
        {
            return Err(CommandError::not_found("unknown native run"));
        }
        let cancel = !crate::run::is_terminal(&status);
        if cancel {
            crate::native::notify_cancel(call.facade, call.user_id, &run_id).map_err(|err| failed(&err))?;
            run.set("cancelRequested", Value::string("Y"));
            run.update(call.facade).map_err(|err| failed(&err))?;
        }
        return Ok(Outcome {
            result: json!({"threadId":call.thread_id(),"runId":run_id,"status":status,"cancelRequested":cancel}),
            ..Outcome::default()
        });
    }
    let hold = call.flag("holdQueue").unwrap_or(false);
    let mut changes = Vec::new();
    if hold {
        for mut row in runs(call, &[QUEUED])? {
            row.set("queueHeld", Value::string("Y"));
            row.update(call.facade).map_err(|err| failed(&err))?;
        }
    }
    if status == QUEUED {
        run.set("statusId", Value::string(CANCELED));
        run.set("endedDate", crate::support::stamp(call.now));
        run.set("statusReason", Value::string("cancelled in the queue"));
        run.update(call.facade).map_err(|err| failed(&err))?;
        changes.push(run_changed(call, &run_id, CANCELED));
        return Ok(Outcome {
            result: json!({"threadId": call.thread_id(), "runId": run_id, "status": CANCELED}),
            changes,
            effects: Vec::new(),
        });
    }
    if !is_active(&status) {
        // run.interrupt only acknowledges: an ended run has nothing to stop
        return Ok(Outcome {
            result: json!({"threadId": call.thread_id(), "runId": run_id, "status": status}),
            changes,
            effects: Vec::new(),
        });
    }
    run.set("cancelRequested", Value::string("Y"));
    if let Some(reason) = call.text("reason") {
        run.set("statusReason", Value::string(reason));
    }
    run.update(call.facade).map_err(|err| failed(&err))?;
    Ok(Outcome {
        result: json!({"threadId": call.thread_id(), "runId": run_id, "status": status, "cancelRequested": true}),
        changes,
        effects: vec![effect(call, effects::INTERRUPT, json!({"runId": run_id}))],
    })
}

fn respond(call: &mut Call<'_>) -> Result<Outcome, CommandError> {
    let request_id = call
        .text("requestId")
        .ok_or_else(|| CommandError::invalid("runtime-request.respond needs a requestId"))?;
    let decision_name = call
        .text("decision")
        .ok_or_else(|| CommandError::invalid("runtime-request.respond needs a decision"))?;
    let feedback = call.text("feedback");
    if effects::decision(&decision_name, feedback.as_deref()).is_none() {
        return Err(CommandError::invalid(format!(
            "{decision_name} is not allow, allowForSession or deny"
        )));
    }
    let mut approval = call
        .facade
        .find(APPROVAL)
        .and_then(|find| {
            find.eq("agentApprovalId", Value::string(&request_id))
                .for_update(true)
                .disable_authz()
                .one()
        })
        .map_err(|err| failed(&err))?
        .ok_or_else(|| CommandError::not_found(format!("there is no request {request_id}")))?;
    let run_id = text_of(&approval, "agentRunId").unwrap_or_default();
    run_of_thread(call, &run_id)?;
    if text_of(&approval, "notResumable").as_deref() == Some("Y") {
        return Err(CommandError {
            code: "not_resumable",
            message: "the harness session that asked is gone".into(),
            required_permission: None,
        });
    }
    if text_of(&approval, "statusId").as_deref() != Some("AgaPending") {
        return Err(CommandError::conflict(format!(
            "request {request_id} is answered or expired"
        )));
    }
    let request_ref = text_of(&approval, "harnessRequestRef")
        .ok_or_else(|| CommandError::invalid(format!("request {request_id} is not a harness request")))?;
    let allowed = decision_name != "deny" && decision_name != "decline";
    approval.set(
        "statusId",
        Value::string(if allowed { "AgaApproved" } else { "AgaRejected" }),
    );
    approval.set("decisionUserId", Value::string(call.user_id));
    approval.set("decisionDate", crate::support::stamp(call.now));
    approval.set("decisionChannel", Value::string("agent-code"));
    if matches!(decision_name.as_str(), "allowForSession" | "acceptForSession") {
        approval.set("scopeEnumId", Value::string("AgasSession"));
    }
    if let Some(feedback) = &feedback {
        approval.set("feedback", Value::string(feedback));
    }
    approval.update(call.facade).map_err(|err| failed(&err))?;
    Ok(Outcome {
        result: json!({"threadId": call.thread_id(), "requestId": request_id, "runId": run_id,
                       "decision": decision_name}),
        changes: Vec::new(),
        effects: vec![effect(
            call,
            effects::RESPOND,
            json!({"runId": run_id, "requestRef": request_ref, "decision": decision_name, "feedback": feedback}),
        )],
    })
}

fn queue_resume(call: &mut Call<'_>) -> Result<Outcome, CommandError> {
    let mut released = 0;
    for mut row in runs(call, &[QUEUED])? {
        if text_of(&row, "queueHeld").as_deref() == Some("Y") {
            row.set("queueHeld", Value::string("N"));
            row.update(call.facade).map_err(|err| failed(&err))?;
            released += 1;
        }
    }
    Ok(Outcome {
        result: json!({"threadId": call.thread_id(), "released": released}),
        changes: Vec::new(),
        effects: vec![effect(call, effects::QUEUE_NEXT, json!({"threadId": call.thread_id()}))],
    })
}

/// Release only the caller's prepared top-level harness run. Keep the current queue order.
fn release(call: &mut Call<'_>) -> Result<Outcome, CommandError> {
    let id = call
        .text("runId")
        .ok_or_else(|| CommandError::invalid("missing runId"))?;
    let mut row = run_of_thread(call, &id)?;
    check_execution_mode(&row)?;
    if text_of(call.thread()?, "statusId").as_deref() != Some("AgcActive")
        || text_of(&row, "statusId").as_deref() != Some(PREPARED)
        || text_of(&row, "parentRunId").is_some()
        || text_of(&row, "externalHarnessId").is_none()
        || text_of(&row, "userId").as_deref() != Some(call.user_id)
    {
        return Err(CommandError::conflict("not a prepared top-level harness run"));
    }
    let (status, effects) = if runs(call, ACTIVE)?.is_empty() && runs(call, &[QUEUED])?.is_empty() {
        (SUBMITTED, vec![effect(call, effects::START, json!({"runId":id}))])
    } else {
        row.set("queueOrderKey", Value::string(queue_key(call, false)?));
        (
            QUEUED,
            vec![effect(call, effects::QUEUE_NEXT, json!({"threadId":call.thread_id()}))],
        )
    };
    row.set("statusId", Value::string(status));
    row.update(call.facade).map_err(|err| failed(&err))?;
    Ok(Outcome {
        result: json!({"threadId":call.thread_id(),"runId":id,"status":status}),
        changes: vec![run_changed(call, &id, status)],
        effects,
    })
}

fn queued_run(call: &Call<'_>) -> Result<(String, EntityValue), CommandError> {
    let run_id = call
        .text("runId")
        .ok_or_else(|| CommandError::invalid("the command needs a runId"))?;
    let run = run_of_thread(call, &run_id)?;
    if text_of(&run, "statusId").as_deref() != Some(QUEUED) {
        return Err(CommandError::conflict(format!("run {run_id} is not queued")));
    }
    Ok((run_id, run))
}

fn queued_cancel(call: &mut Call<'_>) -> Result<Outcome, CommandError> {
    let (run_id, mut run) = queued_run(call)?;
    run.set("statusId", Value::string(CANCELED));
    run.set("endedDate", crate::support::stamp(call.now));
    run.set("statusReason", Value::string("cancelled in the queue"));
    run.update(call.facade).map_err(|err| failed(&err))?;
    Ok(Outcome {
        result: json!({"threadId": call.thread_id(), "runId": run_id, "status": CANCELED}),
        changes: vec![run_changed(call, &run_id, CANCELED)],
        effects: Vec::new(),
    })
}

/// Start a queued run now: first in the queue and released; it starts when the thread is free.
fn queued_start(call: &mut Call<'_>) -> Result<Outcome, CommandError> {
    let (run_id, mut run) = queued_run(call)?;
    let key = queue_key(call, true)?;
    run.set("queueOrderKey", Value::string(key));
    run.set("queueHeld", Value::string("N"));
    run.update(call.facade).map_err(|err| failed(&err))?;
    Ok(Outcome {
        result: json!({"threadId": call.thread_id(), "runId": run_id, "status": QUEUED}),
        changes: Vec::new(),
        effects: vec![effect(call, effects::QUEUE_NEXT, json!({"threadId": call.thread_id()}))],
    })
}

/// Move a queued run before `beforeRunId`, or last without it.
fn queued_reorder(call: &mut Call<'_>) -> Result<Outcome, CommandError> {
    let (run_id, mut run) = queued_run(call)?;
    let queued: Vec<(String, String)> = runs(call, &[QUEUED])?
        .iter()
        .filter_map(|row| Some((text_of(row, "agentRunId")?, text_of(row, "queueOrderKey")?)))
        .filter(|(id, _)| *id != run_id)
        .collect();
    let key = match call.text("beforeRunId") {
        Some(before) => {
            let at = queued
                .iter()
                .position(|(id, _)| *id == before)
                .ok_or_else(|| CommandError::not_found(format!("run {before} is not queued")))?;
            let low = at.checked_sub(1).map(|i| queued[i].1.as_str());
            order_key::key_between(low, Some(queued[at].1.as_str()))
        }
        None => order_key::key_between(queued.last().map(|(_, key)| key.as_str()), None),
    }
    .map_err(|err| CommandError::invalid(err.to_string()))?;
    run.set("queueOrderKey", Value::string(&key));
    run.update(call.facade).map_err(|err| failed(&err))?;
    Ok(Outcome {
        result: json!({"threadId": call.thread_id(), "runId": run_id, "queueOrderKey": key}),
        changes: Vec::new(),
        effects: Vec::new(),
    })
}

fn detach(call: &mut Call<'_>) -> Result<Outcome, CommandError> {
    if !runs(call, ACTIVE)?.is_empty() {
        return Err(CommandError::conflict("a run is active; interrupt it first"));
    }
    Ok(Outcome {
        result: json!({"threadId": call.thread_id()}),
        changes: Vec::new(),
        effects: vec![effect(call, effects::DETACH, json!({"threadId": call.thread_id()}))],
    })
}

/// `checkpoint.rollback` (plans 11-PoC section 4.2): the thread's last `turnCount` ended runs (default 1) become
/// AgrRolledBack, and an effect reverts the harness thread and writes the work root back to the checkpoint before
/// the oldest of them. Only completed and interrupted runs roll back; no run may be active.
fn rollback(call: &mut Call<'_>) -> Result<Outcome, CommandError> {
    let count = match call.command.get("turnCount") {
        None => 1,
        Some(value) => value
            .as_u64()
            .filter(|count| *count > 0)
            .ok_or_else(|| CommandError::invalid("turnCount must be a whole number above 0"))?,
    };
    if !runs(call, ACTIVE)?.is_empty() {
        return Err(CommandError::conflict("a run is active; interrupt it first"));
    }
    let mut ended = runs(call, &[COMPLETED, INTERRUPTED])?;
    ended.sort_by_key(|run| crate::support::int_of(run, "runOrdinal").unwrap_or_default());
    let count = usize::try_from(count).unwrap_or(usize::MAX);
    if count > ended.len() {
        return Err(CommandError::invalid(format!(
            "the thread has {} turns to roll back, not {count}",
            ended.len()
        )));
    }
    let rolled = ended.split_off(ended.len() - count);
    let mut changes = Vec::new();
    let mut run_ids = Vec::new();
    let mut native_turns = 0usize;
    for mut run in rolled {
        let run_id = text_of(&run, "agentRunId").unwrap_or_default();
        // a turn the harness had: one per attempt with a turn ref (a run interrupted in the queue had none)
        let attempts = call
            .facade
            .find(ATTEMPT)
            .and_then(|find| {
                find.eq("runId", Value::string(&run_id))
                    .condition(Condition::is_not_null("harnessTurnRef"))
                    .disable_authz()
                    .count()
            })
            .map_err(|err| failed(&err))?;
        native_turns += usize::try_from(attempts).unwrap_or(0);
        run.set("statusId", Value::string(ROLLED_BACK));
        run.set("statusReason", Value::string("rolled back"));
        run.update(call.facade).map_err(|err| failed(&err))?;
        changes.push(run_changed(call, &run_id, ROLLED_BACK));
        run_ids.push(json!(run_id));
    }
    let first = run_ids
        .first()
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .unwrap_or_default();
    let oldest = call
        .facade
        .find(RUN)
        .and_then(|find| find.eq("agentRunId", Value::string(&first)).disable_authz().one())
        .map_err(|err| failed(&err))?
        .and_then(|run| crate::support::int_of(&run, "runOrdinal"))
        .unwrap_or(1);
    let payload = json!({
        "threadId": call.thread_id(),
        "runIds": run_ids,
        "nativeTurns": native_turns,
        "checkpointOrdinal": oldest - 1,
    });
    Ok(Outcome {
        result: json!({"threadId": call.thread_id(), "runIds": payload["runIds"], "status": ROLLED_BACK}),
        changes,
        effects: vec![effect(call, effects::ROLLBACK, payload)],
    })
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
