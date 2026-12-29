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

//! The checks of `type="json"` fields (docs/data/Custom-Fields.md) on a real database, one set for all: the embedded
//! Postgres, MySQL and MariaDB (`moqui-host`'s `json_fields` tests) and the browser's SQLite (`moqui-browser`). The
//! entities are `moqui.test.TestCustom` and `TestCustomLocked`, whose tables the caller makes with [`ENTITIES`].

use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use moqui_lib::object::{basic_convert, to_plain_string, Value, ValueMap};

use crate::entity::cache::condition_matches;
use crate::entity::{Condition, EntityFacade, EntityValue};

pub const CUSTOM: &str = "moqui.test.TestCustom";
pub const LOCKED: &str = "moqui.test.TestCustomLocked";
const VIEW: &str = "moqui.test.TestCustomView";
const COUNT: &str = "moqui.test.TestCustomCount";
const AUDIT: &str = "moqui.entity.EntityAuditLog";
/// The entities whose tables the checks need, the custom field definitions a search form reads among them.
pub const ENTITIES: [&str; 9] = [
    CUSTOM,
    LOCKED,
    AUDIT,
    "moqui.entity.SequenceValueItem",
    "moqui.entity.CustomField",
    "moqui.entity.CustomFieldOption",
    "moqui.entity.CustomFieldScreen",
    "moqui.entity.CustomFieldRecordType",
    "moqui.entity.CustomFieldUserGroup",
];

/// Names no find, write or index takes as a key.
pub const HOSTILE: [&str; 12] = [
    "customFields.",
    "customFields.Severity",
    "customFields.sev_x",
    "customFields.a.b",
    "customFields.a b",
    "customFields.a'",
    "customFields.a') = '' OR 1=1 --",
    "customFields.a\"; DROP TABLE TEST_CUSTOM; --",
    "customFields.$[*]",
    "customFields.severity:text",
    "customFields.severity:number-decimal) OR (1=1",
    "customFields.a12345678901234567890123456789012345678901234567890123456789x",
];

fn text(value: &str) -> Value {
    Value::string(value)
}

fn as_type(value: &str, java_type: &str) -> Value {
    basic_convert(&text(value), java_type).value
}

fn decimal(value: &str) -> Value {
    as_type(value, "BigDecimal")
}

fn list(items: &[&str]) -> Value {
    Value::List(items.iter().map(|item| text(item)).collect())
}

fn map(entries: &[(&str, Value)]) -> Value {
    Value::Map(
        entries
            .iter()
            .map(|(key, value)| ((*key).to_string(), value.clone()))
            .collect::<ValueMap>(),
    )
}

fn value_of(facade: &EntityFacade, entity: &str, id: &str, fields: Option<Value>) -> EntityValue {
    let mut value = facade.make_value(entity).unwrap();
    value.set("testId", text(id));
    if let Some(fields) = fields {
        value.set("customFields", fields);
    }
    value
}

/// Define `keys` of `entity` as custom fields, each `(key, fieldTypeEnumId)`, for the paths that take no other.
pub fn define(facade: &EntityFacade, entity: &str, keys: &[(&str, &str)]) {
    for (key, type_id) in keys {
        let mut field = facade.make_value("moqui.entity.CustomField").unwrap();
        let id = format!("{}.{key}", entity.rsplit('.').next().unwrap_or(entity));
        for (name, value) in [
            ("customFieldId", id.as_str()),
            ("entityName", entity),
            ("fieldKey", key),
            ("fieldTypeEnumId", type_id),
        ] {
            field.set(name, text(value));
        }
        field.create(facade).unwrap();
    }
}

/// A `TestCustom` record `LIMITED` with the fields `open`, which everyone sees, and `shut`, which is limited to a group.
/// For the test of a path that shows records or takes values: it always shows [`OPEN_VALUE`], and [`SHUT_VALUE`] only to
/// those of [`VIEWERS`] who see it, which are made too, and never with no user.
pub fn limited_record(facade: &EntityFacade) {
    define(facade, CUSTOM, &[("open", "CftText"), ("shut", "CftText")]);
    let mut field = facade
        .find("moqui.entity.CustomField")
        .unwrap()
        .eq("customFieldId", text("TestCustom.shut"))
        .one()
        .unwrap()
        .unwrap();
    field.set("limitToGroups", text("Y"));
    field.update(facade).unwrap();
    let mut group = facade.make_value("moqui.entity.CustomFieldUserGroup").unwrap();
    group.set("customFieldId", text("TestCustom.shut"));
    group.set("userGroupId", text(MEMBERS));
    group.set("mayChange", text("Y"));
    group.create(facade).unwrap();
    for (user, group) in [("member", MEMBERS), ("admin", ADMINISTRATORS)] {
        join(facade, user, group);
    }
    let mut permission = facade.make_value("moqui.security.UserGroupPermission").unwrap();
    for (name, value) in [
        ("userGroupPermissionId", ADMINISTRATORS),
        ("userGroupId", ADMINISTRATORS),
        ("userPermissionId", crate::entity::custom_fields::ADMIN_PERMISSION),
    ] {
        permission.set(name, text(value));
    }
    permission.set("fromDate", crate::hooks::stamp_value(0));
    permission.create(facade).unwrap();
    let mut record = facade.make_value(CUSTOM).unwrap();
    record.set("testId", text("LIMITED"));
    let values = [("open", OPEN_VALUE), ("shut", SHUT_VALUE)];
    record.set(
        "customFields",
        Value::Map(
            values
                .map(|(key, value)| (key.into(), text(value)))
                .into_iter()
                .collect(),
        ),
    );
    record.create(facade).unwrap();
}

/// Who reads the [`limited_record`]: each user's ID, whether they see `shut` and whether they change it. A member of its
/// group does both, and an administrator of the custom fields (`CUSTOM_FIELD_ADMIN`) outside the group sees it alone.
pub const VIEWERS: [(&str, bool, bool); 3] = [
    ("outsider", false, false),
    ("member", true, true),
    ("admin", true, false),
];
/// The group that sees and changes `shut` of the [`limited_record`].
pub const MEMBERS: &str = "CF_MEMBERS";
/// A group with the permission to administer the custom fields, made with the [`limited_record`].
pub const ADMINISTRATORS: &str = "CF_ADMINISTRATORS";

/// Put `user` in `group`, for a test whose user has an ID of its own.
pub fn join(facade: &EntityFacade, user: &str, group: &str) {
    let mut member = facade.make_value("moqui.security.UserGroupMember").unwrap();
    member.set("userGroupId", text(group));
    member.set("userId", text(user));
    member.set("fromDate", crate::hooks::stamp_value(0));
    member.create(facade).unwrap();
}

/// The value of [`limited_record`] everyone sees.
pub const OPEN_VALUE: &str = "value-for-all";
/// The value of [`limited_record`] few see.
pub const SHUT_VALUE: &str = "value-for-few";

fn read(facade: &EntityFacade, entity: &str, id: &str) -> EntityValue {
    facade
        .find(entity)
        .unwrap()
        .eq("testId", text(id))
        .one()
        .unwrap()
        .unwrap()
}

