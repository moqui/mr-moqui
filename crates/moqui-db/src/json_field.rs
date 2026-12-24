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

//! `type="json"` fields (docs/data/Custom-Fields.md): one flat map of named values in a column, a JSON document on the
//! databases that have the type. Here are the rules of its keys and values, and the name of one key in a find
//! ([`JsonKey`], `customFields.severity` or `customFields.weight:number-decimal`). Its SQL is in `sql/json.rs`.
//!
//! A value is stored in one form for each kind, so equal values are equal JSON and dates and date-times sort as text:
//! text as a string, a whole number as a number, a decimal as a string (MySQL and SQLite would make it a double), a date
//! as `YYYY-MM-DD`, a date-time in UTC as `YYYY-MM-DDTHH:MM:SS.sssZ`, yes and no as `Y` and `N`, and several values as a
//! list of strings. A key without a value is not stored: absent and null are the same.
//!
//! A write names a key as a find does: with a type (`weight:number-decimal`) the value is converted to that type's form
//! or refused ([`JsonKey::stored`]), without one it is stored as the kind it is given as ([`document`]). A number is
//! never rounded: one that a decimal does not hold with all its digits ([`exact_decimal`]) is refused.

use moqui_lib::error::Error;
use moqui_lib::json::{from_json, to_json};
use moqui_lib::object::{basic_convert, basic_convert_text, to_plain_string, Value, ValueMap};
use rust_decimal::Decimal;

/// The dictionary type of a json field.
pub const JSON_TYPE: &str = "json";
/// The dictionary's Java type of a json field: its value is a map.
pub const JSON_JAVA_TYPE: &str = "Map";
/// The field `custom-fields="true"` adds to an entity.
pub const CUSTOM_FIELDS: &str = "customFields";
/// The most characters of a key.
pub const KEY_MAX: usize = 60;
/// The largest whole number stored as a JSON number: past 2^53 a reader with doubles loses digits.
const WHOLE_MAX: i64 = 1 << 53;

/// Whether `key` can name a value of a json field: a lower-case letter, then letters and digits, [`KEY_MAX`]
/// characters at most. A key is written into SQL text, so nothing else ever is a key.
#[must_use]
pub fn is_key(key: &str) -> bool {
    key.len() <= KEY_MAX
        && key.bytes().next().is_some_and(|first| first.is_ascii_lowercase())
        && key.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn check_key(key: &str) -> Result<(), Error> {
    if is_key(key) {
        return Ok(());
    }
    let shown: String = key.chars().take(KEY_MAX + 10).collect();
    Err(Error::new(format!(
        "{shown:?} is not a key of a json field: a key is a lower-case letter, then letters and digits, at most {KEY_MAX}"
    )))
}

/// How the values of a key compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyKind {
    /// As text. An equality also finds a list that has the value.
    Text,
    /// As a number. A value that is not one compares as null.
    Number,
    /// As the text of a date.
    Date,
    /// As the text of a date-time.
    DateTime,
}

/// The declared types a key compares as and is written as: dictionary type, how it compares, and the Java type a find
/// reads it as.
const KEY_TYPES: &[(&str, KeyKind, &str)] = &[
    ("text-medium", KeyKind::Text, "String"),
    ("id", KeyKind::Text, "String"),
    ("id-long", KeyKind::Text, "String"),
    ("text-indicator", KeyKind::Text, "String"),
    ("text-short", KeyKind::Text, "String"),
    ("text-intermediate", KeyKind::Text, "String"),
    ("text-long", KeyKind::Text, "String"),
    ("text-very-long", KeyKind::Text, "String"),
    ("number-integer", KeyKind::Number, "Long"),
    ("number-decimal", KeyKind::Number, "BigDecimal"),
    ("number-rate", KeyKind::Number, "BigDecimal"),
    ("number-float", KeyKind::Number, "Double"),
    ("currency-amount", KeyKind::Number, "BigDecimal"),
    ("currency-precise", KeyKind::Number, "BigDecimal"),
    ("date", KeyKind::Date, "Date"),
    ("date-time", KeyKind::DateTime, "Timestamp"),
];

/// The type for yes and no, the one text type whose values are checked.
const INDICATOR: &str = "text-indicator";

/// One key of a json field as a find or a write names it: `field.key`, or `field.key:type` with the dictionary type its
/// values compare as and are written as (text when none is given). Only a checked key makes one ([`is_key`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct JsonKey {
    field: String,
    key: String,
    /// The place of its type in [`KEY_TYPES`]; `None` when the name has none.
    declared: Option<usize>,
}

