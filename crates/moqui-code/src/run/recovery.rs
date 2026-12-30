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

//! `recover#HarnessSessions` (plans/agent-code/02-Orchestration.md section 5): after a node restart or a crash, the
//! rows of the sessions this node held say what is true again.
//!
//! | Row | Becomes |
//! |---|---|
//! | A session of this node that is not stopped or in error, with no live handle | AghsStopped, `lastError` "node restart" |
//! | Its harness thread, active | AghtIdle; `nativeRef` is kept, so the next turn resumes it |
//! | A pending approval of an active run | `notResumable` = Y: its live callback is gone |
//! | An active run with no harness turn ref (the prompt never arrived) | AgrSubmitted again and a start effect |
//! | An active run with a turn ref, `continueThreadsAfterServerUpdate` on and tries left | AgrSubmitted again and a start effect (a recovery attempt) |
//! | Any other active run | AgrInterrupted, reason `restart` |
//!
//! A session of another member is that member's to recover. A session with no member id (written before the node had
//! one) counts as this node's (DECISIONS-FOR-REVIEW.md row 20).

use std::sync::OnceLock;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{
    effects, supervisor, ACTIVE, APPROVAL, ATTEMPT, HARNESS_THREAD, INTERRUPTED, MAX_ATTEMPTS, QUEUED, RUN, SESSION,
    SUBMITTED,
};
use crate::change::{self, ChangeSpec};
use crate::effect::{self, EffectSpec};
use crate::support::{in_tx, millis_of, stamp, text_of};

static NODE: OnceLock<String> = OnceLock::new();

/// Name this node once its cluster id is known. Sessions it opens carry the id in `hostInstanceId`.
pub fn set_node(id: &str) {
    let _ = NODE.set(id.to_string());
}

/// This node's id, or empty before [`set_node`].
#[must_use]
pub fn node() -> &'static str {
    NODE.get().map_or("", String::as_str)
}

/// What a recovery pass changed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub sessions: usize,
    pub restarted: usize,
    pub interrupted: usize,
    pub not_resumable: usize,
    /// Threads whose queue waited with no active top-level run; each got a queue-next effect (plan NC-1).
    pub queues: usize,
}

/// The action for an active run that lost its session. `turn_ref` is whether its last attempt has a harness turn
/// ref, `attempts` how many attempts it has, `continue_after` the server setting.
#[must_use]
pub fn action(turn_ref: bool, attempts: i64, continue_after: bool) -> &'static str {
    if !turn_ref && attempts < MAX_ATTEMPTS {
        return SUBMITTED;
    }
    if turn_ref && continue_after && attempts < MAX_ATTEMPTS {
        return SUBMITTED;
    }
    INTERRUPTED
}

fn live(conversation_id: &str) -> bool {
    supervisor::installed()
        .is_some_and(|sup| sup.active_run(conversation_id).is_some() || sup.has_thread(conversation_id))
}

/// One recovery pass for `node_id`.
///
/// # Errors
///
/// A database error. Each run is its own transaction, so a failure leaves the runs before it recovered.
pub fn recover(facade: &EntityFacade, node_id: &str, continue_after: bool) -> Result<Report, Error> {
    let mut report = Report::default();
    let sessions = facade
        .find(SESSION)?
        .condition(Condition::not_in(
            "statusId",
            vec![Value::string("AghsStopped"), Value::string("AghsError")],
        ))
        .disable_authz()
        .list()?;
    let now = moqui_core::cluster::db_now(facade);
    for row in sessions.iter() {
        let host = text_of(row, "hostInstanceId").unwrap_or_default();
        if !host.is_empty() && host != node_id {
            continue;
        }
        let session_id = text_of(row, "harnessSessionId").unwrap_or_default();
        let thread = facade
            .find(HARNESS_THREAD)?
            .eq("harnessSessionId", Value::string(&session_id))
            .disable_authz()
            .list()?;
        let thread = thread.iter().next().cloned();
        let conversation_id = thread
            .as_ref()
            .and_then(|t| text_of(t, "conversationId"))
            .unwrap_or_default();
        if !conversation_id.is_empty() && live(&conversation_id) {
            continue;
        }
        in_tx(facade, SESSION, || {
            let mut session = row.clone();
            session.set("statusId", Value::string("AghsStopped"));
            session.set("endedDate", stamp(now));
            session.set("lastError", Value::string("node restart"));
            session.update(facade)?;
            if let Some(mut thread) = thread.clone() {
                if text_of(&thread, "statusId").as_deref() == Some("AghtActive") {
                    thread.set("statusId", Value::string("AghtIdle"));
                    thread.update(facade)?;
                }
            }
            Ok(())
        })?;
        report.sessions += 1;
    }

    let runs = facade
        .find(RUN)?
        .condition(Condition::is_in(
            "statusId",
            ACTIVE.iter().map(|s| Value::string(*s)).collect(),
        ))
        .condition(Condition::is_not_null("harnessThreadId"))
        .disable_authz()
        .list()?;
    for run in runs.iter() {
        let conversation_id = text_of(run, "conversationId").unwrap_or_default();
        if let Some(binding) = text_of(run, "durableJobRunId") {
            tracing::error!(run = ?text_of(run, "agentRunId"), job = %binding,
                "legacy durable binding requires reconciliation before resuming the harness");
            continue;
        }
        if live(&conversation_id) || other_member(facade, run, node_id)? || start_waits(facade, run)? {
            continue;
        }
        recover_run(facade, run, continue_after, now, &mut report)?;
    }
    for conversation_id in stalled_queues(facade)? {
        effect::enqueue(
            facade,
            &EffectSpec {
                effect_type: effects::QUEUE_NEXT.to_string(),
                conversation_id: Some(conversation_id.clone()),
                payload: json!({"threadId": conversation_id}),
            },
        )?;
        report.queues += 1;
    }
    Ok(report)
}

