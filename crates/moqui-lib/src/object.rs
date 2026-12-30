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

//! Field values and coercion. Decimals are `rust_decimal`. Timestamps are `jiff`.
//!
//! `divide` uses scale `max(left, right, 10)` and half-up, so `1/3` is `0.3333333333`.
//! That is the Groovy rule. The half-even screen formatter is a later phase.
//!
//! A timestamp with no offset is read in the zone passed to the parser. [`basic_convert`] and
//! [`convert_checked`] read it in UTC, the form a database driver gives this port's timestamps
//! back in. Text a person, a script or a data file wrote is in the session time zone, as Java's
//! `ec.l10n.parseTimestamp` reads it: [`basic_convert_in`] and [`convert_checked_in`] take that
//! zone, and [`text_time_zone`] is it where the framework has registered it (`moqui-core`'s `l10n`).
//! `java.sql` date and time values are civil dates and times. Their plain form is the
//! UTC epoch millis of that civil value, which matches `getTime` when the JVM zone is UTC.

use std::cmp::Ordering;
use std::str::FromStr;

use indexmap::IndexMap;
use jiff::civil::{Date, DateTime, Time};
use jiff::tz::{Offset, TimeZone};
use jiff::Timestamp;
use rust_decimal::Decimal;
use rust_decimal::RoundingStrategy;

use crate::error::Error;

#[path = "regex_match.rs"]
mod regex_match;
pub use regex_match::CompiledRegex;

/// A map of values, as `Value::Map` and the context stack's frames hold them. Its hasher is foldhash: a bare name read
/// hashes the name once for each frame it looks in, and SipHash of it showed in profiles
/// (plans/archive/Profiling3.md W10).
pub type ValueMap = IndexMap<String, Value, ValueMapHasher>;

/// The hasher of [`ValueMap`], for `indexmap::indexmap_with_default!` and a map made with a capacity.
pub type ValueMapHasher = foldhash::fast::RandomState;

/// A value that can cross a facade without an `ExecutionContext`.
#[derive(Clone, Debug)]
pub enum Value {
    Null,
    String(String),
    Bool(bool),
    I32(i32),
    I64(i64),
    F64(f64),
    Decimal(Decimal),
    Timestamp(Timestamp),
    Date(Date),
    Time(Time),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Map(ValueMap),
    /// A shared host object a script holds by reference, such as an entity value.
    Object(HostObject),
}

/// Opaque shared handle. Equal only to the same allocation.
#[derive(Clone)]
pub struct HostObject(pub std::sync::Arc<dyn std::any::Any + Send + Sync>);

impl HostObject {
    pub fn new<T: std::any::Any + Send + Sync>(value: T) -> Self {
        Self(std::sync::Arc::new(value))
    }

    pub fn downcast<T: std::any::Any + Send + Sync>(&self) -> Option<std::sync::Arc<T>> {
        std::sync::Arc::clone(&self.0).downcast::<T>().ok()
    }
}

/// The key under which the data of a wrapped object (a resource reference, a parsed node, a job runner: data a script
/// reads with methods) holds its [`WrapMark`].
pub const WRAP_KEY: &str = "__wrap";

/// What makes a map the data of a wrapped object, under [`WRAP_KEY`]: the name of the wrapper that gives a script its
/// methods. Only host code makes one, and it has no form as text or JSON, so a map read from a request, JSON, a
/// database or a file is never a wrapped object, whatever its keys: there the key is a key like any other.
pub struct WrapMark(&'static str);

impl WrapMark {
    pub fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// The wrapper `value` marks its map for; `None` when it is no mark.
    pub fn name_of(value: &Value) -> Option<&'static str> {
        match value {
            Value::Object(object) => object.0.downcast_ref::<Self>().map(|mark| mark.0),
            _ => None,
        }
    }

    /// The wrapper of the map `entries`; `None` when it is ordinary data.
    pub fn of(entries: &ValueMap) -> Option<&'static str> {
        entries.get(WRAP_KEY).and_then(Self::name_of)
    }
}

/// The entries of `entries` that are data: all but a [`WrapMark`]. What writes a map as JSON or text reads it so.
pub fn data_entries(entries: &ValueMap) -> impl Iterator<Item = (&String, &Value)> {
    entries.iter().filter(|(_, item)| WrapMark::name_of(item).is_none())
}

impl std::fmt::Debug for HostObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostObject")
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        java_equals(self, other)
    }
}

/// Result of [`basic_convert`]. A failed conversion keeps the original value.
#[derive(Clone, Debug, PartialEq)]
pub struct Converted {
    pub value: Value,
    pub changed: bool,
}

