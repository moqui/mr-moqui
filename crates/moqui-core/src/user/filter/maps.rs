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

//! The maps of the entity filters, evaluated once for a find or a write. A map that reads the database, such as one that
//! lists the user's orders, is kept for the transaction too, for as long as nothing it goes by changes: the user and what
//! narrows them, their context, the shared map, the records that authorize the frame, and the entities it read.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::Ordering;

use moqui_lib::object::{to_plain_string, Value, ValueMap};
use sha2::{Digest, Sha256};

use super::super::authz::generation;
use super::super::{session, withhold};
use super::{authz_ids, Filter};
use crate::context::{Error, ExecutionContext};
use crate::entity::cache::{keep_answer, kept_answer};
use crate::entity::watch::grounds;
use crate::entity::EntityFacade;

/// A map as it is evaluated.
struct Evaluating {
    expression: String,
    /// The entities it has read, by the names of the finds.
    read: BTreeSet<String>,
}

thread_local! {
    /// The maps being evaluated on this thread, each by an expression of the one before.
    static EVALUATING: RefCell<Vec<Evaluating>> = const { RefCell::new(Vec::new()) };
}

/// An entity was read: noted for the map being evaluated, if one is.
pub(crate) fn note_entity_read(entity_name: &str) {
    EVALUATING.with(|slot| {
        if let Some(map) = slot.borrow_mut().last_mut() {
            if !map.read.contains(entity_name) {
                map.read.insert(entity_name.to_string());
            }
        }
    });
}

/// What the maps of one find or write came to, by expression: a set often gives several entities the same one.
#[derive(Default)]
pub(super) struct Maps(HashMap<String, BTreeMap<String, Value>>);

impl Maps {
    /// The filter's map ([`Filter::filter_map`]) for the user in place.
    ///
    /// # Errors
    ///
    /// The map cannot be evaluated, or is asked for while it is.
    pub(super) fn of(&mut self, facade: &EntityFacade, filter: &Filter) -> Result<&BTreeMap<String, Value>, Error> {
        let expression = &filter.filter_map;
        if !self.0.contains_key(expression) {
            let map = evaluate(facade, filter, expression)?;
            self.0.insert(expression.clone(), map);
        }
        Ok(&self.0[expression])
    }
}

/// `expression`, a map of `filter`, for the user in place.
///
/// # Errors
///
/// The expression fails, or is asked for by what it reads: a find in it is held to the filter it is of.
pub(super) fn evaluate(
    facade: &EntityFacade,
    filter: &Filter,
    expression: &str,
) -> Result<BTreeMap<String, Value>, Error> {
    let within = EVALUATING.with(|slot| slot.borrow().iter().any(|map| map.expression == expression));
    if within {
        return Err(Error::new(format!(
            "the map of filter {} on {} reads what it is the filter of; its finds disable authorization",
            filter.id, filter.entity_name
        )));
    }
    let entity_name = filter.entity_name.as_str();
    // Only a map known to read is looked up: for any other the key costs more than the map.
    let key = if filter.reads.load(Ordering::Relaxed) {
        key_of(expression)
    } else {
        None
    };
    if let Some(key) = &key {
        let kept = kept_answer(facade, entity_name, key, |answer, entities, rest| {
            if grounds::wanted() {
                // one that was made while no page asked what it reads is made again, and one whose date has come
                grounds::rests_on(rest.filter(|rest| !rest.is_over())?);
            }
            for entity in entities {
                note_entity_read(entity);
            }
            Some(entries(answer))
        });
        if let Some(map) = kept.flatten() {
            return Ok(map);
        }
    }
    EVALUATING.with(|slot| {
        slot.borrow_mut().push(Evaluating {
            expression: expression.to_string(),
            read: BTreeSet::new(),
        });
    });
    let ending = Ending;
    // for the page of a tab, which rests on what the map reads
    let making = grounds::begin();
    let map = crate::script::eval_map(expression)?;
    let rest = making.map(grounds::Making::end);
    let mut read = ending.end();
    if read.is_empty() {
        return Ok(map);
    }
    // a record the transaction adds is one of now, which the kept map's time is before
    naming_entities(&map, &mut read);
    filter.reads.store(true, Ordering::Relaxed);
    if let Some(key) = key.or_else(|| key_of(expression)) {
        let answer = Value::Map(map.iter().map(|(name, value)| (name.clone(), value.clone())).collect());
        keep_answer(facade, entity_name, key, read.into_iter().collect(), answer, rest);
    }
    Ok(map)
}