/// Sweep active harness runs whose lease expired at `now` (including runs owned by another crashed/partitioned
/// member), fence each stale holder by advancing `leaseGeneration`, and recover the run.
///
/// # Errors
///
/// A database error.
pub fn recover_expired(facade: &EntityFacade, node_id: &str, continue_after: bool, now: i64) -> Result<Report, Error> {
    let mut report = Report::default();
    // The run lock fences the takeover and its start effect in one transaction. A separate
    // claim could lapse before settlement, or renew a worker that already renewed on this node.
    let mut failed = None;
    for run in super::lease::expired_runs(facade, now)? {
        let run_id = text_of(&run, "agentRunId").unwrap_or_default();
        let conversation_id = text_of(&run, "conversationId").unwrap_or_default();
        if live(&conversation_id) {
            continue;
        }
        let result = start_waits(facade, &run).and_then(|pending| {
            if pending {
                return Ok(());
            }
            recover_run(facade, &run, continue_after, now, &mut report)
        });
        if let Err(error) = result {
            tracing::error!(node = node_id, run = %run_id, "could not recover expired harness run: {error}");
            failed = Some(error);
        }
    }
    if let Some(error) = failed {
        return Err(error);
    }
    Ok(report)
}

/// The threads whose queue waits with nothing to start it: a queued top-level run, no held queue, and no active
/// top-level run. A child run (`parentRunId`) neither holds a queue nor waits in one (plan NC-1).
///
/// # Errors
///
/// A database error.
pub fn stalled_queues(facade: &EntityFacade) -> Result<Vec<String>, Error> {
    let mut statuses: Vec<Value> = ACTIVE.iter().map(|s| Value::string(*s)).collect();
    statuses.push(Value::string(QUEUED));
    let rows = facade
        .find(RUN)?
        .condition(Condition::is_in("statusId", statuses))
        .condition(Condition::is_null("parentRunId"))
        .order_by("conversationId", false)
        .disable_authz()
        .list()?;
    let mut threads: std::collections::BTreeMap<String, (bool, bool, bool)> = std::collections::BTreeMap::new();
    for row in rows.iter() {
        let entry = threads
            .entry(text_of(row, "conversationId").unwrap_or_default())
            .or_default();
        if text_of(row, "statusId").as_deref() == Some(QUEUED) {
            entry.0 = true;
            entry.2 |= text_of(row, "queueHeld").as_deref() == Some("Y");
        } else {
            entry.1 = true;
        }
    }
    Ok(threads
        .into_iter()
        .filter(|(_, (queued, active, held))| *queued && !*active && !*held)
        .map(|(id, _)| id)
        .collect())
}

