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
//! The SQL of a json field and its keys on Postgres, MySQL 8, MySQL 5.7 (as MariaDB) and SQLite, and that a key or a
//! value given to break it does not.

use std::path::Path;

use moqui_lib::node::MNode;
use moqui_lib::object::Value;

use super::*;
use crate::dialect::{Dialect, Dialects};
use crate::json_field::JsonKey;
use crate::model::EntityModel;

const DATABASES: [&str; 4] = ["postgres", "mysql8", "mysql", "sqlite"];

fn load(entities: &str) -> (EntityModel, Dialects) {
    let conf = MNode::parse_file(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/conf/MoquiDefaultConf.xml"),
    )
    .unwrap();
    let document = MNode::parse_text("json", entities).unwrap();
    (
        EntityModel::load(&conf, &[document]).unwrap(),
        Dialects::load(&conf).unwrap(),
    )
}

fn model() -> (EntityModel, Dialects) {
    let (model, dialects) = load(
        r#"<entities><entity entity-name="Task" package="test" custom-fields="true" no-update-stamp="true">
            <field name="taskId" type="id" is-pk="true"/><field name="name" type="text-medium"/></entity>
        <entity entity-name="Party" package="test" no-update-stamp="true">
            <field name="taskId" type="id" is-pk="true"/><field name="extra" type="json"/></entity>
        <view-entity entity-name="TaskParty" package="test">
            <member-entity entity-alias="T" entity-name="test.Task"/>
            <member-entity entity-alias="P" entity-name="test.Party" join-from-alias="T" join-optional="true">
                <key-map field-name="taskId"/></member-entity>
            <alias-all entity-alias="T"/>
            <alias entity-alias="T" name="customFields"/>
            <alias entity-alias="T" name="weight" field="customFields.weight" type="number-decimal"/>
            <alias entity-alias="P" name="extra"/>
        </view-entity>
        <view-entity entity-name="TaskWeight" package="test">
            <member-entity entity-alias="T" entity-name="test.Task"/>
            <alias entity-alias="T" name="severity" field="customFields.severity"/>
            <alias entity-alias="T" name="total" field="customFields.weight:number-decimal" function="sum"/>
        </view-entity></entities>"#,
    );
    assert!(model.problems().is_empty(), "{:?}", model.problems());
    (model, dialects)
}

fn text(value: &str) -> Value {
    Value::string(value)
}

fn field(name: &str) -> FieldRef {
    FieldRef::new(name)
}

/// The `WHERE` of a find of Task and what it binds.
fn condition(dialect: &Dialect, model: &EntityModel, condition: &Condition) -> (String, Vec<Value>) {
    let task = model.entity("test.Task").unwrap();
    let statement = select(task, dialect, &[], Some(condition), &[], LimitOffset::default()).unwrap();
    let (_, sql) = statement.sql.split_once(" WHERE ").unwrap();
    (sql.to_string(), statement.params)
}

/// The expressions of the text key `severity` and the decimal key `weight` on a database: the value's text, and the
/// ordered form each of a range, an order and the key's index has.
struct Expressions {
    text: &'static str,
    ordered: &'static str,
    number: String,
}