/// Add the entities whose records a map asks for (`_exists`), in its `_list` and `_where` maps too.
fn naming_entities<'m>(map: impl IntoIterator<Item = (&'m String, &'m Value)>, names: &mut BTreeSet<String>) {
    for (key, value) in map {
        match (key.as_str(), value) {
            ("_exists", name) => {
                names.insert(to_plain_string(name));
            }
            ("_where", Value::Map(inner)) => naming_entities(inner.iter(), names),
            ("_list", Value::List(maps)) => {
                for inner in maps {
                    if let Value::Map(inner) = inner {
                        naming_entities(inner.iter(), names);
                    }
                }
            }
            _ => {}
        }
    }
}

fn entries(answer: &Value) -> BTreeMap<String, Value> {
    match answer {
        Value::Map(entries) => entries
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        _ => BTreeMap::new(),
    }
}

/// Takes the innermost map off when its evaluation is over, by an error too.
struct Ending;

impl Ending {
    /// The entities the map read, which the one that asked for it read by it.
    fn end(self) -> BTreeSet<String> {
        let read = Self::take();
        std::mem::forget(self);
        read
    }

    fn take() -> BTreeSet<String> {
        EVALUATING.with(|slot| {
            let mut maps = slot.borrow_mut();
            let read = maps.pop().map(|map| map.read).unwrap_or_default();
            if let Some(outer) = maps.last_mut() {
                outer.read.extend(read.iter().cloned());
            }
            read
        })
    }
}

impl Drop for Ending {
    fn drop(&mut self) {
        Self::take();
    }
}

/// The key a map is kept by: the expression, and all a map may go by beside the database. `None` when some of it cannot
/// be compared, such as an object of a script, so the map is not kept.
fn key_of(expression: &str) -> Option<String> {
    let mut digest = Sha256::new();
    let mut add = |text: &str| {
        digest.update(text.len().to_le_bytes());
        digest.update(text.as_bytes());
    };
    add(expression);
    add(&generation().to_string());
    add(&session::current_user_id().ok().flatten().unwrap_or_default());
    add(&format!("{:?}", withhold::withheld()));
    add(&withhold::floor_scope().unwrap_or_default());
    ExecutionContext::with_current(|ec| {
        add(&format!("{:?}", ec.effective_time()));
        for id in ec.top_authz_info().iter().flat_map(authz_ids) {
            add(id);
        }
        let (user, shared) = (ec.user_context(), ec.shared_map());
        for (name, value) in user.iter().chain(shared.iter()) {
            add(name);
            add_value(value, &mut add)?;
        }
        Some(())
    })??;
    Some(moqui_lib::codec::hex_encode(&digest.finalize()))
}

/// Add `value`, or `None` for one that holds an object, which equals no other.
fn add_value(value: &Value, add: &mut dyn FnMut(&str)) -> Option<()> {
    match value {
        Value::Object(_) => add(moqui_lib::object::WrapMark::name_of(value)?),
        Value::List(items) => {
            add(&format!("list {}", items.len()));
            for item in items {
                add_value(item, add)?;
            }
        }
        Value::Map(entries) => add_entries(entries, add)?,
        Value::Null => add("null"),
        Value::String(text) => {
            add("text");
            add(text);
        }
        Value::Bytes(bytes) => add(&moqui_lib::codec::hex_encode(bytes)),
        other => add(&to_plain_string(other)),
    }
    Some(())
}

fn add_entries(entries: &ValueMap, add: &mut dyn FnMut(&str)) -> Option<()> {
    add(&format!("map {}", entries.len()));
    for (name, value) in entries {
        add(name);
        add_value(value, add)?;
    }
    Some(())
}
