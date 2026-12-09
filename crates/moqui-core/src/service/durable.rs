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

//! Durable service runs, DE0 (plans/agent-code 28, IP-1.4): a durable start with scoped receipts, fenced claims, a
//! step journal that replays in order, external steps that commit `Prepared` and `Dispatching` before a send, retries
//! with a bounded backoff, and timers. The formal model is `formal/DurableStep.tla`.
//!
//! The engine talks to storage only through [`Store`]. Every worker mutation carries a [`Fence`] (run, generation,
//! member); the store refuses a mutation whose generation is not current or whose lease lapsed. A coordinator is a
//! registered Rust function: it reaches the outside only through [`Ctx`] steps, so a replay sees the same inputs.
//!
//! Rules kept here (28 §4): replay compares sequence, step ID and a SHA-256 hash of the canonical service, kind and
//! input, and marks the run `Stuck` on any difference, a duplicate step ID or an early return. An external step whose
//! outcome is unknown is sent again only when the destination deduplicates by the operation key; otherwise the run
//! parks in `Stuck`. A park is a typed outcome: after it, every further step call returns the same outcome, and a
//! coordinator that returns `Ok` after a park still parks.
//!
//! The entity-backed store is [`super::durable_entity::EntityStore`].
//!
//! Not in DE0 (DE1 and later): signals, children, cancel, continue as new, payload blobs and envelope encryption.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// Attempts per run, the first one included (28 §4 rule 4).
pub const MAX_ATTEMPTS: u32 = 5;
/// Steps per journal (28 §4 rule 7).
pub const MAX_STEPS: usize = 10_000;
/// Canonical bytes per input or result (28 §4 rule 6).
pub const MAX_PAYLOAD: usize = 2 * 1024 * 1024;
/// The retry base when the run names none: five minutes (28 §4 rule 4).
pub const DEFAULT_RETRY_BASE_MS: i64 = 5 * 60 * 1000;
/// The generic job lease (28 §2).
pub const LEASE_MS: i64 = 180_000;
/// Request key bytes, the day and the nonce (28 §3.1).
pub const MAX_REQUEST_KEY: usize = 128;

/// A durable run's status (28 §2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    Queued,
    Running,
    Waiting,
    Stuck,
    Done,
    Failed,
    Canceled,
}

impl Status {
    #[must_use]
    pub fn terminal(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Canceled)
    }
}

/// What a step records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    /// A database step: stored only with its committed result.
    Db,
    /// An external effect through the broker: `Prepared`, `Dispatching`, `Resolved`.
    External,
    /// A timer: `Pending` with its deadline, then `Resolved`.
    Timer,
    /// A generated value (`now`, `uuid`): stored once, the same on replay.
    Value,
}

/// A step's stored state (28 §4, "Store `Pending` and `Resolved` ...").
#[derive(Clone, Debug, PartialEq)]
pub enum StepState {
    Pending { deadline: i64 },
    Prepared,
    Dispatching,
    Resolved(Value),
}

/// One journal row, `ServiceJobRunStep` keyed by run and step ID, unique by run and sequence.
#[derive(Clone, Debug, PartialEq)]
pub struct StepRecord {
    pub seq: usize,
    pub step_id: String,
    pub kind: StepKind,
    pub args_hash: String,
    /// The operation key: stable across attempts and takeover (28 §3.2).
    pub op_key: String,
    pub state: StepState,
}

/// A run row with its lock fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub job_run_id: String,
    pub service: String,
    /// The coordinator digest pinned at start (28 §4 rule 8).
    pub digest: String,
    pub scope: String,
    pub business_key: String,
    pub request_key: String,
    pub input_hash: String,
    pub params: Value,
    /// The immutable origin cell, part of every step key.
    pub origin: String,
    pub status: Status,
    pub generation: u64,
    /// Attempts charged so far.
    pub attempt: u32,
    pub next_due: i64,
    pub lease_expires: i64,
    pub member: Option<String>,
    pub deadline: Option<i64>,
    pub retry_base_ms: i64,
    /// The sampled delay of each failure, recorded once.
    pub delays: Vec<i64>,
    pub result: Option<Value>,
    pub reason: Option<String>,
    /// Claims so far, for tests and diagnostics.
    pub claims: u32,
}

