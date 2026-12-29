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

//! The thread projection that the thread view shows (plans/agent-code/09-Wire-API.md section 4, `subscribeThread`):
//! the runs, the messages with their parts, the tool calls and the approvals of one thread.
//!
//! | Rule | Why |
//! |---|---|
//! | Only the thread's owner reads it | The same check as a command on the thread |
//! | The snapshot carries the change number read before the rows | A change after it makes the stream send a new snapshot |
//! | A rolled-back run keeps its row; its messages carry `rolledBack` | The view hides them, as T3 drops a reverted turn |
//! | A tool result is cut at [`RESULT_PREVIEW`] characters | The full result stays in the row and the spill file |

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::run::{APPROVAL, MESSAGE, PART, RUN, TOOL_CALL};
use crate::shell::{self, CONVERSATION};
use crate::support::{int_of, iso, json_of, millis_of, text_of};

/// The longest tool result a snapshot carries.
pub const RESULT_PREVIEW: usize = 4000;

const CHECKPOINT: &str = "moqui.agent.code.AgentCheckpoint";

/// The T3 name of a run state.
#[must_use]
pub fn run_status(status: &str) -> &'static str {
    match status {
        "AgrCompleted" => "completed",
        "AgrInterrupted" => "interrupted",
        "AgrFailed" | "AgrRejected" => "failed",
        "AgrCanceled" => "cancelled",
        "AgrRolledBack" => "rolled_back",
        "AgrQueued" => "queued",
        "AgrLimited" => "limited",
        "AgrPrepared" => "prepared",
        "AgrInputRequired" | "AgrAuthRequired" => "waiting",
        _ => "running",
    }
}

fn tool_status(status: &str) -> &'static str {
    match status {
        "AgtcDone" => "completed",
        "AgtcFailed" => "failed",
        "AgtcUnknownOutcome" => "interrupted",
        _ => "running",
    }
}

fn approval_status(status: &str) -> &'static str {
    match status {
        "AgaPending" => "pending",
        "AgaApproved" => "accepted",
        "AgaRejected" => "declined",
        _ => "closed",
    }
}

fn rows(facade: &EntityFacade, entity: &str, field: &str, value: &str, order: &str) -> Result<Vec<EntityValue>, Error> {
    Ok(facade
        .find(entity)?
        .eq(field, Value::string(value))
        .order_by(order, false)
        .disable_authz()
        .list()?
        .into_values())
}

fn date(row: &EntityValue, field: &str) -> Json {
    millis_of(row, field).map_or(Json::Null, |millis| json!(iso(millis)))
}

