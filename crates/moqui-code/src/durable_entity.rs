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

//! The entity-backed durable store (plans/agent-code 28 §2, §7, IP-1.4). The same DE0 suite runs on it and on the
//! fake store.
//!
//! | Table | Holds |
//! |---|---|
//! | `ServiceJobRun` | The run and its lock: status, generation, member, lease, attempts, due time. |
//! | `ServiceJobRunStep` | The journal, keyed by run and step ID, unique by run and sequence. |
//! | `ServiceJobRunReceipt` | Start receipts by scope and request key. |
//! | `ServiceJobRunEpoch` | The open epoch of each scope. A start locks this row. |
//! | `ServiceJobRunSignal` | Signals by run and key (DE1). A step that resolves with the key consumes it. |
//!
//! Each [`Store`] method is one transaction. A claim and each fenced call lock the run row and then check the
//! generation, the member and the lease, so a stale worker cannot write. A database step's writes go through the
//! [`WriteFn`] in the same transaction as its journal row.

use std::collections::HashSet;

use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value as EValue};
use serde_json::Value;

use super::durable::{
    canonical_hash, utc_day, Fence, NewRun, Receipt, Refusal, Reuse, Run, Settle, SignalAck, SignalRecord,
    SignalRefusal, Status, StepKind, StepRecord, StepState, Store, StoreError, Writes, DEFAULT_RETRY_BASE_MS,
    MAX_ATTEMPTS, MAX_CHILDREN, MAX_SIGNALS,
};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;

pub const RUN: &str = "moqui.service.job.ServiceJobRun";
pub const STEP: &str = "moqui.service.job.ServiceJobRunStep";
pub const RECEIPT: &str = "moqui.service.job.ServiceJobRunReceipt";
pub const EPOCH: &str = "moqui.service.job.ServiceJobRunEpoch";
pub const SIGNAL: &str = "moqui.service.job.ServiceJobRunSignal";

/// Applies one write of a database step inside the step's transaction.
pub type WriteFn = Box<dyn Fn(&EntityFacade, &str, i64) -> Result<(), Error> + Send + Sync>;

/// A stop point: `Some(after)` stops the call before (`false`) or after (`true`) its transaction. Tests only.
pub type StopFn = Box<dyn Fn() -> Option<bool> + Send + Sync>;

/// A claimed run and its journal.
type Claimed = (Run, Vec<StepRecord>);

/// Runs that a claim reads per pass.
const CLAIM_BATCH: usize = 16;

fn status_id(status: Status) -> &'static str {
    match status {
        Status::Queued => "SjdrQueued",
        Status::Running => "SjdrRunning",
        Status::Waiting => "SjdrWaiting",
        Status::Stuck => "SjdrStuck",
        Status::Done => "SjdrDone",
        Status::Failed => "SjdrFailed",
        Status::Canceled => "SjdrCanceled",
    }
}

fn status_of(id: &str) -> Option<Status> {
    [
        Status::Queued,
        Status::Running,
        Status::Waiting,
        Status::Stuck,
        Status::Done,
        Status::Failed,
        Status::Canceled,
    ]
    .into_iter()
    .find(|status| status_id(*status) == id)
}

fn kind_name(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Db => "db",
        StepKind::External => "external",
        StepKind::Timer => "timer",
        StepKind::Value => "value",
        StepKind::Signal => "signal",
        StepKind::Child => "child",
        StepKind::Join => "join",
    }
}

fn kind_of(name: &str) -> Option<StepKind> {
    [
        StepKind::Db,
        StepKind::External,
        StepKind::Timer,
        StepKind::Value,
        StepKind::Signal,
        StepKind::Child,
        StepKind::Join,
    ]
    .into_iter()
    .find(|kind| kind_name(*kind) == name)
}

fn text(row: &EntityValue, field: &str) -> Option<String> {
    row.get(field)
        .filter(|value| !value.is_null())
        .map(to_plain_string)
        .filter(|text| !text.is_empty())
}

fn int(row: &EntityValue, field: &str) -> Option<i64> {
    match row.get(field)? {
        EValue::I32(n) => Some(i64::from(*n)),
        EValue::I64(n) => Some(*n),
        EValue::Null => None,
        other => to_plain_string(other).trim().parse().ok(),
    }
}

