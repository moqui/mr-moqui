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

//! Service jobs: the scheduler pass and the job run. A port of `ScheduledJobRunner` and
//! `ServiceCallJobImpl`.
//!
//! The pass reads `ServiceJob` rows, takes the `ServiceJobRunLock` row with a conditional write so
//! two instances cannot both run a job, creates the `ServiceJobRun` history row, and hands the run
//! to the service pool. It never runs the service body. A worker does, and records the outcome.
//! A job with `errorHistoryOnly` Y removes that row when the run succeeds. Java keeps every run.
//!
//! A pass finds which jobs may start before any query (dates, paused, a free slot, the cron's last occurrence), then
//! reads the lock rows of all of them in one query; only a due job has its repeat count and run history read
//! (plans/archive/High-Level-Review.md HL-020).
//!
//! A pass claims locks only for job workers that are idle, and a lock records the instance that
//! holds it. A lock whose lease lapsed ([`super::job_lease`]: the running instance renews it apart
//! from this thread), or whose instance is gone (not a live cluster member, or this instance with no
//! run of this process holding it), is taken over before `expireLockTime`, and a worker checks that
//! its run still holds the lock before it runs the service (`plans/archive/High-Level-Review.md` HL-026).
//!
//! A cron expression is read in the server zone `instance@default-time-zone` names ([`job_time_zone`], UTC in
//! MoquiDefaultConf), as Java's, whose start makes that zone the JVM default. The machine's zone is not used.
//! The pass still skips a job only when the previous occurrence is strictly before the last run, so
//! a last run at that occurrence still runs, as Java's `!lastSchedule.isBefore(lastRunDt)`.
//!
//! A fire-and-forget call, or the tx rules of a committed call that has no outbox row (tx-rollback
//! rules, a call outside the default group's transaction), that finds the pool queue full or stopping
//! is stored as a `ServiceJob` named with [`QUEUE_PREFIX`] and no cron expression, the call as JSON in
//! `queuedCall` ([`QueuedCall`]), so lists and maps keep their shape (HL-025). The pass submits it
//! when a slot is free. Success deletes it. A failure pauses it and keeps its history. Tx-commit rules are kept in the outbox, written
//! in the committing transaction ([`super::outbox`]); the pass runs a row still there after its
//! `nextAttemptDate`. Each source gets first choice on one pass out of three.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use moqui_db::sql::{insert, update, CompareOp, Condition};
use moqui_lib::object::{basic_convert, to_plain_string, Value};
use moqui_lib::sync::lock;

use super::call::{AsyncCall, CallOptions};
use super::job_lease::{LocalClaim, LocalRuns};
use super::pool::Shared;
use super::queued_authz::Caller;
use super::util::{field_text, now_stamp, reserve};
use crate::context::{Error, ExecutionContext, ExecutionContextFactory};
use crate::entity::{EntityFacade, EntityValue};
use crate::transaction::{TransactionAttribute, TransactionManager};
use crate::user::session::Narrowing;

/// Marks a `ServiceJob` that is a queued fire-and-forget call, not a scheduled job.
pub(crate) const QUEUE_PREFIX: &str = "ASYNC_QUEUE_";

pub(super) const SERVICE_JOB: &str = "moqui.service.job.ServiceJob";
pub(super) const JOB_PARAMETER: &str = "moqui.service.job.ServiceJobParameter";
const JOB_RUN: &str = "moqui.service.job.ServiceJobRun";
const JOB_LOCK: &str = "moqui.service.job.ServiceJobRunLock";
const DEFAULT_EXPIRE_MINUTES: i64 = 1440;
const DEFAULT_RETRY_MINUTES: i64 = 5;
const DEFAULT_JOB_TIMEOUT_SECONDS: u64 = 1800;
const TEXT_LIMIT: usize = 4000;

/// A job run in progress on this thread: its `jobRunId` and `jobName`.
type CurrentJobRun = Option<(String, String)>;

thread_local! {
    /// The `ServiceJobRun` whose service is running on this thread, while it runs.
    static CURRENT_JOB_RUN: std::cell::RefCell<CurrentJobRun> = const { std::cell::RefCell::new(None) };
}

/// Puts back the job run that was current before, when dropped.
struct JobRunScope(CurrentJobRun);

impl JobRunScope {
    fn enter(job_run_id: &str, job_name: &str) -> Self {
        Self(CURRENT_JOB_RUN.with(|slot| slot.replace(Some((job_run_id.to_string(), job_name.to_string())))))
    }
}

impl Drop for JobRunScope {
    fn drop(&mut self) {
        let previous = self.0.take();
        CURRENT_JOB_RUN.with(|slot| *slot.borrow_mut() = previous);
    }
}

/// The `jobRunId` of the `ServiceJobRun` whose service is running on this thread: set while a job's service is called,
/// so a service can tell it runs as a job (an ETL run records it on its `EtlRun`). None outside a job.
#[must_use]
pub fn current_job_run_id() -> Option<String> {
    CURRENT_JOB_RUN.with(|slot| slot.borrow().as_ref().map(|(run_id, _)| run_id.clone()))
}

/// Run `body` as the service of the job run `job_run_id` of `job_name` would run, for [`current_job_run_id`] and
/// [`current_job_name`]: for a test that makes more than one call in one job's context.
#[doc(hidden)]
pub fn in_job_run<T>(job_run_id: &str, job_name: &str, body: impl FnOnce() -> T) -> T {
    let _job_run = JobRunScope::enter(job_run_id, job_name);
    body()
}

/// The `jobName` of the ServiceJob whose service is running on this thread, as [`current_job_run_id`].
#[must_use]
pub fn current_job_name() -> Option<String> {
    CURRENT_JOB_RUN.with(|slot| slot.borrow().as_ref().map(|(_, job_name)| job_name.clone()))
}

/// The time zone a ServiceJob cron expression is read in: the server zone `instance@default-time-zone` names
/// ([`crate::l10n::server_time_zone`]), as Java's start makes it the JVM default its cron reads. Not the machine's.
pub fn job_time_zone() -> jiff::tz::TimeZone {
    crate::l10n::server_time_zone()
}

/// A job handed to a worker.
pub(crate) struct JobRun {
    job_name: String,
    service_name: String,
    parameters: BTreeMap<String, Value>,
    timeout: Duration,
    /// The run's scripts end when it is out ([`crate::script::DeadlineGuard`]), whatever the service's transaction
    /// attribute; `None` when the job says `noTimeLimit` (plans/archive/High-Level-Review.md HL-035).
    script_limit: Option<Duration>,
    job_run_id: String,
    /// The lock's `lastRunTime` before this run, restored when the run fails.
    last_run_time: Value,
    delete_when_done: bool,
    caller: Caller,
    /// `ServiceJob.topic`: a notification of this topic is sent when the run ends.
    topic: Option<String>,
    description: Option<String>,
    /// `ServiceJob.errorHistoryOnly`: a success deletes its `ServiceJobRun`.
    error_history_only: bool,
    /// The job has a schedule, so a run that fails is retried by a later one: its operation's rollback is `retry`.
    retries: bool,
    /// A queued run of tx rules: the rules of `service_name` run, with `parameters` and these results.
    rules: Option<QueuedRules>,
    /// The person who started this run was asked for a recent sign-in and had one
    /// ([`super::recent_auth::check_job_start`]), so its service does not ask again.
    confirmed: bool,
    /// The lock this run claimed, which the worker checks it still holds before it runs. None for an explicit run.
    claim: Option<LocalClaim>,
    factory: Arc<ExecutionContextFactory>,
}

/// This instance's id, which a lock it claims records: the cluster member id, else the instance id telemetry names.
pub(super) fn own_instance(factory: &ExecutionContextFactory) -> String {
    crate::cluster::instance_id(factory).unwrap_or_else(|| crate::drain::instance_id(factory))
}

/// The instance holding `lock_row` for `run_id` when that instance is gone: another member whose heartbeat is outside
/// the liveness window (or that has no member row), or this instance when no run of this process holds it (it was left
/// by an earlier process). None while the holder may still be running it, and for a lock that names no instance.
fn gone_owner(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    lock_row: &EntityValue,
    run_id: &str,
) -> Option<String> {
    let owner = field_text(lock_row, "leaseOwner");
    if owner.is_empty() {
        return None;
    }
    if owner == own_instance(factory) {
        let local = factory
            .extension_if_present::<LocalRuns>()
            .is_some_and(|runs| runs.contains(run_id));
        return (!local).then_some(owner);
    }
    match crate::cluster::is_live_member(factory, facade, &owner) {
        Ok(true) => None,
        Ok(false) => Some(owner),
        Err(err) => {
            tracing::warn!(instance = %owner, error = %err, "could not read whether a job lock's holder is live");
            None
        }
    }
}

impl JobRun {
    /// The factory the run belongs to.
    pub(crate) fn factory(&self) -> &Arc<ExecutionContextFactory> {
        &self.factory
    }

    pub(crate) fn job_name(&self) -> &str {
        &self.job_name
    }
}

/// What one pass did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PassReport {
    pub jobs_run: usize,
    pub jobs_active: usize,
    pub jobs_paused: usize,
    /// Jobs not checked for readiness because no execution slot was left: their lock and history are not read.
    pub jobs_not_checked: usize,
    /// Jobs that could not be checked or started; each is logged and the pass goes on.
    pub jobs_failed: usize,
    /// Runs of tx-commit rules from the outbox handed to a job worker (HL-025).
    pub outbox_runs: usize,
}

/// One scheduler pass for the pool's factory. Errors are logged, so a bad pass never ends the thread.
pub(crate) fn run_scheduled(shared: &Shared) -> PassReport {
    let Some(factory) = shared.factory() else {
        return PassReport::default();
    };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        pass(shared, &factory)
    }));
    let report = match outcome {
        Ok(Ok(report)) => report,
        Ok(Err(err)) => {
            tracing::error!(error = %err, "scheduled job pass failed");
            PassReport::default()
        }
        Err(_) => {
            tracing::error!("scheduled job pass panicked");
            PassReport::default()
        }
    };
    // As Java's `ScheduledJobRunner`, a pass that failed is still counted. A pass fails only before it looks at a job.
    shared.note_pass(&report);
    report
}