/// A start request (28 §3.1). The actor and scope come from authenticated context, never from the input.
#[derive(Clone, Debug)]
pub struct StartRequest {
    pub service: String,
    pub scope: String,
    pub business_key: String,
    /// `YYYY-MM-DD:nonce`, at most [`MAX_REQUEST_KEY`] bytes.
    pub request_key: String,
    pub params: Value,
    pub deadline: Option<i64>,
    pub retry_base_ms: Option<i64>,
}

/// The receipt of a durable start. Provisional until the caller's transaction commits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub job_run_id: String,
    /// The open epoch (UTC day) the key was admitted in.
    pub epoch: String,
}

/// Why a start is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotRegistered,
    BadRequestKey,
    /// The key's day is before the scope's open epoch and no receipt exists.
    HistoryExpired,
    /// The request key was used for a different input.
    RequestKeyReused,
    /// Another request holds the open run for this business key.
    BusinessKeyOpen,
    /// The last run for this key ended and the reuse policy (`failedOnly`) refuses a new one.
    BusinessKeyClosed,
    TooLarge,
    /// The store could not be read or written; the start did not happen.
    Unavailable,
}

/// A worker's right to mutate a run: the generation it claimed and its member name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fence {
    pub job_run_id: String,
    pub generation: u64,
    pub member: String,
}

/// A refused store mutation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// The fence is stale: another generation holds the run, or the lease lapsed.
    Fenced,
    /// The process stopped (fault injection only).
    Crashed,
    /// The database refused or lost the call. The worker drops the run; its lease lapses and another member takes it.
    Unavailable,
}

/// How a worker ends its hold on a run.
#[derive(Clone, Debug, PartialEq)]
pub enum Settle {
    Done(Value),
    Failed(String),
    Stuck(String),
    Wait { due: i64 },
    Retry { due: i64, delay: i64, reason: String },
}

/// A database step's writes, committed with its result in one transaction. The fake store applies them as counter
/// increments; the entity store maps a step to its entity transaction.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Writes(pub Vec<(String, i64)>);

impl Writes {
    pub fn add(&mut self, key: &str, delta: i64) {
        self.0.push((key.to_string(), delta));
    }
}

/// A new run, validated by [`start`]; the store applies the uniqueness rules in one transaction.
#[derive(Clone, Debug)]
pub struct NewRun {
    pub request: StartRequest,
    pub digest: String,
    pub input_hash: String,
    pub key_day: String,
}

/// Storage of runs and journals. Every method is one transaction.
pub trait Store {
    /// The database time in milliseconds.
    fn now(&self) -> i64;
    /// Admits a start: the scoped request key is unique, one run is open per scope and business key, and a new key
    /// is admitted only in the current open epoch.
    ///
    /// # Errors
    /// [`Refusal`] when a rule refuses the start.
    fn start(&mut self, new: NewRun) -> Result<Receipt, Refusal>;
    /// Claims one due run whose digest is in `digests`: a new generation, `Running`, and a lease. A queued run or a
    /// takeover charges an attempt; a wake from `Waiting` continues the attempt. A run past its attempts fails.
    ///
    /// # Errors
    /// [`StoreError::Crashed`] under fault injection.
    fn claim(
        &mut self,
        member: &str,
        digests: &HashSet<String>,
        lease_ms: i64,
    ) -> Result<Option<(Run, Vec<StepRecord>)>, StoreError>;
    /// Inserts or replaces the step at `step.seq`, with the writes of a database step, under the fence.
    ///
    /// # Errors
    /// [`StoreError::Fenced`] when the fence is stale.
    fn put_step(&mut self, fence: &Fence, step: StepRecord, writes: Writes) -> Result<(), StoreError>;
    /// Ends the hold: updates the run and releases its lock together.
    ///
    /// # Errors
    /// [`StoreError::Fenced`] when the fence is stale.
    fn settle(&mut self, fence: &Fence, settle: Settle) -> Result<(), StoreError>;
    /// Authorized repair of a `Stuck` run: queue it again, keeping its journal.
    fn repair(&mut self, job_run_id: &str) -> bool;
    fn run(&self, job_run_id: &str) -> Option<Run>;
    fn steps(&self, job_run_id: &str) -> Vec<StepRecord>;
}