fn json(row: &EntityValue, field: &str) -> Option<Value> {
    text(row, field).and_then(|text| serde_json::from_str(&text).ok())
}

fn opt_int(value: Option<i64>) -> EValue {
    value.map_or(EValue::Null, EValue::I64)
}

fn opt_text(value: Option<&str>) -> EValue {
    value.map_or(EValue::Null, EValue::string)
}

/// The run of a row; `None` for a legacy row.
fn run_of(row: &EntityValue) -> Option<Run> {
    let status = status_of(&text(row, "durableStatusId")?)?;
    Some(Run {
        job_run_id: text(row, "jobRunId")?,
        service: text(row, "jobName").unwrap_or_default(),
        digest: text(row, "durableDigest").unwrap_or_default(),
        scope: text(row, "durableScope").unwrap_or_default(),
        business_key: text(row, "businessKey").unwrap_or_default(),
        request_key: text(row, "requestKey").unwrap_or_default(),
        input_hash: text(row, "inputHash").unwrap_or_default(),
        params: json(row, "parameters").unwrap_or(Value::Null),
        origin: text(row, "originId").unwrap_or_default(),
        status,
        generation: int(row, "generation").and_then(|n| u64::try_from(n).ok()).unwrap_or(0),
        attempt: int(row, "attemptCount")
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0),
        next_due: int(row, "nextDueMs").unwrap_or(0),
        lease_expires: int(row, "leaseExpireMs").unwrap_or(0),
        member: text(row, "memberId"),
        deadline: int(row, "deadlineMs"),
        retry_base_ms: int(row, "retryBaseMs").unwrap_or(DEFAULT_RETRY_BASE_MS),
        delays: json(row, "delaysJson")
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default(),
        result: json(row, "results"),
        reason: text(row, "durableReason"),
        claims: int(row, "claimCount").and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
        parent: text(row, "parentJobRunId"),
        continued_from: text(row, "continuedFromId"),
        wakes: int(row, "wakeCount").and_then(|n| u64::try_from(n).ok()).unwrap_or(0),
        cancel_requested: text(row, "cancelRequested").as_deref() == Some("Y"),
    })
}

/// Write the changing fields of `run` on `row`.
fn set_run(row: &mut EntityValue, run: &Run) {
    row.set("durableStatusId", EValue::string(status_id(run.status)));
    row.set(
        "generation",
        EValue::I64(i64::try_from(run.generation).unwrap_or(i64::MAX)),
    );
    row.set("attemptCount", EValue::I64(i64::from(run.attempt)));
    row.set("claimCount", EValue::I64(i64::from(run.claims)));
    row.set("nextDueMs", EValue::I64(run.next_due));
    row.set("leaseExpireMs", EValue::I64(run.lease_expires));
    row.set("memberId", opt_text(run.member.as_deref()));
    row.set(
        "delaysJson",
        EValue::string(serde_json::to_string(&run.delays).unwrap_or_default()),
    );
    row.set(
        "results",
        run.result
            .as_ref()
            .map_or(EValue::Null, |v| EValue::string(v.to_string())),
    );
    row.set("durableReason", opt_text(run.reason.as_deref()));
    row.set("parentJobRunId", opt_text(run.parent.as_deref()));
    row.set("continuedFromId", opt_text(run.continued_from.as_deref()));
    row.set("wakeCount", EValue::I64(i64::try_from(run.wakes).unwrap_or(i64::MAX)));
    row.set(
        "cancelRequested",
        EValue::string(if run.cancel_requested { "Y" } else { "N" }),
    );
    row.set(
        "hasError",
        EValue::string(if run.status == Status::Failed { "Y" } else { "N" }),
    );
}

fn step_of(row: &EntityValue) -> Option<StepRecord> {
    let state = match text(row, "stepStatus")?.as_str() {
        "pending" => StepState::Pending {
            deadline: int(row, "deadlineMs").unwrap_or(0),
        },
        "prepared" => StepState::Prepared,
        "dispatching" => StepState::Dispatching,
        "resolved" => StepState::Resolved(json(row, "resultJson").unwrap_or(Value::Null)),
        _ => return None,
    };
    Some(StepRecord {
        seq: usize::try_from(int(row, "seq")?).ok()?,
        step_id: text(row, "stepId")?,
        kind: kind_of(&text(row, "kind")?)?,
        args_hash: text(row, "argsHash").unwrap_or_default(),
        op_key: text(row, "opKey").unwrap_or_default(),
        state,
    })
}