fn pass(shared: &Shared, factory: &Arc<ExecutionContextFactory>) -> Result<PassReport, Error> {
    let mut report = PassReport::default();
    let Some(facade) = factory.entity() else {
        return Ok(report);
    };
    let mut slots = shared.job_slots();
    let now = jiff::Timestamp::now();
    let now_stamp = timestamp_value(now.as_millisecond());
    let plan = LockPlan::new(&facade)?;
    let clock = DbClock::default();

    // Rotate the first slot among cron, outbox and queued calls. An empty source yields immediately.
    let turn = lock(&shared.runner).execute_count;
    let recovery_first = (turn % 3 == 1 || slots >= 3) && slots > 0;
    if recovery_first {
        match super::outbox::replay(shared, factory, &facade, 1) {
            Ok(1) => {
                slots -= 1;
                report.outbox_runs = 1;
            }
            Ok(_) => {}
            Err(err) => tracing::error!(error = %err, "could not read the tx rules waiting in the outbox"),
        }
    }
    let jobs = discover(&facade, scan_limit(slots))?;
    let (queued, mut jobs): (Vec<_>, Vec<_>) = jobs
        .into_iter()
        .partition(|job| field_text(job, "jobName").starts_with(QUEUE_PREFIX));
    jobs.extend(by_caller(queued, turn / 3));
    // First, with no query: the jobs that can run now, each scheduled one with its cron's last occurrence. A job whose
    // schedule names nothing before now, or whose pattern does not parse, costs no query (plans/archive/High-Level-Review.md
    // HL-020).
    let mut candidates = Vec::new();
    let held = shared.schedules_held.load(std::sync::atomic::Ordering::Relaxed);
    for job in &jobs {
        let job_name = field_text(job, "jobName");
        let queued = job_name.starts_with(QUEUE_PREFIX);
        let cron_text = field_text(job, "cronExpression");
        if !queued && (held || cron_text.is_empty()) {
            continue;
        }
        if !within_dates(job, now.as_millisecond()) {
            continue;
        }
        if !paused_ok(job) {
            report.jobs_paused += 1;
            continue;
        }
        // With no slot left nothing more can start, so the lock and history queries are not made: under a saturated
        // queue they would cost a query per queued call on every pass (HL-020). Jobs come in priority order, so those
        // left are the lower ones, checked on a later pass.
        if slots <= 0 {
            report.jobs_not_checked += 1;
            continue;
        }
        // As in Java's `ScheduledJobRunner`, a job that cannot be checked or started is logged and the pass goes on
        // with the next job.
        let occurrence = if queued {
            None
        } else {
            match last_occurrence(&cron_text, now) {
                Ok(Some(at)) => Some(at),
                // A schedule with nothing before now has not come due yet.
                Ok(None) => {
                    report.jobs_active += 1;
                    continue;
                }
                Err(err) => {
                    tracing::error!(job = %job_name, cron = %cron_text, error = %err, "Error checking scheduled job, skipping it");
                    report.jobs_failed += 1;
                    continue;
                }
            }
        };
        candidates.push(Candidate {
            job,
            job_name,
            queued,
            occurrence,
        });
    }
    // Then the lock rows of all of them in one read, so a job that is not due, or whose lock is held, costs no query of
    // its own; the run history and the repeat count are read only for a job that is due.
    let locks = read_locks(&facade, candidates.iter().map(|candidate| candidate.job_name.as_str()))?;
    // Within each source and priority, the job that ran least recently goes first (one never run first of all): with
    // fewer slots than due jobs, the first jobs by name would otherwise take every pass's slots, and a job later in the
    // name order that is due as often (every minute) would never run.
    candidates.sort_by_key(|candidate| {
        (
            candidate.queued != (turn % 3 == 2),
            number(candidate.job, "priority").map_or((1, 0), |priority| (0, priority)),
            locks
                .get(&candidate.job_name)
                .and_then(|lock| lock.get("lastRunTime"))
                .and_then(millis_of)
                .unwrap_or(i64::MIN),
        )
    });
    for candidate in &candidates {
        if slots <= 0 {
            report.jobs_not_checked += 1;
            continue;
        }
        let job_name = &candidate.job_name;
        // a worker would hold it back for its own job's runs: its lock is not claimed, so it stays due
        if shared.job_at_its_share(job_name) {
            report.jobs_active += 1;
            continue;
        }
        let ready = match readiness(
            factory,
            &facade,
            &clock,
            candidate,
            locks.get(job_name),
            now,
            &now_stamp,
        ) {
            Ok(Due::Ready(ready)) => ready,
            Ok(Due::Exhausted) => continue,
            Ok(Due::NotNow) => {
                report.jobs_active += 1;
                continue;
            }
            Err(err) => {
                tracing::error!(job = %job_name, error = %err, "Error checking scheduled job, skipping it");
                report.jobs_failed += 1;
                continue;
            }
        };
        report.jobs_active += 1;
        match dispatch(
            shared,
            factory,
            &facade,
            &plan,
            &clock,
            candidate.job,
            ready,
            &now_stamp,
        ) {
            Ok(true) => {
                report.jobs_run += 1;
                slots -= 1;
            }
            Ok(false) => {}
            Err(err) => {
                tracing::error!(job = %job_name, error = %err, "Error starting scheduled job, skipping it");
                report.jobs_failed += 1;
            }
        }
    }
    // Then the tx-commit rules left in the outbox, with the slots the jobs left (HL-025).
    if !recovery_first || report.outbox_runs > 0 {
        match super::outbox::replay(shared, factory, &facade, slots) {
            Ok(queued) => report.outbox_runs += queued,
            Err(err) => tracing::error!(error = %err, "could not read the tx rules waiting in the outbox"),
        }
    }
    Ok(report)
}

/// The database's time, read once a pass when a lease is checked or claimed (HL-026).
#[derive(Default)]
struct DbClock(std::cell::OnceCell<i64>);

impl DbClock {
    fn now(&self, facade: &EntityFacade) -> i64 {
        *self.0.get_or_init(|| crate::cluster::db_now(facade))
    }
}

/// A job a pass may start, found before any query: its row, name, whether it is a queued call, and for a scheduled job
/// the last time at or before now that its cron names, in epoch milliseconds.
struct Candidate<'a> {
    job: &'a EntityValue,
    job_name: String,
    queued: bool,
    occurrence: Option<i64>,
}

/// The last time at or before `now` that `cron_text` names, in epoch milliseconds: None when it names none yet.
pub(super) fn last_occurrence(cron_text: &str, now: jiff::Timestamp) -> Result<Option<i64>, Error> {
    let cron = super::schedule::cached_cron(cron_text)?;
    Ok(cron
        .last_at_or_before(&now.to_zoned_datetime(job_time_zone()))
        .map(|at| at.timestamp().as_millisecond()))
}

/// The most job names one lock read names, so its `IN` list stays well under every database's bind limit.
const LOCK_READ_CHUNK: usize = 500;

/// The lock rows of the jobs `names`, by job name: one query for each [`LOCK_READ_CHUNK`] names, none for no name.
fn read_locks<'a>(
    facade: &EntityFacade,
    names: impl Iterator<Item = &'a str>,
) -> Result<HashMap<String, EntityValue>, Error> {
    let names: Vec<Value> = names.map(Value::string).collect();
    let mut locks = HashMap::new();
    for chunk in names.chunks(LOCK_READ_CHUNK) {
        let rows = facade
            .find(JOB_LOCK)?
            .condition(Condition::is_in("jobName", chunk.to_vec()))
            .list()?;
        for row in rows.into_values() {
            locks.insert(field_text(&row, "jobName"), row);
        }
    }
    Ok(locks)
}

/// Look just beyond a full batch for another caller. No free capacity means no queued-call query.
pub(super) fn scan_limit(slots: i64) -> i64 {
    if slots > 0 {
        slots.saturating_add(8)
    } else {
        0
    }
}

/// Interleave callers in a bounded window. Keep each caller's order and rotate the first caller
/// across rounds, including on nodes with a single job worker. Authorization still comes from the stored call.
pub(super) fn by_caller(rows: Vec<EntityValue>, round: u64) -> Vec<EntityValue> {
    if rows.len() < 2 {
        return rows;
    }
    let mut queues = indexmap::IndexMap::<String, Vec<EntityValue>>::new();
    for row in rows {
        let outbox_id = field_text(&row, "serviceOutboxId");
        let id = if outbox_id.is_empty() {
            field_text(&row, "jobName")
        } else {
            format!("outbox:{outbox_id}")
        };
        let caller = QueuedCall::read(&id, &field_text(&row, "serviceName"), &field_text(&row, "queuedCall"))
            .ok()
            .and_then(|call| call.caller.user_name)
            .unwrap_or_default();
        queues.entry(caller).or_default().push(row);
    }
    let mut groups: Vec<_> = queues.into_values().collect();
    let offset = usize::try_from(round).unwrap_or_default() % groups.len();
    groups.rotate_left(offset);
    let mut ordered: Vec<_> = groups
        .into_iter()
        .flat_map(|group| group.into_iter().enumerate())
        .collect();
    ordered.sort_by_key(|(position, _)| *position);
    ordered.into_iter().map(|(_, row)| row).collect()
}

/// The jobs a pass looks at, in priority order: every scheduled job (one with a cron expression), and the queued calls
/// the free slots can take, read a bounded number at a time (plans/archive/High-Level-Review.md HL-026): a full queue can leave
/// many `ASYNC_QUEUE_` rows, which a later pass reads when slots are free. Priority is lower first, a job with none after
/// every job with one, then by name: the same on every database (an `ORDER BY` puts nulls first on some and last on
/// others).
pub(crate) fn discover(facade: &EntityFacade, slots: i64) -> Result<Vec<EntityValue>, Error> {
    let mut jobs: Vec<EntityValue> = facade
        .find(SERVICE_JOB)?
        .condition(Condition::is_not_null("cronExpression"))
        .list()?
        .into_values();
    jobs.retain(|job| !field_text(job, "jobName").starts_with(QUEUE_PREFIX));
    let mut wanted = usize::try_from(slots).unwrap_or(0);
    let pattern = Value::string(format!("{QUEUE_PREFIX}%"));
    // Those with a priority first, then those with none.
    for (with_priority, field) in [(true, "priority"), (false, "jobName")] {
        if wanted == 0 {
            break;
        }
        let priority = if with_priority {
            Condition::is_not_null("priority")
        } else {
            Condition::is_null("priority")
        };
        // A paused queued call does not take a slot: it would hold its place at the head of the queue on every pass
        // and the calls after it would never run.
        let queued = facade
            .find(SERVICE_JOB)?
            .condition(Condition::like("jobName", pattern.clone()))
            .condition(Condition::or(vec![
                Condition::is_null("paused"),
                Condition::equals("paused", Value::string("N")),
            ]))
            .condition(priority)
            .order_by(field, false)
            .order_by("jobName", false)
            .limit(i64::try_from(wanted).unwrap_or(i64::MAX))
            .list()?
            .into_values();
        wanted = wanted.saturating_sub(queued.len());
        jobs.extend(
            queued
                .into_iter()
                .filter(|job| field_text(job, "jobName").starts_with(QUEUE_PREFIX)),
        );
    }
    jobs.sort_by(|left, right| {
        let key = |job: &EntityValue| {
            (
                number(job, "priority").map_or((1, 0), |priority| (0, priority)),
                field_text(job, "jobName"),
            )
        };
        key(left).cmp(&key(right))
    });
    Ok(jobs)
}

/// What the lock row allows this pass to do for a job that is otherwise due.
struct Ready {
    expect: Expect,
    last_run_time: Value,
    /// Monotonic lease generation to write on claim (`Lease.tla`).
    generation: i64,
    /// The run whose lock is taken over because its instance is gone.
    reclaimed: Option<String>,
}

/// What [`readiness`] found for a job.
enum Due {
    /// Start it, as the lock row allows.
    Ready(Ready),
    /// Not due, running, or failed too recently.
    NotNow,
    /// It has run its `repeatCount` and is paused now.
    Exhausted,
}

/// Whether `candidate` starts now, from its lock row (`lock`, read by the pass). A scheduled job whose last occurrence
/// is before its last run is not due, which needs no query; only a due job has its repeat count and run history read.
fn readiness(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    clock: &DbClock,
    candidate: &Candidate,
    lock: Option<&EntityValue>,
    now: jiff::Timestamp,
    now_stamp: &Value,
) -> Result<Due, Error> {
    let (job, job_name) = (candidate.job, candidate.job_name.as_str());
    let last_run_time = lock
        .and_then(|lock| lock.get("lastRunTime").cloned())
        .unwrap_or(Value::Null);
    let last_run_ms = millis_of(&last_run_time);
    // lastRunTime is when the last run was claimed, while it runs and after: an occurrence up to then was that run's, and
    // one that came while it ran is due once it ends, late and once however many there were, as Java has it.
    if let Some(occurrence) = candidate.occurrence {
        if last_run_ms.is_some_and(|last_run| occurrence <= last_run) {
            return Ok(Due::NotNow);
        }
    }
    let mut expect = Expect::Absent;
    let mut reclaimed = None;
    if let Some(lock) = lock {
        let run_id = field_text(lock, "jobRunId");
        expect = if run_id.is_empty() {
            Expect::Free
        } else {
            Expect::Run(run_id)
        };
        if let Expect::Run(run_id) = &expect {
            match takeover(factory, facade, clock, job, lock, run_id, now) {
                Some(Takeover::Expired) => {}
                Some(Takeover::Reclaim) => reclaimed = Some(run_id.clone()),
                None => {
                    tracing::info!(job = job_name, run = %run_id, "lock held, not running");
                    return Ok(Due::NotNow);
                }
            }
        }
    }
    if !candidate.queued && repeat_exhausted(facade, job, job_name, lock, now_stamp)? {
        return Ok(Due::Exhausted);
    }
    if candidate.occurrence.is_some() {
        // After an error, wait the minimum retry time.
        let runs = facade
            .find(JOB_RUN)?
            .eq("jobName", Value::string(job_name))
            .order_by("startTime", true)
            .limit(1)
            .list()?;
        if let Some(last) = runs.values().first().filter(|run| field_text(run, "hasError") == "Y") {
            let stamp = millis_of(last.get("endTime").unwrap_or(&Value::Null))
                .or_else(|| millis_of(last.get("startTime").unwrap_or(&Value::Null)));
            let retry = number(job, "minRetryTime").unwrap_or(DEFAULT_RETRY_MINUTES);
            if let Some(stamp) = stamp {
                // A success that was not kept (`errorHistoryOnly`) started after this error, and so is lastRunTime: the old
                // error row does not delay the next occurrence. An error restores lastRunTime to the time before
                // it, which is before the error, so the delay still holds until minRetryTime has passed.
                let ran_since = last_run_ms.is_some_and(|last_run| last_run >= stamp);
                if !ran_since && stamp > now.as_millisecond().saturating_sub(retry.saturating_mul(60_000)) {
                    tracing::info!(job = job_name, "not retrying after an error yet");
                    return Ok(Due::NotNow);
                }
            }
        }
    }
    let generation = lock
        .and_then(|lock| number(lock, "leaseGeneration"))
        .unwrap_or(0)
        .saturating_add(1);
    Ok(Due::Ready(Ready {
        expect,
        last_run_time,
        generation,
        reclaimed,
    }))
}

