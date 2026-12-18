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

//! Leases and recovery (plan 4.4). The node working a run holds its lease: `AgentRun.leaseOwner` (this node's id) and
//! `leaseExpireDate` (the conf's `lease-seconds`, 60), taken with a conditional update as `ServiceJobRunLock` is, so
//! two nodes never both take one. The keeper thread renews the leases of every local run every `heartbeat-seconds`
//! (15) and reads their `cancelRequested` back, so a cancel issued on another node reaches the local token; a lease
//! another node took cancels the local token too.
//!
//! The recovery sweep (on the scheduler's tick, and once at startup) takes over a Submitted or Working run whose lease
//! expired or that has none: at most [`MAX_ATTEMPTS`](super::MAX_ATTEMPTS) attempts in all, then it fails. The run
//! resumes from its last stored step; a tool call left running becomes `UnknownOutcome` ([`super::step`]).
//!
//! Every claim but a renewal moves the run's `leaseGeneration` on, and the claimer writes at that generation
//! ([`super::Holder`]): each write checks the owner and the generation under the run row's lock ([`super::held`]), so
//! a node that lost the run without its keeper noticing (a renewal that failed past the lease) writes nothing more,
//! even once it claims the run again (plans/archive/High-Level-Review.md HL-042).
//!
//! Expiry is each node's own clock against the stored `leaseExpireDate`. A node whose clock runs ahead of the holder's
//! by more than the lease less one heartbeat (45 seconds by default) takes over a healthy run; the generation fence
//! makes that cost a takeover and an attempt (the old holder stops at its next write), never two writers. Keep the
//! nodes' clocks within a few seconds of each other (NTP), well inside that bound.

use std::sync::Arc;
use std::time::Duration;

use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::{engine, facade_of, now_millis, quietly, stamp, Change, EventSink, RunRow, RunState, RUN};
use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::{EntityFacade, EntityFind};
use moqui_core::transaction::TransactionAttribute;

/// The most runs one [`sweep`] takes over, and the most expired pauses one [`expire_pauses`] ends: the oldest first, the
/// rest on the next pass, so a backlog does not hold the scheduler thread (plans/archive/High-Level-Review.md HL-020).
pub(crate) const SWEEP_MAX: i64 = 200;

/// The lease of a run, from the conf's `lease-seconds` (60; at least 5).
pub(crate) fn lease_millis(factory: &ExecutionContextFactory) -> i64 {
    i64::from(crate::facade(factory).conf().limits.lease_seconds.max(5)) * 1000
}

/// Take or renew the run's lease for `owner` for `lease` milliseconds: when it has none, it is `owner`'s, or it
/// expired. True when `owner` holds it now. A conditional update in a transaction of its own.
///
/// # Errors
///
/// Returns an error when the row cannot be written.
pub fn claim(facade: &EntityFacade, run_id: &str, owner: &str, lease: i64) -> Result<bool, Error> {
    Ok(claim_generation(facade, run_id, owner, lease)?.is_some())
}