/// The durable store on the entity facade.
pub struct EntityStore {
    facade: EntityFacade,
    origin: String,
    clock: Option<i64>,
    apply: WriteFn,
    stop: Option<StopFn>,
}

impl EntityStore {
    /// A store for the cell `origin`. A database step with writes is refused until [`Self::with_writes`] names how
    /// to apply them.
    #[must_use]
    pub fn new(facade: EntityFacade, origin: impl Into<String>) -> Self {
        Self {
            facade,
            origin: origin.into(),
            clock: None,
            apply: Box::new(|_, key, _| Err(Error::new(format!("no write mapping for {key}")))),
            stop: None,
        }
    }

    #[must_use]
    pub fn with_writes(mut self, apply: WriteFn) -> Self {
        self.apply = apply;
        self
    }

    /// A fixed clock in place of the system clock (tests).
    pub fn set_clock(&mut self, millis: i64) {
        self.clock = Some(millis);
    }

    /// A stop point for fault injection (tests).
    #[must_use]
    pub fn with_stop(mut self, stop: StopFn) -> Self {
        self.stop = Some(stop);
        self
    }

    #[must_use]
    pub fn facade(&self) -> &EntityFacade {
        &self.facade
    }

    fn tick(&self) -> Option<bool> {
        self.stop.as_ref().and_then(|stop| stop())
    }

    fn tx<T>(&self, body: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        self.facade
            .transactions_for(RUN)?
            .run(TransactionAttribute::ForceNew, None, body)
    }

    fn locked(&self, job_run_id: &str) -> Result<Option<EntityValue>, Error> {
        self.facade
            .find(RUN)?
            .eq("jobRunId", EValue::string(job_run_id))
            .for_update(true)
            .disable_authz()
            .one()
    }

    /// Lock the run row and check the fence. `Ok(None)` when the fence is stale.
    fn fenced(&self, fence: &Fence) -> Result<Option<(EntityValue, Run)>, Error> {
        let Some(row) = self.locked(&fence.job_run_id)? else {
            return Ok(None);
        };
        let Some(run) = run_of(&row) else {
            return Ok(None);
        };
        let held = run.status == Status::Running
            && run.generation == fence.generation
            && run.member.as_deref() == Some(fence.member.as_str())
            && run.lease_expires > self.now();
        Ok(held.then_some((row, run)))
    }

    fn journal(&self, job_run_id: &str) -> Result<Vec<StepRecord>, Error> {
        let rows = self
            .facade
            .find(STEP)?
            .eq("jobRunId", EValue::string(job_run_id))
            .disable_authz()
            .list()?;
        let mut steps: Vec<StepRecord> = rows.iter().filter_map(step_of).collect();
        steps.sort_by_key(|step| step.seq);
        Ok(steps)
    }

    fn due(&self, digests: &HashSet<String>, now: i64) -> Result<Vec<String>, Error> {
        let waiting = Condition::and(vec![
            Condition::or(vec![
                Condition::equals("durableStatusId", EValue::string("SjdrQueued")),
                Condition::equals("durableStatusId", EValue::string("SjdrWaiting")),
            ]),
            Condition::less_equal("nextDueMs", EValue::I64(now)),
        ]);
        let lapsed = Condition::and(vec![
            Condition::equals("durableStatusId", EValue::string("SjdrRunning")),
            Condition::less_equal("leaseExpireMs", EValue::I64(now)),
        ]);
        let digest = Condition::or(
            digests
                .iter()
                .map(|d| Condition::equals("durableDigest", EValue::string(d)))
                .collect(),
        );
        if digests.is_empty() {
            return Ok(Vec::new());
        }
        let rows = self
            .facade
            .find(RUN)?
            .condition(Condition::or(vec![waiting, lapsed]))
            .condition(digest)
            .order_by("nextDueMs", false)
            .limit(i64::try_from(CLAIM_BATCH).unwrap_or(16))
            .disable_authz()
            .list()?;
        Ok(rows.iter().filter_map(|row| text(row, "jobRunId")).collect())
    }

