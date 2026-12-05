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

//! The decrypt log and the use log of secrets (plans/archive/Sealed-Secrets.md §3.10), kept in `moqui.security.SecretAccessLog`
//! as long as the audit log is kept.
//!
//! - Each read of an encrypted field writes one line ([`moqui_entity::entity::decrypt_log`]): who (user, visit, job),
//!   from where (the service or screen), the record, the key version, never the value; a field marked `audit-hmac`
//!   also an HMAC of the value under the audit key. Two users who read one cached row write two lines.
//! - A field marked `audit="count"` (read on a hot path) and each use of a secret handle ([`note_use`]) are counted per
//!   minute and caller, one line each.
//! - A reader's thread never writes the log: it holds the line and wakes the log's writer, a framework thread of its
//!   own with no fence, sim or transaction of a caller. So a read under the read fence (a READ tool, an agent's render),
//!   in a sim preview, or inside a caller's write transaction on a database of one writer is logged as any other, and
//!   no read holds a second pooled connection for its line.
//! - The writer writes the held lines together, a page of reads in one insert run, in a transaction of its own: when
//!   the held lines pass [`FLUSH_LINES`], when the oldest is [`FLUSH_AFTER`] old, and at [`flush`]. A write that fails
//!   keeps its lines for the next one; after [`MAX_ATTEMPTS`] failures in a row they are counted as lost, and the next
//!   write that goes through writes a gap row with their count and the time of the first.
//! - A field marked `audit="required"` hands its line to the writer and waits for it to be written (at most
//!   [`REQUIRED_WAIT`]): its read answers only once the line is kept, and fails when it is not.
//! - The rows are kept `seal@secret-access-retention-days` ([`purge`], a daily job).

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};

use moqui_db::model::FieldAudit;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::context::ExecutionContext;
use crate::entity::decrypt_log::{DecryptLog, DecryptRead};
use crate::entity::EntityFacade;

/// The entity of the log.
pub const ENTITY: &str = "moqui.security.SecretAccessLog";

/// Held lines that make a write at once.
pub const FLUSH_LINES: usize = 200;
/// The longest a held line waits for its write.
pub const FLUSH_AFTER: Duration = Duration::from_secs(2);
/// Writes of held lines that may fail in a row before the lines are counted as lost.
pub const MAX_ATTEMPTS: u32 = 3;
/// The longest a read of a field marked `audit="required"` waits for its line to be written.
pub const REQUIRED_WAIT: Duration = Duration::from_secs(10);
/// The longest [`flush`] waits for the writer.
const FLUSH_WAIT: Duration = Duration::from_secs(30);
/// Shards of the per-minute counts, so the threads that use secret handles do not wait on one lock.
const SHARDS: usize = 16;

/// Who read: the account, the visit, the job and the service or screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Caller {
    user_id: Option<String>,
    visit_id: Option<String>,
    job_name: Option<String>,
    artifact: Option<String>,
}

impl Caller {
    fn current() -> Self {
        let user_id = crate::user::current_user_id()
            .ok()
            .flatten()
            .filter(|id| !id.is_empty());
        let visit_id = crate::user::visit_id().ok().flatten().filter(|id| !id.is_empty());
        let artifact = ExecutionContext::with_current(|ec| ec.statement_artifact().1).flatten();
        Self {
            user_id,
            visit_id,
            job_name: crate::service::current_job_name(),
            artifact,
        }
    }

    /// Who read, for the decrypt counter: the user, else the job, else `(none)`.
    fn reader(&self) -> String {
        match (&self.user_id, &self.job_name) {
            (Some(user_id), _) => user_id.clone(),
            (None, Some(job_name)) => format!("job:{job_name}"),
            (None, None) => "(none)".to_string(),
        }
    }
}

/// One line to write.
#[derive(Debug, Clone)]
struct Line {
    at: i64,
    kind: &'static str,
    caller: Caller,
    entity: String,
    field: String,
    pk: String,
    key_id: String,
    value_hmac: Option<String>,
    count: u64,
    period_start: Option<i64>,
}

