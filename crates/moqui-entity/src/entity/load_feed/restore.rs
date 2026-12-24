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

//! A load that goes on past what it cannot load ([`LoadOptions::restore`]): the import of a data snapshot, a file of
//! every entity made from another database, where one refused record must not cost the rest (docs/tools/Database.md,
//! Export and snapshots).
//!
//! The readers hand every record to `store_record` or `store_value` and every service element to
//! `call_data_file_service`; while a restore runs on this thread those divert here, as for a check (`check.rs`).
//! Records are written a batch of one entity at a time, each batch in a transaction of its own, so no row stays locked
//! for the length of the load: a sequence's row held by the load kept the next id of that sequence, which the
//! authorization history rule takes for each row it records, waiting for its whole timeout.
//!
//! A batch that fails is written again with each record's foreign keys looked up first, and then, when it fails still, a
//! record at a time. A record whose related record is not there yet waits for it ([`Waiting`]) and is written when that
//! one is; one that cannot be written is left out, counted and named in [`LoadResult::failures`]. The entities a
//! snapshot does not bring ([`snapshot_left_out`]) are skipped and counted in [`LoadResult::skipped`].
//!
//! What a snapshot may change of what is here is decided by the entity of each row written ([`write_apart`]), a nested
//! record's too: a history keeps the rows it has, and a sequence is only raised. A service element could write anything
//! past those rules, and an export writes none, so none is run.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::loader::{
    convert_fields, inherit_pk_fields, record_name, shape_of, shared_pks, value_from, write_record, Record,
    FILE_TIMEOUT,
};
use super::{error_chain, LoadFailure, LoadOptions, LoadResult, LoadSkipped};
use crate::entity::data_writer::KEYRING_ENTITY;
use crate::entity::exec::PipelineWrites;
use crate::entity::facade::EntityFacade;
use crate::entity::fk::{fk_scope, missing_related_but, RelatedSeen};
use crate::entity::sensitive::{snapshot_keeps_row, snapshot_left_out};
use crate::entity::sequence::{self, SEQUENCE_ENTITY};
use crate::entity::value::same_field_value;
use crate::entity::FieldMap;
use crate::transaction::TransactionAttribute;

/// The most records, and about the most bytes of their values, written in one transaction.
const BATCH_RECORDS: usize = 500;
const BATCH_BYTES: usize = 8 * 1024 * 1024;
/// About the most bytes the records that wait may hold. In an export of every entity few wait, the ones of entities
/// whose foreign keys go in a circle; past this a record fails instead, and says so.
const WAITING_BYTES: usize = 128 * 1024 * 1024;
/// The records of one entity named in its failure for one reason, and the reasons it gives; the others are counted.
const NAMED: usize = 5;
/// The records of one entity logged one by one.
const LOGGED: u64 = 100;
/// The most characters of one reason in a failure; the log has the whole of it.
const REASON_CHARS: usize = 600;

/// A record a reader handed over, and whether it is a CSV row, which is stored without the entity-auto service.
struct Held {
    record: Record,
    csv: bool,
}

/// How a batch is tried.
#[derive(Clone, Copy)]
struct Try {
    /// Each record's foreign keys are looked up, and one whose related record is not there waits for it.
    links: bool,
    /// A history's record that is here already is read and compared; otherwise the insert that meets it fails the batch.
    kept: bool,
    /// Each write waits for its result, so the error is the one of the record it names.
    exact: bool,
}

impl Try {
    /// Most batches go in as they are: the look-ups cost a query for each foreign key of each record.
    const FIRST: Self = Self {
        links: false,
        kept: false,
        exact: false,
    };
    const LINKED: Self = Self {
        links: true,
        kept: true,
        exact: false,
    };
    /// Whatever is missing: what waited to the end.
    const AS_IS: Self = Self {
        links: false,
        kept: true,
        exact: false,
    };

    fn exact(self) -> Self {
        Self { exact: true, ..self }
    }
}

/// What a batch that is committed left undone.
#[derive(Default)]
struct Done {
    records: u64,
    /// The records that wait, with the keys of what they wait for.
    waits: Vec<(Vec<String>, Rc<Held>)>,
    /// The records not written, and why.
    refused: Vec<(Rc<Held>, String)>,
}

