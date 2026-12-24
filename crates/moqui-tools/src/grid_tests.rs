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

use moqui_lib::object::Value;

use super::{
    csv_cell_text, escape_like, export_location_allowed, parse_filter, parse_sort, stamp_matches,
    statement_shape_refusal, wrap, Filter, Sort,
};
use crate::audit::Actor;

fn filter(field: &str, kind: &str, value: Value) -> Filter {
    Filter {
        field: field.to_string(),
        kind: kind.to_string(),
        value,
    }
}

#[test]
fn a_sql_source_is_wrapped_with_bound_filters_and_quoted_names() {
    let filters = vec![
        filter("description", "like", Value::string("50%_x")),
        filter("n", ">=", Value::I64(3)),
        filter("id", "in", Value::string("a, b")),
        filter("none", "in", Value::List(Vec::new())),
        filter("note", "empty", Value::Null),
        filter("code", "!empty", Value::Null),
    ];
    let sort = vec![Sort {
        field: "Total \"Due\"".to_string(),
        descending: true,
    }];
    let wrapped = wrap("SELECT * FROM t", false, &sort, &filters, " LIMIT 11 OFFSET 0").unwrap();
    assert_eq!(
        wrapped.sql,
        "SELECT * FROM (SELECT * FROM t) q WHERE LOWER(CAST(\"description\" AS TEXT)) LIKE LOWER(?) AND \"n\" >= ? \
         AND \"id\" IN (?, ?) AND 1 = 0 AND (\"note\" IS NULL OR CAST(\"note\" AS TEXT) = '') \
         AND NOT (\"code\" IS NULL OR CAST(\"code\" AS TEXT) = '') ORDER BY \"Total \"\"Due\"\"\" DESC LIMIT 11 OFFSET 0"
    );
    assert_eq!(wrapped.params[0], Value::string("%50\\%\\_x%"));
    assert!(
        wrap("SELECT ? AS a", false, &[], &filters, "").is_err(),
        "a ? of its own beside filters"
    );
    assert_eq!(escape_like("a\\b"), "a\\\\b");
}

#[test]
fn a_result_of_one_table_named_once_is_the_only_shape_saved() {
    let sql = "SELECT enum_id, description FROM enumeration WHERE enum_type_id = 'x'";
    assert_eq!(statement_shape_refusal(sql, false, "ENUMERATION"), None);
    for sql in [
        "SELECT a.enum_id FROM enumeration a JOIN enumeration b ON b.enum_id = a.enum_id",
        "SELECT a.enum_id FROM enumeration a, enumeration_type t",
        "SELECT DISTINCT enum_id FROM enumeration",
        "SELECT enum_id FROM enumeration GROUP BY enum_id",
        "SELECT enum_id FROM enumeration UNION SELECT enum_id FROM enumeration",
        "SELECT enum_id FROM enumeration WHERE enum_id IN (SELECT enum_id FROM enumeration)",
    ] {
        assert!(statement_shape_refusal(sql, false, "enumeration").is_some(), "{sql}");
    }
    // a table name in a quoted string does not count
    assert_eq!(
        statement_shape_refusal(
            "SELECT enum_id FROM enumeration WHERE description = 'enumeration'",
            false,
            "enumeration"
        ),
        None
    );
}

/// The CSV export is for a person: a text cell a spreadsheet would run as a formula is guarded, a number is not
/// (SEC-SCR-89).
#[test]
fn a_csv_export_cell_is_guarded_against_formulas() {
    assert_eq!(
        csv_cell_text(&Value::string("=1+cmd|' /C calc'!A0")),
        "'=1+cmd|' /C calc'!A0"
    );
    assert_eq!(csv_cell_text(&Value::string("@SUM(A1)")), "'@SUM(A1)");
    assert_eq!(csv_cell_text(&Value::I64(-12)), "-12");
    assert_eq!(csv_cell_text(&Value::string("plain")), "plain");
    assert_eq!(csv_cell_text(&Value::Null), "");
}