impl Value {
    pub fn string(value: impl Into<String>) -> Self {
        Self::String(value.into())
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_decimal(&self) -> Option<Decimal> {
        match self {
            Self::Decimal(value) => Some(*value),
            _ => None,
        }
    }
}

pub fn decimal_add(left: Decimal, right: Decimal) -> Result<Decimal, Error> {
    left.checked_add(right)
        .map(|sum| with_operand_scale(sum, left.scale().max(right.scale())))
        .ok_or_else(|| Error::new("decimal add overflowed"))
}

pub fn decimal_subtract(left: Decimal, right: Decimal) -> Result<Decimal, Error> {
    left.checked_sub(right)
        .map(|difference| with_operand_scale(difference, left.scale().max(right.scale())))
        .ok_or_else(|| Error::new("decimal subtract overflowed"))
}

pub fn decimal_multiply(left: Decimal, right: Decimal) -> Result<Decimal, Error> {
    left.checked_mul(right)
        .map(|product| with_operand_scale(product, left.scale() + right.scale()))
        .ok_or_else(|| Error::new("decimal multiply overflowed"))
}

/// A sum or difference has the larger operand scale and a product the sum of the scales, as BigDecimal arithmetic in
/// scripts gives. `rust_decimal` returns the other operand as it is when one side is zero (`1 - 0.0` is `1`, not
/// `1.0`), so the scale is put back.
fn with_operand_scale(mut number: Decimal, scale: u32) -> Decimal {
    if number.scale() < scale && scale <= 28 {
        number.rescale(scale);
    }
    number
}

pub fn decimal_divide(left: Decimal, right: Decimal) -> Result<Decimal, Error> {
    if right.is_zero() {
        return Err(Error::new("decimal divide by zero"));
    }
    let scale = left.scale().max(right.scale()).max(10);
    let quotient = left
        .checked_div(right)
        .ok_or_else(|| Error::new("decimal divide overflowed"))?;
    Ok(quotient.round_dp_with_strategy(scale, RoundingStrategy::MidpointAwayFromZero))
}

/// Numerical equality. `1.0` and `1.00` are equal. Script `==` is not this method.
pub fn decimal_eq(left: Decimal, right: Decimal) -> bool {
    left == right
}

pub fn decimal_compare(left: Decimal, right: Decimal) -> Ordering {
    left.cmp(&right)
}

pub fn decimal_is_zero(value: Decimal) -> bool {
    value.is_zero()
}

/// Null, empty string, empty list, or empty map. `0` and `false` are not empty.
pub fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::List(items) => items.is_empty(),
        Value::Map(entries) => entries.is_empty(),
        _ => false,
    }
}

pub fn to_plain_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Bool(flag) => flag.to_string(),
        Value::I32(number) => number.to_string(),
        Value::I64(number) => number.to_string(),
        Value::F64(number) => number.to_string(),
        Value::Decimal(number) => number.to_string(),
        Value::Timestamp(timestamp) => timestamp.as_millisecond().to_string(),
        Value::Date(date) => date_epoch_millis(*date).to_string(),
        Value::Time(time) => time_epoch_millis(*time).to_string(),
        Value::Bytes(bytes) => crate::codec::hex_encode(bytes),
        Value::List(items) => {
            let mut out = String::new();
            for item in items {
                if item.is_null() {
                    continue;
                }
                if !out.is_empty() {
                    out.push(',');
                }
                out.push_str(&to_plain_string(item));
            }
            out
        }
        Value::Object(_) => "<object>".to_string(),
        Value::Map(entries) => {
            let mut out = String::from("{");
            for (index, (key, item)) in data_entries(entries).enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                out.push_str(key);
                out.push('=');
                out.push_str(&to_plain_string(item));
            }
            out.push('}');
            out
        }
    }
}

/// SQL `LIKE`. The pattern is case-insensitive. `%` and `_` are the wildcards.
/// A null pattern matches. A null value does not.
pub fn compare_like(value: &Value, pattern: &Value) -> bool {
    if pattern.is_null() {
        return true;
    }
    let (Some(text), Some(like)) = (value.as_str(), pattern.as_str()) else {
        return false;
    };
    like_match(text, like)
}

/// Operators from `ObjectUtilities.compare`. Ordered compares error when the values
/// cannot be ordered. `equals` and `not-equals` compare numbers by value ([`compare_equals`]), so 10.0 equals 10.00.
pub fn compare(field: &Value, operator: &str, to_field: &Value, java_type: &str) -> Result<bool, Error> {
    compare_in(field, operator, to_field, java_type, &TimeZone::UTC)
}

