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
//! The times in a condition that is held while pages are open: which of them stand for now, and what is made of those that may.
//!
//! A filter or a list goes by the time in most systems: who is on a project today, what is due. The condition of a find has that
//! time as a value like any other. The times that were given out as now while it was made are known ([`super::grounds`]); any
//! other of the last minute may have been now, or be one that somebody's right ended at.

use jiff::Timestamp;
use moqui_db::model::{EntityDefinition, EntityModel};
use moqui_db::sql::{typed_value, Condition, FieldRef};
use moqui_lib::object::{to_plain_string, Value};

use super::super::facade::EntityFacade;
use super::answer::text_len;

/// How long before a find the time it was given as now may have been taken.
pub(super) const NOW_SPAN: jiff::SignedDuration = jiff::SignedDuration::from_secs(60);
/// A clock that was read before another may be a little ahead of it.
const AHEAD: jiff::SignedDuration = jiff::SignedDuration::from_secs(1);
/// Stand for a time in a condition ([`Mark`]). No text a database keeps has their first character.
const NOW: &str = "\u{0}now";
const SINCE: &str = "\u{0}since";

/// A time that a condition goes by and that is another one whenever it is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    Now,
    /// When the first that holds the condition was made, and a little before.
    Since,
}

impl Mark {
    pub(super) fn of(value: &Value) -> Option<Self> {
        match value {
            Value::String(text) if text == NOW => Some(Self::Now),
            Value::String(text) if text == SINCE => Some(Self::Since),
            _ => None,
        }
    }

    fn value(self) -> Value {
        Value::string(match self {
            Self::Now => NOW,
            Self::Since => SINCE,
        })
    }
}

/// How a time is taken that may have been now when the condition was made, though nothing says that it was ([`Times`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unsure {
    /// Of what a user may see: a comparison with it holds only where it does with the time as given and with now. Whichever it
    /// was, nobody is told of a row by a right that has ended.
    Narrow,
    /// Of what is not to be missed: where it does with either.
    Wide,
    /// Of a list's own condition: with any time since the list is held. A wrong guess costs a needless read of the page, which
    /// looks for itself, and tells nobody of a row they may not see: that is for the filter to say. So lists made at different
    /// times are one.
    Since,
    /// As it is given.
    Given,
    /// As now.
    Now,
}

/// The times that conditions made at one time may have been given as now.
#[derive(Clone, Debug)]
pub(super) struct Times {
    /// Those that were given out as now while the condition was made: now is what they stand for, whenever it is asked.
    pub(super) nows: Vec<Timestamp>,
    /// Any other from the first of these to the second is unsure.
    pub(super) from: Timestamp,
    pub(super) until: Timestamp,
}

impl Times {
    /// Of a condition that was begun at `began` and is there at `now`.
    pub(super) fn of(nows: Vec<Timestamp>, began: Timestamp, now: Timestamp) -> Self {
        Self {
            nows,
            from: began - NOW_SPAN,
            until: now + AHEAD,
        }
    }

    /// What `value` is: known to be now, or none within when it may have been.
    fn mark(&self, value: &Value) -> Option<Option<Mark>> {
        match value {
            Value::Timestamp(time) if self.nows.contains(time) => Some(Some(Mark::Now)),
            Value::Timestamp(time) => (self.from <= *time && *time <= self.until).then_some(None),
            // a day is never known to have been now: one that is stored is the same
            Value::Date(day) => {
                let day_of = |time: Timestamp| match typed_value(Some("Date"), Value::Timestamp(time)) {
                    Value::Date(day) => Some(day),
                    _ => None,
                };
                let from = day_of(self.from).is_none_or(|from| from <= *day);
                (from && day_of(self.until).is_none_or(|until| *day <= until)).then_some(None)
            }
            _ => None,
        }
    }

    /// `condition`, its values in the types of its fields, with marks for its times: those known to be now, and by `unsure`
    /// those that may have been. The values of each `in` are in one order.
    pub(super) fn marked(&self, condition: &Condition, unsure: Unsure) -> Condition {
        self.part(condition, unsure, false)
    }