/// Why records were left out, how many for that reason, and the first of them.
struct Reason {
    text: String,
    count: u64,
    labels: Vec<String>,
}

/// The records of one entity (or the elements of one service) that could not be loaded.
#[derive(Default)]
struct Failed {
    count: u64,
    /// The records nested in those.
    nested: u64,
    service: bool,
    reasons: Vec<Reason>,
}

/// A record that waits: how many of the records it names are not there, and why it could not be written without them.
struct Wait {
    held: Rc<Held>,
    left: usize,
    bytes: usize,
    error: Option<String>,
}

/// The records whose related records are not there yet, found by the keys of those ([`RelatedSeen::key`]), so each is
/// written once more when they are and not read again for every record written.
#[derive(Default)]
struct Waiting {
    records: BTreeMap<u64, Wait>,
    by_key: HashMap<String, Vec<u64>>,
    next: u64,
    bytes: usize,
}

impl Waiting {
    fn add(&mut self, keys: Vec<String>, held: Rc<Held>, bytes: usize) {
        self.next += 1;
        self.bytes += bytes;
        let wait = Wait {
            held,
            left: keys.len(),
            bytes,
            error: None,
        };
        self.records.insert(self.next, wait);
        for key in keys {
            self.by_key.entry(key).or_default().push(self.next);
        }
    }

    fn remove(&mut self, id: u64) -> Option<Wait> {
        let wait = self.records.remove(&id)?;
        self.bytes = self.bytes.saturating_sub(wait.bytes);
        Some(wait)
    }

    /// The record of `key` is written: the ones that waited for it, and now for nothing else (or `any`, at the end,
    /// when what else they wait for is nowhere).
    fn written(&mut self, key: &str, any: bool, ready: &mut BTreeSet<u64>) {
        for id in self.by_key.remove(key).unwrap_or_default() {
            if let Some(wait) = self.records.get_mut(&id) {
                wait.left = wait.left.saturating_sub(1);
                if wait.left == 0 || any {
                    ready.insert(id);
                }
            }
        }
    }
}

