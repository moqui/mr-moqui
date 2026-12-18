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

//! The fake durable store and destinations (plan 28 §7 `durable_sim`, plan 20 §6 "Use the fake to cover fault
//! interleavings"). One shared [`Faults`] plan counts every claim, step commit, settle and send, and stops the
//! process at a chosen point, before or after the operation takes effect.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;

use super::durable::{
    canonical_hash, utc_day, Destinations, Fence, NewRun, Receipt, Refusal, Reuse, Run, SendError, Settle, SignalAck,
    SignalRecord, SignalRefusal, Status, StepRecord, StepState, Store, StoreError, Writes, DEFAULT_RETRY_BASE_MS,
    MAX_CHILDREN, MAX_SIGNALS,
};

/// Where the process stops: at operation number `at` (from 0), before or after it takes effect.
#[derive(Clone, Debug, Default)]
pub(super) struct Faults {
    pub(super) count: usize,
    pub(super) stop: Option<(usize, bool)>,
}

impl Faults {
    /// Counts one operation. `Some(after)` when the process stops here.
    fn tick(&mut self) -> Option<bool> {
        let n = self.count;
        self.count += 1;
        match self.stop {
            Some((at, after)) if at == n => {
                self.stop = None;
                Some(after)
            }
            _ => None,
        }
    }
}

pub(super) type SharedFaults = Arc<Mutex<Faults>>;

/// Counts one operation on the shared plan.
pub(super) fn tick(faults: &SharedFaults) -> Option<bool> {
    faults.lock().unwrap_or_else(PoisonError::into_inner).tick()
}

#[derive(Default)]
pub(super) struct MemStore {
    pub(super) clock: i64,
    pub(super) origin: String,
    pub(super) runs: BTreeMap<String, Run>,
    pub(super) steps: HashMap<String, Vec<StepRecord>>,
    /// (scope, request key) to (run, input hash).
    pub(super) receipts: HashMap<(String, String), (String, String)>,
    pub(super) epoch_floor: HashMap<String, String>,
    /// The database rows that database steps write: counters.
    pub(super) table: HashMap<String, i64>,
    /// Signals per run, with the payload hash.
    pub(super) signals: HashMap<String, Vec<(SignalRecord, String)>>,
    pub(super) faults: SharedFaults,
    next_id: u64,
}

impl MemStore {
    pub(super) fn new(clock: i64, faults: SharedFaults) -> Self {
        Self {
            clock,
            origin: "cell-a".into(),
            faults,
            ..Self::default()
        }
    }

    fn stop(&self) -> Option<bool> {
        tick(&self.faults)
    }

    fn check(&self, fence: &Fence) -> Result<(), StoreError> {
        let run = self.runs.get(&fence.job_run_id).ok_or(StoreError::Fenced)?;
        let held = run.status == Status::Running
            && run.generation == fence.generation
            && run.member.as_deref() == Some(fence.member.as_str())
            && run.lease_expires > self.clock;
        if held {
            Ok(())
        } else {
            Err(StoreError::Fenced)
        }
    }

    /// Creates the run and its receipt; the caller checked the rules.
    fn insert_run(&mut self, new: &NewRun) -> String {
        let req = &new.request;
        self.next_id += 1;
        let id = format!("R{:06}", self.next_id);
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
            next_due: self.clock,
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
        self.runs.insert(id.clone(), run);
        self.receipts.insert(
            (req.scope.clone(), req.request_key.clone()),
            (id.clone(), new.input_hash.clone()),
        );
        id
    }

    /// Counts a wake; a waiting run is due now.
    fn wake(&mut self, job_run_id: &str) {
        let now = self.clock;
        if let Some(run) = self.runs.get_mut(job_run_id) {
            run.wakes += 1;
            if matches!(run.status, Status::Waiting | Status::Queued) {
                run.next_due = run.next_due.min(now);
            }
        }
    }

    fn open_children(&self, job_run_id: &str) -> Vec<String> {
        self.runs
            .values()
            .filter(|r| r.parent.as_deref() == Some(job_run_id) && !r.status.terminal())
            .map(|r| r.job_run_id.clone())
            .collect()
    }
}

impl Store for MemStore {
    fn now(&self) -> i64 {
        self.clock
    }