    /// `not` is whether it is under an odd number of negations: what is to be narrow is wide there.
    fn part(&self, condition: &Condition, unsure: Unsure, not: bool) -> Condition {
        let part = |inner: &Condition| self.part(inner, unsure, not);
        let one = |value: &Value, with: &dyn Fn(Value) -> Condition| {
            self.comparison(std::slice::from_ref(value), unsure, not, &|values| {
                with(values.into_iter().next().unwrap_or(Value::Null))
            })
        };
        let is_time = |value: &Value| self.mark(value).is_some();
        let has_time = |inner: &Condition| {
            let mut found = false;
            each_value(inner, &mut |value| found |= is_time(value));
            found
        };
        match condition {
            Condition::Less(field, value) => one(value, &|value| Condition::Less(field.clone(), value)),
            Condition::LessEqual(field, value) => one(value, &|value| Condition::LessEqual(field.clone(), value)),
            Condition::Greater(field, value) => one(value, &|value| Condition::Greater(field.clone(), value)),
            Condition::GreaterEqual(field, value) => one(value, &|value| Condition::GreaterEqual(field.clone(), value)),
            // each end for itself: one of them may be now and the other not
            Condition::Between(field, low, high) if is_time(low) || is_time(high) => part(&within(field, low, high)),
            Condition::NotBetween(field, low, high) if is_time(low) || is_time(high) => {
                part(&Condition::Not(Box::new(within(field, low, high))))
            }
            // to be at a time of the last minute is not to be there at any since
            Condition::Equals(..) | Condition::NotEquals(..) if unsure == Unsure::Since => condition.clone(),
            Condition::Equals(field, value) => one(value, &|value| Condition::Equals(field.clone(), value)),
            Condition::NotEquals(field, value) => one(value, &|value| Condition::NotEquals(field.clone(), value)),
            Condition::In(field, values) if unsure == Unsure::Since => Condition::In(field.clone(), in_order(values)),
            Condition::NotIn(field, values) if unsure == Unsure::Since => {
                Condition::NotIn(field.clone(), in_order(values))
            }
            Condition::In(field, values) => self.comparison(&in_order(values), unsure, not, &|values| {
                Condition::In(field.clone(), values)
            }),
            Condition::NotIn(field, values) => self.comparison(&in_order(values), unsure, not, &|values| {
                Condition::NotIn(field.clone(), values)
            }),
            Condition::Not(inner) => Condition::Not(Box::new(self.part(inner, unsure, !not))),
            // it is of one comparison, and a time has no case
            Condition::IgnoreCase(inner) if has_time(inner) => part(inner),
            other => of_parts(other, &mut |inner| part(inner)).unwrap_or_else(|| other.clone()),
        }
    }

    /// The comparison that `with` makes of `values`. One with an unsure time among them is two, of which both or either hold:
    /// in each comparison and not in the whole, as two times of one condition may have been two things.
    fn comparison(
        &self,
        values: &[Value],
        unsure: Unsure,
        not: bool,
        with: &dyn Fn(Vec<Value>) -> Condition,
    ) -> Condition {
        let marks: Vec<Option<Option<Mark>>> = values.iter().map(|value| self.mark(value)).collect();
        let marked = |unsure: Option<Mark>| {
            let each = values.iter().zip(&marks).map(|(value, mark)| {
                let mark = mark.and_then(|mark| mark.or(unsure));
                mark.map_or_else(|| value.clone(), Mark::value)
            });
            with(each.collect())
        };
        let first = match unsure {
            _ if !marks.contains(&Some(None)) => return marked(None),
            Unsure::Given => return marked(None),
            Unsure::Now => return marked(Some(Mark::Now)),
            Unsure::Since => marked(Some(Mark::Since)),
            Unsure::Narrow | Unsure::Wide => marked(None),
        };
        let both = vec![first, marked(Some(Mark::Now))];
        if (unsure == Unsure::Narrow) == not {
            Condition::Or(both)
        } else {
            Condition::And(both)
        }
    }
}

fn within(field: &FieldRef, low: &Value, high: &Value) -> Condition {
    Condition::And(vec![
        Condition::GreaterEqual(field.clone(), low.clone()),
        Condition::LessEqual(field.clone(), high.clone()),
    ])
}

/// The values of an `in`, each once and in one order. The ids a filter is made of come from finds that ask for no order: from
/// one find to the next they are the same condition.
fn in_order(values: &[Value]) -> Vec<Value> {
    let mut values = values.to_vec();
    values.sort_by_cached_key(to_plain_string);
    values.dedup();
    values
}

/// `each` with every value of `condition`.
fn each_value(condition: &Condition, each: &mut dyn FnMut(&Value)) {
    match condition {
        Condition::Equals(_, value)
        | Condition::NotEquals(_, value)
        | Condition::Less(_, value)
        | Condition::Greater(_, value)
        | Condition::LessEqual(_, value)
        | Condition::GreaterEqual(_, value)
        | Condition::Like(_, value)
        | Condition::NotLike(_, value)
        | Condition::Contains(_, value)
        | Condition::NotContains(_, value)
        | Condition::Begins(_, value)
        | Condition::FullText(_, value) => each(value),
        Condition::Between(_, low, high) | Condition::NotBetween(_, low, high) => {
            each(low);
            each(high);
        }
        Condition::In(_, values) | Condition::NotIn(_, values) => values.iter().for_each(each),
        Condition::And(parts) | Condition::Or(parts) => parts.iter().for_each(|part| each_value(part, each)),
        Condition::Not(inner) | Condition::IgnoreCase(inner) | Condition::OfMember(_, inner) => each_value(inner, each),
        Condition::Exists(exists) => each_value(&exists.condition, each),
        Condition::IsNull(_)
        | Condition::IsNotNull(_)
        | Condition::CompareFields(..)
        | Condition::Where(_)
        | Condition::Bound(..) => {}
    }
}