/// The restore running on this thread.
struct Restore {
    location: String,
    /// The entity whose records are being read, and those not written yet.
    entity: String,
    batch: Vec<Rc<Held>>,
    bytes: usize,
    waiting: Waiting,
    /// [`WAITING_BYTES`], less in a test.
    waiting_most: usize,
    /// The records of [`Self::waiting`] whose related records are written.
    ready: BTreeSet<u64>,
    /// The end: what still waits is written as it is.
    ending: bool,
    /// The entities a record of which waited: their foreign keys are looked up at the first try.
    linked: HashSet<String>,
    seen: RelatedSeen,
    records: u64,
    /// The entries of a zip that could not be read to their end.
    unread: Vec<LoadFailure>,
    failed: BTreeMap<String, Failed>,
    /// Why the records of each entity read so far are left out by rule, or `None`.
    left_out: HashMap<String, Option<&'static str>>,
    skipped: BTreeMap<(String, &'static str), u64>,
    /// How many times a record was tried.
    #[cfg(test)]
    tries: usize,
}

impl Default for Restore {
    fn default() -> Self {
        Self {
            location: String::new(),
            entity: String::new(),
            batch: Vec::new(),
            bytes: 0,
            waiting: Waiting::default(),
            waiting_most: WAITING_BYTES,
            ready: BTreeSet::new(),
            ending: false,
            linked: HashSet::new(),
            seen: RelatedSeen::default(),
            records: 0,
            unread: Vec::new(),
            failed: BTreeMap::new(),
            left_out: HashMap::new(),
            skipped: BTreeMap::new(),
            #[cfg(test)]
            tries: 0,
        }
    }
}

thread_local! {
    static RESTORING: RefCell<Option<Restore>> = const { RefCell::new(None) };
}

/// Ends the restore of this thread, also on a panic.
struct Scope;

impl Drop for Scope {
    fn drop(&mut self) {
        RESTORING.with(|slot| slot.borrow_mut().take());
    }
}

/// Whether a restore reads on this thread: the readers go on past an element they cannot read.
pub(super) fn restoring() -> bool {
    RESTORING.with(|slot| slot.borrow().is_some())
}

/// Work on the restore of this thread. It is taken out of its place meanwhile, so a load that a rule or a service of a
/// written record runs is a load of its own.
fn with_restore(body: impl FnOnce(&mut Restore)) {
    let Some(mut restore) = RESTORING.with(|slot| slot.borrow_mut().take()) else {
        return;
    };
    body(&mut restore);
    RESTORING.with(|slot| *slot.borrow_mut() = Some(restore));
}

/// Run `read`, which reads the data at `location`, as a restore. A location that fails is a failure of the result like
/// a record that does: what was read before it is loaded.
pub(super) fn run(
    facade: &EntityFacade,
    location: &str,
    options: &LoadOptions,
    read: impl FnOnce(&mut Vec<LoadFailure>) -> Result<u64, Error>,
) -> Result<LoadResult, Error> {
    if restoring() {
        return Err(Error::new("a snapshot is already loading on this thread"));
    }
    RESTORING.with(|slot| {
        *slot.borrow_mut() = Some(Restore {
            location: location.to_string(),
            ..Restore::default()
        });
    });
    let scope = Scope;
    let mut failures = Vec::new();
    // each batch commits by itself, whatever transaction the caller has
    facade
        .default_transactions()?
        .run(TransactionAttribute::IgnoreSuspend, None, || {
            if let Err(err) = read(&mut failures) {
                failures.push(not_read(location, &err));
            }
            with_restore(|restore| restore.finish(facade, options));
            Ok(())
        })?;
    let restore = RESTORING.with(|slot| slot.borrow_mut().take()).unwrap_or_default();
    drop(scope);
    Ok(restore.result(failures))
}

/// The failure of a file, or an entry of a zip, that could not be read to its end, logged.
fn not_read(location: &str, err: &Error) -> LoadFailure {
    let reason = error_chain(err);
    tracing::error!("Going on after an error loading {location}: {reason}");
    LoadFailure {
        location: location.to_string(),
        reason,
        records: 0,
    }
}

/// Keep a record a reader read, writing the batch when it is full or of another entity.
pub(super) fn take(facade: &EntityFacade, options: &LoadOptions, record: Record, csv: bool) {
    with_restore(|restore| restore.add(facade, options, Held { record, csv }));
}

/// Go on past an entry of a zip that could not be read to its end.
pub(super) fn entry_not_read(location: &str, err: &Error) {
    let failure = not_read(location, err);
    with_restore(|restore| restore.unread.push(failure));
}

/// An element that is no record of an entity here (of a component this instance does not have) or cannot be read.
pub(super) fn not_a_record(err: &Error) {
    with_restore(|restore| restore.fail("the data", "", 0, &error_chain(err)));
}

/// A record a reader could not read whole: named and counted as one that cannot be stored, or skipped with its entity.
pub(super) fn refuse_record(facade: &EntityFacade, mut record: Record, err: &Error) {
    with_restore(|restore| {
        if !restore.leaves_out(facade, &mut record) {
            restore.fail_held(facade, &Held { record, csv: false }, &error_chain(err));
        }
    });
}

/// A service element is not run: it could write what the import leaves out or keeps, and an export writes none.
pub(super) fn refuse_service(name: &str) {
    with_restore(|restore| {
        restore.failed.entry(name.to_string()).or_default().service = true;
        restore.fail(
            name,
            "",
            0,
            "a snapshot holds records, and a service named in one is not called",
        );
    });
}

/// The write of a row a snapshot does not simply store, or `None` for any other: a sequence's, raised and never lowered,
/// and a history's ([`snapshot_keeps_row`]), inserted and never updated.
pub(super) fn write_apart(
    facade: &EntityFacade,
    rows: SnapshotRows,
    entity_name: &str,
    fields: &FieldMap,
) -> Option<Result<(), Error>> {
    if entity_name == SEQUENCE_ENTITY {
        return Some(sequence::raise(facade, fields));
    }
    if !snapshot_keeps_row(facade, entity_name) {
        return None;
    }
    let kept = match rows {
        SnapshotRows::Insert => Ok(false),
        SnapshotRows::Compare => row_kept(facade, entity_name, fields).map(|kept| kept.is_some()),
    };
    Some(match kept {
        Ok(true) => Ok(()),
        Ok(false) => value_from(facade, entity_name, fields).and_then(|value| value.create(facade)),
        Err(err) => Err(err),
    })
}

/// How a restore writes a history's row.
#[derive(Clone, Copy)]
pub(super) enum SnapshotRows {
    /// As one that is not here: the insert of one that is fails.
    Insert,
    /// After a look: one that is here stays, and it is an error when it is not the same.
    Compare,
}

/// Whether the history record `fields` is here already as it is, `None` when it is not here.
///
/// # Errors
///
/// Returns an error when another record with its key is here, naming the fields that differ. Its update stamp does not
/// count: it says when the row was stored.
fn row_kept(facade: &EntityFacade, entity_name: &str, fields: &FieldMap) -> Result<Option<()>, Error> {
    let mut find = facade.find(entity_name)?.use_cache(false);
    for (name, value) in facade.pk_map(entity_name, fields)? {
        find = find.eq(&name, value);
    }
    let Some(stored) = find.one()? else { return Ok(None) };
    let other: Vec<&str> = fields
        .iter()
        .filter(|(name, value)| {
            &***name != "lastUpdatedStamp" && !same_field_value(stored.get(name).unwrap_or(&Value::Null), value)
        })
        .map(|(name, _)| &**name)
        .collect();
    if other.is_empty() {
        return Ok(Some(()));
    }
    Err(Error::new(format!(
        "another record with this key is here, and a history keeps the ones it has ({} differ)",
        other.join(", ")
    )))
}

impl Failed {
    fn text(&self, name: &str) -> String {
        let plural = |count: u64| if count == 1 { "" } else { "s" };
        let mut parts = Vec::new();
        let mut told = 0;
        for reason in &self.reasons {
            told += reason.count;
            let named = u64::try_from(reason.labels.len()).unwrap_or(u64::MAX);
            let more = reason.count.saturating_sub(named);
            let mut labels = reason.labels.join(", ");
            if more > 0 && !labels.is_empty() {
                labels.push_str(&format!(" and {more} more"));
            }
            parts.push(if labels.is_empty() {
                reason.text.clone()
            } else {
                format!("{labels}: {}", reason.text)
            });
        }
        if self.count > told {
            let logged = if self.count <= LOGGED {
                "in the server log".to_string()
            } else {
                format!("the server log has the first {LOGGED} records")
            };
            parts.push(format!("and {} more for other reasons ({logged})", self.count - told));
        }
        let what = if self.service {
            format!(
                "{} element{} of the service {name} not run",
                self.count,
                plural(self.count)
            )
        } else if self.nested > 0 {
            format!(
                "{} record{} of {name}, with the {} nested in {}, not loaded",
                self.count,
                plural(self.count),
                self.nested,
                if self.count == 1 { "it" } else { "them" }
            )
        } else {
            format!("{} record{} of {name} not loaded", self.count, plural(self.count))
        };
        format!("{what}: {}", parts.join("; "))
    }
}

impl Restore {
    fn result(self, mut failures: Vec<LoadFailure>) -> LoadResult {
        failures.extend(self.unread);
        failures.extend(self.failed.iter().map(|(name, failed)| LoadFailure {
            location: self.location.clone(),
            reason: failed.text(name),
            records: failed.count + failed.nested,
        }));
        LoadResult {
            records: self.records,
            failures,
            skipped: self
                .skipped
                .into_iter()
                .map(|((entity_name, reason), records)| LoadSkipped {
                    entity_name,
                    records,
                    reason: reason.to_string(),
                })
                .collect(),
        }
    }

