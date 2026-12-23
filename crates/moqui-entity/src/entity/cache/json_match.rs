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

//! A condition, an order and a select of a key of a `type="json"` field (docs/data/Custom-Fields.md) on a row in memory,
//! as `moqui_db::sql` has the database do them.

use std::cmp::Ordering;
use std::sync::Arc;

use moqui_db::json_field::{JsonKey, KeyKind};
use moqui_db::sql::Condition;
use moqui_lib::object::{to_plain_string, Value};

use super::{cmp_present, compare_like, FieldMap};

/// The key `name` names of a json field the row has, and the field's document; `None` for any other name, and for a row
/// without the field.
fn key_of<'a>(fields: &'a FieldMap, name: &str) -> Option<(JsonKey, &'a Value)> {
    let (field, rest) = JsonKey::split(name)?;
    let document = fields
        .get(field)
        .filter(|value| matches!(value, Value::Map(_) | Value::Null))?;
    Some((JsonKey::of(field, rest).ok()?, document))
}

/// The value of the key `name`, as its text or its number.
pub(super) fn read(fields: &FieldMap, name: &str) -> Option<Value> {
    key_of(fields, name).map(|(key, document)| key.read(Some(document)))
}

/// The keys among `names`, the fields a find selects, each under its name without the type.
pub(super) fn selected(fields: &FieldMap, names: &[String]) -> FieldMap {
    names
        .iter()
        .filter(|name| !fields.contains_key(name.as_str()))
        .filter_map(|name| {
            let (key, document) = key_of(fields, name)?;
            Some((Arc::from(key.name()), key.selected(&key.read(Some(document)))))
        })
        .collect()
}

/// Whether the row meets `condition`, one comparison of a json key with a value; `None` for any other condition. A
/// value that is not of the key's type matches nothing: the database's find fails on it before.
pub(super) fn matches(condition: &Condition, fields: &FieldMap, ignore_case: bool) -> Option<bool> {
    let field = condition.compared_field()?;
    if field.entity_alias.is_some() || fields.contains_key(field.name.as_str()) {
        return None;
    }
    let (key, document) = key_of(fields, &field.name)?;
    let got = key.read(Some(document));
    let ignore_case = ignore_case && key.kind() == KeyKind::Text;
    let fold = |text: String| if ignore_case { text.to_uppercase() } else { text };
    // several values, each of which an equality compares
    let listed = match document {
        Value::Map(entries) => entries.get(key.key()),
        _ => None,
    };
    let has = |value: &Value| {
        if value.is_null() {
            return false;
        }
        if !ignore_case {
            return key.has(Some(document), value);
        }
        let same = |stored: &Value| fold(to_plain_string(stored)) == fold(to_plain_string(value));
        match listed {
            Some(Value::List(items)) => items.iter().any(same),
            _ => !got.is_null() && same(&got),
        }
    };
    let order = |value: &Value| -> Option<Ordering> {
        let text = key.text_of(value).ok().filter(|_| !value.is_null())?;
        match &got {
            Value::String(got) => Some(fold(got.clone()).cmp(&fold(text))),
            Value::Null => None,
            number => cmp_present(
                number,
                &moqui_lib::object::basic_convert(&Value::String(text), "BigDecimal").value,
            ),
        }
    };
    let text = (!got.is_null()).then(|| fold(to_plain_string(&got)));
    let given = |value: &Value| fold(to_plain_string(value));
    let null = got.is_null();
    Some(match condition {
        Condition::IsNull(_) => null,
        Condition::IsNotNull(_) => !null,
        Condition::Equals(_, value)
        | Condition::Like(_, value)
        | Condition::Contains(_, value)
        | Condition::Begins(_, value)
        | Condition::Between(_, value, _)
            if value.is_null() =>
        {
            null
        }
        Condition::NotEquals(_, value)
        | Condition::NotLike(_, value)
        | Condition::NotContains(_, value)
        | Condition::NotBetween(_, value, _)
            if value.is_null() =>
        {
            !null
        }
        Condition::Equals(_, value) => has(value),
        Condition::NotEquals(_, value) => !null && !has(value),
        Condition::In(_, values) => values.iter().any(has),
        Condition::NotIn(_, values) => {
            values.is_empty() || (!null && !values.iter().any(Value::is_null) && !values.iter().any(has))
        }
        Condition::Less(_, value) => order(value) == Some(Ordering::Less),
        Condition::Greater(_, value) => order(value) == Some(Ordering::Greater),
        Condition::LessEqual(_, value) => order(value).is_some_and(|ord| ord != Ordering::Greater),
        Condition::GreaterEqual(_, value) => order(value).is_some_and(|ord| ord != Ordering::Less),
        Condition::Between(_, low, high) => {
            order(low).is_some_and(|ord| ord != Ordering::Less)
                && order(high).is_some_and(|ord| ord != Ordering::Greater)
        }
        Condition::NotBetween(_, low, high) => {
            order(low) == Some(Ordering::Less) || order(high) == Some(Ordering::Greater)
        }
        Condition::Like(_, pattern) => {
            text.is_some_and(|text| compare_like(&Value::String(text), &Value::String(given(pattern))))
        }
        Condition::NotLike(_, pattern) => {
            text.is_some_and(|text| !compare_like(&Value::String(text), &Value::String(given(pattern))))
        }
        Condition::Contains(_, value) => text.is_some_and(|text| text.contains(&given(value))),
        Condition::NotContains(_, value) => text.is_some_and(|text| !text.contains(&given(value))),
        Condition::Begins(_, value) => text.is_some_and(|text| text.starts_with(&given(value))),
        _ => return None,
    })
}

/// Whether the row, as a write leaves it, meets `condition`, one comparison of a json key, for a cached list the write may
/// change; `None` for any other condition. The inner `None` is for one only the database can tell: a range is in its
/// collation, and text that spells a number (`2.50`) equals it on some databases and not on others.
pub(super) fn judge(condition: &Condition, fields: &FieldMap) -> Option<Option<bool>> {
    let matched = matches(condition, fields, false)?;
    let told = match condition {
        Condition::IsNull(_) | Condition::IsNotNull(_) => true,
        Condition::Equals(field, _)
        | Condition::NotEquals(field, _)
        | Condition::In(field, _)
        | Condition::NotIn(field, _) => {
            key_of(fields, &field.name).is_some_and(|(key, _)| key.kind() != KeyKind::Number)
        }
        _ => false,
    };
    Some(told.then_some(matched))
}

/// Whether `condition` compares a json key that has no value in the row: neither it nor its `NOT` finds the row.
pub(super) fn is_unknown(condition: &Condition, fields: &FieldMap) -> bool {
    match condition {
        Condition::IsNull(_) | Condition::IsNotNull(_) => false,
        Condition::IgnoreCase(inner) => is_unknown(inner, fields),
        _ => condition
            .compared_field()
            .and_then(|field| key_of(fields, &field.name))
            .is_some_and(|(key, document)| key.read(Some(document)).is_null()),
    }
}
