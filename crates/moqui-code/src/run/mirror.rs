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

//! The mirror (plans/agent-code/03-Providers.md section 2.1): each [`HarnessEvent`] of a run becomes its entity rows
//! and one `AgentRunEvent`, in one transaction that locks the run.
//!
//! Rules:
//!
//! - A text delta is live only: [`apply`] returns it and writes nothing. The done event is stored.
//! - Rows are keyed by the harness's item and request refs (`harnessItemRef`, `harnessRequestRef`). A replay after a
//!   crash writes no second row.
//! - A run that ended keeps its state: a late event writes its rows but does not move the run.
//! - Usage adds to the run's token totals. A run over its `maxTokens` asks the caller to interrupt the turn.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{
    end_status, is_terminal, APPROVAL, ATTEMPT, HARNESS_THREAD, INPUT_REQUIRED, MESSAGE, PART, RUN, RUN_EVENT, SESSION,
    SUBMITTED, TOOL_CALL, WORKING,
};
use crate::change::{self, ChangeSpec};
use crate::driver::HarnessEvent;
use crate::shell::CONVERSATION;
use crate::support::{in_tx, int_of, json_text, now_millis, stamp, text_of};

/// The longest tool result kept in `resultSummary`; the rest is cut.
pub const RESULT_MAX: usize = 64 * 1024;

/// The stored events that change what the thread view shows; each adds a `thread.activity` change.
const VIEW_EVENTS: &[&str] = &[
    "part.done",
    "reasoning.done",
    "tool.call",
    "tool.result",
    "approval.requested",
];

/// The run that a session's events belong to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RunTarget {
    pub run_id: String,
    pub conversation_id: String,
    pub user_id: String,
    pub harness_session_id: String,
    pub harness_thread_id: String,
    pub attempt_seq: i64,
    /// The supervisor captures this pair at claim time. Runner batches use their own checked generation.
    pub lease: Option<(String, i64)>,
}

/// What [`apply`] did.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Applied {
    /// A live event to publish and not store (a text delta).
    pub live: Option<serde_json::Value>,
    /// The run passed a cap: the caller interrupts the turn.
    pub interrupt: bool,
    /// The run state the event wrote, when it ended the run.
    pub ended: Option<&'static str>,
    /// The `eventSeq` of the stored `AgentRunEvent`.
    pub event_seq: Option<i64>,
}

/// Write `event` for `target`.
///
/// # Errors
///
/// When the run is missing or a write fails.
pub fn apply(facade: &EntityFacade, target: &RunTarget, event: &HarnessEvent) -> Result<Applied, Error> {
    if let HarnessEvent::MessageDelta { item_ref, text } = event {
        if let Some((owner, generation)) = &target.lease {
            if !super::lease::held(
                facade,
                &target.run_id,
                owner,
                *generation,
                moqui_core::cluster::db_now(facade),
            )? {
                return Err(Error::new("STALE_LEASE"));
            }
        }
        return Ok(Applied {
            live: Some(json!({
                "type": "text.delta",
                "runId": target.run_id,
                "threadId": target.conversation_id,
                "itemRef": item_ref,
                "delta": text,
            })),
            ..Applied::default()
        });
    }
    let _append = super::chain::append_lock(&target.run_id);
    in_tx(facade, RUN, || apply_in_tx(facade, target, event))
}

