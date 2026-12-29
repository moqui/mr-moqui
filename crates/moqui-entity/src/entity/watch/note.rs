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

//! The records a transaction writes, kept until it commits: each record's key and the names of the fields written, never
//! the values. The entity cache calls this for each write and when a frame ends, in the order that matters: the caches
//! are cleared first, so a tab that reads again reads what was committed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use moqui_lib::error::Error;

use super::super::cache;
use super::super::facade::EntityFacade;
use super::super::value::FieldMap;
use super::news::{Change, Origin};
use super::plan::Plan;
use super::ring::Record;

/// The records of one entity kept for one transaction; past it the commit says that the entity changed.
const KEPT: usize = 5_000;
/// The field every update writes.
const STAMP: &str = "lastUpdatedStamp";

#[derive(Default)]
struct Notes {
    /// Which records changed is not known: too many, or some were written before anyone watched.
    wide: bool,
    origin: Origin,
    records: Vec<(Record, Arc<Change>)>,
}

thread_local! {
    /// By transaction frame and the entity's full name.
    static NOTES: RefCell<HashMap<(u64, String), Notes>> = RefCell::new(HashMap::new());
}

/// Note a write of the rows `rows` of the entity `full_name`. `frame` is the transaction frame, none for a write that
/// committed by itself; `began_unnoted` is whether the frame wrote the entity before anything was noted. `fields` are the
/// names an update wrote, when they are known.
pub(crate) fn write<'a>(
    facade: &EntityFacade,
    full_name: &str,
    operation: &str,
    rows: impl Iterator<Item = &'a FieldMap>,
    fields: Option<&[String]>,
    frame: Option<u64>,
    began_unnoted: bool,
) {
    let watches = facade.watches();
    if !watches.noting() || in_sim(full_name) {
        return;
    }
    let Ok(Some(plan)) = cache::watch_plan(facade, full_name) else {
        return;
    };
    let Some(frame) = frame else {
        let mut notes = Notes {
            origin: (crate::hooks::get().origin)(),
            ..Notes::default()
        };
        add(&mut notes, &plan, operation, rows, fields);
        watches.publish(&finished(notes, &plan));
        return;
    };
    NOTES.with(|slot| {
        let mut slot = slot.borrow_mut();
        let notes = slot.entry((frame, full_name.to_string())).or_insert_with(|| Notes {
            wide: began_unnoted,
            origin: (crate::hooks::get().origin)(),
            records: Vec::new(),
        });
        add(notes, &plan, operation, rows, fields);
    });
}

fn add<'a>(
    notes: &mut Notes,
    plan: &Plan,
    operation: &str,
    rows: impl Iterator<Item = &'a FieldMap>,
    fields: Option<&[String]>,
) {
    if notes.wide {
        return;
    }
    let change = change_of(notes, operation, fields);
    // a row that comes or goes changes what is shown of the record it belongs to
    let owners = plan.full && operation != "update";
    for row in rows {
        match plan.maker.key(row) {
            Some(key) => notes.records.push((Record::Key(key), Arc::clone(&change))),
            // a raw write that names no row: all of the entity
            None => notes.wide = true,
        }
        if owners {
            let owners = plan.owner_keys(row);
            notes
                .records
                .extend(owners.map(|(key, _)| (Record::Key(key), Arc::clone(&change))));
        }
        if notes.wide || notes.records.len() > KEPT {
            notes.wide = true;
            notes.records = Vec::new();
            return;
        }
    }
}

/// The change of a write of `fields`: the last one's when that was of the same fields, as the writes of a loop are.
fn change_of(notes: &Notes, operation: &str, fields: Option<&[String]>) -> Arc<Change> {
    let names = || {
        fields
            .filter(|_| operation == "update")
            .into_iter()
            .flatten()
            .filter(|name| *name != STAMP)
    };
    if let Some((_, last)) = notes.records.last() {
        if last.fields.iter().map(|name| &**name).eq(names().map(String::as_str)) {
            return Arc::clone(last);
        }
    }
    Arc::new(Change {
        origin: notes.origin.clone(),
        fields: names().map(|name| Arc::from(name.as_str())).collect(),
    })
}

fn finished(notes: Notes, plan: &Plan) -> Vec<(Record, Arc<Change>)> {
    if !notes.wide {
        return notes.records;
    }
    let change = Arc::new(Change {
        origin: notes.origin,
        fields: Vec::new(),
    });
    vec![(Record::AnyOf(plan.entity), change)]
}

/// The frame committed its writes of the entity `full_name`: say so. With nothing noted, all of them were written before
/// anyone watched. `in_sim` is whether the writes were a simulation's.
pub(crate) fn committed(facade: &EntityFacade, frame: u64, full_name: &str, in_sim: bool) {
    let notes = take(frame, full_name);
    let watches = facade.watches();
    if in_sim || !watches.noting() {
        return;
    }
    let Ok(Some(plan)) = cache::watch_plan(facade, full_name) else {
        return;
    };
    let notes = notes.unwrap_or_else(|| Notes {
        wide: true,
        origin: (crate::hooks::get().origin)(),
        records: Vec::new(),
    });
    watches.publish(&finished(notes, &plan));
}

/// The frame rolled back.
pub(crate) fn rolled_back(frame: u64, full_name: &str) {
    take(frame, full_name);
}

fn take(frame: u64, full_name: &str) -> Option<Notes> {
    NOTES.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_empty() {
            return None;
        }
        slot.remove(&(frame, full_name.to_string()))
    })
}

/// Whether a write of the entity here is a simulation's, which nobody else is to hear of.
pub(crate) fn in_sim(full_name: &str) -> bool {
    cache::sim_flag() && !cache::SIM_PRODUCTION_ENTITIES.contains(&full_name)
}

/// Say that the record of `entity_name` with the key values in `values` changed, for code that writes with its own SQL:
/// when the transaction in place commits, or now with none. `fields` are the names of the fields written, when known.
///
/// # Errors
///
/// Returns an error when there is no such entity, or no transaction manager for it.
pub fn note_changed(
    facade: &EntityFacade,
    entity_name: &str,
    values: &FieldMap,
    fields: Option<&[String]>,
) -> Result<(), Error> {
    cache::note_watch(facade, entity_name, "update", values, fields)
}

/// Forget the notes of frames that are gone.
pub(crate) fn clear() {
    NOTES.with(|slot| slot.borrow_mut().clear());
}
