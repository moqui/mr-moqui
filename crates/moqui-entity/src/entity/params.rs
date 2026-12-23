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

//! Columns a find reads and their Java types. `moqui_db` binds the condition values itself.

use std::sync::Arc;

use moqui_db::json_field::{from_database, JSON_JAVA_TYPE};
use moqui_db::model::{EntityDefinition, EntityModel, FieldDefinition};
use moqui_db::sql::FieldRef;
use moqui_lib::error::Error;
use moqui_lib::object::{basic_convert, is_java_type, Value};

use super::value::FieldMap;
use crate::driver::DbRow;

/// Java type name for a dictionary field, when the dictionary has that type.
pub(crate) fn java_of(model: &EntityModel, field: &FieldDefinition) -> Option<String> {
    model
        .dictionary_type(&field.field_type)
        .map(|entry| entry.java_type.clone())
}

pub(crate) fn entity_columns(entity: &EntityDefinition, model: &EntityModel) -> Vec<(Arc<str>, String)> {
    entity
        .fields
        .iter()
        .map(|field| {
            (
                Arc::from(field.name.as_str()),
                java_of(model, field).unwrap_or_default(),
            )
        })
        .collect()
}

/// Output column name to Java type for a view. Function aliases stay unconverted.
pub(crate) fn view_columns(view: &EntityDefinition) -> Vec<(Arc<str>, String)> {
    view.aliases
        .iter()
        .map(|alias| {
            let java = if alias.function.is_some() {
                String::new()
            } else {
                alias.java_type.clone()
            };
            (Arc::from(alias.name.as_str()), java)
        })
        .collect()
}

/// The names a find selects: Java's `selectField` skips a name that is not a field of the entity. A key of a json field
/// (`customFields.severity`) is one, once, whatever the type it is selected with.
///
/// # Errors
///
/// Returns an error for a name of a json field whose key is not one.
pub(crate) fn known_names(entity: &EntityDefinition, names: &[String]) -> Result<Vec<String>, Error> {
    let mut known: Vec<String> = Vec::with_capacity(names.len());
    let mut keys: Vec<String> = Vec::new();
    for name in names {
        if entity.has_field(name) {
            known.push(name.clone());
        } else if let Some(key) = entity.json_key(name)? {
            if !keys.contains(&key.name()) {
                keys.push(key.name());
                known.push(name.clone());
            }
        } else {
            tracing::warn!("{} has no field {name}, not selecting it", entity.full_name);
        }
    }
    Ok(known)
}

/// Whether a find that selects `names` ([`known_names`]) selects `name`, a key of a json field with the same type.
pub(crate) fn is_selected(entity: &EntityDefinition, names: &[String], name: &str) -> Result<bool, Error> {
    if names.iter().any(|selected| selected == name) {
        return Ok(true);
    }
    let Some(key) = entity.json_key(name)? else {
        return Ok(false);
    };
    for selected in names {
        if entity.json_key(selected)?.as_ref() == Some(&key) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The columns of a find's rows: each one's name and Java type.
pub(crate) type RowColumns = Vec<(Arc<str>, String)>;

/// Keep of `columns` those `names` ([`known_names`]) has, all when it is empty, and add each json key it has, under its
/// name without the type.
pub(crate) fn keep_selected(
    entity: &EntityDefinition,
    names: &[String],
    columns: &mut RowColumns,
) -> Result<(), Error> {
    if names.is_empty() {
        return Ok(());
    }
    columns.retain(|(column, _)| names.iter().any(|name| **name == **column));
    for name in names {
        if let Some(key) = entity.json_key(name)? {
            columns.push((Arc::from(key.name()), key.java_type().to_string()));
        }
    }
    Ok(())
}

/// What a find of a plain entity that selects `names` reads, every field when it is empty: the fields in the entity's
/// order, then the json keys, and the columns of its rows.
pub(crate) fn selected_columns(
    entity: &EntityDefinition,
    model: &EntityModel,
    names: &[String],
) -> Result<(Vec<FieldRef>, RowColumns), Error> {
    let mut fields: Vec<FieldRef> = entity
        .fields
        .iter()
        .filter(|field| names.is_empty() || names.contains(&field.name))
        .map(|field| FieldRef::new(&field.name))
        .collect();
    for name in names {
        if entity.json_key(name)?.is_some() {
            fields.push(FieldRef::new(name));
        }
    }
    let mut columns = entity_columns(entity, model);
    keep_selected(entity, names, &mut columns)?;
    Ok((fields, columns))
}

/// The row's values by field name, each converted to its column's Java type. A column the row has that `columns`
/// does not name is kept as read. The values move into the map, so a value is not copied, and the names are the
/// columns' own, shared with every row read with them. A json field is read as its map.
pub(crate) fn map_row(columns: &[(Arc<str>, String)], row: DbRow) -> FieldMap {
    let mut cells = row.columns;
    if columns.is_empty() {
        return cells.into_iter().collect();
    }
    let mut values = FieldMap::new();
    for (index, (name, java)) in columns.iter().enumerate() {
        // A row usually has the columns in the select's order.
        let found = match cells.get(index) {
            Some((cell, _)) if cell == name => Some(index),
            _ => cells.iter().position(|(cell, _)| cell == name),
        };
        let raw = found.map_or(Value::Null, |at| std::mem::replace(&mut cells[at].1, Value::Null));
        let value = if java == JSON_JAVA_TYPE {
            from_database(name, raw)
        } else if is_java_type(&raw, java) {
            raw
        } else {
            basic_convert(&raw, java).value
        };
        let value = strip_zeros(value);
        values.insert(Arc::clone(name), value);
    }
    // A cell taken above is under a name the map has.
    for (name, value) in cells {
        values.entry(name).or_insert(value);
    }
    values
}

/// A decimal read from the database drops the column's trailing zeros (1.000000 reads as 1), so only a value computed in
/// a script carries a scale: the audit log and a value's text show what was stored, not the column's precision. A
/// function alias (a sum of a decimal field) is read the same way, as it carries the column scale too.
fn strip_zeros(value: Value) -> Value {
    match value {
        Value::Decimal(number) => Value::Decimal(number.normalize()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::map_row;
    use crate::driver::DbRow;
    use moqui_lib::object::{to_plain_string, Value};
    use std::sync::Arc;

    #[test]
    fn a_decimal_field_reads_without_the_column_scale() {
        let decimal = |text: &str| Value::Decimal(text.parse().unwrap());
        let row = DbRow {
            columns: vec![
                ("quantity".into(), decimal("1.000000")),
                ("amount".into(), decimal("16.99000")),
                ("total".into(), decimal("100.000000")),
                ("raw".into(), decimal("2.50")),
            ],
            origins: None,
        };
        let columns: Vec<(Arc<str>, String)> = vec![
            ("quantity".into(), "BigDecimal".to_string()),
            ("amount".into(), "BigDecimal".to_string()),
            ("total".into(), "BigDecimal".to_string()),
            ("raw".into(), String::new()),
        ];
        let values = map_row(&columns, row);
        let text = |name: &str| to_plain_string(&values[name]);
        assert_eq!(text("quantity"), "1");
        assert_eq!(text("amount"), "16.99");
        assert_eq!(text("total"), "100");
        // a column with no Java type, such as a function alias (a sum), drops the column scale too
        assert_eq!(text("raw"), "2.5");
    }
}