pub(super) fn apply_in_tx(facade: &EntityFacade, target: &RunTarget, event: &HarnessEvent) -> Result<Applied, Error> {
    let now = now_millis();
    // the lock order of the commands: the thread, then the run
    facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(&target.conversation_id))
        .for_update(true)
        .disable_authz()
        .one()?;
    let mut run = facade
        .find(RUN)?
        .eq("agentRunId", Value::string(&target.run_id))
        .for_update(true)
        .disable_authz()
        .one()?
        .ok_or_else(|| Error::new(format!("there is no agent run {}", target.run_id)))?;
    if let Some((owner, generation)) = &target.lease {
        if !super::lease::owns(&run, owner, *generation, moqui_core::cluster::db_now(facade)) {
            return Err(Error::new("STALE_LEASE"));
        }
    }
    let status = text_of(&run, "statusId").unwrap_or_default();
    let ended = is_terminal(&status);
    let mut applied = Applied::default();
    let mut new_status: Option<&'static str> = None;
    // the first word from the harness after the prompt: the run works
    let starts = status == SUBMITTED
        && !matches!(
            event,
            HarnessEvent::SessionState { .. } | HarnessEvent::Exited { .. } | HarnessEvent::Protocol { .. }
        );
    if starts {
        new_status = Some(WORKING);
        run.set("startedDate", stamp(now));
    }

    let (event_type, payload) = match event {
        HarnessEvent::MessageDelta { .. } => unreachable!("a delta is not stored"),
        HarnessEvent::SessionState { state, model } => {
            session_state(facade, target, state, model.as_deref(), now)?;
            ("session.state", json!({"state": state, "model": model}))
        }
        HarnessEvent::ThreadState { native_ref } => {
            thread_state(facade, target, native_ref)?;
            ("thread.state", json!({"nativeRef": native_ref}))
        }
        HarnessEvent::MessageDone { item_ref, text } => {
            let message_id = part_done(facade, target, item_ref, "AgpkText", text, now)?;
            (
                "part.done",
                json!({"itemRef": item_ref, "messageId": message_id, "kind": "text", "text": text}),
            )
        }
        HarnessEvent::ReasoningDone { item_ref, text } => {
            let message_id = part_done(facade, target, item_ref, "AgpkReasoning", text, now)?;
            (
                "reasoning.done",
                json!({"itemRef": item_ref, "messageId": message_id, "text": text}),
            )
        }
        HarnessEvent::ToolCall { item_ref, name, input } => {
            let id = tool_call(facade, target, item_ref, name, input, now)?;
            (
                "tool.call",
                json!({"itemRef": item_ref, "toolCallId": id, "name": name, "input": input}),
            )
        }
        HarnessEvent::ToolResult {
            item_ref,
            output,
            is_error,
        } => {
            let id = tool_result(facade, target, item_ref, output, *is_error, now)?;
            (
                "tool.result",
                json!({"itemRef": item_ref, "toolCallId": id, "isError": is_error, "output": output}),
            )
        }
        HarnessEvent::Approval {
            request_ref,
            tool,
            input,
        } => {
            let id = approval(facade, target, request_ref, tool, input, now)?;
            if !ended {
                new_status = Some(INPUT_REQUIRED);
                set_session_status(facade, target, "AghsWaiting", now)?;
            }
            (
                "approval.requested",
                json!({"requestRef": request_ref, "approvalId": id, "tool": tool, "input": input}),
            )
        }
        HarnessEvent::Usage {
            input_tokens,
            output_tokens,
            cost_usd,
        } => {
            let input = i64::try_from(*input_tokens).unwrap_or(i64::MAX);
            let output = i64::try_from(*output_tokens).unwrap_or(i64::MAX);
            let total_in = int_of(&run, "inputTokens").unwrap_or(0).saturating_add(input);
            let total_out = int_of(&run, "outputTokens").unwrap_or(0).saturating_add(output);
            run.set("inputTokens", Value::I64(total_in));
            run.set("outputTokens", Value::I64(total_out));
            if let Some(max) = int_of(&run, "maxTokens").filter(|max| *max > 0) {
                applied.interrupt = !ended && total_in.saturating_add(total_out) > max;
            }
            (
                "usage",
                json!({"inputTokens": input, "outputTokens": output, "costUsd": cost_usd,
                       "totalInputTokens": total_in, "totalOutputTokens": total_out}),
            )
        }
        HarnessEvent::TurnDone { reason, detail } => {
            if ended {
                ("turn.late", json!({"reason": format!("{reason:?}"), "detail": detail}))
            } else {
                let cancel = text_of(&run, "cancelRequested").as_deref() == Some("Y");
                let end = end_status(*reason, cancel);
                new_status = Some(end);
                applied.ended = Some(end);
                run.set("endedDate", stamp(now));
                if let Some(detail) = detail {
                    run.set("statusReason", Value::string(detail));
                    if end != super::COMPLETED {
                        run.set("errorText", Value::string(detail));
                    }
                }
                finish(facade, target, end, detail.as_deref(), now)?;
                (
                    "run.done",
                    json!({"status": end, "reason": format!("{reason:?}"), "detail": detail}),
                )
            }
        }
        HarnessEvent::Protocol { message } => ("protocol", json!({"message": message})),
        HarnessEvent::Exited { code } => {
            let state = if code == &Some(0) { "AghsStopped" } else { "AghsError" };
            let mut session = session_row(facade, target)?;
            if let Some(session) = session.as_mut() {
                session.set("statusId", Value::string(state));
                session.set("endedDate", stamp(now));
                if let Some(code) = code.filter(|code| *code != 0) {
                    session.set(
                        "lastError",
                        Value::string(format!("the harness exited with code {code}")),
                    );
                }
                session.update(facade)?;
            }
            ("session.exited", json!({"code": code}))
        }
    };

    if let Some(next) = new_status.filter(|_| !ended) {
        run.set("statusId", Value::string(next));
        if next == WORKING && status == INPUT_REQUIRED {
            set_session_status(facade, target, "AghsRunning", now)?;
        }
    }
    let seq = int_of(&run, "lastEventSeq").unwrap_or(0) + 1;
    run.set("lastEventSeq", Value::I64(seq));
    run.update(facade)?;
    let mut row = facade.make_value(RUN_EVENT)?;
    super::chain::fill(facade, &mut row, &target.run_id, seq, event_type, &payload, now)?;
    row.create(facade)?;
    applied.event_seq = Some(seq);

    if let Some(next) = new_status.filter(|_| !ended) {
        change::append(
            facade,
            &ChangeSpec {
                change_type: "run.updated".into(),
                conversation_id: Some(target.conversation_id.clone()),
                project_id: None,
                user_id: Some(target.user_id.clone()),
                payload: json!({"runId": target.run_id, "threadId": target.conversation_id, "status": next}),
            },
        )?;
    } else if VIEW_EVENTS.contains(&event_type) {
        // the thread view reads the thread again on this change
        change::append(
            facade,
            &ChangeSpec {
                change_type: "thread.activity".into(),
                conversation_id: Some(target.conversation_id.clone()),
                project_id: None,
                user_id: Some(target.user_id.clone()),
                payload: json!({"runId": target.run_id, "threadId": target.conversation_id,
                                "eventType": event_type, "eventSeq": seq}),
            },
        )?;
    }
    Ok(applied)
}