/// What is counted per minute: the kind, the caller and the field or handle.
type CountKey = (i64, &'static str, Caller, String, String);

/// Where a read of a field marked `audit="required"` waits for the writer's answer.
#[derive(Default)]
struct Slot {
    answer: Mutex<Option<Result<(), String>>>,
    answered: Condvar,
}

impl Slot {
    fn answer(&self, result: Result<(), String>) {
        *lock(&self.answer) = Some(result);
        self.answered.notify_all();
    }

    /// The writer's answer, or an error past `wait`.
    fn wait(&self, wait: Duration) -> Result<(), Error> {
        let deadline = Instant::now() + wait;
        let mut answer = lock(&self.answer);
        loop {
            if let Some(result) = answer.take() {
                return result.map_err(Error::new);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::new(format!(
                    "the decrypt log's writer did not write the line within {} seconds",
                    wait.as_secs()
                )));
            }
            answer = self
                .answered
                .wait_timeout(answer, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }
}

#[derive(Default)]
struct Held {
    lines: Vec<Line>,
    /// Lines of `audit="required"` reads, each with the slot its reader waits on.
    required: Vec<(Line, Arc<Slot>)>,
    /// Writes of the held lines that failed in a row.
    failures: u32,
    /// Lines that could not be written, since the first of them, for the next gap row.
    lost: u64,
    lost_since: Option<i64>,
}

/// The log of one entity facade.
pub struct SecretLog {
    facade: crate::entity::WeakEntityFacade,
    held: Mutex<Held>,
    /// The per-minute counts, sharded by thread.
    counts: Vec<Mutex<BTreeMap<CountKey, u64>>>,
    /// Count keys held, for [`FLUSH_LINES`].
    count_keys: AtomicUsize,
    /// When the oldest held line or count was taken (epoch milliseconds), 0 with none held.
    oldest: AtomicI64,
    /// A test's stand-in for a log store that is down: every write fails.
    fail_writes: AtomicBool,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

fn shard() -> usize {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::thread::current().id().hash(&mut hasher);
    usize::try_from(hasher.finish() % SHARDS as u64).unwrap_or(0)
}

impl SecretLog {
    fn new(facade: &EntityFacade) -> Self {
        Self {
            facade: facade.downgrade(),
            held: Mutex::new(Held::default()),
            counts: (0..SHARDS).map(|_| Mutex::new(BTreeMap::new())).collect(),
            count_keys: AtomicUsize::new(0),
            oldest: AtomicI64::new(0),
            fail_writes: AtomicBool::new(false),
        }
    }

    fn facade(&self) -> Option<EntityFacade> {
        self.facade.upgrade()
    }

    fn note_held(&self) {
        let _ = self
            .oldest
            .compare_exchange(0, now_millis(), Ordering::SeqCst, Ordering::SeqCst);
    }

    /// Whether the writer should write what this log holds now.
    fn due(&self) -> bool {
        let held = lock(&self.held);
        if !held.required.is_empty() {
            return true;
        }
        let oldest = self.oldest.load(Ordering::SeqCst);
        held.lines.len() + self.count_keys.load(Ordering::SeqCst) >= FLUSH_LINES
            || (oldest > 0 && now_millis() - oldest >= i64::try_from(FLUSH_AFTER.as_millis()).unwrap_or(i64::MAX))
            || (held.lost > 0 && oldest > 0)
    }

    /// Count one use of `kind` of `entity`/`field` by the caller, in this minute's line.
    fn count(&self, kind: &'static str, entity: &str, field: &str) {
        let minute = now_millis() / 60_000 * 60_000;
        let key = (minute, kind, Caller::current(), entity.to_string(), field.to_string());
        {
            let mut counts = lock(&self.counts[shard()]);
            let count = counts.entry(key).or_insert_with(|| {
                self.count_keys.fetch_add(1, Ordering::SeqCst);
                0
            });
            *count += 1;
        }
        self.note_held();
        if self.due() {
            writer().wake();
        }
    }

    /// Have the writer write every held line and count now, and wait for it (at most a while): at shutdown, before a
    /// reader of the log reads it, and in a test.
    pub fn flush(&self) {
        writer().request_and_wait(FLUSH_WAIT);
    }

    /// The writer's turn: write the lines of `required` reads, answering each, then the held lines and counts, with a
    /// gap row first for lines lost before.
    fn write_held(&self) {
        let required = std::mem::take(&mut lock(&self.held).required);
        if !required.is_empty() {
            let lines: Vec<Line> = required.iter().map(|(line, _)| line.clone()).collect();
            let result = self.write(&lines).map_err(|err| err.message().to_string());
            for (_, slot) in &required {
                slot.answer(result.clone());
            }
        }
        let mut lines = std::mem::take(&mut lock(&self.held).lines);
        for counts in &self.counts {
            for ((minute, kind, caller, entity, field), count) in std::mem::take(&mut *lock(counts)) {
                self.count_keys.fetch_sub(1, Ordering::SeqCst);
                lines.push(Line {
                    at: now_millis(),
                    kind,
                    caller,
                    entity,
                    field,
                    pk: String::new(),
                    key_id: String::new(),
                    value_hmac: None,
                    count,
                    period_start: Some(minute),
                });
            }
        }
        self.oldest.store(0, Ordering::SeqCst);
        let lost = {
            let held = lock(&self.held);
            (held.lost, held.lost_since)
        };
        if lines.is_empty() && lost.0 == 0 {
            return;
        }
        let mut written = lines.clone();
        if lost.0 > 0 {
            written.insert(0, gap_line(lost.0, lost.1));
        }
        match self.write(&written) {
            Ok(()) => {
                let mut held = lock(&self.held);
                held.failures = 0;
                // what was lost while this write ran stays for the next gap row
                held.lost -= lost.0;
                if held.lost == 0 {
                    held.lost_since = None;
                }
            }
            Err(err) => {
                let mut held = lock(&self.held);
                held.failures += 1;
                if held.failures < MAX_ATTEMPTS {
                    // kept for the next write, before the lines held since
                    tracing::warn!(error = %err, "the decrypt log's lines were not written; the next write tries again");
                    lines.append(&mut held.lines);
                    held.lines = lines;
                    drop(held);
                    self.note_held();
                    return;
                }
                held.failures = 0;
                let count: u64 = lines.iter().map(|line| line.count.max(1)).sum();
                tracing::error!(error = %err, "{count} lines of the decrypt log were not written; a gap row will say so");
                held.lost += count;
                held.lost_since
                    .get_or_insert_with(|| lines.first().map_or_else(now_millis, |line| line.at));
                drop(held);
                // the gap row is written by the next write that goes through
                self.note_held();
            }
        }
    }

    /// Write `lines` in a transaction of their own, with authorization off: the framework's own record.
    fn write(&self, lines: &[Line]) -> Result<(), Error> {
        if self.fail_writes.load(Ordering::SeqCst) {
            return Err(Error::new("the decrypt log's store is down (a test)"));
        }
        let Some(facade) = self.facade() else {
            return Err(Error::new("the entity facade of the decrypt log is gone"));
        };
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .transactions_for(ENTITY)?
            .run(moqui_entity::transaction::TransactionAttribute::ForceNew, None, || {
                for line in lines {
                    let mut row = facade.make_value(ENTITY)?;
                    row.set_sequenced_id_primary(&facade)?;
                    row.set("accessDate", crate::user::stamp_value(line.at));
                    row.set("accessKind", Value::string(line.kind));
                    let text = |value: &Option<String>| value.as_deref().map_or(Value::Null, Value::string);
                    row.set("userId", text(&line.caller.user_id));
                    row.set("visitId", text(&line.caller.visit_id));
                    row.set("jobName", text(&line.caller.job_name));
                    row.set("artifactName", text(&line.caller.artifact));
                    let filled = |value: &str| {
                        if value.is_empty() {
                            Value::Null
                        } else {
                            Value::string(value)
                        }
                    };
                    row.set("entityName", filled(&line.entity));
                    row.set("fieldName", filled(&line.field));
                    row.set("pkText", filled(&line.pk));
                    row.set("keyId", filled(&line.key_id));
                    row.set("valueHmac", text(&line.value_hmac));
                    row.set("accessCount", Value::I64(i64::try_from(line.count).unwrap_or(i64::MAX)));
                    row.set(
                        "periodStart",
                        line.period_start.map_or(Value::Null, crate::user::stamp_value),
                    );
                    row.create(&facade)?;
                }
                Ok(())
            })
    }
}

fn gap_line(count: u64, since: Option<i64>) -> Line {
    Line {
        at: now_millis(),
        kind: "gap",
        caller: Caller::default(),
        entity: String::new(),
        field: String::new(),
        pk: String::new(),
        key_id: String::new(),
        value_hmac: None,
        count,
        period_start: since,
    }
}

impl DecryptLog for SecretLog {
    fn record(&self, read: &DecryptRead<'_>) -> Result<(), Error> {
        if read.audit == FieldAudit::Count {
            self.count("decrypt-count", read.entity, read.field);
            return Ok(());
        }
        let caller = Caller::current();
        crate::security_events::note_decrypt(&caller.reader());
        let line = Line {
            at: now_millis(),
            kind: "decrypt",
            caller,
            entity: read.entity.to_string(),
            field: read.field.to_string(),
            pk: read.pk.join(", "),
            key_id: read.key_id.to_string(),
            value_hmac: read.value_hmac.clone(),
            count: 1,
            period_start: None,
        };
        if read.audit == FieldAudit::Required {
            // the value is answered only once the writer kept its line; a failure fails the read, and is no gap:
            // nothing was read
            if !writer().running() || ON_WRITER.with(std::cell::Cell::get) {
                return self.write(&[line]);
            }
            let slot = Arc::new(Slot::default());
            lock(&self.held).required.push((line, Arc::clone(&slot)));
            writer().wake();
            return slot.wait(REQUIRED_WAIT);
        }
        let due = {
            let mut held = lock(&self.held);
            held.lines.push(line);
            held.lines.len() >= FLUSH_LINES
        };
        self.note_held();
        if due {
            writer().wake();
        }
        Ok(())
    }
}

thread_local! {
    /// True on the log's writer thread.
    static ON_WRITER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The process's writer of the logs: a framework thread that wakes every [`FLUSH_AFTER`], when a log has a page of
/// lines or a `required` line, and when [`flush`] asks.
struct Writer {
    /// Asked and done turns: a [`flush`] waits until the turn it asked for is done.
    turns: Mutex<(u64, u64)>,
    wake: Condvar,
    done: Condvar,
    running: AtomicBool,
}

impl Writer {
    fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn wake(&self) {
        let mut turns = lock(&self.turns);
        turns.0 += 1;
        self.wake.notify_all();
    }

    /// Ask for a turn and wait until it is done (at most `wait`). With no writer thread (a build with no threads), or on
    /// the writer itself, the turn runs here.
    fn request_and_wait(&self, wait: Duration) {
        if !self.running() || ON_WRITER.with(std::cell::Cell::get) {
            write_all(true);
            return;
        }
        let deadline = Instant::now() + wait;
        let mut turns = lock(&self.turns);
        turns.0 += 1;
        let target = turns.0;
        self.wake.notify_all();
        while turns.1 < target {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                tracing::warn!(
                    "the decrypt log's writer did not finish within {} seconds",
                    wait.as_secs()
                );
                return;
            }
            turns = self
                .done
                .wait_timeout(turns, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    fn run(&self) {
        ON_WRITER.with(|on| on.set(true));
        loop {
            let (target, forced) = {
                let mut turns = lock(&self.turns);
                if turns.0 == turns.1 {
                    turns = self
                        .wake
                        .wait_timeout(turns, FLUSH_AFTER)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0;
                }
                (turns.0, turns.0 > turns.1)
            };
            write_all(forced);
            let mut turns = lock(&self.turns);
            turns.1 = turns.1.max(target);
            self.done.notify_all();
        }
    }
}

/// Write what each log holds: every log when `forced`, else each that is due.
fn write_all(forced: bool) {
    let logs: Vec<Arc<SecretLog>> = {
        let mut logs = lock(registry());
        logs.retain(|log| log.strong_count() > 0);
        logs.iter().filter_map(Weak::upgrade).collect()
    };
    for log in logs {
        if forced || log.due() {
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| log.write_held()));
            if run.is_err() {
                tracing::error!("the decrypt log's writer failed on a log; it goes on");
            }
        }
    }
}

fn writer() -> &'static Arc<Writer> {
    static WRITER: OnceLock<Arc<Writer>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let writer = Arc::new(Writer {
            turns: Mutex::new((0, 0)),
            wake: Condvar::new(),
            done: Condvar::new(),
            running: AtomicBool::new(false),
        });
        let thread = Arc::clone(&writer);
        let started = std::thread::Builder::new()
            .name("moqui-secret-log".to_string())
            .spawn(move || thread.run());
        match started {
            Ok(_) => writer.running.store(true, Ordering::SeqCst),
            Err(err) => tracing::error!(error = %err, "the decrypt log's writer thread did not start; reads write it"),
        }
        writer
    })
}

/// The logs the writer writes.
fn registry() -> &'static Mutex<Vec<Weak<SecretLog>>> {
    static REGISTRY: OnceLock<Mutex<Vec<Weak<SecretLog>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

/// The log a handle's use counts in: the server's, the last installed.
fn current() -> &'static RwLock<Option<Weak<SecretLog>>> {
    static CURRENT: OnceLock<RwLock<Option<Weak<SecretLog>>>> = OnceLock::new();
    CURRENT.get_or_init(|| RwLock::new(None))
}

