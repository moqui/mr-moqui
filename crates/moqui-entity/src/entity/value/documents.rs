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

//! The `type="json"` fields of a create and an update: what of a document a write changes, as a merge patch of its keys
//! (docs/data/Custom-Fields.md).

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_db::json_field;
use moqui_db::model::{EntityDefinition, FieldDefinition};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::{same_field_value, FieldMap};

/// The json fields of an entity, for a value of it to know which of its fields a map changes the keys of; `None` when it
/// has none. One pointer wide, as every value has one.
pub(crate) type JsonFields = Option<Arc<Vec<Arc<str>>>>;

/// The [`JsonFields`] of `entity`; none for a view, whose values are not written.
pub(crate) fn json_fields(entity: &EntityDefinition) -> JsonFields {
    if entity.is_view || !entity.fields.iter().any(FieldDefinition::is_json) {
        return None;
    }
    let names = entity.fields.iter().filter(|field| field.is_json());
    Some(Arc::new(names.map(|field| Arc::from(field.name.as_str())).collect()))
}

/// What each field set since a value was read held then ([`super::EntityValue::read_before`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct Before {
    set: BTreeMap<Arc<str>, Option<Value>>,
    /// The transaction frame it was read in, when that is known ([`super::EntityValue::read_in`]).
    pub(super) frame: Option<u64>,
}

impl Before {
    pub(super) fn new(set: BTreeMap<Arc<str>, Option<Value>>, frame: Option<u64>) -> Self {
        Self { set, frame }
    }
}

impl std::ops::Deref for Before {
    type Target = BTreeMap<Arc<str>, Option<Value>>;

    fn deref(&self) -> &Self::Target {
        &self.set
    }
}

/// An update's written values on `row`, the row it changes: each field replaced, a json field's keys merged into its
/// document.
pub(crate) fn put_update(row: &mut FieldMap, written: &FieldMap) {
    for (name, value) in written {
        let value = match value {
            // only a json field holds a map
            Value::Map(_) => json_field::merge(row.get(name), value),
            _ => value.clone(),
        };
        row.insert(Arc::clone(name), value);
    }
}

/// Whether an update with these `values` gives a json field some keys: one set since the value was read, or with no
/// `before` one it holds.
pub(super) fn gives_json(entity: &EntityDefinition, values: &FieldMap, before: Option<&Before>) -> bool {
    entity.fields.iter().filter(|field| field.is_json()).any(|field| {
        values.get(field.name.as_str()).is_some_and(gives_keys)
            && before.is_none_or(|before| before.contains_key(field.name.as_str()))
    })
}

/// Whether a value given for a json field may have a key.
pub(super) fn gives_keys(value: &Value) -> bool {
    !moqui_lib::object::is_empty(value)
}

pub(super) fn has_null_key(value: &Value) -> bool {
    matches!(value, Value::Map(entries) if entries.values().any(Value::is_null))
}

/// The keys of `document` whose value is not what `from` has, as a merge patch.
pub(super) fn patch_of(from: Option<&Value>, document: &Value) -> Value {
    Value::Map(
        json_field::changes(from, document)
            .into_iter()
            .map(|(key, new, _)| (key, new))
            .collect(),
    )
}

/// What a value gives of a json field it was set to, `document`, when it held `held` as it was read: the keys whose value
/// changed from that, and each key given as null, which the row may have though the value does not know it. Every key
/// when it held no document.
pub(super) fn given_patch(held: Option<&Value>, document: &Value) -> Value {
    let (Some(Value::Map(held)), Value::Map(given)) = (held, document) else {
        return document.clone();
    };
    let changed = |(key, value): &(&String, &Value)| value.is_null() || held.get(*key) != Some(value);
    Value::Map(
        given
            .iter()
            .filter(changed)
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}

/// What a value holds after its json field `name`, which holds `held`, is set to `value`: `held` with the keys given,
/// each value in its stored form, and `held` as it is when none is given. A document given as JSON text is one, and is
/// kept as the text until another is set on it. A map that is no document stays as given, for the write to refuse.
pub(super) fn set_document(name: &str, held: Option<&Value>, value: Value) -> Value {
    let read;
    let held = match held {
        Some(Value::Map(_)) => held,
        Some(text @ Value::String(_)) if gives_keys(text) => {
            read = json_field::document(name, text).ok();
            read.as_ref()
        }
        _ => None,
    };
    if held.is_none() && !matches!(value, Value::Map(_)) {
        return value;
    }
    match json_field::document(name, &value) {
        Ok(patch) => json_field::merge_patches(held, &patch),
        Err(_) => value,
    }
}

/// The merge patch of each json field an update gives (see `write_update`): of one set since the value was read, what
/// [`given_patch`] says; with no `before`, every key given. A field with no key to change goes from `plain`, so the
/// update leaves it as the row has it.
pub(super) fn json_patches(entity: &EntityDefinition, before: Option<&Before>, plain: &mut FieldMap) -> FieldMap {
    let mut patches = FieldMap::new();
    for field in entity.fields.iter().filter(|field| field.is_json()) {
        let name = field.name.as_str();
        let Some(document) = plain.get(name) else {
            continue;
        };
        let patch = match before {
            Some(before) => match before.get(name) {
                Some(held) => given_patch(held.as_ref(), document),
                // held as it was read
                None => continue,
            },
            None => document.clone(),
        };
        if gives_keys(&patch) {
            patches.insert(Arc::from(name), patch);
        } else {
            plain.remove(name);
        }
    }
    patches
}

/// After a run-before rule set fields on `plain`, which was `before`: a json field it gave a map is changed in the keys
/// of that map, as an update changes it. Whether any was.
pub(super) fn rule_documents(
    entity: &EntityDefinition,
    before: &FieldMap,
    plain: &mut FieldMap,
) -> Result<bool, Error> {
    let mut changed = false;
    for field in entity.fields.iter().filter(|field| field.is_json()) {
        let name = field.name.as_str();
        let (was, Some(now)) = (before.get(name), plain.get_mut(name)) else {
            continue;
        };
        if was == Some(now) {
            continue;
        }
        *now = json_field::merge_patches(was, &json_field::document(name, now)?);
        changed = changed || was.is_none_or(|was| !same_field_value(was, now));
    }
    Ok(changed)
}

/// The merge patch of each json field among `columns`, those an update writes: what differs from the `stored` row. Each
/// json field of `plain` becomes the document the update leaves, with no null key.
pub(super) fn written_patches(
    entity: &EntityDefinition,
    columns: &[String],
    stored: Option<&FieldMap>,
    plain: &mut FieldMap,
) -> FieldMap {
    let mut patches = FieldMap::new();
    for field in entity.fields.iter().filter(|field| field.is_json()) {
        let name = field.name.as_str();
        let Some(document) = plain.get_mut(name) else {
            continue;
        };
        if columns.iter().any(|column| column == name) {
            patches.insert(
                Arc::from(name),
                patch_of(stored.and_then(|row| row.get(name)), document),
            );
        }
        *document = json_field::merge(None, document);
    }
    patches
}
