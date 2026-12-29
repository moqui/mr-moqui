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

//! The effect outbox (plans/agent-code/02-Orchestration.md section 1, T3's `EffectWorker`): work a command asks for
//! after its commit, such as a title to generate or a harness session to stop. A command writes `AgentCodeEffect` rows
//! in its own transaction; [`run_due`] claims them with a lease, runs the handler of each type and marks the row done
//! or failed.
//!
//! Rules kept from T3:
//!
//! - A failure backs off ([`backoff_millis`]) and the row is tried again, up to [`MAX_ATTEMPTS`]; then it is failed
//!   and kept.
//! - While a thread's oldest open effect waits in backoff, the later effects of that thread wait too.
//! - Done rows are trimmed after [`DONE_KEEP_DAYS`] by `clean#AgentCodeFeed`, failed rows after [`FAILED_KEEP_DAYS`].
//! - An effect is queued only when its type has a handler ([`has_handler`]).
//!
//! The worker runs from the `run#AgentCodeEffects` service: the `agent_code_effects` ServiceJob each minute and a
//! wake after each commit that queued an effect. A lease that ran out (a node stopped) is claimed again.

// hemp: agent-code:process/RunCommand
use std::collections::{BTreeMap, BTreeSet};

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::support::{int_of, json_of, json_text, millis_of, stamp, text_of};

pub(crate) const EFFECT: &str = "moqui.agent.code.AgentCodeEffect";

pub const QUEUED: &str = "AgceQueued";
pub const RUNNING: &str = "AgceRunning";
pub const DONE: &str = "AgceDone";
pub const FAILED: &str = "AgceFailed";

/// Tries before a row is failed for good.
pub const MAX_ATTEMPTS: i64 = 8;
/// How long a claim holds a row.
pub const LEASE_MILLIS: i64 = 5 * 60 * 1000;
/// Days a done row is kept.
pub const DONE_KEEP_DAYS: i64 = 7;
/// Days a failed row is kept after its last try, to be looked at.
pub const FAILED_KEEP_DAYS: i64 = 30;
/// Rows one pass claims at most.
pub const CLAIM_LIMIT: i64 = 50;

/// One effect a command asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectSpec {
    pub effect_type: String,
    pub conversation_id: Option<String>,
    pub payload: serde_json::Value,
}

/// A claimed effect, as a handler gets it.
#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    pub effect_id: String,
    pub effect_type: String,
    pub conversation_id: Option<String>,
    pub payload: serde_json::Value,
    pub attempt: i64,
}

/// The handler of one effect type, registered with `inventory::submit!`.
pub struct EffectHandler {
    pub effect_type: &'static str,
    pub run: fn(&EntityFacade, &Effect) -> Result<(), Error>,
}

inventory::collect!(EffectHandler);

fn handler(effect_type: &str) -> Option<&'static EffectHandler> {
    inventory::iter::<EffectHandler>
        .into_iter()
        .find(|handler| handler.effect_type == effect_type)
}

/// Whether this server runs effects of `effect_type`.
#[must_use]
pub fn has_handler(effect_type: &str) -> bool {
    handler(effect_type).is_some()
}

/// The wait before try `attempt + 1`: 5 s doubled per try, at most 10 minutes.
#[must_use]
pub fn backoff_millis(attempt: i64) -> i64 {
    let shift = u32::try_from(attempt.clamp(0, 7)).unwrap_or(7);
    (5_000_i64 << shift).min(10 * 60 * 1000)
}

/// Queue `spec` in the open transaction.
///
/// # Errors
///
/// When its type has no handler, or the insert fails.
pub fn enqueue(facade: &EntityFacade, spec: &EffectSpec) -> Result<String, Error> {
    if !has_handler(&spec.effect_type) {
        return Err(Error::new(format!("no handler for effect type {}", spec.effect_type)));
    }
    enqueue_at(facade, spec, moqui_core::cluster::db_now(facade))
}

/// [`enqueue`], or nothing while no handler of the type is registered: for an effect whose need is already recorded in
/// a row of its own, so the command does not depend on it. `None` when it was not queued.
///
/// # Errors
///
/// When the insert fails.
pub(crate) fn enqueue_if_handled(facade: &EntityFacade, spec: &EffectSpec) -> Result<Option<String>, Error> {
    if !has_handler(&spec.effect_type) {
        tracing::debug!(effect_type = %spec.effect_type, "no handler for the effect type; not queued");
        return Ok(None);
    }
    enqueue(facade, spec).map(Some)
}

