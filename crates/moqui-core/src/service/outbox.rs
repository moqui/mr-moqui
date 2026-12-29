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

//! The outbox of tx-commit rules (plans/archive/High-Level-Review.md HL-025): a `ServiceOutbox` row written in the
//! transaction that commits, so the rules of a committed call run though the process stops before they do.
//!
//! The commit hook runs the rules from memory as before, on a service worker, and that run deletes the row first in its
//! own transaction ([`take`]): the rules' effects and the delete commit together, and a run that finds the row gone
//! (another run took it) does nothing. A full or stopping service queue leaves the row. The scheduler's pass runs a
//! row still there after its `nextAttemptDate` ([`replay`]) on a job worker, under a new dispatch generation. Only a
//! failed execution counts against the retry budget; a failed run records its error and waits longer, up to [`MAX_ATTEMPTS`].
//! Each rule runs in a transaction of its own: one that fails is logged, the others run, and the run's row is replaced in
//! its transaction by one naming only the failed rules (`pendingRules`, [`write_failed`]), which a later run tries alone.
//! Delivery is at least once (a crash after a rule's email was sent but before its commit sends it again), so such
//! rules de-duplicate. The row is written only where the call's transaction is the default group's, the one the rules
//! run in, and never in a sim session.

use std::sync::Arc;

use moqui_db::sql::{delete, CompareOp, Condition};
use moqui_lib::object::{basic_convert, Value};
use moqui_lib::sync::lock;

use super::jobs::QueuedCall;
use super::pool::{RulesJob, Shared, TxRules};
use super::util::field_text;
use crate::context::{Error, ExecutionContext, ExecutionContextFactory};
use crate::entity::{EntityFacade, EntityValue};
use crate::transaction::{TransactionAttribute, TransactionManager};

pub(crate) const OUTBOX: &str = "moqui.service.job.ServiceOutbox";
/// How long after the commit the scheduler may run a row: the commit hook's run has this long to take it first.
const GRACE_MILLIS: i64 = 60_000;
pub(super) const START_WORKFLOW: &str = "org.moqui.workflow.WorkflowServices.start#Workflow";
/// Runs tried before a row is left for an administrator, its last error kept.
pub(crate) const MAX_ATTEMPTS: i64 = 5;
/// The longest wait between attempts.
const MAX_BACKOFF_MILLIS: i64 = 3_600_000;

/// The commit hook owns generation zero. Each recovery claim fences previous deliveries.
#[derive(Clone, Debug)]
pub(crate) struct OutboxEntry {
    pub(crate) id: String,
    pub(crate) generation: i64,
}

fn stamp(millis: i64) -> Value {
    basic_convert(&Value::I64(millis), "Timestamp").value
}

/// The wait before the attempt after `attempts` tried: a minute, doubling, at most an hour.
fn backoff_millis(attempts: i64) -> i64 {
    let doublings = u32::try_from(attempts.clamp(1, 7) - 1).unwrap_or(0);
    GRACE_MILLIS.saturating_mul(1_i64 << doublings).min(MAX_BACKOFF_MILLIS)
}