/// A destination's answer to a send.
#[derive(Clone, Debug, PartialEq)]
pub enum SendError {
    /// The destination proves it did not apply the call (a typed retryable reject).
    NotApplied(String),
    /// A typed refusal: fail without retry.
    Refused(String),
    /// The reply was lost: the outcome is unknown.
    Lost,
    /// The process stopped (fault injection only).
    Crashed,
}

/// The broker's destinations, as the engine sees them.
pub trait Destinations {
    /// Does the destination deduplicate by operation key.
    fn dedups(&self, dest: &str) -> bool;
    /// Sends one call under its operation key.
    ///
    /// # Errors
    /// [`SendError`] as the destination answers.
    fn send(&mut self, dest: &str, op_key: &str, input: &Value) -> Result<Value, SendError>;
}

/// A coordinator's control outcome. Coordinators propagate it with `?`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Flow {
    /// Park until `due` (a timer).
    Park { due: i64 },
    /// Replay mismatch or an unknown external outcome: keep the journal and wait for repair.
    Stuck(String),
    /// A typed refusal: fail without retry.
    Refused(String),
    /// A retryable fault.
    Retry(String),
    /// A step transaction ran past its deadline: its writes roll back and the run retries.
    Timeout(String),
    /// The worker lost the run (stale fence or a stop). Nothing more is written.
    Lost,
}