/// [`compare`] with timestamp text that has no offset read in `zone`, as [`basic_convert_in`].
pub fn compare_in(
    field: &Value,
    operator: &str,
    to_field: &Value,
    java_type: &str,
    zone: &TimeZone,
) -> Result<bool, Error> {
    let field = basic_convert_in(field, java_type, zone).value;
    let to_field = if is_empty(to_field) {
        to_field.clone()
    } else {
        basic_convert_in(to_field, java_type, zone).value
    };
    let result = match operator {
        "less" => compare_obj(&field, &to_field)? == Ordering::Less,
        "greater" => compare_obj(&field, &to_field)? == Ordering::Greater,
        "less-equals" => compare_obj(&field, &to_field)? != Ordering::Greater,
        "greater-equals" => compare_obj(&field, &to_field)? != Ordering::Less,
        "contains" => to_plain_string(&field).contains(&to_plain_string(&to_field)),
        "not-contains" => !to_plain_string(&field).contains(&to_plain_string(&to_field)),
        "empty" => is_empty(&field),
        "not-empty" => !is_empty(&field),
        "matches" => regex_full_match(&to_plain_string(&field), &to_plain_string(&to_field))?,
        "not-matches" => !regex_full_match(&to_plain_string(&field), &to_plain_string(&to_field))?,
        "not-equals" => !compare_equals(&field, &to_field),
        _ => compare_equals(&field, &to_field),
    };
    Ok(result)
}

/// Equality as `compare` and the list filters over it mean it: two numbers are equal when their values are, whatever
/// a decimal's scale (10.0 and 10.00) and whether one is a whole number and the other a decimal, as Java's `compareTo`
/// on a `BigDecimal` says and a business rule expects. Anything else is [`java_equals`].
pub fn compare_equals(left: &Value, right: &Value) -> bool {
    fn decimal(value: &Value) -> Option<Decimal> {
        match value {
            Value::Decimal(number) => Some(*number),
            Value::I32(number) => Some(Decimal::from(*number)),
            Value::I64(number) => Some(Decimal::from(*number)),
            _ => None,
        }
    }
    match (decimal(left), decimal(right)) {
        (Some(left), Some(right)) => left == right,
        _ => java_equals(left, right),
    }
}

/// Null on the left sorts after a value. Null on the right is an error, as `compareTo` would be.
pub fn compare_obj(left: &Value, right: &Value) -> Result<Ordering, Error> {
    if left.is_null() {
        return Ok(if right.is_null() {
            Ordering::Equal
        } else {
            Ordering::Greater
        });
    }
    if right.is_null() {
        return Err(Error::new("cannot compare a value to null"));
    }
    match (left, right) {
        (Value::String(a), Value::String(b)) => Ok(a.cmp(b)),
        (Value::Bool(a), Value::Bool(b)) => Ok(a.cmp(b)),
        (Value::I32(a), Value::I32(b)) => Ok(a.cmp(b)),
        (Value::I64(a), Value::I64(b)) => Ok(a.cmp(b)),
        (Value::F64(a), Value::F64(b)) => a.partial_cmp(b).ok_or_else(|| Error::new("cannot compare NaN")),
        (Value::Decimal(a), Value::Decimal(b)) => Ok(a.cmp(b)),
        (Value::Timestamp(a), Value::Timestamp(b)) => Ok(a.cmp(b)),
        (Value::Date(a), Value::Date(b)) => Ok(a.cmp(b)),
        (Value::Time(a), Value::Time(b)) => Ok(a.cmp(b)),
        (Value::Bytes(a), Value::Bytes(b)) => Ok(a.cmp(b)),
        _ => Err(Error::new("values are not the same comparable type")),
    }
}

pub fn add_numbers(left: &Value, right: &Value) -> Result<Value, Error> {
    if left.is_null() {
        return Ok(right.clone());
    }
    if right.is_null() {
        return Ok(left.clone());
    }
    if let (Some(a), Some(b)) = (as_decimal(left), as_decimal(right)) {
        if matches!(left, Value::Decimal(_)) || matches!(right, Value::Decimal(_)) {
            return Ok(Value::Decimal(decimal_add(a, b)?));
        }
    }
    if let (Some(a), Some(b)) = (as_f64(left), as_f64(right)) {
        if matches!(left, Value::F64(_)) || matches!(right, Value::F64(_)) {
            return Ok(Value::F64(a + b));
        }
    }
    if let (Some(a), Some(b)) = (as_i64(left), as_i64(right)) {
        if matches!(left, Value::I64(_)) || matches!(right, Value::I64(_)) {
            return a
                .checked_add(b)
                .map(Value::I64)
                .ok_or_else(|| Error::new("long add overflowed"));
        }
    }
    if let (Some(a), Some(b)) = (as_i32(left), as_i32(right)) {
        return a
            .checked_add(b)
            .map(Value::I32)
            .ok_or_else(|| Error::new("integer add overflowed"));
    }
    Err(Error::new("add_numbers needs numeric values"))
}

/// Coerce `value` to the Java type name used on an entity field.
///
/// Boolean strings are only `true` and `y`, case-insensitive. A failed conversion
/// returns the original value and `changed == false`. Timestamp text without an offset is UTC, the form a database
/// driver gives back; text a person or a script wrote goes through [`basic_convert_in`] with the session time zone.
pub fn basic_convert(value: &Value, java_type: &str) -> Converted {
    basic_convert_in(value, java_type, &TimeZone::UTC)
}

