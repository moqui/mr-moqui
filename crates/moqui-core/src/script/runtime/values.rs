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

//! Reading context-stack values from Rust: entity values and lists as maps and items, and frame
//! calls the screen renderer makes between its own steps.

use moqui_lib::sync::lock;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use moqui_lib::object::HostObject;

use super::*;
use crate::context::ExecutionContext;
use crate::entity::{EntityList, EntityValue};
use crate::script::host::entities::ScriptList;

/// The fields of a map or an entity value, an entity value's localized fields in the user's locale and a view's
/// `pq-expression` aliases, as Java's `getMap`.
pub fn value_map(value: &Value) -> Option<moqui_lib::object::ValueMap> {
    match value {
        Value::Map(entries) => Some(entries.clone()),
        Value::Object(object) => {
            let cell = object.downcast::<EntityCell>()?;
            let guard = lock(&cell);
            if !guard.has_l10n() {
                return Some(
                    guard
                        .fields()
                        .iter()
                        .map(|(key, item)| (key.to_string(), item.clone()))
                        .collect(),
                );
            }
            // The lookups are finds and an expression may read this value, so they run with the value unlocked.
            let copy = guard.clone();
            drop(guard);
            let fields = match entity_facade() {
                Some(facade) => copy.localized_fields(&facade),
                None => copy.fields().clone(),
            };
            Some(fields.into_iter().map(|(key, item)| (key.to_string(), item)).collect())
        }
        _ => None,
    }
}

/// Reads the entity values of one answer that leaves the server (Service REST, `sendJsonResponse`, an agent tool's
/// result), as [`value_map`] with what generic access hides of a record left out: a password field and a custom field the
/// user may not see, and an encrypted field replaced by `<field>IsSet`, as entity REST answers it. Nothing is decrypted
/// for it, and an entity that hides nothing costs one lookup a record.
///
/// Only an entity value still says of which entity it is: what a script put in a map of its own is answered as it is.
#[derive(Default)]
pub struct AnswerReader {
    /// By entity, of those that hide a field.
    access: std::collections::HashMap<String, crate::entity::sensitive::GenericAccess>,
    limits_custom_fields: bool,
}

impl AnswerReader {
    /// A reader for a caller that keeps the `customFields` map of a record, which has only the ones the current user sees.
    /// An answer needs no such limit, as it leaves every map out.
    #[must_use]
    pub fn with_custom_fields() -> Self {
        Self {
            limits_custom_fields: true,
            ..Self::default()
        }
    }

    /// The fields of a map or an entity value, for the answer.
    pub fn map(&mut self, value: &Value) -> Option<moqui_lib::object::ValueMap> {
        self.concealed(value).or_else(|| value_map(value))
    }

    /// The fields of an entity value whose entity hides one; `None` for any other value.
    fn concealed(&mut self, value: &Value) -> Option<moqui_lib::object::ValueMap> {
        use crate::entity::{query_rest, sensitive};
        let Value::Object(object) = value else {
            return None;
        };
        let cell = object.downcast::<EntityCell>()?;
        let facade = entity_facade()?;
        let guard = lock(&cell);
        if !self.limits_custom_fields
            && !sensitive::hides_fields(&facade, guard.entity_name())
            && guard.custom_field_keys().next().is_none()
        {
            return None;
        }
        // read with the value unlocked, as in `value_map`
        let copy = guard.clone();
        drop(guard);
        let access = self
            .access
            .entry(copy.entity_name().to_string())
            .or_insert_with(|| sensitive::generic_access(&facade, copy.entity_name()));
        Some(
            query_rest::concealed_fields(&facade, &copy, access)
                .into_iter()
                .collect(),
        )
    }
}

/// One field of a map or entity value, an entity value's localized field in the user's locale or `pq-expression`
/// alias. None when the field is not there.
pub(crate) fn value_field(value: &Value, field: &str) -> Option<Value> {
    match value {
        Value::Map(entries) => entries.get(field).cloned(),
        Value::Object(object) => {
            let cell = object.downcast::<EntityCell>()?;
            let guard = lock(&cell);
            if !guard.localizes(field) {
                return guard.get(field).cloned();
            }
            let Some(facade) = entity_facade() else {
                return guard.get(field).cloned();
            };
            let read = guard.read_localized(&facade, field);
            drop(guard);
            match read {
                Ok(found) => found,
                Err(read) => read.run(&facade),
            }
        }
        _ => None,
    }
}