    fn start_tx(&self, new: &NewRun) -> Result<Result<Receipt, Refusal>, Error> {
        let req = &new.request;
        let scope = EValue::string(&req.scope);
        // the epoch row serializes the starts of one scope
        let epoch = self
            .facade
            .find(EPOCH)?
            .eq("durableScope", scope.clone())
            .for_update(true)
            .disable_authz()
            .one()?;
        let receipt = self
            .facade
            .find(RECEIPT)?
            .eq("durableScope", scope.clone())
            .eq("requestKey", EValue::string(&req.request_key))
            .disable_authz()
            .one()?;
        if let Some(receipt) = receipt {
            return Ok(
                if text(&receipt, "inputHash").as_deref() == Some(new.input_hash.as_str()) {
                    Ok(Receipt {
                        job_run_id: text(&receipt, "jobRunId").unwrap_or_default(),
                        epoch: new.key_day.clone(),
                    })
                } else {
                    Err(Refusal::RequestKeyReused)
                },
            );
        }
        let now = self.now();
        let today = utc_day(now);
        let floor = epoch
            .as_ref()
            .and_then(|row| text(row, "epochFloor"))
            .unwrap_or_default();
        let open = if floor > today { floor } else { today };
        if new.key_day < open {
            return Ok(Err(Refusal::HistoryExpired));
        }
        if new.key_day > open {
            return Ok(Err(Refusal::BadRequestKey));
        }
        let mut epoch_row = self.facade.make_value(EPOCH)?;
        epoch_row.set("durableScope", scope.clone());
        epoch_row.set("epochFloor", EValue::string(&open));
        epoch_row.create_or_update(&self.facade)?;
        let same = self
            .facade
            .find(RUN)?
            .eq("durableScope", scope.clone())
            .eq("businessKey", EValue::string(&req.business_key))
            .disable_authz()
            .list()?;
        let runs: Vec<Run> = same.iter().filter_map(run_of).collect();
        if runs.iter().any(|run| !run.status.terminal()) {
            return Ok(Err(Refusal::BusinessKeyOpen));
        }
        let last = runs
            .iter()
            .max_by(|a, b| (a.job_run_id.len(), &a.job_run_id).cmp(&(b.job_run_id.len(), &b.job_run_id)));
        let allowed = match (req.reuse, last) {
            (_, None) | (Reuse::Always, _) => true,
            (Reuse::FailedOnly, Some(last)) => last.status == Status::Failed,
            (Reuse::Never, Some(_)) => false,
        };
        if !allowed {
            return Ok(Err(Refusal::BusinessKeyClosed));
        }
        let id = self.create_run(new, now)?;
        Ok(Ok(Receipt {
            job_run_id: id,
            epoch: new.key_day.clone(),
        }))
    }

    /// Creates the run row and its receipt; the caller checked the rules.
    fn create_run(&self, new: &NewRun, now: i64) -> Result<String, Error> {
        let req = &new.request;
        let scope = EValue::string(&req.scope);
        let mut row = self.facade.make_value(RUN)?;
        row.set_sequenced_id_primary(&self.facade)?;
        let id = text(&row, "jobRunId").unwrap_or_default();
        row.set("jobName", EValue::string(&req.service));
        row.set("parameters", EValue::string(req.params.to_string()));
        row.set("durableDigest", EValue::string(&new.digest));
        row.set("durableScope", scope.clone());
        row.set("businessKey", EValue::string(&req.business_key));
        row.set("requestKey", EValue::string(&req.request_key));
        row.set("inputHash", EValue::string(&new.input_hash));
        row.set("originId", EValue::string(&self.origin));
        row.set("deadlineMs", opt_int(req.deadline));
        row.set(
            "retryBaseMs",
            EValue::I64(req.retry_base_ms.unwrap_or(DEFAULT_RETRY_BASE_MS)),
        );
        row.set("startTime", moqui_core::user::stamp_value(now));
        let run = Run {
            job_run_id: id.clone(),
            service: req.service.clone(),
            digest: new.digest.clone(),
            scope: req.scope.clone(),
            business_key: req.business_key.clone(),
            request_key: req.request_key.clone(),
            input_hash: new.input_hash.clone(),
            params: req.params.clone(),
            origin: self.origin.clone(),
            status: Status::Queued,
            generation: 0,
            attempt: 0,
            next_due: now,
            lease_expires: 0,
            member: None,
            deadline: req.deadline,
            retry_base_ms: req.retry_base_ms.unwrap_or(DEFAULT_RETRY_BASE_MS),
            delays: Vec::new(),
            result: None,
            reason: None,
            claims: 0,
            parent: new.parent.clone(),
            continued_from: new.continued_from.clone(),
            wakes: 0,
            cancel_requested: false,
        };
        set_run(&mut row, &run);
        row.create(&self.facade)?;
        let mut receipt = self.facade.make_value(RECEIPT)?;
        receipt.set("durableScope", scope);
        receipt.set("requestKey", EValue::string(&req.request_key));
        receipt.set("jobRunId", EValue::string(&id));
        receipt.set("inputHash", EValue::string(&new.input_hash));
        receipt.set("epoch", EValue::string(&new.key_day));
        receipt.create(&self.facade)?;
        Ok(id)
    }