/// [`basic_convert_in`] in [`text_time_zone`], for text a person or a script wrote that reaches a layer with no session
/// at hand (a condition value bound against a timestamp column). The zone is looked up only for timestamp text.
pub fn basic_convert_text(value: &Value, java_type: &str) -> Converted {
    if matches!(value, Value::String(_)) && simple_type_name(java_type) == "Timestamp" {
        basic_convert_in(value, java_type, &text_time_zone())
    } else {
        basic_convert(value, java_type)
    }
}

/// [`basic_convert`] with timestamp text that has no offset read in `zone`, the session time zone for text a person,
/// a script or a data file wrote (Java's `ec.l10n.parseTimestamp`). Text with an offset or `Z`, and epoch millis, are
/// the moment they name in any zone.
pub fn basic_convert_in(value: &Value, java_type: &str, zone: &TimeZone) -> Converted {
    if value.is_null() || java_type.is_empty() {
        return Converted {
            value: value.clone(),
            changed: false,
        };
    }
    let target = simple_type_name(java_type);
    if matches_target(value, target) {
        return Converted {
            value: value.clone(),
            changed: false,
        };
    }
    let converted = convert_to(value, target, zone);
    match converted {
        Some(next) => Converted {
            value: next,
            changed: true,
        },
        None => Converted {
            value: value.clone(),
            changed: false,
        },
    }
}

/// The zone [`text_time_zone`] asks for, registered once by the framework.
static TEXT_TIME_ZONE: std::sync::OnceLock<fn() -> TimeZone> = std::sync::OnceLock::new();

/// Registers the zone timestamp text without an offset is read in where a layer below the framework converts text a
/// person or a script wrote (a condition value bound against a timestamp column). `moqui-core` registers the session
/// time zone; the first registration stands.
pub fn set_text_time_zone(zone: fn() -> TimeZone) {
    let _ = TEXT_TIME_ZONE.set(zone);
}

/// The registered zone for timestamp text a person or a script wrote: the session time zone once the framework is up,
/// else UTC.
#[must_use]
pub fn text_time_zone() -> TimeZone {
    TEXT_TIME_ZONE.get().map_or(TimeZone::UTC, |zone| zone())
}

pub fn parse_timestamp(input: &str, zone: &TimeZone) -> Option<Timestamp> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if is_integer_text(input) {
        if let Ok(millis) = input.parse::<i64>() {
            return Timestamp::from_millisecond(millis).ok();
        }
    }
    if let Some(parts) = parse_civil(input) {
        return parts_to_timestamp(&parts, zone);
    }
    Timestamp::from_str(input).ok()
}

pub fn parse_date(input: &str) -> Option<Date> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if let Some(date) = parse_ymd(input) {
        return Some(date);
    }
    if let Some(date) = parse_mdy(input) {
        return Some(date);
    }
    if let Some(parts) = parse_civil(input) {
        return Date::new(parts.year, parts.month, parts.day).ok();
    }
    if is_integer_text(input) {
        let millis = input.parse::<i64>().ok()?;
        let timestamp = Timestamp::from_millisecond(millis).ok()?;
        return Some(timestamp.to_zoned_datetime(TimeZone::UTC).date());
    }
    None
}

pub fn parse_time(input: &str) -> Option<Time> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    if let Some(time) = parse_hms(input, true) {
        return Some(time);
    }
    if let Some(time) = parse_clock(input, true) {
        return Some(time);
    }
    if let Some(time) = parse_ampm(input) {
        return Some(time);
    }
    if let Some(parts) = parse_civil(input) {
        return Time::new(parts.hour, parts.minute, parts.second, parts.nano).ok();
    }
    if is_integer_text(input) {
        let millis = input.parse::<i64>().ok()?;
        let timestamp = Timestamp::from_millisecond(millis).ok()?;
        return Some(timestamp.to_zoned_datetime(TimeZone::UTC).time());
    }
    None
}

/// Convert like [`basic_convert`], but say when it could not. `None` means `value` is not the
/// scalar type `java_type` names and cannot become one. A type this module does not convert
/// (`Object`, `List`, and so on) accepts the value as it is.
pub fn convert_checked(value: &Value, java_type: &str) -> Option<Value> {
    convert_checked_in(value, java_type, &TimeZone::UTC)
}

/// [`convert_checked`] with timestamp text that has no offset read in `zone`, as [`basic_convert_in`].
pub fn convert_checked_in(value: &Value, java_type: &str, zone: &TimeZone) -> Option<Value> {
    if value.is_null() || java_type.is_empty() {
        return Some(value.clone());
    }
    let target = simple_type_name(java_type);
    if matches_target(value, target) {
        return Some(value.clone());
    }
    match convert_to(value, target, zone) {
        Some(next) => Some(next),
        None if is_scalar_target(target) => None,
        None => Some(value.clone()),
    }
}