    /// Keep a record that was not loaded, with the `nested` ones in it, by its entity and reason, and log it.
    fn fail(&mut self, name: &str, label: &str, nested: u64, reason: &str) {
        let failed = self.failed.entry(name.to_string()).or_default();
        failed.count += 1;
        failed.nested += nested;
        if failed.count <= LOGGED {
            tracing::error!("{}: a record of {name} was not loaded {label}: {reason}", self.location);
        } else if failed.count == LOGGED + 1 {
            tracing::error!(
                "{}: more records of {name} were not loaded; they are counted",
                self.location
            );
        }
        // on one line, so a failure is a line of the run's errors
        let mut text = reason.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some((cut, _)) = text.char_indices().nth(REASON_CHARS) {
            text.truncate(cut);
            text.push_str("...");
        }
        if let Some(known) = failed.reasons.iter_mut().find(|known| known.text == text) {
            known.count += 1;
            if known.labels.len() < NAMED && !label.is_empty() {
                known.labels.push(label.to_string());
            }
        } else if failed.reasons.len() < NAMED {
            failed.reasons.push(Reason {
                text,
                count: 1,
                labels: Some(label.to_string())
                    .filter(|label| !label.is_empty())
                    .into_iter()
                    .collect(),
            });
        }
    }

    fn fail_held(&mut self, facade: &EntityFacade, held: &Held, reason: &str) {
        let label = record_name(facade, &held.record);
        // the label is said once, not in the store's own words too, nor in the reader's
        let named = format!("{} {label}: ", held.record.entity);
        let reason = ["Could not store ", "Could not read "]
            .iter()
            .find_map(|did| reason.strip_prefix(did)?.strip_prefix(&named))
            .unwrap_or(reason);
        self.fail(&held.record.entity, &label, nested(&held.record), reason);
    }