    fn start(&mut self, new: NewRun) -> Result<Receipt, Refusal> {
        let req = &new.request;
        let key = (req.scope.clone(), req.request_key.clone());
        if let Some((id, hash)) = self.receipts.get(&key) {
            return if *hash == new.input_hash {
                Ok(Receipt {
                    job_run_id: id.clone(),
                    epoch: new.key_day.clone(),
                })
            } else {
                Err(Refusal::RequestKeyReused)
            };
        }
        let today = utc_day(self.clock);
        let floor = self.epoch_floor.get(&req.scope).cloned().unwrap_or_default();
        let open = if floor > today { floor } else { today };
        if new.key_day < open {
            return Err(Refusal::HistoryExpired);
        }
        if new.key_day > open {
            return Err(Refusal::BadRequestKey);
        }
        self.epoch_floor.insert(req.scope.clone(), open);
        let same_key = |r: &&Run| r.scope == req.scope && r.business_key == req.business_key;
        if self.runs.values().filter(same_key).any(|r| !r.status.terminal()) {
            return Err(Refusal::BusinessKeyOpen);
        }
        let last = self.runs.values().filter(same_key).max_by_key(|r| r.job_run_id.clone());
        let allowed = match (req.reuse, last) {
            (_, None) | (Reuse::Always, _) => true,
            (Reuse::FailedOnly, Some(last)) => last.status == Status::Failed,
            (Reuse::Never, Some(_)) => false,
        };
        if !allowed {
            return Err(Refusal::BusinessKeyClosed);
        }
        let id = self.insert_run(&new);
        Ok(Receipt {
            job_run_id: id,
            epoch: new.key_day,
        })
    }

    fn claim(
        &mut self,
        member: &str,
        digests: &HashSet<String>,
        lease_ms: i64,
    ) -> Result<Option<(Run, Vec<StepRecord>)>, StoreError> {
        let now = self.clock;
        // Filter by due date and digest before the fetch limit (one), so parked runs cannot starve ready ones
        let due = self.runs.values().find(|r| {
            digests.contains(&r.digest)
                && match r.status {
                    Status::Queued | Status::Waiting => r.next_due <= now,
                    Status::Running => r.lease_expires <= now,
                    _ => false,
                }
        });
        let Some(id) = due.map(|r| r.job_run_id.clone()) else {
            return Ok(None);
        };
        let stop = self.stop();
        if stop == Some(false) {
            return Err(StoreError::Crashed);
        }
        let run = self.runs.get_mut(&id).ok_or(StoreError::Fenced)?;
        let charge = run.status != Status::Waiting;
        if charge && run.attempt >= super::durable::MAX_ATTEMPTS {
            run.status = Status::Failed;
            run.reason = Some(format!("retry exhausted after {} attempts", run.attempt));
            run.member = None;
            return Ok(None);
        }
        if charge {
            run.attempt += 1;
        }
        run.generation += 1;
        run.status = Status::Running;
        run.member = Some(member.to_string());
        run.lease_expires = now + lease_ms;
        run.claims += 1;
        let out = (run.clone(), self.steps.get(&id).cloned().unwrap_or_default());
        if stop == Some(true) {
            return Err(StoreError::Crashed);
        }
        Ok(Some(out))
    }

    fn put_step(&mut self, fence: &Fence, step: StepRecord, writes: Writes) -> Result<(), StoreError> {
        let stop = self.stop();
        if stop == Some(false) {
            return Err(StoreError::Crashed);
        }
        self.check(fence)?;
        let journal = self.steps.entry(fence.job_run_id.clone()).or_default();
        let len = journal.len();
        match journal.get_mut(step.seq) {
            Some(slot) => *slot = step,
            None if step.seq == len => journal.push(step),
            None => return Err(StoreError::Fenced),
        }
        for (key, delta) in writes.0 {
            *self.table.entry(key).or_default() += delta;
        }
        if stop == Some(true) {
            return Err(StoreError::Crashed);
        }
        Ok(())
    }