fn cut(text: String) -> String {
    match text.char_indices().nth(RESULT_PREVIEW) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

/// The thread `thread_id` as its owner `user_id` sees it; `None` when it is not the user's thread.
///
/// # Errors
///
/// When a find fails.
pub fn snapshot(facade: &EntityFacade, user_id: &str, thread_id: &str) -> Result<Option<Json>, Error> {
    // the number first: a change after it makes the stream read the rows again
    let sequence = crate::change::latest(facade)?;
    let Some(conversation) = facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(thread_id))
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    if text_of(&conversation, "userId").as_deref() != Some(user_id)
        || text_of(&conversation, "surfaceEnumId").as_deref() != Some(shell::SURFACE)
        || text_of(&conversation, "statusId").as_deref() == Some("AgcDeleted")
    {
        return Ok(None);
    }
    let summary = shell::thread_for(facade, thread_id, user_id)?.unwrap_or(Json::Null);

    let mut runs = Vec::new();
    let mut tools = Vec::new();
    let mut approvals = Vec::new();
    let mut rolled_back = Vec::new();
    for run in rows(facade, RUN, "conversationId", thread_id, "runOrdinal")? {
        let run_id = text_of(&run, "agentRunId").unwrap_or_default();
        let status = text_of(&run, "statusId").unwrap_or_default();
        if status == "AgrRolledBack" {
            rolled_back.push(run_id.clone());
        }
        let checkpoint = match text_of(&run, "checkpointId") {
            Some(id) => facade
                .find(CHECKPOINT)?
                .eq("checkpointId", Value::string(&id))
                .disable_authz()
                .one()?
                .map(|row| {
                    json!({
                        "checkpointId": id,
                        "status": text_of(&row, "statusId"),
                        "files": int_of(&row, "filesTotal"),
                        "additions": int_of(&row, "additions"),
                        "deletions": int_of(&row, "deletions"),
                    })
                }),
            None => None,
        };
        runs.push(json!({
            "runId": run_id,
            "ordinal": int_of(&run, "runOrdinal"),
            "status": run_status(&status),
            "submitted":status=="AgrSubmitted",
            "parentRunId":text_of(&run,"parentRunId"),
            "errorCode":text_of(&run,"errorCode"),
            "harnessThreadId":text_of(&run,"harnessThreadId"),
            "statusReason": text_of(&run, "statusReason"),
            "dispatchMode": text_of(&run, "dispatchModeEnumId"),
            "createdAt": date(&run, "submittedDate"),
            "startedAt": date(&run, "startedDate"),
            "endedAt": date(&run, "endedDate"),
            "checkpoint": checkpoint,
        }));
        for tool in rows(facade, TOOL_CALL, "agentRunId", &run_id, "toolCallId")? {
            tools.push(json!({
                "toolCallId": text_of(&tool, "toolCallId"),
                "runId": run_id,
                "name": text_of(&tool, "toolName"),
                "status": tool_status(&text_of(&tool, "statusId").unwrap_or_default()),
                "input": json_of(&tool, "argumentsJson"),
                "result": text_of(&tool, "resultSummary").map(cut),
                "startedAt": date(&tool, "startedDate"),
            }));
        }
        for approval in rows(facade, APPROVAL, "agentRunId", &run_id, "agentApprovalId")? {
            approvals.push(json!({
                "approvalId": text_of(&approval, "agentApprovalId"),
                "runId": run_id,
                "toolCallId": text_of(&approval, "toolCallId"),
                "status": approval_status(&text_of(&approval, "statusId").unwrap_or_default()),
                "notResumable":text_of(&approval,"notResumable").as_deref()==Some("Y"),
                "hasRequest":text_of(&approval,"harnessRequestRef").is_some(),
                "resolvedAt":date(&approval,"decisionDate"),
                "target": text_of(&approval, "targetName"),
                "input": json_of(&approval, "argumentsJson"),
                "createdAt": date(&approval, "requestedDate"),
            }));
        }
    }

    let mut messages = Vec::new();
    for message in rows(facade, MESSAGE, "conversationId", thread_id, "messageSeq")? {
        let message_id = text_of(&message, "agentMessageId").unwrap_or_default();
        let run_id = text_of(&message, "agentRunId");
        let parts: Vec<Json> = rows(facade, PART, "agentMessageId", &message_id, "partSeq")?
            .iter()
            .map(|part| {
                json!({
                    "kind": match text_of(part, "partKindEnumId").as_deref() {
                        Some("AgpkText") => "text",
                        Some("AgpkReasoning") => "reasoning",
                        Some("AgpkToolCall") => "tool",
                        _ => "other",
                    },
                    "text": crate::support::body_of(part, "textValue"),
                    "toolCallId": text_of(part, "toolCallId"),
                })
            })
            .collect();
        messages.push(json!({
            "messageId": message_id,
            "clientMessageId":text_of(&message,"clientMessageId"),
            "runId": run_id,
            "role": text_of(&message, "role"),
            "rolledBack": run_id.as_ref().is_some_and(|id| rolled_back.contains(id)),
            "createdAt": date(&message, "createdDate"),
            "parts": parts,
        }));
    }

    Ok(Some(json!({
        "sequence": sequence,
        "thread": summary,
        "runs": runs,
        "messages": messages,
        "tools": tools,
        "approvals": approvals,
    })))
}

#[cfg(test)]
#[path = "thread_tests.rs"]
mod tests;