/// Why a held lock may be taken over now.
enum Takeover {
    /// It is older than the job's `expireLockTime`: it is ignored.
    Expired,
    /// Its lease lapsed or its instance is gone: its run is ended as taken over.
    Reclaim,
}

/// Whether the lock row `lock` of `job`, held by `run_id`, may be taken over now. None while its holder may still be
/// running it.
fn takeover(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    clock: &DbClock,
    job: &EntityValue,
    lock: &EntityValue,
    run_id: &str,
    now: jiff::Timestamp,
) -> Option<Takeover> {
    let job_name = field_text(job, "jobName");
    let last_run_ms = lock.get("lastRunTime").and_then(millis_of);
    // `expireLockTime` stays the upper bound; a lock whose lease lapsed, or whose instance is gone, is taken over
    // sooner (HL-026). A run id with no time has nothing to say the lock is old, so only a gone instance frees it; a
    // lock with no lease only a gone instance or its expiry.
    let expire = number(job, "expireLockTime").unwrap_or(DEFAULT_EXPIRE_MINUTES);
    let expired =
        last_run_ms.is_some_and(|last| last < now.as_millisecond().saturating_sub(expire.saturating_mul(60_000)));
    let lease = lock.get("leaseExpireDate").and_then(millis_of);
    if expired {
        tracing::warn!(job = %job_name, run = %run_id, "lock expired, ignoring it");
        Some(Takeover::Expired)
    } else if lease.is_some_and(|lease| lease < clock.now(facade)) {
        tracing::warn!(job = %job_name, run = %run_id, instance = %field_text(lock, "leaseOwner"), "lock lease lapsed, taking the lock over");
        Some(Takeover::Reclaim)
    } else if let Some(owner) = gone_owner(factory, facade, lock, run_id) {
        tracing::warn!(job = %job_name, run = %run_id, instance = %owner, "lock holder is gone, taking the lock over");
        Some(Takeover::Reclaim)
    } else {
        None
    }
}

/// End the run whose lock was taken over because its instance stopped, or stopped renewing its lease.
fn end_taken_over(facade: &EntityFacade, run_id: &str, now_stamp: &Value) {
    record(
        facade,
        run_id,
        &[
            ("endTime", now_stamp.clone()),
            ("hasError", Value::string("Y")),
            (
                "errors",
                Value::string(
                    "Its server instance stopped, or stopped renewing its lease, before it ended; the job's lock was taken over",
                ),
            ),
        ],
    );
}

#[allow(clippy::too_many_arguments)]
fn dispatch(
    shared: &Shared,
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    plan: &LockPlan,
    clock: &DbClock,
    job: &EntityValue,
    ready: Ready,
    now_stamp: &Value,
) -> Result<bool, Error> {
    let Some(slot) = shared.reserve_job_slot() else {
        return Ok(false);
    };
    let job_name = field_text(job, "jobName");
    let history_on_error = error_history_only(job);
    let run_id = create_run(facade, &job_name, None, &BTreeMap::new())?;
    // Counted as this process's before the claim, so a pass never takes it for one an earlier process left.
    let claim = LocalClaim::with_generation(factory, &run_id, ready.generation);
    let lease = super::job_lease::stamp(
        clock
            .now(facade)
            .saturating_add(super::job_lease::lease_millis(factory)),
    );
    if !plan.claim(
        &job_name,
        &run_id,
        now_stamp,
        &lease,
        ready.generation,
        &ready.expect,
        &own_instance(factory),
    )? {
        // Another instance took it. Its run row would only confuse the history.
        delete_run(facade, &run_id);
        return Ok(false);
    }
    super::job_lease::start_keeper(factory);
    if let Some(old) = &ready.reclaimed {
        end_taken_over(facade, old, now_stamp);
    }
    // Before the worker is queued, so the count includes this row. A call that does not read keeps the row as a failed
    // start, which counts too; a run the queue has no room for is taken off again. A claim that lost the race returned
    // above and does not count.
    let counted = history_on_error && count_started(facade, &job_name);
    let last_run_time = ready.last_run_time;
    let queued = job_name.starts_with(QUEUE_PREFIX);
    let stored_call = field_text(job, "queuedCall");
    // a stored call that does not read never will: the job is paused below, not tried again on every pass
    let mut unreadable = false;
    let submitted = if queued {
        QueuedCall::read(&job_name, &field_text(job, "serviceName"), &stored_call)
            .inspect_err(|_| unreadable = true)
            .map(|call| (call.parameters, call.caller, call.rules))
    } else {
        job_parameters(facade, &job_name).map(|parameters| (parameters, Caller::default(), None))
    };
    let submitted = submitted.and_then(|(parameters, caller, rules)| {
        let run = JobRun {
            job_name: job_name.clone(),
            service_name: field_text(job, "serviceName"),
            parameters,
            timeout: job_timeout(job),
            script_limit: script_limit(job),
            job_run_id: run_id.clone(),
            last_run_time: last_run_time.clone(),
            delete_when_done: queued,
            caller,
            topic: Some(field_text(job, "topic")).filter(|topic| !topic.is_empty()),
            description: Some(field_text(job, "description")).filter(|text| !text.is_empty()),
            error_history_only: history_on_error,
            retries: !queued && !field_text(job, "cronExpression").is_empty(),
            rules,
            confirmed: false,
            claim: Some(claim),
            factory: Arc::clone(factory),
        };
        if slot.submit(super::pool::JobWork::Run(Box::new(run))) {
            Ok(true)
        } else if lock(&shared.state).stop {
            Err(Error::new("the service job pool stopped"))
        } else {
            Ok(false)
        }
    });
    if let Ok(false) = submitted {
        // the queue filled since the pass looked: the job is due still, for a later pass or another member
        tracing::info!(job = %job_name, run = %run_id, "no room in the service job queue; the job waits for a later pass");
        // while the lock is this run's still: a member that claims the job next finds the count right
        if counted {
            take_back_count(facade, &job_name);
        }
        if let Err(err) = plan.release(&job_name, &run_id, Some(&last_run_time)) {
            tracing::warn!(job = %job_name, run = %run_id, error = %err, "could not clear the job lock");
        }
        delete_run(facade, &run_id);
        return Ok(false);
    }
    if let Err(err) = submitted {
        // As Java's `ScheduledJobRunner`, a run that could not be started is a failed run: the lock is cleared and
        // keeps the claim's run time, and the run row records the error.
        tracing::error!(job = %job_name, run = %run_id, error = %err, "Error running scheduled job");
        if let Err(err) = plan.release(&job_name, &run_id, None) {
            tracing::warn!(job = %job_name, run = %run_id, error = %err, "could not clear the job lock");
        }
        record(
            facade,
            &run_id,
            &[
                ("hasError", Value::string("Y")),
                ("errors", Value::string(err.to_string())),
                ("startTime", now_stamp.clone()),
                ("endTime", now_stamp.clone()),
            ],
        );
        if unreadable {
            pause_unreadable(facade, &job_name);
        }
        return Ok(true);
    }
    tracing::info!(job = %job_name, run = %run_id, "submitted job");
    Ok(true)
}

/// A call stored as a queued job (`ServiceJob.queuedCall`) because the service queue was full or stopping: a
/// fire-and-forget call, or the tx rules of a call that committed. The parameters and results keep their lists and
/// maps, as JSON (HL-025).
pub(crate) struct QueuedCall {
    pub(crate) service: String,
    pub(crate) parameters: BTreeMap<String, Value>,
    pub(crate) caller: Caller,
    pub(crate) rules: Option<QueuedRules>,
}

/// The phase and results of queued tx rules, and the authorization they run under.
#[derive(Clone, Debug)]
pub(crate) struct QueuedRules {
    pub(crate) when: String,
    pub(crate) results: Option<BTreeMap<String, Value>>,
    pub(crate) authz: crate::user::RegisteredAuthz,
}

fn json_map(map: &BTreeMap<String, Value>) -> serde_json::Value {
    moqui_lib::json::to_json(&Value::Map(
        map.iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    ))
}

fn map_json(json: Option<&serde_json::Value>) -> Option<BTreeMap<String, Value>> {
    match moqui_lib::json::from_json(json?) {
        Value::Map(entries) => Some(entries.into_iter().collect()),
        _ => None,
    }
}

/// The phase, results and authorization of tx rules, as [`call_json`] writes them.
struct RulesPart<'a> {
    when: &'a str,
    results: Option<&'a BTreeMap<String, Value>>,
    authz: &'a crate::user::RegisteredAuthz,
}

/// A queued call as the JSON `queuedCall` holds: [`QueuedCall::to_json`], and the outbox's rows ([`rules_json`]).
fn call_json(parameters: &BTreeMap<String, Value>, caller: &Caller, rules: Option<RulesPart<'_>>) -> String {
    let mut root = serde_json::Map::new();
    root.insert("parameters".into(), json_map(parameters));
    match &caller.proof {
        Some(proof) => root.insert("authority".into(), serde_json::json!(proof)),
        None if caller.install => root.insert("system".into(), "install".into()),
        None => root.insert("system".into(), true.into()),
    };
    if let Some(user_name) = caller.user_name.as_deref() {
        root.insert("userName".into(), user_name.into());
    }
    if let Some(origin) = &caller.origin {
        // an origin that carries only a narrowing, or only a mesh mark, keeps no agent
        if !origin.agent_id.is_empty() {
            root.insert("agentId".into(), origin.agent_id.clone().into());
        }
        // a command over a mesh: its stored work runs marked too (plans/archive/Chat-Mesh.md §4.6)
        if let Some(mesh) = &origin.mesh_session {
            root.insert("meshSession".into(), mesh.clone().into());
        }
        if let Some(run_id) = &origin.run_id {
            root.insert("agentRunId".into(), run_id.clone().into());
        }
        if let Some(withheld) = &origin.withheld {
            root.insert("agentWithheld".into(), withheld_json(withheld));
        }
        if let Some(scope) = &origin.floor_scope {
            root.insert("agentFloorScope".into(), scope.clone().into());
        }
    }
    if !caller.narrowed.is_empty() {
        let narrowed = caller.narrowed.iter().map(|(user_id, narrowing)| {
            let (withheld, floor_scope) = narrowing.carried();
            serde_json::json!({
                "userId": user_id,
                "withheld": withheld.map(|withheld| withheld_json(withheld)),
                "floorScope": floor_scope,
            })
        });
        root.insert("narrowedCallers".into(), narrowed.collect::<Vec<_>>().into());
    }
    if let Some(rules) = rules {
        root.insert("when".into(), rules.when.into());
        if let Some(results) = rules.results {
            root.insert("results".into(), json_map(results));
        }
        root.insert("authz".into(), rules.authz.to_json());
    }
    serde_json::Value::Object(root).to_string()
}

/// The agent run's narrowing as a queued call keeps it (`agentWithheld`), read back by [`withheld_from_json`].
fn withheld_json(withheld: &crate::user::withhold::Withheld) -> serde_json::Value {
    serde_json::json!({
        "permissions": withheld.permissions,
        "artifactGroups": withheld.artifact_groups,
        "tools": withheld.tools,
    })
}

/// The narrowing [`withheld_json`] wrote: none when `agentWithheld` is missing. One that is there but malformed (not an
/// object, a list that is not a list of ids) is an error, so the call is refused rather than run with more authority
/// than its caller had.
fn withheld_from_json(json: Option<&serde_json::Value>) -> Result<Option<Arc<crate::user::withhold::Withheld>>, Error> {
    let Some(json) = json else {
        return Ok(None);
    };
    let malformed = || Error::new(format!("queued call has a malformed agentWithheld: {json}"));
    if !json.is_object() {
        return Err(malformed());
    }
    let ids = |name: &str| -> Result<std::collections::BTreeSet<String>, Error> {
        let Some(list) = json.get(name) else {
            return Ok(std::collections::BTreeSet::new());
        };
        let list = list.as_array().ok_or_else(malformed)?;
        list.iter()
            .map(|id| id.as_str().map(str::to_string).ok_or_else(malformed))
            .collect()
    };
    let withheld = crate::user::withhold::Withheld {
        permissions: ids("permissions")?,
        artifact_groups: ids("artifactGroups")?,
        tools: ids("tools")?,
    };
    Ok((!withheld.is_empty()).then(|| Arc::new(withheld)))
}