pub(crate) fn enqueue_at(facade: &EntityFacade, spec: &EffectSpec, now: i64) -> Result<String, Error> {
    let mut row = facade.make_value(EFFECT)?;
    row.set_sequenced_id_primary(facade)?;
    row.set("effectType", Value::string(&spec.effect_type));
    if let Some(id) = &spec.conversation_id {
        row.set("conversationId", Value::string(id));
    }
    row.set("payloadJson", Value::string(json_text(&spec.payload)));
    row.set("statusId", Value::string(QUEUED));
    row.set("attemptCount", Value::I64(0));
    row.set("createdDate", stamp(now));
    row.create(facade)?;
    wake_after_commit(facade);
    Ok(text_of(&row, "effectId").unwrap_or_default())
}

/// The service that runs one pass of the worker.
pub const RUN_SERVICE: &str = "org.moqui.code.EffectServices.run#Effects";

/// Start a worker pass on a workflow worker once the queuing transaction commits, so a command's effect does not wait
/// for the minute job. A pass that finds the row claimed by another pass does nothing; the job still runs each minute
/// and picks up what a failed wake left.
fn wake_after_commit(facade: &EntityFacade) {
    let start = || {
        if let Some(Err(err)) = moqui_core::context::ExecutionContext::with_current(|ctx| {
            ctx.factory().service_pools().wake_workflow_service(RUN_SERVICE)
        }) {
            tracing::debug!("agent code: no effect pass after the commit, the job runs it: {err}");
        }
    };
    match facade.transactions_for(EFFECT).ok().filter(|tx| tx.in_transaction()) {
        Some(tx) => {
            if let Err(err) = tx.on_commit(start) {
                tracing::debug!("agent code: no effect pass after the commit, the job runs it: {err}");
            }
        }
        None => start(),
    }
}

/// The ready rows that may run now, oldest first, skipping any row whose thread has an older open row waiting in
/// backoff or actively running, and picking at most one row per thread per pass.
fn due_candidates<'a>(ready_rows: &'a [EntityValue], unready_rows: &[EntityValue]) -> Vec<&'a EntityValue> {
    let mut oldest_unready: BTreeMap<String, (i64, String)> = BTreeMap::new();
    for row in unready_rows {
        let Some(thread) = text_of(row, "conversationId") else {
            continue;
        };
        let key = (
            millis_of(row, "createdDate").unwrap_or(i64::MIN),
            text_of(row, "effectId").unwrap_or_default(),
        );
        oldest_unready
            .entry(thread)
            .and_modify(|existing| {
                if key < *existing {
                    *existing = key.clone();
                }
            })
            .or_insert(key);
    }
    let mut blocked = BTreeSet::new();
    let mut picked = Vec::new();
    for row in ready_rows {
        let thread = text_of(row, "conversationId");
        if thread.as_ref().is_some_and(|thread| blocked.contains(thread)) {
            continue;
        }
        if let Some(thread) = &thread {
            let candidate_key = (
                millis_of(row, "createdDate").unwrap_or(i64::MIN),
                text_of(row, "effectId").unwrap_or_default(),
            );
            if oldest_unready
                .get(thread)
                .is_some_and(|unready_key| unready_key < &candidate_key)
            {
                // a thread runs its effects in order: an older unready row holds the later ones
                blocked.insert(thread.clone());
                continue;
            }
        }
        picked.push(row);
        if let Some(thread) = thread {
            blocked.insert(thread);
        }
    }
    picked
}

