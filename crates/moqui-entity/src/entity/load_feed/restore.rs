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
//! record at a time. A record whose related record is not there yet waits for the end of the related entity's records and
//! of the load; one that cannot be written is left out, logged and named in [`LoadResult::failures`]. The entities a
//! snapshot does not bring ([`snapshot_left_out`]) are skipped and counted in [`LoadResult::skipped`].

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};

use super::loader::{convert_fields, record_name, write_record, Record, FILE_TIMEOUT};
use super::{error_chain, LoadFailure, LoadOptions, LoadResult, LoadSkipped};
use crate::entity::data_writer::KEYRING_ENTITY;
use crate::entity::exec::PipelineWrites;
use crate::entity::facade::EntityFacade;
use crate::entity::fk::{fk_scope, missing_related_but, RelatedSeen};
use crate::entity::sensitive::snapshot_left_out;
use crate::entity::sequence::{self, SEQUENCE_ENTITY};
use crate::transaction::TransactionAttribute;

/// The most records, and about the most bytes of their values, written in one transaction.
const BATCH_RECORDS: usize = 500;
const BATCH_BYTES: usize = 8 * 1024 * 1024;
/// The entity of [`LoadOptions::job_run_id`].
const JOB_RUN_ENTITY: &str = "moqui.service.job.ServiceJobRun";
/// The records of one entity named in its failure; the others are counted.
const NAMED: usize = 5;
/// The records of one entity logged one by one.
const LOGGED: u64 = 100;

/// A record a reader handed over, and whether it is a CSV row, which is stored without the entity-auto service.
#[derive(Clone)]
struct Held {
    record: Record,
    csv: bool,
}

/// Why records were left out, how many for that reason, and the first of them.
struct Reason {
    text: String,
    count: u64,
    labels: Vec<String>,
}

/// The records of one entity (or the service elements of one service) that could not be loaded.
#[derive(Default)]
struct Failed {
    count: u64,
    reasons: Vec<Reason>,
}

/// The restore running on this thread.
#[derive(Default)]
struct Restore {
    location: String,
    /// The entity whose records are being read, and those not written yet.
    entity: String,
    batch: Vec<Held>,
    bytes: usize,
    /// The records whose related record was not there, by the entity of that record.
    waiting: BTreeMap<String, Vec<Held>>,
    /// The entities a record of which waited: their foreign keys are looked up at the first try.
    linked: HashSet<String>,
    seen: RelatedSeen,
    /// The entities records were written of, since [`Self::settle`] last asked.
    written: BTreeSet<String>,
    records: u64,
    /// The entries of a zip that could not be read to their end.
    unread: Vec<LoadFailure>,
    failed: BTreeMap<String, Failed>,
    /// Why the records of each entity read so far are left out by rule, or `None`.
    left_out: HashMap<String, Option<&'static str>>,
    skipped: BTreeMap<String, (u64, &'static str)>,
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
    let location = restore.location;
    failures.extend(restore.unread);
    failures.extend(restore.failed.iter().map(|(name, failed)| LoadFailure {
        location: location.clone(),
        reason: failed.text(name),
    }));
    Ok(LoadResult {
        records: restore.records,
        failures,
        skipped: restore
            .skipped
            .into_iter()
            .map(|(entity_name, (records, reason))| LoadSkipped {
                entity_name,
                records,
                reason: reason.to_string(),
            })
            .collect(),
    })
}

/// The failure of a file, or an entry of a zip, that could not be read to its end, logged.
fn not_read(location: &str, err: &Error) -> LoadFailure {
    let reason = error_chain(err);
    tracing::error!("Going on after an error loading {location}: {reason}");
    LoadFailure {
        location: location.to_string(),
        reason,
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
    with_restore(|restore| restore.fail("the data", "", error_chain(err)));
}

/// Call a service element after the records before it. One that fails is a failure of the result.
pub(super) fn call_service(
    facade: &EntityFacade,
    options: &LoadOptions,
    name: &str,
    call: impl FnOnce() -> Result<(), Error>,
) {
    with_restore(|restore| {
        restore.end_entity(facade, options);
        let called = call().and_then(|()| match (crate::hooks::get().take_errors)() {
            Some(errors) => Err(Error::new(errors)),
            None => Ok(()),
        });
        if let Err(err) = called {
            restore.fail(name, "", error_chain(&err));
        }
    });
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
            parts.push(format!("and {} more, in the server log", self.count - told));
        }
        format!(
            "{} record{} of {name} not loaded: {}",
            self.count,
            plural(self.count),
            parts.join("; ")
        )
    }
}