/// Write `rules` (tx-commit rules of a call with the original caller) to the outbox in the transaction
/// `tx` has in place. Its initial reservation, or None when that transaction is not the outbox's (not the default
/// group's), or when the call has a value under a secret's name, which no stored call keeps: the rules run from memory
/// only, as before the outbox. A workflow admission is refused instead, since its delivery must be kept.
///
/// # Errors
///
/// Returns an error when the row cannot be written; the call's transaction then fails, as for any write in it.
pub(crate) fn write(
    facade: &EntityFacade,
    tx: &TransactionManager,
    rules: &TxRules,
) -> Result<Option<OutboxEntry>, Error> {
    // the framework's own bookkeeping of a queued call: a command over a mesh keeps its mark in the stored row
    let _framework = super::mesh_admin::FrameworkWrites::enter(super::mesh_admin::QUEUE_ENTITIES);
    let outbox_tx = facade.transactions_for(OUTBOX)?;
    if !outbox_tx.shares_stack(tx) || !outbox_tx.shares_stack(&facade.default_transactions()?) {
        if rules.service == START_WORKFLOW {
            return Err(Error::new("workflow admission requires the outbox transaction"));
        }
        tracing::debug!(service = %rules.service, "the call's transaction is not the outbox's; its tx-commit rules are not kept in the outbox");
        return Ok(None);
    }
    let results = rules.results.as_ref();
    if let Some(name) =
        super::jobs::secret_named(&rules.parameters).or_else(|| results.and_then(super::jobs::secret_named))
    {
        if rules.service == START_WORKFLOW {
            return Err(Error::new(format!(
                "workflow admission cannot keep {name}, which holds a secret"
            )));
        }
        tracing::info!(service = %rules.service, "{name} of the call holds a secret, so its tx-commit rules are not kept in the outbox: they run after the commit only");
        return Ok(None);
    }
    // a value leased from a vault is never kept in a stored call (Vault-Instances §3.7)
    let what = format!("tx rules of {}", rules.service);
    crate::vault_hooks::refuse_leased(&what, &rules.parameters).map_err(Error::from)?;
    if let Some(results) = results {
        crate::vault_hooks::refuse_leased(&what, results).map_err(Error::from)?;
    }
    // Written by the framework for the call, whatever the caller may write.
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let mut row = new_row(facade, rules)?;
    let now = crate::cluster::db_now(facade);
    let scheduled = if rules.service == START_WORKFLOW {
        rules.parameters.get("notBefore").and_then(|date| match date {
            Value::Timestamp(date) if date.as_millisecond() > now => Some(date.as_millisecond()),
            _ => None,
        })
    } else {
        None
    };
    row.set(
        "nextAttemptDate",
        stamp(scheduled.unwrap_or_else(|| now.saturating_add(GRACE_MILLIS))),
    );
    row.set("attemptCount", Value::I64(0));
    // A future request must bypass the immediate post-commit hook (generation zero).
    let generation = i64::from(scheduled.is_some());
    row.set("dispatchGeneration", Value::I64(generation));
    let id = field_text(&row, "serviceOutboxId");
    row.create(facade)?;
    Ok(Some(OutboxEntry { id, generation }))
}

/// A row of `rules`, its call signed under its new id, not yet created; the caller has authorization off.
fn new_row(facade: &EntityFacade, rules: &TxRules) -> Result<EntityValue, Error> {
    let mut row = facade.make_value(OUTBOX)?;
    row.set_sequenced_id_primary(facade)?;
    let id = field_text(&row, "serviceOutboxId");
    row.set("serviceName", Value::string(&rules.service));
    row.set("phase", Value::string(&rules.when));
    row.set(
        "queuedCall",
        Value::string(super::queued_authz::sign(
            &format!("outbox:{id}"),
            &rules.service,
            super::jobs::rules_json(rules),
        )?),
    );
    Ok(row)
}

fn generation(row: &EntityValue) -> i64 {
    number(row, "dispatchGeneration").unwrap_or(0)
}

fn due(row: &EntityValue, now: i64) -> bool {
    matches!(row.get("nextAttemptDate"), Some(Value::Timestamp(date)) if date.as_millisecond() <= now)
}