/// [`claim`], with the lease generation `owner` holds the run at now; `None` when another node holds it. A renewal
/// (the lease is `owner`'s already, lapsed or not) keeps the generation; any other claim (a free run, one whose lease
/// another node let lapse) moves it on by one, so the writes of an older holding are refused ([`super::held`],
/// plans/archive/High-Level-Review.md HL-042). The row is read for update and written in a transaction of its own.
///
/// # Errors
///
/// Returns an error when the row cannot be read or written.
pub fn claim_generation(facade: &EntityFacade, run_id: &str, owner: &str, lease: i64) -> Result<Option<i64>, Error> {
    let now = now_millis();
    facade
        .transactions_for(RUN)?
        .run(TransactionAttribute::ForceNew, None, || {
            let Some(mut row) = facade
                .find(RUN)?
                .eq("agentRunId", Value::string(run_id))
                .for_update(true)
                .disable_authz()
                .one()?
            else {
                return Ok(None);
            };
            // an external harness works the run, never this engine
            if crate::text_of(&row, "externalHarnessId").is_some() {
                return Ok(None);
            }
            let holder = crate::text_of(&row, "leaseOwner");
            let renewal = holder.as_deref() == Some(owner);
            let lapsed = row
                .get("leaseExpireDate")
                .and_then(crate::millis_of)
                .is_some_and(|expires| expires < now);
            if !renewal && holder.is_some() && !lapsed {
                return Ok(None);
            }
            let generation = crate::int_of(&row, "leaseGeneration").unwrap_or(0) + i64::from(!renewal);
            row.set("leaseOwner", Value::string(owner));
            row.set("leaseExpireDate", stamp(now + lease));
            row.set("leaseGeneration", Value::I64(generation));
            row.update(facade)?;
            Ok(Some(generation))
        })
}

/// Give up `owner`'s lease of the run: it lapses now, so the next sweep takes it.
///
/// # Errors
///
/// Returns an error when the row cannot be written.
pub fn release(facade: &EntityFacade, run_id: &str, owner: &str) -> Result<(), Error> {
    facade
        .transactions_for(RUN)?
        .run(TransactionAttribute::ForceNew, None, || {
            facade
                .find(RUN)?
                .eq("agentRunId", Value::string(run_id))
                .eq("leaseOwner", Value::string(owner))
                .for_update(true)
                .disable_authz()
                .update_all([
                    ("leaseOwner".to_string(), Value::Null),
                    // lapsed now, so the next sweep takes it
                    ("leaseExpireDate".to_string(), stamp(now_millis() - 1)),
                ])
                .map(|_| ())
        })
}

/// What one renewal found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Renewal {
    pub renewed: usize,
    /// Runs whose `cancelRequested` is set: their tokens were canceled.
    pub canceled: Vec<String>,
    /// Runs another node holds now: marked lost (their steps stop without writing) and their tokens canceled.
    pub lost: Vec<String>,
}

/// Renew the leases of every run this node works and read back their `cancelRequested` and owners. Each is renewed in a
/// transaction of its own, so that this holds no run while it waits for another: a worker's end holds its own and waits
/// for its manager's, and two that wait for each other's are a deadlock. One that fails is logged.
///
/// # Errors
///
/// Returns an error when the rows cannot be read or written.
pub fn renew(factory: &ExecutionContextFactory) -> Result<Renewal, Error> {
    let engine = engine(factory);
    let ids = engine.local_ids();
    let mut renewal = Renewal::default();
    if ids.is_empty() {
        return Ok(renewal);
    }
    let facade = facade_of(factory)?;
    let lease = lease_millis(factory);
    let node = engine.node().to_string();
    let in_ids = || Condition::is_in("agentRunId", ids.iter().map(Value::string).collect());
    let rows = quietly(|| -> Result<Vec<RunRow>, Error> {
        let runs = facade.transactions_for(RUN)?;
        for run_id in &ids {
            let renewed = runs.run(TransactionAttribute::ForceNew, None, || {
                facade
                    .find(RUN)?
                    .eq("agentRunId", Value::string(run_id))
                    .eq("leaseOwner", Value::string(&node))
                    .for_update(true)
                    .disable_authz()
                    .update_all([("leaseExpireDate".to_string(), stamp(now_millis() + lease))])
            });
            match renewed {
                Ok(renewed) => renewal.renewed += usize::try_from(renewed).unwrap_or(0),
                Err(error) => tracing::error!("the lease of agent run {run_id} could not be renewed: {error}"),
            }
        }
        Ok(facade
            .find(RUN)?
            .condition(in_ids())
            .disable_authz()
            .list()?
            .values()
            .iter()
            .map(RunRow::of)
            .collect())
    })?;
    for run in rows {
        let Some(local) = engine.local_if(&run.run_id) else {
            continue;
        };
        if run.cancel_requested && !local.cancel.is_canceled() {
            local.cancel.cancel();
            renewal.canceled.push(run.run_id.clone());
        }
        let held_elsewhere = run.lease_owner.as_deref().is_some_and(|owner| owner != node);
        if held_elsewhere {
            tracing::warn!(
                "agent run {} is held by {} now, so this node stops working it",
                run.run_id,
                run.lease_owner.as_deref().unwrap_or("")
            );
            // the step working it stops without writing and leaves the run's state to the node that has it
            local.lost.store(true, std::sync::atomic::Ordering::SeqCst);
            local.cancel.cancel();
            if !local.busy.load(std::sync::atomic::Ordering::SeqCst) {
                engine.forget_if(&run.run_id, &local);
            }
            renewal.lost.push(run.run_id.clone());
        }
    }
    Ok(renewal)
}