/// The document of the stored row.
fn document(facade: &EntityFacade, entity: &str, id: &str) -> Value {
    read(facade, entity, id)
        .get("customFields")
        .cloned()
        .unwrap_or(Value::Null)
}

fn ids(rows: &crate::entity::EntityList) -> Vec<String> {
    rows.iter()
        .map(|row| row.get("testId").map(to_plain_string).unwrap_or_default())
        .collect()
}

fn found(facade: &EntityFacade, entity: &str, condition: Condition) -> String {
    ids(&facade
        .find(entity)
        .unwrap()
        .condition(condition)
        .order_by("testId", false)
        .list()
        .unwrap())
    .concat()
}

/// The audit rows of `id`, oldest first: `field: old > new`.
fn audits(facade: &EntityFacade, id: &str) -> Vec<String> {
    let rows = facade
        .find(AUDIT)
        .unwrap()
        .eq("pkPrimaryValue", text(id))
        .order_by("auditHistorySeqId", false)
        .list()
        .unwrap();
    let cell = |row: &EntityValue, name: &str| row.get(name).map(to_plain_string).unwrap_or_default();
    rows.iter()
        .map(|row| {
            format!(
                "{}: {} > {}",
                cell(row, "changedFieldName"),
                cell(row, "oldValueText"),
                cell(row, "newValueText")
            )
        })
        .collect()
}