#[test]
fn exports_go_to_the_users_own_places_unless_an_admin_says_otherwise() {
    let ana = Actor {
        user_id: Some("ANA".to_string()),
        ..Actor::default()
    };
    assert!(export_location_allowed(
        "runtime://tmp/grid-export/ANA/x/a.csv",
        &ana,
        false
    ));
    assert!(export_location_allowed(
        "dbresource://moqui/database/export/ANA/a.csv",
        &ana,
        false
    ));
    assert!(!export_location_allowed(
        "runtime://tmp/grid-export/BO/x/a.csv",
        &ana,
        false
    ));
    assert!(!export_location_allowed(
        "runtime://tmp/grid-export/ANA/../BO/a.csv",
        &ana,
        false
    ));
    assert!(!export_location_allowed("dbresource://other/a.csv", &ana, false));
    assert!(!export_location_allowed(
        "component://framework/data/a.csv",
        &ana,
        false
    ));
    assert!(export_location_allowed("dbresource://other/a.csv", &ana, true));
    assert!(export_location_allowed("runtime://export/a.csv", &ana, true));
    assert!(export_location_allowed(
        "runtime://tmp/grid-export/ANA/x/a.csv",
        &ana,
        true
    ));
    for refused in [
        "component://framework/data/a.csv",
        "file:/etc/a.csv",
        "runtime://conf/a.csv",
        "runtime://tmp/other/a.csv",
        "runtime://tmp/grid-export/BO/x/a.csv",
    ] {
        assert!(!export_location_allowed(refused, &ana, true), "{refused}");
    }
}

#[test]
fn tabulator_sorts_filters_and_stamps_are_read() {
    let mut sort = indexmap::IndexMap::default();
    sort.insert("field".to_string(), Value::string("a"));
    sort.insert("dir".to_string(), Value::string("desc"));
    assert_eq!(
        parse_sort(Some(&Value::List(vec![Value::Map(sort)]))),
        vec![Sort {
            field: "a".to_string(),
            descending: true
        }]
    );
    let mut map = indexmap::IndexMap::default();
    map.insert("field".to_string(), Value::string("b"));
    map.insert("value".to_string(), Value::I64(1));
    assert_eq!(parse_filter(Some(&Value::List(vec![Value::Map(map)])))[0].kind, "=");
    let stored = "2026-11-05T10:00:00.123456Z".parse::<jiff::Timestamp>().unwrap();
    assert!(stamp_matches(
        Some(&Value::Timestamp(stored)),
        "2026-11-05T10:00:00.123456Z"
    ));
    assert!(!stamp_matches(Some(&Value::Timestamp(stored)), "2026-11-05T10:00:00Z"));
}

/// plans/archive/IronCalc-DB2.md CG5.1: an entity source is read a row at a time through the find's cursor, in the
/// order of its sort and then its key, with its conditions and filters, at most the rows asked for; a CalcGrid data
/// sheet asks for one more than it keeps, to tell a source that has more.
#[test]
fn each_row_reads_the_source_in_order_up_to_its_limit() {
    use moqui_core::context::ExecutionContextFactory;
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let mut kind = facade.make_value("moqui.basic.EnumerationType").unwrap();
    kind.set("enumTypeId", Value::string("EachRow"));
    kind.create(&facade).unwrap();
    for at in 1..=5 {
        let mut row = facade.make_value("moqui.basic.Enumeration").unwrap();
        row.set("enumId", Value::string(format!("EACH{at}")));
        row.set("enumTypeId", Value::string("EachRow"));
        row.set("description", Value::string(format!("Row {at}")));
        row.create(&facade).unwrap();
    }
    let source = super::Source::Entity {
        entity_name: "moqui.basic.Enumeration".to_string(),
        conditions: std::collections::BTreeMap::from([("enumTypeId".to_string(), Value::string("EachRow"))]),
    };
    let columns = ["enumId".to_string(), "description".to_string()];
    let actor = Actor::current();
    let read = |sort: &[Sort], filters: &[Filter], limit: usize| {
        let mut ids = Vec::new();
        let given = super::each_row(&facade, &source, &columns, sort, filters, limit, &actor, |row| {
            ids.push(
                row.get("enumId")
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default(),
            );
        })
        .unwrap();
        assert_eq!(given, ids.len());
        ids
    };
    assert_eq!(read(&[], &[], 100), ["EACH1", "EACH2", "EACH3", "EACH4", "EACH5"]);
    assert_eq!(
        read(&[], &[], 3),
        ["EACH1", "EACH2", "EACH3"],
        "at most the rows asked for"
    );
    let descending = [Sort {
        field: "description".to_string(),
        descending: true,
    }];
    assert_eq!(read(&descending, &[], 2), ["EACH5", "EACH4"]);
    let not_three = [filter("enumId", "!=", Value::string("EACH3"))];
    assert_eq!(read(&[], &not_three, 100), ["EACH1", "EACH2", "EACH4", "EACH5"]);
}