/// Log each read of `facade`'s encrypted fields, and count the uses of secret handles, from now on. Returns the log, for
/// [`flush`].
pub fn install(facade: &EntityFacade) -> Arc<SecretLog> {
    let log = install_alone(facade);
    *current().write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::downgrade(&log));
    log
}

/// [`install`] without making the log the one secret handles' uses count in ([`note_use`]): a test's own log, which
/// the uses of tests running beside it must not reach.
fn install_alone(facade: &EntityFacade) -> Arc<SecretLog> {
    let log = Arc::new(SecretLog::new(facade));
    facade.set_decrypt_log(log.clone());
    lock(registry()).push(Arc::downgrade(&log));
    let _ = writer();
    log
}

/// Count one use of the secret handle `selector` (`factory.secret`, `conf_env::secret`) by the caller, in this
/// minute's line: one line per caller, handle and minute, never the value.
pub fn note_use(selector: &str) {
    let log = current()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .and_then(Weak::upgrade);
    if let Some(log) = log {
        log.count("use", "", selector);
    }
}

/// Write what the logs hold now, by the writer: at shutdown, and before a reader of the log reads it.
pub fn flush() {
    writer().request_and_wait(FLUSH_WAIT);
}

/// `seal@secret-access-retention-days`: how long the log's rows are kept; 0 keeps them.
#[must_use]
pub fn retention_days() -> u64 {
    crate::context::conf_env::setting("seal@secret-access-retention-days")
        .trim()
        .parse()
        .unwrap_or(365)
}