    fn settle(&mut self, fence: &Fence, settle: Settle) -> Result<(), StoreError> {
        let stop = self.stop();
        if stop == Some(false) {
            return Err(StoreError::Crashed);
        }
        self.check(fence)?;
        let now = self.clock;
        let mut successor = None;
        let run = self.runs.get_mut(&fence.job_run_id).ok_or(StoreError::Fenced)?;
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
            Settle::Continue(new) => {
                run.status = Status::Done;
                successor = Some(new);
            }
        }
        // The generation stays; the lock is released with the run update
        run.member = None;
        run.lease_expires = 0;
        let (status, parent) = (run.status, run.parent.clone());
        if let Some(new) = successor {
            let id = self.insert_run(&new);
            if let Some(run) = self.runs.get_mut(&fence.job_run_id) {
                run.result = Some(serde_json::json!({ "continuedAs": id }));
            }
        } else if let (true, Some(parent)) = (status.terminal(), parent) {
            self.wake(&parent);
        }
        if stop == Some(true) {
            return Err(StoreError::Crashed);
        }
        Ok(())
    }

    fn repair(&mut self, job_run_id: &str) -> bool {
        match self.runs.get_mut(job_run_id) {
            Some(run) if run.status == Status::Stuck => {
                run.status = Status::Queued;
                run.next_due = self.clock;
                run.reason = None;
                true
            }
            _ => false,
        }
    }

    fn run(&self, job_run_id: &str) -> Option<Run> {
        self.runs.get(job_run_id).cloned()
    }

    fn steps(&self, job_run_id: &str) -> Vec<StepRecord> {
        self.steps.get(job_run_id).cloned().unwrap_or_default()
    }

    fn signal(&mut self, job_run_id: &str, name: &str, key: &str, payload: &Value) -> Result<SignalAck, SignalRefusal> {
        let run = self.runs.get(job_run_id).ok_or(SignalRefusal::NoRun)?;
        if run.status.terminal() {
            return Err(SignalRefusal::Closed);
        }
        let hash = canonical_hash(&serde_json::json!([name, payload]));
        let list = self.signals.entry(job_run_id.to_string()).or_default();
        if let Some((_, old)) = list.iter().find(|(s, _)| s.key == key) {
            return if *old == hash {
                Ok(SignalAck::Duplicate)
            } else {
                Err(SignalRefusal::ChangedPayload)
            };
        }
        if list.len() >= MAX_SIGNALS {
            return Err(SignalRefusal::Full);
        }
        let record = SignalRecord {
            key: key.to_string(),
            name: name.to_string(),
            payload: payload.clone(),
            seq: list.len(),
        };
        list.push((record, hash));
        self.wake(job_run_id);
        Ok(SignalAck::Accepted)
    }

    fn signals(&self, job_run_id: &str) -> Vec<SignalRecord> {
        self.signals
            .get(job_run_id)
            .map(|list| list.iter().map(|(s, _)| s.clone()).collect())
            .unwrap_or_default()
    }

    fn cancel(&mut self, job_run_id: &str, kill: bool) -> bool {
        let Some(run) = self.runs.get_mut(job_run_id).filter(|r| !r.status.terminal()) else {
            return false;
        };
        let parent = run.parent.clone();
        if kill {
            run.generation += 1;
            run.status = Status::Canceled;
            run.reason = Some("killed".into());
            run.member = None;
            run.lease_expires = 0;
        } else {
            run.cancel_requested = true;
        }
        if kill {
            if let Some(parent) = parent {
                self.wake(&parent);
            }
        } else {
            self.wake(job_run_id);
        }
        for child in self.open_children(job_run_id) {
            self.cancel(&child, kill);
        }
        true
    }

    fn put_child(
        &mut self,
        fence: &Fence,
        step: StepRecord,
        child: NewRun,
    ) -> Result<Result<String, Refusal>, StoreError> {
        let stop = self.stop();
        if stop == Some(false) {
            return Err(StoreError::Crashed);
        }
        self.check(fence)?;
        let journal_len = self.steps.get(&fence.job_run_id).map_or(0, Vec::len);
        if step.seq != journal_len {
            return Err(StoreError::Fenced);
        }
        let count = self
            .runs
            .values()
            .filter(|r| r.parent.as_deref() == Some(fence.job_run_id.as_str()))
            .count();
        if count >= MAX_CHILDREN {
            return Ok(Err(Refusal::LimitReached));
        }
        let id = self.insert_run(&child);
        let mut step = step;
        step.state = StepState::Resolved(serde_json::json!({ "jobRunId": id }));
        self.steps.entry(fence.job_run_id.clone()).or_default().push(step);
        if stop == Some(true) {
            return Err(StoreError::Crashed);
        }
        Ok(Ok(id))
    }

    fn children(&self, job_run_id: &str) -> Vec<Run> {
        self.runs
            .values()
            .filter(|r| r.parent.as_deref() == Some(job_run_id))
            .cloned()
            .collect()
    }

    fn prune(&mut self, job_run_id: &str) -> bool {
        let closed = self.runs.get(job_run_id).is_some_and(|r| r.status.terminal());
        if !closed || !self.open_children(job_run_id).is_empty() {
            return false;
        }
        self.steps.remove(job_run_id);
        self.signals.remove(job_run_id);
        true
    }
}

/// Fake broker destinations: each one deduplicates by operation key or not, and counts applied effects.
#[derive(Default)]
pub(super) struct SimDest {
    pub(super) dedup: HashMap<String, bool>,
    pub(super) applied: HashMap<String, u32>,
    pub(super) sends: HashMap<String, u32>,
    pub(super) by_key: HashMap<String, Value>,
    /// Answers to give before the real one, per destination.
    pub(super) script: HashMap<String, Vec<SendError>>,
    pub(super) faults: SharedFaults,
}