#[test]
fn deprecated_grid_fields_require_an_explicit_request() {
    use moqui_db::model::{EntityDefinition, FieldDefinition};
    let entity = EntityDefinition {
        fields: vec![
            FieldDefinition {
                name: "current".into(),
                is_pk: true,
                deprecated: true,
                ..Default::default()
            },
            FieldDefinition {
                name: "former".into(),
                deprecated: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert_eq!(super::grid_fields(&entity, &[]), [&entity.fields[0]]);
    assert_eq!(super::grid_fields(&entity, &["former".into()]), [&entity.fields[1]]);
}

/// Of a record's custom fields a cell has the ones the user sees, and no sort or filter takes another.
#[test]
fn a_row_has_the_custom_fields_the_user_sees() {
    use moqui_core::testing::json_fields::{limited_record, OPEN_VALUE, SHUT_VALUE, VIEWERS};
    let ctx = moqui_core::context::ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    limited_record(&facade);
    let source = super::Source::Entity {
        entity_name: "moqui.test.TestCustom".to_string(),
        conditions: std::collections::BTreeMap::new(),
    };
    let columns = ["testId".to_string(), "customFields".to_string()];
    let actor = Actor::current();
    let read = |sort: &[Sort], filters: &[Filter]| {
        let mut cells = Vec::new();
        super::each_row(&facade, &source, &columns, sort, filters, 10, &actor, |row| {
            cells.push(row.get("customFields").map(moqui_lib::object::to_plain_string));
        })
        .map(|_| cells)
    };
    let cells = read(&[], &[]).unwrap();
    assert_eq!(cells, [Some(format!(r#"{{"open":"{OPEN_VALUE}"}}"#))]);
    let by = |field: &str| {
        [Sort {
            field: field.to_string(),
            descending: false,
        }]
    };
    for field in ["customFields.shut", "customFields.shut:id"] {
        assert!(read(&by(field), &[]).is_err(), "a sort by {field}");
        let guess = [filter(field, "=", Value::string(SHUT_VALUE))];
        assert!(read(&[], &guess).is_err(), "a filter on {field}");
    }
    // nor of them all, whose order or lack tells of one the user does not see
    assert!(read(&by("customFields"), &[]).is_err());
    for kind in ["empty", "!empty"] {
        assert!(
            read(&[], &[filter("customFields", kind, Value::Null)]).is_err(),
            "{kind}"
        );
    }
    // a member of the field's group sees it, and an administrator of the custom fields
    for (user, sees, _) in VIEWERS {
        moqui_core::user::session::set_user(user, user);
        let cells = format!("{:?}", read(&[], &[]).unwrap());
        assert_eq!(cells.contains(SHUT_VALUE), sees, "{user}: {cells}");
        assert!(read(&by("customFields"), &[]).is_err(), "{user}");
    }
}