/// A registered coordinator.
pub type Coordinator = fn(&mut Ctx<'_>, &Value) -> Result<Value, Flow>;

/// One registration: the full service name, the digest of the coordinator and its replay dependencies, the function.
#[derive(Clone)]
pub struct Registration {
    pub service: String,
    pub digest: String,
    pub coordinator: Coordinator,
}

/// The coordinators this worker can run. A run is claimed only by a worker that has its digest.
#[derive(Clone, Default)]
pub struct Registry {
    by_service: HashMap<String, Registration>,
}

impl Registry {
    pub fn register(&mut self, service: &str, digest: &str, coordinator: Coordinator) {
        self.by_service.insert(
            service.to_string(),
            Registration {
                service: service.to_string(),
                digest: digest.to_string(),
                coordinator,
            },
        );
    }

    #[must_use]
    pub fn get(&self, service: &str) -> Option<&Registration> {
        self.by_service.get(service)
    }

    #[must_use]
    pub fn digests(&self) -> HashSet<String> {
        self.by_service.values().map(|r| r.digest.clone()).collect()
    }
}

/// SHA-256 of the canonical JSON (sorted keys), lower-case hex.
#[must_use]
pub fn canonical_hash(value: &Value) -> String {
    moqui_lib::codec::hex_encode(&Sha256::digest(value.to_string().as_bytes()))
}

/// The operation key of a step: origin, run and step ID (28 §3.2).
#[must_use]
pub fn step_key(origin: &str, job_run_id: &str, step_id: &str) -> String {
    canonical_hash(&json!([origin, job_run_id, step_id]))
}

/// The UTC day of a database time, `YYYY-MM-DD`.
#[must_use]
pub fn utc_day(millis: i64) -> String {
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm)
    let z = millis.div_euclid(86_400_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Validates and admits a durable start (28 §3.1).
///
/// # Errors
/// [`Refusal`] for an unregistered service, a bad or expired key, a reused key or an open business key.
pub fn start(store: &mut dyn Store, registry: &Registry, request: StartRequest) -> Result<Receipt, Refusal> {
    let registration = registry.get(&request.service).ok_or(Refusal::NotRegistered)?;
    let (day, nonce) = request.request_key.split_once(':').ok_or(Refusal::BadRequestKey)?;
    let day_ok = day.len() == 10 && jiff::civil::Date::strptime("%Y-%m-%d", day).is_ok();
    if request.request_key.len() > MAX_REQUEST_KEY || nonce.is_empty() || !day_ok {
        return Err(Refusal::BadRequestKey);
    }
    if request.params.to_string().len() > MAX_PAYLOAD {
        return Err(Refusal::TooLarge);
    }
    // The hash is derived here, never taken from the caller
    let input_hash = canonical_hash(&json!({
        "service": request.service,
        "businessKey": request.business_key,
        "params": request.params,
        "options": {"deadline": request.deadline, "retryBase": request.retry_base_ms},
    }));
    let new = NewRun {
        digest: registration.digest.clone(),
        input_hash,
        key_day: day.to_string(),
        request,
    };
    store.start(new)
}

/// The context a coordinator runs in. Every outside input goes through a step here.
pub struct Ctx<'a> {
    store: &'a mut dyn Store,
    dest: &'a mut dyn Destinations,
    fence: Fence,
    run: Run,
    journal: Vec<StepRecord>,
    next: usize,
    seen: HashSet<String>,
    halted: Option<Flow>,
}

impl Ctx<'_> {
    /// The run this coordinator serves.
    #[must_use]
    pub fn job_run_id(&self) -> &str {
        &self.run.job_run_id
    }

    /// The operation key of `step_id` in this run.
    #[must_use]
    pub fn step_key(&self, step_id: &str) -> String {
        step_key(&self.run.origin, &self.run.job_run_id, step_id)
    }

    fn halt(&mut self, flow: Flow) -> Flow {
        if self.halted.is_none() {
            self.halted = Some(flow.clone());
        }
        flow
    }

    fn lost(&mut self, _err: StoreError) -> Flow {
        self.halt(Flow::Lost)
    }

    /// Opens step `step_id`: checks the replay position and returns the stored record, if any.
    fn begin(&mut self, step_id: &str, kind: StepKind, service: &str, input: &Value) -> Result<StepRecord, Flow> {
        if let Some(flow) = &self.halted {
            return Err(flow.clone());
        }
        if input.to_string().len() > MAX_PAYLOAD {
            return Err(self.halt(Flow::Refused(format!("step {step_id}: input over {MAX_PAYLOAD} bytes"))));
        }
        if !self.seen.insert(step_id.to_string()) {
            return Err(self.halt(Flow::Stuck(format!("duplicate step id {step_id}"))));
        }
        let seq = self.next;
        if seq >= MAX_STEPS {
            return Err(self.halt(Flow::Refused("history_limit".into())));
        }
        self.next += 1;
        let args_hash = canonical_hash(&json!({"service": service, "kind": format!("{kind:?}"), "input": input}));
        if let Some(stored) = self.journal.get(seq) {
            if stored.step_id != step_id || stored.args_hash != args_hash || stored.kind != kind {
                return Err(self.halt(Flow::Stuck(format!(
                    "replay mismatch at step {seq}: stored {}, called {step_id}",
                    stored.step_id
                ))));
            }
            return Ok(stored.clone());
        }
        Ok(StepRecord {
            seq,
            step_id: step_id.to_string(),
            kind,
            args_hash,
            op_key: self.step_key(step_id),
            state: StepState::Prepared,
        })
    }

    fn put(&mut self, record: StepRecord, writes: Writes) -> Result<(), Flow> {
        if let Err(err) = self.store.put_step(&self.fence, record.clone(), writes) {
            return Err(self.lost(err));
        }
        match self.journal.get_mut(record.seq) {
            Some(slot) => *slot = record,
            None => self.journal.push(record),
        }
        Ok(())
    }

    fn is_new(&self, record: &StepRecord) -> bool {
        record.seq >= self.journal.len()
    }

    /// A database step: `body` runs once, and its writes and result commit together under the fence. A replay returns
    /// the stored result. A [`Flow::Timeout`] from `body` rolls its writes back and retries the run.
    ///
    /// # Errors
    /// The [`Flow`] that ends or parks the run.
    pub fn db_step(
        &mut self,
        step_id: &str,
        service: &str,
        input: &Value,
        body: impl FnOnce(&mut Writes) -> Result<Value, Flow>,
    ) -> Result<Value, Flow> {
        let mut record = self.begin(step_id, StepKind::Db, service, input)?;
        if !self.is_new(&record) {
            return match record.state {
                StepState::Resolved(value) => Ok(value),
                _ => Err(self.halt(Flow::Stuck(format!("database step {step_id} has no result")))),
            };
        }
        let mut writes = Writes::default();
        let value = match body(&mut writes) {
            Ok(value) => value,
            Err(Flow::Timeout(reason)) => {
                return Err(self.halt(Flow::Retry(format!("step {step_id} timed out: {reason}"))))
            }
            Err(flow) => return Err(self.halt(flow)),
        };
        record.state = StepState::Resolved(value.clone());
        self.put(record, writes)?;
        Ok(value)
    }

    /// An external step through the broker: commit `Prepared`, then `Dispatching`, then send under the operation key,
    /// then commit the result. A recovered `Dispatching` step is sent again only to a deduplicating destination.
    ///
    /// # Errors
    /// The [`Flow`] that ends or parks the run.
    pub fn external(&mut self, step_id: &str, dest: &str, input: &Value) -> Result<Value, Flow> {
        let mut record = self.begin(step_id, StepKind::External, dest, input)?;
        match record.state.clone() {
            StepState::Resolved(value) if !self.is_new(&record) => {
                if let Some(reason) = value.get("refused").and_then(Value::as_str) {
                    return Err(self.halt(Flow::Refused(reason.to_string())));
                }
                return Ok(value);
            }
            StepState::Dispatching if !self.dest.dedups(dest) => {
                return Err(self.halt(Flow::Stuck(format!(
                    "step {step_id}: unknown outcome of a send, and {dest} does not deduplicate"
                ))));
            }
            StepState::Dispatching => {}
            _ => {
                if self.is_new(&record) {
                    record.state = StepState::Prepared;
                    self.put(record.clone(), Writes::default())?;
                }
                record.state = StepState::Dispatching;
                self.put(record.clone(), Writes::default())?;
            }
        }
        match self.dest.send(dest, &record.op_key, input) {
            Ok(value) => {
                record.state = StepState::Resolved(value.clone());
                self.put(record, Writes::default())?;
                Ok(value)
            }
            Err(SendError::NotApplied(reason)) => {
                // Proof the call did not apply: the next attempt may send again
                record.state = StepState::Prepared;
                self.put(record, Writes::default())?;
                Err(self.halt(Flow::Retry(format!("step {step_id}: {reason}"))))
            }
            Err(SendError::Refused(reason)) => {
                record.state = StepState::Resolved(json!({ "refused": reason }));
                self.put(record, Writes::default())?;
                Err(self.halt(Flow::Refused(reason)))
            }
            Err(SendError::Lost) if self.dest.dedups(dest) => Err(self.halt(Flow::Retry(format!(
                "step {step_id}: reply lost; send again under the same key"
            )))),
            Err(SendError::Lost) => Err(self.halt(Flow::Stuck(format!(
                "step {step_id}: reply lost, and {dest} does not deduplicate"
            )))),
            Err(SendError::Crashed) => Err(self.halt(Flow::Lost)),
        }
    }

    /// A timer: parks the run until `seconds` after the first call, then returns `{"timeout": true}`. The deadline is
    /// computed once from database time and kept across recovery.
    ///
    /// # Errors
    /// [`Flow::Park`] until the deadline, or the [`Flow`] that ends the run.
    pub fn sleep(&mut self, step_id: &str, seconds: i64) -> Result<Value, Flow> {
        let mut record = self.begin(step_id, StepKind::Timer, "sleep", &json!({ "seconds": seconds }))?;
        let deadline = match record.state.clone() {
            StepState::Resolved(value) if !self.is_new(&record) => return Ok(value),
            StepState::Pending { deadline } if !self.is_new(&record) => deadline,
            _ => {
                let deadline = self.store.now().saturating_add(seconds.saturating_mul(1000));
                record.state = StepState::Pending { deadline };
                self.put(record.clone(), Writes::default())?;
                deadline
            }
        };
        if self.store.now() < deadline {
            return Err(self.halt(Flow::Park { due: deadline }));
        }
        let value = json!({ "timeout": true });
        record.state = StepState::Resolved(value.clone());
        self.put(record, Writes::default())?;
        Ok(value)
    }

    fn value_step(&mut self, step_id: &str, name: &str, make: impl FnOnce(&Self) -> Value) -> Result<Value, Flow> {
        let mut record = self.begin(step_id, StepKind::Value, name, &Value::Null)?;
        if let StepState::Resolved(value) = &record.state {
            if !self.is_new(&record) {
                return Ok(value.clone());
            }
        }
        let value = make(self);
        record.state = StepState::Resolved(value.clone());
        self.put(record, Writes::default())?;
        Ok(value)
    }

    /// The database time, stored once as a step.
    ///
    /// # Errors
    /// The [`Flow`] that ends the run.
    pub fn now(&mut self, step_id: &str) -> Result<Value, Flow> {
        self.value_step(step_id, "now", |ctx| Value::from(ctx.store.now()))
    }

    /// A random UUID, stored once as a step.
    ///
    /// # Errors
    /// The [`Flow`] that ends the run.
    pub fn uuid(&mut self, step_id: &str) -> Result<Value, Flow> {
        self.value_step(step_id, "uuid", |_| {
            let mut b = [0_u8; 16];
            // A failed read leaves zeros; the value is still stored once and replayed
            let _ = getrandom::fill(&mut b);
            b[6] = (b[6] & 0x0f) | 0x40;
            b[8] = (b[8] & 0x3f) | 0x80;
            let h = moqui_lib::codec::hex_encode(&b);
            Value::from(format!(
                "{}-{}-{}-{}-{}",
                &h[..8],
                &h[8..12],
                &h[12..16],
                &h[16..20],
                &h[20..]
            ))
        })
    }
}