/// Whether `condition` goes by the time ([`Mark`]).
pub(super) fn has_mark(condition: &Condition) -> bool {
    let mut found = false;
    each_value(condition, &mut |value| found |= Mark::of(value).is_some());
    found
}

/// The bytes of the longest text in `condition`.
pub(super) fn longest_text(condition: &Condition) -> usize {
    let mut longest = 0;
    each_value(condition, &mut |value| longest = longest.max(text_len(value)));
    longest
}

/// `condition` with `part` of each condition in it; none for a comparison.
fn of_parts(condition: &Condition, part: &mut dyn FnMut(&Condition) -> Condition) -> Option<Condition> {
    Some(match condition {
        Condition::And(parts) => Condition::And(parts.iter().map(part).collect()),
        Condition::Or(parts) => Condition::Or(parts.iter().map(part).collect()),
        Condition::Not(inner) => Condition::Not(Box::new(part(inner))),
        Condition::IgnoreCase(inner) => Condition::IgnoreCase(Box::new(part(inner))),
        Condition::OfMember(entity_alias, inner) => Condition::OfMember(entity_alias.clone(), Box::new(part(inner))),
        Condition::Exists(exists) => {
            let mut exists = exists.clone();
            exists.condition = part(&exists.condition);
            Condition::Exists(exists)
        }
        _ => return None,
    })
}

/// The comparison `condition` with `value` of each of its values but those of a text search.
fn of_values(condition: &Condition, value: &dyn Fn(&FieldRef, &Value) -> Value) -> Condition {
    let all = |field: &FieldRef, values: &[Value]| values.iter().map(|one| value(field, one)).collect();
    match condition {
        Condition::Equals(field, held) => Condition::Equals(field.clone(), value(field, held)),
        Condition::NotEquals(field, held) => Condition::NotEquals(field.clone(), value(field, held)),
        Condition::Less(field, held) => Condition::Less(field.clone(), value(field, held)),
        Condition::LessEqual(field, held) => Condition::LessEqual(field.clone(), value(field, held)),
        Condition::Greater(field, held) => Condition::Greater(field.clone(), value(field, held)),
        Condition::GreaterEqual(field, held) => Condition::GreaterEqual(field.clone(), value(field, held)),
        Condition::Between(field, low, high) => {
            Condition::Between(field.clone(), value(field, low), value(field, high))
        }
        Condition::NotBetween(field, low, high) => {
            Condition::NotBetween(field.clone(), value(field, low), value(field, high))
        }
        Condition::In(field, values) => Condition::In(field.clone(), all(field, values)),
        Condition::NotIn(field, values) => Condition::NotIn(field.clone(), all(field, values)),
        other => other.clone(),
    }
}

/// `condition` with a time for each [`Mark`]: `now`, and `since`.
pub(super) fn at(condition: &Condition, since: Timestamp, now: Timestamp) -> Condition {
    let time = |_: &FieldRef, value: &Value| match Mark::of(value) {
        Some(Mark::Now) => Value::Timestamp(now),
        Some(Mark::Since) => Value::Timestamp(since),
        None => value.clone(),
    };
    of_parts(condition, &mut |part| at(part, since, now)).unwrap_or_else(|| of_values(condition, &time))
}

/// `condition` of the entity `name` with its values in the types of the fields, so that one list is known again, and a time is
/// known for one: a filter's map may have it as text, or as a number. Also what it asks of other records and members.
pub(super) fn typed(facade: &EntityFacade, name: &str, condition: Option<Condition>) -> Option<Condition> {
    let condition = condition?;
    let typed = facade.with_entity(name, |entity, _, model| Ok(typed_in(model, entity, &condition)));
    Some(typed.unwrap_or(condition))
}

fn typed_in(model: &EntityModel, entity: &EntityDefinition, condition: &Condition) -> Condition {
    let of = |name: &str, condition: &Condition| match model.entity(name) {
        Ok(other) => typed_in(model, other, condition),
        // the find fails, and says so
        Err(_) => condition.clone(),
    };
    let member = |entity_alias: &str| entity.member(entity_alias).map(|member| member.entity_name.as_str());
    match condition {
        Condition::OfMember(entity_alias, inner) => {
            let inner = member(entity_alias).map_or_else(|| (**inner).clone(), |name| of(name, inner));
            Condition::OfMember(entity_alias.clone(), Box::new(inner))
        }
        Condition::Exists(exists) => {
            let mut exists = exists.clone();
            exists.condition = of(&exists.entity_name, &exists.condition);
            Condition::Exists(exists)
        }
        _ => {
            let value = |field: &FieldRef, value: &Value| {
                let java = match &field.entity_alias {
                    None => entity.java_type_of(&field.name),
                    Some(alias) => member(alias)
                        .and_then(|name| model.entity(name).ok())
                        .and_then(|other| other.java_type_of(&field.name)),
                };
                typed_value(java, value.clone())
            };
            let parts = of_parts(condition, &mut |part| typed_in(model, entity, part));
            parts.unwrap_or_else(|| of_values(condition, &value))
        }
    }
}

#[cfg(test)]
#[path = "times_tests.rs"]
mod tests;
