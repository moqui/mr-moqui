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
//! How the database compares a column with a value, as far as it can be told from here: what it might say is a set, and
//! one with more than one member is "perhaps" ([`super::answer`]). Where the database could see it another way than this
//! does (a collation, a number finer than its column, a time stamp it rounds), both ways are in the set.

use std::cmp::Ordering;
use std::hash::Hasher;

use moqui_db::dialect::Dialect;
use moqui_db::model::{EntityDefinition, EntityModel};
use moqui_db::sql::{field_sql_type, typed_value, CompareOp};
use moqui_lib::object::Value;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use siphasher::sip::SipHasher13;

use super::super::cache::stored_timestamp;
use super::super::field_rw;
use super::key::HashKey;

/// After a name in what is hashed.
const END: u8 = 0xff;
/// Stands for the hash of a field with no value.
pub(super) const NULL_HASH: u64 = 0;

/// The ways a row's value may stand to one asked for: any of less, equal and greater.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Orders(u8);

impl Orders {
    pub(super) const LESS: Self = Self(1);
    pub(super) const EQUAL: Self = Self(2);
    pub(super) const GREATER: Self = Self(4);
    pub(super) const ANY: Self = Self(7);
    pub(super) const UNEQUAL: Self = Self(5);

    pub(super) fn of_op(op: CompareOp) -> Self {
        match op {
            CompareOp::Equals => Self::EQUAL,
            CompareOp::NotEquals => Self::UNEQUAL,
            CompareOp::Less => Self::LESS,
            CompareOp::Greater => Self::GREATER,
            CompareOp::LessEqual => Self(3),
            CompareOp::GreaterEqual => Self(6),
        }
    }

    fn one(order: Ordering) -> Self {
        match order {
            Ordering::Less => Self::LESS,
            Ordering::Equal => Self::EQUAL,
            Ordering::Greater => Self::GREATER,
        }
    }

    pub(super) fn meets(self, wanted: Self) -> bool {
        self.0 & wanted.0 != 0
    }

    pub(super) fn misses(self, wanted: Self) -> bool {
        self.0 & !wanted.0 != 0
    }
}

/// How one database compares texts and keeps times.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rules {
    /// Texts are equal only when each byte is.
    exact: bool,
    /// So for `LIKE`.
    exact_like: bool,
    postgres: bool,
    /// The digits of a second a time stamp column keeps.
    digits: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    Whole,
    /// A number, with the digits its column keeps after the point; none when not known.
    Number(Option<u32>),
    Float,
    Stamp,
    Date,
    Time,
    Flag,
    /// Not compared here: an encrypted value, bytes, a document.
    Other,
}

/// A field's column.
#[derive(Clone, Copy, Debug)]
pub(super) struct Column {
    kind: Kind,
    rules: Rules,
    /// The hash with the entity's and the field's name in it.
    start: SipHasher13,
}

impl Column {
    /// The column of the field `name` of `entity`; none when it has no such field.
    pub(super) fn of(
        key: HashKey,
        entity: &EntityDefinition,
        name: &str,
        dialect: &Dialect,
        model: &EntityModel,
    ) -> Option<Self> {
        let field = entity.field(name)?;
        let java = super::super::params::java_of(model, field).unwrap_or_default();
        let kind = if field_rw::is_encrypted_name(entity, name) || field.is_json() {
            Kind::Other
        } else {
            match java.rsplit('.').next().unwrap_or_default() {
                "String" => Kind::Text,
                "Integer" | "Long" | "BigInteger" => Kind::Whole,
                "BigDecimal" => Kind::Number(field_sql_type(model, dialect, field).ok().and_then(|sql| scale(&sql))),
                "Double" | "Float" => Kind::Float,
                "Timestamp" => Kind::Stamp,
                "Date" => Kind::Date,
                "Time" => Kind::Time,
                "Boolean" => Kind::Flag,
                _ => Kind::Other,
            }
        };
        let postgres = dialect.name.starts_with("postgres");
        let sqlite = dialect.name.starts_with("sqlite");
        let mut start = SipHasher13::new_with_key(key.bytes());
        for part in ["field", &entity.full_name, name] {
            start.write(part.as_bytes());
            start.write_u8(END);
        }
        Some(Self {
            kind,
            rules: Rules {
                exact: postgres || sqlite,
                exact_like: postgres,
                postgres,
                digits: dialect.timestamp_digits(),
            },
            start,
        })
    }

