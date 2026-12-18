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

//! The effects of the run commands: each one reaches the node's [`supervisor`](super::supervisor) after the command
//! committed. A failure is tried again by the outbox.

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::supervisor::{self, Started};
use super::{is_terminal, INPUT, MESSAGE, PART, RUN};
use crate::driver::Decision;
use crate::effect::{Effect, EffectHandler};
use crate::support::{now_millis, stamp, text_of};

pub const START: &str = "harness.run.start";
pub const STEER: &str = "harness.run.steer";
pub const INTERRUPT: &str = "harness.run.interrupt";
pub const RESPOND: &str = "harness.request.respond";
pub const QUEUE_NEXT: &str = "harness.queue.next";
pub const DETACH: &str = "harness.session.detach";
pub const ROLLBACK: &str = "harness.thread.rollback";

fn field<'a>(effect: &'a Effect, name: &str) -> Result<&'a str, Error> {
    effect
        .payload
        .get(name)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| Error::new(format!("effect {} has no {name}", effect.effect_type)))
}

/// The driver decision of a wire decision.
#[must_use]
pub fn decision(name: &str, feedback: Option<&str>) -> Option<Decision> {
    match name {
        "allow" | "accept" => Some(Decision::Allow),
        "allowForSession" | "acceptForSession" => Some(Decision::AllowForSession),
        "deny" | "decline" => Some(Decision::Deny(feedback.unwrap_or("the user denied this").to_string())),
        _ => None,
    }
}

fn start(facade: &EntityFacade, effect: &Effect) -> Result<(), Error> {
    match supervisor::global().start_run(facade, field(effect, "runId")?)? {
        Started::Failed(text) => tracing::info!(effect = %effect.effect_id, "the run failed before its turn: {text}"),
        Started::Sent { .. } | Started::Skipped | Started::Queued => {}
    }
    Ok(())
}

fn steer(facade: &EntityFacade, effect: &Effect) -> Result<(), Error> {
    let run_id = field(effect, "runId")?;
    let input_id = field(effect, "inputId")?;
    match supervisor::global().steer(facade, run_id, input_id) {
        Ok(()) => Ok(()),
        Err(err) => match late_steer(facade, effect, run_id, input_id)? {
            true => Ok(()),
            false => Err(err),
        },
    }
}

/// A steer that reaches the node after its turn ended becomes a follow-up message (T3's `EffectWorker`): it starts
/// a new run now, or after the thread's active run. The command id holds one follow-up per effect, so a retry adds no
/// second run. The steer's own message moves out of the ended run: the follow-up's message holds the text. Returns
/// false while the run is still active (its turn is on another node, or not up yet): the outbox tries again.
pub(crate) fn late_steer(facade: &EntityFacade, effect: &Effect, run_id: &str, input_id: &str) -> Result<bool, Error> {
    crate::support::in_tx(facade, RUN, || move_late_steer(facade, effect, run_id, input_id))
}

