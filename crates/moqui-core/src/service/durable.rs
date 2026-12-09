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
//! DE1 (IP-2.5) adds signals, durable children, cancel and kill, continue as new, the start reuse policy, signal and
//! child limits, and a read-only replay check ([`verify_replay`]). A signal is consumed when a journal step resolves
//! with its key, so consumption commits with the step. A run counts its wakes (signals and child ends); a park that
//! saw fewer wakes than the run now holds is queued again at once, so a signal that lands while the run works is not
//! lost.
//!
//! Not here yet: payload blobs, envelope encryption, wait-slot reservations per project and producer binding.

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
/// Signals accepted per run (28 §4, DE-LIMITS). Continue as new to go past it.
pub const MAX_SIGNALS: usize = 1000;
/// Children started per run (28 §4 rule 10, DE-LIMITS).
pub const MAX_CHILDREN: usize = 1000;
/// New steps a coordinator may take after a cancel request, once it asks for cleanup (28 §4 rule 9).
pub const CLEANUP_STEPS: usize = 16;
/// The due time of a park with no deadline: only a wake ends it.
pub const NEVER: i64 = i64::MAX;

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
    /// A wait for a named signal: `Pending` with its deadline, then `Resolved` with the signal or a timeout.
    Signal,
    /// A child start: resolved with the child run ID in the transaction that creates the child.
    Child,
    /// A wait for a child to end: resolved with its final status and result.
    Join,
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
    /// The parent run of a durable child.
    pub parent: Option<String>,
    /// The run this one continues as new.
    pub continued_from: Option<String>,
    /// Signals and child ends so far.
    pub wakes: u64,
    /// A committed cancel request (28 §4 rule 9).
    pub cancel_requested: bool,
}

/// What a new request may do with a business key whose last run ended (28 §3.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reuse {
    /// A new run only after a failed one.
    #[default]
    FailedOnly,
    Always,
    Never,
}

/// A start request (28 §3.1). The actor and scope come from authenticated context, never from the input.
#[derive(Clone, Debug, PartialEq)]
pub struct StartRequest {
    pub service: String,
    pub scope: String,
    pub business_key: String,
    /// `YYYY-MM-DD:nonce`, at most [`MAX_REQUEST_KEY`] bytes.
    pub request_key: String,
    pub params: Value,
    pub deadline: Option<i64>,
    pub retry_base_ms: Option<i64>,
    pub reuse: Reuse,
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
    /// A run limit refuses the start: children per run (DE-LIMITS).
    LimitReached,
    /// The store could not be read or written; the start did not happen.
    Unavailable,
}

/// A signal accepted by a run.
#[derive(Clone, Debug, PartialEq)]
pub struct SignalRecord {
    /// Unique per run: a retry with the same key and payload is a duplicate.
    pub key: String,
    pub name: String,
    pub payload: Value,
    /// The arrival order in the run, from 0.
    pub seq: usize,
}

/// A signal's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalAck {
    Accepted,
    /// The same key and payload came before.
    Duplicate,
}

/// Why a signal is refused. Nothing is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalRefusal {
    NoRun,
    /// The run ended.
    Closed,
    /// The run's service did not register this signal name.
    NotRegistered,
    BadKey,
    /// The key came before with another payload.
    ChangedPayload,
    /// The run holds [`MAX_SIGNALS`].
    Full,
    TooLarge,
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
    /// Park until `due`. `wakes` is the wake count the worker saw: when the run holds more, it is due at once.
    Wait {
        due: i64,
        wakes: u64,
    },
    Retry {
        due: i64,
        delay: i64,
        reason: String,
    },
    /// End after a cancel request.
    Canceled(String),
    /// Close the run as done and start its successor in the same transaction (28 §4 rule 7).
    Continue(Box<NewRun>),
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
#[derive(Clone, Debug, PartialEq)]
pub struct NewRun {
    pub request: StartRequest,
    pub digest: String,
    pub input_hash: String,
    pub key_day: String,
    pub parent: Option<String>,
    pub continued_from: Option<String>,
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
    /// Accepts a signal for an open run: unique key per run, at most [`MAX_SIGNALS`]. Counts a wake and makes a
    /// waiting run due.
    ///
    /// # Errors
    /// [`SignalRefusal`] when a rule refuses it; nothing is written.
    fn signal(&mut self, job_run_id: &str, name: &str, key: &str, payload: &Value) -> Result<SignalAck, SignalRefusal>;
    /// The run's signals in arrival order.
    fn signals(&self, job_run_id: &str) -> Vec<SignalRecord>;
    /// A cancel request, or a kill. A cancel sets the flag and makes the run due. A kill advances the generation and
    /// closes the run without cleanup. Both pass to unfinished children. `false` when the run is missing or ended.
    fn cancel(&mut self, job_run_id: &str, kill: bool) -> bool;
    /// Starts a child and resolves the parent's step with `{"jobRunId": child}` in one transaction, under the
    /// parent's fence. At most [`MAX_CHILDREN`] per parent.
    ///
    /// # Errors
    /// [`StoreError::Fenced`] when the fence is stale; `Ok(Err(_))` when a rule refuses the child.
    fn put_child(
        &mut self,
        fence: &Fence,
        step: StepRecord,
        child: NewRun,
    ) -> Result<Result<String, Refusal>, StoreError>;
    /// The children of a run, successors included.
    fn children(&self, job_run_id: &str) -> Vec<Run>;
    /// Deletes the journal and the signals of a closed run (DE2 archive). The run row and its receipt stay, so the
    /// start rules still hold. `false` when the run is missing, open, or has an open child.
    fn prune(&mut self, job_run_id: &str) -> bool;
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
#[derive(Clone, Debug, PartialEq)]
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
    /// A cancel request stops the run before a new step.
    Canceled,
    /// Continue as new with these parameters.
    Continue(Value),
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
    signals: HashMap<String, HashSet<String>>,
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