fn session_row(facade: &EntityFacade, target: &RunTarget) -> Result<Option<EntityValue>, Error> {
    if target.harness_session_id.is_empty() {
        return Ok(None);
    }
    facade
        .find(SESSION)?
        .eq("harnessSessionId", Value::string(&target.harness_session_id))
        .disable_authz()
        .one()
}

fn set_session_status(facade: &EntityFacade, target: &RunTarget, status: &str, now: i64) -> Result<(), Error> {
    if let Some(mut session) = session_row(facade, target)? {
        session.set("statusId", Value::string(status));
        session.set("lastSeenDate", stamp(now));
        session.update(facade)?;
    }
    Ok(())
}

/// The session state a driver names, as `AgentHarnessSession.statusId`.
#[must_use]
pub fn session_status(state: &str) -> &'static str {
    match state {
        "starting" => "AghsStarting",
        "running" => "AghsRunning",
        "waiting" => "AghsWaiting",
        "stopped" => "AghsStopped",
        "error" => "AghsError",
        _ => "AghsReady",
    }
}

fn session_state(
    facade: &EntityFacade,
    target: &RunTarget,
    state: &str,
    model: Option<&str>,
    now: i64,
) -> Result<(), Error> {
    if let Some(mut session) = session_row(facade, target)? {
        session.set("statusId", Value::string(session_status(state)));
        session.set("lastSeenDate", stamp(now));
        if let Some(model) = model {
            session.set("modelText", Value::string(model));
        }
        session.update(facade)?;
    }
    Ok(())
}

fn thread_state(facade: &EntityFacade, target: &RunTarget, native_ref: &str) -> Result<(), Error> {
    if target.harness_thread_id.is_empty() {
        return Ok(());
    }
    let row = facade
        .find(HARNESS_THREAD)?
        .eq("harnessThreadId", Value::string(&target.harness_thread_id))
        .disable_authz()
        .one()?;
    if let Some(mut row) = row {
        if text_of(&row, "nativeRef").as_deref() != Some(native_ref) {
            row.set("nativeRef", Value::string(native_ref));
        }
        row.set("statusId", Value::string("AghtActive"));
        row.update(facade)?;
    }
    Ok(())
}

/// The message part with `item_ref` of this run, when it was written.
fn part_of(facade: &EntityFacade, target: &RunTarget, item_ref: &str) -> Result<Option<EntityValue>, Error> {
    let parts = facade
        .find(PART)?
        .eq("harnessItemRef", Value::string(item_ref))
        .disable_authz()
        .list()?;
    for part in parts.iter() {
        let message_id = text_of(part, "agentMessageId").unwrap_or_default();
        let message = facade
            .find(MESSAGE)?
            .eq("agentMessageId", Value::string(&message_id))
            .disable_authz()
            .one()?;
        if message.is_some_and(|message| text_of(&message, "agentRunId").as_deref() == Some(target.run_id.as_str())) {
            return Ok(Some(part.clone()));
        }
    }
    Ok(None)
}