    /// How `row`, a value as a write has it, may stand to `asked`, one of a condition; neither is null. With `fold` both
    /// are taken in upper case, where the column is text.
    pub(super) fn order(&self, row: &Value, asked: &Value, fold: bool) -> Orders {
        match (self.kind, row, asked) {
            (Kind::Text, Value::String(row), Value::String(asked)) => self.text_order(row, asked, fold),
            (Kind::Whole | Kind::Number(_), row, asked) => match (exact(row), exact(asked)) {
                // the column rounds it
                (Some(row), _) if self.rounds(row) => Orders::ANY,
                (Some(row), Some(asked)) => Orders::one(row.cmp(&asked)),
                _ => near(row, asked),
            },
            (Kind::Float, row, asked) => near(row, asked),
            (Kind::Stamp, Value::Timestamp(row), Value::Timestamp(asked)) => match self.rules.digits {
                Some(digits) => {
                    let row = stored_timestamp(*row, digits, self.rules.postgres);
                    Orders::one(row.cmp(&stored_timestamp(*asked, 6, self.rules.postgres)))
                }
                None if row.duration_since(*asked).as_secs() == 0 => Orders::ANY,
                None => Orders::one(row.cmp(asked)),
            },
            (Kind::Date, Value::Date(row), Value::Date(asked)) => Orders::one(row.cmp(asked)),
            (Kind::Time, Value::Time(row), Value::Time(asked)) => {
                let same_second =
                    row.hour() == asked.hour() && row.minute() == asked.minute() && row.second() == asked.second();
                if same_second && row != asked {
                    Orders::ANY
                } else {
                    Orders::one(row.cmp(asked))
                }
            }
            (Kind::Flag, Value::Bool(row), Value::Bool(asked)) => {
                if row == asked {
                    Orders::EQUAL
                } else {
                    Orders::UNEQUAL
                }
            }
            _ => Orders::ANY,
        }
    }

    /// Which of two texts comes first is the collation's to say, so unequal ones may stand either way.
    fn text_order(&self, row: &str, asked: &str, fold: bool) -> Orders {
        if row == asked {
            return Orders::EQUAL;
        }
        let same = if self.rules.exact && !fold {
            false
        } else if plain(row) && plain(asked) {
            row.eq_ignore_ascii_case(asked)
        } else {
            return Orders::ANY;
        };
        if same {
            return Orders::EQUAL;
        }
        // blanks at the end count in some column types and collations, and not in others
        let (row, asked) = (row.trim_end_matches(' '), asked.trim_end_matches(' '));
        let same = if self.rules.exact && !fold {
            row == asked
        } else {
            row.eq_ignore_ascii_case(asked)
        };
        if same {
            Orders::ANY
        } else {
            Orders::UNEQUAL
        }
    }

    /// The hash of `value`, one for all values the database takes for equal; none where that cannot be told.
    pub(super) fn hash(&self, value: &Value) -> Option<u64> {
        let mut hasher = self.start;
        match (self.kind, value) {
            (_, Value::Null) => return Some(NULL_HASH),
            (Kind::Text, Value::String(text)) => {
                if text.ends_with(' ') || (!self.rules.exact && !plain(text)) {
                    return None;
                }
                if self.rules.exact {
                    hasher.write(text.as_bytes());
                } else {
                    text.bytes().for_each(|byte| hasher.write_u8(byte.to_ascii_uppercase()));
                }
            }
            (Kind::Whole | Kind::Number(_), value) => {
                let number = exact(value).filter(|number| !self.rounds(*number))?.normalize();
                hasher.write(&number.mantissa().to_le_bytes());
                hasher.write(&number.scale().to_le_bytes());
            }
            (Kind::Stamp, Value::Timestamp(stamp)) => {
                let stamp = stored_timestamp(*stamp, self.rules.digits?, self.rules.postgres);
                hasher.write(&stamp.as_nanosecond().to_le_bytes());
            }
            (Kind::Date, Value::Date(date)) => hasher.write(date.to_string().as_bytes()),
            (Kind::Flag, Value::Bool(flag)) => hasher.write_u8(u8::from(*flag)),
            _ => return None,
        }
        // the one that stands for null is no value's
        Some(hasher.finish().max(NULL_HASH + 1))
    }

    /// Whether `row` may match `pattern` and whether it may not. None where the column is no text, which some databases
    /// refuse and others convert.
    pub(super) fn like(&self, row: &Value, pattern: &Pattern, fold: bool) -> Option<(bool, bool)> {
        let (Kind::Text, Value::String(row)) = (self.kind, row) else {
            return None;
        };
        if self.rules.exact_like && !fold {
            let matched = pattern.matches(row, false);
            return Some((matched, !matched));
        }
        if !plain(row) || !pattern.is_plain() {
            return None;
        }
        // without regard to case where the condition says so; else as the collation has it
        let (exact, loose) = (pattern.matches(row, false), pattern.matches(row, true));
        Some(if fold { (loose, !loose) } else { (loose, !exact) })
    }