    /// Allows signal `name` for runs of `service` (28 §3.1 "Require a registered signal name").
    pub fn register_signal(&mut self, service: &str, name: &str) {
        self.signals
            .entry(service.to_string())
            .or_default()
            .insert(name.to_string());
    }

    #[must_use]
    pub fn allows_signal(&self, service: &str, name: &str) -> bool {
        self.signals.get(service).is_some_and(|names| names.contains(name))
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
    let new = admit(registry, request)?;
    store.start(new)
}

/// Checks a request and derives its hash and digest.
fn admit(registry: &Registry, request: StartRequest) -> Result<NewRun, Refusal> {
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
    Ok(NewRun {
        digest: registration.digest.clone(),
        input_hash,
        key_day: day.to_string(),
        request,
        parent: None,
        continued_from: None,
    })
}

/// A request key in the current epoch with a nonce derived from `seed`.
fn derived_key(now: i64, seed: &str) -> String {
    let nonce = canonical_hash(&Value::from(seed));
    format!("{}:{}", utc_day(now), &nonce[..64])
}

/// A cancel request (`kill: false`) or a kill (28 §4 rule 9). The caller authorizes it. `false` when the run is
/// missing or ended.
pub fn cancel(store: &mut dyn Store, job_run_id: &str, kill: bool) -> bool {
    store.cancel(job_run_id, kill)
}

/// Sends a signal to a run (28 §3.1, §4). The signal name must be registered for the run's service.
///
/// # Errors
/// [`SignalRefusal`] when a rule refuses it.
pub fn signal(
    store: &mut dyn Store,
    registry: &Registry,
    job_run_id: &str,
    name: &str,
    key: &str,
    payload: &Value,
) -> Result<SignalAck, SignalRefusal> {
    let run = store.run(job_run_id).ok_or(SignalRefusal::NoRun)?;
    if !registry.allows_signal(&run.service, name) {
        return Err(SignalRefusal::NotRegistered);
    }
    if key.is_empty() || key.len() > MAX_REQUEST_KEY {
        return Err(SignalRefusal::BadKey);
    }
    if payload.to_string().len() > MAX_PAYLOAD {
        return Err(SignalRefusal::TooLarge);
    }
    store.signal(job_run_id, name, key, payload)
}

/// The context a coordinator runs in. Every outside input goes through a step here.
pub struct Ctx<'a> {
    store: &'a mut dyn Store,
    dest: &'a mut dyn Destinations,
    registry: &'a Registry,
    fence: Fence,
    run: Run,
    journal: Vec<StepRecord>,
    signals: Vec<SignalRecord>,
    next: usize,
    seen: HashSet<String>,
    halted: Option<Flow>,
    /// New steps left after a cancel request; `None` until the coordinator asks for cleanup.
    cleanup: Option<usize>,
    /// A read-only replay check: the first step past the resolved journal ends it.
    verify: bool,
    /// Stored steps that matched.
    matched: usize,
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

    /// Whether a cancel request is committed. Reads the run again.
    pub fn cancel_requested(&mut self) -> bool {
        if !self.run.cancel_requested {
            self.run.cancel_requested = self.store.run(&self.run.job_run_id).is_some_and(|r| r.cancel_requested);
        }
        self.run.cancel_requested
    }