fn is_scalar_target(target: &str) -> bool {
    matches!(
        target,
        "String"
            | "Boolean"
            | "Integer"
            | "Long"
            | "Double"
            | "Float"
            | "BigDecimal"
            | "Timestamp"
            | "Date"
            | "Time"
            | "byte[]"
            | "Blob"
    )
}

fn simple_type_name(java_type: &str) -> &str {
    match java_type {
        "byte[]" | "[B" => "byte[]",
        other => other.rsplit('.').next().unwrap_or(other),
    }
}

/// Whether `value` is already the Java type `java_type` names (`java.lang.String`, `String`, and so on).
///
/// A null value and an empty type name count as already converted: there is nothing to coerce.
#[must_use]
pub fn is_java_type(value: &Value, java_type: &str) -> bool {
    if value.is_null() || java_type.is_empty() {
        return true;
    }
    matches_target(value, simple_type_name(java_type))
}

fn matches_target(value: &Value, target: &str) -> bool {
    matches!(
        (value, target),
        (Value::String(_), "String")
            | (Value::Bool(_), "Boolean")
            | (Value::I32(_), "Integer")
            | (Value::I64(_), "Long")
            | (Value::F64(_), "Double" | "Float")
            | (Value::Decimal(_), "BigDecimal")
            | (Value::Timestamp(_), "Timestamp")
            | (Value::Date(_), "Date")
            | (Value::Time(_), "Time")
            | (Value::Bytes(_), "byte[]" | "Blob")
    )
}

fn convert_to(value: &Value, target: &str, zone: &TimeZone) -> Option<Value> {
    match target {
        "String" => Some(Value::String(to_plain_string(value))),
        "Boolean" => Some(Value::Bool(to_bool(value)?)),
        "Integer" => Some(Value::I32(to_i32(value)?)),
        "Long" => Some(Value::I64(to_i64(value)?)),
        "Double" | "Float" => Some(Value::F64(to_f64(value)?)),
        "BigDecimal" => Some(Value::Decimal(to_decimal(value)?)),
        "Timestamp" => Some(Value::Timestamp(to_timestamp(value, zone)?)),
        "Date" => Some(Value::Date(to_date(value)?)),
        "Time" => Some(Value::Time(to_time(value)?)),
        "byte[]" | "Blob" => Some(Value::Bytes(to_bytes(value)?)),
        _ => None,
    }
}

fn to_bool(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        Value::String(text) => Some(text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("y")),
        Value::I32(number) => Some(*number != 0),
        Value::I64(number) => Some(*number != 0),
        Value::F64(number) => Some(*number != 0.0),
        Value::Decimal(number) => Some(!number.is_zero()),
        _ => None,
    }
}

fn to_i32(value: &Value) -> Option<i32> {
    match value {
        Value::I32(number) => Some(*number),
        Value::I64(number) => i32::try_from(*number).ok(),
        Value::String(text) => text.parse().ok(),
        Value::Decimal(number) => i32::try_from(number.trunc()).ok(),
        Value::F64(number) => f64_whole(*number).and_then(|whole| i32::try_from(whole).ok()),
        _ => None,
    }
}

fn to_i64(value: &Value) -> Option<i64> {
    match value {
        Value::I64(number) => Some(*number),
        Value::I32(number) => Some(i64::from(*number)),
        Value::String(text) => text.parse().ok(),
        Value::Decimal(number) => i64::try_from(number.trunc()).ok(),
        Value::F64(number) => f64_whole(*number),
        _ => None,
    }
}

/// A whole `f64` as an `i64`; `None` for a fraction, NaN, or a number outside the range, which `as` would clamp to
/// `i64::MAX` or `MIN` and pass off as the value.
fn f64_whole(number: f64) -> Option<i64> {
    // 2^63 is exact as an `f64`, so the range is `-2^63 <= n < 2^63`
    (number.fract() == 0.0 && (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&number))
        .then_some(number as i64)
}

fn to_f64(value: &Value) -> Option<f64> {
    match value {
        Value::F64(number) => Some(*number),
        Value::I32(number) => Some(f64::from(*number)),
        Value::I64(number) => Some(*number as f64),
        Value::String(text) => text.parse().ok(),
        Value::Decimal(number) => number.to_string().parse().ok(),
        _ => None,
    }
}

fn to_decimal(value: &Value) -> Option<Decimal> {
    match value {
        Value::Decimal(number) => Some(*number),
        Value::I32(number) => Some(Decimal::from(*number)),
        Value::I64(number) => Some(Decimal::from(*number)),
        Value::String(text) => Decimal::from_str(text).ok(),
        Value::F64(number) => Decimal::from_str(&number.to_string()).ok(),
        _ => None,
    }
}

