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

//! The `ec.entity` functions over an entity's `type="vector"` fields (docs/data/Vector-Search.md). The nearest find is
//! a step of the find builder (`find.nearest(field, {text | vector, limit, minScore})`, [`super::entities`]).
//!
//! ```text
//! ec.entity.vectorStatus(entityName, fieldName) -> {available, reason, profile, dimensions, frameworkFilled, embedsText}
//! ec.entity.vectorFields() -> [{entityName, fieldName, ...the status}]
//! ec.entity.setVector(entityName, pk, fieldName, value) -> whether the row was there. `value` is an array of numbers,
//!     text for the profile's embedder, or null to clear. Only for a field with no embed-from.
//! ec.entity.embedPendingVectors({entityName, fieldName, limit}) -> [{entityName, fieldName, read, embedded, unchanged,
//!     empty, failed, skipped, error}] for the named field, or for every framework-filled field that is available
//! ec.entity.vectorBacklog({entityName, fieldName}) -> [{entityName, fieldName, pending}]
//! ```

use moqui_lib::object::{to_plain_string, Value, ValueMap};

use super::entities::lib;
use super::{entity_facade, method, Call, HostError, Method, Ret};
use crate::entity::vector_field::{NearestInput, NearestQuery, VectorInput, VectorStatus};
use crate::entity::EntityFacade;

pub(super) static VECTOR_STATUS: Method = method!("ec.entity", "vectorStatus", [Text, Text], vector_status);
pub(super) static VECTOR_FIELDS: Method = method!("ec.entity", "vectorFields", [], vector_fields);
pub(super) static SET_VECTOR: Method = method!("ec.entity", "setVector", [Text, Value, Text, Value], set_vector);
pub(super) static EMBED_PENDING_VECTORS: Method = method!(
    "ec.entity",
    "embedPendingVectors",
    [OptValue],
    None,
    embed_pending_vectors
);
pub(super) static VECTOR_BACKLOG: Method = method!("ec.entity", "vectorBacklog", [OptValue], None, vector_backlog);

/// The numbers of an array argument as a vector.
pub(super) fn floats(value: &Value) -> Result<Vec<f32>, HostError> {
    let Value::List(items) = value else {
        return Err(HostError::message("a vector is an array of numbers"));
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    items
        .iter()
        .map(|item| match item {
            Value::F64(number) if number.is_finite() => Ok(*number as f32),
            Value::I32(number) => Ok(*number as f32),
            Value::I64(number) => Ok(*number as f32),
            Value::Decimal(_) | Value::String(_) => to_plain_string(item)
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|number| number.is_finite())
                .ok_or_else(|| HostError::message("a vector is an array of numbers")),
            _ => Err(HostError::message("a vector is an array of finite numbers")),
        })
        .collect()
}

/// The nearest part a script names: `nearest(field, options)`, where `options` is the query text, the query vector,
/// or `{text | vector, limit, minScore}`.
pub(super) fn nearest_query(field: &str, options: &Value) -> Result<NearestQuery, HostError> {
    if field.trim().is_empty() {
        return Err(HostError::message("nearest needs the name of a vector field"));
    }
    let mut query = NearestQuery {
        field: field.to_string(),
        input: NearestInput::Text(String::new()),
        limit: None,
        min_score: None,
    };
    match options {
        Value::Map(map) => {
            let given = |name: &str| map.get(name).filter(|value| !matches!(value, Value::Null));
            query.input = match (given("vector"), given("text")) {
                (Some(_), Some(_)) => {
                    return Err(HostError::message("nearest takes text or a vector, not both"));
                }
                (Some(vector), None) => NearestInput::Vector(floats(vector)?),
                (None, Some(text)) => NearestInput::Text(to_plain_string(text)),
                // no text is no query: the find answers no rows, as a search for nothing does
                (None, None) => NearestInput::Text(String::new()),
            };
            if let Some(limit) = given("limit") {
                let text = to_plain_string(limit);
                let number = text
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|number| number.is_finite() && *number >= 1.0)
                    .ok_or_else(|| HostError::message("nearest limit is a whole number of 1 or more"))?;
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                {
                    query.limit = Some(number.min(1_000_000.0) as usize);
                }
            }
            if let Some(floor) = given("minScore") {
                let text = to_plain_string(floor);
                if !text.trim().is_empty() {
                    query.min_score = Some(
                        text.trim()
                            .parse::<f64>()
                            .ok()
                            .filter(|number| number.is_finite())
                            .ok_or_else(|| HostError::message("nearest minScore is a number"))?,
                    );
                }
            }
        }
        Value::List(_) => query.input = NearestInput::Vector(floats(options)?),
        Value::Null => {}
        other => query.input = NearestInput::Text(to_plain_string(other)),
    }
    Ok(query)
}