impl JsonKey {
    /// The key `key` of the json field `field`, compared as the dictionary type `type_name`, or as text.
    ///
    /// # Errors
    ///
    /// Returns an error for a key that does not match [`is_key`], or a type no key compares as.
    pub fn new(field: &str, key: &str, type_name: Option<&str>) -> Result<Self, Error> {
        check_key(key)?;
        let declared = type_name
            .map(|type_name| {
                KEY_TYPES
                    .iter()
                    .position(|(name, _, _)| *name == type_name)
                    .ok_or_else(|| {
                        let shown: String = type_name.chars().take(40).collect();
                        Error::new(format!("{shown:?} is not a type of the key {key} of a json field"))
                    })
            })
            .transpose()?;
        Ok(Self {
            field: field.to_string(),
            key: key.to_string(),
            declared,
        })
    }

    /// The field a name such as `customFields.severity:text-short` starts with, and the rest; `None` for a name with
    /// no dot. Says nothing of whether the field is a json one.
    #[must_use]
    pub fn split(name: &str) -> Option<(&str, &str)> {
        name.split_once('.').filter(|(field, _)| !field.is_empty())
    }

    /// The key a name's `rest` ([`Self::split`]) says of the json field `field`: `key` or `key:type`.
    ///
    /// # Errors
    ///
    /// As [`Self::new`].
    pub fn of(field: &str, rest: &str) -> Result<Self, Error> {
        match rest.split_once(':') {
            Some((key, type_name)) => Self::new(field, key, Some(type_name)),
            None => Self::new(field, rest, None),
        }
    }

    #[must_use]
    pub fn field(&self) -> &str {
        &self.field
    }

    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }

    /// `field.key`: the name of the value in a row that selected the key, and of its audit log rows.
    #[must_use]
    pub fn name(&self) -> String {
        key_name(&self.field, &self.key)
    }

    fn declared(&self) -> (&'static str, KeyKind, &'static str) {
        KEY_TYPES[self.declared.unwrap_or(0)]
    }

    #[must_use]
    pub fn kind(&self) -> KeyKind {
        self.declared().1
    }

    /// Whether a value of its type is short by nature: a number, a date, an id, yes or no. An order by any other text
    /// goes on past what the ordered expression has of it.
    #[must_use]
    pub fn is_short(&self) -> bool {
        self.kind() != KeyKind::Text || ["id", "id-long", INDICATOR].contains(&self.type_name())
    }

    /// The dictionary type the key compares as.
    #[must_use]
    pub fn type_name(&self) -> &'static str {
        self.declared().0
    }

    /// The Java type a find reads the key as.
    #[must_use]
    pub fn java_type(&self) -> &'static str {
        self.declared().2
    }

    fn wrong(&self) -> Error {
        Error::new(format!(
            "the value given for {} is not a {}",
            self.name(),
            self.type_name()
        ))
    }

    /// `value`, not a list, as the text of the key's kind: a number of any spelling in its one form, a date or a
    /// date-time of a script's epoch milliseconds, a date or its text likewise. `None` when it is not of the kind.
    fn text(&self, value: &Value) -> Option<String> {
        let entry = match self.kind() {
            KeyKind::Text => value.clone(),
            KeyKind::Number => return exact_number(value).map(decimal_text),
            KeyKind::Date => match basic_convert_text(&moment(value), "Date").value {
                date @ Value::Date(_) => date,
                _ => return None,
            },
            KeyKind::DateTime => match basic_convert_text(&moment(value), "Timestamp").value {
                stamp @ Value::Timestamp(_) => stamp,
                _ => return None,
            },
        };
        match scalar(&entry)? {
            Value::String(text) => Some(text),
            Value::I64(number) => Some(number.to_string()),
            _ => None,
        }
    }

    /// `value` as the key's values compare: the text of its stored form.
    ///
    /// # Errors
    ///
    /// Returns an error for a value that is not of the key's type.
    pub fn text_of(&self, value: &Value) -> Result<String, Error> {
        self.text(value).ok_or_else(|| self.wrong())
    }

    /// `value` as a write stores it: in the one form of the type the key's name has, or as the kind it is given as when
    /// the name has none. Null for a value that is empty.
    ///
    /// # Errors
    ///
    /// Returns an error naming the key for a value that is not of the type, or that no key holds.
    pub fn stored(&self, value: &Value) -> Result<Value, Error> {
        if moqui_lib::object::is_empty(value) && !matches!(value, Value::Map(_)) {
            return Ok(Value::Null);
        }
        // a list is the value of several texts
        let listed = matches!(value, Value::List(_)) && self.kind() == KeyKind::Text && self.type_name() != INDICATOR;
        if self.declared.is_none() || listed {
            let stored = match value {
                Value::List(items) => list(items),
                other => scalar(other),
            };
            return stored.ok_or_else(|| {
                Error::new(format!(
                    "the value given for {} is not one a json field holds: text, a whole number up to 2^53, a decimal \
                     with all its digits, a date, a date-time, a yes or no, or a list of texts",
                    self.name()
                ))
            });
        }
        let text = self.text_of(value)?;
        if self.type_name() == "number-integer" {
            let whole = text.parse().ok().and_then(whole);
            return whole.ok_or_else(|| self.wrong());
        }
        if self.type_name() == INDICATOR && !matches!(text.as_str(), "Y" | "N") {
            return Err(self.wrong());
        }
        Ok(Value::String(text))
    }

    /// The key's value in `document` as a condition compares it, for a row in memory: its text (of a list, its JSON
    /// text), or its number under a number type. Null when it is absent, the document is not a map, or the value is not
    /// written as a number (digits, with a sign and a fraction) under a number type.
    #[must_use]
    pub fn read(&self, document: Option<&Value>) -> Value {
        let Some(Value::Map(entries)) = document else {
            return Value::Null;
        };
        let text = match entries.get(&self.key) {
            None | Some(Value::Null) => return Value::Null,
            Some(list @ Value::List(_)) => Value::String(to_json(list).to_string()),
            Some(value) => Value::String(to_plain_string(value)),
        };
        if self.kind() != KeyKind::Number {
            return text;
        }
        match text {
            Value::String(text) if is_number(&text) => match basic_convert(&Value::String(text), "BigDecimal").value {
                Value::Decimal(number) => Value::Decimal(number.normalize()),
                _ => Value::Null,
            },
            _ => Value::Null,
        }
    }

    /// Whether the key's value in `document` equals `value` as a find's equality does: the same, or as text a list that
    /// has it.
    #[must_use]
    pub fn has(&self, document: Option<&Value>, value: &Value) -> bool {
        let Ok(text) = self.text_of(value) else {
            return false;
        };
        if self.kind() == KeyKind::Text {
            if let Some(Value::Map(entries)) = document {
                if let Some(Value::List(items)) = entries.get(&self.key) {
                    return items.iter().any(|item| to_plain_string(item) == text);
                }
            }
        }
        match self.read(document) {
            Value::Null => false,
            read => to_plain_string(&read) == text,
        }
    }

    /// The value a find that selected the key read, as the key's Java type.
    #[must_use]
    pub fn selected(&self, value: &Value) -> Value {
        basic_convert(value, self.java_type()).value
    }
}