/// Claim the due rows for `owner`. Each claim locks the row and checks its status and lease, so two nodes never run
/// one row.
pub(crate) fn claim(facade: &EntityFacade, owner: &str, now: i64) -> Result<Vec<Effect>, Error> {
    let now_stamp = stamp(now);
    let ready_condition = Condition::or(vec![
        Condition::and(vec![
            Condition::equals("statusId", Value::string(QUEUED)),
            Condition::or(vec![
                Condition::is_null("nextAttemptDate"),
                Condition::less_equal("nextAttemptDate", now_stamp.clone()),
            ]),
        ]),
        Condition::and(vec![
            Condition::equals("statusId", Value::string(RUNNING)),
            Condition::or(vec![
                Condition::is_null("leaseExpireDate"),
                Condition::less_equal("leaseExpireDate", now_stamp.clone()),
            ]),
        ]),
    ]);
    let rows = facade
        .find(EFFECT)?
        .condition(ready_condition)
        .order_by("createdDate", false)
        .order_by("effectId", false)
        .limit(CLAIM_LIMIT * 4)
        .disable_authz()
        .list()?;
    let threads: Vec<Value> = rows
        .values()
        .iter()
        .filter_map(|row| text_of(row, "conversationId"))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(Value::string)
        .collect();
    let unready = if threads.is_empty() {
        Vec::new()
    } else {
        let unready_condition = Condition::and(vec![
            Condition::is_in("conversationId", threads),
            Condition::or(vec![
                Condition::and(vec![
                    Condition::equals("statusId", Value::string(QUEUED)),
                    Condition::greater("nextAttemptDate", now_stamp.clone()),
                ]),
                Condition::and(vec![
                    Condition::equals("statusId", Value::string(RUNNING)),
                    Condition::greater("leaseExpireDate", now_stamp),
                ]),
            ]),
        ]);
        facade
            .find(EFFECT)?
            .condition(unready_condition)
            .disable_authz()
            .list()?
            .into_values()
    };
    let mut claimed = Vec::new();
    for row in due_candidates(rows.values(), &unready)
        .into_iter()
        .take(usize::try_from(CLAIM_LIMIT).unwrap_or(50))
    {
        let effect_id = text_of(row, "effectId").unwrap_or_default();
        let status = text_of(row, "statusId").unwrap_or_default();
        let lease_end = millis_of(row, "leaseExpireDate");
        let attempt = int_of(row, "attemptCount").unwrap_or(0) + 1;
        // read FOR UPDATE and checked in a transaction of its own, committed before the effect runs: an entity
        // update_all reads and then writes by key, so two nodes could both claim the row (plans/archive/Data-Model-Review.md,
        // fault T9; as the chat bridge's claim)
        let changed = facade
            .transactions_for(EFFECT)?
            .run(TransactionAttribute::ForceNew, None, || {
                let current = facade
                    .find(EFFECT)?
                    .eq("effectId", Value::string(&effect_id))
                    .use_cache(false)
                    .for_update(true)
                    .disable_authz()
                    .one()?;
                let Some(mut current) = current else { return Ok(false) };
                if text_of(&current, "statusId").unwrap_or_default() != status
                    || millis_of(&current, "leaseExpireDate") != lease_end
                {
                    return Ok(false);
                }
                current.set("statusId", Value::string(RUNNING));
                current.set("leaseOwner", Value::string(owner));
                current.set("leaseExpireDate", stamp(now + LEASE_MILLIS));
                current.set("attemptCount", Value::I64(attempt));
                current.set("lastAttemptDate", stamp(now));
                current.update(facade)?;
                Ok(true)
            })?;
        if !changed {
            continue;
        }
        claimed.push(Effect {
            effect_id,
            effect_type: text_of(row, "effectType").unwrap_or_default(),
            conversation_id: text_of(row, "conversationId"),
            payload: json_of(row, "payloadJson"),
            attempt,
        });
    }
    Ok(claimed)
}

fn finish(facade: &EntityFacade, effect: &Effect, owner: &str, outcome: Result<(), String>) -> Result<bool, Error> {
    finish_at(facade, effect, owner, moqui_core::cluster::db_now(facade), outcome)
}

