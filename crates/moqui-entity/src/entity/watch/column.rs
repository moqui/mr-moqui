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

/// What is found out of a text once, before it is compared.
#[derive(Clone, Copy, Debug, Default)]
struct Shape {
    /// [`plain`], where that is asked for.
    plain: bool,
    /// Its length without the blanks at its end.
    trimmed: usize,
}

/// A value of a condition, made ready once for all the rows that are compared with it.
#[derive(Clone, Debug)]
pub(super) struct Asked {
    pub(super) value: Value,
    shape: Shape,
}

impl Asked {
    pub(super) fn of(value: Value) -> Self {
        let shape = match &value {
            Value::String(text) => Shape {
                plain: plain(text),
                trimmed: trimmed(text),
            },
            _ => Shape::default(),
        };
        Self { value, shape }
    }
}

/// A value of a row, made ready for all that it is compared with in one test.
#[derive(Clone, Copy)]
pub(super) struct Given<'a> {
    value: &'a Value,
    shape: Shape,
}

impl Given<'_> {
    /// The bytes that comparing it with `asked` walks over: those of texts of one length alone.
    pub(super) fn walk_to(&self, asked: &Asked) -> usize {
        match (self.value, &asked.value) {
            (Value::String(row), Value::String(text))
                if row.len() == text.len() || self.shape.trimmed == asked.shape.trimmed =>
            {
                row.len()
            }
            _ => 0,
        }
    }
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

    /// The bytes that [`Self::given`] walks over.
    pub(super) fn walk(&self, row: &Value, fold: bool) -> usize {
        match row {
            Value::String(text) if self.is_loose(fold) || text.ends_with(' ') => text.len(),
            _ => 0,
        }
    }

    /// The value `row` as a write has it, for [`Self::order`] with the same `fold`.
    pub(super) fn given<'a>(&self, row: &'a Value, fold: bool) -> Given<'a> {
        let shape = match row {
            Value::String(text) => Shape {
                plain: self.is_loose(fold) && plain(text),
                trimmed: trimmed(text),
            },
            _ => Shape::default(),
        };
        Given { value: row, shape }
    }

    /// Whether texts may be equal that are not the same bytes.
    fn is_loose(&self, fold: bool) -> bool {
        fold || !self.rules.exact
    }

    /// How `row`, a value as a write has it, may stand to `asked`, one of a condition; neither is null. With `fold` both
    /// are taken in upper case, where the column is text.
    pub(super) fn order(&self, given: Given<'_>, asked: &Asked, fold: bool) -> Orders {
        match (self.kind, given.value, &asked.value) {
            (Kind::Text, Value::String(row), Value::String(text)) => {
                self.text_order((row, given.shape), (text, asked.shape), fold)
            }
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

    /// [`Self::order`] of the values of two fields of a row, whose columns may be of two types: with blanks at the end of one
    /// the texts are held to be equal by some and not by others.
    pub(super) fn order_of_fields(&self, left: &Value, right: &Value, fold: bool) -> Orders {
        if let (Value::String(left), Value::String(right)) = (left, right) {
            let has_blanks = left.ends_with(' ') || right.ends_with(' ');
            if has_blanks && left.trim_end_matches(' ') == right.trim_end_matches(' ') {
                return Orders::ANY;
            }
        }
        self.order(self.given(left, fold), &Asked::of(right.clone()), fold)
    }

    /// Which of two texts comes first is the collation's to say, so unequal ones may stand either way. Each comes with its
    /// shape, so that texts of two lengths are told apart by those.
    fn text_order(&self, (row, given): (&str, Shape), (asked, wanted): (&str, Shape), fold: bool) -> Orders {
        let (is_loose, is_plain) = (self.is_loose(fold), given.plain && wanted.plain);
        // the upper case of some letters is of another length here than there (ß)
        if fold && !is_plain {
            return Orders::ANY;
        }
        // that of a column of a fixed length has no blanks at its end
        let has_blanks = given.trimmed < row.len() || wanted.trimmed < asked.len();
        let is_sure = !(fold && has_blanks);
        if is_sure && row == asked {
            return Orders::EQUAL;
        }
        if is_loose && !is_plain {
            return Orders::ANY;
        }
        if is_sure && is_loose && row.eq_ignore_ascii_case(asked) {
            return Orders::EQUAL;
        }
        // blanks at the end count in some column types and collations, and not in others
        let (row, asked) = (&row[..given.trimmed], &asked[..wanted.trimmed]);
        let same = if is_loose {
            row.eq_ignore_ascii_case(asked)
        } else {
            row == asked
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
                    let mut upper = [0; 64];
                    for part in text.as_bytes().chunks(upper.len()) {
                        let upper = &mut upper[..part.len()];
                        upper.copy_from_slice(part);
                        upper.make_ascii_uppercase();
                        hasher.write(upper);
                    }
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
    /// refuse and others convert, and where finding out takes too long.
    pub(super) fn like(&self, row: &Value, pattern: &Pattern, fold: bool) -> Option<(bool, bool)> {
        let (Kind::Text, Value::String(row)) = (self.kind, row) else {
            return None;
        };
        if self.rules.exact_like && !fold {
            let matched = pattern.matches(row, false)?;
            return Some((matched, !matched));
        }
        if !plain(row) || !pattern.plain {
            return None;
        }
        // without regard to case where the condition says so; else as the collation has it
        let loose = pattern.matches(row, true)?;
        // a column of a fixed length loses the blanks at its end in upper case
        if fold && row.ends_with(' ') && pattern.matches(row.trim_end_matches(' '), true)? != loose {
            return None;
        }
        let exact = if fold { loose } else { pattern.matches(row, false)? };
        Some((loose, !exact))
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

    /// Whether its values are times that now is before or after.
    pub(super) fn is_time(&self) -> bool {
        matches!(self.kind, Kind::Stamp | Kind::Date)
    }

    /// Whether its values are compared here: not those of an encrypted field, bytes or a document.
    pub(super) fn is_compared(&self) -> bool {
        self.kind != Kind::Other
    }

    pub(super) fn is_stamp(&self) -> bool {
        self.kind == Kind::Stamp
    }
}

/// A text every collation compares alike but for its case and the blanks at its end.
fn plain(text: &str) -> bool {
    // by parts and each to its end, which many bytes at once can be looked at for
    let is_plain = |part: &[u8]| part.iter().fold(true, |all, byte| all & (b' '..=b'~').contains(byte));
    text.as_bytes().chunks(64).all(is_plain)
}

/// The length of `text` without the blanks at its end.
fn trimmed(text: &str) -> usize {
    text.trim_end_matches(' ').len()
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

/// A text between two `%` of a pattern.
#[derive(Clone, Debug)]
struct Piece {
    text: Box<str>,
    /// The same for a comparison without regard to case.
    lower: Box<str>,
    /// Its `_` stand for any character.
    ones: bool,
}

/// What a piece with a `_` in it may cost to look for: the characters of the row's text by those of its own.
const ONES: usize = 4_096;

impl Piece {
    fn of(text: &str, ones: bool) -> Self {
        Self {
            text: Box::from(text),
            lower: text.to_ascii_lowercase().into_boxed_str(),
            ones: ones && text.contains('_'),
        }
    }

    fn text(&self, loose: bool) -> &str {
        if loose {
            &self.lower
        } else {
            &self.text
        }
    }

    /// What follows it in `text`, which begins with it. None when it does not.
    fn begins<'a>(&self, text: &'a str, loose: bool) -> Option<&'a str> {
        let own = self.text(loose);
        if !self.ones {
            return text.strip_prefix(own);
        }
        let mut left = text.chars();
        own.chars()
            .all(|wanted| left.next().is_some_and(|one| wanted == '_' || wanted == one))
            .then_some(left.as_str())
    }

    /// Whether `text` ends with it.
    fn ends(&self, text: &str, loose: bool) -> bool {
        if !self.ones {
            return text.ends_with(self.text(loose));
        }
        let more = text.chars().count().checked_sub(self.text.chars().count());
        let from = more.and_then(|more| text.char_indices().map(|(at, _)| at).nth(more));
        from.is_some_and(|from| self.begins(&text[from..], loose).is_some_and(str::is_empty))
    }

    /// What follows it in `text` where it is first; none within where it is not in it, and none at all where looking takes
    /// too long.
    fn find<'a>(&self, text: &'a str, loose: bool) -> Option<Option<&'a str>> {
        let own = self.text(loose);
        if !self.ones {
            return Some(text.find(own).map(|at| &text[at + own.len()..]));
        }
        if text.len().saturating_mul(own.len()) > ONES {
            return None;
        }
        Some(text.char_indices().find_map(|(at, _)| self.begins(&text[at..], loose)))
    }
}

/// The pattern of a `LIKE`: the texts between its `%`, of which a row has the first at its beginning, the last at its end
/// and the others between, each looked for after the one before. So the time it takes grows with the length of the texts and
/// not with their product.
#[derive(Clone, Debug)]
pub(super) struct Pattern {
    /// One for a pattern with no `%`. Those between the first and the last are not empty.
    pieces: Vec<Piece>,
    plain: bool,
    /// The bytes of the pieces.
    len: usize,
    /// One of them has a `_`.
    has_ones: bool,
}

impl Pattern {
    /// The pattern `text` as it is written in SQL. None for one that databases read apart: with a backslash, or a class.
    pub(super) fn written(text: &str) -> Option<Self> {
        if text.contains(['\\', '[']) {
            return None;
        }
        let last = text.matches('%').count();
        let pieces = text.split('%').enumerate();
        // two `%` with nothing between them are one
        let told = pieces.filter(|(at, piece)| *at == 0 || *at == last || !piece.is_empty());
        Some(Self::of(
            told.map(|(_, piece)| Piece::of(piece, true)).collect(),
            plain(text),
        ))
    }

    fn of(pieces: Vec<Piece>, plain: bool) -> Self {
        Self {
            plain,
            len: pieces.iter().map(|piece| piece.text.len()).sum(),
            has_ones: pieces.iter().any(|piece| piece.ones),
            pieces,
        }
    }

    /// The text `text` at the beginning, or with `anywhere` at any place.
    pub(super) fn with_text(text: &str, anywhere: bool) -> Self {
        let mut pieces = Vec::with_capacity(3);
        pieces.extend(anywhere.then(|| Piece::of("", false)));
        pieces.push(Piece::of(text, false));
        pieces.push(Piece::of("", false));
        Self::of(pieces, plain(text))
    }

    /// Whether `text` matches; none when finding out takes too long.
    fn matches(&self, text: &str, loose: bool) -> Option<bool> {
        let lower;
        let text = if loose {
            lower = text.to_ascii_lowercase();
            &lower
        } else {
            text
        };
        let (first, others) = self.pieces.split_first()?;
        let Some(mut left) = first.begins(text, loose) else {
            return Some(false);
        };
        let Some((last, between)) = others.split_last() else {
            return Some(left.is_empty());
        };
        for piece in between {
            match piece.find(left, loose)? {
                Some(rest) => left = rest,
                None => return Some(false),
            }
        }
        Some(last.ends(left, loose))
    }

    /// The bytes that looking for it in a text of `row` bytes walks over, about, and how many texts are looked for.
    pub(super) fn walk(&self, row: usize) -> (usize, usize) {
        // one with a `_` is tried at each place of the text, a character at a time
        let tried = if self.has_ones { ONES } else { 0 };
        // the text is read for its letters and made one of small ones, and looked through in both
        (3 * row + self.len + tried, self.pieces.len())
    }

    pub(super) fn bytes(&self) -> usize {
        self.pieces.capacity() * std::mem::size_of::<Piece>() + 2 * self.len
    }
}