/// The keeper thread: [`renew`] every `heartbeat-seconds`, until the factory is dropped or its shutdown begins, which
/// waits for it before the database stops. A failure is logged.
pub(crate) fn start_keeper(factory: &Arc<ExecutionContextFactory>) {
    let every = Duration::from_secs(u64::from(crate::facade(factory).conf().limits.heartbeat_seconds.max(1)));
    let weak = Arc::downgrade(factory);
    let spawned = factory.spawn_background("moqui-agent-lease", move || loop {
        let Some(factory) = ExecutionContextFactory::sleep_while_running(&weak, every) else {
            return;
        };
        let context = factory.new_context();
        let _entered = context.enter();
        if let Err(error) = renew(&factory) {
            tracing::error!("the agent run leases could not be renewed: {error}");
        }
    });
    if let Err(error) = spawned {
        tracing::error!("the agent lease keeper did not start: {error}");
    }
}

/// [`sweep`] with its failure logged.
pub(crate) fn sweep_logged(factory: &Arc<ExecutionContextFactory>) {
    let context = factory.new_context();
    let _entered = context.enter();
    match sweep(factory) {
        Ok(0) => {}
        Ok(taken) => tracing::info!("the agent recovery sweep took over {taken} runs"),
        Err(error) => tracing::error!("the agent recovery sweep failed: {error}"),
    }
    super::workers::sweep(factory);
    super::answers::sweep(factory);
    super::waits::sweep(factory);
}

/// Every run `wanted` narrows a find of runs to, read [`SWEEP_MAX`] at a time by their ids: for runs that may stay as they
/// are for weeks, which the first of them would otherwise hide.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(super) fn every_run(
    facade: &EntityFacade,
    wanted: impl Fn(EntityFind) -> EntityFind,
) -> Result<Vec<RunRow>, Error> {
    let mut runs: Vec<RunRow> = Vec::new();
    loop {
        let mut page = wanted(facade.find(RUN)?);
        if let Some(last) = runs.last() {
            page = page.condition(Condition::greater("agentRunId", Value::string(&last.run_id)));
        }
        let rows = page
            .order_by("agentRunId", false)
            .limit(SWEEP_MAX)
            .disable_authz()
            .list()?;
        runs.extend(rows.values().iter().map(RunRow::of));
        if i64::try_from(rows.values().len()).unwrap_or(i64::MAX) < SWEEP_MAX {
            return Ok(runs);
        }
    }
}