/// The users before the caller and their narrowing as [`call_json`] wrote them (`narrowedCallers`): none when missing.
/// One that does not read is an error, as for [`withheld_from_json`].
fn narrowed_from_json(json: Option<&serde_json::Value>) -> Result<Vec<(String, Narrowing)>, Error> {
    let Some(json) = json else {
        return Ok(Vec::new());
    };
    let malformed = || Error::new(format!("queued call has malformed narrowedCallers: {json}"));
    let given = |entry: &serde_json::Value, name: &str| entry.get(name).filter(|value| !value.is_null()).cloned();
    let text = |value: serde_json::Value| value.as_str().filter(|text| !text.is_empty()).map(str::to_string);
    json.as_array()
        .ok_or_else(malformed)?
        .iter()
        .map(|entry| {
            let user_id = given(entry, "userId").and_then(text).ok_or_else(malformed)?;
            let withheld = withheld_from_json(given(entry, "withheld").as_ref())?;
            let floor_scope = given(entry, "floorScope")
                .map(|scope| text(scope).ok_or_else(malformed))
                .transpose()?;
            Ok((user_id, Narrowing::of(withheld, floor_scope)))
        })
        .collect()
}

/// The tx rules and their caller, as a queued call's JSON, which
/// [`QueuedCall::parse`] reads back (the outbox's `queuedCall`, HL-025).
pub(crate) fn rules_json(rules: &super::pool::TxRules) -> String {
    let part = RulesPart {
        when: &rules.when,
        results: rules.results.as_ref(),
        authz: &rules.authz,
    };
    call_json(&rules.parameters, &rules.caller, Some(part))
}

impl QueuedCall {
    fn to_json(&self) -> String {
        let rules = self.rules.as_ref().map(|rules| RulesPart {
            when: &rules.when,
            results: rules.results.as_ref(),
            authz: &rules.authz,
        });
        call_json(&self.parameters, &self.caller, rules)
    }

    /// Verify the stored envelope before parsing identity or running any part of the call.
    pub(crate) fn read(id: &str, service: &str, text: &str) -> Result<Self, Error> {
        Self::parse(&super::queued_authz::verify(id, service, text)?)
    }

    /// The call stored in `text`. The service is the job's `serviceName`, so it is left empty here.
    fn parse(text: &str) -> Result<Self, Error> {
        let json: serde_json::Value =
            serde_json::from_str(text).map_err(|err| Error::new(format!("queued call is not JSON: {err}")))?;
        let field = |name: &str| json.get(name).and_then(serde_json::Value::as_str).map(str::to_string);
        let withheld = withheld_from_json(json.get("agentWithheld")).inspect_err(|err| {
            tracing::error!(error = %err, "a queued call's narrowing does not read; the call is refused");
        })?;
        let narrowed = narrowed_from_json(json.get("narrowedCallers")).inspect_err(|err| {
            tracing::error!(error = %err, "a queued call's narrowing does not read; the call is refused");
        })?;
        for key in ["agentFloorScope", "userName", "when"] {
            if json.get(key).is_some() && field(key).is_none_or(|value| value.is_empty()) {
                return Err(Error::new(format!("invalid queued {key}")));
            }
        }
        let floor_scope = field("agentFloorScope");
        let agent = field("agentId");
        let origin =
            (agent.is_some() || withheld.is_some() || floor_scope.is_some()).then(|| crate::context::AgentOrigin {
                mesh_session: None,
                agent_id: agent.unwrap_or_default(),
                run_id: field("agentRunId"),
                withheld,
                floor_scope,
            });
        let origin = with_mesh(origin, field("meshSession"));
        let user_name = field("userName");
        // Legacy calls without trusted identity metadata cannot be re-authorized. Leave them paused for inspection.
        let (proof, install) = match (json.get("authority"), json.get("system")) {
            (Some(proof), None) => (
                Some(serde_json::from_value(proof.clone()).map_err(|_| Error::new("invalid queued authority"))?),
                false,
            ),
            (None, Some(serde_json::Value::String(kind)))
                if kind == "install" && user_name.is_none() && origin.is_none() && narrowed.is_empty() =>
            {
                (None, true)
            }
            (None, Some(serde_json::Value::Bool(true))) if user_name.is_none() => (None, false),
            _ => return Err(Error::new("missing or ambiguous queued authority")),
        };
        Ok(Self {
            service: String::new(),
            parameters: map_json(json.get("parameters")).ok_or_else(|| Error::new("invalid queued parameters"))?,
            caller: Caller {
                user_name,
                origin,
                narrowed,
                proof,
                install,
            },
            rules: field("when").map(|when| QueuedRules {
                when,
                results: map_json(json.get("results")),
                authz: crate::user::RegisteredAuthz::from_json(json.get("authz")),
            }),
        })
    }
}

/// The last words of a parameter name that holds a secret, as a call names it (`newPassword`, `clientSecret`,
/// `privateKey`, `apiKey`, `passphrase`): a queued or scheduled call's parameters are stored in the database, in clear,
/// so such a one is refused (plans/archive/Sealed-Secrets.md §3.10).
const SECRET_PARAMETER_ENDINGS: &[&str] = &["password", "secret", "privatekey", "apikey", "passphrase", "cryptpass"];

/// Whether `name` is the name of a parameter that holds a secret ([`SECRET_PARAMETER_ENDINGS`]).
pub(crate) fn secret_parameter_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace(['_', '-'], "");
    SECRET_PARAMETER_ENDINGS.iter().any(|ending| name.ends_with(ending))
}

/// Refuse a stored call whose parameters give a value under a secret's name ([`secret_parameter_name`]): it would be
/// kept in the database in clear, in `ServiceJobRun.parameters` or a queued job's parameter rows. An empty one is let
/// through.
fn refuse_secret_named(what: &str, parameters: &BTreeMap<String, Value>) -> Result<(), Error> {
    match secret_named(parameters) {
        Some(name) => Err(Error::new(format!(
            "{what}: the parameter {name} holds a secret, which is never stored in a queued or scheduled call \
             (plans/archive/Sealed-Secrets.md §3.10); pass a reference to where the secret is kept instead"
        ))),
        None => Ok(()),
    }
}

/// The first of `parameters` that gives a value under a secret's name ([`secret_parameter_name`]).
pub(super) fn secret_named(parameters: &BTreeMap<String, Value>) -> Option<&str> {
    parameters
        .iter()
        .find(|(name, value)| {
            let empty = match value {
                Value::Null => true,
                Value::String(text) => text.is_empty(),
                _ => false,
            };
            !empty && secret_parameter_name(name)
        })
        .map(|(name, _)| name.as_str())
}

/// Store a call the pool queue had no room for, or did not run before it stopped, as a queued job with its caller.
/// The pass will submit it.
pub(crate) fn persist_queued(factory: &Arc<ExecutionContextFactory>, call: &QueuedCall) -> Result<(), Error> {
    // the framework's own bookkeeping of a queued call: a command over a mesh keeps its mark in the stored row
    let _framework = super::mesh_admin::FrameworkWrites::enter(super::mesh_admin::QUEUE_ENTITIES);
    let what = format!("queued call of {}", call.service);
    crate::vault_hooks::refuse_leased(&what, &call.parameters).map_err(Error::from)?;
    refuse_secret_named(&what, &call.parameters)?;
    if let Some(results) = call.rules.as_ref().and_then(|rules| rules.results.as_ref()) {
        crate::vault_hooks::refuse_leased(&what, results).map_err(Error::from)?;
        refuse_secret_named(&what, results)?;
    }
    let facade = factory
        .entity()
        .ok_or_else(|| Error::new("service worker queue is full and there is no database to queue in"))?;
    // A sequence number makes the name unique without inserting anything.
    let mut numbered = facade.make_value(JOB_RUN)?;
    numbered.set_sequenced_id_primary(&facade)?;
    let id = field_text(&numbered, "jobRunId");
    let name = format!("{QUEUE_PREFIX}{id}");
    let description = match &call.rules {
        Some(rules) => format!("Queued {} rules of {}", rules.when, call.service),
        None => format!("Queued call of {}", call.service),
    };
    let _authz = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let tx = facade.transactions_for(SERVICE_JOB)?;
    tx.run(TransactionAttribute::UseOrBegin, None, || {
        let mut job = facade.make_value(SERVICE_JOB)?;
        job.set("jobName", Value::string(&name));
        job.set("description", Value::string(&description));
        job.set("serviceName", Value::string(&call.service));
        job.set("paused", Value::string("N"));
        // Queued calls go after the jobs people scheduled.
        job.set("priority", Value::I32(9));
        job.set(
            "queuedCall",
            Value::string(super::queued_authz::sign(&name, &call.service, call.to_json())?),
        );
        job.create(&facade)?;
        Ok(())
    })?;
    Ok(())
}

/// Run a named job now, outside its schedule. Returns the run id.
///
/// Its run row is written in the caller's transaction when there is one (a transition's, a service's), and the run is
/// handed to a worker once that transaction commits: a worker that took it before would write the run's start to a
/// row it cannot see yet, and the run would end with no start, which the run lists leave out. A rollback takes the row
/// and the run both. Outside a transaction it is handed over at once.
///
/// # Errors
///
/// Returns an error when there is no such job, the pool is full (at once; at a commit, a full pool removes the run row
/// and logs it), or a row cannot be written.
pub fn run_job_now(job_name: &str, extra: &BTreeMap<String, Value>) -> Result<String, Error> {
    start_now(job_name, extra, false)
}

/// [`run_job_now`], with the job's `ServiceJobRunLock` taken as a scheduled run takes it, so neither the schedule nor
/// another locked run starts the job beside this one. The lock is claimed in the transaction that writes the run row,
/// and the run releases it when it ends, as a scheduled run does. A lock that expired, whose lease lapsed, whose
/// instance is gone, or that names a run that ended is taken over.
///
/// # Errors
///
/// As [`run_job_now`], and when another run holds the job's lock: nothing is started then.
pub fn run_job_now_locked(job_name: &str, extra: &BTreeMap<String, Value>) -> Result<String, Error> {
    start_now(job_name, extra, true)
}

fn start_now(job_name: &str, extra: &BTreeMap<String, Value>, locked: bool) -> Result<String, Error> {
    let factory = super::pool::capture_factory()?;
    let facade = factory
        .entity()
        .ok_or_else(|| Error::new("no entity facade is installed"))?;
    // a worker runs it on another thread, outside the fence, the sim and the hold of proposed code that asked for it
    crate::entity::fence::check_effect(crate::entity::fence::Effect::AsyncCall, job_name)?;
    moqui_lib::proposal::refuse(&format!("The job {job_name}")).map_err(Error::new)?;
    if facade.sim_active() {
        return Err(Error::new(format!(
            "The job {job_name} is not run from a sim: its run would be real"
        )));
    }
    let job = facade
        .find(SERVICE_JOB)?
        .eq("jobName", Value::string(job_name))
        .one()?
        .ok_or_else(|| Error::new(format!("No ServiceJob record found for jobName {job_name}")))?;
    let mut parameters = job_parameters(&facade, job_name)?;
    parameters.extend(extra.clone());
    // a value leased from a vault is never a job's stored parameter (Vault-Instances §3.7)
    crate::vault_hooks::refuse_leased(&format!("job {job_name}"), &parameters).map_err(Error::from)?;
    refuse_secret_named(&format!("job {job_name}"), &parameters)?;
    let history_on_error = error_history_only(&job);
    let user_id = crate::user::current_user_id()?;
    if job_name.starts_with(QUEUE_PREFIX) {
        return Err(Error::new("A queued call can run only as its original caller"));
    }
    let service_name = field_text(&job, "serviceName");
    let mut confirmed = false;
    let caller =
        if user_id.is_some() || !ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false) {
            let AsyncCall::Run(call) = super::call::prepare_async(&service_name, &parameters)? else {
                return Err(Error::new(format!("The job {job_name} failed input validation")));
            };
            confirmed = super::recent_auth::check_job_start(&call.name, &call.parameters)?;
            parameters = call.parameters;
            call.caller
        } else {
            Caller {
                origin: super::pool::current_origin(),
                narrowed: ExecutionContext::with_current(super::queued_authz::narrowed_before).unwrap_or_default(),
                ..Caller::default()
            }
        };
    // before a lock is claimed, so no failure past the claim leaves it held
    let tx = facade.transactions_for(JOB_RUN)?;
    let (run_id, claim, last_run_time) = if locked {
        let taken = take_lock_now(&factory, &facade, &job, user_id, &parameters)?;
        (taken.run_id, Some(taken.claim), taken.last_run_time)
    } else {
        (create_run(&facade, job_name, user_id, &parameters)?, None, Value::Null)
    };
    // the lock's run time from before this run, given back when the run does not start
    let held = claim.as_ref().map(|_| last_run_time.clone());
    // Before the run is queued. An inline run can finish, and remove a success row, at the next drain. A run that is not
    // queued is taken off again (`not_started`).
    let counted = history_on_error && count_started(&facade, job_name);
    let pools = factory.service_pools();
    let shared = pools.shared.clone();
    let run = JobRun {
        job_name: job_name.to_string(),
        service_name,
        parameters,
        timeout: job_timeout(&job),
        script_limit: script_limit(&job),
        job_run_id: run_id.clone(),
        last_run_time,
        delete_when_done: false,
        caller,
        topic: Some(field_text(&job, "topic")).filter(|topic| !topic.is_empty()),
        description: Some(field_text(&job, "description")).filter(|text| !text.is_empty()),
        error_history_only: history_on_error,
        retries: !field_text(&job, "cronExpression").is_empty(),
        rules: None,
        confirmed,
        claim,
        factory: Arc::clone(&factory),
    };
    // The inline executor runs it at the next drain point.
    let run = match pools.submit_inline_job(Box::new(run)) {
        Ok(()) => return Ok(run_id),
        Err(run) => *run,
    };
    let Some(shared) = shared else {
        not_started(&facade, job_name, &run_id, held.as_ref(), counted);
        return Err(Error::new("service worker pool is not running"));
    };
    let run = if tx.in_transaction() {
        // queued at the commit of the transaction that holds the run row ([`run_job_now`]'s note)
        let pending = Arc::new(std::sync::Mutex::new(Some(run)));
        let at_commit = Arc::clone(&pending);
        let (hook_run_id, hook_job) = (run_id.clone(), job_name.to_string());
        let hook_factory = Arc::clone(&factory);
        let hook_shared = Arc::clone(&shared);
        let hook_held = held.clone();
        let hooked = tx.on_commit(move || {
            let Some(run) = lock(&at_commit).take() else {
                return;
            };
            if hook_shared.submit_job(run) {
                return;
            }
            tracing::error!(job = %hook_job, run = %hook_run_id, "the service job did not start: the service worker queue is full");
            if let Some(facade) = hook_factory.entity() {
                not_started(&facade, &hook_job, &hook_run_id, hook_held.as_ref(), counted);
            }
        });
        match hooked {
            Ok(()) => return Ok(run_id),
            Err(err) if held.is_some() => {
                // Its claim is not committed yet: a worker would find the lock not this run's and drop the run, and the
                // lock would stay held. It is given back, with the run row, and the run refused.
                drop(lock(&pending).take());
                not_started(&facade, job_name, &run_id, held.as_ref(), counted);
                return Err(Error::new(format!(
                    "could not wait for the commit to start the locked service job {job_name}: {err}"
                )));
            }
            Err(err) => {
                tracing::warn!(job = %job_name, error = %err, "could not wait for the commit to start a service job; it starts now");
                lock(&pending)
                    .take()
                    .ok_or_else(|| Error::new("the service job run was taken"))?
            }
        }
    } else {
        run
    };
    if !shared.submit_job(run) {
        not_started(&facade, job_name, &run_id, held.as_ref(), counted);
        return Err(Error::new("service worker queue is full"));
    }
    Ok(run_id)
}