fn entity_facade() -> Option<crate::entity::EntityFacade> {
    ExecutionContext::with_current(|ec| ec.factory().entity()).flatten()
}

/// What a trace shows of a host object (`script::trace`): an entity value's entity and fields as it holds them (no
/// localized field is looked up), or a script list's length and its first rows.
pub(crate) enum HostParts {
    Entity(String, Vec<(String, Value)>),
    List(usize, Vec<Value>),
}

/// [`HostParts`] of `value`, a list's first `limit` rows; `None` for any other value.
pub(crate) fn host_parts(value: &Value, limit: usize) -> Option<HostParts> {
    let Value::Object(object) = value else {
        return None;
    };
    if let Some(cell) = object.downcast::<EntityCell>() {
        let guard = lock(&cell);
        let fields = guard
            .fields()
            .iter()
            .map(|(key, item)| (key.to_string(), item.clone()))
            .collect();
        return Some(HostParts::Entity(guard.entity_name().to_string(), fields));
    }
    let list = object.downcast::<ScriptList>()?;
    let rows = (0..list.len().min(limit))
        .filter_map(|index| list.cell(index))
        .map(|cell| Value::Object(HostObject(cell as Arc<dyn std::any::Any + Send + Sync>)))
        .collect();
    Some(HostParts::List(list.len(), rows))
}

/// The entity name of an entity value.
pub(crate) fn value_entity_name(value: &Value) -> Option<String> {
    let Value::Object(object) = value else {
        return None;
    };
    let cell = object.downcast::<EntityCell>()?;
    let guard = lock(&cell);
    Some(guard.entity_name().to_string())
}

/// The rows of an entity list a script made, as they are now. `None` for any other value.
pub fn script_list_values(value: &Value) -> Option<Vec<EntityValue>> {
    let Value::Object(object) = value else {
        return None;
    };
    object.downcast::<ScriptList>().map(|list| list.values())
}

/// The items of a list, an entity list, or the values of a map.
pub fn value_items(value: &Value) -> Option<Vec<Value>> {
    match value {
        Value::List(items) => Some(items.clone()),
        Value::Map(entries) => Some(
            moqui_lib::object::data_entries(entries)
                .map(|(_, item)| item.clone())
                .collect(),
        ),
        Value::Object(object) => {
            // A script's list hands out its own rows, so an `<iterate>` entry is the row of the list.
            if let Some(list) = object.downcast::<ScriptList>() {
                return Some(
                    list.cells()
                        .into_iter()
                        .map(|cell| Value::Object(HostObject(cell as Arc<dyn std::any::Any + Send + Sync>)))
                        .collect(),
                );
            }
            // An iterator read as a list is the rows it has not given yet, which closes it.
            if let Some(cursor) = object.downcast::<crate::script::host::list_iterator::IteratorHandle>() {
                return Some(match cursor.rest() {
                    Ok(rows) => rows.into_iter().map(entity_value).collect(),
                    Err(err) => {
                        tracing::error!("Error reading the rest of a cursor as a list: {err}");
                        Vec::new()
                    }
                });
            }
            let list = object.downcast::<EntityList>()?;
            Some(list.values().iter().map(|item| entity_value(item.clone())).collect())
        }
        _ => None,
    }
}

/// An entity value as a context-stack value, shared by reference with scripts.
fn entity_value(value: EntityValue) -> Value {
    Value::Object(HostObject(Arc::new(Mutex::new(value))))
}

/// Pop the top frame and return what it held.
pub(crate) fn pop_context_frame() -> moqui_lib::object::ValueMap {
    STACK.with(|stack| {
        stack
            .borrow_mut()
            .pop()
            .ok()
            .flatten()
            // a popped frame is the stack's alone unless a saved context holds it too: then it is copied
            .map(|frame| Rc::try_unwrap(frame).map_or_else(|shared| shared.borrow().clone(), RefCell::into_inner))
            .unwrap_or_default()
    })
}

/// Put every entry in the top frame.
pub(crate) fn put_context_all(entries: &moqui_lib::object::ValueMap) {
    STACK.with(|stack| {
        let mut stack = stack.borrow_mut();
        for (key, value) in entries {
            let _ = stack.put(key.clone(), value.clone());
        }
    });
}

/// The combined visible names.
pub(crate) fn context_combined() -> moqui_lib::object::ValueMap {
    STACK.with(|stack| stack.borrow().combined_map())
}