fn next_message_seq(facade: &EntityFacade, conversation_id: &str) -> Result<i64, Error> {
    let last = facade
        .find(MESSAGE)?
        .eq("conversationId", Value::string(conversation_id))
        .order_by("messageSeq", true)
        .limit(1)
        .disable_authz()
        .list()?;
    let top = last
        .iter()
        .next()
        .and_then(|row| int_of(row, "messageSeq"))
        .unwrap_or(0);
    Ok(top + 1)
}

/// A new message of `role` in the run's thread; its id.
pub(crate) fn new_message(
    facade: &EntityFacade,
    conversation_id: &str,
    run_id: Option<&str>,
    role: &str,
    user_id: Option<&str>,
    now: i64,
) -> Result<String, Error> {
    let mut seq = next_message_seq(facade, conversation_id)?;
    let thread = facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .one()?;
    if let Some(mut thread) = thread {
        seq = seq.max(int_of(&thread, "lastMessageSeq").unwrap_or(0) + 1);
        thread.set("lastMessageSeq", Value::I64(seq));
        thread.set("lastMessageDate", stamp(now));
        thread.update(facade)?;
    }
    let mut message = facade.make_value(MESSAGE)?;
    message.set_sequenced_id_primary(facade)?;
    message.set("conversationId", Value::string(conversation_id));
    message.set("messageSeq", Value::I64(seq));
    if let Some(run_id) = run_id {
        message.set("agentRunId", Value::string(run_id));
    }
    message.set("role", Value::string(role));
    if let Some(user_id) = user_id {
        message.set("userId", Value::string(user_id));
    }
    message.set("createdDate", stamp(now));
    message.create(facade)?;
    Ok(text_of(&message, "agentMessageId").unwrap_or_default())
}

/// A text part of message `message_id`.
pub(crate) fn new_part(
    facade: &EntityFacade,
    message_id: &str,
    seq: i64,
    kind: &str,
    text: &str,
    item_ref: Option<&str>,
) -> Result<(), Error> {
    let mut part = facade.make_value(PART)?;
    part.set("agentMessageId", Value::string(message_id));
    part.set("partSeq", Value::I64(seq));
    part.set("partKindEnumId", Value::string(kind));
    part.set("textValue", Value::string(text));
    if let Some(item_ref) = item_ref {
        part.set("harnessItemRef", Value::string(item_ref));
    }
    part.create(facade)
}

/// One assistant message per done item; a replay of the item writes nothing. Returns the message id.
fn part_done(
    facade: &EntityFacade,
    target: &RunTarget,
    item_ref: &str,
    kind: &str,
    text: &str,
    now: i64,
) -> Result<String, Error> {
    if let Some(part) = part_of(facade, target, item_ref)? {
        return Ok(text_of(&part, "agentMessageId").unwrap_or_default());
    }
    let message_id = new_message(
        facade,
        &target.conversation_id,
        Some(&target.run_id),
        "assistant",
        None,
        now,
    )?;
    new_part(facade, &message_id, 1, kind, text, Some(item_ref))?;
    Ok(message_id)
}

fn tool_row(facade: &EntityFacade, target: &RunTarget, item_ref: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(TOOL_CALL)?
        .eq("agentRunId", Value::string(&target.run_id))
        .eq("harnessItemRef", Value::string(item_ref))
        .disable_authz()
        .one()
}

fn tool_call(
    facade: &EntityFacade,
    target: &RunTarget,
    item_ref: &str,
    name: &str,
    input: &serde_json::Value,
    now: i64,
) -> Result<String, Error> {
    if let Some(row) = tool_row(facade, target, item_ref)? {
        return Ok(text_of(&row, "toolCallId").unwrap_or_default());
    }
    let mut row = facade.make_value(TOOL_CALL)?;
    row.set_sequenced_id_primary(facade)?;
    row.set("providerCallId", Value::string(item_ref));
    row.set("harnessItemRef", Value::string(item_ref));
    row.set("agentRunId", Value::string(&target.run_id));
    row.set("toolName", Value::string(name));
    row.set("argumentsJson", Value::string(json_text(input)));
    row.set("statusId", Value::string("AgtcRunning"));
    row.set("startedDate", stamp(now));
    row.set("userId", Value::string(&target.user_id));
    row.create(facade)?;
    Ok(text_of(&row, "toolCallId").unwrap_or_default())
}