fn to_timestamp(value: &Value, zone: &TimeZone) -> Option<Timestamp> {
    match value {
        Value::Timestamp(timestamp) => Some(*timestamp),
        Value::String(text) => parse_timestamp(text, zone),
        Value::I64(millis) => Timestamp::from_millisecond(*millis).ok(),
        Value::I32(millis) => Timestamp::from_millisecond(i64::from(*millis)).ok(),
        Value::Date(date) => date_to_timestamp(*date),
        _ => None,
    }
}

fn to_date(value: &Value) -> Option<Date> {
    match value {
        Value::Date(date) => Some(*date),
        Value::String(text) => parse_date(text),
        Value::Timestamp(timestamp) => Some(timestamp.to_zoned_datetime(TimeZone::UTC).date()),
        _ => None,
    }
}

fn to_time(value: &Value) -> Option<Time> {
    match value {
        Value::Time(time) => Some(*time),
        Value::String(text) => parse_time(text),
        Value::Timestamp(timestamp) => Some(timestamp.to_zoned_datetime(TimeZone::UTC).time()),
        _ => None,
    }
}

fn to_bytes(value: &Value) -> Option<Vec<u8>> {
    match value {
        Value::Bytes(bytes) => Some(bytes.clone()),
        Value::String(text) => Some(text.as_bytes().to_vec()),
        _ => None,
    }
}

fn as_decimal(value: &Value) -> Option<Decimal> {
    to_decimal(value)
}

fn as_f64(value: &Value) -> Option<f64> {
    to_f64(value)
}

fn as_i64(value: &Value) -> Option<i64> {
    match value {
        Value::I64(number) => Some(*number),
        Value::I32(number) => Some(i64::from(*number)),
        _ => None,
    }
}

fn as_i32(value: &Value) -> Option<i32> {
    match value {
        Value::I32(number) => Some(*number),
        _ => None,
    }
}

/// Java `Objects.equals` for these values. Decimal scale is significant.
pub fn java_equals(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Null, Value::Null) => true,
        (Value::Decimal(a), Value::Decimal(b)) => a.mantissa() == b.mantissa() && a.scale() == b.scale(),
        (Value::F64(a), Value::F64(b)) => a.to_bits() == b.to_bits(),
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::I32(a), Value::I32(b)) => a == b,
        (Value::I64(a), Value::I64(b)) => a == b,
        (Value::Timestamp(a), Value::Timestamp(b)) => a == b,
        (Value::Date(a), Value::Date(b)) => a == b,
        (Value::Time(a), Value::Time(b)) => a == b,
        (Value::Bytes(a), Value::Bytes(b)) => a == b,
        (Value::List(a), Value::List(b)) => a == b,
        (Value::Map(a), Value::Map(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, value)| b.get(key).is_some_and(|other| value == other))
        }
        (Value::Object(a), Value::Object(b)) => std::sync::Arc::ptr_eq(&a.0, &b.0),
        _ => false,
    }
}

struct CivilParts {
    year: i16,
    month: i8,
    day: i8,
    hour: i8,
    minute: i8,
    second: i8,
    nano: i32,
    offset_seconds: Option<i32>,
    zone_name: Option<String>,
}

fn parse_civil(input: &str) -> Option<CivilParts> {
    // Tried as whole-string matches, so a shorter pattern cannot steal a longer one.
    let patterns: &[fn(&str) -> Option<CivilParts>] = &[
        parse_date_time_frac_zone,
        parse_date_time_frac_offset,
        parse_date_time_offset,
        parse_date_time_frac,
        parse_date_time_seconds,
        parse_date_time_minutes,
        parse_date_t_seconds,
        parse_date_only,
    ];
    patterns.iter().find_map(|parse| parse(input))
}

fn parse_date_only(input: &str) -> Option<CivilParts> {
    let date = parse_ymd(input)?;
    Some(parts_from_date(date))
}

fn parse_date_time_minutes(input: &str) -> Option<CivilParts> {
    let (date, rest) = split_date(input, ' ')?;
    let (hour, minute, rest) = take_hm(rest)?;
    if !rest.is_empty() {
        return None;
    }
    Some(stamp(date, hour, minute, 0, 0, None, None))
}

fn parse_date_time_seconds(input: &str) -> Option<CivilParts> {
    let (date, rest) = split_date(input, ' ')?;
    let (hour, minute, second, rest) = take_hms(rest)?;
    if !rest.is_empty() {
        return None;
    }
    Some(stamp(date, hour, minute, second, 0, None, None))
}

fn parse_date_time_frac(input: &str) -> Option<CivilParts> {
    let (date, rest) = split_date(input, ' ')?;
    let (hour, minute, second, nano, rest) = take_hms_frac(rest)?;
    if !rest.is_empty() {
        return None;
    }
    Some(stamp(date, hour, minute, second, nano, None, None))
}