/// Take over every Submitted or Working run whose lease lapsed (or that was never leased, a lease's time after it was
/// submitted) and that this node does not work:
/// claim it, count the attempt, and queue its next step; a run past its attempts fails, one asked to cancel is
/// Canceled. At most [`SWEEP_MAX`] a sweep, the longest lapsed first. Each run is handled on its own: one that fails is
/// logged and the sweep goes on. Out: the runs taken over.
///
/// # Errors
///
/// Returns an error when the runs cannot be read.
pub fn sweep(factory: &Arc<ExecutionContextFactory>) -> Result<usize, Error> {
    let facade = facade_of(factory)?;
    let engine = engine(factory);
    let now = now_millis();
    let candidates: Vec<RunRow> = quietly(|| -> Result<Vec<RunRow>, Error> {
        Ok(facade
            .find(RUN)?
            .condition(Condition::is_null("externalHarnessId"))
            .condition(Condition::is_in(
                "statusId",
                vec![
                    Value::string(RunState::Submitted.status_id()),
                    Value::string(RunState::Working.status_id()),
                ],
            ))
            .condition(Condition::or(vec![
                Condition::less("leaseExpireDate", stamp(now)),
                // a run never leased is left a lease's time to start
                Condition::and(vec![
                    Condition::is_null("leaseExpireDate"),
                    Condition::less("submittedDate", stamp(now - lease_millis(factory))),
                ]),
            ]))
            // the longest lapsed first, a bounded number a pass; the rest the next pass (HL-020)
            .order_by("leaseExpireDate", false)
            .order_by("agentRunId", false)
            .limit(SWEEP_MAX)
            .disable_authz()
            .list()?
            .values()
            .iter()
            .map(RunRow::of)
            .collect())
    })?;
    match expire_pauses(factory) {
        Ok(0) => {}
        Ok(expired) => tracing::info!("the agent recovery sweep ended {expired} runs whose pause expired"),
        Err(error) => tracing::error!("the expired pauses of agent runs could not be read: {error}"),
    }
    let mut taken = 0;
    for run in candidates {
        if engine.is_local(&run.run_id) {
            continue;
        }
        // a worker's that waits for its tree is handed on by the call that makes it, made again after a crash
        if !run.cancel_requested {
            match quietly(|| super::tasks::held_run(&facade, &run.run_id)) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    tracing::error!(
                        "whether agent run {} waits for its tree could not be read: {error}",
                        run.run_id
                    );
                    continue;
                }
            }
        }
        match quietly(|| take_over(factory, &facade, &run)) {
            Ok(true) => taken += 1,
            Ok(false) => {}
            Err(error) => tracing::error!("agent run {} could not be taken over: {error}", run.run_id),
        }
    }
    Ok(taken)
}

fn take_over(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, run: &RunRow) -> Result<bool, Error> {
    let engine = engine(factory);
    let Some(generation) = claim_generation(facade, &run.run_id, engine.node(), lease_millis(factory))? else {
        return Ok(false);
    };
    let mut sink = EventSink::new(factory, facade, &run.run_id, &run.user_id);
    sink.hold_at(Some(generation));
    if run.cancel_requested {
        super::transition(
            facade,
            &mut sink,
            &run.run_id,
            RunState::Canceled,
            &Change::reason("canceled"),
        )?;
        return Ok(true);
    }
    // a lease that lapsed counts as an attempt only once the run had started
    let attempt = if run.lease_owner.is_some() {
        run.attempt + 1
    } else {
        run.attempt.max(1)
    };
    if attempt > super::MAX_ATTEMPTS {
        super::transition(
            facade,
            &mut sink,
            &run.run_id,
            RunState::Failed,
            &Change::failed(
                "recovery_exhausted",
                &format!(
                    "the run was taken over {} times and stopped each time",
                    super::MAX_ATTEMPTS - 1
                ),
            ),
        )?;
        return Ok(true);
    }
    super::in_tx(facade, || {
        facade
            .find(RUN)?
            .eq("agentRunId", Value::string(&run.run_id))
            .for_update(true)
            .disable_authz()
            .update_all([("attempt".to_string(), Value::I64(attempt))])
    })?;
    tracing::info!(
        "agent run {} is taken over by {} (attempt {attempt}; its lease of {} lapsed)",
        run.run_id,
        engine.node(),
        run.lease_owner.as_deref().unwrap_or("no one")
    );
    engine.claimed(&run.run_id, generation);
    if let Err(error) = super::pool::submit(factory, &run.run_id) {
        tracing::error!(
            "agent run {} could not be queued after its takeover: {error}",
            run.run_id
        );
        release(facade, &run.run_id, engine.node())?;
        engine.forget(&run.run_id);
        return Ok(false);
    }
    Ok(true)
}

