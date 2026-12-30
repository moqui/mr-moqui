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
//! Whether a row meets a condition: yes, no or perhaps (docs/logic/Entity-Watch.md). The row is what a write has of it, some
//! values or the hashes of some, and never read; so a field it does not have, a condition on another record, full text and
//! SQL are *perhaps*, also under a `Not`. SQL has three values of its own, so what each part of a condition might come to is
//! a set of those ([`Outcomes`]), and the answer is told from the whole's.
//!
//! A condition is made ready once for the fields of one entity ([`Node::of`]), with its values in the types of their
//! columns, and then judged for each row written.

use std::cell::OnceCell;
use std::sync::Arc;

use jiff::Timestamp;
use moqui_db::sql::{CompareOp, Condition, FieldRef};
use moqui_lib::object::{to_plain_string, Value};

use super::column::{Column, Orders, Pattern, NULL_HASH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Answer {
    Yes,
    No,
    Perhaps,
}

/// What a condition might come to: any of true, false and null.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Outcomes(u8);

impl Outcomes {
    pub(super) const TRUE: Self = Self(1);
    pub(super) const FALSE: Self = Self(2);
    pub(super) const NULL: Self = Self(4);
    /// Of a test that is never null.
    pub(super) const EITHER: Self = Self(3);
    pub(super) const ANY: Self = Self(7);

    fn of(may: bool, may_not: bool) -> Self {
        Self(u8::from(may) | (u8::from(may_not) << 1))
    }

    fn has(self, one: Self) -> bool {
        self.0 & one.0 != 0
    }

    fn or_also(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    fn not(self) -> Self {
        Self((self.0 & 4) | ((self.0 & 1) << 1) | ((self.0 & 2) >> 1))
    }

    fn and(self, other: Self) -> Self {
        let mut out = Self(0);
        if self.has(Self::TRUE) && other.has(Self::TRUE) {
            out = out.or_also(Self::TRUE);
        }
        if self.has(Self::FALSE) || other.has(Self::FALSE) {
            out = out.or_also(Self::FALSE);
        }
        let not_false = Self(5);
        if (self.has(Self::NULL) && other.has(not_false)) || (other.has(Self::NULL) && self.has(not_false)) {
            out = out.or_also(Self::NULL);
        }
        out
    }

    fn or(self, other: Self) -> Self {
        self.not().and(other.not()).not()
    }

    /// A row is in a list when the condition is true, and not when it is false or null.
    pub(super) fn answer(self) -> Answer {
        if self == Self::TRUE {
            Answer::Yes
        } else if self.has(Self::TRUE) {
            Answer::Perhaps
        } else {
            Answer::No
        }
    }
}

/// What a write has of one field of a row.
#[derive(Clone, Copy, Debug)]
pub(super) enum Cell<'a> {
    Unknown,
    Value(&'a Value),
    /// [`Column::hash`] of the value, that of no value among them.
    Hash(u64),
}

/// A row as a write has it.
pub(super) trait Cells {
    fn cell(&self, field: &str) -> Cell<'_>;
}

/// The time a condition goes by where it compares with "now", which is another one in each render: any from when the first
/// that holds it was made until the write is judged.
pub(super) struct Moment {
    pub(super) since: Timestamp,
    now: OnceCell<Timestamp>,
}

impl Moment {
    pub(super) fn since(since: Timestamp) -> Self {
        Self {
            since,
            now: OnceCell::new(),
        }
    }
}

/// How long before a find the time it was given as now may have been taken.
pub(super) const NOW_SPAN: jiff::SignedDuration = jiff::SignedDuration::from_secs(60);
/// Stands for now in a condition ([`with_now`]). No text a database keeps has its first character.
const NOW: &str = "\u{0}now";

/// Where a field of a condition is.
pub(super) enum Place {
    /// A field of the entity whose rows are judged.
    Field(Arc<str>, Column),
    /// Not to be known from such a row alone: a field of another member of a view, a key of a document, an expression.
    Elsewhere,
}

/// Fields as a condition names them, to where they are.
pub(super) trait Places {
    fn place(&self, field: &FieldRef) -> Place;
    /// The condition of the rows of the member `entity_alias`, made ready for the entity.
    fn of_member(&self, entity_alias: &str, condition: &Condition) -> Node;
}

#[derive(Clone, Debug)]
pub(super) enum Node {
    Is(Outcomes),
    And(Vec<Node>),
    Or(Vec<Node>),
    Not(Box<Node>),
    Null(Arc<str>),
    /// A record these fields name: with one that has no value there is none, and else there may be.
    Named(Vec<Arc<str>>),
    Test {
        field: Arc<str>,
        column: Column,
        /// Text is compared in upper case.
        fold: bool,
        test: Test,
    },
    Fields {
        left: (Arc<str>, Column),
        right: Arc<str>,
        wanted: Orders,
        fold: bool,
    },
}

#[derive(Clone, Debug)]
pub(super) enum Test {
    Order(Orders, Value, Option<u64>),
    /// Against now.
    Now(Orders),
    In {
        values: Vec<Value>,
        /// The hash of each, sorted; none when one of them has none.
        hashes: Option<Vec<u64>>,
        /// A null is among them: a row with none of them is then neither in nor out.
        null: bool,
    },
    Like(Pattern),
    /// One the databases read apart.
    Unsure,
}

/// Whether anything of `condition` is in the SQL: an `And` of nothing is left out, of an `Or` too.
fn is_written(condition: &Condition) -> bool {
    match condition {
        Condition::And(parts) => parts.iter().any(is_written),
        Condition::Or(parts) => parts.is_empty() || parts.iter().any(is_written),
        _ => true,
    }
}

impl Node {
    /// `condition` for the fields `places` has.
    pub(super) fn of(condition: &Condition, places: &dyn Places) -> Self {
        Self::made(condition, places, false)
    }

    fn made(condition: &Condition, places: &dyn Places, fold: bool) -> Self {
        let test = |field: &FieldRef, make: &dyn Fn(Column) -> Test| match places.place(field) {
            Place::Field(field, column) => Self::Test {
                field,
                column,
                fold,
                test: make(column),
            },
            Place::Elsewhere => Self::Is(Outcomes::ANY),
        };
        let null = |field: &FieldRef| match places.place(field) {
            Place::Field(field, _) => Self::Null(field),
            Place::Elsewhere => Self::Is(Outcomes::EITHER),
        };
        let not = |node: Self| Self::Not(Box::new(node));
        let order = |field: &FieldRef, op: CompareOp, value: &Value| {
            if value.is_null() {
                return Self::Is(Outcomes::NULL);
            }
            test(field, &|column| ordered(column, Orders::of_op(op), value, fold))
        };
        // a comparison with a null value is written as a test for null
        let equal = |field: &FieldRef, value: &Value| {
            if value.is_null() {
                null(field)
            } else {
                order(field, CompareOp::Equals, value)
            }
        };
        let within = |field: &FieldRef, low: &Value, high: &Value| {
            if low.is_null() && high.is_null() {
                return null(field);
            }
            Self::And(vec![
                order(field, CompareOp::GreaterEqual, low),
                order(field, CompareOp::LessEqual, high),
            ])
        };
        let any_of = |field: &FieldRef, values: &[Value]| {
            if values.is_empty() {
                return Self::Is(Outcomes::FALSE);
            }
            test(field, &|column| one_of(column, values))
        };
        let like = |field: &FieldRef, value: &Value, pattern: &dyn Fn(&str) -> Option<Pattern>| {
            if value.is_null() {
                return null(field);
            }
            test(field, &|_| {
                pattern(&to_plain_string(value)).map_or(Test::Unsure, Test::Like)
            })
        };
        let all = |parts: &[Condition]| {
            let written = parts.iter().filter(|part| is_written(part));
            written.map(|part| Self::of(part, places)).collect::<Vec<_>>()
        };
        match condition {
            Condition::Equals(field, value) => equal(field, value),
            Condition::NotEquals(field, value) => not(equal(field, value)),
            Condition::Less(field, value) => order(field, CompareOp::Less, value),
            Condition::Greater(field, value) => order(field, CompareOp::Greater, value),
            Condition::LessEqual(field, value) => order(field, CompareOp::LessEqual, value),
            Condition::GreaterEqual(field, value) => order(field, CompareOp::GreaterEqual, value),
            Condition::Between(field, low, high) => within(field, low, high),
            Condition::NotBetween(field, low, high) => not(within(field, low, high)),
            Condition::In(field, values) => any_of(field, values),
            Condition::NotIn(field, values) => not(any_of(field, values)),
            Condition::Like(field, value) => like(field, value, &Pattern::written),
            Condition::NotLike(field, value) => not(like(field, value, &Pattern::written)),
            Condition::Contains(field, value) => like(field, value, &|text| Some(Pattern::with_text(text, true))),
            Condition::NotContains(field, value) => {
                not(like(field, value, &|text| Some(Pattern::with_text(text, true))))
            }
            Condition::Begins(field, value) => like(field, value, &|text| Some(Pattern::with_text(text, false))),
            Condition::IsNull(field) => null(field),
            Condition::IsNotNull(field) => not(null(field)),
            Condition::And(_) | Condition::Or(_) if !is_written(condition) => Self::Is(Outcomes::TRUE),
            Condition::And(parts) => Self::And(all(parts)),
            Condition::Or(parts) => Self::Or(all(parts)),
            Condition::Not(inner) => not(Self::of(inner, places)),
            Condition::IgnoreCase(inner) => Self::made(inner, places, true),
            Condition::CompareFields(left, op, right) => match (places.place(left), places.place(right)) {
                (Place::Field(left, column), Place::Field(right, _)) => Self::Fields {
                    left: (left, column),
                    right,
                    wanted: Orders::of_op(*op),
                    fold,
                },
                _ => Self::Is(Outcomes::ANY),
            },
            Condition::Exists(exists) => {
                let mut fields = Vec::with_capacity(exists.keys.len());
                for (field, _) in &exists.keys {
                    if let Place::Field(field, _) = places.place(field) {
                        fields.push(field);
                    }
                }
                Self::Named(fields)
            }
            Condition::OfMember(entity_alias, inner) => places.of_member(entity_alias, inner),
            Condition::FullText(..) | Condition::Where(_) | Condition::Bound(..) => Self::Is(Outcomes::ANY),
        }
    }

    /// What this might come to for `row`.
    pub(super) fn judge(&self, row: &dyn Cells, moment: &Moment) -> Outcomes {
        match self {
            Self::Is(outcomes) => *outcomes,
            Self::And(parts) => {
                let mut all = Outcomes::TRUE;
                for part in parts {
                    all = all.and(part.judge(row, moment));
                    if all == Outcomes::FALSE {
                        break;
                    }
                }
                all
            }
            // an `Or` of no parts is false
            Self::Or(parts) => {
                let mut any = Outcomes::FALSE;
                for part in parts {
                    any = any.or(part.judge(row, moment));
                    if any == Outcomes::TRUE {
                        break;
                    }
                }
                any
            }
            Self::Not(inner) => inner.judge(row, moment).not(),
            Self::Null(field) => match row.cell(field) {
                Cell::Unknown => Outcomes::EITHER,
                Cell::Value(value) => Outcomes::of(value.is_null(), !value.is_null()),
                Cell::Hash(hash) => Outcomes::of(hash == NULL_HASH, hash != NULL_HASH),
            },
            Self::Named(fields) => {
                let empty = fields.iter().any(|field| match row.cell(field) {
                    Cell::Unknown => false,
                    Cell::Value(value) => value.is_null(),
                    Cell::Hash(hash) => hash == NULL_HASH,
                });
                if empty {
                    Outcomes::FALSE
                } else {
                    Outcomes::EITHER
                }
            }
            Self::Test {
                field,
                column,
                fold,
                test,
            } => match row.cell(field) {
                Cell::Unknown => Outcomes::ANY,
                Cell::Value(Value::Null) | Cell::Hash(NULL_HASH) => Outcomes::NULL,
                Cell::Value(value) => test.of_value(column, value, *fold, moment),
                Cell::Hash(hash) => test.of_hash(hash, *fold),
            },
            Self::Fields {
                left: (left, column),
                right,
                wanted,
                fold,
            } => match (row.cell(left), row.cell(right)) {
                (Cell::Value(Value::Null) | Cell::Hash(NULL_HASH), _)
                | (_, Cell::Value(Value::Null) | Cell::Hash(NULL_HASH)) => Outcomes::NULL,
                (Cell::Value(left), Cell::Value(right)) => {
                    let order = column.order(left, right, *fold);
                    Outcomes::of(order.meets(*wanted), order.misses(*wanted))
                }
                (Cell::Unknown, _) | (_, Cell::Unknown) => Outcomes::ANY,
                _ => Outcomes::EITHER,
            },
        }
    }

    /// Each equality that every row that meets this has, by which its list can be found.
    pub(super) fn terms(&self, out: &mut Vec<Term>) {
        match self {
            Self::And(parts) => parts.iter().for_each(|part| part.terms(out)),
            Self::Null(field) => out.push(Term {
                field: Arc::clone(field),
                column: None,
                hashes: vec![NULL_HASH],
            }),
            Self::Test {
                field,
                column,
                fold: false,
                test,
            } if column.hashes() => {
                let hashes = match test {
                    Test::Order(Orders::EQUAL, _, Some(hash)) => vec![*hash],
                    Test::In {
                        hashes: Some(hashes), ..
                    } if hashes.len() <= TERM_VALUES => hashes.clone(),
                    _ => return,
                };
                out.push(Term {
                    field: Arc::clone(field),
                    column: Some(*column),
                    hashes,
                });
            }
            _ => {}
        }
    }
}

/// The most values of an `in` a list is found by.
const TERM_VALUES: usize = 64;

/// An equality a list is found by.
#[derive(Clone, Debug)]
pub(super) struct Term {
    pub(super) field: Arc<str>,
    /// None for one that asks for no value.
    pub(super) column: Option<Column>,
    /// Each once.
    pub(super) hashes: Vec<u64>,
}

fn ordered(column: Column, wanted: Orders, value: &Value, fold: bool) -> Test {
    if column.is_stamp() && matches!(value, Value::String(text) if text == NOW) {
        return Test::Now(wanted);
    }
    let value = column.typed(value);
    let hash = if fold { None } else { column.hash(&value) };
    Test::Order(wanted, value, hash)
}

fn one_of(column: Column, values: &[Value]) -> Test {
    let null = values.iter().any(Value::is_null);
    let values: Vec<Value> = values
        .iter()
        .filter(|value| !value.is_null())
        .map(|value| column.typed(value))
        .collect();
    let hashes: Option<Vec<u64>> = values.iter().map(|value| column.hash(value)).collect();
    let hashes = hashes.map(|mut hashes| {
        hashes.sort_unstable();
        hashes.dedup();
        hashes
    });
    Test::In { values, hashes, null }
}

impl Test {
    fn of_value(&self, column: &Column, row: &Value, fold: bool, moment: &Moment) -> Outcomes {
        match self {
            Self::Order(wanted, value, _) => {
                let order = column.order(row, value, fold);
                Outcomes::of(order.meets(*wanted), order.misses(*wanted))
            }
            Self::Now(wanted) => {
                let now = *moment.now.get_or_init(Timestamp::now);
                let at = |time: Timestamp| {
                    let order = column.order(row, &Value::Timestamp(time), false);
                    Outcomes::of(order.meets(*wanted), order.misses(*wanted))
                };
                at(moment.since).or_also(at(now))
            }
            Self::In { values, hashes, null } => {
                if let (false, Some(hashes), Some(hash)) = (fold, hashes, column.hash(row)) {
                    return found(hashes.binary_search(&hash).is_ok(), *null);
                }
                let mut may = false;
                for value in values {
                    let order = column.order(row, value, fold);
                    if order == Orders::EQUAL {
                        return Outcomes::TRUE;
                    }
                    may |= order.meets(Orders::EQUAL);
                }
                let not = found(false, *null);
                if may {
                    not.or_also(Outcomes::TRUE)
                } else {
                    not
                }
            }
            Self::Like(pattern) => match column.like(row, pattern, fold) {
                Some((may, may_not)) => Outcomes::of(may, may_not),
                None => Outcomes::EITHER,
            },
            Self::Unsure => Outcomes::EITHER,
        }
    }

    fn of_hash(&self, row: u64, fold: bool) -> Outcomes {
        match self {
            Self::Order(wanted, _, Some(hash)) if !fold => {
                let order = if *hash == row { Orders::EQUAL } else { Orders::UNEQUAL };
                Outcomes::of(order.meets(*wanted), order.misses(*wanted))
            }
            Self::In {
                hashes: Some(hashes),
                null,
                ..
            } if !fold => found(hashes.binary_search(&row).is_ok(), *null),
            Self::In { null: true, .. } => Outcomes::ANY,
            _ => Outcomes::EITHER,
        }
    }
}

/// What `in` comes to for a value that is among those given or not.
fn found(found: bool, null: bool) -> Outcomes {
    match (found, null) {
        (true, _) => Outcomes::TRUE,
        (false, true) => Outcomes::NULL,
        (false, false) => Outcomes::FALSE,
    }
}

/// `condition` with [`NOW`] in the place of a time at most [`NOW_SPAN`] before `now` that something is compared with: the
/// time of the find, as a date filter has it, which is another at each find of one list.
pub(super) fn with_now(condition: &Condition, now: Timestamp) -> Condition {
    let first = now - NOW_SPAN;
    mapped(condition, &|value| match value {
        // the clock of the find was read before this, but for a little
        Value::Timestamp(time) if *time >= first && *time <= now + jiff::SignedDuration::from_secs(1) => {
            Value::string(NOW)
        }
        other => other.clone(),
    })
}

/// `condition` with `now` for each [`NOW`].
pub(super) fn at(condition: &Condition, now: Timestamp) -> Condition {
    mapped(condition, &|value| match value {
        Value::String(text) if text == NOW => Value::Timestamp(now),
        other => other.clone(),
    })
}

/// `condition` with `value` of each value that something is held to be before or after.
fn mapped(condition: &Condition, value: &dyn Fn(&Value) -> Value) -> Condition {
    let all = |parts: &[Condition]| parts.iter().map(|part| mapped(part, value)).collect();
    let boxed = |inner: &Condition| Box::new(mapped(inner, value));
    match condition {
        Condition::Less(field, held) => Condition::Less(field.clone(), value(held)),
        Condition::LessEqual(field, held) => Condition::LessEqual(field.clone(), value(held)),
        Condition::Greater(field, held) => Condition::Greater(field.clone(), value(held)),
        Condition::GreaterEqual(field, held) => Condition::GreaterEqual(field.clone(), value(held)),
        Condition::And(parts) => Condition::And(all(parts)),
        Condition::Or(parts) => Condition::Or(all(parts)),
        Condition::Not(inner) => Condition::Not(boxed(inner)),
        Condition::OfMember(entity_alias, inner) => Condition::OfMember(entity_alias.clone(), boxed(inner)),
        Condition::Exists(exists) => {
            let mut exists = exists.clone();
            exists.condition = mapped(&exists.condition, value);
            Condition::Exists(exists)
        }
        other => other.clone(),
    }
}

#[cfg(test)]
#[path = "answer_tests.rs"]
mod tests;