    /// Writes one journal row.
    fn write_step(&self, job_run_id: &str, step: &StepRecord) -> Result<(), Error> {
        let mut row = self.facade.make_value(STEP)?;
        row.set("jobRunId", EValue::string(job_run_id));
        row.set("stepId", EValue::string(&step.step_id));
        row.set("seq", EValue::I64(i64::try_from(step.seq).unwrap_or(i64::MAX)));
        row.set("kind", EValue::string(kind_name(step.kind)));
        row.set("argsHash", EValue::string(&step.args_hash));
        row.set("opKey", EValue::string(&step.op_key));
        let (status, deadline, result) = match &step.state {
            StepState::Pending { deadline } => ("pending", Some(*deadline), None),
            StepState::Prepared => ("prepared", None, None),
            StepState::Dispatching => ("dispatching", None, None),
            StepState::Resolved(value) => ("resolved", None, Some(value.to_string())),
        };
        row.set("stepStatus", EValue::string(status));
        row.set("deadlineMs", opt_int(deadline));
        row.set("resultJson", opt_text(result.as_deref()));
        row.create_or_update(&self.facade)
    }

    /// Counts a wake on a locked run; a waiting run is due now.
    fn wake(&self, job_run_id: &str, now: i64) -> Result<(), Error> {
        let Some(mut row) = self.locked(job_run_id)? else {
            return Ok(());
        };
        let Some(mut run) = run_of(&row) else {
            return Ok(());
        };
        run.wakes += 1;
        if matches!(run.status, Status::Waiting | Status::Queued) {
            run.next_due = run.next_due.min(now);
        }
        set_run(&mut row, &run);
        row.update(&self.facade)
    }

    fn child_rows(&self, job_run_id: &str) -> Result<Vec<Run>, Error> {
        let rows = self
            .facade
            .find(RUN)?
            .eq("parentJobRunId", EValue::string(job_run_id))
            .disable_authz()
            .list()?;
        Ok(rows.iter().filter_map(run_of).collect())
    }

    fn cancel_tx(&self, job_run_id: &str, kill: bool, now: i64) -> Result<bool, Error> {
        let Some(mut row) = self.locked(job_run_id)? else {
            return Ok(false);
        };
        let Some(mut run) = run_of(&row).filter(|r| !r.status.terminal()) else {
            return Ok(false);
        };
        if kill {
            run.generation += 1;
            run.status = Status::Canceled;
            run.reason = Some("killed".into());
            run.member = None;
            run.lease_expires = 0;
            row.set("endTime", moqui_core::user::stamp_value(now));
        } else {
            run.cancel_requested = true;
            run.wakes += 1;
            if matches!(run.status, Status::Waiting | Status::Queued) {
                run.next_due = run.next_due.min(now);
            }
        }
        set_run(&mut row, &run);
        row.update(&self.facade)?;
        if let (true, Some(parent)) = (kill, run.parent.as_deref()) {
            self.wake(parent, now)?;
        }
        for child in self.child_rows(job_run_id)? {
            if !child.status.terminal() {
                self.cancel_tx(&child.job_run_id, kill, now)?;
            }
        }
        Ok(true)
    }

