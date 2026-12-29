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

//! What the mapping sets share: tables and mappings written as column lists, the ids made from source keys, the pages
//! of a source table, and reading a row's values.

use jiff::Timestamp;
use moqui_lib::{
    codec::hex_encode,
    error::Error,
    object::{to_plain_string, Value, ValueMap},
};
use rust_decimal::Decimal;
use sha2::{Digest, Sha256};

use super::{source::SnapshotSource, Mapping, Outcome, Table};

/// A table of the Java schema: its key columns, then the others the set reads, each list parted by white space.
pub(super) fn table(name: &str, keys: &str, columns: &str) -> Table {
    let key: Vec<_> = keys.split_whitespace().map(String::from).collect();
    let columns = key
        .iter()
        .cloned()
        .chain(columns.split_whitespace().map(String::from))
        .collect();
    Table {
        name: name.into(),
        schema: "public".into(),
        key,
        columns,
    }
}

/// The one mapping of a table, named as the table is.
pub(super) fn primary(entity: &str, table: Table) -> Mapping {
    Mapping {
        name: table.name.clone(),
        entity: entity.into(),
        role: "primary".into(),
        table,
    }
}

/// The SHA-256 of `parts` as one text. The ids below are cut from it, so a rehearsal and the cutover, and each of two
/// targets, give a source row the same id whatever the page size, the row order or the collation. What goes in is a
/// part of the ids already reviewed: never change the parts of an existing id.
pub(super) fn digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part.as_bytes());
    }
    hex_encode(&hash.finalize())
}

/// An id made from a source key: `JAVA_`, two letters of its kind, and 128 bits of the [`digest`] of `parts`. It fits
/// the 40 characters of an id and is outside the numeric sequences.
pub(super) fn java_id(kind: &str, parts: &[&str]) -> Value {
    debug_assert!(kind.len() == 2, "an id's kind is two letters, got {kind}");
    Value::string(format!("JAVA_{kind}_{:.32}", digest(parts)))
}

/// The field of a dated row's own id, `productAssocId` of `mantle.product.ProductAssoc`.
pub(super) fn id_field(entity: &str) -> String {
    let short = entity.rsplit('.').next().unwrap_or_default();
    let mut letters = short.chars();
    let first = letters.next().map(|c| c.to_ascii_lowercase());
    first.into_iter().chain(letters).chain("Id".chars()).collect()
}

/// The id of the dated row a mapping makes of a source key.
pub(super) fn period_id(mapping: &str, key: &str) -> Value {
    java_id("PD", &[mapping, key])
}

/// A dated row under [`period_id`].
pub(super) fn period_row(mapping: &Mapping, key: &str, mut row: ValueMap) -> Outcome {
    let id = period_id(&mapping.name, key);
    row.insert(id_field(&mapping.entity), id.clone());
    Outcome::Write { key: vec![id], row }
}

/// `user_group_id` as `userGroupId`.
pub(super) fn camel(column: &str) -> String {
    let mut upper = false;
    column
        .chars()
        .filter_map(|c| {
            if c == '_' {
                upper = true;
                None
            } else if std::mem::take(&mut upper) {
                Some(c.to_ascii_uppercase())
            } else {
                Some(c)
            }
        })
        .collect()
}

/// A source row under the entity's field names.
pub(super) fn project_columns(source: &ValueMap) -> ValueMap {
    source
        .iter()
        .map(|(name, value)| (camel(name), value.clone()))
        .collect()
}

/// A time Java kept for what is a calendar day here (a due date): the day it was in the source's zone.
pub(super) fn calendar_day(row: &mut ValueMap, name: &str, zone: Option<&jiff::tz::TimeZone>) {
    if let (Some(Value::Timestamp(at)), Some(zone)) = (row.get(name), zone) {
        let day = zone.to_datetime(*at).date();
        row.insert(name.into(), Value::Date(day));
    }
}

/// A row's text, or `None` for a null, a missing column or another type.
pub(super) fn field<'a>(row: &'a ValueMap, name: &str) -> Option<&'a str> {
    row.get(name).and_then(Value::as_str)
}

/// [`field`], empty when there is none.
pub(super) fn text<'a>(row: &'a ValueMap, name: &str) -> &'a str {
    field(row, name).unwrap_or_default()
}

/// A part of a key as plain text, an instant in milliseconds, as Java writes one.
pub(super) fn plain(value: &Value) -> String {
    match value {
        Value::Timestamp(at) => at.as_nanosecond().div_euclid(1_000_000).to_string(),
        value => to_plain_string(value),
    }
}

/// Whether a key part names something: text that is not blank.
pub(super) fn is_id(value: &Value) -> bool {
    value.as_str().is_some_and(|id| !id.trim().is_empty())
}

/// Whether two values say the same, a number by value whatever its type and scale.
pub(super) fn same_value(a: &Value, b: &Value) -> bool {
    a == b || number(a).zip(number(b)).is_some_and(|(a, b)| a == b)
}

/// A number as a decimal: Java's integers are `numeric` columns, which read as decimals, and the target's are integers.
pub(super) fn number(value: &Value) -> Option<Decimal> {
    match value {
        Value::I32(n) => Some((*n).into()),
        Value::I64(n) => Some((*n).into()),
        value => value.as_decimal(),
    }
}

pub(super) fn stamp(value: &Value) -> Option<Timestamp> {
    if let Value::Timestamp(at) = value {
        Some(*at)
    } else {
        None
    }
}

/// A source table's pages in key order, for a set that reads a table before the first write.
pub(super) struct Pages<'t> {
    table: &'t Table,
    limit: usize,
    cursor: Option<Vec<Value>>,
}

impl<'t> Pages<'t> {
    pub(super) fn new(table: &'t Table, limit: usize) -> Self {
        Self {
            table,
            limit,
            cursor: None,
        }
    }

    /// The next page, or `None` after the last.
    pub(super) fn next(&mut self, source: &mut dyn SnapshotSource) -> Result<Option<Vec<ValueMap>>, Error> {
        let rows = source.page(self.table, self.cursor.as_deref(), self.limit)?;
        let Some(last) = rows.last() else {
            return Ok(None);
        };
        let next = self.table.key(last)?;
        if rows.len() > self.limit || self.cursor.as_ref() == Some(&next) {
            return Err(Error::new(format!(
                "The pages of {} do not advance by a bounded page",
                self.table.name
            )));
        }
        self.cursor = Some(next);
        Ok(Some(rows))
    }
}
