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

//! The values of a grid's changes as they are stored ([`typed`]): what a save writes is what its check showed, and a
//! text that does not read as its field's type is refused, where a looser reading would store another value (`1,5` as 15,
//! `3.7` as 3, `03/04/2026` as a day of the year 3).

use std::collections::{BTreeMap, BTreeSet};

use moqui_core::entity::EntityFacade;
use moqui_core::l10n;
use moqui_db::model::{EntityDefinition, FieldDefinition};
use moqui_lib::error::Error;
use moqui_lib::format::Decimal;
use moqui_lib::object::{basic_convert_in, is_empty, to_plain_string, Value};

use super::{check_change, max_length, Change, Changes, RefusedRow};

/// The decimals a type keeps; the rest of a number would be rounded off.
fn decimals(field_type: &str) -> Option<u32> {
    match field_type {
        "number-decimal" => Some(6),
        "number-rate" => Some(12),
        "currency-amount" => Some(4),
        "currency-precise" => Some(5),
        _ => None,
    }
}

/// Whether `text` starts with a year of four digits and is a date, with a time after it or not.
fn starts_with_a_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    let digits = |from: usize, to: usize| bytes.len() >= to && bytes[from..to].iter().all(u8::is_ascii_digit);
    digits(0, 4) && bytes.get(4) == Some(&b'-') && digits(5, 7) && bytes.get(7) == Some(&b'-') && digits(8, 10)
}

/// `value` as `field` stores it.
///
/// # Errors
///
/// Why it is none of the field's.
fn typed(field: &FieldDefinition, value: &Value) -> Result<Value, String> {
    if is_empty(value) {
        return Ok(Value::Null);
    }
    let shown = || {
        let text: String = to_plain_string(value).chars().take(60).collect();
        serde_json::Value::String(text).to_string()
    };
    let zone = l10n::time_zone();
    let java_type = field.java_type.rsplit('.').next().unwrap_or_default();
    let converted = |value: &Value| {
        let converted = basic_convert_in(value, java_type, &zone).value;
        (!matches!(converted, Value::String(_))).then_some(converted)
    };
    match java_type {
        "Integer" | "Long" | "Short" | "BigInteger" | "BigDecimal" | "Double" | "Float" => {
            let number = match value {
                Value::String(text) => moqui_lib::format::parse_decimal_strict(text, &l10n::locale())
                    .or_else(|| Decimal::from_scientific(text.trim()).ok()),
                Value::I32(number) => Some(Decimal::from(*number)),
                Value::I64(number) => Some(Decimal::from(*number)),
                Value::F64(number) => Decimal::try_from(*number).ok(),
                Value::Decimal(number) => Some(*number),
                _ => None,
            };
            let number = number.ok_or_else(|| format!("{} is not a number: write it as 1234.5", shown()))?;
            if matches!(java_type, "Integer" | "Long" | "Short" | "BigInteger") {
                if !number.fract().is_zero() {
                    return Err(format!("{} is not a whole number", shown()));
                }
                return number
                    .to_string()
                    .split('.')
                    .next()
                    .and_then(|whole| whole.parse().ok())
                    .map(Value::I64)
                    .ok_or_else(|| format!("{} is too large", shown()));
            }
            if decimals(&field.field_type).is_some_and(|most| number.normalize().scale() > most) {
                let most = decimals(&field.field_type).unwrap_or_default();
                return Err(format!("{} has more than the {most} decimals that are kept", shown()));
            }
            converted(&Value::Decimal(number.normalize())).ok_or_else(|| format!("{} is not a number", shown()))
        }
        "Date" | "Timestamp" => {
            let reads = match value {
                Value::String(text) => {
                    let text = text.trim();
                    let long =
                        text.len() >= 11 && text.trim_start_matches('-').bytes().all(|byte| byte.is_ascii_digit());
                    starts_with_a_date(text) || long
                }
                Value::Bool(_) => false,
                _ => true,
            };
            let what = if java_type == "Date" {
                "date: write it as 2026-12-31"
            } else {
                "time: write it as 2026-12-31 14:30"
            };
            reads
                .then(|| converted(value))
                .flatten()
                .ok_or_else(|| format!("{} is not a {what}", shown()))
        }
        "Time" => {
            let reads = match value {
                Value::String(text) => l10n::parse_time_format(text, None).filter(|_| text.contains(':')),
                value => converted(value),
            };
            reads.ok_or_else(|| format!("{} is not a time of day: write it as 14:30", shown()))
        }
        "Boolean" => match value {
            Value::Bool(_) => Ok(value.clone()),
            value => match to_plain_string(value).as_str() {
                "true" | "Y" => Ok(Value::Bool(true)),
                "false" | "N" => Ok(Value::Bool(false)),
                _ => Err(format!("{} is neither true nor false", shown())),
            },
        },
        "String" => {
            let text = match value {
                Value::Bool(flag) if field.field_type == "text-indicator" => if *flag { "Y" } else { "N" }.to_string(),
                Value::Map(_) | Value::List(_) | Value::Bytes(_) => return Err("The value is not a text".to_string()),
                value => to_plain_string(value),
            };
            match max_length(&field.field_type) {
                Some(1) if !matches!(text.as_str(), "Y" | "N") && text.chars().count() != 1 => {
                    Err(format!("{} is neither Y nor N", shown()))
                }
                Some(most) if i64::try_from(text.chars().count()).unwrap_or(i64::MAX) > most => {
                    Err(format!("The text is longer than {most} characters"))
                }
                _ => Ok(Value::String(text)),
            }
        }
        _ => Ok(value.clone()),
    }
}