/// In the transaction of a run that took its row: a row of `rules` naming only the rules that `failed` (their keys and
/// errors), with `attempts` runs counted, to try them again after the backoff. Past [`MAX_ATTEMPTS`] it is kept and not
/// tried again, logged as an error. The keys only narrow the signed call: a row can name no rule it does not hold.
///
/// # Errors
///
/// Returns an error when the row cannot be written; the run's transaction then fails, and its taken row comes back.
pub(crate) fn write_failed(
    facade: &EntityFacade,
    tx: &TransactionManager,
    rules: &TxRules,
    failed: &[(String, String)],
    attempts: i64,
) -> Result<(), Error> {
    let outbox_tx = facade.transactions_for(OUTBOX)?;
    if !outbox_tx.shares_stack(tx) {
        return Err(Error::new("the tx rules' run is not in the outbox's transaction"));
    }
    // Written by the framework for the call, whatever the caller may write.
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let mut row = new_row(facade, rules)?;
    let now = crate::cluster::db_now(facade);
    let keys: Vec<&str> = failed.iter().map(|(key, _)| key.as_str()).collect();
    let errors: Vec<String> = failed.iter().map(|(key, error)| format!("{key}: {error}")).collect();
    row.set("pendingRules", Value::string(keys.join(",")));
    row.set("attemptCount", Value::I64(attempts));
    row.set("lastAttemptDate", stamp(now));
    row.set("nextAttemptDate", stamp(now.saturating_add(backoff_millis(attempts))));
    row.set(
        "lastError",
        Value::string(errors.join("\n").chars().take(4000).collect::<String>()),
    );
    // A new row, which no commit hook holds: the scheduler's claim gives it its first generation.
    row.set("dispatchGeneration", Value::I64(0));
    let id = field_text(&row, "serviceOutboxId");
    row.create(facade)?;
    record_workflow_failure(facade, &row, now, attempts)?;
    if attempts >= MAX_ATTEMPTS {
        tracing::error!(outbox = %id, service = %rules.service, attempts, rules = %keys.join(","),
            "tx-commit rules failed {attempts} times; their outbox row is kept and not tried again");
    } else {
        tracing::warn!(outbox = %id, service = %rules.service, rules = %keys.join(","), "failed tx-commit rules are kept in the outbox to try again");
    }
    Ok(())
}

/// Delete the row of `entry` in the transaction in place, before its rules run in it: its `attemptCount` when this run
/// took it, None when the delivery is no longer current (another run took the row, or a later claim owns it). The row is
/// locked before it is checked, and the lock is held until the transaction ends.
///
/// # Errors
///
/// Returns an error when the row cannot be read or deleted.
pub(crate) fn take(facade: &EntityFacade, entry: &OutboxEntry) -> Result<Option<i64>, Error> {
    let id = &entry.id;
    let Some(row) = facade
        .find(OUTBOX)?
        .disable_authz()
        .eq("serviceOutboxId", Value::string(id))
        .for_update(true)
        .one()?
    else {
        return Ok(None);
    };
    let counted = number(&row, "attemptCount").unwrap_or(0);
    if generation(&row) != entry.generation
        || counted >= MAX_ATTEMPTS
        || (entry.generation > 0 && due(&row, crate::cluster::db_now(facade)))
    {
        return Ok(None);
    }
    let (sql, tx) = facade.with_group(OUTBOX, |entity, dialect, _, tx| {
        let by_id = Condition::bound("serviceOutboxId", CompareOp::Equals);
        Ok((delete(entity, dialect, Some(&by_id))?.sql, tx.clone()))
    })?;
    let deleted = tx.with_connection(|conn| conn.execute(&sql, &[Value::string(id)]))?;
    Ok((deleted > 0).then_some(counted))
}

/// Count a failure only while this generation owns the row. Never charge a reservation or a lost worker.
pub(crate) fn record_failure(factory: &Arc<ExecutionContextFactory>, entry: &OutboxEntry, service: &str, error: &str) {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let recorded = (|| -> Result<Option<i64>, Error> {
        let facade = factory
            .entity()
            .ok_or_else(|| Error::new("no entity facade is installed"))?;
        let tx = facade.transactions_for(OUTBOX)?;
        let attempts = tx.run(TransactionAttribute::ForceNew, None, || {
            let Some(mut row) = facade
                .find(OUTBOX)?
                .eq("serviceOutboxId", Value::string(&entry.id))
                .for_update(true)
                .one()?
            else {
                // Its delete committed: the rules' transaction committed after all.
                return Ok(None);
            };
            if generation(&row) != entry.generation {
                return Ok(None);
            }
            let attempts = number(&row, "attemptCount").unwrap_or(0) + 1;
            let now = crate::cluster::db_now(&facade);
            // Invalidate every other copy of this delivery, including a delayed commit hook.
            row.set("dispatchGeneration", Value::I64(entry.generation + 1));
            row.set("attemptCount", Value::I64(attempts));
            row.set("lastAttemptDate", stamp(now));
            row.set("nextAttemptDate", stamp(now.saturating_add(backoff_millis(attempts))));
            row.set("lastError", Value::string(error.chars().take(4000).collect::<String>()));
            row.update(&facade)?;
            record_workflow_failure(&facade, &row, now, attempts)?;
            Ok(Some(attempts))
        })?;
        Ok(attempts)
    })();
    match recorded {
        Ok(Some(attempts)) if attempts >= MAX_ATTEMPTS => tracing::error!(
            outbox = %entry.id,
            service,
            attempts,
            "the tx-commit rules failed {attempts} times; their outbox row is kept and not tried again"
        ),
        Ok(_) => {}
        Err(err) => {
            tracing::error!(outbox = %entry.id, service, error = %err, "could not record the failed tx rules in the outbox")
        }
    }
}