/// A locked run's claim, from [`take_lock_now`].
struct Taken {
    run_id: String,
    claim: LocalClaim,
    /// The lock's `lastRunTime` before the claim.
    last_run_time: Value,
}

/// Write a run row of `job` and claim the job's lock for it, both in one transaction (the caller's when there is one).
/// Refused when another run holds the lock.
fn take_lock_now(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    job: &EntityValue,
    user_id: Option<String>,
    parameters: &BTreeMap<String, Value>,
) -> Result<Taken, Error> {
    let job_name = field_text(job, "jobName");
    let plan = LockPlan::new(facade)?;
    let clock = DbClock::default();
    let now = jiff::Timestamp::now();
    let now_stamp = timestamp_value(now.as_millisecond());
    let held_by = |run_id: &str| {
        Error::new(format!(
            "The job {job_name} is running (run {run_id}): a run that takes its lock is not started beside it"
        ))
    };
    let lock_row = facade.find(JOB_LOCK)?.eq("jobName", Value::string(&job_name)).one()?;
    let mut last_run_time = lock_row
        .as_ref()
        .and_then(|row| row.get("lastRunTime").cloned())
        .unwrap_or(Value::Null);
    let mut generation = lock_row
        .as_ref()
        .and_then(|row| number(row, "leaseGeneration"))
        .unwrap_or(0)
        .saturating_add(1);
    let mut reclaimed = None;
    let expect = match &lock_row {
        None => {
            // A lock row first, on its own: the claim below is then an update, which in the caller's transaction waits
            // for another claim of the row rather than failing on a duplicate key. A row another call inserted first
            // is as good.
            plan.insert_free(&job_name)?;
            Expect::Free
        }
        Some(row) => {
            let holder = field_text(row, "jobRunId");
            if holder.is_empty() {
                Expect::Free
            } else if run_ended(facade, &holder)? {
                // its release did not land: nobody's
                Expect::Run(holder)
            } else {
                match takeover(factory, facade, &clock, job, row, &holder, now) {
                    Some(Takeover::Expired) => Expect::Run(holder),
                    Some(Takeover::Reclaim) => {
                        reclaimed = Some(holder.clone());
                        Expect::Run(holder)
                    }
                    None => return Err(held_by(&holder)),
                }
            }
        }
    };
    let tx = facade.transactions_for(JOB_RUN)?;
    let claimed = tx.run(TransactionAttribute::UseOrBegin, None, || {
        let run_id = create_run(facade, &job_name, user_id.clone(), parameters)?;
        // Counted as this process's before the claim, so a pass never takes it for one an earlier process left.
        let mut claim = LocalClaim::with_generation(factory, &run_id, generation);
        let lease = super::job_lease::stamp(
            clock
                .now(facade)
                .saturating_add(super::job_lease::lease_millis(factory)),
        );
        match claim_or_free(
            &plan,
            facade,
            &job_name,
            &run_id,
            &now_stamp,
            &lease,
            &mut generation,
            &expect,
            &own_instance(factory),
            &mut last_run_time,
        )? {
            NowClaim::Held => {
                delete_run(facade, &run_id);
                Ok(None)
            }
            how => {
                claim.set_generation(generation);
                Ok(Some((run_id, claim, how)))
            }
        }
    })?;
    let Some((run_id, claim, how)) = claimed else {
        let holder = facade
            .find(JOB_LOCK)?
            .eq("jobName", Value::string(&job_name))
            .one()?
            .map(|row| field_text(&row, "jobRunId"))
            .filter(|holder| !holder.is_empty());
        return Err(match holder {
            Some(holder) => held_by(&holder),
            None => Error::new(format!(
                "Another run of the job {job_name} took its lock first: a run that takes its lock is not started beside it"
            )),
        });
    };
    super::job_lease::start_keeper(factory);
    // a holder that let the lock go itself ended as it does; only one taken over is ended here
    if let (Some(old), NowClaim::AsRead) = (&reclaimed, how) {
        end_taken_over(facade, old, &now_stamp);
    }
    Ok(Taken {
        run_id,
        claim,
        last_run_time,
    })
}

/// How [`claim_or_free`] went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NowClaim {
    /// Taken as the lock was read.
    AsRead,
    /// The holder read let the lock go before the claim (its run ended): taken as a free lock.
    Freed,
    /// Another run holds it.
    Held,
}

/// [`LockPlan::claim_in_transaction`] for a run started now. A claim over a holder (`expect` [`Expect::Run`]) that
/// updates nothing is tried once more as a free lock: the holder may have ended and released it since it was read.
/// Then `last_run_time` becomes the run time that holder's release set, read before the claim replaces it, so a run
/// that does not start gives that one back rather than the older one read first.
#[allow(clippy::too_many_arguments)]
fn claim_or_free(
    plan: &LockPlan,
    facade: &EntityFacade,
    job: &str,
    run_id: &str,
    now: &Value,
    lease: &Value,
    generation: &mut i64,
    expect: &Expect,
    instance: &str,
    last_run_time: &mut Value,
) -> Result<NowClaim, Error> {
    if plan.claim_in_transaction(job, run_id, now, lease, *generation, expect, instance)? {
        return Ok(NowClaim::AsRead);
    }
    if !matches!(expect, Expect::Run(_)) {
        return Ok(NowClaim::Held);
    }
    let released_row = facade.find(JOB_LOCK)?.eq("jobName", Value::string(job)).one()?;
    let released = released_row
        .as_ref()
        .and_then(|row| row.get("lastRunTime").cloned())
        .unwrap_or(Value::Null);
    let next_gen = released_row
        .as_ref()
        .and_then(|row| number(row, "leaseGeneration"))
        .unwrap_or(0)
        .saturating_add(1);
    if plan.claim_in_transaction(job, run_id, now, lease, next_gen, &Expect::Free, instance)? {
        *generation = next_gen;
        *last_run_time = released;
        return Ok(NowClaim::Freed);
    }
    Ok(NowClaim::Held)
}

/// Whether the run `run_id` has ended or its row is gone.
fn run_ended(facade: &EntityFacade, run_id: &str) -> Result<bool, Error> {
    let run = facade.find(JOB_RUN)?.eq("jobRunId", Value::string(run_id)).one()?;
    Ok(run.is_none_or(|run| run.get("endTime").is_some_and(|end| !end.is_null())))
}

/// A run that was not handed to a worker: its count, when it was `counted`, and its lock, when it took one (`held`, the
/// run time from before), go back and its row is removed.
fn not_started(facade: &EntityFacade, job_name: &str, run_id: &str, held: Option<&Value>, counted: bool) {
    if counted {
        take_back_count(facade, job_name);
    }
    if let Some(last_run) = held {
        let released = LockPlan::new(facade).and_then(|plan| plan.release_in_transaction(job_name, run_id, last_run));
        if let Err(err) = released {
            tracing::warn!(job = %job_name, run = %run_id, error = %err, "could not clear the job lock");
        }
    }
    delete_run(facade, run_id);
}

/// Send the ServiceJobError notification. A failure is logged and does not change the job row.
#[cfg(test)]
pub(crate) fn send_job_error_notification(job_name: &str, job_run_id: &str, errors: &str) {
    send_job_error_to(job_name, job_run_id, errors, &[], indexmap::IndexMap::default());
}

fn send_job_error_to(
    job_name: &str,
    job_run_id: &str,
    errors: &str,
    user_ids: &[String],
    extra: moqui_lib::object::ValueMap,
) {
    if let Err(err) = crate::notify::service_job_error(job_name, job_run_id, errors, user_ids, extra) {
        tracing::warn!(
            job = %job_name,
            run = %job_run_id,
            error = %err,
            "could not send the service job error notification"
        );
    }
}