impl SimDest {
    pub(super) fn new(faults: SharedFaults, dests: &[(&str, bool)]) -> Self {
        Self {
            dedup: dests.iter().map(|(d, x)| ((*d).to_string(), *x)).collect(),
            faults,
            ..Self::default()
        }
    }

    pub(super) fn applied(&self, dest: &str) -> u32 {
        self.applied.get(dest).copied().unwrap_or(0)
    }
}

impl Destinations for SimDest {
    fn dedups(&self, dest: &str) -> bool {
        self.dedup.get(dest).copied().unwrap_or(false)
    }

    fn send(&mut self, dest: &str, op_key: &str, input: &Value) -> Result<Value, SendError> {
        let stop = tick(&self.faults);
        if stop == Some(false) {
            return Err(SendError::Crashed);
        }
        *self.sends.entry(dest.to_string()).or_default() += 1;
        if let Some(next) = self.script.get_mut(dest).filter(|s| !s.is_empty()).map(|s| s.remove(0)) {
            if next == SendError::Lost {
                // Applied, and the reply is lost
                *self.applied.entry(dest.to_string()).or_default() += 1;
                self.by_key
                    .insert(op_key.to_string(), serde_json::json!({"dest": dest, "input": input}));
            }
            return Err(next);
        }
        let value = if let (true, Some(stored)) = (self.dedups(dest), self.by_key.get(op_key)) {
            stored.clone()
        } else {
            *self.applied.entry(dest.to_string()).or_default() += 1;
            let value = serde_json::json!({"dest": dest, "input": input});
            self.by_key.insert(op_key.to_string(), value.clone());
            value
        };
        if stop == Some(true) {
            return Err(SendError::Crashed);
        }
        Ok(value)
    }
}

/// A store the DE0 suite runs on: the fake store and the entity store.
pub(super) trait SimStore: Store {
    fn fresh(clock: i64, faults: SharedFaults) -> Self;
    fn set_clock(&mut self, millis: i64);
    fn advance(&mut self, millis: i64) {
        let at = self.now() + millis;
        self.set_clock(at);
    }
    /// The counter that database steps wrote under `key`.
    fn table(&self, key: &str) -> i64;
    fn run_count(&self) -> usize;
}

impl SimStore for MemStore {
    fn fresh(clock: i64, faults: SharedFaults) -> Self {
        Self::new(clock, faults)
    }

    fn set_clock(&mut self, millis: i64) {
        self.clock = millis;
    }

    fn table(&self, key: &str) -> i64 {
        self.table.get(key).copied().unwrap_or(0)
    }

    fn run_count(&self) -> usize {
        self.runs.len()
    }
}

const COUNTER: &str = "moqui.test.TestEntity";

/// The entity store on a fresh in-memory database. Database steps add to `TestEntity.testNumberInteger` by `testId`.
impl SimStore for super::durable_entity::EntityStore {
    fn fresh(clock: i64, faults: SharedFaults) -> Self {
        use moqui_lib::object::Value as EValue;
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime/components/base/agent-code/entity");
        let facade = moqui_core::testing::open_groups_with_components("logging", &[dir]);
        let mut store = Self::new(facade, "cell-a")
            .with_writes(Box::new(|facade, key, delta| {
                let old = facade
                    .find(COUNTER)?
                    .eq("testId", EValue::string(key))
                    .for_update(true)
                    .disable_authz()
                    .one()?;
                let mut row = match old {
                    Some(row) => row,
                    None => {
                        let mut row = facade.make_value(COUNTER)?;
                        row.set("testId", EValue::string(key));
                        row
                    }
                };
                let now = match row.get("testNumberInteger") {
                    Some(EValue::I64(n)) => *n,
                    Some(EValue::I32(n)) => i64::from(*n),
                    _ => 0,
                };
                row.set("testNumberInteger", EValue::I64(now + delta));
                row.create_or_update(facade)
            }))
            .with_stop(Box::new(move || tick(&faults)));
        Self::set_clock(&mut store, clock);
        store
    }

    fn set_clock(&mut self, millis: i64) {
        Self::set_clock(self, millis);
    }

    fn table(&self, key: &str) -> i64 {
        use moqui_lib::object::Value as EValue;
        let row = self
            .facade()
            .find(COUNTER)
            .and_then(|f| f.eq("testId", EValue::string(key)).disable_authz().one())
            .expect("counter read");
        match row.as_ref().and_then(|r| r.get("testNumberInteger")) {
            Some(EValue::I64(n)) => *n,
            Some(EValue::I32(n)) => i64::from(*n),
            _ => 0,
        }
    }

    fn run_count(&self) -> usize {
        let count = self
            .facade()
            .find(super::durable_entity::RUN)
            .and_then(|f| f.disable_authz().count())
            .expect("run count");
        usize::try_from(count).unwrap_or(usize::MAX)
    }
}
