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
//! The three answers, for values and for hashes, and that the database says the same where one is certain.

use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};
use moqui_db::sql::{CompareOp, Condition, Exists};
use moqui_lib::object::Value;

use super::super::column::Column;
use super::super::facet::node;
use super::super::times::{at, Times, Unsure};
use super::{Answer, Cell, Cells, Judging, Moment, Node};
use crate::entity::EntityFacade;
use crate::testing;

const KIND: &str = "moqui.test.AnswerRow";

/// A facade with one entity that has a field of each type that is compared.
fn open() -> EntityFacade {
    let id = format!("moqui-answer-{}-{:?}", std::process::id(), std::thread::current().id());
    let dir = std::env::temp_dir().join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("AnswerEntities.xml"),
        r#"<entities><entity entity-name="AnswerRow" package="moqui.test">
            <field name="rowId" type="id" is-pk="true"/><field name="ownerId" type="id"/>
            <field name="label" type="text-medium"/><field name="count" type="number-integer"/>
            <field name="amount" type="currency-amount"/><field name="rate" type="number-float"/>
            <field name="fromDate" type="date-time"/><field name="day" type="date"/>
            <field name="secret" type="text-medium" encrypt="true"/><field name="more" type="json"/>
        </entity></entities>"#,
    )
    .unwrap();
    let facade = testing::open_groups_with_components("logging", std::slice::from_ref(&dir));
    std::fs::remove_dir_all(&dir).unwrap();
    facade
}

fn text(value: &str) -> Value {
    Value::string(value)
}

fn number(value: &str) -> Value {
    Value::Decimal(value.parse().unwrap())
}

fn time(value: &str) -> Value {
    Value::Timestamp(value.parse().unwrap())
}