    /// Lock `id` and claim it when it is still due. `Ok(None)` when another member took it first.
    fn claim_one(
        &self,
        id: &str,
        member: &str,
        digests: &HashSet<String>,
        lease_ms: i64,
    ) -> Result<Option<Option<Claimed>>, Error> {
        let now = self.now();
        let Some(mut row) = self.locked(id)? else {
            return Ok(None);
        };
        let Some(mut run) = run_of(&row) else {
            return Ok(None);
        };
        let due = digests.contains(&run.digest)
            && match run.status {
                Status::Queued | Status::Waiting => run.next_due <= now,
                Status::Running => run.lease_expires <= now,
                _ => false,
            };
        if !due {
            return Ok(None);
        }
        let charge = run.status != Status::Waiting;
        if charge && run.attempt >= MAX_ATTEMPTS {
            run.status = Status::Failed;
            run.reason = Some(format!("retry exhausted after {} attempts", run.attempt));
            run.member = None;
            set_run(&mut row, &run);
            row.set("endTime", moqui_core::user::stamp_value(now));
            row.update(&self.facade)?;
            return Ok(Some(None));
        }
        if charge {
            run.attempt += 1;
        }
        run.generation += 1;
        run.status = Status::Running;
        run.member = Some(member.to_string());
        run.lease_expires = now + lease_ms;
        run.claims += 1;
        set_run(&mut row, &run);
        row.update(&self.facade)?;
        let journal = self.journal(id)?;
        Ok(Some(Some((run, journal))))
    }
}

fn unavailable(err: &Error) -> StoreError {
    tracing::warn!("durable store: {err}");
    StoreError::Unavailable
}