/// Whether a submitted run already waits on an open start effect: a pass before this one started it again.
fn start_waits(facade: &EntityFacade, run: &EntityValue) -> Result<bool, Error> {
    if text_of(run, "statusId").as_deref() != Some(SUBMITTED) {
        return Ok(false);
    }
    let run_id = text_of(run, "agentRunId").unwrap_or_default();
    let open = facade
        .find("moqui.agent.code.AgentCodeEffect")?
        .eq(
            "conversationId",
            Value::string(text_of(run, "conversationId").unwrap_or_default()),
        )
        .eq("effectType", Value::string(effects::START))
        .condition(Condition::is_in(
            "statusId",
            vec![Value::string("AgceQueued"), Value::string("AgceRunning")],
        ))
        .disable_authz()
        .list()?;
    let waits = open.iter().any(|row| {
        text_of(row, "payloadJson")
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|payload| {
                payload
                    .get("runId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            })
            .as_deref()
            == Some(run_id.as_str())
    });
    Ok(waits)
}

/// Whether the run's harness session belongs to another member.
fn other_member(facade: &EntityFacade, run: &EntityValue, node_id: &str) -> Result<bool, Error> {
    let thread_id = text_of(run, "harnessThreadId").unwrap_or_default();
    let thread = facade
        .find(HARNESS_THREAD)?
        .eq("harnessThreadId", Value::string(&thread_id))
        .disable_authz()
        .one()?;
    let Some(session_id) = thread.as_ref().and_then(|t| text_of(t, "harnessSessionId")) else {
        return Ok(false);
    };
    let session = facade
        .find(SESSION)?
        .eq("harnessSessionId", Value::string(&session_id))
        .disable_authz()
        .one()?;
    let host = session
        .as_ref()
        .and_then(|s| text_of(s, "hostInstanceId"))
        .unwrap_or_default();
    Ok(!host.is_empty() && host != node_id)
}

fn recover_run(
    facade: &EntityFacade,
    run: &EntityValue,
    continue_after: bool,
    now: i64,
    report: &mut Report,
) -> Result<(), Error> {
    let run_id = text_of(run, "agentRunId").unwrap_or_default();
    let conversation_id = text_of(run, "conversationId").unwrap_or_default();
    let attempts = facade
        .find(ATTEMPT)?
        .eq("runId", Value::string(&run_id))
        .order_by("attemptSeq", true)
        .disable_authz()
        .list()?;
    let count = i64::try_from(attempts.len()).unwrap_or(i64::MAX);
    let turn_ref = attempts
        .iter()
        .next()
        .and_then(|a| text_of(a, "harnessTurnRef"))
        .is_some();
    let next = action(turn_ref, count, continue_after);
    let settled = in_tx(facade, RUN, || {
        let Some(mut row) = facade
            .find(RUN)?
            .eq("agentRunId", Value::string(&run_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(None);
        };
        if text_of(&row, "durableJobRunId").is_some()
            || text_of(&row, "statusId") != text_of(run, "statusId")
            || crate::support::int_of(&row, "leaseGeneration") != crate::support::int_of(run, "leaseGeneration")
            || text_of(&row, "leaseOwner") != text_of(run, "leaseOwner")
            || millis_of(&row, "leaseExpireDate").is_some_and(|expiry| expiry > now)
        {
            return Ok(None);
        }
        let canceled = text_of(&row, "cancelRequested").as_deref() == Some("Y");
        let next = if canceled { INTERRUPTED } else { next };
        let open = facade
            .find(APPROVAL)?
            .eq("agentRunId", Value::string(&run_id))
            .eq("statusId", Value::string("AgaPending"))
            .disable_authz()
            .list()?;
        for approval in open.iter() {
            let mut approval = approval.clone();
            approval.set("notResumable", Value::string("Y"));
            approval.set("statusId", Value::string("AgaExpired"));
            approval.update(facade)?;
            report.not_resumable += 1;
        }
        if let Some(mut attempt) = attempts.iter().next().cloned() {
            if text_of(&attempt, "endedDate").is_none() {
                attempt.set("statusId", Value::string(INTERRUPTED));
                attempt.set("endedDate", stamp(now));
                attempt.set("errorText", Value::string("node restart"));
                attempt.update(facade)?;
            }
        }
        row.set("statusId", Value::string(next));
        row.set("leaseOwner", Value::Null);
        row.set("leaseExpireDate", Value::Null);
        let next_gen = crate::support::int_of(&row, "leaseGeneration").unwrap_or(0) + 1;
        row.set("leaseGeneration", Value::I64(next_gen));
        if next == INTERRUPTED {
            row.set("endedDate", stamp(now));
            row.set(
                "statusReason",
                Value::string(if canceled { "canceled" } else { "restart" }),
            );
            if count >= MAX_ATTEMPTS {
                row.set("errorCode", Value::string("restart_loop"));
            }
        }
        row.update(facade)?;
        change::append(
            facade,
            &ChangeSpec {
                change_type: "run.updated".into(),
                conversation_id: Some(conversation_id.clone()),
                project_id: None,
                user_id: text_of(run, "userId"),
                payload: json!({"runId": run_id, "threadId": conversation_id, "status": next}),
            },
        )?;
        if next == SUBMITTED {
            effect::enqueue(
                facade,
                &EffectSpec {
                    effect_type: effects::START.to_string(),
                    conversation_id: Some(conversation_id.clone()),
                    payload: json!({"runId": run_id}),
                },
            )?;
        }
        Ok(Some(next))
    })?;
    let Some(next) = settled else {
        return Ok(());
    };
    if next == SUBMITTED {
        report.restarted += 1;
    } else {
        report.interrupted += 1;
    }
    Ok(())
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