/// `field.key`.
#[must_use]
pub fn key_name(field: &str, key: &str) -> String {
    format!("{field}.{key}")
}

/// The error for a condition on the json field `field` as a whole, by whatever name the caller shows.
#[must_use]
pub fn compared_whole(field: &str) -> Error {
    Error::new(format!(
        "{field} is a json field: a condition or an order names one key of it, as customFields.severity"
    ))
}

/// A whole number as stored; `None` past 2^53.
fn whole(number: i64) -> Option<Value> {
    (-WHOLE_MAX..=WHOLE_MAX).contains(&number).then_some(Value::I64(number))
}

/// A decimal in its one form: no exponent, no zeros at its end, no `-0`.
fn decimal_text(number: Decimal) -> String {
    if number.is_zero() {
        return "0".to_string();
    }
    number.normalize().to_string()
}

/// Whether `text` is a number as the databases read one of a key: digits, with a minus and a fraction.
fn is_number(text: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    match unsigned.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(unsigned),
    }
}

/// The number `text` spells (`2.50`, `+2.5`, `.5`, `25e-1`) with all its digits; `None` for a text that is no number,
/// and for one with more digits than a decimal holds (28 of a fraction, about 28 in all).
#[must_use]
pub fn exact_decimal(text: &str) -> Option<Decimal> {
    let text = text.trim();
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(at) => (&text[..at], text[at + 1..].parse::<i32>().ok()?),
        None => (text, 0),
    };
    let negative = mantissa.starts_with('-');
    let unsigned = mantissa.strip_prefix(['-', '+']).unwrap_or(mantissa);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let all = format!("{whole}{fraction}");
    if all.is_empty() || !all.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let digits = all.trim_end_matches('0');
    let zeros = i64::try_from(all.len() - digits.len()).ok()?;
    let mut scale = i64::try_from(fraction.len()).ok()? - zeros - i64::from(exponent);
    let mut digits = digits.trim_start_matches('0').to_string();
    if digits.is_empty() {
        return Some(Decimal::ZERO);
    }
    if scale < 0 {
        // a whole number: its zeros again, more of which than a decimal's digits are too many
        let zeros = usize::try_from(-scale).ok().filter(|zeros| *zeros <= 30)?;
        digits.push_str(&"0".repeat(zeros));
        scale = 0;
    }
    let number = digits.parse::<i128>().ok()?;
    Decimal::try_from_i128_with_scale(if negative { -number } else { number }, u32::try_from(scale).ok()?).ok()
}