impl Store for EntityStore {
    fn now(&self) -> i64 {
        self.clock.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        })
    }

    fn start(&mut self, new: NewRun) -> Result<Receipt, Refusal> {
        match self.tx(|| self.start_tx(&new)) {
            Ok(out) => out,
            Err(err) => {
                tracing::warn!("durable start: {err}");
                Err(Refusal::Unavailable)
            }
        }
    }

    fn claim(
        &mut self,
        member: &str,
        digests: &HashSet<String>,
        lease_ms: i64,
    ) -> Result<Option<(Run, Vec<StepRecord>)>, StoreError> {
        let now = self.now();
        let due = self.tx(|| self.due(digests, now)).map_err(|err| unavailable(&err))?;
        if due.is_empty() {
            return Ok(None);
        }
        let stop = self.tick();
        if stop == Some(false) {
            return Err(StoreError::Crashed);
        }
        for id in due {
            let claimed = self
                .tx(|| self.claim_one(&id, member, digests, lease_ms))
                .map_err(|err| unavailable(&err))?;
            if let Some(out) = claimed {
                if stop == Some(true) {
                    return Err(StoreError::Crashed);
                }
                return Ok(out);
            }
        }
        Ok(None)
    }

    fn put_step(&mut self, fence: &Fence, step: StepRecord, writes: Writes) -> Result<(), StoreError> {
        let stop = self.tick();
        if stop == Some(false) {
            return Err(StoreError::Crashed);
        }
        let written = self.tx(|| {
            if self.fenced(fence)?.is_none() {
                return Ok(false);
            }
            let journal = self.journal(&fence.job_run_id)?;
            match journal.get(step.seq) {
                Some(old) if old.step_id != step.step_id => {
                    // a slot holds another step: the engine never asks this
                    return Ok(false);
                }
                Some(_) => {}
                None if step.seq == journal.len() => {}
                None => return Ok(false),
            }
            self.write_step(&fence.job_run_id, &step)?;
            for (key, delta) in &writes.0 {
                (self.apply)(&self.facade, key, *delta)?;
            }
            Ok(true)
        });
        match written {
            Ok(true) if stop == Some(true) => Err(StoreError::Crashed),
            Ok(true) => Ok(()),
            Ok(false) => Err(StoreError::Fenced),
            Err(err) => Err(unavailable(&err)),
        }
    }

    fn settle(&mut self, fence: &Fence, settle: Settle) -> Result<(), StoreError> {
        let stop = self.tick();
        if stop == Some(false) {
            return Err(StoreError::Crashed);
        }
        let now = self.now();
        let settled = self.tx(|| {
            let Some((mut row, mut run)) = self.fenced(fence)? else {
                return Ok(false);
            };
            let mut successor = None;
            match settle {
                Settle::Done(value) => {
                    run.status = Status::Done;
                    run.result = Some(value);
                }
                Settle::Failed(reason) => {
                    run.status = Status::Failed;
                    run.reason = Some(reason);
                }
                Settle::Stuck(reason) => {
                    run.status = Status::Stuck;
                    run.reason = Some(reason);
                }
                Settle::Wait { due, wakes } => {
                    run.status = Status::Waiting;
                    // a wake after the worker read its signals makes the run due now
                    run.next_due = if run.wakes > wakes { now } else { due };
                }
                Settle::Retry { due, delay, reason } => {
                    run.status = Status::Queued;
                    run.next_due = due;
                    run.delays.push(delay);
                    run.reason = Some(reason);
                }
                Settle::Canceled(reason) => {
                    run.status = Status::Canceled;
                    run.reason = Some(reason);
                }
                Settle::Continue(ref new) => {
                    run.status = Status::Done;
                    let id = self.create_run(new, now)?;
                    run.result = Some(serde_json::json!({ "continuedAs": id }));
                    successor = Some(id);
                }
            }
            // the generation stays; the lock is released with the run update
            run.member = None;
            run.lease_expires = 0;
            set_run(&mut row, &run);
            if run.status.terminal() {
                row.set("endTime", moqui_core::user::stamp_value(now));
            }
            row.update(&self.facade)?;
            if let (None, true, Some(parent)) = (successor, run.status.terminal(), run.parent.as_deref()) {
                self.wake(parent, now)?;
            }
            Ok(true)
        });
        match settled {
            Ok(true) if stop == Some(true) => Err(StoreError::Crashed),
            Ok(true) => Ok(()),
            Ok(false) => Err(StoreError::Fenced),
            Err(err) => Err(unavailable(&err)),
        }
    }

    fn repair(&mut self, job_run_id: &str) -> bool {
        let now = self.now();
        let repaired = self.tx(|| {
            let Some(mut row) = self.locked(job_run_id)? else {
                return Ok(false);
            };
            match run_of(&row) {
                Some(mut run) if run.status == Status::Stuck => {
                    run.status = Status::Queued;
                    run.next_due = now;
                    run.reason = None;
                    set_run(&mut row, &run);
                    row.update(&self.facade)?;
                    Ok(true)
                }
                _ => Ok(false),
            }
        });
        repaired.unwrap_or_else(|err| {
            tracing::warn!("durable repair: {err}");
            false
        })
    }

    fn run(&self, job_run_id: &str) -> Option<Run> {
        self.facade
            .find(RUN)
            .and_then(|find| find.eq("jobRunId", EValue::string(job_run_id)).disable_authz().one())
            .ok()
            .flatten()
            .as_ref()
            .and_then(run_of)
    }

    fn steps(&self, job_run_id: &str) -> Vec<StepRecord> {
        self.journal(job_run_id).unwrap_or_default()
    }

    fn signal(&mut self, job_run_id: &str, name: &str, key: &str, payload: &Value) -> Result<SignalAck, SignalRefusal> {
        let now = self.now();
        let hash = canonical_hash(&serde_json::json!([name, payload]));
        let out = self.tx(|| {
            let Some(row) = self.locked(job_run_id)? else {
                return Ok(Err(SignalRefusal::NoRun));
            };
            let Some(run) = run_of(&row) else {
                return Ok(Err(SignalRefusal::NoRun));
            };
            if run.status.terminal() {
                return Ok(Err(SignalRefusal::Closed));
            }
            let id = EValue::string(job_run_id);
            let old = self
                .facade
                .find(SIGNAL)?
                .eq("jobRunId", id.clone())
                .eq("signalKey", EValue::string(key))
                .disable_authz()
                .one()?;
            if let Some(old) = old {
                return Ok(if text(&old, "payloadHash").as_deref() == Some(hash.as_str()) {
                    Ok(SignalAck::Duplicate)
                } else {
                    Err(SignalRefusal::ChangedPayload)
                });
            }
            // limit: durable/signals-per-run
            let count = self
                .facade
                .find(SIGNAL)?
                .eq("jobRunId", id.clone())
                .disable_authz()
                .count()?;
            let count = usize::try_from(count).unwrap_or(usize::MAX);
            if count >= MAX_SIGNALS {
                return Ok(Err(SignalRefusal::Full));
            }
            let mut signal = self.facade.make_value(SIGNAL)?;
            signal.set("jobRunId", id);
            signal.set("signalKey", EValue::string(key));
            signal.set("signalName", EValue::string(name));
            signal.set("seq", EValue::I64(i64::try_from(count).unwrap_or(i64::MAX)));
            signal.set("payloadJson", EValue::string(payload.to_string()));
            signal.set("payloadHash", EValue::string(&hash));
            signal.set("receivedMs", EValue::I64(now));
            signal.create(&self.facade)?;
            self.wake(job_run_id, now)?;
            Ok(Ok(SignalAck::Accepted))
        });
        out.unwrap_or_else(|err| {
            tracing::warn!("durable signal: {err}");
            Err(SignalRefusal::Unavailable)
        })
    }

    fn signals(&self, job_run_id: &str) -> Vec<SignalRecord> {
        let rows = self
            .facade
            .find(SIGNAL)
            .and_then(|find| find.eq("jobRunId", EValue::string(job_run_id)).disable_authz().list());
        let mut out: Vec<SignalRecord> = rows
            .map(|rows| {
                rows.iter()
                    .map(|row| SignalRecord {
                        key: text(row, "signalKey").unwrap_or_default(),
                        name: text(row, "signalName").unwrap_or_default(),
                        payload: json(row, "payloadJson").unwrap_or(Value::Null),
                        seq: int(row, "seq").and_then(|n| usize::try_from(n).ok()).unwrap_or(0),
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by_key(|signal| signal.seq);
        out
    }

    fn cancel(&mut self, job_run_id: &str, kill: bool) -> bool {
        let now = self.now();
        self.tx(|| self.cancel_tx(job_run_id, kill, now)).unwrap_or_else(|err| {
            tracing::warn!("durable cancel: {err}");
            false
        })
    }

    fn put_child(
        &mut self,
        fence: &Fence,
        step: StepRecord,
        child: NewRun,
    ) -> Result<Result<String, Refusal>, StoreError> {
        let stop = self.tick();
        if stop == Some(false) {
            return Err(StoreError::Crashed);
        }
        let now = self.now();
        let out = self.tx(|| {
            if self.fenced(fence)?.is_none() {
                return Ok(None);
            }
            if step.seq != self.journal(&fence.job_run_id)?.len() {
                return Ok(None);
            }
            // limit: durable/children-per-run
            let count = self
                .facade
                .find(RUN)?
                .eq("parentJobRunId", EValue::string(&fence.job_run_id))
                .disable_authz()
                .count()?;
            if usize::try_from(count).unwrap_or(usize::MAX) >= MAX_CHILDREN {
                return Ok(Some(Err(Refusal::LimitReached)));
            }
            let id = self.create_run(&child, now)?;
            let mut step = step.clone();
            step.state = StepState::Resolved(serde_json::json!({ "jobRunId": id }));
            self.write_step(&fence.job_run_id, &step)?;
            Ok(Some(Ok(id)))
        });
        match out {
            Ok(Some(_)) if stop == Some(true) => Err(StoreError::Crashed),
            Ok(Some(out)) => Ok(out),
            Ok(None) => Err(StoreError::Fenced),
            Err(err) => Err(unavailable(&err)),
        }
    }

    fn children(&self, job_run_id: &str) -> Vec<Run> {
        self.child_rows(job_run_id).unwrap_or_default()
    }

    fn prune(&mut self, job_run_id: &str) -> bool {
        let out = self.tx(|| {
            let Some(run) = self.locked(job_run_id)?.as_ref().and_then(run_of) else {
                return Ok(false);
            };
            if !run.status.terminal() || self.child_rows(job_run_id)?.iter().any(|c| !c.status.terminal()) {
                return Ok(false);
            }
            for entity in [STEP, SIGNAL] {
                let rows = self
                    .facade
                    .find(entity)?
                    .eq("jobRunId", EValue::string(job_run_id))
                    .disable_authz()
                    .list()?
                    .into_values();
                for row in rows {
                    row.delete(&self.facade)?;
                }
            }
            Ok(true)
        });
        out.unwrap_or_else(|err| {
            tracing::warn!("durable prune: {err}");
            false
        })
    }
}