impl Restore {
    /// Keep a record that was not loaded, by its entity and reason, and log it.
    fn fail(&mut self, name: &str, label: &str, reason: String) {
        let failed = self.failed.entry(name.to_string()).or_default();
        failed.count += 1;
        if failed.count <= LOGGED {
            tracing::error!("{}: a record of {name} was not loaded {label}: {reason}", self.location);
        } else if failed.count == LOGGED + 1 {
            tracing::error!(
                "{}: more records of {name} were not loaded; they are counted",
                self.location
            );
        }
        if let Some(known) = failed.reasons.iter_mut().find(|known| known.text == reason) {
            known.count += 1;
            if known.labels.len() < NAMED && !label.is_empty() {
                known.labels.push(label.to_string());
            }
        } else if failed.reasons.len() < NAMED {
            failed.reasons.push(Reason {
                text: reason,
                count: 1,
                labels: Some(label.to_string())
                    .filter(|label| !label.is_empty())
                    .into_iter()
                    .collect(),
            });
        }
    }

    fn add(&mut self, facade: &EntityFacade, options: &LoadOptions, mut held: Held) {
        if held.record.entity != self.entity {
            self.end_entity(facade, options);
            self.entity.clone_from(&held.record.entity);
        }
        if self.leaves_out(facade, &mut held.record) {
            return;
        }
        let entity = held.record.entity.clone();
        if options.job_run_id.is_some()
            && entity == JOB_RUN_ENTITY
            && held.record.fields.get("jobRunId").map(to_plain_string) == options.job_run_id
        {
            self.skip(&entity, "its id is the one of this import's own run");
            return;
        }
        // as text until here; the foreign key look-ups compare values of the fields' types
        if let Err(err) = convert_fields(facade, &entity, &mut held.record.fields) {
            let label = record_name(facade, &held.record);
            return self.fail(&entity, &label, error_chain(&err));
        }
        self.bytes += size_of_record(&held.record);
        self.batch.push(held);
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
            return true;
        }
        record.children.retain_mut(|child| !self.leaves_out(facade, child));
        false
    }

    fn skip(&mut self, entity: &str, reason: &'static str) {
        self.skipped.entry(entity.to_string()).or_insert((0, reason)).0 += 1;
    }

    /// Write what is left of the entity being read, and the records that waited for one of it.
    fn end_entity(&mut self, facade: &EntityFacade, options: &LoadOptions) {
        self.flush(facade, options);
        let entity = std::mem::take(&mut self.entity);
        self.settle(facade, options, vec![entity]);
    }

    fn flush(&mut self, facade: &EntityFacade, options: &LoadOptions) {
        let batch = std::mem::take(&mut self.batch);
        self.bytes = 0;
        let Some(first) = batch.first() else { return };
        // most batches go in as they are: the look-ups cost a query for each foreign key of each record
        if self.linked.contains(&first.record.entity) || self.write(facade, options, &batch, false).is_err() {
            self.write_linked(facade, options, &batch);
        }
    }

    /// Write `batch`, records of one entity, in one transaction. With `look_up` a record whose related record is not
    /// there is not written and waits for it.
    fn write(
        &mut self,
        facade: &EntityFacade,
        options: &LoadOptions,
        batch: &[Held],
        look_up: bool,
    ) -> Result<(), Error> {
        let Some(first) = batch.first() else { return Ok(()) };
        let entity = first.record.entity.as_str();
        let tx = facade.transactions_for(entity)?;
        let mut waits: Vec<(String, &Held)> = Vec::new();
        let timeout = options.timeout.unwrap_or(FILE_TIMEOUT);
        let written = tx.run(TransactionAttribute::UseOrBegin, Some(timeout), || {
            let _pipeline = PipelineWrites::enter();
            let mut count = 0_u64;
            for held in batch {
                if look_up {
                    // a look-up that cannot be made leaves it to the write, whose own error is the one to give
                    let missing = missing_related_but(facade, entity, &held.record.fields, &mut self.seen);
                    if let Some(missing) = missing.unwrap_or_default().into_iter().next() {
                        waits.push((missing.related, held));
                        continue;
                    }
                }
                count += if entity == SEQUENCE_ENTITY {
                    sequence::raise(facade, &held.record.fields)?;
                    1
                } else {
                    write_record(facade, options, held.record.clone(), held.csv)?
                };
            }
            tx.finish_deferred()?;
            // a rule or a service may say its error to the message facade and return
            match (crate::hooks::get().take_errors)() {
                Some(errors) => Err(Error::new(errors)),
                None => Ok(count),
            }
        });
        let count = match written {
            Ok(count) => count,
            Err(err) => {
                // what the failed write said there is its error, not the next record's
                (crate::hooks::get().take_errors)();
                // rows of the transaction that is gone may be among those found there
                self.seen.clear();
                return Err(err);
            }
        };
        if count > 0 {
            self.records += count;
            self.written.insert(entity.to_string());
        }
        if entity == KEYRING_ENTITY {
            // read again now that the keys are there for every thread
            facade.clear_field_keys();
        } else if entity == SEQUENCE_ENTITY {
            // the ids reserved before are below the ones the snapshot's records have
            sequence::drop_banks(facade);
        }
        for (related, held) in waits {
            self.linked.insert(entity.to_string());
            self.waiting.entry(related).or_default().push(held.clone());
        }
        Ok(())
    }

    /// Write `batch`, looking up each foreign key first: whole, then the halves of what fails, down to the record that
    /// fails by itself.
    fn write_linked(&mut self, facade: &EntityFacade, options: &LoadOptions, batch: &[Held]) {
        let Err(err) = self.write(facade, options, batch, true) else {
            return;
        };
        match batch {
            [] => {}
            [held] => self.fail_held(facade, held, &err),
            _ => {
                let (first, second) = batch.split_at(batch.len() / 2);
                self.write_linked(facade, options, first);
                self.write_linked(facade, options, second);
            }
        }
    }

    fn fail_held(&mut self, facade: &EntityFacade, held: &Held, err: &Error) {
        let label = record_name(facade, &held.record);
        let reason = error_chain(err);
        // the label is said once, not in the store's own words too
        let stored = format!("Could not store {} {label}: ", held.record.entity);
        let reason = reason.strip_prefix(&stored).unwrap_or(&reason).to_string();
        self.fail(&held.record.entity, &label, reason);
    }

    /// Write the records that wait for a record of `related`, and, as those go in, the ones that wait for them, for as
    /// long as some do.
    fn settle(&mut self, facade: &EntityFacade, options: &LoadOptions, mut related: Vec<String>) {
        while let Some(name) = related.pop() {
            let Some(mut held) = self.waiting.remove(&name) else {
                continue;
            };
            let before = held.len();
            // a chain of records stored from its far end moves one link a pass, so every other pass goes the other way
            held.reverse();
            self.written.clear();
            for batch in batches(&held) {
                self.write_linked(facade, options, batch);
            }
            let left = self.waiting.get(&name).map_or(0, Vec::len);
            if left < before {
                related.extend(
                    self.written
                        .iter()
                        .filter(|entity| self.waiting.contains_key(*entity))
                        .cloned(),
                );
                if left > 0 && !related.contains(&name) {
                    related.push(name);
                }
            }
        }
    }

    /// Write what is left. The records that still wait are tried as they are, since the database may not have the
    /// foreign key (the import drops them first when asked to), with a dummy related record when the load makes those.
    fn finish(&mut self, facade: &EntityFacade, options: &LoadOptions) {
        self.end_entity(facade, options);
        loop {
            let names: Vec<String> = self.waiting.keys().cloned().collect();
            self.settle(facade, options, names);
            let waiting = std::mem::take(&mut self.waiting);
            let mut refused = Vec::new();
            let before = self.records;
            {
                let _dummies = fk_scope(options.dummy_fks, false);
                for held in waiting.values() {
                    for batch in batches(held) {
                        self.write_as_is(facade, options, batch, &mut refused);
                    }
                }
            }
            if refused.is_empty() {
                return;
            }
            if self.records == before {
                for (held, err) in &refused {
                    self.fail_held(facade, held, err);
                }
                return;
            }
            // some went in, which others may wait for
            self.waiting
                .insert(String::new(), refused.into_iter().map(|(held, _)| held).collect());
        }
    }

    fn write_as_is(
        &mut self,
        facade: &EntityFacade,
        options: &LoadOptions,
        batch: &[Held],
        refused: &mut Vec<(Held, Error)>,
    ) {
        let Err(err) = self.write(facade, options, batch, false) else {
            return;
        };
        match batch {
            [] => {}
            [held] => refused.push((held.clone(), err)),
            _ => {
                let (first, second) = batch.split_at(batch.len() / 2);
                self.write_as_is(facade, options, first, refused);
                self.write_as_is(facade, options, second, refused);
            }
        }
    }
}

/// `held` in runs of records of one entity that fit in one transaction.
fn batches(held: &[Held]) -> impl Iterator<Item = &[Held]> {
    held.chunk_by(|one, next| one.record.entity == next.record.entity)
        .flat_map(|run| run.chunks(BATCH_RECORDS))
}

/// About how many bytes the values of a record and those nested in it take.
fn size_of_record(record: &Record) -> usize {
    let values = record.fields.values().map(|value| match value {
        Value::String(text) => text.len(),
        Value::Bytes(bytes) => bytes.len(),
        _ => 16,
    });
    let nested = record.children.iter().map(size_of_record);
    values.chain(nested).fold(0_usize, usize::saturating_add)
}

#[cfg(test)]
#[path = "restore_tests.rs"]
mod tests;