/// The scheduler pass's part: run at most `slots` rows whose `nextAttemptDate` has passed and that have attempts left,
/// the longest waiting first, each claimed under a new generation (so one member runs it) and queued for a job
/// worker. Out: the rows queued. A row that cannot be read as rules is recorded as failed; each failure is logged and the
/// others go on.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn replay(
    shared: &Shared,
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    slots: i64,
) -> Result<usize, Error> {
    if slots <= 0 {
        return Ok(0);
    }
    let now = crate::cluster::db_now(facade);
    let rows = facade
        .find(OUTBOX)?
        .condition(Condition::less_equal("nextAttemptDate", stamp(now)))
        .condition(Condition::or(vec![
            Condition::is_null("attemptCount"),
            Condition::less("attemptCount", Value::I64(MAX_ATTEMPTS)),
        ]))
        .order_by("nextAttemptDate", false)
        .order_by("serviceOutboxId", false)
        .limit(super::jobs::scan_limit(slots))
        .list()?
        .into_values();
    let mut queued = 0;
    let round = lock(&shared.runner).execute_count / 3;
    for row in super::jobs::by_caller(rows, round) {
        if queued >= usize::try_from(slots).unwrap_or(usize::MAX) {
            break;
        }
        let id = field_text(&row, "serviceOutboxId");
        let service = field_text(&row, "serviceName");
        let Some(slot) = shared.reserve_job_slot() else {
            break;
        };
        let entry = match claim(facade, &id, now) {
            Ok(Some(entry)) => entry,
            Ok(None) => continue,
            Err(err) => {
                tracing::error!(outbox = %id, service = %service, error = %err, "could not claim tx rules in the outbox");
                continue;
            }
        };
        let call = QueuedCall::read(
            &format!("outbox:{}", entry.id),
            &service,
            &field_text(&row, "queuedCall"),
        );
        let job = match call {
            Ok(QueuedCall {
                parameters,
                caller,
                rules: Some(rules),
                ..
            }) => RulesJob::from_outbox(
                TxRules {
                    caller,
                    service: service.clone(),
                    when: rules.when,
                    parameters,
                    results: rules.results,
                    authz: rules.authz,
                    only: Some(field_text(&row, "pendingRules"))
                        .filter(|keys| !keys.is_empty())
                        .map(|keys| keys.split(',').map(str::to_string).collect()),
                },
                Arc::clone(factory),
                entry.clone(),
            ),
            Ok(_) => {
                record_failure(factory, &entry, &service, "the outbox row names no rules");
                continue;
            }
            Err(err) => {
                record_failure(factory, &entry, &service, &err.to_string());
                continue;
            }
        };
        tracing::info!(outbox = %entry.id, service = %service, "running tx-commit rules kept in the outbox");
        if !slot.submit(super::pool::JobWork::Rules(Box::new(job))) {
            if let Err(err) = release(facade, &entry, now) {
                tracing::error!(outbox = %entry.id, error = %err, "could not release reservation; expiry will recover it");
            }
            tracing::info!(outbox = %entry.id, service = %service, "no job worker took the outbox's tx rules; they wait for a later pass");
            break;
        }
        queued += 1;
    }
    Ok(queued)
}