fn status_map(entity: &str, field: &str, status: &VectorStatus) -> ValueMap {
    let mut map = ValueMap::default();
    map.insert("entityName".to_string(), Value::string(entity));
    map.insert("fieldName".to_string(), Value::string(field));
    map.insert("available".to_string(), Value::Bool(status.available));
    map.insert("reason".to_string(), Value::string(status.reason.clone()));
    map.insert("profile".to_string(), Value::string(status.profile.clone()));
    map.insert(
        "dimensions".to_string(),
        Value::I64(i64::try_from(status.dimensions).unwrap_or(0)),
    );
    map.insert("frameworkFilled".to_string(), Value::Bool(status.framework_filled));
    map.insert("embedsText".to_string(), Value::Bool(status.embeds_text));
    map
}

fn vector_status(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let (entity, field) = (call.text_or_empty(0), call.text_or_empty(1));
    let status = entity_facade()?.vector_status(&entity, &field);
    Ok(Ret::Value(Value::Map(status_map(&entity, &field, &status))))
}

fn vector_fields(_: &mut Call<'_>) -> Result<Ret, HostError> {
    let facade = entity_facade()?;
    let list = facade
        .vector_fields()
        .into_iter()
        .map(|(entity, field)| Value::Map(status_map(&entity, &field, &facade.vector_status(&entity, &field))))
        .collect();
    Ok(Ret::Value(Value::List(list)))
}

/// The row's key by field name: a map of the primary key fields, or one value for an entity with one key field.
fn key_of(facade: &EntityFacade, entity: &str, key: &Value) -> Result<Vec<(String, Value)>, HostError> {
    match key {
        Value::Map(map) => Ok(map.iter().map(|(name, value)| (name.clone(), value.clone())).collect()),
        Value::Null | Value::List(_) => Err(HostError::message(
            "setVector needs the row's primary key: a map of its key fields, or the value of a single key field",
        )),
        single => {
            let keys = facade
                .with_entity(entity, |definition, _, _| {
                    Ok(definition
                        .fields
                        .iter()
                        .filter(|field| field.is_pk)
                        .map(|field| field.name.clone())
                        .collect::<Vec<String>>())
                })
                .map_err(lib)?;
            match keys.as_slice() {
                [name] => Ok(vec![(name.clone(), single.clone())]),
                _ => Err(HostError::message(format!(
                    "{entity} has {} primary key fields: setVector needs a map of them",
                    keys.len()
                ))),
            }
        }
    }
}

fn set_vector(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let (entity, field) = (call.text_or_empty(0), call.text_or_empty(2));
    let facade = entity_facade()?;
    let key = key_of(&facade, &entity, &call.value_or_null(1))?;
    let input = match call.value_or_null(3) {
        Value::Null => VectorInput::Clear,
        list @ Value::List(_) => VectorInput::Vector(floats(&list)?),
        Value::Map(_) => {
            return Err(HostError::message(
                "setVector takes an array of numbers, text to embed, or null to clear",
            ));
        }
        text => VectorInput::Text(to_plain_string(&text)),
    };
    Ok(Ret::from(
        facade.set_vector(&entity, &key, &field, &input).map_err(lib)?,
    ))
}