/// End every paused run whose `pauseExpireDate` has passed: Failed `pause_expired`, as the state table has it, the
/// question it waited on expired, and its approval expired (in the transition, [`crate::approval::expire_for_run`]);
/// a hand-off that expired is abandoned instead and the run resumes with that, and a plan that was not decided is kept
/// and its run Completed ([`crate::tools::plan::wait_ended`]). At most [`SWEEP_MAX`] a call, the
/// longest expired first. Each run is handled on its own. Out: the runs handled.
///
/// # Errors
///
/// Returns an error when the runs cannot be read.
pub fn expire_pauses(factory: &Arc<ExecutionContextFactory>) -> Result<usize, Error> {
    let facade = facade_of(factory)?;
    let paused: Vec<RunRow> = quietly(|| -> Result<Vec<RunRow>, Error> {
        Ok(facade
            .find(RUN)?
            .condition(Condition::is_in(
                "statusId",
                vec![
                    Value::string(RunState::InputRequired.status_id()),
                    Value::string(RunState::AuthRequired.status_id()),
                ],
            ))
            .condition(Condition::less("pauseExpireDate", stamp(now_millis())))
            .order_by("pauseExpireDate", false)
            .order_by("agentRunId", false)
            .limit(SWEEP_MAX)
            .disable_authz()
            .list()?
            .values()
            .iter()
            .map(RunRow::of)
            .collect())
    })?;
    let mut ended = 0;
    for run in paused {
        // a hand-off that expired is the user leaving it: the run goes on with that, it does not fail
        if run.pause_kind == Some(crate::tools::PauseKind::Handoff) {
            match quietly(|| crate::approval::handoff::abandon_paused(factory, &facade, &run, "expired")) {
                Ok(true) => {
                    ended += 1;
                    continue;
                }
                // no open watch: the run ends as for any expired pause
                Ok(false) => {}
                Err(error) => {
                    tracing::error!(
                        "the hand-off of agent run {} could not be ended at its expiry: {error}",
                        run.run_id
                    );
                    continue;
                }
            }
        }
        // a plan outlives its wait: it is kept, and the run ends by saying so
        match quietly(|| crate::tools::plan::wait_ended(factory, &facade, &run)) {
            Ok(true) => {
                ended += 1;
                continue;
            }
            Ok(false) => {}
            Err(error) => {
                tracing::error!(
                    "the plan of agent run {} could not be kept at its expiry: {error}",
                    run.run_id
                );
                continue;
            }
        }
        let expired = quietly(|| -> Result<(), Error> {
            let mut sink = EventSink::new(factory, &facade, &run.run_id, &run.user_id);
            super::in_tx(&facade, || {
                if let Some(question_id) = &run.pause_ref {
                    facade
                        .find(super::QUESTION)?
                        .eq("questionId", Value::string(question_id))
                        .eq("agentRunId", Value::string(&run.run_id))
                        .eq("statusId", Value::string("AgqOpen"))
                        .for_update(true)
                        .disable_authz()
                        .update_all([("statusId".to_string(), Value::string("AgqExpired"))])?;
                }
                super::transition(
                    &facade,
                    &mut sink,
                    &run.run_id,
                    RunState::Failed,
                    &Change::failed("pause_expired", "the run waited past its pause's expiry").unleased(),
                )
            })
        });
        match expired {
            Ok(()) => ended += 1,
            Err(error) => tracing::error!(
                "agent run {} could not be ended at its pause's expiry: {error}",
                run.run_id
            ),
        }
    }
    Ok(ended)
}