/// Leave attemptCount alone until the worker reports a failure. A crash costs only the grace period.
fn claim(facade: &EntityFacade, id: &str, now: i64) -> Result<Option<OutboxEntry>, Error> {
    let tx = facade.transactions_for(OUTBOX)?;
    Ok(tx.run(TransactionAttribute::ForceNew, None, || {
        let Some(mut row) = facade
            .find(OUTBOX)?
            .eq("serviceOutboxId", Value::string(id))
            .for_update(true)
            .one()?
        else {
            return Ok(None);
        };
        if !due(&row, now) || number(&row, "attemptCount").unwrap_or(0) >= MAX_ATTEMPTS {
            return Ok(None);
        }
        let generation = generation(&row) + 1;
        row.set("dispatchGeneration", Value::I64(generation));
        row.set("nextAttemptDate", stamp(now.saturating_add(GRACE_MILLIS)));
        row.update(facade)?;
        Ok(Some(OutboxEntry {
            id: id.to_string(),
            generation,
        }))
    })?)
}

fn release(facade: &EntityFacade, entry: &OutboxEntry, now: i64) -> Result<(), Error> {
    let tx = facade.transactions_for(OUTBOX)?;
    tx.run(TransactionAttribute::ForceNew, None, || {
        facade
            .find(OUTBOX)?
            .eq("serviceOutboxId", Value::string(&entry.id))
            .eq("dispatchGeneration", Value::I64(entry.generation))
            .update_all([("nextAttemptDate".to_string(), stamp(now.saturating_sub(1)))])?;
        Ok(())
    })?;
    Ok(())
}

/// Only the original admission result can name a workflow. Keep the detailed error in the outbox.
fn record_workflow_failure(facade: &EntityFacade, row: &EntityValue, now: i64, attempts: i64) -> Result<(), Error> {
    if field_text(row, "serviceName") != START_WORKFLOW {
        return Ok(());
    }
    let owner = format!("outbox:{}", field_text(row, "serviceOutboxId"));
    let Some(results) = QueuedCall::read(&owner, START_WORKFLOW, &field_text(row, "queuedCall"))
        .ok()
        .and_then(|call| call.rules)
        .and_then(|rules| rules.results)
    else {
        return Ok(());
    };
    if !matches!(results.get("repeated"), Some(Value::Bool(false))) {
        return Ok(());
    }
    let Some(id) = results.get("jobRunId") else {
        return Ok(());
    };
    let mut fields = vec![("attemptCount".to_string(), Value::I64(attempts))];
    if attempts >= MAX_ATTEMPTS {
        fields.extend([
            ("durableStatusId".to_string(), Value::string("SjdrFailed")),
            ("endTime".to_string(), stamp(now)),
            ("nextDueMs".to_string(), Value::Null),
            ("hasError".to_string(), Value::string("Y")),
            (
                "results".to_string(),
                Value::string(r#"{"reasonCode":"RETRY_EXHAUSTED"}"#),
            ),
        ]);
    } else {
        fields.push((
            "nextDueMs".to_string(),
            Value::I64(now.saturating_add(backoff_millis(attempts))),
        ));
    }
    facade
        .find("moqui.service.job.ServiceJobRun")?
        .eq("jobRunId", id.clone())
        .eq("durableStatusId", Value::string("SjdrQueued"))
        .update_all(fields)?;
    Ok(())
}

fn number(row: &EntityValue, field: &str) -> Option<i64> {
    match basic_convert(row.get(field)?, "Long").value {
        Value::I64(number) => Some(number),
        _ => None,
    }
}

/// The rows of the outbox, for a test.
#[cfg(test)]
pub(crate) fn rows(facade: &EntityFacade) -> Vec<EntityValue> {
    facade
        .find(OUTBOX)
        .and_then(|find| find.disable_authz().list())
        .map(|rows| rows.into_values())
        .unwrap_or_default()
}
