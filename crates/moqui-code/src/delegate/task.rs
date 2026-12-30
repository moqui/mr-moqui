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

//! Delegated task outcomes and handoffs (plan 33 §5, AM-06, AM-07).
//!
//! The task row takes one terminal cause: the first of completed, failed, cancelled or lost wins under its lock, and
//! a later race returns the recorded cause. The handoff is a typed projection committed with that cause: failure
//! class, checkpoint, confirmed cursor, whether later edits are unknown, changed path names and released claims. No
//! provider error, raw tool output or live diff. Only this terminal service sends a handoff to the parent, keyed by
//! the task, through a live channel and the normal intake.

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{
    grant_row, lock_channel, member, refuse, set_of, sha256_hex, state, wake, write_delivery, write_message,
    NewMessage, Refusal, CHANNEL, MESSAGE, TASK,
};
use crate::support::{in_tx, int_of, json_of, millis_of, stamp, text_of};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    Completed,
    Failed,
    Cancelled,
    /// Confirmed loss: the run is gone and its result cannot be read.
    Lost,
}

impl Cause {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Lost => "lost",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Completed, Self::Failed, Self::Cancelled, Self::Lost]
            .into_iter()
            .find(|c| c.name() == name)
    }
}

/// The failure classes a handoff can name. Anything else records as `error`.
pub const FAILURE_CLASSES: [&str; 5] = ["usage_limit", "progress_stop", "error", "cancelled", "lost"];

/// The handoff of an ended task. Paths are `rootId:path`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Handoff {
    pub failure_class: Option<String>,
    /// The last confirmed checkpoint or verified diff.
    pub checkpoint_id: Option<String>,
    /// When capture failed: the last confirmed cursor.
    pub confirmed_cursor: Option<String>,
    /// Capture failed: edits after the confirmed cursor are unknown.
    pub edits_unknown: bool,
    pub changed_paths: Vec<String>,
    pub released_claims: Vec<String>,
}

impl Handoff {
    /// The typed projection, with only the paths `authorized` passes.
    #[must_use]
    pub fn projection(&self, authorized: impl Fn(&str) -> bool) -> serde_json::Value {
        let class = self
            .failure_class
            .as_deref()
            .map(|c| if FAILURE_CLASSES.contains(&c) { c } else { "error" });
        let mut paths: Vec<&String> = self.changed_paths.iter().filter(|p| authorized(p)).collect();
        paths.sort();
        paths.dedup();
        json!({
            "failureClass": class,
            "checkpointId": self.checkpoint_id,
            "confirmedCursor": self.confirmed_cursor,
            "editsUnknown": self.edits_unknown,
            "changedPaths": paths,
            "releasedClaims": self.released_claims,
        })
    }
}