    fn add(&mut self, facade: &EntityFacade, options: &LoadOptions, mut held: Held) {
        if held.record.entity != self.entity {
            self.flush(facade, options);
            self.entity.clone_from(&held.record.entity);
        }
        if self.leaves_out(facade, &mut held.record) {
            return;
        }
        let entity = held.record.entity.clone();
        // as text until here; the foreign key look-ups compare values of the fields' types
        if let Err(err) = convert_fields(facade, &entity, &mut held.record.fields) {
            return self.fail_held(facade, &held, &error_chain(&err));
        }
        self.bytes += size_of_record(&held.record);
        self.batch.push(Rc::new(held));
        if self.batch.len() >= BATCH_RECORDS || self.bytes >= BATCH_BYTES {
            self.flush(facade, options);
        }
    }

    /// Whether the record is of an entity a snapshot does not bring; the records nested in it that are, are dropped.
    fn leaves_out(&mut self, facade: &EntityFacade, record: &mut Record) -> bool {
        let known = self.left_out.get(&record.entity).copied();
        let reason = known.unwrap_or_else(|| {
            let reason = snapshot_left_out(facade, &record.entity);
            if let Some(reason) = reason {
                tracing::warn!(
                    "{}: the records of {} are not loaded: {reason}",
                    self.location,
                    record.entity
                );
            }
            self.left_out.insert(record.entity.clone(), reason);
            reason
        });
        if let Some(reason) = reason {
            self.skip(&record.entity, reason);
            for child in &record.children {
                self.skip_tree(child, "the record it is nested in is left out");
            }
            return true;
        }
        record.children.retain_mut(|child| !self.leaves_out(facade, child));
        false
    }

    fn skip(&mut self, entity: &str, reason: &'static str) {
        *self.skipped.entry((entity.to_string(), reason)).or_default() += 1;
    }

    fn skip_tree(&mut self, record: &Record, reason: &'static str) {
        self.skip(&record.entity, reason);
        for child in &record.children {
            self.skip_tree(child, reason);
        }
    }

    /// Write the records read, then the ones that waited for them.
    fn flush(&mut self, facade: &EntityFacade, options: &LoadOptions) {
        let batch = std::mem::take(&mut self.batch);
        self.bytes = 0;
        let Some(first) = batch.first() else { return };
        let done = if self.linked.contains(&first.record.entity) {
            None
        } else {
            self.write(facade, options, &batch, Try::FIRST).ok()
        };
        match done {
            Some(done) => self.commit(facade, &batch, done),
            None => self.write_linked(facade, options, &batch),
        }
        self.release(facade, options);
    }

