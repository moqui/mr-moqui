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

use super::supervisor::{self, Started};
use crate::driver::Decision;
use crate::effect::{Effect, EffectHandler};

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
    supervisor::global().steer(facade, field(effect, "runId")?, field(effect, "inputId")?)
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