/// Record the end of a task. Returns the recorded cause: this one, or the one that won before. `None` when there is
/// no such code task.
///
/// # Errors
///
/// A database error.
pub fn finish(
    facade: &EntityFacade,
    task_id: &str,
    cause: Cause,
    handoff: &Handoff,
    now: i64,
) -> Result<Option<Cause>, Error> {
    in_tx(facade, TASK, || {
        let Some(mut row) = facade
            .find(TASK)?
            .eq("mode", Value::string("code"))
            .eq("taskId", Value::string(task_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(None);
        };
        if let Some(recorded) = text_of(&row, "terminalCause") {
            return Ok(Cause::parse(&recorded));
        }
        let status = match cause {
            Cause::Completed => "AgdtCompleted",
            Cause::Cancelled => "AgdtCanceled",
            Cause::Failed | Cause::Lost => "AgdtFailed",
        };
        row.set("terminalCause", Value::string(cause.name()));
        row.set("statusId", Value::string(status));
        row.set("handoffJson", Value::string(handoff.projection(|_| true).to_string()));
        row.set("endedDate", stamp(now));
        row.update(facade)?;
        Ok(Some(cause))
    })
}

/// The checkpoint a new authorized run resumes from.
///
/// # Errors
///
/// A database error.
pub fn resume_point(facade: &EntityFacade, task_id: &str) -> Result<Option<String>, Error> {
    Ok(facade
        .find(TASK)?
        .eq("mode", Value::string("code"))
        .eq("taskId", Value::string(task_id))
        .disable_authz()
        .one()?
        .and_then(|row| {
            json_of(&row, "handoffJson")["checkpointId"]
                .as_str()
                .map(str::to_string)
        }))
}

/// The user notice of a task: typed state only. It gives no model input by itself.
///
/// # Errors
///
/// A database error.
pub fn notice(facade: &EntityFacade, task_id: &str) -> Result<Option<serde_json::Value>, Error> {
    Ok(facade
        .find(TASK)?
        .eq("mode", Value::string("code"))
        .eq("taskId", Value::string(task_id))
        .disable_authz()
        .one()?
        .map(|row| {
            let handoff = json_of(&row, "handoffJson");
            json!({
                "taskId": task_id,
                "cause": text_of(&row, "terminalCause"),
                "failureClass": handoff["failureClass"],
                "checkpointId": handoff["checkpointId"],
                "endedAt": millis_of(&row, "endedDate"),
            })
        }))
}

/// Send an ended child's handoff to its parent on a live channel. The task ID is the receipt key, so a repeat returns
/// the first message. Paths the parent has no mounted root for drop out.
///
/// # Errors
///
/// A database error.
pub fn notify_parent(
    facade: &EntityFacade,
    task_id: &str,
    channel_id: &str,
    child: &str,
    parent: &str,
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    in_tx(facade, CHANNEL, || {
        let Some(task) = facade
            .find(TASK)?
            .eq("mode", Value::string("code"))
            .eq("taskId", Value::string(task_id))
            .disable_authz()
            .one()?
        else {
            return Ok(Err(Refusal::NotTerminal));
        };
        if text_of(&task, "terminalCause").is_none() {
            return Ok(Err(Refusal::NotTerminal));
        }
        let Some(channel) = lock_channel(facade, channel_id)? else {
            return Ok(Err(Refusal::NoGrant));
        };
        match text_of(&channel, "channelState").as_deref() {
            Some("closed") => return Ok(Err(Refusal::Closed)),
            Some("paused") => return Ok(Err(Refusal::Paused)),
            _ => {}
        }
        let version = int_of(&channel, "grantVersion").unwrap_or(0);
        let grant = refuse!(grant_row(facade, channel_id, version)?
            .filter(|g| state(g) == "active")
            .ok_or(Refusal::NoGrant));
        if millis_of(&grant, "expireDate").unwrap_or(0) <= now {
            return Ok(Err(Refusal::Expired));
        }
        let key = format!("task:{task_id}");
        if let Some(prior) = facade
            .find(MESSAGE)?
            .eq("conversationId", Value::string(channel_id))
            .eq("channelToolCallId", Value::string(&key))
            .disable_authz()
            .one()?
        {
            return Ok(Ok(text_of(&prior, "agentMessageId").unwrap_or_default()));
        }
        let parent_row = refuse!(member(facade, channel_id, parent)?
            .filter(|m| state(m) == "active" && text_of(m, "role").as_deref() == Some("parent"))
            .ok_or(Refusal::NotParent));
        let child_row = refuse!(member(facade, channel_id, child)?
            .filter(|m| text_of(m, "role").as_deref() == Some("child"))
            .ok_or(Refusal::NotMember));
        let roots = set_of(&parent_row, "rootIds");
        let stored = json_of(&task, "handoffJson");
        let handoff = Handoff {
            failure_class: stored["failureClass"].as_str().map(str::to_string),
            checkpoint_id: stored["checkpointId"].as_str().map(str::to_string),
            confirmed_cursor: stored["confirmedCursor"].as_str().map(str::to_string),
            edits_unknown: stored["editsUnknown"].as_bool().unwrap_or(false),
            changed_paths: strings(&stored["changedPaths"]),
            released_claims: strings(&stored["releasedClaims"]),
        };
        let projection = handoff.projection(|p| p.split_once(':').is_some_and(|(root, _)| roots.contains(root)));
        let body =
            json!({"taskId": task_id, "cause": text_of(&task, "terminalCause"), "handoff": projection}).to_string();
        let (message_id, seq) = write_message(
            facade,
            &NewMessage {
                channel: &channel,
                from_run: child,
                from_gen: int_of(&child_row, "workloadGen").unwrap_or(1),
                to_run: Some(parent),
                intent: "handoff",
                reply_to: None,
                tool_call_id: &key,
                input_hash: &sha256_hex(&body),
                body: &body,
                refs: json!([]),
                now,
            },
        )?;
        write_delivery(facade, channel_id, (&message_id, seq), &parent_row, "handoff", now)?;
        wake(
            facade,
            &parent_row,
            json!({"channelId": channel_id, "messageId": message_id}),
        )?;
        Ok(Ok(message_id))
    })
}

fn strings(value: &serde_json::Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}