fn move_late_steer(facade: &EntityFacade, effect: &Effect, run_id: &str, input_id: &str) -> Result<bool, Error> {
    let one = |entity: &str, name: &str, id: &str| {
        facade
            .find(entity)
            .and_then(|find| find.eq(name, Value::string(id)).disable_authz().one())
    };
    let Some(run) = one(RUN, "agentRunId", run_id)? else {
        return Ok(false);
    };
    if !is_terminal(&text_of(&run, "statusId").unwrap_or_default()) {
        return Ok(false);
    }
    let Some(mut input) = facade
        .find(INPUT)?
        .eq("inputId", Value::string(input_id))
        .eq("agentRunId", Value::string(run_id))
        .for_update(true)
        .disable_authz()
        .one()?
    else {
        return Ok(false);
    };
    if text_of(&input, "consumedDate").is_some() {
        return Ok(true);
    }
    let (Some(user_id), Some(thread_id)) = (text_of(&input, "userId"), text_of(&run, "conversationId")) else {
        return Ok(false);
    };
    let mut command = json!({
        "type": "message.dispatch",
        "commandId": format!("steer-follow-up-{}", effect.effect_id),
        "threadId": thread_id,
        "text": crate::support::body_of(&input, "messageText").unwrap_or_default(),
        "dispatchMode": "start_immediately",
    });
    if let Some(client_id) = text_of(&input, "clientMessageId") {
        command["messageId"] = json!(client_id);
    }
    // Move the unique clientMessageId to the follow-up in the same transaction. A failed
    // admission restores the original message, all of its parts and the pending input.
    if let Some(message_id) = effect.payload.get("messageId").and_then(serde_json::Value::as_str) {
        let message = facade
            .find(MESSAGE)?
            .eq("agentMessageId", Value::string(message_id))
            .eq("agentRunId", Value::string(run_id))
            .eq("conversationId", Value::string(&thread_id))
            .eq("userId", Value::string(&user_id))
            .eq("role", Value::string("user"))
            .for_update(true)
            .disable_authz()
            .one()?
            .ok_or_else(|| Error::new("the steer does not belong to the indicated run"))?;
        let parts = facade
            .find(PART)?
            .eq("agentMessageId", Value::string(message_id))
            .disable_authz()
            .list()?;
        for part in parts.iter() {
            part.delete(facade)?;
        }
        message.delete(facade)?;
    }
    let receipt = crate::command::dispatch(facade, &user_id, &command, false)
        .map_err(|err| Error::new(format!("the late steer's follow-up failed: {err}")))?;
    input.set("consumedDate", stamp(now_millis()));
    input.update(facade)?;
    tracing::info!(
        effect = %effect.effect_id,
        "the steer came after run {run_id} ended: follow-up run {}",
        receipt.result.get("runId").and_then(serde_json::Value::as_str).unwrap_or("?")
    );
    Ok(true)
}

fn interrupt(facade: &EntityFacade, effect: &Effect) -> Result<(), Error> {
    supervisor::global().interrupt(facade, field(effect, "runId")?)
}

fn respond(facade: &EntityFacade, effect: &Effect) -> Result<(), Error> {
    let feedback = effect.payload.get("feedback").and_then(serde_json::Value::as_str);
    let decision = decision(field(effect, "decision")?, feedback)
        .ok_or_else(|| Error::new("the decision is not allow, allowForSession or deny"))?;
    let answered =
        supervisor::global().respond(facade, field(effect, "runId")?, field(effect, "requestRef")?, &decision)?;
    if !answered {
        // the live callback is gone (section 5): the approval says notResumable, a retry cannot help
        tracing::info!(effect = %effect.effect_id, "the approval's session is gone: not resumable");
    }
    Ok(())
}

fn queue_next(facade: &EntityFacade, effect: &Effect) -> Result<(), Error> {
    supervisor::global().start_next(facade, field(effect, "threadId")?);
    Ok(())
}

fn detach(_facade: &EntityFacade, effect: &Effect) -> Result<(), Error> {
    supervisor::global().stop_thread(field(effect, "threadId")?);
    Ok(())
}

fn rollback(facade: &EntityFacade, effect: &Effect) -> Result<(), Error> {
    let number = |name: &str| {
        effect
            .payload
            .get(name)
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0)
    };
    let run_ids: Vec<String> = effect
        .payload
        .get("runIds")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_string))
        .collect();
    supervisor::global().rollback(
        facade,
        field(effect, "threadId")?,
        usize::try_from(number("nativeTurns")).unwrap_or(0),
        number("checkpointOrdinal"),
        &run_ids,
    )
}

inventory::submit! { EffectHandler { effect_type: START, run: start } }
inventory::submit! { EffectHandler { effect_type: ROLLBACK, run: rollback } }
inventory::submit! { EffectHandler { effect_type: STEER, run: steer } }
inventory::submit! { EffectHandler { effect_type: INTERRUPT, run: interrupt } }
inventory::submit! { EffectHandler { effect_type: RESPOND, run: respond } }
inventory::submit! { EffectHandler { effect_type: QUEUE_NEXT, run: queue_next } }
inventory::submit! { EffectHandler { effect_type: DETACH, run: detach } }