/// Rows `A` to `F`, one with no custom field, and what each find of them answers. Each condition is also judged on the
/// rows in memory, as the entity cache and a transaction's held rows are: the answers are the same.
pub fn check_finds(facade: &EntityFacade) {
    let stamp = |value: &str| as_type(value, "Timestamp");
    let long = "long ".repeat(80);
    // the same first 255 characters
    let ends = |end: &str| text(&format!("{}{end}", "n".repeat(255)));
    let odd = "a'b\"c\\d%_[é";
    let rows = [
        (
            "A",
            Some(map(&[
                ("severity", text("high")),
                ("weight", decimal("5.50")),
                ("count", Value::I32(3)),
                ("tags", list(&["red", "green"])),
                ("due", as_type("2026-12-20", "Date")),
                ("at", stamp("2026-12-20T10:00:00.5Z")),
                ("done", Value::Bool(true)),
                ("ends", ends("b")),
            ])),
        ),
        (
            "B",
            Some(map(&[
                ("severity", text("low")),
                ("weight", decimal("10")),
                ("count", Value::I64(12)),
                ("tags", text("red")),
                ("due", text("2026-12-05")),
                ("none", Value::Null),
                ("empty", text("")),
                ("ends", ends("a")),
            ])),
        ),
        (
            "C",
            Some(map(&[
                ("severity", text("High")),
                ("weight", text("abc")),
                ("count", Value::I64(-2)),
                ("ends", ends("")),
                ("odd", text("2026-12-31")),
            ])),
        ),
        ("D", None),
        (
            "E",
            Some(map(&[
                ("severity", text(odd)),
                ("weight", decimal("0.1")),
                ("tags", list(&["blue", odd])),
                ("note", text(&long)),
                ("odd", text("1.2.3")),
            ])),
        ),
        (
            "F",
            Some(map(&[
                ("severity", text("high")),
                ("weight", decimal("-7.25")),
                ("at", stamp("2026-12-20T09:59:59.999Z")),
                ("done", Value::Bool(false)),
                ("odd", text("-7\n")),
            ])),
        ),
    ];
    for (id, fields) in rows {
        value_of(facade, CUSTOM, id, fields).create(facade).unwrap();
    }
    // stored in one form, a key without a value not at all
    assert_eq!(
        document(facade, CUSTOM, "A"),
        map(&[
            ("severity", text("high")),
            ("weight", text("5.5")),
            ("count", Value::I64(3)),
            ("tags", list(&["red", "green"])),
            ("due", text("2026-12-20")),
            ("at", text("2026-12-20T10:00:00.500Z")),
            ("done", text("Y")),
            ("ends", ends("b")),
        ])
    );
    let Value::Map(second) = document(facade, CUSTOM, "B") else {
        panic!("a map")
    };
    assert!(
        !second.contains_key("none") && !second.contains_key("empty"),
        "{second:?}"
    );
    assert_eq!(document(facade, CUSTOM, "D"), Value::Null);

    let severity = "customFields.severity";
    let weight = "customFields.weight:number-decimal";
    let count = "customFields.count:number-integer";
    let tags = "customFields.tags";
    let end = "customFields.ends";
    let checks = [
        (Condition::equals(severity, text("high")), "AF"),
        (Condition::equals(severity, text(odd)), "E"),
        (Condition::equals(severity, text("' OR '1'='1")), ""),
        (Condition::equals(severity, text("{\"a\": 1}")), ""),
        (Condition::not_equals(severity, text("high")), "BCE"),
        (Condition::ignore_case(Condition::equals(severity, text("HIGH"))), "ACF"),
        (Condition::is_in(severity, vec![text("low"), text("High")]), "BC"),
        (Condition::not_in(severity, vec![text("low"), text("High")]), "AEF"),
        (Condition::is_null(severity), "D"),
        (Condition::is_not_null(severity), "ABCEF"),
        (Condition::is_null("customFields.none"), "ABCDEF"),
        (Condition::equals(severity, Value::Null), "D"),
        // a row without the value is neither equal nor not, as in SQL
        (Condition::negate(Condition::equals(severity, text("high"))), "BCE"),
        (Condition::negate(Condition::is_in(tags, vec![text("green")])), "BE"),
        (Condition::negate(Condition::not_equals(severity, text("high"))), "AF"),
        (Condition::negate(Condition::begins(severity, text("hi"))), "BCE"),
        (
            Condition::negate(Condition::or(vec![
                Condition::equals(severity, text("low")),
                Condition::greater(weight, decimal("0")),
            ])),
            "F",
        ),
        (Condition::contains(severity, text("%_")), "E"),
        (Condition::begins(severity, text("hi")), "AF"),
        (Condition::ignore_case(Condition::begins(severity, text("HI"))), "ACF"),
        (Condition::like(severity, text("%g%")), "ACF"),
        // upper and lower case sort as the database's collation has them
        (Condition::less(severity, text("i")), "ACEF"),
        (Condition::greater_equal(severity, text("i")), "B"),
        // a long text is compared whole
        (Condition::equals("customFields.note", text(&long)), "E"),
        (Condition::equals("customFields.note", text(&long[..398])), ""),
        // a list has each of its values, a single value itself
        (Condition::equals(tags, text("red")), "AB"),
        (Condition::equals(tags, text(odd)), "E"),
        (Condition::not_equals(tags, text("red")), "E"),
        (Condition::is_in(tags, vec![text("green"), text("blue")]), "AE"),
        (Condition::not_in(tags, vec![text("green"), text("blue")]), "B"),
        (Condition::equals(tags, text("[")), ""),
        (Condition::ignore_case(Condition::equals(tags, text("RED"))), "AB"),
        (
            Condition::ignore_case(Condition::is_in(tags, vec![text("Green"), text(&odd.to_uppercase())])),
            "AE",
        ),
        (Condition::ignore_case(Condition::not_equals(tags, text("Red"))), "E"),
        // texts that are the same up to the characters an index has
        (Condition::less(end, ends("b")), "BC"),
        (Condition::less_equal(end, ends("a")), "BC"),
        (Condition::greater(end, ends("")), "AB"),
        (Condition::greater_equal(end, ends("b")), "A"),
        (Condition::between(end, ends("a"), ends("ab")), "B"),
        (Condition::not_between(end, text("a"), ends("a")), "A"),
        (Condition::ignore_case(Condition::greater(end, ends("A"))), "A"),
        (Condition::less(end, text("n")), ""),
        // numbers by amount, and text that is not one as no value
        (Condition::equals(weight, decimal("5.500")), "A"),
        (Condition::equals(weight, text("10.0")), "B"),
        (Condition::greater(weight, decimal("5.5")), "B"),
        (Condition::less(weight, decimal("5.5")), "EF"),
        (Condition::between(weight, decimal("0.1"), decimal("9.99")), "AE"),
        (Condition::not_between(weight, decimal("0.1"), decimal("9.99")), "BF"),
        (Condition::not_equals(weight, decimal("10")), "AEF"),
        (Condition::is_null(weight), "CD"),
        (Condition::is_null("customFields.odd:number-decimal"), "ABCDEF"),
        (Condition::equals(count, Value::I64(12)), "B"),
        (Condition::equals("customFields.count", text("12")), "B"),
        (Condition::greater(count, Value::I64(3)), "B"),
        (Condition::less(count, Value::I64(3)), "C"),
        // dates and date-times sort as their text
        (Condition::greater("customFields.due:date", text("2026-12-05")), "A"),
        (
            Condition::less_equal("customFields.due:date", as_type("2026-12-05", "Date")),
            "B",
        ),
        (
            Condition::less("customFields.at:date-time", stamp("2026-12-20T10:00:00Z")),
            "F",
        ),
        (
            Condition::greater_equal("customFields.at:date-time", stamp("2026-12-20T10:00:00.5Z")),
            "A",
        ),
        (Condition::equals("customFields.done", Value::Bool(true)), "A"),
        (Condition::equals("customFields.done", text("N")), "F"),
        (
            Condition::or(vec![
                Condition::equals(severity, text("low")),
                Condition::and(vec![
                    Condition::equals(tags, text("red")),
                    Condition::greater(weight, decimal("5")),
                ]),
            ]),
            "AB",
        ),
    ];
    let all = facade.find(CUSTOM).unwrap().order_by("testId", false).list().unwrap();
    for (condition, expected) in checks {
        assert_eq!(found(facade, CUSTOM, condition.clone()), expected, "{condition:?}");
        assert_eq!(
            found(facade, VIEW, condition.clone()),
            expected,
            "in a view {condition:?}"
        );
        let memory: String = all
            .iter()
            .filter(|row| condition_matches(&condition, row.fields()))
            .map(|row| to_plain_string(row.get("testId").unwrap()))
            .collect();
        assert_eq!(memory, expected, "in memory {condition:?}");
        let counted = facade
            .find(CUSTOM)
            .unwrap()
            .condition(condition.clone())
            .count()
            .unwrap();
        assert_eq!(counted, i64::try_from(expected.len()).unwrap(), "count {condition:?}");
    }

    // MySQL and MariaDB have no `NULLS LAST`: the rows without a value come first there, as for any field
    let nulls_last = facade
        .with_entity(CUSTOM, |_, dialect, _| Ok(!dialect.never_nulls))
        .unwrap();
    let ordered = |entity: &str, order: &str| {
        let mut find = facade.find(entity).unwrap();
        for part in order.split(',') {
            find = find.order_by_text(part);
        }
        ids(&find.list().unwrap()).concat()
    };
    for (order, expected, nulls_first) in [
        ("customFields.weight:number-decimal,testId", "FEABCD", "CDFEAB"),
        ("-customFields.weight:number-decimal,testId", "BAEFCD", "BAEFCD"),
        ("customFields.done,-testId", "FAEDCB", "EDCBFA"),
        ("customFields.at:date-time,testId", "FABCDE", "BCDEFA"),
        ("-customFields.count:number-integer,testId", "BACDEF", "BACDEF"),
    ] {
        let expected = if nulls_last { expected } else { nulls_first };
        assert_eq!(ordered(CUSTOM, order), expected, "{order}");
        assert_eq!(ordered(VIEW, order), expected, "in a view {order}");
    }
    assert_eq!(ordered(VIEW, "-weight,testId"), "BAEFCD");
    // MySQL and MariaDB order by the characters an index has
    if nulls_last {
        assert_eq!(ordered(CUSTOM, "-customFields.ends,testId"), "ABCDEF");
        assert_eq!(ordered(CUSTOM, "customFields.ends,testId"), "CBADEF");
    }
    // a name of the field that is no key is as any unknown name
    assert_eq!(ordered(CUSTOM, "customFields.a b,-testId"), "FEDCBA");

    // the keys a find selects, in their types
    let selected = facade
        .find(CUSTOM)
        .unwrap()
        .eq("testId", text("A"))
        .select_field("testId")
        .select_field("customFields.severity")
        .select_field("customFields.weight:number-decimal")
        .select_field("customFields.none")
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(selected.get("customFields.severity"), Some(&text("high")));
    assert_eq!(selected.get("customFields.weight"), Some(&decimal("5.5")));
    assert!(selected.get("customFields.none").is_none_or(Value::is_null));
    let viewed = facade
        .find(VIEW)
        .unwrap()
        .eq("weight", decimal("5.5"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(viewed.get("severity"), Some(&text("high")));
    assert_eq!(viewed.get("weight"), Some(&decimal("5.5")));
    assert_eq!(viewed.get("customFields"), Some(&document(facade, CUSTOM, "A")));

    let counts = facade.find(COUNT).unwrap().order_by_text("severity").list().unwrap();
    // ignoring case, where only the order of the two that differ by it is the database's to choose; a distinct find too,
    // but on Postgres, which takes no function in the order of one, of a field either
    let postgres = facade
        .with_entity(CUSTOM, |_, dialect, _| Ok(dialect.name == "postgres"))
        .unwrap();
    for (entity, key, distinct) in [
        (COUNT, "severity", false),
        (CUSTOM, "customFields.severity", true),
        (VIEW, "customFields.severity", true),
    ] {
        if distinct && postgres {
            continue;
        }
        let find = facade.find(entity).unwrap().distinct(distinct).select_field(key);
        let rows = find.order_by_text(&format!("^{key}")).list().unwrap();
        let upper: Vec<String> = rows
            .iter()
            .filter_map(|row| row.get(key).filter(|value| !value.is_null()))
            .map(|value| to_plain_string(value).to_lowercase())
            .collect();
        assert_eq!(upper[upper.len() - 3..], ["high", "high", "low"], "{entity}: {upper:?}");
    }
    let mut counts: Vec<String> = counts
        .iter()
        .map(|row| {
            let cell = |name: &str| row.get(name).map(to_plain_string).unwrap_or_default();
            let total = match row.get("weightTotal") {
                Some(value) if !value.is_null() => match basic_convert(value, "BigDecimal").value {
                    Value::Decimal(total) => total.normalize().to_string(),
                    other => panic!("{other:?}"),
                },
                _ => String::new(),
            };
            format!("{} {} {total}", cell("severity"), cell("testCount"))
        })
        .collect();
    counts.sort_unstable();
    assert_eq!(
        counts,
        [" 1 ", "High 1 ", &format!("{odd} 1 0.1"), "high 2 -1.75", "low 1 10"]
    );
}

/// A name that is not a key is refused before any SQL, or left out of it where any unknown name is.
pub fn check_hostile_names(facade: &EntityFacade) {
    let before = facade.find(CUSTOM).unwrap().count().unwrap();
    let rows = usize::try_from(before).unwrap();
    for name in HOSTILE {
        let find = || facade.find(CUSTOM).unwrap();
        find().condition(Condition::equals(name, text("x"))).list().unwrap_err();
        find()
            .condition(Condition::equals(name, text("x")))
            .count()
            .unwrap_err();
        assert_eq!(ids(&find().order_by(name, false).list().unwrap()).len(), rows);
        let named = find().select_field("testId").select_field(name).list().unwrap();
        assert!(named.iter().all(|row| row.fields().len() == 1), "{name}");
        facade.add_json_key_index(CUSTOM, name).unwrap_err();
        facade.drop_json_key_index(CUSTOM, name).unwrap_err();
        let key = name.trim_start_matches("customFields.");
        if !key.starts_with("severity") {
            value_of(facade, CUSTOM, "HOSTILE", Some(map(&[(key, text("x"))])))
                .create(facade)
                .unwrap_err();
            value_of(facade, CUSTOM, "A", Some(map(&[(key, Value::Null)])))
                .update(facade)
                .unwrap_err();
        }
    }
    // nor a value no key holds
    for value in [map(&[("a", Value::I64(1))]), Value::I64(1 << 54), Value::Bytes(vec![1])] {
        value_of(facade, CUSTOM, "HOSTILE", Some(map(&[("bad", value)])))
            .create(facade)
            .unwrap_err();
    }
    assert_eq!(facade.find(CUSTOM).unwrap().count().unwrap(), before);
    // the field as a whole has a value or none, and no other condition
    let whole = |condition: Condition| facade.find(CUSTOM).unwrap().condition(condition).list();
    whole(Condition::equals("customFields", text("x"))).unwrap_err();
    whole(Condition::contains("customFields", text("high"))).unwrap_err();
    whole(Condition::is_not_null("customFields")).unwrap();
}

/// An update changes the keys of its map and no other, in and out of a transaction's held writes, and each changed key
/// has its audit row.
pub fn check_writes(facade: &EntityFacade) {
    value_of(
        facade,
        CUSTOM,
        "W1",
        Some(map(&[("a", text("1")), ("b", text("2")), ("c", list(&["x", "y"]))])),
    )
    .create(facade)
    .unwrap();
    let value = value_of(
        facade,
        CUSTOM,
        "W1",
        Some(map(&[
            ("a", text("9")),
            ("b", Value::Null),
            ("d", decimal("1.10")),
            ("gone", Value::Null),
        ])),
    );
    value.update(facade).unwrap();
    let left = map(&[("a", text("9")), ("c", list(&["x", "y"])), ("d", text("1.1"))]);
    assert_eq!(document(facade, CUSTOM, "W1"), left);
    assert_eq!(
        audits(facade, "W1"),
        [
            "customFields.a:  > 1",
            "customFields.b:  > 2",
            "customFields.c:  > [\"x\",\"y\"]",
            "customFields.a: 1 > 9",
            "customFields.b: 2 > ",
            "customFields.d:  > 1.1",
        ]
    );
    // the same again changes nothing, and has no audit row
    value.update(facade).unwrap();
    assert_eq!(audits(facade, "W1").len(), 6);
    // the longest key and a long text
    let (key, long) = ("k".repeat(moqui_db::json_field::KEY_MAX), "long ".repeat(2000));
    value_of(facade, CUSTOM, "W5", Some(map(&[(&key, text(&long))])))
        .create(facade)
        .unwrap();
    assert_eq!(document(facade, CUSTOM, "W5"), map(&[(&key, text(&long))]));
    assert!(audits(facade, "W5")[0].starts_with(&format!("customFields.{key}:  > long long")));

    // a value that was read: a map set on it is merged, and the value holds the document
    let mut value = read(facade, CUSTOM, "W1");
    value.set("customFields", map(&[("a", Value::Null), ("e", text("new"))]));
    value.update(facade).unwrap();
    let left = map(&[("c", list(&["x", "y"])), ("d", text("1.1")), ("e", text("new"))]);
    assert_eq!(document(facade, CUSTOM, "W1"), left);
    // a null or empty map changes no key
    for nothing in [Value::Null, map(&[])] {
        value_of(facade, CUSTOM, "W1", Some(nothing.clone()))
            .update(facade)
            .unwrap();
        value_of(facade, CUSTOM, "W1", Some(nothing))
            .create_or_update(facade)
            .unwrap();
        assert_eq!(document(facade, CUSTOM, "W1"), left);
    }
    // an update of another field leaves the document
    let mut other = value_of(facade, CUSTOM, "W1", None);
    other.set("testMedium", text("other"));
    other.update(facade).unwrap();
    assert_eq!(document(facade, CUSTOM, "W1"), left);

    // create-or-update: of a row that is there a merge, of one that is not a create without the null keys
    value_of(
        facade,
        CUSTOM,
        "W1",
        Some(map(&[("c", Value::Null), ("e", text("newer"))])),
    )
    .create_or_update(facade)
    .unwrap();
    assert_eq!(
        document(facade, CUSTOM, "W1"),
        map(&[("d", text("1.1")), ("e", text("newer"))])
    );
    value_of(facade, CUSTOM, "W2", Some(map(&[("a", text("1")), ("b", Value::Null)])))
        .create_or_update(facade)
        .unwrap();
    assert_eq!(document(facade, CUSTOM, "W2"), map(&[("a", text("1"))]));
    // the last key removed leaves no document
    value_of(facade, CUSTOM, "W2", Some(map(&[("a", Value::Null)])))
        .update(facade)
        .unwrap();
    assert_eq!(document(facade, CUSTOM, "W2"), Value::Null);
    assert_eq!(found(facade, CUSTOM, Condition::is_not_null("customFields.a")), "");
    // a row that is not there is not updated
    value_of(facade, CUSTOM, "W9", Some(map(&[("a", text("1"))])))
        .update(facade)
        .unwrap_err();
    // the text of a JSON object is one, as a data file gives it
    value_of(facade, CUSTOM, "W2", Some(text(r#"{"a": "x", "n": 5, "d": 2.50}"#)))
        .update(facade)
        .unwrap();
    assert_eq!(
        document(facade, CUSTOM, "W2"),
        map(&[("a", text("x")), ("n", Value::I64(5)), ("d", text("2.5"))])
    );
    // a second json field, not audited
    let mut extra = value_of(facade, CUSTOM, "W2", None);
    extra.set("extraMap", map(&[("k", text("v"))]));
    extra.update(facade).unwrap();
    assert_eq!(
        read(facade, CUSTOM, "W2").get("extraMap"),
        Some(&map(&[("k", text("v"))]))
    );
    assert_eq!(found(facade, CUSTOM, Condition::equals("extraMap.k", text("v"))), "W2");
    assert!(!audits(facade, "W2").iter().any(|row| row.starts_with("extraMap")));

    // held writes: the transaction finds what it wrote, and the database gets it at the commit
    facade.begin(CUSTOM, None).unwrap();
    value_of(
        facade,
        CUSTOM,
        "W3",
        Some(map(&[("a", text("1")), ("n", decimal("3.5"))])),
    )
    .create(facade)
    .unwrap();
    value_of(facade, CUSTOM, "W3", Some(map(&[("a", Value::Null), ("b", text("2"))])))
        .update(facade)
        .unwrap();
    value_of(facade, CUSTOM, "W1", Some(map(&[("d", Value::Null), ("b", text("2"))])))
        .update(facade)
        .unwrap();
    value_of(
        facade,
        CUSTOM,
        "W1",
        Some(map(&[("d", decimal("7")), ("f", text("6"))])),
    )
    .update(facade)
    .unwrap();
    value_of(facade, CUSTOM, "W1", Some(map(&[("f", Value::Null), ("g", text("8"))])))
        .create_or_update(facade)
        .unwrap();
    let check = |when: &str| {
        assert_eq!(
            document(facade, CUSTOM, "W3"),
            map(&[("n", text("3.5")), ("b", text("2"))]),
            "{when}"
        );
        assert_eq!(
            document(facade, CUSTOM, "W1"),
            map(&[
                ("e", text("newer")),
                ("b", text("2")),
                ("d", text("7")),
                ("g", text("8"))
            ]),
            "{when}"
        );
        for entity in [CUSTOM, VIEW] {
            assert_eq!(
                found(facade, entity, Condition::equals("customFields.b", text("2"))),
                "W1W3",
                "{when}"
            );
            assert_eq!(
                found(facade, entity, Condition::equals("customFields.f", text("6"))),
                "",
                "{when}"
            );
            let above = Condition::greater("customFields.n:number-decimal", decimal("3"));
            assert_eq!(found(facade, entity, above), "W2W3", "{when}");
        }
    };
    check("held");
    facade.commit(CUSTOM).unwrap();
    check("committed");
    let log = audits(facade, "W1");
    assert_eq!(
        log[log.len() - 6..],
        [
            "customFields.d: 1.1 > ",
            "customFields.b:  > 2",
            "customFields.d:  > 7",
            "customFields.f:  > 6",
            "customFields.f: 6 > ",
            "customFields.g:  > 8",
        ]
    );

    // the optimistic lock refuses a second change of the same read, whatever its keys
    value_of(facade, LOCKED, "L1", Some(map(&[("a", text("1"))])))
        .create(facade)
        .unwrap();
    let (mut first, mut second) = (read(facade, LOCKED, "L1"), read(facade, LOCKED, "L1"));
    first.set("customFields", map(&[("b", text("2"))]));
    first.update(facade).unwrap();
    second.set("customFields", map(&[("c", text("3"))]));
    second.update(facade).unwrap_err();
    assert_eq!(
        document(facade, LOCKED, "L1"),
        map(&[("a", text("1")), ("b", text("2"))])
    );

    // a delete logs each key it removes
    value_of(facade, CUSTOM, "W3", None).delete(facade).unwrap();
    let log = audits(facade, "W3");
    let mut last: Vec<&str> = log[log.len() - 2..].iter().map(String::as_str).collect();
    last.sort_unstable();
    assert_eq!(last, ["customFields.b: 2 > ", "customFields.n: 3.5 > "]);
}

/// A key given as null is removed whatever the value given it knows of the row, and a value holds what it can know.
pub fn check_removals(facade: &EntityFacade) {
    let made = |id: &str| {
        let fields = map(&[("a", text("1")), ("b", text("2")), ("c", text("3"))]);
        value_of(facade, CUSTOM, id, Some(fields)).create(facade).unwrap();
    };
    let left = |id: &str, expected: &[(&str, &str)], what: &str| {
        let expected: Vec<(&str, Value)> = expected.iter().map(|(key, value)| (*key, text(value))).collect();
        assert_eq!(document(facade, CUSTOM, id), map(&expected), "{what}");
    };
    let removal = |key: &str| map(&[(key, Value::Null)]);
    // each way to write, in and out of a transaction's held writes
    type Write = fn(EntityValue, &EntityFacade) -> Result<(), moqui_lib::error::Error>;
    let writes: [(&str, Write); 2] = [
        ("update", |value, facade| value.update(facade)),
        ("create-or-update", |value, facade| value.create_or_update(facade)),
    ];
    for (at, (what, write)) in writes.into_iter().enumerate() {
        for held in [false, true] {
            let id = format!("N{at}{held}");
            made(&id);
            if held {
                facade.begin(CUSTOM, None).unwrap();
            }
            // a value that was made with some keys, written, and given others
            let mut value = value_of(facade, CUSTOM, &id, Some(map(&[("a", text("9"))])));
            value.update(facade).unwrap();
            value.set("customFields", removal("b"));
            assert!(value.is_modified() && value.is_field_modified("customFields"));
            write(value, facade).unwrap();
            left(&id, &[("a", "9"), ("c", "3")], what);
            // one read without the field
            let find = facade.find(CUSTOM).unwrap().eq("testId", text(&id));
            let mut value = find.select_field("testId").one().unwrap().unwrap();
            value.set("customFields", removal("c"));
            write(value, facade).unwrap();
            left(&id, &[("a", "9")], what);
            if held {
                facade.commit(CUSTOM).unwrap();
                left(&id, &[("a", "9")], what);
            }
        }
    }

    // a key removed once is not removed again by a later write of the same value
    made("N9");
    let mut value = read(facade, CUSTOM, "N9");
    value.set("customFields", removal("a"));
    value.update(facade).unwrap();
    let mut other = read(facade, CUSTOM, "N9");
    other.set("customFields", map(&[("a", text("again"))]));
    other.update(facade).unwrap();
    value.set("customFields", map(&[("b", text("5"))]));
    value.update(facade).unwrap();
    left("N9", &[("a", "again"), ("b", "5"), ("c", "3")], "written twice");
    // the field given as null changes no key, and the value goes on holding them
    let mut value = read(facade, CUSTOM, "N9");
    for nothing in [Value::Null, text(""), map(&[])] {
        value.set("customFields", nothing);
        assert_eq!(value.get("customFields"), Some(&document(facade, CUSTOM, "N9")));
        assert!(!value.is_modified());
    }
    value.update(facade).unwrap();
    left("N9", &[("a", "again"), ("b", "5"), ("c", "3")], "given null");
}

/// A key written with its type is stored under the plain key in the type's one form, and found again by it.
pub fn check_typed_writes(facade: &EntityFacade) {
    let at = as_type("2026-12-20T10:00:00.5Z", "Timestamp");
    // as a script gives a date-time
    let millis = text(&to_plain_string(&at));
    let given = map(&[
        ("weight:number-decimal", text("2.50")),
        ("count:number-integer", text("4")),
        ("seen:date-time", millis),
        ("due:date", text("2026-12-20")),
        ("done:text-indicator", Value::Bool(true)),
        ("tags:id", list(&["x", "y"])),
        ("plain", text("2.50")),
    ]);
    let mut value = value_of(facade, CUSTOM, "T1", Some(given));
    let stored = map(&[
        ("weight", text("2.5")),
        ("count", Value::I64(4)),
        ("seen", text("2026-12-20T10:00:00.500Z")),
        ("due", text("2026-12-20")),
        ("done", text("Y")),
        ("tags", list(&["x", "y"])),
        ("plain", text("2.50")),
    ]);
    assert_eq!(value.get("customFields"), Some(&stored));
    value.create(facade).unwrap();
    assert_eq!(document(facade, CUSTOM, "T1"), stored);
    for condition in [
        Condition::equals("customFields.weight:number-decimal", text("2.500")),
        Condition::equals("customFields.count:number-integer", Value::I64(4)),
        Condition::equals("customFields.seen:date-time", at),
        Condition::equals("customFields.due:date", as_type("2026-12-20", "Date")),
    ] {
        let condition = Condition::and(vec![condition, Condition::equals("testId", text("T1"))]);
        assert_eq!(found(facade, CUSTOM, condition.clone()), "T1", "{condition:?}");
    }
    // another spelling of the same is no change; the audit names the plain key
    let logged = audits(facade, "T1").len();
    value.set("customFields", map(&[("weight:number-decimal", decimal("2.500"))]));
    assert!(!value.is_modified());
    value.set("customFields", map(&[("weight:number-decimal", text("3.0"))]));
    value.update(facade).unwrap();
    assert_eq!(audits(facade, "T1")[logged..], ["customFields.weight: 2.5 > 3"]);
    value.set("customFields", map(&[("weight:number-decimal", Value::Null)]));
    value.update(facade).unwrap();
    assert_eq!(audits(facade, "T1")[logged + 1..], ["customFields.weight: 3 > "]);
    // what is not of the type changes nothing, and the error names the key and the type
    let kept = document(facade, CUSTOM, "T1");
    for (key, bad) in [
        ("weight:number-decimal", text("abc")),
        ("count:number-integer", text("2.5")),
        ("count:number-integer", Value::I64((1 << 53) + 1)),
        ("seen:date-time", text("soon")),
        ("due:date", list(&["2026-12-20"])),
    ] {
        let mut value = read(facade, CUSTOM, "T1");
        value.set("customFields", map(&[(key, bad.clone()), ("plain", text("lost"))]));
        let err = value.update(facade).unwrap_err();
        let (name, type_name) = key.split_once(':').unwrap();
        let named = err.message().contains(&format!("customFields.{name}")) && err.message().contains(type_name);
        assert!(named, "{key} {bad:?}: {err}");
        assert_eq!(document(facade, CUSTOM, "T1"), kept);
    }
    let twice = map(&[("weight", text("1")), ("weight:number-decimal", text("1"))]);
    value_of(facade, CUSTOM, "T1", Some(twice)).update(facade).unwrap_err();
}

/// A cached list a write may change is read again, whatever kind of condition of a key it was found by.
pub fn check_cached_lists(facade: &EntityFacade) {
    let weight = "customFields.weight:number-decimal";
    let id = || Condition::begins("testId", text("K"));
    let cached = |condition: &Condition| {
        let find = facade
            .find(CUSTOM)
            .unwrap()
            .condition(id())
            .condition(condition.clone());
        ids(&find.order_by("testId", false).use_cache(true).list().unwrap()).concat()
    };
    for (row, fields) in [
        ("K1", map(&[("mark", text("low")), ("weight", decimal("1"))])),
        ("K2", map(&[("mark", text("High")), ("weight", decimal("5"))])),
    ] {
        value_of(facade, CUSTOM, row, Some(fields)).create(facade).unwrap();
    }
    let steps = [
        (Condition::equals("customFields.mark", text("high")), "", "K1", "K1K2"),
        (
            Condition::not_equals("customFields.mark", text("high")),
            "K1K2",
            "K2",
            "",
        ),
        (Condition::greater("customFields.mark", text("i")), "K1", "", ""),
        (Condition::begins("customFields.mark", text("hi")), "", "K1", "K1K2"),
        (Condition::equals(weight, text("9.0")), "", "K1", "K1K2"),
        (Condition::greater(weight, decimal("4")), "K2", "K1K2", "K1K2"),
    ];
    for (condition, first, _, _) in &steps {
        assert_eq!(cached(condition), *first, "{condition:?}");
    }
    for (at, row) in ["K1", "K2"].into_iter().enumerate() {
        let fields = map(&[("mark", text("high")), ("weight", decimal("9"))]);
        value_of(facade, CUSTOM, row, Some(fields)).update(facade).unwrap();
        for (condition, _, second, third) in &steps {
            let expected = if at == 0 { second } else { third };
            assert_eq!(cached(condition), *expected, "after {row} {condition:?}");
        }
    }
}

/// Transactions that change different keys of one row at once all keep their change, and each logs the old value of its
/// own key.
pub fn check_concurrent_writes(facade: &EntityFacade) {
    const WRITERS: usize = 4;
    const ROUNDS: usize = 5;
    value_of(facade, CUSTOM, "R1", None).create(facade).unwrap();
    let start = Arc::new(Barrier::new(WRITERS));
    // a writer that fails goes on with its rounds, so that the others do not wait for it
    let failed = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for writer in 0..WRITERS {
            let (facade, start, failed) = (facade.clone(), Arc::clone(&start), &failed);
            scope.spawn(move || {
                let key = format!("k{writer}");
                for round in 0..ROUNDS {
                    start.wait();
                    facade.begin(CUSTOM, None).unwrap();
                    let mut value = read(&facade, CUSTOM, "R1");
                    // each has read the row before any changes it
                    start.wait();
                    value.set("customFields", map(&[(&key, Value::string(round.to_string()))]));
                    let written = value.update(&facade);
                    let ended = match &written {
                        Ok(()) => facade.commit(CUSTOM),
                        Err(_) => facade.rollback(CUSTOM),
                    };
                    if let Err(err) = written.and(ended) {
                        failed.lock().unwrap().push(format!("{key} {round}: {}", err.message()));
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    assert!(failed.is_empty(), "{failed:#?}");
    let last = (ROUNDS - 1).to_string();
    let Value::Map(document) = document(facade, CUSTOM, "R1") else {
        panic!("a map")
    };
    assert_eq!(document.len(), WRITERS, "{document:?}");
    assert!(
        document.values().all(|value| *value == Value::string(&last)),
        "{document:?}"
    );
    let log = audits(facade, "R1");
    for writer in 0..WRITERS {
        let name = format!("customFields.k{writer}: ");
        let mut own: Vec<&str> = log.iter().filter_map(|row| row.strip_prefix(&name)).collect();
        own.sort_unstable();
        assert_eq!(own, [" > 0", "0 > 1", "1 > 2", "2 > 3", "3 > 4"], "{log:?}");
    }
}

/// Two transactions that write the same key of a row one after the other: the last is kept, and neither undoes the
/// other's other keys.
pub fn check_same_key(facade: &EntityFacade) {
    value_of(facade, CUSTOM, "S1", Some(map(&[("k", text("0"))])))
        .create(facade)
        .unwrap();
    let (read_both, first_done) = (Barrier::new(2), Barrier::new(2));
    let write = |name: &str, last: bool| {
        facade.begin(CUSTOM, None).unwrap();
        let mut value = read(facade, CUSTOM, "S1");
        read_both.wait();
        if last {
            first_done.wait();
        }
        value.set("customFields", map(&[("k", text(name)), (name, text("own"))]));
        value.update(facade).unwrap();
        facade.commit(CUSTOM).unwrap();
        if !last {
            first_done.wait();
        }
    };
    std::thread::scope(|scope| {
        scope.spawn(|| write("first", false));
        scope.spawn(|| write("second", true));
    });
    assert_eq!(
        document(facade, CUSTOM, "S1"),
        map(&[("k", text("second")), ("first", text("own")), ("second", text("own"))])
    );
    assert!(audits(facade, "S1").contains(&"customFields.k: first > second".to_string()));
}

/// A number or a yes/no value given for a text field is compared as its text, and the same find or write given a text
/// after it still finds only that text: MySQL compares a prepared statement's column as numbers once a number was bound
/// to it, where every text that is no number is 0.
pub fn check_numbers_for_text(facade: &EntityFacade) {
    let row = |id: &str, medium: &str| {
        let mut value = value_of(facade, CUSTOM, id, None);
        value.set("testMedium", text(medium));
        value
    };
    for (id, medium) in [("100001", "100001"), ("NX", "true"), ("NY", "y")] {
        row(id, medium).create(facade).unwrap();
    }
    let number = Value::I64(100_001);
    let one = |entity: &str, id: Value| -> Vec<String> {
        let found = facade
            .find(entity)
            .unwrap()
            .eq("testId", id)
            .use_cache(false)
            .one()
            .unwrap();
        found
            .iter()
            .map(|row| to_plain_string(row.get("testId").unwrap()))
            .collect()
    };
    for entity in [CUSTOM, VIEW] {
        assert_eq!(one(entity, number.clone()), ["100001"], "{entity}");
        assert_eq!(one(entity, text("NY")), ["NY"], "{entity}");
        // each shape of a condition: first with the number, then with a text
        type Shape = fn(&str, Value) -> Condition;
        let shapes: [(&str, Shape); 4] = [
            ("equals", |field, value| Condition::equals(field, value)),
            ("in", |field, value| {
                Condition::is_in(field, vec![value, Value::string("-")])
            }),
            ("between", |field, value| {
                Condition::between(field, value.clone(), value)
            }),
            ("like", |field, value| Condition::like(field, value)),
        ];
        for (name, shape) in shapes {
            for (given, expected) in [(&number, "100001"), (&Value::Bool(true), "NX"), (&text("y"), "NY")] {
                let rows = found(facade, entity, shape("testMedium", given.clone()));
                assert_eq!(rows, expected, "{entity} {name} {given:?}");
            }
        }
    }
    // a write by the key, and a held row found by a number
    facade.begin(CUSTOM, None).unwrap();
    let mut value = row("100001", "7");
    value.set("testId", number.clone());
    value.update(facade).unwrap();
    assert_eq!(
        found(facade, CUSTOM, Condition::equals("testMedium", Value::I32(7))),
        "100001"
    );
    facade.commit(CUSTOM).unwrap();
    row("NY", "8").update(facade).unwrap();
    let medium = |id: &str| to_plain_string(read(facade, CUSTOM, id).get("testMedium").unwrap());
    assert_eq!(
        ["100001", "NX", "NY"].map(medium),
        ["7", "true", "8"],
        "each write changed its own row"
    );
    let before = facade.find(CUSTOM).unwrap().count().unwrap();
    value.delete(facade).unwrap();
    row("NX", "").delete(facade).unwrap();
    assert_eq!(facade.find(CUSTOM).unwrap().count().unwrap(), before - 2);
    let gone = facade.find(CUSTOM).unwrap().eq("testMedium", Value::I32(8));
    assert_eq!(gone.delete_all().unwrap(), 1);
}

/// The index of a key made by several callers at once: each is told it is there, it is, and no one undoes another's
/// work. `ready` tells how many usable indexes of the table have a name that starts with what it is given.
pub fn check_index_races(facade: &EntityFacade, ready: &dyn Fn(&str) -> i64) {
    const CALLERS: usize = 3;
    for round in 0..4 {
        let key = format!("customFields.race{round}");
        let start = Barrier::new(CALLERS);
        let made: Vec<bool> = std::thread::scope(|scope| {
            let calls: Vec<_> = (0..CALLERS)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        facade.add_json_key_index(CUSTOM, &key).unwrap()
                    })
                })
                .collect();
            calls.into_iter().map(|call| call.join().unwrap()).collect()
        });
        assert_eq!(made, [true; CALLERS], "round {round}");
        assert_eq!(ready(&format!("jk_race{round}")), 1, "round {round}");
        assert!(facade.drop_json_key_index(CUSTOM, &key).unwrap());
        assert_eq!(ready(&format!("jk_race{round}")), 0, "round {round}");
    }
}

/// What a value holds as its fields are set, and what it then writes.
pub fn check_set_values(facade: &EntityFacade) {
    let create = |id: &str, fields: &[(&str, Value)]| {
        value_of(facade, CUSTOM, id, Some(map(fields))).create(facade).unwrap();
    };
    create("SV1", &[("a", text("1")), ("b", text("2"))]);
    create("SV2", &[("a", text("9")), ("c", text("3"))]);
    // a value that names another row than it was read as gives that row all it holds, not what was set alone
    let mut moved = read(facade, CUSTOM, "SV1");
    moved.set("testId", text("SV2"));
    moved.set("customFields", map(&[("b", text("5"))]));
    moved.update(facade).unwrap();
    let all = map(&[("a", text("1")), ("b", text("5")), ("c", text("3"))]);
    assert_eq!(document(facade, CUSTOM, "SV2"), all);
    assert_eq!(
        document(facade, CUSTOM, "SV1"),
        map(&[("a", text("1")), ("b", text("2"))])
    );

    check_same_key_set(facade);

    // a map set after a document's text is merged with it
    let mut made = value_of(facade, CUSTOM, "SV3", None);
    made.set("customFields", text(r#"{"a": "1", "b": "2"}"#));
    made.set("customFields", map(&[("b", Value::Null), ("c", text("3"))]));
    made.create(facade).unwrap();
    assert_eq!(
        document(facade, CUSTOM, "SV3"),
        map(&[("a", text("1")), ("c", text("3"))])
    );

    // a field that is no json field holds a map as it is given, on a value made and on one read
    let given = map(&[("flag", Value::Bool(true)), ("note", text(""))]);
    let stored = || facade.find(CUSTOM).unwrap().eq("testId", text("SV3"));
    let streamed = stored().iterator().unwrap().next_value().unwrap().unwrap();
    for mut value in [
        value_of(facade, CUSTOM, "SV3", None),
        stored().one().unwrap().unwrap(),
        streamed,
    ] {
        value.set("testMedium", given.clone());
        assert_eq!(value.get("testMedium"), Some(&given));
        value.set("customFields", map(&[("d:number-decimal", text("1.50"))]));
        let Some(Value::Map(held)) = value.get("customFields") else {
            panic!("no document: {value:?}");
        };
        assert_eq!(held.get("d"), Some(&text("1.5")), "{held:?}");
    }
}

/// A value given its own key again, as a map of a form's or a service's fields has it, gives its row only the keys it was
/// set to: what another update changed or removed since the read stays so.
fn check_same_key_set(facade: &EntityFacade) {
    let first = map(&[("a", text("1")), ("b", text("2")), ("gone", text("x"))]);
    type Set = fn(&mut EntityValue);
    let forms: [(&str, Set); 4] = [
        ("the same id", |value| value.set("testId", text("77"))),
        ("the id as a number", |value| value.set("testId", Value::I64(77))),
        ("changed and set back", |value| {
            value.set("testId", text("78"));
            value.set("testId", Value::I64(77));
        }),
        ("the id last", |value| {
            value.set("customFields", map(&[("b", text("3"))]));
            value.set("testId", text("77"));
        }),
    ];
    for (form, set) in forms {
        for create_or_update in [false, true] {
            value_of(facade, CUSTOM, "77", Some(first.clone()))
                .create(facade)
                .unwrap();
            let mut mine = read(facade, CUSTOM, "77");
            let mut other = read(facade, CUSTOM, "77");
            other.set(
                "customFields",
                map(&[("a", text("9")), ("gone", Value::Null), ("c", text("new"))]),
            );
            other.set("testMedium", text("theirs"));
            other.update(facade).unwrap();
            set(&mut mine);
            mine.set("customFields", map(&[("b", text("3"))]));
            if create_or_update {
                mine.create_or_update(facade).unwrap();
            } else {
                mine.update(facade).unwrap();
            }
            let both = map(&[("a", text("9")), ("b", text("3")), ("c", text("new"))]);
            assert_eq!(document(facade, CUSTOM, "77"), both, "{form}, {create_or_update}");
            let stored = read(facade, CUSTOM, "77");
            assert_eq!(
                stored.get("testMedium"),
                Some(&text("theirs")),
                "{form}, {create_or_update}"
            );
            stored.delete(facade).unwrap();
        }
    }
}

/// An index is not changed with a transaction open, joined or suspended: the change would wait for the caller's own.
pub fn check_index_in_transaction(facade: &EntityFacade) {
    let key = "customFields.within";
    let tx = facade.default_transactions().unwrap();
    let refused = |change: Result<bool, Error>| {
        let err = change.unwrap_err();
        assert!(err.message().contains("a transaction open"), "{err}");
    };
    tx.begin(None).unwrap();
    facade.find(CUSTOM).unwrap().list().unwrap();
    refused(facade.add_json_key_index(CUSTOM, key));
    refused(facade.drop_json_key_index(CUSTOM, key));
    tx.suspend().unwrap();
    refused(facade.add_json_key_index(CUSTOM, key));
    tx.resume().unwrap();
    tx.commit().unwrap();
    assert!(facade.add_json_key_index(CUSTOM, key).unwrap());
    assert!(facade.drop_json_key_index(CUSTOM, key).unwrap());
}

/// While an index waits for a transaction that has read the table, the finds of other sessions go on: none waits longer
/// than one try of the index does. The transaction is open for `held`. The index is made once it ends.
pub fn check_index_wait(facade: &EntityFacade, held: Duration) {
    let key = "customFields.waiting";
    let read = Barrier::new(2);
    let (made, longest, finds) = std::thread::scope(|scope| {
        scope.spawn(|| {
            let tx = facade.default_transactions().unwrap();
            tx.begin(None).unwrap();
            facade.find(CUSTOM).unwrap().list().unwrap();
            read.wait();
            std::thread::sleep(held);
            tx.commit().unwrap();
        });
        read.wait();
        let began = Instant::now();
        let add = scope.spawn(move || (facade.add_json_key_index(CUSTOM, key).unwrap(), began.elapsed()));
        let mut longest = Duration::ZERO;
        let mut finds = 0;
        while !add.is_finished() {
            let start = Instant::now();
            facade.find(CUSTOM).unwrap().list().unwrap();
            longest = longest.max(start.elapsed());
            finds += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        let (made, took) = add.join().unwrap();
        assert!(took + Duration::from_millis(200) > held, "it did not wait: {took:?}");
        (made, longest, finds)
    });
    assert!(made);
    assert!(
        longest < Duration::from_secs(3),
        "a find waited {longest:?}, of {finds}"
    );
    assert!(facade.drop_json_key_index(CUSTOM, key).unwrap());
}

/// The index of a key made, made again, and dropped: finds answer the same with and without it.
pub fn check_key_indexes(facade: &EntityFacade) {
    let keys = [
        "customFields.severity",
        "customFields.weight:number-decimal",
        "customFields.due:date",
    ];
    for change in [true, false] {
        for key in keys {
            for _ in 0..2 {
                let done = if change {
                    facade.add_json_key_index(CUSTOM, key)
                } else {
                    facade.drop_json_key_index(CUSTOM, key)
                };
                assert!(done.unwrap(), "{key}");
            }
        }
        let weight = "customFields.weight:number-decimal";
        assert_eq!(found(facade, CUSTOM, Condition::greater(weight, decimal("5.5"))), "B");
        assert_eq!(
            found(facade, CUSTOM, Condition::equals("customFields.severity", text("low"))),
            "B"
        );
        // a row is written with the index there
        value_of(
            facade,
            CUSTOM,
            "I1",
            Some(map(&[
                ("weight", decimal("99.5")),
                ("severity", text(&"s".repeat(900))),
            ])),
        )
        .create(facade)
        .unwrap();
        assert_eq!(found(facade, CUSTOM, Condition::greater(weight, decimal("99"))), "I1");
        value_of(facade, CUSTOM, "I1", None).delete(facade).unwrap();
        // the schema comparison, which does not read SQLite's catalog, leaves the index and its column out
        let sqlite = facade
            .with_entity(CUSTOM, |_, dialect, _| Ok(dialect.name == "sqlite"))
            .unwrap();
        if sqlite {
            continue;
        }
        let diff = facade.meta().compare(&[CUSTOM]).unwrap();
        assert!(diff.errors.is_empty(), "{:?}", diff.errors);
        for table in &diff.tables {
            assert!(
                table.extra_columns.is_empty()
                    && table.extra_indexes.is_empty()
                    && table.missing_indexes.is_empty()
                    && table.changed_indexes.is_empty()
                    && table.column_types.is_empty(),
                "{table:?}"
            );
        }
    }
    assert!(facade.add_json_key_index(VIEW, keys[0]).is_err(), "a view has no index");
    assert!(facade.add_json_key_index(CUSTOM, "testMedium").is_err(), "not a key");
}