    /// Whether a value of the column has a hash, but for some.
    pub(super) fn hashes(&self) -> bool {
        !matches!(self.kind, Kind::Float | Kind::Time | Kind::Other)
            && (self.kind != Kind::Stamp || self.rules.digits.is_some())
    }

    /// `value` of a condition as it is given to the database: in the type of the column.
    pub(super) fn typed(&self, value: &Value) -> Value {
        let java = match self.kind {
            Kind::Text => "String",
            Kind::Whole => "Long",
            Kind::Number(_) => "BigDecimal",
            Kind::Float => "Double",
            Kind::Stamp => "Timestamp",
            Kind::Date => "Date",
            Kind::Time => "Time",
            Kind::Flag => "Boolean",
            Kind::Other => return value.clone(),
        };
        typed_value(Some(java), value.clone())
    }

    /// Whether `number` has digits its column may not keep.
    fn rounds(&self, number: Decimal) -> bool {
        let kept = match self.kind {
            Kind::Number(scale) => scale.unwrap_or(0),
            _ => 0,
        };
        number.scale() > kept && number.normalize().scale() > kept
    }

    pub(super) fn is_stamp(&self) -> bool {
        self.kind == Kind::Stamp
    }
}

/// A text every collation compares alike but for its case and the blanks at its end.
fn plain(text: &str) -> bool {
    text.bytes().all(|byte| byte == b' ' || byte.is_ascii_graphic())
}

/// The digits after the point of a column of the SQL type `sql`, such as `NUMERIC(26,6)`.
fn scale(sql: &str) -> Option<u32> {
    let (_, digits) = sql.split_once('(')?;
    let digits = digits.split_once(')')?.0;
    match digits.split_once(',') {
        Some((_, scale)) => scale.trim().parse().ok(),
        None => Some(0),
    }
}

fn exact(value: &Value) -> Option<Decimal> {
    match value {
        Value::I32(number) => Some(Decimal::from(*number)),
        Value::I64(number) => Some(Decimal::from(*number)),
        Value::Decimal(number) => Some(*number),
        _ => None,
    }
}

/// Two numbers one of which is a float: in order when they are well apart.
fn near(row: &Value, asked: &Value) -> Orders {
    let float = |value: &Value| match value {
        Value::F64(number) => Some(*number),
        other => exact(other).and_then(|number| number.to_f64()),
    };
    match (float(row), float(asked)) {
        (Some(row), Some(asked)) if (row - asked).abs() > 1e-6 * row.abs().max(asked.abs()) => {
            row.partial_cmp(&asked).map_or(Orders::ANY, Orders::one)
        }
        _ => Orders::ANY,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// `%`
    Any,
    /// `_`
    One,
    Char(char),
}

/// The pattern of a `LIKE`.
#[derive(Clone, Debug)]
pub(super) struct Pattern(Vec<Part>);

impl Pattern {
    /// The pattern `text` as it is written in SQL. None for one that databases read apart: with a backslash, or a class.
    pub(super) fn written(text: &str) -> Option<Self> {
        if text.contains(['\\', '[']) {
            return None;
        }
        let part = |one| match one {
            '%' => Part::Any,
            '_' => Part::One,
            other => Part::Char(other),
        };
        Some(Self(text.chars().map(part).collect()))
    }

    /// The text `text` at the beginning, or with `anywhere` at any place.
    pub(super) fn with_text(text: &str, anywhere: bool) -> Self {
        let mut parts = Vec::with_capacity(text.len() + 2);
        parts.extend(anywhere.then_some(Part::Any));
        parts.extend(text.chars().map(Part::Char));
        parts.push(Part::Any);
        Self(parts)
    }

    fn is_plain(&self) -> bool {
        self.0.iter().all(|part| match part {
            Part::Char(one) => *one == ' ' || one.is_ascii_graphic(),
            _ => true,
        })
    }

    fn matches(&self, text: &str, loose: bool) -> bool {
        let text: Vec<char> = text.chars().collect();
        let fits = |part: &Part, one: char| match part {
            Part::Any => false,
            Part::One => true,
            Part::Char(wanted) => *wanted == one || (loose && wanted.eq_ignore_ascii_case(&one)),
        };
        // the last `%` met, and how much of the text it takes: a mismatch gives it one more
        let (mut at, mut part, mut last) = (0, 0, None);
        while at < text.len() {
            if self.0.get(part) == Some(&Part::Any) {
                last = Some((part, at));
                part += 1;
            } else if self.0.get(part).is_some_and(|part| fits(part, text[at])) {
                part += 1;
                at += 1;
            } else if let Some((any, taken)) = last {
                last = Some((any, taken + 1));
                part = any + 1;
                at = taken + 1;
            } else {
                return false;
            }
        }
        self.0[part..].iter().all(|part| *part == Part::Any)
    }
}