    /// Write `batch`, records of one entity, in one transaction.
    fn write(
        &mut self,
        facade: &EntityFacade,
        options: &LoadOptions,
        batch: &[Rc<Held>],
        how: Try,
    ) -> Result<Done, Error> {
        let Some(first) = batch.first() else {
            return Ok(Done::default());
        };
        #[cfg(test)]
        {
            self.tries += batch.len();
        }
        let entity = first.record.entity.as_str();
        let history = how.kept && snapshot_keeps_row(facade, entity);
        let rows = if how.kept {
            SnapshotRows::Compare
        } else {
            SnapshotRows::Insert
        };
        let tx = facade.transactions_for(entity)?;
        let timeout = options.timeout.unwrap_or(FILE_TIMEOUT);
        let written = tx.run(TransactionAttribute::UseOrBegin, Some(timeout), || {
            let _pipeline = (!how.exact).then(PipelineWrites::enter);
            let mut done = Done::default();
            for held in batch {
                if history && held.record.children.is_empty() {
                    // known before anything is written, so it does not cost the batch
                    match row_kept(facade, entity, &held.record.fields) {
                        Ok(None) => {}
                        Ok(Some(())) => {
                            done.records += 1;
                            continue;
                        }
                        Err(err) => {
                            done.refused.push((Rc::clone(held), error_chain(&err)));
                            continue;
                        }
                    }
                }
                if how.links {
                    // a look-up that cannot be made leaves it to the write, whose own error is the one to give
                    let missing = self.missing(facade, &held.record).unwrap_or_default();
                    if !missing.is_empty() {
                        done.waits.push((missing, Rc::clone(held)));
                        continue;
                    }
                }
                done.records += write_record(facade, options, held.record.clone(), held.csv, Some(rows))?;
                if how.links {
                    // for the records after it that name it
                    for key in tree_keys(facade, &held.record) {
                        self.seen.add(key);
                    }
                }
            }
            tx.finish_deferred()?;
            // a rule or a service may say its error to the message facade and return
            match (crate::hooks::get().take_errors)() {
                Some(errors) => Err(Error::new(errors)),
                None => Ok(done),
            }
        });
        if written.is_err() {
            // what the failed write said there is its error, not the next record's
            (crate::hooks::get().take_errors)();
            // rows of the transaction that is gone may be among those found there
            self.seen.clear();
        }
        written
    }

    /// The keys of the records that `record`, or one nested in it, names and that are neither there nor in it.
    fn missing(&mut self, facade: &EntityFacade, record: &Record) -> Result<Vec<String>, Error> {
        let own: HashSet<String> = if record.children.is_empty() {
            HashSet::new()
        } else {
            tree_keys(facade, record).into_iter().collect()
        };
        let mut keys = Vec::new();
        let seen = &mut self.seen;
        walk(facade, record, &mut |entity, fields| {
            for missing in missing_related_but(facade, entity, fields, seen)? {
                let key = RelatedSeen::key(&missing.related, &missing.keys);
                if !own.contains(&key) && !keys.contains(&key) {
                    keys.push(key);
                }
            }
            Ok(())
        })?;
        Ok(keys)
    }

    /// Keep what a committed batch left undone, and find the records that waited for what it wrote.
    fn commit(&mut self, facade: &EntityFacade, batch: &[Rc<Held>], done: Done) {
        self.records += done.records;
        if batch.iter().any(|held| holds(&held.record, KEYRING_ENTITY)) {
            // read again now that the keys are there for every thread
            facade.clear_field_keys();
        }
        if batch.iter().any(|held| holds(&held.record, SEQUENCE_ENTITY)) {
            // the ids reserved before are below the ones the snapshot's records have
            sequence::drop_banks(facade);
        }
        let mut undone: HashSet<*const Held> = done.waits.iter().map(|(_, held)| Rc::as_ptr(held)).collect();
        undone.extend(done.refused.iter().map(|(held, _)| Rc::as_ptr(held)));
        for (keys, held) in done.waits {
            self.linked.insert(held.record.entity.clone());
            let bytes = size_of_record(&held.record) + keys.iter().map(|key| key.len() + 64).sum::<usize>();
            if self.waiting.bytes.saturating_add(bytes) > self.waiting_most {
                let reason = format!(
                    "a record it names is not there yet, and the records that wait for theirs hold {} already, the most an \
                     import keeps: import the snapshot again when this import is done",
                    megabytes(self.waiting_most)
                );
                self.fail_held(facade, &held, &reason);
            } else {
                self.waiting.add(keys, held, bytes);
            }
        }
        for (held, reason) in done.refused {
            self.fail_held(facade, &held, &reason);
        }
        if self.waiting.records.is_empty() {
            return;
        }
        for held in batch.iter().filter(|held| !undone.contains(&Rc::as_ptr(held))) {
            for key in tree_keys(facade, &held.record) {
                self.waiting.written(&key, self.ending, &mut self.ready);
            }
        }
    }

