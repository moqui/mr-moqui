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

//! Offline replay (plan 08 §1, K6c).
//!
//! A client queues `agent-message` and `agent-command` while offline and sends them on reconnect. Each item goes
//! through the normal command boundary under its original request ID, so an ambiguous send returns the stored
//! receipt and starts nothing new. Access is checked again at replay: a user who lost `AgentCodeUse` or the thread
//! gets a refusal and no effect.

use moqui_core::entity::EntityFacade;
use serde_json::json;

use crate::command::{dispatch, CommandError, Receipt};

/// One queued item.
#[derive(Debug, Clone)]
pub enum Queued {
    /// `agent-message`: text for a thread, sent with the queue dispatch mode.
    Message {
        request_id: String,
        thread_id: String,
        text: String,
    },
    /// `agent-command`: a client command. Its `commandId` must be the request ID or absent.
    Command {
        request_id: String,
        command: serde_json::Value,
    },
}

/// Replay one item for `user`. `allowed` is the user's current `AgentCodeUse` answer, read by the caller from the
/// signed-in session at replay time ([`replay_current`]).
///
/// # Errors
///
/// A refused command, revoked access, or a storage failure.
pub fn replay(facade: &EntityFacade, user: &str, allowed: bool, item: &Queued) -> Result<Receipt, CommandError> {
    if !allowed {
        return Err(CommandError::forbidden(crate::USE_PERMISSION));
    }
    let command = match item {
        Queued::Message {
            request_id,
            thread_id,
            text,
        } => json!({
            "type": "message.dispatch",
            "commandId": request_id,
            "threadId": thread_id,
            "text": text,
            "dispatchMode": "queue",
        }),
        Queued::Command { request_id, command } => {
            let mut command = command.clone();
            let Some(fields) = command.as_object_mut() else {
                return Err(CommandError::invalid("agent-command is a JSON object"));
            };
            match fields.get("commandId").and_then(serde_json::Value::as_str) {
                Some(id) if id != request_id => {
                    return Err(CommandError::invalid("agent-command keeps its original request ID"));
                }
                _ => {
                    fields.insert("commandId".into(), json!(request_id));
                }
            }
            command
        }
    };
    // internal is false: a queued item never reaches a server-only command
    dispatch(facade, user, &command, false)
}

/// Replay for the signed-in user of the current execution context.
///
/// # Errors
///
/// No signed-in user, or as [`replay`].
pub fn replay_current(facade: &EntityFacade, item: &Queued) -> Result<Receipt, CommandError> {
    let user = crate::support::current_user().ok_or_else(|| CommandError::forbidden(crate::USE_PERMISSION))?;
    replay(
        facade,
        &user,
        crate::support::has_permission(crate::USE_PERMISSION),
        item,
    )
}