/// A number or a text of one with all its digits.
fn exact_number(value: &Value) -> Option<Decimal> {
    match value {
        Value::I32(number) => Some(Decimal::from(*number)),
        Value::I64(number) => Some(Decimal::from(*number)),
        Value::Decimal(number) => Some(*number),
        // the shortest digits that are this double, never an exponent
        Value::F64(number) => exact_decimal(&number.to_string()),
        Value::String(text) => exact_decimal(text),
        _ => None,
    }
}

/// A date's or a date-time's value: a number of epoch milliseconds as the text of them, which the conversions read.
fn moment(value: &Value) -> Value {
    match value {
        Value::I32(_) | Value::I64(_) | Value::F64(_) => Value::String(to_plain_string(value)),
        _ => value.clone(),
    }
}

/// One value as stored; `None` for one a json field does not hold. Null for null.
fn scalar(value: &Value) -> Option<Value> {
    match value {
        Value::Null => Some(Value::Null),
        Value::String(text) => Some(Value::String(text.clone())),
        Value::Bool(flag) => Some(Value::string(if *flag { "Y" } else { "N" })),
        Value::I32(number) => whole(i64::from(*number)),
        Value::I64(number) => whole(*number),
        Value::F64(number) if number.fract() == 0.0 => {
            (number.abs() <= WHOLE_MAX as f64).then_some(Value::I64(*number as i64))
        }
        // a whole number past 2^53 is no decimal, however it came: a reader of JSON numbers gives one as a decimal
        Value::Decimal(number) if number.fract().is_zero() && number.abs() > Decimal::from(WHOLE_MAX) => None,
        Value::Decimal(_) | Value::F64(_) => exact_number(value).map(|number| Value::String(decimal_text(number))),
        Value::Date(date) => Some(Value::String(date.to_string())),
        Value::Timestamp(stamp) => Some(Value::String(stamp.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())),
        Value::Time(_) | Value::Bytes(_) | Value::List(_) | Value::Map(_) | Value::Object(_) => None,
    }
}

/// A number of a JSON text as a value, with all its digits; `None` when no decimal holds them.
#[must_use]
pub fn json_number(text: &str) -> Option<Value> {
    match text.parse::<i64>() {
        Ok(number) => Some(Value::I64(number)),
        Err(_) => exact_decimal(text).map(Value::Decimal),
    }
}

/// [`from_json`] with the numbers of [`json_number`], in the document of the json field `field`.
fn json_value(field: &str, json: &serde_json::Value) -> Result<Value, Error> {
    Ok(match json {
        serde_json::Value::Number(number) => json_number(&number.to_string()).ok_or_else(|| {
            Error::new(format!(
                "a number given for the json field {field} has more digits than a decimal holds"
            ))
        })?,
        serde_json::Value::Array(items) => Value::List(
            items
                .iter()
                .map(|item| json_value(field, item))
                .collect::<Result<_, _>>()?,
        ),
        serde_json::Value::Object(entries) => Value::Map(
            entries
                .iter()
                .map(|(name, value)| Ok((name.clone(), json_value(field, value)?)))
                .collect::<Result<_, Error>>()?,
        ),
        other => from_json(other),
    })
}