    /// Write `batch`, looking up each foreign key first: whole, then the halves of what fails, down to the record that
    /// fails by itself.
    fn write_linked(&mut self, facade: &EntityFacade, options: &LoadOptions, batch: &[Rc<Held>]) {
        match self.write_or_name(facade, options, batch, Try::LINKED) {
            Ok(done) => self.commit(facade, batch, done),
            Err(err) => match batch {
                [] => {}
                [held] => self.fail_held(facade, held, &error_chain(&err)),
                _ => {
                    let (first, second) = batch.split_at(batch.len() / 2);
                    self.write_linked(facade, options, first);
                    self.write_linked(facade, options, second);
                }
            },
        }
    }

    /// [`Self::write`]. One record with others nested in it is tried once more, each write waiting for its result: the
    /// error of the first try may be of one before the record it names.
    fn write_or_name(
        &mut self,
        facade: &EntityFacade,
        options: &LoadOptions,
        batch: &[Rc<Held>],
        how: Try,
    ) -> Result<Done, Error> {
        let written = self.write(facade, options, batch, how);
        match batch {
            [held] if written.is_err() && !held.record.children.is_empty() => {
                self.write(facade, options, batch, how.exact())
            }
            _ => written,
        }
    }

    /// Write the records whose related records are there now, and the ones that waited for those, until none is left.
    fn release(&mut self, facade: &EntityFacade, options: &LoadOptions) {
        while !self.ready.is_empty() {
            let ready = std::mem::take(&mut self.ready);
            if self.ending {
                self.write_waiting(facade, options, ready.into_iter().collect());
                continue;
            }
            let held: Vec<Rc<Held>> = ready
                .into_iter()
                .filter_map(|id| self.waiting.remove(id).map(|wait| wait.held))
                .collect();
            for batch in batches(&held, |held| held) {
                self.write_linked(facade, options, batch);
            }
        }
    }

    /// Write what is left. The records that still wait are tried as they are, since the database may not have the
    /// foreign key (the import drops them first when asked to), with a dummy related record when the load makes those.
    /// One that fails is tried again only when a record it names goes in after it.
    fn finish(&mut self, facade: &EntityFacade, options: &LoadOptions) {
        self.flush(facade, options);
        self.ending = true;
        let _dummies = fk_scope(options.dummy_fks, false);
        let ids: Vec<u64> = self.waiting.records.keys().copied().collect();
        for ids in ids.chunks(BATCH_RECORDS) {
            self.write_waiting(facade, options, ids.to_vec());
            self.release(facade, options);
        }
        for (_, wait) in std::mem::take(&mut self.waiting.records) {
            let reason = wait.error.unwrap_or_default();
            self.fail_held(facade, &wait.held, &reason);
        }
    }

    /// Write waiting records as they are. One that fails goes on waiting, with its error.
    fn write_waiting(&mut self, facade: &EntityFacade, options: &LoadOptions, ids: Vec<u64>) {
        let held: Vec<(u64, Rc<Held>)> = ids
            .into_iter()
            .filter_map(|id| self.waiting.records.get(&id).map(|wait| (id, Rc::clone(&wait.held))))
            .collect();
        for batch in batches(&held, |(_, held)| held) {
            self.write_as_is(facade, options, batch);
        }
    }