fn parse_date_t_seconds(input: &str) -> Option<CivilParts> {
    let (date, rest) = split_date(input, 'T')?;
    let (hour, minute, second, rest) = take_hms(rest)?;
    if !rest.is_empty() {
        return None;
    }
    Some(stamp(date, hour, minute, second, 0, None, None))
}

fn parse_date_time_offset(input: &str) -> Option<CivilParts> {
    let (date, rest) = split_date(input, 'T')?;
    let (hour, minute, second, rest) = take_hms(rest)?;
    let offset = parse_offset(rest)?;
    Some(stamp(date, hour, minute, second, 0, Some(offset), None))
}

fn parse_date_time_frac_offset(input: &str) -> Option<CivilParts> {
    let (date, rest) = split_date(input, 'T')?;
    let (hour, minute, second, nano, rest) = take_hms_frac(rest)?;
    let offset = parse_offset(rest)?;
    Some(stamp(date, hour, minute, second, nano, Some(offset), None))
}

fn parse_date_time_frac_zone(input: &str) -> Option<CivilParts> {
    let (date, rest) = split_date(input, ' ')?;
    let (hour, minute, second, nano, rest) = take_hms_frac(rest)?;
    let zone = rest
        .strip_prefix(' ')
        .filter(|name| !name.is_empty() && name.chars().all(is_zone_char))?;
    Some(stamp(date, hour, minute, second, nano, None, Some(zone.to_string())))
}

fn parts_from_date(date: Date) -> CivilParts {
    stamp(date, 0, 0, 0, 0, None, None)
}

fn stamp(
    date: Date,
    hour: i8,
    minute: i8,
    second: i8,
    nano: i32,
    offset_seconds: Option<i32>,
    zone_name: Option<String>,
) -> CivilParts {
    CivilParts {
        year: date.year(),
        month: date.month(),
        day: date.day(),
        hour,
        minute,
        second,
        nano,
        offset_seconds,
        zone_name,
    }
}

fn parts_to_timestamp(parts: &CivilParts, default_zone: &TimeZone) -> Option<Timestamp> {
    let date = Date::new(parts.year, parts.month, parts.day).ok()?;
    let time = Time::new(parts.hour, parts.minute, parts.second, parts.nano).ok()?;
    let date_time = DateTime::from_parts(date, time);
    let zone = if let Some(seconds) = parts.offset_seconds {
        TimeZone::fixed(Offset::from_seconds(seconds).ok()?)
    } else if let Some(name) = parts.zone_name.as_deref() {
        resolve_zone(name)?
    } else {
        default_zone.clone()
    };
    Some(date_time.to_zoned_datetime(zone).ok()?.timestamp())
}

fn resolve_zone(name: &str) -> Option<TimeZone> {
    if name.eq_ignore_ascii_case("GMT") || name.eq_ignore_ascii_case("UTC") || name == "Z" {
        return Some(TimeZone::UTC);
    }
    TimeZone::get(name).ok()
}

fn split_date(input: &str, sep: char) -> Option<(Date, &str)> {
    let (date_text, rest) = input.split_once(sep)?;
    Some((parse_ymd(date_text)?, rest))
}