    /// After a cancel request, allows up to [`CLEANUP_STEPS`] new steps and clears the halt so they can run. The
    /// run still ends as canceled.
    pub fn cleanup(&mut self) {
        if self.cleanup.is_none() {
            self.cleanup = Some(CLEANUP_STEPS);
        }
        if self.halted == Some(Flow::Canceled) {
            self.halted = None;
        }
    }

    /// Parks until `due`, or ends the run when a cancel is committed and no cleanup runs.
    fn park(&mut self, due: i64) -> Flow {
        if self.cleanup.is_none() && self.cancel_requested() {
            return self.halt(Flow::Canceled);
        }
        self.halt(Flow::Park { due })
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
            self.matched += 1;
            if self.verify && !matches!(stored.state, StepState::Resolved(_)) {
                return Err(self.halt(Flow::Lost));
            }
            return Ok(stored.clone());
        }
        if self.verify {
            return Err(self.halt(Flow::Lost));
        }
        // a committed cancel stops every new action, except a bounded cleanup (28 §4 rule 9)
        if self.cancel_requested() {
            match self.cleanup {
                Some(left) if left > 0 => self.cleanup = Some(left - 1),
                _ => return Err(self.halt(Flow::Canceled)),
            }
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
                return Err(self.halt(Flow::Retry(format!("step {step_id} timed out: {reason}"))));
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
            return Err(self.park(deadline));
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

impl Ctx<'_> {
    fn consumed(&self) -> HashSet<String> {
        self.journal
            .iter()
            .filter(|step| step.kind == StepKind::Signal)
            .filter_map(|step| match &step.state {
                StepState::Resolved(value) => value.get("key").and_then(Value::as_str).map(str::to_string),
                _ => None,
            })
            .collect()
    }

    /// Waits for the next signal `name` that no step consumed yet, or `timeout_seconds` after the first call
    /// (`None`: no timeout). Returns `{"name", "key", "payload"}` or `{"timeout": true}`.
    ///
    /// # Errors
    /// [`Flow::Park`] until a signal or the deadline, or the [`Flow`] that ends the run.
    pub fn wait_signal(&mut self, step_id: &str, name: &str, timeout_seconds: Option<i64>) -> Result<Value, Flow> {
        let input = json!({"name": name, "timeout": timeout_seconds});
        let mut record = self.begin(step_id, StepKind::Signal, "signal", &input)?;
        let deadline = match record.state.clone() {
            StepState::Resolved(value) if !self.is_new(&record) => return Ok(value),
            StepState::Pending { deadline } if !self.is_new(&record) => deadline,
            _ => {
                let deadline =
                    timeout_seconds.map_or(NEVER, |s| self.store.now().saturating_add(s.saturating_mul(1000)));
                record.state = StepState::Pending { deadline };
                self.put(record.clone(), Writes::default())?;
                deadline
            }
        };
        let consumed = self.consumed();
        let next = self
            .signals
            .iter()
            .find(|signal| signal.name == name && !consumed.contains(&signal.key))
            .map(|signal| json!({"name": signal.name, "key": signal.key, "payload": signal.payload}));
        let value = match next {
            Some(value) => value,
            None if self.store.now() >= deadline => json!({ "timeout": true }),
            None => return Err(self.park(deadline)),
        };
        record.state = StepState::Resolved(value.clone());
        self.put(record, Writes::default())?;
        Ok(value)
    }

    /// Starts a durable child of `service` under this run's scope (28 §4 rule 10). The child intent and this step's
    /// result commit together; the step key is the child's request nonce. Returns `{"jobRunId"}`.
    ///
    /// # Errors
    /// [`Flow::Refused`] for an unregistered service or a limit, or the [`Flow`] that ends the run.
    pub fn start_child(&mut self, step_id: &str, service: &str, params: &Value) -> Result<Value, Flow> {
        let mut record = self.begin(step_id, StepKind::Child, service, params)?;
        if let StepState::Resolved(value) = &record.state {
            if !self.is_new(&record) {
                return Ok(value.clone());
            }
        }
        let request = StartRequest {
            service: service.to_string(),
            scope: self.run.scope.clone(),
            business_key: format!("child:{}", record.op_key),
            request_key: derived_key(self.store.now(), &record.op_key),
            params: params.clone(),
            deadline: None,
            retry_base_ms: None,
            reuse: Reuse::Never,
        };
        let mut child = match admit(self.registry, request) {
            Ok(child) => child,
            Err(refusal) => return Err(self.halt(Flow::Refused(format!("child {step_id}: {refusal:?}")))),
        };
        child.parent = Some(self.run.job_run_id.clone());
        match self.store.put_child(&self.fence, record.clone(), child) {
            Ok(Ok(id)) => {
                let value = json!({ "jobRunId": id });
                record.state = StepState::Resolved(value.clone());
                self.journal.push(record);
                Ok(value)
            }
            Ok(Err(refusal)) => Err(self.halt(Flow::Refused(format!("child {step_id}: {refusal:?}")))),
            Err(err) => Err(self.lost(err)),
        }
    }

    /// Waits for child `child` to end, following its successors. Returns `{"jobRunId", "status", "result",
    /// "reason"}` of the last run in the chain.
    ///
    /// # Errors
    /// [`Flow::Park`] until the child ends, [`Flow::Refused`] for a run that is not this run's child.
    pub fn join_child(&mut self, step_id: &str, child: &str) -> Result<Value, Flow> {
        let mut record = self.begin(step_id, StepKind::Join, "join", &json!({ "child": child }))?;
        if let StepState::Resolved(value) = &record.state {
            if !self.is_new(&record) {
                return Ok(value.clone());
            }
        }
        let mut run = match self.store.run(child) {
            Some(run) if run.parent.as_deref() == Some(self.run.job_run_id.as_str()) => run,
            _ => return Err(self.halt(Flow::Refused(format!("{child} is not a child of this run")))),
        };
        for _ in 0..MAX_STEPS {
            let next = run
                .result
                .as_ref()
                .and_then(|r| r.get("continuedAs"))
                .and_then(Value::as_str);
            match next.and_then(|id| self.store.run(id)) {
                Some(successor) => run = successor,
                None => break,
            }
        }
        if !run.status.terminal() {
            return Err(self.park(NEVER));
        }
        let value = json!({
            "jobRunId": run.job_run_id,
            "status": format!("{:?}", run.status),
            "result": run.result,
            "reason": run.reason,
        });
        record.state = StepState::Resolved(value.clone());
        self.put(record, Writes::default())?;
        Ok(value)
    }

    /// Ends this run and starts its successor with `params` (28 §4 rule 7). Refused while a signal is unconsumed
    /// or a child is open.
    ///
    /// # Errors
    /// Always: [`Flow::Continue`], or [`Flow::Refused`] with `continue_unsettled`.
    pub fn continue_as_new(&mut self, params: Value) -> Result<Value, Flow> {
        if let Some(flow) = &self.halted {
            return Err(flow.clone());
        }
        let consumed = self.consumed();
        if self.signals.iter().any(|signal| !consumed.contains(&signal.key)) {
            return Err(self.halt(Flow::Refused("continue_unsettled: a signal is not consumed".into())));
        }
        if self
            .store
            .children(&self.run.job_run_id)
            .iter()
            .any(|c| !c.status.terminal())
        {
            return Err(self.halt(Flow::Refused("continue_unsettled: a child is open".into())));
        }
        Err(self.halt(Flow::Continue(params)))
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
    let signals = store.signals(&run.job_run_id);
    let wakes = run.wakes;
    let mut ctx = Ctx {
        store,
        dest,
        registry,
        fence: fence.clone(),
        run,
        journal,
        signals,
        next: 0,
        seen: HashSet::new(),
        halted: None,
        cleanup: None,
        verify: false,
        matched: 0,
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
        Err(Flow::Park { due }) => Settle::Wait { due, wakes },
        Err(Flow::Stuck(reason)) => Settle::Stuck(reason),
        Err(Flow::Refused(reason)) => Settle::Failed(reason),
        Err(Flow::Retry(reason) | Flow::Timeout(reason)) => retry_settle(&run, store.now(), reason),
        Err(Flow::Canceled) => Settle::Canceled("canceled".into()),
        Err(Flow::Continue(next)) => successor(&run, registry, store.now(), next),
        Err(Flow::Lost) => return None,
    };
    let status = match &settle {
        Settle::Done(_) | Settle::Continue(_) => Status::Done,
        Settle::Failed(_) => Status::Failed,
        Settle::Stuck(_) => Status::Stuck,
        Settle::Wait { .. } => Status::Waiting,
        Settle::Retry { .. } => Status::Queued,
        Settle::Canceled(_) => Status::Canceled,
    };
    store.settle(&fence, settle).ok()?;
    Some((fence.job_run_id, status))
}

/// The successor of `run` with `params`: the same service, scope, business key and parent, the worker's current
/// digest, and a request key derived from the predecessor ID.
fn successor(run: &Run, registry: &Registry, now: i64, params: Value) -> Settle {
    let request = StartRequest {
        service: run.service.clone(),
        scope: run.scope.clone(),
        business_key: run.business_key.clone(),
        request_key: derived_key(now, &format!("continue:{}", run.job_run_id)),
        params,
        deadline: run.deadline,
        retry_base_ms: Some(run.retry_base_ms),
        reuse: Reuse::Always,
    };
    match admit(registry, request) {
        Ok(mut new) => {
            new.parent.clone_from(&run.parent);
            new.continued_from = Some(run.job_run_id.clone());
            Settle::Continue(Box::new(new))
        }
        Err(refusal) => Settle::Failed(format!("continue as new: {refusal:?}")),
    }
}

/// A read-only view of a store for [`verify_replay`]: every write is refused.
struct ReadOnly<'a>(&'a dyn Store);

impl Store for ReadOnly<'_> {
    fn now(&self) -> i64 {
        self.0.now()
    }
    fn start(&mut self, _: NewRun) -> Result<Receipt, Refusal> {
        Err(Refusal::Unavailable)
    }
    fn claim(&mut self, _: &str, _: &HashSet<String>, _: i64) -> Result<Option<(Run, Vec<StepRecord>)>, StoreError> {
        Ok(None)
    }
    fn put_step(&mut self, _: &Fence, _: StepRecord, _: Writes) -> Result<(), StoreError> {
        Err(StoreError::Fenced)
    }
    fn settle(&mut self, _: &Fence, _: Settle) -> Result<(), StoreError> {
        Err(StoreError::Fenced)
    }
    fn repair(&mut self, _: &str) -> bool {
        false
    }
    fn run(&self, job_run_id: &str) -> Option<Run> {
        self.0.run(job_run_id)
    }
    fn steps(&self, job_run_id: &str) -> Vec<StepRecord> {
        self.0.steps(job_run_id)
    }
    fn signal(&mut self, _: &str, _: &str, _: &str, _: &Value) -> Result<SignalAck, SignalRefusal> {
        Err(SignalRefusal::Unavailable)
    }
    fn signals(&self, job_run_id: &str) -> Vec<SignalRecord> {
        self.0.signals(job_run_id)
    }
    fn cancel(&mut self, _: &str, _: bool) -> bool {
        false
    }
    fn put_child(&mut self, _: &Fence, _: StepRecord, _: NewRun) -> Result<Result<String, Refusal>, StoreError> {
        Err(StoreError::Fenced)
    }
    fn children(&self, job_run_id: &str) -> Vec<Run> {
        self.0.children(job_run_id)
    }
    fn prune(&mut self, _: &str) -> bool {
        false
    }
}