    fn write_as_is(&mut self, facade: &EntityFacade, options: &LoadOptions, batch: &[(u64, Rc<Held>)]) {
        let held: Vec<Rc<Held>> = batch.iter().map(|(_, held)| Rc::clone(held)).collect();
        match self.write_or_name(facade, options, &held, Try::AS_IS) {
            Ok(done) => {
                for (id, _) in batch {
                    self.waiting.remove(*id);
                }
                self.commit(facade, &held, done);
            }
            Err(err) => match batch {
                [] => {}
                [(id, _)] => {
                    if let Some(wait) = self.waiting.records.get_mut(id) {
                        wait.error = Some(error_chain(&err));
                    }
                }
                _ => {
                    let (first, second) = batch.split_at(batch.len() / 2);
                    self.write_as_is(facade, options, first);
                    self.write_as_is(facade, options, second);
                }
            },
        }
    }
}

/// `items` in runs of records of one entity that fit in one transaction.
fn batches<T>(items: &[T], held: impl Fn(&T) -> &Rc<Held>) -> Vec<&[T]> {
    let mut runs = Vec::new();
    let mut start = 0;
    let mut bytes = 0;
    for (at, item) in items.iter().enumerate() {
        let record = &held(item).record;
        let size = size_of_record(record);
        let first = items.get(start).map(|item| &held(item).record.entity);
        if at > start && (first != Some(&record.entity) || at - start >= BATCH_RECORDS || bytes + size > BATCH_BYTES) {
            runs.extend(items.get(start..at));
            start = at;
            bytes = 0;
        }
        bytes += size;
    }
    runs.extend(items.get(start..).filter(|run| !run.is_empty()));
    runs
}

/// `visit` with the entity and the fields of `record` and of each one nested in it, with the keys it has from the ones
/// around it, as the write gives them.
fn walk(
    facade: &EntityFacade,
    record: &Record,
    visit: &mut dyn FnMut(&str, &FieldMap) -> Result<(), Error>,
) -> Result<(), Error> {
    fn nested(
        facade: &EntityFacade,
        record: &Record,
        ancestor: &FieldMap,
        visit: &mut dyn FnMut(&str, &FieldMap) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut fields = record.fields.clone();
        inherit_pk_fields(facade, &record.entity, ancestor, &mut fields)?;
        convert_fields(facade, &record.entity, &mut fields)?;
        visit(&record.entity, &fields)?;
        let shared = shared_pks(&*shape_of(facade, &record.entity)?, &fields, ancestor);
        for child in &record.children {
            nested(facade, child, &shared, visit)?;
        }
        Ok(())
    }
    if record.children.is_empty() {
        return visit(&record.entity, &record.fields);
    }
    nested(facade, record, &FieldMap::new(), visit)
}

/// The keys, as [`RelatedSeen::key`], of `record` and of each one nested in it.
fn tree_keys(facade: &EntityFacade, record: &Record) -> Vec<String> {
    let mut keys = Vec::new();
    // one whose key is not whole is given its own by the write, which nothing in the snapshot names
    let walked = walk(facade, record, &mut |entity, fields| {
        if let Ok(key) = facade.pk_map(entity, fields) {
            keys.push(RelatedSeen::key(entity, &key));
        }
        Ok(())
    });
    if let Err(err) = walked {
        tracing::debug!("no keys of a record of {}: {err}", record.entity);
    }
    keys
}

/// How many records are nested in `record`.
fn nested(record: &Record) -> u64 {
    record.children.iter().map(|child| 1 + nested(child)).sum()
}

/// Whether `record`, or one nested in it, is of `entity`.
fn holds(record: &Record, entity: &str) -> bool {
    record.entity == entity || record.children.iter().any(|child| holds(child, entity))
}

fn megabytes(bytes: usize) -> String {
    format!("{} MiB", bytes / (1024 * 1024))
}

/// About how many bytes a record and those nested in it take in memory.
fn size_of_record(record: &Record) -> usize {
    let values = record.fields.values().map(size_of_value);
    let nested = record.children.iter().map(size_of_record);
    values.chain(nested).fold(200_usize, usize::saturating_add)
}

/// About the bytes a value holds, each one in a json field's document with its key.
fn size_of_value(value: &Value) -> usize {
    let held = match value {
        Value::String(text) => text.len(),
        Value::Bytes(bytes) => bytes.len(),
        Value::Map(entries) => entries.iter().fold(0_usize, |sum, (key, value)| {
            sum.saturating_add(key.len() + size_of_value(value))
        }),
        Value::List(items) => items.iter().map(size_of_value).fold(0, usize::saturating_add),
        _ => 0,
    };
    held.saturating_add(64)
}

#[cfg(test)]
#[path = "restore_tests.rs"]
mod tests;
