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

//! The decrypt log and the use log of secrets (plans/Sealed-Secrets.md §3.10), kept in `moqui.security.SecretAccessLog`
//! as long as the audit log is kept.
//!
//! - Each read of an encrypted field writes one line ([`moqui_entity::entity::decrypt_log`]): who (user, visit, job),
//!   from where (the service or screen), the record, the key version, never the value; a field marked `audit-hmac`
//!   also an HMAC of the value under the audit key. Two users who read one cached row write two lines.
//! - A field marked `audit="count"` (read on a hot path) and each use of a secret handle ([`note_use`]) are counted per
//!   minute and caller, one line each.
//! - Lines are held and written together, a page of reads in one insert run, in a transaction of their own, never the
//!   caller's: when the held lines pass [`FLUSH_LINES`], when the oldest is [`FLUSH_AFTER`] old (checked at each read
//!   and by a thread every [`FLUSH_AFTER`]), and at [`flush`]. Lines that cannot be written are counted, and the next
//!   write that goes through writes a gap row with their count and the time of the first.
//! - A field marked `audit="required"` writes its line at once, and its read fails when the line cannot be written.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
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

#[derive(Default)]
struct Held {
    lines: Vec<Line>,
    counts: BTreeMap<CountKey, u64>,
    since: Option<Instant>,
    /// Lines that could not be written, since the first of them, for the next gap row.
    lost: u64,
    lost_since: Option<i64>,
}

/// The log of one entity facade.
pub struct SecretLog {
    facade: crate::entity::WeakEntityFacade,
    held: Mutex<Held>,
    /// A test's stand-in for a log store that is down: every write fails.
    fail_writes: AtomicBool,
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

impl SecretLog {
    fn facade(&self) -> Option<EntityFacade> {
        self.facade.upgrade()
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Count one use of `kind` of `entity`/`field` by the caller, in this minute's line.
    fn count(&self, kind: &'static str, entity: &str, field: &str) {
        let minute = now_millis() / 60_000 * 60_000;
        let key = (minute, kind, Caller::current(), entity.to_string(), field.to_string());
        let due = {
            let mut held = self.held();
            *held.counts.entry(key).or_default() += 1;
            held.since.get_or_insert_with(Instant::now);
            due(&held)
        };
        if due {
            self.flush();
        }
    }

    /// Write every held line and count, with a gap row first for lines lost before; on a failure they are counted as
    /// lost, logged, and the read goes on.
    pub fn flush(&self) {
        let (lines, lost) = {
            let mut held = self.held();
            let mut lines = std::mem::take(&mut held.lines);
            for ((minute, kind, caller, entity, field), count) in std::mem::take(&mut held.counts) {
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
            held.since = None;
            (lines, (held.lost, held.lost_since))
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
                let mut held = self.held();
                // what was lost while this write ran stays for the next gap row
                held.lost -= lost.0;
                if held.lost == 0 {
                    held.lost_since = None;
                }
            }
            Err(err) => {
                let count: u64 = lines.iter().map(|line| line.count.max(1)).sum();
                tracing::error!(error = %err, "{count} lines of the decrypt log were not written; a gap row will say so");
                let mut held = self.held();
                held.lost += count;
                held.lost_since
                    .get_or_insert_with(|| lines.first().map_or_else(now_millis, |line| line.at));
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

fn due(held: &Held) -> bool {
    held.lines.len() + held.counts.len() >= FLUSH_LINES
        || held.since.is_some_and(|since| since.elapsed() >= FLUSH_AFTER)
}

impl DecryptLog for SecretLog {
    fn record(&self, read: &DecryptRead<'_>) -> Result<(), Error> {
        if read.audit == FieldAudit::Count {
            self.count("decrypt-count", read.entity, read.field);
            return Ok(());
        }
        let line = Line {
            at: now_millis(),
            kind: "decrypt",
            caller: Caller::current(),
            entity: read.entity.to_string(),
            field: read.field.to_string(),
            pk: read.pk.join(", "),
            key_id: read.key_id.to_string(),
            value_hmac: read.value_hmac.clone(),
            count: 1,
            period_start: None,
        };
        if read.audit == FieldAudit::Required {
            // written before the value is answered; a failure fails the read, and is no gap: nothing was read
            return self.write(&[line]);
        }
        let due = {
            let mut held = self.held();
            held.lines.push(line);
            held.since.get_or_insert_with(Instant::now);
            due(&held)
        };
        if due {
            self.flush();
        }
        Ok(())
    }
}

/// The logs a thread writes every [`FLUSH_AFTER`], and the one a handle's use counts in (the server's, the last set).
struct Registry {
    logs: Vec<Weak<SecretLog>>,
    current: Option<Weak<SecretLog>>,
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        std::thread::Builder::new()
            .name("moqui-secret-log".to_string())
            .spawn(|| loop {
                std::thread::sleep(FLUSH_AFTER);
                let logs: Vec<Arc<SecretLog>> = {
                    let mut registry = registry().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    registry.logs.retain(|log| log.strong_count() > 0);
                    registry.logs.iter().filter_map(Weak::upgrade).collect()
                };
                for log in logs {
                    let due = due(&log.held());
                    if due {
                        log.flush();
                    }
                }
            })
            .map_err(|err| tracing::error!(error = %err, "the decrypt log's writer thread did not start"))
            .ok();
        Mutex::new(Registry {
            logs: Vec::new(),
            current: None,
        })
    })
}

/// Log each read of `facade`'s encrypted fields, and count the uses of secret handles, from now on. Returns the log, for
/// [`flush`].
pub fn install(facade: &EntityFacade) -> Arc<SecretLog> {
    let log = Arc::new(SecretLog {
        facade: facade.downgrade(),
        held: Mutex::new(Held::default()),
        fail_writes: AtomicBool::new(false),
    });
    facade.set_decrypt_log(log.clone());
    let mut registry = registry().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    registry.logs.push(Arc::downgrade(&log));
    registry.current = Some(Arc::downgrade(&log));
    log
}

/// Count one use of the secret handle `selector` (`factory.secret`, `conf_env::secret`) by the caller, in this
/// minute's line: one line per caller, handle and minute, never the value.
pub fn note_use(selector: &str) {
    let current = registry()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .current
        .as_ref()
        .and_then(Weak::upgrade);
    if let Some(log) = current {
        log.count("use", "", selector);
    }
}

/// Write what the server's log holds now: at shutdown, and for a test.
pub fn flush() {
    let logs: Vec<Arc<SecretLog>> = registry()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .logs
        .iter()
        .filter_map(Weak::upgrade)
        .collect();
    for log in logs {
        log.flush();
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
