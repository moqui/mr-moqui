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

use std::cell::{self, OnceCell};
use std::sync::Arc;

use jiff::Timestamp;
use moqui_db::sql::{CompareOp, Condition, FieldRef};
use moqui_lib::object::{to_plain_string, Value};

use super::column::{Asked, Column, Orders, Pattern, NULL_HASH};
use super::times::Mark;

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

    /// Whether it can only be one of the three.
    fn is_one(self) -> bool {
        self.0.is_power_of_two()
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

/// A field of the entity whose rows are judged, as a condition names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Field {
    pub(super) name: Arc<str>,
    /// Named as one of another member of the view, to which the join holds this one equal: it has its value also where this
    /// entity has no row for the other one's.
    pub(super) joined: bool,
}

/// A row as a write has it.
pub(super) trait Cells {
    /// The field `name`; `joined` as in [`Field`].
    fn cell(&self, name: &str, joined: bool) -> Cell<'_>;
}

/// What judging has in common for all the lists a write is judged by: the time it is, once it is asked for, and how much work
/// it may still be. What is left of that is counted in steps, one for a comparison and more for a long one; where there are
/// none left the answer is perhaps, so that no writer is slowed by what others look for.
pub(super) struct Judging {
    now: OnceCell<Timestamp>,
    steps: cell::Cell<usize>,
}

impl Judging {
    pub(super) fn new(steps: usize) -> Self {
        Self {
            now: OnceCell::new(),
            steps: cell::Cell::new(steps),
        }
    }

    /// The steps left.
    pub(super) fn steps(&self) -> usize {
        self.steps.get()
    }

    pub(super) fn set_steps(&self, steps: usize) {
        self.steps.set(steps);
    }

    /// Whether there are `steps` left, which are taken then.
    pub(super) fn takes(&self, steps: usize) -> bool {
        let left = self.steps.get().checked_sub(steps);
        if let Some(left) = left {
            self.steps.set(left);
        }
        left.is_some()
    }
}

/// The time a condition goes by where it compares with "now", which is another one in each render: any from when the first
/// that holds it was made until the write is judged.
#[derive(Clone, Copy)]
pub(super) struct Moment<'a> {
    pub(super) since: Timestamp,
    pub(super) judging: &'a Judging,
}

/// Where a field of a condition is.
pub(super) enum Place {
    /// A field of the entity whose rows are judged.
    Field(Field, Column),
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
    Null(Field, Column),
    /// A record these fields name: with one that has no value there is none, and else there may be.
    Named(Vec<Field>),
    Test {
        field: Field,
        column: Column,
        /// Text is compared in upper case.
        fold: bool,
        test: Test,
    },
    Fields {
        left: (Field, Column),
        right: Field,
        wanted: Orders,
        fold: bool,
    },
}