/// The worker side: run the service and record what happened.
///
/// A run that unwinds is still ended, by [`RunEnd`]: the lock goes back with the previous run time and the run is
/// recorded with an error, so the job does not wait out `expireLockTime`.
pub(crate) fn run_job(job: JobRun) {
    let factory = Arc::clone(&job.factory);
    let telemetry = crate::telemetry::for_factory(&factory);
    let mut span = telemetry.start_span(&job.job_name, crate::telemetry::SpanKind::Internal, None);
    span.set_attribute("moqui.job.root", Value::Bool(true));
    span.set_attribute("moqui.job.name", Value::string(&job.job_name));
    span.set_attribute("moqui.job.run.id", Value::string(&job.job_run_id));
    let trace_context = span.context();
    let _trace = crate::telemetry::attach(trace_context.clone());
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let Some(facade) = factory.entity() else {
        return;
    };
    // The run waited for a worker since its lock was claimed; an instance that took the lock over meanwhile runs the
    // job (HL-026). The lock is not this run's to release, nor a queued call's row to delete.
    if job.claim.is_some() && !holds_lock(&facade, &job) {
        tracing::warn!(job = %job.job_name, run = %job.job_run_id, "could not confirm a live job claim before execution");
        // The lock may still reference this run. Let the next claimant settle its abandoned history.
        return;
    }
    let end = RunEnd {
        facade: &facade,
        job: &job,
        telemetry: &telemetry,
        done: false,
    };
    // From here the keeper checks the run still holds its lock, and ends its scripts when it lost it or ran past its
    // timeout (HL-026). After `end`, so a run that unwinds stops being started before its end is written.
    let running = job
        .claim
        .as_ref()
        .map(|claim| claim.start(&job.job_name, job.script_limit));
    // The thread's name is this port's (`moqui-job-0`, not Java's `MoquiJob-1`), an accepted difference (P7b-16).
    let thread = std::thread::current().name().unwrap_or("").to_string();
    let (host_address, host_name) = crate::context::identity::server_address();
    record(
        &facade,
        &job.job_run_id,
        &[
            (
                "traceId",
                trace_context
                    .as_ref()
                    .map_or(Value::Null, |context| Value::string(context.trace_id.to_string())),
            ),
            ("hostAddress", Value::string(host_address)),
            ("hostName", Value::string(host_name)),
            ("instanceId", Value::string(own_instance(&factory))),
            ("runThread", Value::string(thread)),
            ("startTime", now_stamp()),
        ],
    );
    let mut parameters = job.parameters.clone();
    if !job.last_run_time.is_null() {
        parameters.insert("lastRunTime".to_string(), job.last_run_time.clone());
    }
    let options = CallOptions {
        timeout: Some(job.timeout),
        operation_retry: job.retries,
        // the service a job row names, run with authorization off: an entity-auto one is refused where a generic write
        // is (plans/archive/Security-Review-Medium.md SEC-TLS-85). A queued call the service queue spilled into a row
        // (persist_queued, QUEUE_PREFIX) is the framework's own call, as it was before it was queued.
        generic: !job.job_name.starts_with(QUEUE_PREFIX),
        ..CallOptions::default()
    };
    // The job's time bounds its scripts even when the service begins no transaction; a transaction inside keeps the
    // earlier of the two.
    let _deadline = crate::script::DeadlineGuard::new(job.script_limit);
    let _job_run = JobRunScope::enter(&job.job_run_id, &job.job_name);
    let _confirmed = super::recent_auth::StartConfirmed::enter(job.confirmed);
    // the run's own heap peak, whatever the worker thread ran before
    let heap_peak = crate::script::HeapPeak::begin();
    let started = std::time::Instant::now();
    let called = match &job.rules {
        Some(rules) => {
            let mut rules = super::pool::TxRules {
                caller: job.caller.clone(),
                service: job.service_name.clone(),
                when: rules.when.clone(),
                parameters: job.parameters.clone(),
                results: rules.results.clone(),
                // Under the authorization of the call that registered them, not the job's disabled authorization.
                authz: rules.authz.clone(),
                only: None,
            };
            super::call::run_tx_rules(&factory, &mut rules, None).map(|()| BTreeMap::new())
        }
        None => job.caller.invoke(&context, &job.service_name, &parameters, options),
    };
    let heap_peak = heap_peak.finish();
    let elapsed = started.elapsed();
    let results = match called {
        Ok(results) => results,
        Err(err) => {
            tracing::error!(job = %job.job_name, error = %err, "error in service job call");
            context.message().add_caught(&err);
            BTreeMap::new()
        }
    };
    let has_results = !results.is_empty();
    let (has_error, messages, errors, first_error) = {
        let messages = context.message();
        (
            !messages.errors().is_empty(),
            clip(&messages.messages().join("\n"), has_results),
            clip(&messages.errors().join("\n"), has_results),
            messages.errors().first().cloned(),
        )
    };
    let result_values: moqui_lib::object::ValueMap = results.into_iter().collect();
    let results = serde_json::to_string(&moqui_lib::json::to_json(&Value::Map(result_values.clone()))).ok();
    drop(running);
    end.finish(&RunOutcome {
        has_error,
        results,
        result_values,
        messages,
        errors,
    });
    let outcome = if has_error { "error" } else { "success" };
    count_job_run(&telemetry, outcome);
    record_heap_peak(&telemetry, &mut span, &job, outcome, elapsed, heap_peak);
    // The job's first error, so its error group is the failure's, not one group for every failed job.
    if let Some(error) = first_error {
        span.set_error(&error);
    }
    span.finish();
}

/// `moqui.job.runs` by outcome: success, error, or panic.
fn count_job_run(telemetry: &crate::telemetry::Telemetry, outcome: &str) {
    let mut attributes = crate::entity::document::Document::default();
    attributes.insert("outcome".into(), Value::string(outcome));
    telemetry.add_counter("moqui.job.runs", 1, attributes);
}

/// The setting naming a file that gets a JSON line per job run with its script heap peak ([`record_heap_peak`]).
const SCRIPT_STATS_FILE: &str = "MOQUI_SCRIPT_STATS_FILE";

/// A job run's script heap peak (`peak`, the reserved bytes of the thread's script runtime from the call's start to its
/// end; None when no script ran): `moqui.script.heap_peak_bytes` on its span, `moqui.script.heap_peak` by job name
/// (a queued call as its prefix, so each call is not a series), and a JSON line in `MOQUI_SCRIPT_STATS_FILE` when set.
fn record_heap_peak(
    telemetry: &crate::telemetry::Telemetry,
    span: &mut crate::telemetry::Span,
    job: &JobRun,
    outcome: &str,
    elapsed: std::time::Duration,
    peak: Option<usize>,
) {
    let bytes = peak.map(|bytes| u64::try_from(bytes).unwrap_or(u64::MAX));
    if let Some(bytes) = bytes {
        span.set_attribute(
            "moqui.script.heap_peak_bytes",
            Value::I64(i64::try_from(bytes).unwrap_or(i64::MAX)),
        );
        let mut attributes = crate::entity::document::Document::default();
        attributes.insert(
            "moqui.job.name".into(),
            Value::string(heap_peak_job_label(&job.job_name)),
        );
        telemetry.record_bytes("moqui.script.heap_peak", bytes, attributes);
    }
    let path = moqui_lib::env::get_prop_or_env(SCRIPT_STATS_FILE);
    if !path.is_empty() {
        let line = heap_peak_line(&job.job_name, &job.job_run_id, outcome, elapsed, bytes);
        append_stats_line(std::path::Path::new(&path), &line);
    }
}

/// The `moqui.job.name` of a job's heap peak: its name, or [`QUEUE_PREFIX`] alone for a queued call.
fn heap_peak_job_label(job_name: &str) -> &str {
    if job_name.starts_with(QUEUE_PREFIX) {
        QUEUE_PREFIX.trim_end_matches('_')
    } else {
        job_name
    }
}

/// A job run's line in `MOQUI_SCRIPT_STATS_FILE`: `{"job","runId","outcome","ms","heapPeak"}`, the peak null when no
/// script ran.
fn heap_peak_line(
    job_name: &str,
    run_id: &str,
    outcome: &str,
    elapsed: std::time::Duration,
    heap_peak: Option<u64>,
) -> String {
    serde_json::json!({
        "job": job_name,
        "runId": run_id,
        "outcome": outcome,
        "ms": u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
        "heapPeak": heap_peak,
    })
    .to_string()
}

/// Append `line` and a newline to `path` in one write, so the lines of runs on other workers do not mix; a failure is
/// logged and the run goes on.
fn append_stats_line(path: &std::path::Path, line: &str) {
    use std::io::Write as _;
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _held = moqui_lib::sync::lock(&WRITE);
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(format!("{line}\n").as_bytes()));
    if let Err(err) = written {
        tracing::warn!(file = %path.display(), error = %err, "could not append a job run's script stats");
    }
}

/// What a job run produced, for [`finish_run`].
struct RunOutcome {
    has_error: bool,
    /// The results as JSON.
    results: Option<String>,
    /// The results, for the notifications.
    result_values: moqui_lib::object::ValueMap,
    messages: String,
    errors: String,
}

/// Ends a job run on every path. [`run_job`] hands it the outcome; a run that unwinds first ends as failed.
struct RunEnd<'a> {
    facade: &'a EntityFacade,
    job: &'a JobRun,
    telemetry: &'a crate::telemetry::Telemetry,
    done: bool,
}

impl RunEnd<'_> {
    fn finish(mut self, outcome: &RunOutcome) {
        self.done = true;
        finish_run(self.facade, self.job, outcome);
    }
}

impl Drop for RunEnd<'_> {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        tracing::error!(job = %self.job.job_name, run = %self.job.job_run_id, "service job panicked");
        // The job's span records the panic as it unwinds.
        count_job_run(self.telemetry, "panic");
        let outcome = RunOutcome {
            has_error: true,
            results: None,
            result_values: indexmap::IndexMap::default(),
            messages: String::new(),
            errors: "The service job panicked".to_string(),
        };
        super::pool::cleanup_step("job run end", || finish_run(self.facade, self.job, &outcome));
    }
}

/// Release the lock, record the outcome and notify only after a queued call settles.
fn finish_run(facade: &EntityFacade, job: &JobRun, outcome: &RunOutcome) {
    // Frames the service left open are rolled back first, so the records below do not join them.
    super::pool::rollback_frames(facade);
    // The lock goes first: a failure restores the previous run time so the job is due again. A success keeps the time it
    // was claimed at, so that an occurrence that came while it ran is not taken for done, nor what was written meanwhile
    // for seen by a service that asks what is new since its `lastRunTime`.
    // Queued calls settle under their lock.
    if !job.delete_when_done {
        release_lock(facade, job, outcome.has_error.then_some(&job.last_run_time));
    }
    // `errorHistoryOnly`: a success is not history. The row existed so the lock could point at it and Job Detail
    // could open the active run; a success removes it. Java keeps every run. An error row stays, so the retry delay
    // and the job error screen still have it. The lock's lastRunTime, set by the claim, is what says the job ran.
    let forget_run = job.error_history_only && !outcome.has_error;
    let end_fields = [
        ("endTime", now_stamp()),
        ("results", outcome.results.clone().map_or(Value::Null, Value::String)),
        ("messages", Value::string(&outcome.messages)),
        ("hasError", Value::string(if outcome.has_error { "Y" } else { "N" })),
        (
            "errors",
            if outcome.has_error {
                Value::string(&outcome.errors)
            } else {
                Value::Null
            },
        ),
    ];
    // The run's end and a queued call's removal in one transaction-cache frame, one commit batch (plans/archive/TX-Cache.md
    // F2). Each is history or cleanup on its own: when the batch fails they are done one at a time, each failure logged.
    if let Err(err) = finish_records(facade, job, forget_run, outcome.has_error, &end_fields) {
        tracing::debug!(job = %job.job_name, run = %job.job_run_id, error = %err, "job run end batch failed; writing each");
        if job.delete_when_done {
            // Never delete another worker's claim or work after an uncertain commit.
            tracing::error!(job = %job.job_name, run = %job.job_run_id, error = %err, "queued job settlement failed");
            return;
        } else if forget_run {
            delete_run(facade, &job.job_run_id);
        } else {
            record(facade, &job.job_run_id, &end_fields);
        }
    }
    if outcome.has_error {
        tracing::warn!(job = %job.job_name, run = %job.job_run_id, errors = %outcome.errors, "service job ended with errors");
    }
    send_job_notifications(facade, job, outcome);
}

/// Java's job notifications: with a `topic`, a notification of that topic (`success`, or `danger` on an error), and on
/// an error a `ServiceJobError` notification. Both go to the user the job ran as and to each `ServiceJobUser` of the job
/// that does not turn notifications off. A failure is logged.
fn send_job_notifications(facade: &EntityFacade, job: &JobRun, outcome: &RunOutcome) {
    if job.topic.is_none() && !outcome.has_error {
        return;
    }
    let mut user_ids: Vec<String> = Vec::new();
    if let Some(user_id) = crate::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty())
    {
        user_ids.push(user_id);
    }
    let job_users = facade.find("moqui.service.job.ServiceJobUser").and_then(|find| {
        find.eq("jobName", Value::string(&job.job_name))
            .use_cache(true)
            .disable_authz()
            .list()
    });
    match job_users {
        Ok(rows) => {
            for row in rows.iter() {
                let user_id = field_text(row, "userId");
                if !user_id.is_empty() && field_text(row, "receiveNotifications") != "N" && !user_ids.contains(&user_id)
                {
                    user_ids.push(user_id);
                }
            }
        }
        Err(err) => tracing::warn!(job = %job.job_name, error = %err, "could not read the job's notification users"),
    }
    let mut run = indexmap::IndexMap::default();
    run.insert("jobName".to_string(), Value::string(&job.job_name));
    run.insert(
        "description".to_string(),
        job.description.clone().map_or(Value::Null, Value::String),
    );
    run.insert("jobRunId".to_string(), Value::string(&job.job_run_id));
    run.insert("endTime".to_string(), now_stamp());
    run.insert("messages".to_string(), Value::string(&outcome.messages));
    run.insert("hasError".to_string(), Value::Bool(outcome.has_error));
    run.insert("errors".to_string(), Value::string(&outcome.errors));
    let mut message = indexmap::IndexMap::default();
    message.insert("serviceCallRun".to_string(), Value::Map(run));
    message.insert(
        "parameters".to_string(),
        Value::Map(
            job.parameters
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
        ),
    );
    message.insert("results".to_string(), Value::Map(outcome.result_values.clone()));
    if let Some(topic) = &job.topic {
        let mut note = crate::notify::NotificationMessage::new();
        note.topic(topic)
            .notification_type(if outcome.has_error { "danger" } else { "success" })
            .message_map(message.clone())
            .user_ids(user_ids.iter().cloned());
        if let Err(err) = note.send() {
            tracing::warn!(job = %job.job_name, topic = %topic, error = %err, "could not send the job notification");
        }
    }
    if outcome.has_error {
        send_job_error_to(&job.job_name, &job.job_run_id, &outcome.errors, &user_ids, message);
    }
}