/// `text` cut to at most `max` bytes on a character boundary.
#[must_use]
pub fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn tool_result(
    facade: &EntityFacade,
    target: &RunTarget,
    item_ref: &str,
    output: &serde_json::Value,
    is_error: bool,
    now: i64,
) -> Result<Option<String>, Error> {
    // a result whose call was not seen (Claude sends some results only) still gets its row
    let mut row = match tool_row(facade, target, item_ref)? {
        Some(row) => row,
        None => {
            tool_call(facade, target, item_ref, "unknown", &serde_json::Value::Null, now)?;
            tool_row(facade, target, item_ref)?.ok_or_else(|| Error::new("the tool call row is missing"))?
        }
    };
    let text = match output {
        serde_json::Value::String(text) => text.clone(),
        other => json_text(other),
    };
    row.set("resultSummary", Value::string(cut(&text, RESULT_MAX)));
    row.set(
        "statusId",
        Value::string(if is_error { "AgtcFailed" } else { "AgtcDone" }),
    );
    row.set("endedDate", stamp(now));
    row.update(facade)?;
    Ok(text_of(&row, "toolCallId"))
}

/// The approval with `request_ref` of this run.
pub(crate) fn approval_row(
    facade: &EntityFacade,
    run_id: &str,
    request_ref: &str,
) -> Result<Option<EntityValue>, Error> {
    facade
        .find(APPROVAL)?
        .eq("agentRunId", Value::string(run_id))
        .eq("harnessRequestRef", Value::string(request_ref))
        .disable_authz()
        .one()
}

fn approval(
    facade: &EntityFacade,
    target: &RunTarget,
    request_ref: &str,
    tool: &str,
    input: &serde_json::Value,
    now: i64,
) -> Result<String, Error> {
    if let Some(row) = approval_row(facade, &target.run_id, request_ref)? {
        return Ok(text_of(&row, "agentApprovalId").unwrap_or_default());
    }
    let mut row = facade.make_value(APPROVAL)?;
    row.set_sequenced_id_primary(facade)?;
    row.set("agentRunId", Value::string(&target.run_id));
    row.set("userId", Value::string(&target.user_id));
    row.set("targetKind", Value::string("harness-tool"));
    row.set("targetName", Value::string(tool));
    row.set("argumentsJson", Value::string(json_text(input)));
    row.set("statusId", Value::string("AgaPending"));
    row.set("requestedDate", stamp(now));
    row.set("harnessRequestRef", Value::string(request_ref));
    row.set(
        "decisionOptionsJson",
        Value::string(json_text(&json!(["allow", "allowForSession", "deny"]))),
    );
    // Codex asks with the item id of the call it holds
    if let Some(call) = tool_row(facade, target, request_ref)? {
        if let Some(id) = text_of(&call, "toolCallId") {
            row.set("toolCallId", Value::string(id));
        }
    }
    row.create(facade)?;
    Ok(text_of(&row, "agentApprovalId").unwrap_or_default())
}

/// The end of a turn: the attempt, the open approvals and running tool calls, the session and the thread.
fn finish(facade: &EntityFacade, target: &RunTarget, end: &str, detail: Option<&str>, now: i64) -> Result<(), Error> {
    let attempt = facade
        .find(ATTEMPT)?
        .eq("runId", Value::string(&target.run_id))
        .eq("attemptSeq", Value::I64(target.attempt_seq))
        .disable_authz()
        .one()?;
    if let Some(mut attempt) = attempt {
        attempt.set("statusId", Value::string(end));
        attempt.set("endedDate", stamp(now));
        if let Some(detail) = detail.filter(|_| end != super::COMPLETED) {
            attempt.set("errorText", Value::string(detail));
        }
        attempt.update(facade)?;
    }
    // an approval the turn did not get an answer to can no longer be answered
    let open = facade
        .find(APPROVAL)?
        .eq("agentRunId", Value::string(&target.run_id))
        .eq("statusId", Value::string("AgaPending"))
        .disable_authz()
        .list()?;
    for row in open.iter() {
        let mut row = row.clone();
        row.set("statusId", Value::string("AgaExpired"));
        row.update(facade)?;
    }
    let running = facade
        .find(TOOL_CALL)?
        .eq("agentRunId", Value::string(&target.run_id))
        .eq("statusId", Value::string("AgtcRunning"))
        .disable_authz()
        .list()?;
    for row in running.iter() {
        let mut row = row.clone();
        row.set("statusId", Value::string("AgtcUnknownOutcome"));
        row.set("endedDate", stamp(now));
        row.update(facade)?;
    }
    set_session_status(facade, target, "AghsReady", now)?;
    if !target.harness_thread_id.is_empty() {
        let row = facade
            .find(HARNESS_THREAD)?
            .eq("harnessThreadId", Value::string(&target.harness_thread_id))
            .disable_authz()
            .one()?;
        if let Some(mut row) = row {
            row.set("statusId", Value::string("AghtIdle"));
            row.update(facade)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "mirror_tests.rs"]
mod tests;