#[derive(Clone, Debug)]
pub(super) enum Test {
    Order(Orders, Asked, Option<u64>),
    /// Against a time that is known when a row is judged.
    At(Orders, Mark),
    In {
        values: Vec<Asked>,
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
            Place::Field(field, column) => Self::Null(field, column),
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
    pub(super) fn judge(&self, row: &dyn Cells, moment: Moment<'_>) -> Outcomes {
        if !moment.judging.takes(1) {
            return Outcomes::ANY;
        }
        let cell = |field: &Field| row.cell(&field.name, field.joined);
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
            Self::Null(field, _) => match cell(field) {
                Cell::Unknown => Outcomes::EITHER,
                Cell::Value(value) => Outcomes::of(value.is_null(), !value.is_null()),
                Cell::Hash(hash) => Outcomes::of(hash == NULL_HASH, hash != NULL_HASH),
            },
            Self::Named(fields) => {
                let empty = fields.iter().any(|field| match cell(field) {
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
            } => match cell(field) {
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
            } => match (cell(left), cell(right)) {
                (Cell::Value(Value::Null) | Cell::Hash(NULL_HASH), _)
                | (_, Cell::Value(Value::Null) | Cell::Hash(NULL_HASH)) => Outcomes::NULL,
                (Cell::Value(left), Cell::Value(right)) => {
                    if !moment.judging.takes((text_len(left) + text_len(right)) / TEXT_STEP) {
                        return Outcomes::ANY;
                    }
                    let order = column.order_of_fields(left, right, *fold);
                    Outcomes::of(order.meets(*wanted), order.misses(*wanted))
                }
                (Cell::Unknown, _) | (_, Cell::Unknown) => Outcomes::ANY,
                _ => Outcomes::EITHER,
            },
        }
    }

    /// Add the fields whose values it is judged by, each once.
    pub(super) fn fields(&self, out: &mut Vec<Arc<str>>) {
        let mut add = |field: &Field| {
            if !out.contains(&field.name) {
                out.push(Arc::clone(&field.name));
            }
        };
        match self {
            Self::Is(_) => {}
            Self::And(parts) | Self::Or(parts) => parts.iter().for_each(|part| part.fields(out)),
            Self::Not(inner) => inner.fields(out),
            Self::Null(field, _) | Self::Test { field, .. } => add(field),
            Self::Named(fields) => fields.iter().for_each(add),
            Self::Fields { left, right, .. } => {
                add(&left.0);
                add(right);
            }
        }
    }

    /// Add the fields of which a hash says something here, each once, and answer whether hashes of them say all of it.
    pub(super) fn hashed(&self, out: &mut Vec<(Arc<str>, Column)>) -> bool {
        let mut add = |field: &Field, column: &Column| {
            if column.hashes() && !out.iter().any(|(name, _)| *name == field.name) {
                out.push((Arc::clone(&field.name), *column));
            }
            column.hashes()
        };
        match self {
            Self::Is(outcomes) => outcomes.is_one(),
            Self::And(parts) | Self::Or(parts) => {
                let of_parts: Vec<bool> = parts.iter().map(|part| part.hashed(out)).collect();
                of_parts.into_iter().all(|says| says)
            }
            Self::Not(inner) => inner.hashed(out),
            Self::Null(field, column) => add(field, column),
            Self::Test {
                field,
                column,
                fold: false,
                test,
            } if test.goes_by_hash() => add(field, column),
            Self::Named(_) | Self::Test { .. } | Self::Fields { .. } => false,
        }
    }

    /// About how much memory it takes beside its own place.
    pub(super) fn bytes(&self) -> usize {
        let of_value = |asked: &Asked| std::mem::size_of::<Asked>() + text_len(&asked.value);
        match self {
            Self::Is(_) | Self::Null(..) | Self::Fields { .. } => 0,
            Self::And(parts) | Self::Or(parts) => {
                parts.capacity() * std::mem::size_of::<Self>() + parts.iter().map(Self::bytes).sum::<usize>()
            }
            Self::Not(inner) => std::mem::size_of::<Self>() + inner.bytes(),
            Self::Named(fields) => fields.capacity() * std::mem::size_of::<Field>(),
            Self::Test { test, .. } => match test {
                Test::Order(_, asked, _) => text_len(&asked.value),
                Test::In { values, hashes, .. } => {
                    values.iter().map(of_value).sum::<usize>()
                        + hashes.as_ref().map_or(0, |hashes| hashes.capacity() * 8)
                }
                Test::Like(pattern) => pattern.bytes(),
                Test::At(..) | Test::Unsure => 0,
            },
        }
    }

    /// Whether it asks something of a field that is named as the entity's own.
    pub(super) fn names_own(&self) -> bool {
        match self {
            Self::Is(_) => false,
            Self::And(parts) | Self::Or(parts) => parts.iter().any(Self::names_own),
            Self::Not(inner) => inner.names_own(),
            Self::Null(field, _) | Self::Test { field, .. } => !field.joined,
            Self::Named(fields) => fields.iter().any(|field| !field.joined),
            Self::Fields { left, right, .. } => !left.0.joined || !right.joined,
        }
    }

    /// Each equality that every row that meets this has, by which its list can be found; with `only_joined` those of fields
    /// that have their value without a row of the entity too.
    pub(super) fn terms(&self, only_joined: bool, out: &mut Vec<Term>) {
        match self {
            Self::And(parts) => parts.iter().for_each(|part| part.terms(only_joined, out)),
            Self::Null(field, _) | Self::Test { field, .. } if only_joined && !field.joined => {}
            Self::Null(field, _) => out.push(Term {
                field: Arc::clone(&field.name),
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
                    field: Arc::clone(&field.name),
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
    if let Some(mark) = Mark::of(value) {
        return if column.is_time() {
            Test::At(wanted, mark)
        } else {
            Test::Unsure
        };
    }
    let value = column.typed(value);
    let hash = if fold { None } else { column.hash(&value) };
    Test::Order(wanted, Asked::of(value), hash)
}

fn one_of(column: Column, values: &[Value]) -> Test {
    if values.iter().any(|value| Mark::of(value).is_some()) {
        return Test::Unsure;
    }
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
    let values = values.into_iter().map(Asked::of).collect();
    Test::In { values, hashes, null }
}

impl Test {
    fn of_value(&self, column: &Column, row: &Value, fold: bool, moment: Moment<'_>) -> Outcomes {
        // before the bytes are walked over, whether that is still in the limit
        let walks = |bytes: usize| moment.judging.takes(bytes / TEXT_STEP);
        match self {
            Self::Order(wanted, asked, _) => {
                if !walks(column.walk(row, fold)) {
                    return Outcomes::ANY;
                }
                let given = column.given(row, fold);
                if !walks(given.walk_to(asked)) {
                    return Outcomes::ANY;
                }
                let order = column.order(given, asked, fold);
                Outcomes::of(order.meets(*wanted), order.misses(*wanted))
            }
            Self::At(wanted, mark) => {
                let given = column.given(row, false);
                let at = |time: Timestamp| {
                    let time = Value::Timestamp(time);
                    let time = if column.is_stamp() { time } else { column.typed(&time) };
                    let order = column.order(given, &Asked::of(time), false);
                    Outcomes::of(order.meets(*wanted), order.misses(*wanted))
                };
                let since = at(moment.since);
                match mark {
                    Mark::Since => since,
                    Mark::Now => since.or_also(at(*moment.judging.now.get_or_init(Timestamp::now))),
                }
            }
            Self::In { values, hashes, null } => {
                if let (false, Some(hashes)) = (fold, hashes) {
                    if !walks(text_len(row)) {
                        return Outcomes::ANY;
                    }
                    if let Some(hash) = column.hash(row) {
                        return found(hashes.binary_search(&hash).is_ok(), *null);
                    }
                }
                if !moment.judging.takes(values.len()) || !walks(column.walk(row, fold)) {
                    return Outcomes::ANY;
                }
                let given = column.given(row, fold);
                let mut may = false;
                for asked in values {
                    if !walks(given.walk_to(asked)) {
                        return Outcomes::ANY;
                    }
                    let order = column.order(given, asked, fold);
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
            Self::Like(pattern) => {
                let (bytes, pieces) = pattern.walk(text_len(row));
                let steps = bytes / TEXT_STEP + pieces;
                let matched = moment.judging.takes(steps).then(|| column.like(row, pattern, fold));
                match matched.flatten() {
                    Some((may, may_not)) => Outcomes::of(may, may_not),
                    None => Outcomes::EITHER,
                }
            }
            Self::Unsure => Outcomes::EITHER,
        }
    }

    /// Whether the hash of a value says what this comes to.
    fn goes_by_hash(&self) -> bool {
        match self {
            Self::Order(wanted, _, hash) => hash.is_some() && [Orders::EQUAL, Orders::UNEQUAL].contains(wanted),
            Self::In { hashes, .. } => hashes.is_some(),
            Self::At(..) | Self::Like(_) | Self::Unsure => false,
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

/// The bytes of a text that are walked over in about the time of one comparison.
const TEXT_STEP: usize = 64;

pub(super) fn text_len(value: &Value) -> usize {
    match value {
        Value::String(text) => text.len(),
        Value::Bytes(bytes) => bytes.len(),
        _ => 0,
    }
}

/// About how much memory `condition` takes: what a list is held to before anything is made of its condition.
pub(super) fn bytes_of(condition: &Condition) -> usize {
    let of_value = |value: &Value| std::mem::size_of::<Value>() + text_len(value);
    let of_values = |values: &[Value]| values.iter().map(of_value).sum::<usize>();
    let all = |parts: &[Condition]| parts.iter().map(bytes_of).sum::<usize>();
    let own = std::mem::size_of::<Condition>();
    own + match condition {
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
        | Condition::FullText(_, value) => text_len(value),
        Condition::Between(_, low, high) | Condition::NotBetween(_, low, high) => text_len(low) + text_len(high),
        Condition::In(_, values) | Condition::NotIn(_, values) => of_values(values),
        Condition::And(parts) | Condition::Or(parts) => all(parts),
        Condition::Not(inner) | Condition::IgnoreCase(inner) | Condition::OfMember(_, inner) => bytes_of(inner),
        Condition::Exists(exists) => bytes_of(&exists.condition),
        Condition::Where(sql) => sql.len(),
        Condition::IsNull(_) | Condition::IsNotNull(_) | Condition::CompareFields(..) | Condition::Bound(..) => 0,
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

#[cfg(test)]
#[path = "answer_tests.rs"]
mod tests;