fn parse_ymd(input: &str) -> Option<Date> {
    let mut parts = input.split('-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Date::new(year, month, day).ok()
}

fn parse_mdy(input: &str) -> Option<Date> {
    let mut parts = input.split('/');
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    let year = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Date::new(year, month, day).ok()
}

fn take_hm(input: &str) -> Option<(i8, i8, &str)> {
    let (hour, rest) = take_n_digits(input, 2)?;
    let rest = rest.strip_prefix(':')?;
    let (minute, rest) = take_n_digits(rest, 2)?;
    Some((hour as i8, minute as i8, rest))
}

fn take_hms(input: &str) -> Option<(i8, i8, i8, &str)> {
    let (hour, minute, rest) = take_hm(input)?;
    let rest = rest.strip_prefix(':')?;
    let (second, rest) = take_n_digits(rest, 2)?;
    Some((hour, minute, second as i8, rest))
}

fn take_hms_frac(input: &str) -> Option<(i8, i8, i8, i32, &str)> {
    let (hour, minute, second, rest) = take_hms(input)?;
    let rest = rest.strip_prefix('.')?;
    let (digits, rest) = rest.split_at(rest.bytes().take_while(u8::is_ascii_digit).count());
    if digits.is_empty() || digits.len() > 9 {
        return None;
    }
    let nano = frac_to_nano(digits)?;
    Some((hour, minute, second, nano, rest))
}

fn parse_hms(input: &str, allow_short: bool) -> Option<Time> {
    if let Some((hour, minute, second, nano, rest)) = take_hms_frac(input) {
        if rest.is_empty() {
            return Time::new(hour, minute, second, nano).ok();
        }
    }
    if allow_short {
        parse_clock(input, false)
    } else {
        None
    }
}

fn parse_clock(input: &str, with_seconds: bool) -> Option<Time> {
    if with_seconds {
        if let Some((hour, minute, second, rest)) = take_hms(input) {
            if rest.is_empty() {
                return Time::new(hour, minute, second, 0).ok();
            }
        }
    }
    let (hour, minute, rest) = take_hm(input)?;
    if !rest.is_empty() {
        return None;
    }
    Time::new(hour, minute, 0, 0).ok()
}

fn parse_ampm(input: &str) -> Option<Time> {
    let (clock, marker) = input.rsplit_once(' ')?;
    let pm = match marker.to_ascii_lowercase().as_str() {
        "am" => false,
        "pm" => true,
        _ => return None,
    };
    let (mut hour, minute, second) = if let Some((hour, minute, second, rest)) = take_hms(clock) {
        if !rest.is_empty() {
            return None;
        }
        (hour, minute, second)
    } else {
        let (hour, minute, rest) = take_hm(clock)?;
        if !rest.is_empty() {
            return None;
        }
        (hour, minute, 0)
    };
    if !(1..=12).contains(&hour) {
        return None;
    }
    if hour == 12 {
        hour = 0;
    }
    if pm {
        hour += 12;
    }
    Time::new(hour, minute, second, 0).ok()
}

fn parse_offset(input: &str) -> Option<i32> {
    if input == "Z" || input.eq_ignore_ascii_case("GMT") || input.eq_ignore_ascii_case("UTC") {
        return Some(0);
    }
    let (sign, rest) = if let Some(rest) = input.strip_prefix('+') {
        (1, rest)
    } else {
        (-1, input.strip_prefix('-')?)
    };
    // HHMM or HH:MM
    let (hours, rest) = take_n_digits(rest, 2)?;
    let rest = rest.strip_prefix(':').unwrap_or(rest);
    let (minutes, rest) = take_n_digits(rest, 2)?;
    if !rest.is_empty() {
        return None;
    }
    Some(sign * (hours as i32 * 3600 + minutes as i32 * 60))
}

fn take_n_digits(input: &str, n: usize) -> Option<(u32, &str)> {
    let (head, rest) = input.split_at_checked(n)?;
    if !head.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((head.parse().ok()?, rest))
}

/// Up to 9 fraction digits as nanoseconds: the digits padded with zeros on the right.
fn frac_to_nano(digits: &str) -> Option<i32> {
    if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let mut nano = 0i32;
    for byte in digits.bytes().chain(std::iter::repeat_n(b'0', 9 - digits.len())) {
        nano = nano * 10 + i32::from(byte - b'0');
    }
    Some(nano)
}

fn is_zone_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '/' || ch == '_' || ch == '-' || ch == '+'
}

fn is_integer_text(input: &str) -> bool {
    let digits = input.strip_prefix('-').unwrap_or(input);
    !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit())
}

fn date_to_timestamp(date: Date) -> Option<Timestamp> {
    let date_time = DateTime::from_parts(date, Time::midnight());
    Some(date_time.to_zoned_datetime(TimeZone::UTC).ok()?.timestamp())
}

fn date_epoch_millis(date: Date) -> i64 {
    date_to_timestamp(date)
        .map(|timestamp| timestamp.as_millisecond())
        .unwrap_or(0)
}

/// The time on 1970-01-01 UTC as epoch milliseconds: the time since midnight.
fn time_epoch_millis(time: Time) -> i64 {
    time.duration_since(Time::midnight()).as_millis() as i64
}

fn like_match(text: &str, pattern: &str) -> bool {
    let text: Vec<char> = text.chars().flat_map(|ch| ch.to_lowercase()).collect();
    let pattern: Vec<char> = pattern.chars().flat_map(|ch| ch.to_lowercase()).collect();
    // Two pointers: on a mismatch go back to the last `%` and let it take one more char. Only the last `%` needs
    // retrying, so this is linear in the text for each pattern char, with no recursion.
    let (mut ti, mut pi) = (0, 0);
    let mut last_wildcard: Option<(usize, usize)> = None;
    while ti < text.len() {
        match pattern.get(pi) {
            Some('%') => {
                pi += 1;
                last_wildcard = Some((pi, ti));
            }
            Some(&ch) if ch == '_' || ch == text[ti] => {
                ti += 1;
                pi += 1;
            }
            _ => match last_wildcard {
                Some((after, taken)) => {
                    pi = after;
                    ti = taken + 1;
                    last_wildcard = Some((after, ti));
                }
                None => return false,
            },
        }
    }
    pattern[pi..].iter().all(|ch| *ch == '%')
}

/// True when `pattern` matches the whole `text`.
pub fn regex_full_match(text: &str, pattern: &str) -> Result<bool, Error> {
    regex_match::is_full_match(text, pattern)
}

#[cfg(test)]
#[path = "object_tests.rs"]
mod tests;