fn expected(database: &str) -> Expressions {
    match database {
        "postgres" => Expressions {
            text: r#"("custom_fields" ->> 'severity')"#,
            ordered: r#"left(("custom_fields" ->> 'severity'), 255)"#,
            number: r#"(CASE WHEN ("custom_fields" ->> 'weight') ~ '^-{0,1}[0-9]{1,40}([.][0-9]{1,40}){0,1}$' THEN ("custom_fields" ->> 'weight')::numeric END)"#.into(),
        },
        "sqlite" => Expressions {
            text: r#"CAST(json_extract("CUSTOM_FIELDS", '$.severity') AS TEXT)"#,
            ordered: r#"substr(CAST(json_extract("CUSTOM_FIELDS", '$.severity') AS TEXT), 1, 255)"#,
            number: "(CASE WHEN (W GLOB '[0-9]*' OR W GLOB '-[0-9]*') AND W GLOB '*[0-9]' AND W NOT GLOB \
                     '*[^-.0-9]*' AND W NOT GLOB '?*-*' AND W NOT GLOB '*.*.*' THEN CAST(W AS NUMERIC) END)"
                .replace("W ", r#"CAST(json_extract("CUSTOM_FIELDS", '$.weight') AS TEXT) "#),
        },
        _ => Expressions {
            text: "JSON_UNQUOTE(JSON_EXTRACT(`CUSTOM_FIELDS`, '$.severity'))",
            ordered: "(CAST(LEFT(JSON_UNQUOTE(JSON_EXTRACT(`CUSTOM_FIELDS`, '$.severity')), 255) AS CHAR(255) CHARACTER SET utf8mb4) COLLATE utf8mb4_bin)",
            number: "CAST(CASE WHEN W REGEXP '^-{0,1}[0-9]{1,35}([.][0-9]{1,30}){0,1}$' AND W NOT REGEXP '[^-.0-9]' \
                     THEN W END AS DECIMAL(65,30))"
                .replace("W ", "JSON_UNQUOTE(JSON_EXTRACT(`CUSTOM_FIELDS`, '$.weight')) "),
        },
    }
}

/// `SEVERITY`, `ORDERED` and `WEIGHT` of `sql` as the database's expressions.
fn written(database: &str, sql: &str) -> String {
    let expressions = expected(database);
    sql.replace("SEVERITY", expressions.text)
        .replace("ORDERED", expressions.ordered)
        .replace("WEIGHT", &expressions.number)
}

#[test]
fn a_json_field_has_the_type_each_database_has() {
    let (model, dialects) = model();
    let task = model.entity("test.Task").unwrap();
    for (database, column) in [
        ("postgres", r#""custom_fields" JSONB"#),
        ("mysql8", "`CUSTOM_FIELDS` JSON"),
        ("mysql", "`CUSTOM_FIELDS` JSON"),
        ("sqlite", r#""CUSTOM_FIELDS" TEXT"#),
        ("oracle", r#""CUSTOM_FIELDS" CLOB"#),
        ("mssql", r#""CUSTOM_FIELDS" TEXT"#),
        ("db2", r#""CUSTOM_FIELDS" CLOB"#),
    ] {
        let sql = create_table(task, &model, dialects.get(database).unwrap()).unwrap();
        assert!(sql.contains(&format!("{column}, ")), "{database}: {sql}");
    }
}

#[test]
fn each_comparison_of_a_key_has_one_form_on_a_database() {
    let (model, dialects) = model();
    let severity = || field("customFields.severity");
    let weight = || field("customFields.weight:number-decimal");
    // (comparison, what it binds off Postgres, SQL on Postgres, on MySQL, on SQLite)
    let mysql_has =
        "(ORDERED = ? OR (ORDERED >= '[' AND ORDERED < ']' AND (JSON_CONTAINS(`CUSTOM_FIELDS`, ?, '$.severity'))))";
    let sqlite_has = r#"(ORDERED = ? OR (ORDERED >= '[' AND ORDERED < ']' AND EXISTS (SELECT 1 FROM json_each("CUSTOM_FIELDS", '$.severity') AS listed WHERE listed.value IN (?))))"#;
    let postgres_has = r#"("custom_fields" @> CAST(? AS jsonb) OR "custom_fields" @> CAST(? AS jsonb))"#;
    let not = |has: &str| format!("(SEVERITY IS NOT NULL AND NOT {has})");
    let cases: Vec<(Condition, [String; 3])> = vec![
        (
            Condition::Equals(severity(), text("high")),
            [postgres_has.into(), mysql_has.into(), sqlite_has.into()],
        ),
        (
            Condition::NotEquals(severity(), text("high")),
            [not(postgres_has), not(mysql_has), not(sqlite_has)],
        ),
        (
            Condition::Greater(severity(), text("high")),
            ["ORDERED > ?".into(), "ORDERED > ?".into(), "ORDERED > ?".into()],
        ),
        (
            Condition::Contains(severity(), text("h%")),
            ["SEVERITY LIKE ? ESCAPE '!'"; 3].map(String::from),
        ),
        (
            Condition::Equals(severity(), Value::Null),
            ["SEVERITY IS NULL"; 3].map(String::from),
        ),
        (
            Condition::Equals(weight(), text("5.0")),
            [
                postgres_has.into(),
                "(WEIGHT = CAST(? AS DECIMAL(65,30)))".into(),
                "(WEIGHT = CAST(? AS NUMERIC))".into(),
            ],
        ),
        (
            Condition::Between(weight(), text("5.50"), Value::I64(7)),
            [
                "WEIGHT BETWEEN CAST(? AS NUMERIC) AND CAST(? AS NUMERIC)".into(),
                "WEIGHT BETWEEN CAST(? AS DECIMAL(65,30)) AND CAST(? AS DECIMAL(65,30))".into(),
                "WEIGHT BETWEEN CAST(? AS NUMERIC) AND CAST(? AS NUMERIC)".into(),
            ],
        ),
        (
            Condition::IgnoreCase(Box::new(Condition::Equals(severity(), text("High")))),
            [
                r#"(UPPER(SEVERITY) = ? OR (CASE WHEN jsonb_typeof("custom_fields" -> 'severity') = 'array' THEN CAST(LOWER(SEVERITY) AS jsonb) @> CAST(? AS jsonb) ELSE FALSE END))"#.into(),
                "(UPPER(SEVERITY) = ? OR (ORDERED >= '[' AND ORDERED < ']' AND (JSON_CONTAINS(LOWER(JSON_EXTRACT(`CUSTOM_FIELDS`, '$.severity')), ?))))".into(),
                r#"(UPPER(SEVERITY) = ? OR (ORDERED >= '[' AND ORDERED < ']' AND EXISTS (SELECT 1 FROM json_each("CUSTOM_FIELDS", '$.severity') AS listed WHERE LOWER(listed.value) IN (?))))"#.into(),
            ],
        ),
        // past the characters the ordered expression has, the whole text decides
        (
            Condition::Less(severity(), text(&"x".repeat(255))),
            ["(ORDERED <= ? AND (ORDERED <> ? OR SEVERITY < ?))"; 3].map(String::from),
        ),
        (
            Condition::NotBetween(severity(), text("a"), text(&"x".repeat(300))),
            ["(ORDERED < ? OR (ORDERED >= ? AND (ORDERED <> ? OR SEVERITY > ?)))"; 3].map(String::from),
        ),
    ];
    for database in DATABASES {
        let dialect = dialects.get(database).unwrap();
        for (given, forms) in &cases {
            let form = &forms[match database {
                "postgres" => 0,
                "sqlite" => 2,
                _ => 1,
            }];
            let (sql, _) = condition(dialect, &model, given);
            assert_eq!(sql, written(database, form), "{database} {given:?}");
        }
    }
}

/// A json field as a whole is a map: only whether it has a value is a condition of it.
#[test]
fn a_whole_json_field_is_not_compared() {
    let (model, dialects) = model();
    let task = model.entity("test.Task").unwrap();
    let whole = || field("customFields");
    for database in DATABASES {
        let dialect = dialects.get(database).unwrap();
        for given in [
            Condition::Equals(whole(), text("{}")),
            Condition::In(whole(), vec![text("x")]),
            Condition::Like(whole(), text("%high%")),
            Condition::IgnoreCase(Box::new(Condition::Contains(whole(), text("high")))),
            Condition::compare_fields(whole(), CompareOp::Equals, field("name")),
        ] {
            let err = select(task, dialect, &[], Some(&given), &[], LimitOffset::default()).unwrap_err();
            assert!(err.message().contains("one key of it"), "{database} {given:?}: {err}");
        }
        assert!(condition(dialect, &model, &Condition::IsNull(whole()))
            .0
            .ends_with(" IS NULL"));
    }
}

#[test]
fn what_an_equality_binds_finds_each_stored_form() {
    let (model, dialects) = model();
    let bound = |database: &str, given: Condition| condition(dialects.get(database).unwrap(), &model, &given).1;
    let severity = Condition::In(field("customFields.severity"), vec![text("2"), Value::Null]);
    assert_eq!(
        bound("postgres", severity.clone()),
        [
            text(r#"{"severity":"2"}"#),
            text(r#"{"severity":2}"#),
            text(r#"{"severity":["2"]}"#)
        ]
    );
    assert_eq!(bound("mysql8", severity.clone()), [text("2"), text(r#""2""#)]);
    assert_eq!(bound("sqlite", severity), [text("2"), text("2")]);
    let long = "é".repeat(260);
    let range = Condition::GreaterEqual(field("customFields.severity"), text(&long));
    let cut = text(&"é".repeat(255));
    assert_eq!(bound("mysql8", range), [cut.clone(), cut, text(&long)]);
    let weight = Condition::Equals(field("customFields.weight:number-decimal"), text("5.50"));
    assert_eq!(bound("postgres", weight.clone()), [text(r#"{"weight":"5.5"}"#)]);
    assert_eq!(bound("mysql", weight), [text("5.5")]);
    let due = Condition::Less(field("customFields.due:date-time"), text("2027-01-05T03:04:05Z"));
    assert_eq!(bound("sqlite", due), [text("2027-01-05T03:04:05.000Z")]);
}

/// The planner uses an index on an expression only for a query with that very expression.
#[test]
fn a_range_and_an_order_are_of_the_expression_the_index_has() {
    let (model, dialects) = model();
    let task = model.entity("test.Task").unwrap();
    for database in DATABASES {
        let dialect = dialects.get(database).unwrap();
        for (name, form) in [
            ("customFields.severity", "ORDERED"),
            ("customFields.weight:number-decimal", "WEIGHT"),
        ] {
            let expression = written(database, form);
            let (_, rest) = name.split_once('.').unwrap();
            let index = key_index(task, &JsonKey::of("customFields", rest).unwrap(), dialect).unwrap();
            assert!(is_key_index_name(&index.name), "{}", index.name);
            assert!(
                index.create[0].contains(&format!("({expression})")),
                "{:?}",
                index.create
            );
            let (sql, _) = condition(dialect, &model, &Condition::Less(field(name), text("5")));
            assert!(sql.starts_with(&expression), "{sql}");
            let order = [OrderBy::parse(&format!("-{name}")).unwrap()];
            let ordered = select(task, dialect, &[], None, &order, LimitOffset::default()).unwrap();
            // the whole text after its first characters, where the database still reads the order from the index
            let mysql = database.starts_with("mysql");
            let direction = if mysql { "DESC" } else { "DESC NULLS LAST" };
            let mut by = format!("ORDER BY {expression} {direction}");
            if form == "ORDERED" && !mysql {
                by.push_str(&format!(", {} {direction}", expected(database).text));
            }
            assert!(ordered.sql.ends_with(&by), "{} not {by}", ordered.sql);
        }
    }
    let statements = |database: &str| {
        let key = JsonKey::of("customFields", "severity").unwrap();
        let index = key_index(task, &key, dialects.get(database).unwrap()).unwrap();
        let shown = |list: &[String]| list.join("; ").replace(&index.name, "I");
        (shown(&index.create), shown(&index.drop))
    };
    let (create, drop) = statements("postgres");
    assert_eq!(
        create,
        written(
            "postgres",
            r#"CREATE INDEX CONCURRENTLY IF NOT EXISTS "I" ON "task" ((ORDERED))"#
        )
    );
    assert_eq!(drop, r#"DROP INDEX CONCURRENTLY IF EXISTS "I""#);
    let (create, drop) = statements("sqlite");
    assert_eq!(create, written("sqlite", r#"CREATE INDEX "I" ON "TASK" ((ORDERED))"#));
    assert_eq!(drop, r#"DROP INDEX IF EXISTS "I""#);
    for database in ["mysql8", "mysql"] {
        let (create, drop) = statements(database);
        assert_eq!(
            create,
            written(
                database,
                "ALTER TABLE `TASK` ADD COLUMN `I` VARCHAR(255) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin GENERATED \
                 ALWAYS AS (ORDERED) VIRTUAL, ALGORITHM=INPLACE, LOCK=NONE; \
                 ALTER TABLE `TASK` ADD INDEX `I` (`I`), ALGORITHM=INPLACE, LOCK=NONE"
            )
        );
        assert_eq!(
            drop,
            "ALTER TABLE `TASK` DROP INDEX `I`, ALGORITHM=INPLACE, LOCK=NONE; \
             ALTER TABLE `TASK` DROP COLUMN `I`, ALGORITHM=INPLACE, LOCK=NONE"
        );
    }
}

#[test]
fn an_index_name_is_of_one_key_and_type() {
    let (model, dialects) = model();
    let task = model.entity("test.Task").unwrap();
    let postgres = dialects.get("postgres").unwrap();
    let name = |rest: &str| {
        key_index(task, &JsonKey::of("customFields", rest).unwrap(), postgres)
            .unwrap()
            .name
    };
    // two keys the lower case or the cut makes the same have their own hash
    let long = "k".repeat(60);
    let other = format!("{}x", "k".repeat(59));
    let names = [
        name("weightKg"),
        name("weightkg"),
        name("weightKg:number-decimal"),
        name(&long),
        name(&other),
    ];
    let distinct: std::collections::HashSet<_> = names.iter().collect();
    assert_eq!(distinct.len(), names.len(), "{names:?}");
    assert!(names.iter().all(|name| name.len() <= 63), "{names:?}");
    // the text types share an index, as their expression is one
    assert_eq!(name("weightKg:id"), name("weightKg"));
    for other in ["jk_task", "cf_task", "jk__0123456789abcdef", "idx_task"] {
        assert!(!is_key_index_name(other), "{other}");
    }
    assert!(key_index(task, &JsonKey::of("name", "a").unwrap(), postgres).is_err());
}

#[test]
fn an_update_merges_and_never_replaces() {
    let (model, dialects) = model();
    let task = model.entity("test.Task").unwrap();
    let merged = |database: &str| {
        let dialect = dialects.get(database).unwrap();
        (
            update(task, dialect, &["name", "customFields"], None).unwrap().sql,
            insert_or_update(task, dialect, &["taskId", "customFields"]).unwrap(),
        )
    };
    let (set, upsert) = merged("postgres");
    assert_eq!(
        set,
        r#"UPDATE "task" SET "name" = ?, "custom_fields" = NULLIF(jsonb_strip_nulls(COALESCE("custom_fields", '{}'::jsonb) || COALESCE(CAST(? AS jsonb), '{}'::jsonb)), '{}'::jsonb)"#
    );
    assert!(
        upsert.ends_with(
            r#"DO UPDATE SET "custom_fields" = NULLIF(jsonb_strip_nulls(COALESCE("task"."custom_fields", '{}'::jsonb) || COALESCE(CAST(EXCLUDED."custom_fields" AS jsonb), '{}'::jsonb)), '{}'::jsonb)"#
        ),
        "{upsert}"
    );
    for database in ["mysql8", "mysql"] {
        let (set, upsert) = merged(database);
        assert_eq!(
            set,
            "UPDATE `TASK` SET `NAME` = ?, `CUSTOM_FIELDS` = NULLIF(JSON_REMOVE(JSON_MERGE_PATCH(\
             JSON_OBJECT('_', 0), COALESCE(`CUSTOM_FIELDS`, JSON_OBJECT()), COALESCE(?, JSON_OBJECT())), '$._'), \
             JSON_OBJECT())"
        );
        assert!(
            upsert.ends_with(
                "ON DUPLICATE KEY UPDATE `CUSTOM_FIELDS` = NULLIF(JSON_REMOVE(JSON_MERGE_PATCH(\
                 JSON_OBJECT('_', 0), COALESCE(`CUSTOM_FIELDS`, JSON_OBJECT()), COALESCE(VALUES(`CUSTOM_FIELDS`), \
                 JSON_OBJECT())), '$._'), JSON_OBJECT())"
            ),
            "{upsert}"
        );
    }
    let (set, upsert) = merged("sqlite");
    assert_eq!(
        set,
        r#"UPDATE "TASK" SET "NAME" = ?, "CUSTOM_FIELDS" = NULLIF(json_patch(COALESCE("CUSTOM_FIELDS", '{}'), COALESCE(?, '{}')), '{}')"#
    );
    assert!(
        upsert.ends_with(
            r#"DO UPDATE SET "CUSTOM_FIELDS" = NULLIF(json_patch(COALESCE("TASK"."CUSTOM_FIELDS", '{}'), COALESCE(EXCLUDED."CUSTOM_FIELDS", '{}')), '{}')"#
        ),
        "{upsert}"
    );
    // replacing the document would undo another transaction's change to another key
    let oracle = dialects.get("oracle").unwrap();
    assert!(update(task, oracle, &["customFields"], None).is_err());
    assert!(update(task, oracle, &["name"], None).is_ok());
}

#[test]
fn the_document_index_is_a_partial_gin_on_postgres_only() {
    let (model, dialects) = model();
    let task = model.entity("test.Task").unwrap();
    let [index] = task.indexes.as_slice() else {
        panic!("{:?}", task.indexes)
    };
    let postgres = dialects.get("postgres").unwrap();
    assert!(index_applies(index, postgres));
    assert_eq!(
        create_index(task, index, postgres).unwrap(),
        r#"CREATE INDEX "cf_task" ON "task" USING gin ("custom_fields" jsonb_path_ops) WHERE "custom_fields" IS NOT NULL"#
    );
    for database in ["mysql8", "mysql", "sqlite"] {
        let dialect = dialects.get(database).unwrap();
        assert!(!index_applies(index, dialect));
        assert!(create_index(task, index, dialect).is_err());
    }
}

#[test]
fn a_view_reads_a_key_by_an_alias_and_by_name() {
    let (model, dialects) = model();
    let values = PlainValues { now: Value::Null };
    let postgres = dialects.get("postgres").unwrap();
    let joined = model.entity("test.TaskParty").unwrap();
    let find = Condition::And(vec![
        Condition::Equals(field("customFields.severity"), text("x")),
        Condition::Greater(field("weight"), text("3")),
    ]);
    let order = [OrderBy::parse("extra.a").unwrap()];
    let options = SelectOptions {
        fields: vec!["taskId".into(), "customFields.severity".into(), "weight".into()],
        ..SelectOptions::default()
    };
    let page = LimitOffset::default();
    let sql = select_view_with(joined, &model, postgres, &values, Some(&find), &order, page, &options)
        .unwrap()
        .sql;
    let weight = expected("postgres")
        .number
        .replace("\"custom_fields\"", "\"t\".\"custom_fields\"");
    assert_eq!(
        sql,
        format!(
            r#"SELECT "t"."task_id" AS "taskId", ("t"."custom_fields" ->> 'severity') AS "customFields.severity", {weight} AS "weight" FROM ("task" "t" LEFT OUTER JOIN "party" "p" ON "t"."task_id" = "p"."task_id") WHERE (("t"."custom_fields" @> CAST(? AS jsonb) OR "t"."custom_fields" @> CAST(? AS jsonb)) AND {weight} > CAST(? AS NUMERIC)) ORDER BY left(("p"."extra" ->> 'a'), 255) ASC NULLS LAST, ("p"."extra" ->> 'a') ASC NULLS LAST"#
        )
    );

    // grouped: the order is of the group's own expression, as the database requires
    let grouped = model.entity("test.TaskWeight").unwrap();
    let order = [OrderBy::parse("severity").unwrap()];
    let sql = select_view(grouped, &model, postgres, &values, None, &order, page)
        .unwrap()
        .sql;
    assert_eq!(
        sql,
        format!(
            r#"SELECT ("t"."custom_fields" ->> 'severity') AS "severity", SUM({weight}) AS "total" FROM "task" "t" GROUP BY ("t"."custom_fields" ->> 'severity') ORDER BY ("t"."custom_fields" ->> 'severity') ASC NULLS LAST"#
        )
    );
    // MySQL refuses a function of the group's expression in the order, but not one of the group's value
    let mysql = dialects.get("mysql8").unwrap();
    let order_of = |text: &str| {
        let order = [OrderBy::parse(text).unwrap()];
        let sql = select_view(grouped, &model, mysql, &values, None, &order, page)
            .unwrap()
            .sql;
        sql.split_once(" ORDER BY ").unwrap().1.to_string()
    };
    let key = order_of("severity").trim_end_matches(" ASC").to_string();
    assert!(key.starts_with("JSON_UNQUOTE("), "{key}");
    assert_eq!(order_of("^severity"), format!("UPPER(MIN({key})) ASC"));
}

/// MySQL 8 refuses a function of what a distinct select gives in its order, but not one of the row's value.
#[test]
fn a_distinct_select_is_ordered_ignoring_case_by_the_value_of_the_row() {
    let (model, dialects) = model();
    let values = PlainValues { now: Value::Null };
    let task = model.entity("test.Task").unwrap();
    let joined = model.entity("test.TaskParty").unwrap();
    let options = SelectOptions {
        distinct: true,
        fields: vec!["customFields.severity".into()],
        ..SelectOptions::default()
    };
    let page = LimitOffset::default();
    for (database, function) in [("mysql8", "ANY_VALUE("), ("mysql", "")] {
        let dialect = dialects.get(database).unwrap();
        let close = if function.is_empty() { "" } else { ")" };
        for (order, cased) in [("customFields.severity", false), ("^customFields.severity", true)] {
            let order = [OrderBy::parse(order).unwrap()];
            let fields = [field("customFields.severity")];
            let plain = select_with(task, dialect, &fields, None, &order, page, &options).unwrap();
            let view = select_view_with(joined, &model, dialect, &values, None, &order, page, &options).unwrap();
            for (sql, document) in [(plain.sql, "`CUSTOM_FIELDS`"), (view.sql, "`T`.`CUSTOM_FIELDS`")] {
                let key = format!("JSON_UNQUOTE(JSON_EXTRACT({document}, '$.severity'))");
                let key = if cased {
                    format!("UPPER({function}{key}{close})")
                } else {
                    key
                };
                assert_eq!(
                    sql.split_once(" ORDER BY ").unwrap().1,
                    format!("{key} ASC"),
                    "{database}"
                );
            }
        }
    }
}

/// An order goes on past the ordered expression to the whole text only for a key whose type may be longer than it.
#[test]
fn an_order_by_a_short_type_is_the_index_expression_alone() {
    let (model, dialects) = model();
    let task = model.entity("test.Task").unwrap();
    for database in ["postgres", "sqlite"] {
        let dialect = dialects.get(database).unwrap();
        let entries = |type_name: &str| {
            let order = [OrderBy::asc(format!("customFields.color{type_name}"))];
            let sql = select(task, dialect, &[], None, &order, LimitOffset::default())
                .unwrap()
                .sql;
            sql.split_once(" ORDER BY ").unwrap().1.matches(" ASC").count()
        };
        for long in ["", ":text-medium", ":text-long"] {
            assert_eq!(entries(long), 2, "{database} {long}");
        }
        for short in [
            ":id",
            ":id-long",
            ":text-indicator",
            ":number-integer",
            ":date",
            ":date-time",
        ] {
            assert_eq!(entries(short), 1, "{database} {short}");
        }
    }
}

/// The order of the whole documents would show that of values the find leaves out.
#[test]
fn an_order_by_a_whole_json_field_is_an_error() {
    let (model, dialects) = model();
    let task = model.entity("test.Task").unwrap();
    for database in ["postgres", "mysql8", "sqlite"] {
        let dialect = dialects.get(database).unwrap();
        for order in ["customFields", "-customFields", "^customFields"] {
            let order = [OrderBy::parse(order).unwrap()];
            let error = select(task, dialect, &[], None, &order, LimitOffset::default()).unwrap_err();
            assert!(error.message().contains("names one key of it"), "{database} {error}");
        }
    }
}

#[test]
fn an_alias_all_leaves_the_custom_fields_out() {
    let (model, _) = load(
        r#"<entities><entity entity-name="Task" package="test" custom-fields="true">
            <field name="taskId" type="id" is-pk="true"/></entity>
        <view-entity entity-name="TaskAll" package="test"><member-entity entity-alias="T" entity-name="test.Task"/>
            <alias-all entity-alias="T"/></view-entity></entities>"#,
    );
    let view = model.entity("test.TaskAll").unwrap();
    assert!(view.alias("taskId").is_some() && view.alias("customFields").is_none());
    assert!(view.json_key("customFields.severity").unwrap().is_none());
}

/// A key is in SQL text, so one that is not letters and digits is in no statement; a value only ever is bound.
#[test]
fn a_hostile_key_or_value_reaches_no_sql_text() {
    let (model, dialects) = model();
    let task = model.entity("test.Task").unwrap();
    let view = model.entity("test.TaskParty").unwrap();
    let values = PlainValues { now: Value::Null };
    let page = LimitOffset::default();
    let long = "a".repeat(61);
    let keys = [
        "a'b",
        "a\"b",
        "a')) OR 1=1 --",
        "a') = 'x' OR ('1'='1",
        "a$",
        "a.b",
        "a[0]",
        "a[*]",
        "a\\",
        "a`",
        "a?",
        "a;DROP TABLE task",
        "a\0",
        "A",
        "1a",
        "",
        "a_b",
        "é",
        long.as_str(),
        "a:number-decimal) OR (1=1",
        "a:json",
        "a:",
    ];
    for database in DATABASES {
        let dialect = dialects.get(database).unwrap();
        for key in keys {
            let name = format!("customFields.{key}");
            let find = Condition::Equals(field(&name), text("x"));
            assert!(
                select(task, dialect, &[], Some(&find), &[], page).is_err(),
                "{database} {key:?}"
            );
            assert!(
                select(task, dialect, &[field(&name)], None, &[], page).is_err(),
                "{key:?}"
            );
            let order = [OrderBy::asc(name.as_str())];
            assert!(select(task, dialect, &[], None, &order, page).is_err(), "{key:?}");
            assert!(
                select_view(view, &model, dialect, &values, Some(&find), &[], page).is_err(),
                "{key:?}"
            );
            assert!(
                select_view(view, &model, dialect, &values, None, &order, page).is_err(),
                "{key:?}"
            );
            let options = SelectOptions {
                fields: vec![name.clone()],
                ..SelectOptions::default()
            };
            assert!(
                select_view_with(view, &model, dialect, &values, None, &[], page, &options).is_err(),
                "{key:?}"
            );
            assert!(JsonKey::of("customFields", key).is_err(), "{key:?}");
        }
        for value in ["'; DROP TABLE task; --", "\\\"} ' \" ` ? %", "[\"x\"]", "{\"a\":1}"] {
            for given in [
                Condition::Equals(field("customFields.a"), text(value)),
                Condition::NotIn(field("customFields.a"), vec![text(value)]),
                Condition::Contains(field("customFields.a"), text(value)),
                Condition::Less(field("customFields.a"), text(value)),
            ] {
                let (sql, params) = condition(dialect, &model, &given);
                assert!(!sql.contains("DROP") && !sql.contains(value), "{sql}");
                let quoted = sql.split('\'').step_by(2).collect::<String>();
                assert_eq!(quoted.matches('?').count(), params.len(), "{sql}");
            }
        }
        // a value that is no number is refused, not compared as text
        let find = Condition::Greater(field("customFields.a:number-decimal"), text("1 OR 1=1"));
        assert!(select(task, dialect, &[], Some(&find), &[], page).is_err());
    }
}

#[test]
fn what_a_json_field_may_not_say_is_refused_by_name() {
    let conf = MNode::parse_file(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/conf/MoquiDefaultConf.xml"),
    )
    .unwrap();
    let load = |attributes: &str, extra: &str| {
        let document = MNode::parse_text(
            "json",
            &format!(
                r#"<entities><entity entity-name="Note" package="test"{attributes}>
                    <field name="noteId" type="id" is-pk="true"/>{extra}</entity></entities>"#
            ),
        )
        .unwrap();
        let model = EntityModel::load(&conf, &[document]).unwrap();
        model.problems().join("; ")
    };
    for (extra, expected) in [
        (r#"<field name="j" type="json" is-pk="true"/>"#, "is-pk"),
        (r#"<field name="j" type="json" encrypt="true"/>"#, "encrypt"),
        (r#"<field name="j" type="json" not-null="true"/>"#, "not-null"),
        (r#"<field name="j" type="json" default="x"/>"#, "default"),
        (
            r#"<field name="j" type="json"/><index name="I"><index-field name="j"/></index>"#,
            "only a gin index",
        ),
        (
            r#"<field name="t" type="text-medium"/><index name="I" method="gin"><index-field name="t"/></index>"#,
            "one json field",
        ),
    ] {
        let problems = load("", extra);
        assert!(problems.contains(expected), "{extra}: {problems}");
    }
    let twice = load(
        r#" custom-fields="true""#,
        r#"<field name="customFields" type="json"/>"#,
    );
    assert!(twice.contains("custom-fields"), "{twice}");
}

/// A row without the key is in no comparison and in no negation of one, as a null column is: the negation is of each
/// comparison, not of a containment that is false for it.
#[test]
fn a_negation_leaves_out_the_rows_without_the_key() {
    let (model, dialects) = model();
    let postgres = dialects.get("postgres").unwrap();
    let severity = || Condition::equals("customFields.severity", text("high"));
    let sql = |given: &Condition| condition(postgres, &model, given).0;
    assert_eq!(
        sql(&Condition::Not(Box::new(severity()))),
        sql(&Condition::not_equals("customFields.severity", text("high")))
    );
    let either = Condition::or(vec![severity(), Condition::equals("name", text("A"))]);
    assert_eq!(
        sql(&Condition::Not(Box::new(either))),
        sql(&Condition::and(vec![
            Condition::not_equals("customFields.severity", text("high")),
            Condition::Not(Box::new(Condition::equals("name", text("A")))),
        ]))
    );
}