/// `value` as a json field's document, each value in its stored form under its key: a map, or the text of a JSON object
/// (a data file, a request). A name in it is a key, or a key with its type as a find has it (`weight:number-decimal`),
/// whose value is then converted to that type's form ([`JsonKey::stored`]). A null value stays in it, for an update to
/// remove its key ([`merge`]); an empty text and a list of no values are null.
///
/// # Errors
///
/// Returns an error for anything but a map, a key that is not one ([`is_key`]), a key given twice (with a type and
/// without), a value that is not of its key's type, or one no key holds (a map, a list of lists, bytes, a whole number
/// past 2^53, a decimal with more digits than are kept).
pub fn document(field: &str, value: &Value) -> Result<Value, Error> {
    let parsed;
    let entries = match value {
        Value::Null => return Ok(Value::Null),
        Value::Map(entries) => entries,
        Value::String(text) if text.trim().is_empty() => return Ok(Value::Null),
        Value::String(text) => {
            let json: serde_json::Value = serde_json::from_str(text)
                .map_err(|err| Error::new(format!("the text given for the json field {field} is not JSON: {err}")))?;
            parsed = json_value(field, &json)?;
            match &parsed {
                Value::Null => return Ok(Value::Null),
                Value::Map(entries) => entries,
                _ => {
                    return Err(Error::new(format!(
                        "the JSON given for the json field {field} is not an object"
                    )))
                }
            }
        }
        _ => {
            return Err(Error::new(format!(
                "the value given for the json field {field} is not a map"
            )))
        }
    };
    let mut out = ValueMap::with_capacity_and_hasher(entries.len(), Default::default());
    for (name, value) in entries {
        let key = JsonKey::of(field, name).map_err(|err| Error::new(format!("in the json field {field}: {err}")))?;
        let stored = key.stored(value)?;
        if out.insert(key.key.clone(), stored).is_some() {
            return Err(Error::new(format!("{} is given twice", key.name())));
        }
    }
    Ok(Value::Map(out))
}

/// A list as stored: its values as texts, without the empty ones.
fn list(items: &[Value]) -> Option<Value> {
    let mut texts = Vec::with_capacity(items.len());
    for item in items {
        match scalar(item)? {
            Value::Null => {}
            Value::String(text) if text.is_empty() => {}
            Value::I64(number) => texts.push(Value::String(number.to_string())),
            text => texts.push(text),
        }
    }
    Some(if texts.is_empty() {
        Value::Null
    } else {
        Value::List(texts)
    })
}

/// `patch` put on `stored`, as the database merges it: each key of the patch takes its value, or goes when that is null;
/// every other key stays. Null when no key is left, as a column with no values is.
#[must_use]
pub fn merge(stored: Option<&Value>, patch: &Value) -> Value {
    let mut out = match stored {
        Some(Value::Map(entries)) => entries.clone(),
        _ => ValueMap::default(),
    };
    if let Value::Map(entries) = patch {
        for (key, value) in entries {
            out.insert(key.clone(), value.clone());
        }
    }
    out.retain(|_, value| !value.is_null());
    if out.is_empty() {
        Value::Null
    } else {
        Value::Map(out)
    }
}

/// `patch` after `first` as one patch: a key of both has the later value, and a null stays, to remove its key.
#[must_use]
pub fn merge_patches(first: Option<&Value>, patch: &Value) -> Value {
    match (first, patch) {
        (Some(Value::Map(first)), Value::Map(patch)) => {
            let mut out = first.clone();
            for (key, value) in patch {
                out.insert(key.clone(), value.clone());
            }
            Value::Map(out)
        }
        (Some(first @ Value::Map(_)), _) => first.clone(),
        _ => patch.clone(),
    }
}

/// The keys of `patch` whose value differs from the one in `stored`, as (key, new value, old value); an absent value is
/// null.
#[must_use]
pub fn changes(stored: Option<&Value>, patch: &Value) -> Vec<(String, Value, Value)> {
    let Value::Map(patch) = patch else {
        return Vec::new();
    };
    let old = |key: &str| match stored {
        Some(Value::Map(entries)) => entries.get(key).cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };
    patch
        .iter()
        .filter_map(|(key, value)| {
            let old = old(key);
            (old != *value).then(|| (key.clone(), value.clone(), old))
        })
        .collect()
}

/// A document as the text a statement binds and a data file holds: JSON. Null stays null.
#[must_use]
pub fn bind(document: &Value) -> Value {
    match document {
        Value::Map(_) => Value::String(to_json(document).to_string()),
        other => other.clone(),
    }
}

/// The document a database gave: a map, null for a column with no values. Text that is no JSON object, which only a
/// write past the framework leaves, is logged and read as null.
#[must_use]
pub fn from_database(field: &str, raw: Value) -> Value {
    let Value::String(text) = &raw else {
        return raw;
    };
    match serde_json::from_str::<serde_json::Value>(text).map(|json| from_json(&json)) {
        Ok(Value::Map(entries)) if entries.is_empty() => Value::Null,
        Ok(value @ (Value::Map(_) | Value::Null)) => value,
        Ok(_) | Err(_) => {
            tracing::error!("The json field {field} of a row holds text that is not a JSON object, reading it as null");
            Value::Null
        }
    }
}

#[cfg(test)]
#[path = "json_field_tests.rs"]
mod tests;