/// Delete the log's rows older than [`retention_days`] (the daily job `purge_SecretAccessLog_daily`), a page at a time
/// in transactions of their own, so one failure leaves the rest for the next run. Returns the rows deleted.
///
/// # Errors
///
/// The first page could not be read.
pub fn purge(facade: &EntityFacade, now: i64) -> Result<u64, Error> {
    let days = retention_days();
    if days == 0 {
        return Ok(0);
    }
    let cutoff = now
        - i64::try_from(days)
            .unwrap_or(i64::MAX / 86_400_000)
            .saturating_mul(86_400_000);
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut deleted = 0u64;
    loop {
        let page = facade
            .find(ENTITY)?
            .condition(moqui_db::sql::Condition::less(
                "accessDate",
                crate::user::stamp_value(cutoff),
            ))
            .select_field("secretAccessLogId")
            .limit(500)
            .use_cache(false)
            .list()?
            .into_values();
        if page.is_empty() {
            return Ok(deleted);
        }
        let count = page.len();
        let gone = facade.transactions_for(ENTITY)?.run(
            moqui_entity::transaction::TransactionAttribute::ForceNew,
            None,
            || {
                for row in &page {
                    row.clone().delete(facade)?;
                }
                Ok(())
            },
        );
        match gone {
            Ok(()) => deleted += count as u64,
            Err(err) => {
                tracing::error!(error = %err, "a page of the decrypt log was not purged; the next run tries again");
                return Ok(deleted);
            }
        }
        if count < 500 {
            return Ok(deleted);
        }
    }
}

#[cfg(test)]
impl SecretLog {
    pub(crate) fn fail_writes(&self, fail: bool) {
        self.fail_writes.store(fail, Ordering::SeqCst);
    }
}

#[cfg(test)]
#[path = "secret_log_tests.rs"]
mod tests;