/// Destinations that send nothing.
struct NoSend;

impl Destinations for NoSend {
    fn dedups(&self, _: &str) -> bool {
        false
    }
    fn send(&mut self, _: &str, _: &str, _: &Value) -> Result<Value, SendError> {
        Err(SendError::Crashed)
    }
}

/// Replays a run's journal against the registered coordinator without writes or sends (DE-REPLAY-CI). The check
/// stops at the first step that is not resolved, so an open prefix passes. Returns the number of stored steps that
/// matched.
///
/// # Errors
/// The mismatch, an early return, or a missing run or coordinator.
pub fn verify_replay(store: &dyn Store, registry: &Registry, job_run_id: &str) -> Result<usize, String> {
    let run = store.run(job_run_id).ok_or_else(|| format!("no run {job_run_id}"))?;
    let registration = registry
        .get(&run.service)
        .filter(|r| r.digest == run.digest)
        .ok_or_else(|| format!("no coordinator for {} at digest {}", run.service, run.digest))?;
    let journal = store.steps(job_run_id);
    let stored = journal.len();
    let signals = store.signals(job_run_id);
    let mut view = ReadOnly(store);
    let mut dest = NoSend;
    let params = run.params.clone();
    let mut ctx = Ctx {
        store: &mut view,
        dest: &mut dest,
        registry,
        fence: Fence {
            job_run_id: job_run_id.to_string(),
            generation: 0,
            member: "verify".into(),
        },
        run,
        journal,
        signals,
        next: 0,
        seen: HashSet::new(),
        halted: None,
        cleanup: None,
        verify: true,
        matched: 0,
    };
    let out = (registration.coordinator)(&mut ctx, &params);
    match (out, ctx.halted.take()) {
        (_, Some(Flow::Stuck(reason))) | (Err(Flow::Stuck(reason)), _) => Err(reason),
        (Ok(_), None) if ctx.next < stored => Err(format!("returned after {} of {stored} stored steps", ctx.next)),
        _ => Ok(ctx.matched),
    }
}