/// `changes` as a save writes them, and the rows it refuses before it writes any: a value that is not its field's, a key
/// that is there already or given twice, two changes of one row, and what [`check_change`] finds. `locks` the rows read.
///
/// # Errors
///
/// A find's error.
pub(super) fn ready(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    pk_names: &[String],
    changes: &Changes,
    locks: bool,
) -> Result<(Changes, Vec<RefusedRow>), Error> {
    let mut refused = Vec::new();
    let mut seen: BTreeSet<Vec<String>> = BTreeSet::new();
    let mut read = |kind: &'static str, list: &[Change]| -> Result<Vec<Change>, Error> {
        let mut out = Vec::with_capacity(list.len());
        for (index, change) in list.iter().enumerate() {
            let mut errors: BTreeMap<String, String> = BTreeMap::new();
            let mut values = |given: &BTreeMap<String, Value>| -> BTreeMap<String, Value> {
                given
                    .iter()
                    .map(|(name, value)| {
                        // a field that is not there is refused by its name
                        let value = match entity.field(name).map(|field| typed(field, value)) {
                            Some(Ok(value)) => value,
                            Some(Err(why)) => {
                                errors.insert(name.clone(), why);
                                value.clone()
                            }
                            None => value.clone(),
                        };
                        (name.clone(), value)
                    })
                    .collect()
            };
            let change = Change {
                pk: values(&change.pk),
                stamp: change.stamp.clone(),
                fields: values(&change.fields),
            };
            for field in entity.fields.iter().filter(|field| field.not_null && !field.is_pk) {
                let empty = change.fields.get(&field.name).is_some_and(is_empty);
                let missing =
                    kind == "create" && field.default_value.is_none() && !change.fields.contains_key(&field.name);
                if empty && kind != "delete" || missing {
                    errors.insert(field.name.clone(), format!("{} is required", field.name));
                }
            }
            let mut row = check_change(facade, entity, pk_names, kind, index, &change, locks)?;
            if !errors.is_empty() {
                let row = row.get_or_insert_with(|| RefusedRow {
                    kind,
                    index,
                    pk: change.pk.clone(),
                    message: "Some fields cannot be saved".to_string(),
                    ..RefusedRow::default()
                });
                // what a field is refused for comes before what its value is
                errors.append(&mut row.field_errors);
                row.field_errors = errors;
            }
            let source = if kind == "create" { &change.fields } else { &change.pk };
            let key: Vec<String> = pk_names
                .iter()
                .filter_map(|pk| source.get(pk).filter(|value| !is_empty(value)).map(to_plain_string))
                .collect();
            if row.is_none() && key.len() == pk_names.len() {
                let again = !seen.insert(key);
                let mut there = false;
                if kind == "create" && !again {
                    let mut find = facade.find(&entity.full_name)?;
                    for pk in pk_names {
                        find = find.eq(pk, source.get(pk).cloned().unwrap_or(Value::Null));
                    }
                    there = find.one()?.is_some();
                }
                if again || there {
                    let message = match (kind, again) {
                        ("create", true) => "Another change is of a row with this key",
                        ("create", false) => "A row with this key is there already",
                        _ => "Another change is of the same row: give one",
                    };
                    row = Some(RefusedRow {
                        kind,
                        index,
                        pk: pk_names
                            .iter()
                            .filter_map(|pk| source.get(pk).map(|value| (pk.clone(), value.clone())))
                            .collect(),
                        message: message.to_string(),
                        ..RefusedRow::default()
                    });
                }
            }
            refused.extend(row);
            out.push(change);
        }
        Ok(out)
    };
    let updates = read("update", &changes.updates)?;
    let deletes = read("delete", &changes.deletes)?;
    let creates = read("create", &changes.creates)?;
    let ready = Changes {
        updates,
        creates,
        deletes,
    };
    Ok((ready, refused))
}