/// A run the pool dropped at shutdown before a worker took it. Its lock goes back with the previous run time and the
/// run is recorded as failed, so neither waits out the lock's expiry. A queued call stays, for the next start.
pub(crate) fn abandon(job: JobRun) {
    let factory = Arc::clone(&job.factory);
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let Some(facade) = factory.entity() else {
        return;
    };
    tracing::warn!(job = %job.job_name, run = %job.job_run_id, "service worker pool stopped before the job ran");
    release_lock(&facade, &job, Some(&job.last_run_time));
    record(
        &facade,
        &job.job_run_id,
        &[
            ("endTime", now_stamp()),
            ("hasError", Value::string("Y")),
            (
                "errors",
                Value::string("The service worker pool stopped before the job ran"),
            ),
        ],
    );
}

/// Refuse execution when the scheduler cannot confirm ownership.
fn holds_lock(facade: &EntityFacade, job: &JobRun) -> bool {
    let expected_gen = job.claim.as_ref().map_or(0, LocalClaim::generation);
    match super::job_lease::verify_lease(facade, &job.job_name, &job.job_run_id, None, expected_gen) {
        Ok(held) => held,
        Err(err) => {
            tracing::warn!(job = %job.job_name, run = %job.job_run_id, error = %err, "could not recheck the job lock");
            false
        }
    }
}

/// Clear this run's hold on the job lock and set `lastRunTime` to `last_run`; with none it stays when the run was claimed.
/// A failure is logged.
fn release_lock(facade: &EntityFacade, job: &JobRun, last_run: Option<&Value>) {
    if let Err(err) = LockPlan::new(facade).and_then(|plan| plan.release(&job.job_name, &job.job_run_id, last_run)) {
        tracing::warn!(job = %job.job_name, run = %job.job_run_id, error = %err, "could not clear the job lock");
    }
}

/// Settle a queued call under its current claim. Remove a success or pause a failure and retain its history.
fn finish_records(
    facade: &EntityFacade,
    job: &JobRun,
    forget_run: bool,
    failed: bool,
    end_fields: &[(&str, Value)],
) -> Result<(), Error> {
    // the framework's own bookkeeping of a queued call: a command over a mesh keeps its mark in the stored row
    let _framework = super::mesh_admin::FrameworkWrites::enter(super::mesh_admin::QUEUE_ENTITIES);
    let tx = facade.transactions_for(JOB_RUN)?;
    let mode = if job.delete_when_done {
        TransactionAttribute::ForceNew
    } else {
        TransactionAttribute::ForceCache
    };
    tx.run(mode, None, || {
        if job.delete_when_done {
            // The lock row refers to this run and to the job: it goes first, or the foreign keys refuse the deletes.
            let held = facade
                .find(JOB_LOCK)?
                .eq("jobName", Value::string(&job.job_name))
                .use_cache(false)
                .for_update(true)
                .one()?;
            let expected_gen = job.claim.as_ref().map_or(0, LocalClaim::generation);
            let Some(held) = held.filter(|row| {
                field_text(row, "jobRunId") == job.job_run_id
                    && (expected_gen <= 0 || number(row, "leaseGeneration") == Some(expected_gen))
            }) else {
                return Err(moqui_lib::error::Error::new("queued job lost its claim"));
            };
            if held
                .get("leaseExpireDate")
                .and_then(millis_of)
                .is_some_and(|expiry| expiry <= crate::cluster::db_now(facade))
            {
                return Err(moqui_lib::error::Error::new("queued job lease expired"));
            }
            if !failed {
                return delete_queued(facade, &job.job_name);
            }
            // Keep the job because the failed run references it. A paused call never consumes a due slot.
            held.delete(facade)?;
            let mut queued = facade.make_value(SERVICE_JOB)?;
            queued.set("jobName", Value::string(&job.job_name));
            queued.set("paused", Value::string("Y"));
            queued.update(facade)?;
        }
        let mut run = facade.make_value(JOB_RUN)?;
        run.set("jobRunId", Value::string(&job.job_run_id));
        if forget_run {
            run.delete(facade)?;
        } else {
            for (name, value) in end_fields {
                run.set(*name, value.clone());
            }
            run.update(facade)?;
        }
        Ok(())
    })?;
    Ok(())
}

/// Pause a queued job whose stored call does not read, as a job past its repeat count is paused: kept to look at, and
/// not submitted again.
fn pause_unreadable(facade: &EntityFacade, job_name: &str) {
    // the framework's own bookkeeping of a queued call: a command over a mesh keeps its mark in the stored row
    let _framework = super::mesh_admin::FrameworkWrites::enter(super::mesh_admin::QUEUE_ENTITIES);
    let outcome = (|| -> Result<(), Error> {
        let mut paused = facade.make_value(SERVICE_JOB)?;
        paused.set("jobName", Value::string(job_name));
        paused.set("paused", Value::string("Y"));
        paused.update(facade)?;
        Ok(())
    })();
    match outcome {
        Ok(()) => tracing::error!(job = job_name, "a queued call that does not read is paused"),
        Err(err) => tracing::error!(job = job_name, error = %err, "could not pause a queued call that does not read"),
    }
}

/// Delete a successful queued call inside the settlement transaction, in foreign key order.
pub(crate) fn delete_queued(facade: &EntityFacade, job_name: &str) -> Result<(), moqui_lib::error::Error> {
    for entity in [JOB_LOCK, JOB_RUN, JOB_PARAMETER, SERVICE_JOB] {
        facade
            .find(entity)?
            .eq("jobName", Value::string(job_name))
            .delete_all()?;
    }
    Ok(())
}

fn create_run(
    facade: &EntityFacade,
    job_name: &str,
    user_id: Option<String>,
    parameters: &BTreeMap<String, Value>,
) -> Result<String, Error> {
    let tx = facade.transactions_for(JOB_RUN)?;
    let id = tx.run(TransactionAttribute::UseOrBegin, None, || {
        let mut run = facade.make_value(JOB_RUN)?;
        run.set_sequenced_id_primary(facade)?;
        run.set("jobName", Value::string(job_name));
        if let Some(user_id) = user_id {
            run.set("userId", Value::string(user_id));
        }
        if !parameters.is_empty() {
            let json = moqui_lib::json::to_json(&Value::Map(
                parameters.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            ));
            run.set("parameters", Value::string(json.to_string()));
        }
        let id = field_text(&run, "jobRunId");
        run.create(facade)?;
        Ok(id)
    })?;
    Ok(id)
}

fn delete_run(facade: &EntityFacade, run_id: &str) {
    let outcome = (|| -> Result<(), Error> {
        if let Some(run) = facade.find(JOB_RUN)?.eq("jobRunId", Value::string(run_id)).one()? {
            run.delete(facade)?;
        }
        Ok(())
    })();
    if let Err(err) = outcome {
        tracing::warn!(run = run_id, error = %err, "could not remove an unused job run");
    }
}

/// Update fields of a run row. The run is history, so a failure is logged.
fn record(facade: &EntityFacade, run_id: &str, fields: &[(&str, Value)]) {
    let outcome = (|| -> Result<(), Error> {
        let tx = facade.transactions_for(JOB_RUN)?;
        tx.run(TransactionAttribute::UseOrBegin, None, || {
            let mut run = facade.make_value(JOB_RUN)?;
            run.set("jobRunId", Value::string(run_id));
            for (name, value) in fields {
                run.set(*name, value.clone());
            }
            run.update(facade)?;
            Ok(())
        })?;
        Ok(())
    })();
    if let Err(err) = outcome {
        tracing::warn!(run = run_id, error = %err, "could not record a service job run");
    }
}

fn job_parameters(facade: &EntityFacade, job_name: &str) -> Result<BTreeMap<String, Value>, Error> {
    let rows = facade
        .find(JOB_PARAMETER)?
        .eq("jobName", Value::string(job_name))
        .list()?;
    Ok(rows
        .values()
        .iter()
        .map(|row| {
            (
                field_text(row, "parameterName"),
                Value::string(field_text(row, "parameterValue")),
            )
        })
        .collect())
}

/// `origin` with the mark of a command over a mesh it was stored under, kept so the stored work runs marked.
fn with_mesh(origin: Option<crate::context::AgentOrigin>, mesh: Option<String>) -> Option<crate::context::AgentOrigin> {
    let Some(mesh) = mesh.filter(|mesh| !mesh.is_empty()) else {
        return origin;
    };
    Some(match origin {
        Some(origin) => crate::context::AgentOrigin {
            mesh_session: Some(mesh),
            ..origin
        },
        None => crate::context::AgentOrigin {
            agent_id: String::new(),
            run_id: None,
            withheld: None,
            floor_scope: None,
            mesh_session: Some(mesh),
        },
    })
}

/// True only when `errorHistoryOnly` is Y. Empty or N keeps every run.
fn error_history_only(job: &EntityValue) -> bool {
    field_text(job, "errorHistoryOnly") == "Y"
}

/// Count a run whose success row will not stay. Called after the run row exists and, for a scheduled run, after the
/// lock is held.
///
/// An empty `runCount` becomes the number of `ServiceJobRun` rows, which still includes this run and any history from
/// before the flag. After that it is one more than the stored count. A lost update retries. The caller logs a failure
/// and the run still goes on.
fn note_started(facade: &EntityFacade, job_name: &str) -> Result<(), Error> {
    let plan = LockPlan::new(facade)?;
    for _ in 0..8 {
        let rows = facade.find(JOB_RUN)?.eq("jobName", Value::string(job_name)).count()?;
        let lock = facade.find(JOB_LOCK)?.eq("jobName", Value::string(job_name)).one()?;
        let Some(lock) = lock else {
            // No lock yet, an explicit run. A duplicate primary key means another run inserted the row.
            if plan.insert_count(job_name, rows.max(1))? {
                return Ok(());
            }
            continue;
        };
        let current = number(&lock, "runCount");
        // The new row is in `rows`. A count of zero means it was not visible yet; this run is still one.
        let next = match current {
            Some(count) => count.saturating_add(1),
            None => rows.max(1),
        };
        if plan.advance_count(job_name, current, next)? {
            return Ok(());
        }
    }
    Err(Error::new(format!("could not count a run of {job_name}")))
}

/// [`note_started`], a failure logged. Whether the run was counted.
fn count_started(facade: &EntityFacade, job_name: &str) -> bool {
    note_started(facade, job_name)
        .inspect_err(|err| tracing::warn!(job = %job_name, error = %err, "could not count a service job run"))
        .is_ok()
}

/// [`note_not_started`], a failure logged.
fn take_back_count(facade: &EntityFacade, job_name: &str) {
    if let Err(err) = note_not_started(facade, job_name) {
        tracing::warn!(job = %job_name, error = %err, "could not take back the count of a service job run");
    }
}

/// Take off the run [`note_started`] counted: it did not start.
fn note_not_started(facade: &EntityFacade, job_name: &str) -> Result<(), Error> {
    let plan = LockPlan::new(facade)?;
    for _ in 0..8 {
        let lock = facade.find(JOB_LOCK)?.eq("jobName", Value::string(job_name)).one()?;
        let Some(count) = lock
            .and_then(|lock| number(&lock, "runCount"))
            .filter(|count| *count > 0)
        else {
            return Ok(());
        };
        if plan.advance_count(job_name, Some(count), count - 1)? {
            return Ok(());
        }
    }
    Err(Error::new(format!("could not change the count of {job_name}")))
}

/// Stop a repeating job that has run `repeatCount` times. True when it was stopped. `lock` is the job's lock row, as the
/// pass read it.
fn repeat_exhausted(
    facade: &EntityFacade,
    job: &EntityValue,
    job_name: &str,
    lock: Option<&EntityValue>,
    now: &Value,
) -> Result<bool, Error> {
    let Some(limit) = number(job, "repeatCount") else {
        return Ok(false);
    };
    // A job that drops its success rows cannot be counted from `ServiceJobRun`. An empty `runCount` means the flag
    // is new and the rows still there are the history, so they decide. This does not insert a lock: the run that is
    // accepted writes the count, after its row exists.
    let runs = if error_history_only(job) {
        match lock.and_then(|row| number(row, "runCount")) {
            Some(count) => count,
            None => facade.find(JOB_RUN)?.eq("jobName", Value::string(job_name)).count()?,
        }
    } else {
        facade.find(JOB_RUN)?.eq("jobName", Value::string(job_name)).count()?
    };
    if runs < limit {
        return Ok(false);
    }
    let mut stop = facade.make_value(SERVICE_JOB)?;
    stop.set("jobName", Value::string(job_name));
    stop.set("paused", Value::string("Y"));
    stop.set("thruDate", now.clone());
    stop.update(facade)?;
    Ok(true)
}

fn within_dates(job: &EntityValue, now_ms: i64) -> bool {
    let from = millis_of(job.get("fromDate").unwrap_or(&Value::Null));
    let thru = millis_of(job.get("thruDate").unwrap_or(&Value::Null));
    // As Java's `filterByDate`, both ends are inclusive.
    from.is_none_or(|from| from <= now_ms) && thru.is_none_or(|thru| thru >= now_ms)
}

