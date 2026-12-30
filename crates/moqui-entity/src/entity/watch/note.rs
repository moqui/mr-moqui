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
//! the values: those of a row are kept only until then and only for the lists of pages ([`super::written`]). The entity cache
//! calls this for each write and when a frame ends, in the order that matters: the caches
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
use super::written::{Grounds, RowWrite, Written, STAMP};
use super::Watches;

/// The records of one entity kept for one transaction; past it the commit says that the entity changed.
pub(crate) const KEPT: usize = 5_000;

#[derive(Default)]
struct Notes {
    /// Which records changed is not known: too many, or some were written before anyone watched.
    wide: bool,
    origin: Origin,
    records: Vec<(Record, Arc<Change>)>,
    /// What the lists of pages are judged by.
    written: Written,
    /// What filters were made of was looked at already ([`doubt_grounds`]).
    is_grounded: bool,
}

thread_local! {
    /// By transaction frame and the entity's full name.
    static NOTES: RefCell<HashMap<(u64, String), Notes>> = RefCell::new(HashMap::new());
}

/// Note a write of the rows `rows` of the entity `full_name`. `frame` is the transaction frame, none for a write that
/// committed by itself; `began_unnoted` is whether the frame wrote the entity before anything was noted.
pub(crate) fn write<'a>(
    facade: &EntityFacade,
    full_name: &str,
    write: &RowWrite<'_>,
    rows: impl Iterator<Item = &'a FieldMap>,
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
        add(watches, &mut notes, &plan, write, rows);
        doubt(watches, &notes, &plan);
        finish(watches, notes, &plan);
        return;
    };
    NOTES.with(|slot| {
        let mut slot = slot.borrow_mut();
        let notes = slot.entry((frame, full_name.to_string())).or_insert_with(|| Notes {
            wide: began_unnoted,
            origin: (crate::hooks::get().origin)(),
            ..Notes::default()
        });
        add(watches, notes, &plan, write, rows);
    });
}

fn add<'a>(
    watches: &Watches,
    notes: &mut Notes,
    plan: &Plan,
    write: &RowWrite<'_>,
    rows: impl Iterator<Item = &'a FieldMap>,
) {
    let (operation, fields) = (write.operation, write.fields);
    if notes.wide {
        return;
    }
    let change = change_of(notes, operation, fields);
    // a row that comes or goes changes what is shown of the record it belongs to
    let owners = plan.full && operation != "update";
    for values in rows {
        match plan.maker.key(values) {
            Some(key) => {
                notes.records.push((Record::Key(key), Arc::clone(&change)));
                notes.written.add(&watches.lists, plan, key, values, write, &change);
            }
            // a raw write that names no row: all of the entity
            None => notes.wide = true,
        }
        if owners {
            let owners = plan.owner_keys(values);
            notes
                .records
                .extend(owners.map(|(key, _)| (Record::Key(key), Arc::clone(&change))));
        }
        if notes.wide || notes.records.len() > KEPT {
            notes.wide = true;
            notes.records = Vec::new();
            notes.written = Written::default();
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

/// Say what is noted. A list is told that some rows changed, which ones is not known, only when it has no filter: of any
/// other that would say that there are rows its user may not see ([`super::Watches::take_news`]).
fn finish(watches: &Watches, notes: Notes, plan: &Plan) {
    let any = |origin| {
        Arc::new(Change {
            origin,
            fields: Vec::new(),
        })
    };
    if notes.wide {
        watches.publish(&[(Record::AnyOf(plan.entity), any(notes.origin))], plan.entity);
        return;
    }
    watches.publish(&notes.records, plan.entity);
    let mut news = notes.written.finish(&watches.lists, plan);
    if news.is_wide {
        let change = any(notes.origin);
        for list in watches.lists.unfiltered(plan.entity) {
            if !news.told.iter().any(|(told, _)| *told == list) {
                news.told.push((list, Arc::clone(&change)));
            }
        }
        news.silent += 1;
    }
    watches.publish_lists(news);
}

/// Put in doubt what filters were made of and `notes` may change.
fn doubt(watches: &Watches, notes: &Notes, plan: &Plan) {
    let grounds = if notes.wide {
        Grounds::All
    } else {
        notes.written.grounds(&watches.lists, plan)
    };
    match grounds {
        Grounds::Of(lists) => watches.doubt(&lists),
        Grounds::All => watches.doubt_all(plan.entity),
    }
}

/// So for all that the frame wrote, before anyone is told of any of it.
fn doubt_grounds(facade: &EntityFacade, frame: u64) {
    let watches = facade.watches();
    if !watches.has_any_grounds() {
        return;
    }
    let names: Vec<String> = NOTES.with(|slot| {
        let slot = slot.borrow();
        let of_it = slot
            .iter()
            .filter(|((of, _), notes)| *of == frame && !notes.is_grounded);
        of_it.map(|((_, name), _)| name.clone()).collect()
    });
    for name in names {
        let Ok(Some(plan)) = cache::watch_plan(facade, &name) else {
            continue;
        };
        NOTES.with(|slot| {
            if let Some(notes) = slot.borrow_mut().get_mut(&(frame, name)) {
                doubt(watches, notes, &plan);
                notes.is_grounded = true;
            }
        });
    }
}

/// The frame committed its writes of the entity `full_name`: say so. With nothing noted, all of them were written before
/// anyone watched. `in_sim` is whether the writes were a simulation's.
pub(crate) fn committed(facade: &EntityFacade, frame: u64, full_name: &str, in_sim: bool) {
    super::rights::committed(facade, frame);
    if !in_sim {
        doubt_grounds(facade, frame);
    }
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
        ..Notes::default()
    });
    if !notes.is_grounded {
        doubt(watches, &notes, &plan);
    }
    finish(watches, notes, &plan);
}

/// The frame rolled back.
pub(crate) fn rolled_back(frame: u64, full_name: &str) {
    super::rights::rolled_back(frame);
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
    super::rights::clear();
}