/// A row as a write has it: what is not named is not known.
#[derive(Clone, Default)]
struct Row(BTreeMap<&'static str, Value>);

impl Row {
    fn of(values: &[(&'static str, Value)]) -> Self {
        Self(values.iter().cloned().collect())
    }
}

impl Cells for Row {
    fn cell(&self, field: &str, _joined: bool) -> Cell<'_> {
        self.0.get(field).map_or(Cell::Unknown, Cell::Value)
    }
}

/// The same by hashes alone, one that has none left out.
struct Hashed(BTreeMap<String, u64>);

impl Hashed {
    fn of(facade: &EntityFacade, row: &Row) -> Self {
        let key = facade.watches().hash_key().unwrap();
        let hash = |(name, value): (&&'static str, &Value)| {
            let column = facade.with_entity(KIND, |entity, dialect, model| {
                Ok(Column::of(key, entity, name, dialect, model))
            });
            Some(((*name).to_string(), column.unwrap()?.hash(value)?))
        };
        Self(row.0.iter().filter_map(hash).collect())
    }
}

impl Cells for Hashed {
    fn cell(&self, field: &str, _joined: bool) -> Cell<'_> {
        self.0.get(field).map_or(Cell::Unknown, |hash| Cell::Hash(*hash))
    }
}

fn answer(node: &Node, row: &dyn Cells) -> Answer {
    judge_since(node, row, Timestamp::UNIX_EPOCH)
}

fn judge_since(node: &Node, row: &dyn Cells, since: Timestamp) -> Answer {
    let judging = Judging::new(1_000_000);
    let moment = Moment {
        since,
        judging: &judging,
    };
    node.judge(row, moment).answer()
}

/// Checks each condition on `row`, by its values and by their hashes.
fn check(facade: &EntityFacade, row: &Row, cases: &[(Condition, Answer, Answer)]) {
    let hashed = Hashed::of(facade, row);
    for (condition, by_value, by_hash) in cases {
        let node = node(facade, KIND, condition);
        assert_eq!(answer(&node, row), *by_value, "by value: {condition:?}");
        assert_eq!(answer(&node, &hashed), *by_hash, "by hash: {condition:?}");
    }
}

use Answer::{No, Perhaps, Yes};

#[test]
fn an_equality_is_told_by_values_and_by_hashes() {
    let facade = open();
    let row = Row::of(&[
        ("rowId", text("R1")),
        ("ownerId", text("O1")),
        ("label", Value::Null),
        ("count", Value::I64(5)),
        ("amount", number("10.50")),
    ]);
    let equals = Condition::equals;
    let is_in = |field: &str, values: &[Value]| Condition::is_in(field, values.to_vec());
    check(
        &facade,
        &row,
        &[
            (equals("ownerId", text("O1")), Yes, Yes),
            (equals("ownerId", text("o1")), No, No),
            // a number for a text column is its text
            (equals("ownerId", Value::I64(1)), No, No),
            (Condition::not_equals("ownerId", text("O1")), No, No),
            (Condition::not_equals("ownerId", text("O2")), Yes, Yes),
            // of another scale, or given as text
            (equals("amount", number("10.5")), Yes, Yes),
            (equals("amount", text("10.5000")), Yes, Yes),
            (equals("count", number("5.0")), Yes, Yes),
            // finer than its column, so no row has it: hashes are not made of such a value
            (equals("count", number("5.5")), No, Perhaps),
            (is_in("ownerId", &[text("O2"), text("O1")]), Yes, Yes),
            (is_in("ownerId", &[text("O2"), text("O3")]), No, No),
            // with a null among them a row that has none of the others is neither in nor out
            (is_in("ownerId", &[text("O2"), Value::Null]), No, No),
            (
                Condition::Not(Box::new(is_in("ownerId", &[text("O2"), Value::Null]))),
                No,
                No,
            ),
            (is_in("ownerId", &[]), No, No),
            (Condition::not_in("ownerId", Vec::new()), Yes, Yes),
            (Condition::not_in("label", Vec::new()), Yes, Yes),
            (Condition::not_in("ownerId", vec![text("O2")]), Yes, Yes),
            // a comparison with null is a test for it
            (equals("label", Value::Null), Yes, Yes),
            (Condition::not_equals("label", Value::Null), No, No),
            (Condition::is_null("ownerId"), No, No),
            (Condition::is_not_null("ownerId"), Yes, Yes),
            // and a field with no value meets neither a comparison nor its opposite
            (equals("label", text("x")), No, No),
            (Condition::not_equals("label", text("x")), No, No),
            (Condition::Not(Box::new(equals("label", text("x")))), No, No),
            // a field the write does not have
            (
                equals("day", Value::Date("2026-01-01".parse().unwrap())),
                Perhaps,
                Perhaps,
            ),
            (Condition::is_null("day"), Perhaps, Perhaps),
        ],
    );
}

#[test]
fn what_hashes_do_not_say_is_perhaps() {
    let facade = open();
    let row = Row::of(&[
        ("label", text("Red 50% off")),
        ("ownerId", text("O1")),
        ("count", Value::I64(5)),
        ("amount", number("10.5")),
        ("fromDate", time("2026-05-01T10:00:00.123456Z")),
        ("day", Value::Date("2026-05-01".parse().unwrap())),
    ]);
    let contains = |value: &str| Condition::Contains("label".into(), text(value));
    let like = |value: &str| Condition::Like("label".into(), text(value));
    let any_case = |inner: Condition| Condition::IgnoreCase(Box::new(inner));
    check(
        &facade,
        &row,
        &[
            (Condition::greater("count", Value::I64(4)), Yes, Perhaps),
            (Condition::greater("count", Value::I64(5)), No, No),
            (Condition::greater_equal("count", Value::I64(5)), Yes, Yes),
            (Condition::less("amount", number("10.50")), No, No),
            (Condition::less("amount", number("10.51")), Yes, Perhaps),
            (Condition::between("count", Value::I64(5), Value::I64(9)), Yes, Perhaps),
            (Condition::between("count", Value::I64(6), Value::I64(9)), No, Perhaps),
            // null at one end: not between when the other end says so, else neither
            (
                Condition::NotBetween("count".into(), Value::I64(6), Value::Null),
                Yes,
                Perhaps,
            ),
            (
                Condition::NotBetween("count".into(), Value::I64(1), Value::Null),
                No,
                Perhaps,
            ),
            // which of two texts comes first is the collation's to say
            (Condition::greater("label", text("Blue")), Perhaps, Perhaps),
            (contains("50% off"), Yes, Perhaps),
            (contains("50x off"), No, Perhaps),
            (contains("red"), No, Perhaps),
            (any_case(contains("RED")), Yes, Perhaps),
            (any_case(contains("blue")), No, Perhaps),
            (any_case(Condition::equals("ownerId", text("o1"))), Yes, Perhaps),
            (Condition::Begins("label".into(), text("Red 5")), Yes, Perhaps),
            (Condition::Begins("label".into(), text("ed")), No, Perhaps),
            (like("Red%o_f"), Yes, Perhaps),
            (like("Red%o_"), No, Perhaps),
            (Condition::NotLike("label".into(), text("%off")), No, Perhaps),
            // read apart by databases
            (like(r"Red 50\% off"), Perhaps, Perhaps),
            (
                Condition::less("fromDate", time("2026-05-01T10:00:00.123457Z")),
                Yes,
                Perhaps,
            ),
            // as the column rounds it
            (
                Condition::equals("fromDate", time("2026-05-01T10:00:00.123456400Z")),
                Yes,
                Yes,
            ),
            (
                Condition::equals("day", Value::Date("2026-05-02".parse().unwrap())),
                No,
                No,
            ),
            (
                Condition::CompareFields("label".into(), CompareOp::Equals, "ownerId".into()),
                No,
                Perhaps,
            ),
        ],
    );
}

#[test]
fn what_only_the_database_can_say_is_perhaps_under_a_not_too() {
    let facade = open();
    let row = Row::of(&[
        ("ownerId", text("O1")),
        ("label", text("Größe")),
        ("amount", number("1.23456")),
        ("rate", Value::F64(0.1)),
        ("secret", text("x")),
        ("fromDate", Value::Null),
    ]);
    let exists = |field: &str| {
        let keys = vec![(field.into(), "rowId".to_string())];
        let condition = Condition::equals("ownerId", text("O1"));
        Condition::Exists(Box::new(Exists::new(facade.shared_model(), KIND, keys, condition)))
    };
    let unsure = [
        Condition::Where("ROW_ID IS NULL".to_string()),
        Condition::FullText("label".into(), text("red")),
        Condition::Bound("ownerId".into(), CompareOp::Equals),
        Condition::equals("secret", text("x")),
        Condition::equals("more.color", text("red")),
        Condition::equals("noSuchField", text("red")),
        Condition::equals("rate", Value::F64(0.1)),
        // the column rounds the amount
        Condition::equals("amount", number("1.2346")),
        Condition::IgnoreCase(Box::new(Condition::equals("label", text("GRÖSSE")))),
        exists("ownerId"),
        Condition::equals("day", Value::Null),
    ];
    for condition in unsure {
        for condition in [condition.clone(), Condition::Not(Box::new(condition))] {
            assert_eq!(answer(&node(&facade, KIND, &condition), &row), Perhaps, "{condition:?}");
        }
    }
    // the record of no name is not there
    let of_none = node(&facade, KIND, &exists("fromDate"));
    assert_eq!(answer(&of_none, &row), No);

    // what is certain is certain beside it
    let certain = |id: &str| Condition::equals("ownerId", text(id));
    let sql = || Condition::Where("1 = 1".to_string());
    let of = |condition: Condition| answer(&node(&facade, KIND, &condition), &row);
    assert_eq!(of(Condition::And(vec![sql(), certain("O2")])), No);
    assert_eq!(of(Condition::And(vec![sql(), certain("O1")])), Perhaps);
    assert_eq!(of(Condition::Or(vec![sql(), certain("O1")])), Yes);
    assert_eq!(of(Condition::Or(vec![sql(), certain("O2")])), Perhaps);
    // nothing is written of an `And` of nothing, and an `Or` of nothing is false
    let nothing = || Condition::And(Vec::new());
    assert_eq!(of(nothing()), Yes);
    assert_eq!(of(Condition::Not(Box::new(nothing()))), No);
    assert_eq!(of(Condition::Or(Vec::new())), No);
    assert_eq!(of(Condition::Or(vec![nothing(), certain("O2")])), No);
}

/// In upper case some columns lose the blanks at the end of a value: what they decide is not certain, and all else is.
#[test]
fn a_blank_at_the_end_is_perhaps_without_regard_to_case() {
    let facade = open();
    let row = Row::of(&[("ownerId", text(" ")), ("label", text("Red "))]);
    let contains = |field: &str, value: &str| Condition::Contains(field.into(), text(value));
    let of = |condition: Condition| answer(&node(&facade, KIND, &condition), &row);
    let any_case = |inner: Condition| of(Condition::IgnoreCase(Box::new(inner)));
    assert_eq!(of(contains("ownerId", " ")), Yes);
    assert_eq!(any_case(contains("ownerId", " ")), Perhaps);
    assert_eq!(any_case(Condition::not_equals("ownerId", text(" "))), Perhaps);
    assert_eq!(any_case(contains("label", "red")), Yes);
    assert_eq!(any_case(contains("label", "red ")), Perhaps);
    assert_eq!(any_case(contains("label", "blue")), No);
}

#[test]
fn now_is_the_time_of_the_find_or_any_after_it() {
    let facade = open();
    let now = Timestamp::now();
    let before = now - SignedDuration::from_mins(10);
    let read = Condition::less_equal("fromDate", Value::Timestamp(before - SignedDuration::from_secs(1)));
    let times = Times::of(Vec::new(), before, before);
    let since = before - SignedDuration::from_mins(1);
    let marked = times.marked(&read, Unsure::Since);
    let until = |time: Timestamp| Condition::less_equal("fromDate", Value::Timestamp(time));
    assert_eq!(
        at(&marked, since, now),
        Condition::Or(vec![until(since), until(now)]),
        "asked again later it is another now"
    );
    let node = node(&facade, KIND, &marked);
    let of = |time: Timestamp| {
        let row = Row::of(&[("fromDate", Value::Timestamp(time))]);
        judge_since(&node, &row, before)
    };
    assert_eq!(of(before - SignedDuration::from_mins(5)), Yes);
    assert_eq!(of(now + SignedDuration::from_mins(5)), No);
    // begun since the page was read: one that reads it now has it
    assert_eq!(of(now - SignedDuration::from_mins(5)), Perhaps);
    // a time of the user's own is kept as it is
    let fixed = Condition::less_equal("fromDate", Value::Timestamp(before - SignedDuration::from_hours(5)));
    assert_eq!(times.marked(&fixed, Unsure::Since), fixed);
}

/// What a test costs is counted by the bytes it walks over: nothing for texts of two lengths, and for others about as many
/// steps as there are texts of 64 bytes in them. A pattern of nothing but `%` is one of two.
#[test]
fn a_comparison_costs_by_the_length_of_its_texts() {
    let facade = open();
    let long = "a".repeat(4_000);
    let row = Row::of(&[("label", text(&long)), ("ownerId", text(&long))]);
    let steps = |condition: Condition| {
        let node = node(&facade, KIND, &condition);
        let judging = Judging::new(1_000_000);
        let moment = Moment {
            since: Timestamp::UNIX_EPOCH,
            judging: &judging,
        };
        node.judge(&row, moment);
        1_000_000 - judging.steps()
    };
    let any_case = |inner: Condition| Condition::IgnoreCase(Box::new(inner));
    let near = text(&format!("{}b", &long[1..]));
    let short = || text("one");
    // by its hash in either case, which reads the row's text once
    assert!(steps(Condition::equals("label", short())) <= 2);
    assert!(steps(Condition::equals("label", near.clone())) >= 62);
    assert!(
        steps(any_case(Condition::equals("label", short()))) >= 62,
        "the row is looked through for its letters"
    );
    for of in [
        Condition::equals,
        Condition::not_equals,
        Condition::less,
        Condition::greater,
    ] {
        assert!(steps(any_case(of("label", near.clone()))) >= 124);
    }
    let others = |count: usize| Condition::is_in("label", vec![near.clone(); count]);
    assert!(steps(any_case(others(30))) >= 31 * 62);
    assert!(steps(others(30)) >= 62, "the text is hashed");
    let fields = Condition::CompareFields("label".into(), CompareOp::Equals, "ownerId".into());
    assert!(steps(fields) >= 124);
    let like = |pattern: &str| Condition::Like("label".into(), text(pattern));
    assert!(
        steps(like(&"a%".repeat(1_000))) >= 1_000,
        "each text between two is looked for"
    );
    assert!(steps(like(&"%".repeat(4_000))) < 400);
    let bytes = |pattern: &str| node(&facade, KIND, &like(pattern)).bytes();
    assert_eq!(bytes(&"%".repeat(4_000)), bytes("%"));
}

/// Every condition of a set on every row of another, as the function answers it and as the find does: a certain answer is
/// the database's. With no null among them, which the test's database compares as a value.
#[test]
fn a_certain_answer_is_what_a_find_says() {
    let facade = open();
    let texts = [text("A"), text("a"), text("AB"), text("B")];
    let counts = [Value::I64(1), Value::I64(2)];
    let mut rows = Vec::new();
    for label in &texts {
        for count in &counts {
            let id = text(&format!("R{}", rows.len()));
            let row = [("rowId", id), ("label", label.clone()), ("count", count.clone())];
            let mut value = facade.make_value(KIND).unwrap();
            for (name, one) in &row {
                value.set(*name, one.clone());
            }
            value.create(&facade).unwrap();
            rows.push(Row::of(&row));
        }
    }
    let label = |value: &str| Condition::equals("label", text(value));
    let count = |value: i64| Condition::greater("count", Value::I64(value));
    let mut conditions = vec![
        label("A"),
        Condition::not_equals("label", text("A")),
        Condition::is_in("label", vec![text("A"), text("B")]),
        Condition::not_in("label", vec![text("A"), text("B")]),
        Condition::is_null("label"),
        Condition::Begins("label".into(), text("A")),
        Condition::Contains("label".into(), text("B")),
        Condition::NotContains("label".into(), text("B")),
        Condition::between("count", Value::I64(1), Value::I64(1)),
        count(1),
        Condition::And(vec![label("A"), count(1)]),
        Condition::Or(vec![label("A"), count(1)]),
    ];
    conditions.extend(conditions.clone().into_iter().map(|one| Condition::Not(Box::new(one))));
    let mut certain = 0;
    for condition in &conditions {
        let node = node(&facade, KIND, condition);
        let found = facade.find(KIND).unwrap().condition(condition.clone()).list().unwrap();
        let found: Vec<&Value> = found.values().iter().filter_map(|row| row.get("rowId")).collect();
        for row in &rows {
            let is_found = found.contains(&&row.0["rowId"]);
            for answer in [answer(&node, row), answer(&node, &Hashed::of(&facade, row))] {
                assert!(answer != if is_found { No } else { Yes }, "{answer:?} of {condition:?}");
                certain += usize::from(answer != Perhaps);
            }
            assert_ne!(answer(&node, row), Perhaps, "the values say it: {condition:?}");
        }
    }
    assert!(certain > rows.len() * conditions.len(), "{certain}");
}

/// One list is found by any of its equalities, and by the one with the fewest others under it.
#[test]
fn the_equalities_of_a_condition_are_those_every_row_of_it_has() {
    let facade = open();
    let terms = |condition: Condition| {
        let mut out = Vec::new();
        node(&facade, KIND, &condition).terms(false, &mut out);
        out.iter()
            .map(|term| (Arc::clone(&term.field), term.hashes.len()))
            .collect::<Vec<_>>()
    };
    let owner = || Condition::equals("ownerId", text("O1"));
    let named = |name: &str, count: usize| (Arc::<str>::from(name), count);
    assert_eq!(terms(owner()), [named("ownerId", 1)]);
    let labels = Condition::is_in("label", vec![text("a"), text("b")]);
    let nothing = Condition::equals("day", Value::Null);
    assert_eq!(
        terms(Condition::And(vec![owner(), Condition::And(vec![labels, nothing])])),
        [named("ownerId", 1), named("label", 2), named("day", 1)]
    );
    assert!(terms(Condition::Or(vec![owner(), Condition::is_null("label")])).is_empty());
    assert!(terms(Condition::Not(Box::new(owner()))).is_empty());
    assert!(terms(Condition::greater("count", Value::I64(1))).is_empty());
    assert!(terms(Condition::IgnoreCase(Box::new(owner()))).is_empty());
}