/// The options map of a call, empty when none was passed.
fn options(call: &Call<'_>) -> Result<ValueMap, HostError> {
    match call.value(0) {
        None | Some(Value::Null) => Ok(ValueMap::default()),
        Some(Value::Map(map)) => Ok(map.clone()),
        Some(_) => Err(HostError::message("expected a map of options")),
    }
}

fn text_of(map: &ValueMap, name: &str) -> String {
    map.get(name)
        .map(to_plain_string)
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// The fields a call is about: the one it names (an error when it is not there or not usable), or every
/// framework-filled field that is available now.
fn targets(facade: &EntityFacade, map: &ValueMap) -> Result<Vec<(String, String)>, HostError> {
    let (entity, field) = (text_of(map, "entityName"), text_of(map, "fieldName"));
    if !entity.is_empty() && !field.is_empty() {
        return Ok(vec![(entity, field)]);
    }
    if !field.is_empty() {
        return Err(HostError::message("fieldName needs entityName"));
    }
    Ok(facade
        .vector_fields()
        .into_iter()
        .filter(|(name, _)| entity.is_empty() || *name == entity)
        .filter(|(name, field)| {
            let status = facade.vector_status(name, field);
            status.available && status.framework_filled && status.embeds_text
        })
        .collect())
}

fn count_of(number: usize) -> Value {
    Value::I64(i64::try_from(number).unwrap_or(i64::MAX))
}

fn embed_pending_vectors(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let map = options(call)?;
    let facade = entity_facade()?;
    let named = !text_of(&map, "fieldName").is_empty();
    let limit = text_of(&map, "limit").parse::<usize>().unwrap_or(0);
    let mut list = Vec::new();
    for (entity, field) in targets(&facade, &map)? {
        let mut entry = ValueMap::default();
        entry.insert("entityName".to_string(), Value::string(entity.clone()));
        entry.insert("fieldName".to_string(), Value::string(field.clone()));
        match facade.embed_pending_vectors(&entity, &field, limit) {
            Ok(fill) => {
                entry.insert("read".to_string(), count_of(fill.read));
                entry.insert("embedded".to_string(), count_of(fill.embedded));
                entry.insert("unchanged".to_string(), count_of(fill.unchanged));
                entry.insert("empty".to_string(), count_of(fill.empty));
                entry.insert("failed".to_string(), count_of(fill.failed));
                entry.insert("skipped".to_string(), count_of(fill.skipped));
            }
            // a named field's error is the caller's; in a pass over every field one field's does not stop the rest
            Err(err) if named => return Err(lib(err)),
            Err(err) => {
                tracing::warn!("vector field {entity}.{field} was not filled: {}", err.message());
                entry.insert("error".to_string(), Value::string(err.message().to_string()));
            }
        }
        list.push(Value::Map(entry));
    }
    Ok(Ret::Value(Value::List(list)))
}

fn vector_backlog(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let map = options(call)?;
    let facade = entity_facade()?;
    let named = !text_of(&map, "fieldName").is_empty();
    let mut list = Vec::new();
    for (entity, field) in targets(&facade, &map)? {
        let mut entry = ValueMap::default();
        entry.insert("entityName".to_string(), Value::string(entity.clone()));
        entry.insert("fieldName".to_string(), Value::string(field.clone()));
        match facade.vector_backlog(&entity, &field) {
            Ok(pending) => {
                entry.insert(
                    "pending".to_string(),
                    Value::I64(i64::try_from(pending).unwrap_or(i64::MAX)),
                );
            }
            Err(err) if named => return Err(lib(err)),
            Err(err) => {
                entry.insert("error".to_string(), Value::string(err.message().to_string()));
            }
        }
        list.push(Value::Map(entry));
    }
    Ok(Ret::Value(Value::List(list)))
}