/// Active when `paused` is null or `N`; any other value, an empty one too, is paused, as Java's.
fn paused_ok(job: &EntityValue) -> bool {
    match job.get("paused") {
        None | Some(Value::Null) => true,
        Some(paused) => to_plain_string(paused) == "N",
    }
}

// ---- the lock row -------------------------------------------------------------------------

/// What the lock row looked like when the job was found due.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Expect {
    /// No row yet.
    Absent,
    /// A row nobody holds.
    Free,
    /// A row held by this run, whose hold has expired.
    Run(String),
}

struct LockPlan {
    tx: TransactionManager,
    insert_sql: String,
    claim_free_sql: String,
    claim_run_sql: String,
    release_sql: String,
    /// The release that leaves `lastRunTime` as the claim set it.
    release_kept_sql: String,
    /// `SET runCount = ? WHERE jobName = ? AND runCount IS NULL`.
    count_seed_sql: String,
    /// `SET runCount = ? WHERE jobName = ? AND runCount = ?`.
    count_step_sql: String,
    /// `INSERT (jobName, runCount)`.
    count_insert_sql: String,
    /// `INSERT (jobName)`: a lock nobody holds.
    free_insert_sql: String,
}

impl LockPlan {
    fn new(facade: &EntityFacade) -> Result<Self, Error> {
        facade
            .with_group(JOB_LOCK, |entity, dialect, _, tx| {
                let by_job = Condition::bound("jobName", CompareOp::Equals);
                let free = Condition::and(vec![by_job.clone(), Condition::is_null("jobRunId")]);
                let held = Condition::and(vec![by_job.clone(), Condition::bound("jobRunId", CompareOp::Equals)]);
                let claim_set = [
                    "jobRunId",
                    "lastRunTime",
                    "leaseOwner",
                    "leaseExpireDate",
                    "leaseGeneration",
                ];
                let release_set = ["jobRunId", "lastRunTime", "leaseOwner", "leaseExpireDate"];
                let seed = Condition::and(vec![by_job.clone(), Condition::is_null("runCount")]);
                let step = Condition::and(vec![by_job.clone(), Condition::bound("runCount", CompareOp::Equals)]);
                Ok(Self {
                    tx: tx.clone(),
                    insert_sql: insert(
                        entity,
                        dialect,
                        &[
                            "jobName",
                            "jobRunId",
                            "lastRunTime",
                            "leaseOwner",
                            "leaseExpireDate",
                            "leaseGeneration",
                        ],
                    )?,
                    claim_free_sql: update(entity, dialect, &claim_set, Some(&free))?.sql,
                    claim_run_sql: update(entity, dialect, &claim_set, Some(&held))?.sql,
                    release_sql: update(entity, dialect, &release_set, Some(&held))?.sql,
                    release_kept_sql: update(
                        entity,
                        dialect,
                        &["jobRunId", "leaseOwner", "leaseExpireDate"],
                        Some(&held),
                    )?
                    .sql,
                    count_seed_sql: update(entity, dialect, &["runCount"], Some(&seed))?.sql,
                    count_step_sql: update(entity, dialect, &["runCount"], Some(&step))?.sql,
                    count_insert_sql: insert(entity, dialect, &["jobName", "runCount"])?,
                    free_insert_sql: insert(entity, dialect, &["jobName"])?,
                })
            })
            .map_err(Error::from)
    }

    /// True when this call took the lock for `instance`, with its lease until `lease`. Every path is a conditional
    /// write, so only one caller wins.
    #[allow(clippy::too_many_arguments)]
    fn claim(
        &self,
        job: &str,
        run_id: &str,
        now: &Value,
        lease: &Value,
        generation: i64,
        expect: &Expect,
        instance: &str,
    ) -> Result<bool, Error> {
        let job_value = Value::string(job);
        let owner = Value::string(instance);
        let gen_value = Value::I64(generation);
        reserve(&self.tx, |conn| match expect {
            Expect::Absent => {
                let params = [
                    job_value,
                    Value::string(run_id),
                    now.clone(),
                    owner,
                    lease.clone(),
                    gen_value,
                ];
                // A lost insert race is a held lock.
                Ok(conn.execute(&self.insert_sql, &params).is_ok())
            }
            Expect::Free => {
                let params = [
                    Value::string(run_id),
                    now.clone(),
                    owner,
                    lease.clone(),
                    gen_value,
                    job_value,
                ];
                Ok(conn.execute(&self.claim_free_sql, &params)? > 0)
            }
            Expect::Run(old) => {
                let params = [
                    Value::string(run_id),
                    now.clone(),
                    owner,
                    lease.clone(),
                    gen_value,
                    job_value,
                    Value::string(old),
                ];
                Ok(conn.execute(&self.claim_run_sql, &params)? > 0)
            }
        })
    }

    /// [`Self::claim`] of a lock row that exists (`expect` is [`Expect::Free`] or [`Expect::Run`]), in the transaction
    /// in place when there is one: a rollback of it gives the lock back. True when this call took it.
    #[allow(clippy::too_many_arguments)]
    fn claim_in_transaction(
        &self,
        job: &str,
        run_id: &str,
        now: &Value,
        lease: &Value,
        generation: i64,
        expect: &Expect,
        instance: &str,
    ) -> Result<bool, Error> {
        let (sql, mut params) = match expect {
            Expect::Absent => return Err(Error::new(format!("the job {job} has no lock row to claim"))),
            Expect::Free => (&self.claim_free_sql, Vec::new()),
            Expect::Run(old) => (&self.claim_run_sql, vec![Value::string(old)]),
        };
        let set = [
            Value::string(run_id),
            now.clone(),
            Value::string(instance),
            lease.clone(),
            Value::I64(generation),
            Value::string(job),
        ];
        params.splice(0..0, set);
        let updated = self
            .tx
            .with_connection(|conn| conn.execute(sql, &params))
            .map_err(Error::from)?;
        Ok(updated > 0)
    }

    /// Insert a lock row nobody holds, when there is none. A row another call inserted first is left as it is.
    fn insert_free(&self, job: &str) -> Result<(), Error> {
        reserve(&self.tx, |conn| {
            if let Err(err) = conn.execute(&self.free_insert_sql, &[Value::string(job)]) {
                tracing::debug!(job, error = %err, "could not insert a free job lock; another call did");
            }
            Ok(())
        })
    }

    /// [`Self::release`] in the transaction in place when there is one, where this run's claim may not be committed
    /// yet.
    fn release_in_transaction(&self, job: &str, run_id: &str, last_run: &Value) -> Result<(), Error> {
        let params = [
            Value::Null,
            last_run.clone(),
            Value::Null,
            Value::Null,
            Value::string(job),
            Value::string(run_id),
        ];
        self.tx
            .with_connection(|conn| conn.execute(&self.release_sql, &params))
            .map_err(Error::from)?;
        Ok(())
    }

    /// Clear `run_id`'s hold and its lease and set the run time, which stays the claim's with none. Does nothing if another
    /// run holds the lock now.
    fn release(&self, job: &str, run_id: &str, last_run: Option<&Value>) -> Result<(), Error> {
        let mut params = vec![
            Value::Null,
            Value::Null,
            Value::Null,
            Value::string(job),
            Value::string(run_id),
        ];
        let sql = match last_run {
            Some(last_run) => {
                params.insert(1, last_run.clone());
                &self.release_sql
            }
            None => &self.release_kept_sql,
        };
        reserve(&self.tx, |conn| {
            conn.execute(sql, &params)?;
            Ok(())
        })
    }

    /// Insert a lock that only carries `runCount`. False when the insert did not land, so the caller retries.
    fn insert_count(&self, job: &str, count: i64) -> Result<bool, Error> {
        let params = [Value::string(job), Value::I64(count)];
        reserve(&self.tx, |conn| match conn.execute(&self.count_insert_sql, &params) {
            Ok(updated) => Ok(updated > 0),
            Err(err) => {
                // A duplicate primary key is the other run's row, so the caller tries again.
                tracing::debug!(job, error = %err, "could not insert the job run count, retrying");
                Ok(false)
            }
        })
    }

    /// Set `runCount` to `next` only while it is still `current`. False when another run wrote it first.
    ///
    /// The count changes with a conditional update so two runs cannot both write the same number. The in-memory
    /// driver the tests use accepts `SET column = ?`.
    fn advance_count(&self, job: &str, current: Option<i64>, next: i64) -> Result<bool, Error> {
        reserve(&self.tx, |conn| {
            let updated = match current {
                None => conn.execute(&self.count_seed_sql, &[Value::I64(next), Value::string(job)])?,
                Some(old) => conn.execute(
                    &self.count_step_sql,
                    &[Value::I64(next), Value::string(job), Value::I64(old)],
                )?,
            };
            Ok(updated > 0)
        })
    }
}

// ---- values -------------------------------------------------------------------------------

/// `ServiceJob.transactionTimeout` in seconds, [`DEFAULT_JOB_TIMEOUT_SECONDS`] when empty or negative.
fn job_timeout(job: &EntityValue) -> Duration {
    Duration::from_secs(
        number(job, "transactionTimeout")
            .and_then(|secs| u64::try_from(secs).ok())
            .unwrap_or(DEFAULT_JOB_TIMEOUT_SECONDS),
    )
}

/// The time a job's scripts may run: its [`job_timeout`], or none when it says `noTimeLimit`.
pub(crate) fn script_limit(job: &EntityValue) -> Option<Duration> {
    (field_text(job, "noTimeLimit") != "Y").then(|| job_timeout(job))
}

fn number(row: &EntityValue, field: &str) -> Option<i64> {
    match basic_convert(row.get(field)?, "Long").value {
        Value::I64(number) => Some(number),
        _ => None,
    }
}

fn millis_of(value: &Value) -> Option<i64> {
    match value {
        Value::Timestamp(stamp) => Some(stamp.as_millisecond()),
        Value::Null => None,
        other => to_plain_string(other).parse().ok(),
    }
}

fn timestamp_value(millis: i64) -> Value {
    basic_convert(&Value::I64(millis), "Timestamp").value
}

/// `text`, the messages or errors of a run, as its record keeps it: at most [`TEXT_LIMIT`] characters. A longer one ends
/// at a whole line (at a whole word, when its first line is longer than that) and a last line that says what is cut, and
/// that the results of the run are not, when it has any.
fn clip(text: &str, has_results: bool) -> String {
    /// The room of the last line.
    const CUT_LINE: usize = 100;
    if text.chars().nth(TEXT_LIMIT).is_none() {
        return text.to_string();
    }
    let most = text
        .char_indices()
        .nth(TEXT_LIMIT - CUT_LINE)
        .map_or(text.len(), |(at, _)| at);
    let (kept, _) = text.split_at(most);
    let end = kept
        .rfind('\n')
        .filter(|end| *end > 0)
        .or_else(|| kept.rfind(char::is_whitespace))
        .unwrap_or(most);
    let (kept, cut) = text.split_at(end);
    let lines = cut.trim().lines().count();
    let plural = if lines == 1 { "" } else { "s" };
    let results = if has_results {
        ". The results of this run are not cut"
    } else {
        ""
    };
    format!("{kept}\n(cut here: {lines} more line{plural}{results})")
}

impl Shared {
    /// The factory this pool serves. `None` before boot attaches it or after it is dropped.
    pub(crate) fn factory(&self) -> Option<Arc<ExecutionContextFactory>> {
        lock(&self.factory).upgrade()
    }

    /// Room for more jobs: the job workers that are idle, less the runs already waiting that one will take. A pass
    /// claims a job's lock only for a run a worker can take now, so this node does not hold the locks of jobs it cannot
    /// start while an idle member could run them (HL-026). Java counted `job-queue-max` plus `job-pool-max`, a queue
    /// too.
    pub(crate) fn job_slots(&self) -> i64 {
        let state = lock(&self.state);
        let total = i64::try_from(self.job_workers).unwrap_or(i64::MAX);
        let busy = state.jobs_active + state.startable_jobs(self.runs_of_a_job()) + state.jobs_reserved;
        let busy = i64::try_from(busy).unwrap_or(i64::MAX);
        total - busy
    }

    /// Whether the runs of `job_name` going and waiting are all the job workers take of one job: a pass leaves the job
    /// for a later one, or another member.
    fn job_at_its_share(&self, job_name: &str) -> bool {
        lock(&self.state).at_its_share(job_name, self.runs_of_a_job())
    }

    /// Queue a job run for the job workers. False when the job queue is full or the pool stopped.
    pub(crate) fn submit_job(&self, run: JobRun) -> bool {
        {
            let mut state = lock(&self.state);
            if state.stop || !self.job_room(&state, Some(run.job_name())) {
                return false;
            }
            state.jobs.push_back(super::pool::JobWork::Run(Box::new(run)));
        }
        self.job_wake.notify_all();
        true
    }
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