/// The retry decision after a retryable fault (28 §4 rule 4): the delay is sampled between the base and a ceiling
/// that doubles per failure up to 100 times the base. Past the attempts or the deadline the run fails.
#[must_use]
pub fn retry_settle(run: &Run, now: i64, reason: String) -> Settle {
    if run.attempt >= MAX_ATTEMPTS {
        return Settle::Failed(format!("retry exhausted after {} attempts: {reason}", run.attempt));
    }
    let base = run.retry_base_ms.max(1);
    let shift = run.attempt.min(16);
    let ceiling = base.saturating_mul(1_i64 << shift).min(base.saturating_mul(100));
    let span = u64::try_from(ceiling - base + 1).unwrap_or(1);
    let seed = Sha256::digest(format!("{}|{}", run.job_run_id, run.attempt).as_bytes());
    let mut first = [0_u8; 8];
    first.copy_from_slice(&seed[..8]);
    let delay = base + i64::try_from(u64::from_le_bytes(first) % span).unwrap_or(0);
    let due = now.saturating_add(delay);
    if run.deadline.is_some_and(|d| due > d) {
        return Settle::Failed(format!("the next retry falls after the deadline: {reason}"));
    }
    Settle::Retry { due, delay, reason }
}

/// One worker pass: claim one due run, run its coordinator from the journal, and settle it. Returns the run and the
/// status it settled in, or `None` when nothing was due or the worker lost the run.
pub fn work_once(
    store: &mut dyn Store,
    registry: &Registry,
    dest: &mut dyn Destinations,
    member: &str,
    lease_ms: i64,
) -> Option<(String, Status)> {
    let (run, journal) = store.claim(member, &registry.digests(), lease_ms).ok()??;
    let registration = registry.get(&run.service).filter(|r| r.digest == run.digest)?;
    let fence = Fence {
        job_run_id: run.job_run_id.clone(),
        generation: run.generation,
        member: member.to_string(),
    };
    let params = run.params.clone();
    let mut ctx = Ctx {
        store,
        dest,
        fence: fence.clone(),
        run,
        journal,
        next: 0,
        seen: HashSet::new(),
        halted: None,
    };
    let out = (registration.coordinator)(&mut ctx, &params);
    // A park or a fault the coordinator swallowed still decides the outcome
    let out = match (out, ctx.halted.take()) {
        (Ok(_), Some(flow)) => Err(flow),
        (out, _) => out,
    };
    let (consumed, stored) = (ctx.next, ctx.journal.len());
    let run = ctx.run;
    let store = ctx.store;
    let settle = match out {
        Ok(_) if consumed < stored => Settle::Stuck(format!("returned after {consumed} of {stored} stored steps")),
        Ok(value) if value.to_string().len() > MAX_PAYLOAD => Settle::Failed("result too large".into()),
        Ok(value) => Settle::Done(value),
        Err(Flow::Park { due }) => Settle::Wait { due },
        Err(Flow::Stuck(reason)) => Settle::Stuck(reason),
        Err(Flow::Refused(reason)) => Settle::Failed(reason),
        Err(Flow::Retry(reason) | Flow::Timeout(reason)) => retry_settle(&run, store.now(), reason),
        Err(Flow::Lost) => return None,
    };
    let status = match &settle {
        Settle::Done(_) => Status::Done,
        Settle::Failed(_) => Status::Failed,
        Settle::Stuck(_) => Status::Stuck,
        Settle::Wait { .. } => Status::Waiting,
        Settle::Retry { .. } => Status::Queued,
    };
    store.settle(&fence, settle).ok()?;
    Some((fence.job_run_id, status))
}