pub(crate) fn finish_at(
    facade: &EntityFacade,
    effect: &Effect,
    owner: &str,
    now: i64,
    outcome: Result<(), String>,
) -> Result<bool, Error> {
    let mut fields: Vec<(String, Value)> = vec![
        ("leaseOwner".to_string(), Value::Null),
        ("leaseExpireDate".to_string(), Value::Null),
    ];
    match outcome {
        Ok(()) => {
            fields.push(("statusId".to_string(), Value::string(DONE)));
            fields.push(("doneDate".to_string(), stamp(now)));
        }
        Err(text) => {
            let status = if effect.attempt >= MAX_ATTEMPTS { FAILED } else { QUEUED };
            fields.push(("statusId".to_string(), Value::string(status)));
            fields.push(("lastError".to_string(), Value::string(text)));
            fields.push((
                "nextAttemptDate".to_string(),
                stamp(now + backoff_millis(effect.attempt)),
            ));
        }
    }
    // Fence by statusId and attemptCount so a stale worker (even on the same leaseOwner) cannot clobber a newer claim.
    let updated = facade
        .find(EFFECT)?
        .eq("effectId", Value::string(&effect.effect_id))
        .eq("leaseOwner", Value::string(owner))
        .eq("statusId", Value::string(RUNNING))
        .eq("attemptCount", Value::I64(effect.attempt))
        .disable_authz()
        .update_all(fields)?;
    Ok(updated > 0)
}

/// What one pass did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Pass {
    pub done: usize,
    pub retried: usize,
    pub failed: usize,
}

/// Claim and run the due effects as `owner`. A failing effect is logged with its id and type and the pass goes on.
///
/// # Errors
///
/// When the claim itself fails.
pub fn run_due(facade: &EntityFacade, owner: &str) -> Result<Pass, Error> {
    if !crate::backup::effects_open(facade)? {
        return Ok(Pass::default());
    }
    let effects = claim(facade, owner, moqui_core::cluster::db_now(facade))?;
    let mut pass = Pass::default();
    for effect in effects {
        let outcome = match handler(&effect.effect_type) {
            Some(handler) => (handler.run)(facade, &effect).map_err(|err| err.to_string()),
            None => Err(format!("no handler for effect type {}", effect.effect_type)),
        };
        if let Err(text) = &outcome {
            tracing::error!(
                "agent code: effect {} ({}) failed on try {}: {text}",
                effect.effect_id,
                effect.effect_type,
                effect.attempt
            );
            if effect.attempt >= MAX_ATTEMPTS {
                pass.failed += 1;
            } else {
                pass.retried += 1;
            }
        } else {
            pass.done += 1;
        }
        match finish(facade, &effect, owner, outcome) {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(
                    "agent code: stale finish for effect {} try {} was fenced off",
                    effect.effect_id,
                    effect.attempt
                );
            }
            Err(err) => {
                tracing::error!("agent code: effect {} was not marked: {err}", effect.effect_id);
            }
        }
    }
    Ok(pass)
}

/// Delete done rows older than [`DONE_KEEP_DAYS`] and failed ones last tried more than [`FAILED_KEEP_DAYS`] ago.
///
/// # Errors
///
/// When a delete fails, after the other was tried.
pub fn clean(facade: &EntityFacade) -> Result<usize, Error> {
    clean_at(facade, moqui_core::cluster::db_now(facade))
}

pub(crate) fn clean_at(facade: &EntityFacade, now: i64) -> Result<usize, Error> {
    let trim = |status: &str, date: &str, days: i64| -> Result<usize, Error> {
        let removed = facade
            .find(EFFECT)?
            .eq("statusId", Value::string(status))
            .condition(Condition::less(date, stamp(now - days * 24 * 60 * 60 * 1000)))
            .disable_authz()
            .delete_all()?;
        Ok(usize::try_from(removed).unwrap_or_default())
    };
    let done = trim(DONE, "doneDate", DONE_KEEP_DAYS);
    let failed = trim(FAILED, "lastAttemptDate", FAILED_KEEP_DAYS);
    Ok(done? + failed?)
}

/// The open effect counts by type, for diagnostics.
///
/// # Errors
///
/// When the find fails.
pub fn open_counts(facade: &EntityFacade) -> Result<BTreeMap<String, i64>, Error> {
    let rows = facade
        .find(EFFECT)?
        .condition(Condition::is_in(
            "statusId",
            vec![Value::string(QUEUED), Value::string(RUNNING)],
        ))
        .disable_authz()
        .list()?;
    let mut counts = BTreeMap::new();
    for row in rows.iter() {
        *counts
            .entry(text_of(row, "effectType").unwrap_or_default())
            .or_insert(0) += 1;
    }
    Ok(counts)
}

#[cfg(test)]
#[path = "effect_tests.rs"]
mod tests;
