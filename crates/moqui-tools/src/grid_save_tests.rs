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

//! The data grid's save of `UserAccount` rows, on the in-memory facade: an existing account's identity fields are
//! refused, a new account's are not (plans/archive/Security-Review.md SEC-TLS-81).

use std::collections::BTreeMap;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;

use super::{check, check_change, columns, definition, rows, save, Change, Changes, Filter, Source};
use crate::audit::Actor;

const ACCOUNT: &str = "moqui.security.UserAccount";

fn setup() -> (ExecutionContext, EntityFacade) {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    {
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let mut row = facade.make_value(ACCOUNT).unwrap();
        for (name, value) in [
            ("userId", "GridTarget"),
            ("username", "grid.target"),
            ("emailAddress", "target@grid.invalid"),
        ] {
            row.set(name, Value::string(value));
        }
        row.create(&facade).unwrap();
    }
    (ctx, facade)
}

fn change(pk: &[(&str, &str)], fields: &[(&str, &str)]) -> Change {
    let map = |pairs: &[(&str, &str)]| -> BTreeMap<String, Value> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_string(), Value::string(*value)))
            .collect()
    };
    Change {
        pk: map(pk),
        stamp: None,
        fields: map(fields),
    }
}

/// An update of an account's email address, username or disabled flag is refused with a field error and nothing is
/// written; a new account's row may set them.
#[test]
fn the_grid_refuses_an_existing_accounts_identity_fields() {
    let (ctx, facade) = setup();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let changes = Changes {
        updates: vec![change(
            &[("userId", "GridTarget")],
            &[
                ("emailAddress", "taken@grid.invalid"),
                ("disabled", "Y"),
                ("userFullName", "Grid"),
            ],
        )],
        ..Changes::default()
    };
    let outcome = save(&facade, ACCOUNT, &changes, &Actor::default()).unwrap();
    assert!(!outcome.saved);
    let errors = &outcome.refused[0].field_errors;
    assert!(errors["emailAddress"].contains("account screens"), "{errors:?}");
    assert!(errors.contains_key("disabled"), "{errors:?}");
    assert!(!errors.contains_key("userFullName"), "{errors:?}");
    let stored = facade
        .find(ACCOUNT)
        .unwrap()
        .eq("userId", Value::string("GridTarget"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(stored.get("emailAddress"), Some(&Value::string("target@grid.invalid")));

    let entity = definition(&facade, ACCOUNT).unwrap();
    let pk_names = vec!["userId".to_string()];
    let created = change(
        &[],
        &[
            ("userId", "GridNew"),
            ("username", "grid.new"),
            ("emailAddress", "new@grid.invalid"),
        ],
    );
    assert!(check_change(&facade, &entity, &pk_names, "create", 0, &created, true)
        .unwrap()
        .is_none());
}

/// What a save would do is told and not done: each row before and after, what it refuses, the rules that run with it and the
/// rows that refer to one to be deleted.
#[test]
fn a_save_is_told_before_it_is_made() {
    let (ctx, facade) = setup();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let insert = |entity: &str, fields: &[(&str, &str)]| {
        let mut row = facade.make_value(entity).unwrap();
        for (name, value) in fields {
            row.set(*name, Value::string(*value));
        }
        row.create(&facade).unwrap();
    };
    let (kind, item) = ("moqui.basic.EnumerationType", "moqui.basic.Enumeration");
    insert(kind, &[("enumTypeId", "GridKind"), ("description", "Kind")]);
    insert(kind, &[("enumTypeId", "GridMore"), ("description", "Kind")]);
    insert(kind, &[("enumTypeId", "GridFree"), ("description", "Free")]);
    insert(item, &[("enumId", "GkOne"), ("enumTypeId", "GridKind")]);
    let stamp = |id: &str| {
        let row = facade.find(kind).unwrap().eq("enumTypeId", Value::string(id)).one();
        row.unwrap()
            .unwrap()
            .get("lastUpdatedStamp")
            .map(moqui_lib::object::to_plain_string)
    };
    let stamped = |change: Change, id: &str| Change {
        stamp: stamp(id),
        ..change
    };
    let changes = Changes {
        updates: vec![
            stamped(
                change(&[("enumTypeId", "GridMore")], &[("description", "Kinds")]),
                "GridMore",
            ),
            change(&[("enumTypeId", "GridNone")], &[("nope", "x")]),
        ],
        deletes: vec![
            stamped(change(&[("enumTypeId", "GridKind")], &[]), "GridKind"),
            stamped(change(&[("enumTypeId", "GridFree")], &[]), "GridFree"),
        ],
        ..Changes::default()
    };
    let told = check(&facade, kind, &changes).unwrap();
    assert_eq!(told.refused.len(), 1);
    assert!(told.refused[0].field_errors.contains_key("nope"));
    let shown = moqui_lib::json::to_json(&Value::List(told.rows));
    assert_eq!(
        shown[0]["fields"],
        serde_json::json!([{"name": "description", "before": "Kind", "after": "Kinds"}])
    );
    assert_eq!(
        (&shown[2]["pk"]["enumTypeId"], &shown[2]["fields"][0]["before"]),
        (&"GridFree".into(), &"Free".into())
    );
    assert_eq!(
        (told.references, told.other_references),
        (vec![(item.to_string(), 1)], false)
    );
    let kept = facade
        .find(kind)
        .unwrap()
        .eq("enumTypeId", Value::string("GridMore"))
        .one();
    assert_eq!(kept.unwrap().unwrap().get("description"), Some(&Value::string("Kind")));
    assert!(check(&facade, "moqui.security.UserGroupMember", &changes).is_err());
}

/// Records the user may not read are told of as others, with no entity and no number.
#[test]
fn records_that_are_not_shown_are_others() {
    let (ctx, facade) = setup();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let (group, member) = ("moqui.security.UserGroup", "moqui.security.UserGroupMember");
    for (entity, fields) in [
        (group, vec![("userGroupId", "GridGroup")]),
        (member, vec![("userGroupId", "GridGroup"), ("userId", "GridTarget")]),
    ] {
        let mut row = facade.make_value(entity).unwrap();
        for (name, value) in fields {
            row.set(name, Value::string(value));
        }
        if entity == member {
            row.set("fromDate", Value::I64(0));
        }
        row.create(&facade).unwrap();
    }
    let entity = definition(&facade, group).unwrap();
    let deleted = [change(&[("userGroupId", "GridGroup")], &[])];
    assert_eq!(super::references(&facade, &entity, &deleted), (Vec::new(), true));
    let deleted = [change(&[("userGroupId", "GridNone")], &[])];
    assert_eq!(super::references(&facade, &entity, &deleted), (Vec::new(), false));
}

/// A field kept from AI is in no row an agent reads, takes no filter from it, and no change.
#[test]
fn an_agent_reads_and_changes_no_field_kept_from_ai() {
    let (ctx, facade) = setup();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let entity_name = "moqui.test.TestEntity".to_string();
    let source = Source::Entity {
        entity_name: entity_name.clone(),
        conditions: BTreeMap::new(),
    };
    let names = || -> Vec<String> {
        columns(&facade, &source, &[], &Actor::default())
            .unwrap()
            .columns
            .into_iter()
            .map(|column| column.name)
            .collect()
    };
    let filtered = || {
        let filter = Filter {
            field: "testLong".to_string(),
            kind: "!empty".to_string(),
            value: Value::Null,
        };
        rows(&facade, &source, &[], 1, 10, &[], &[filter], &Actor::default())
    };
    assert!(names().contains(&"testLong".to_string()));
    assert!(filtered().is_ok());
    moqui_core::screen::agent_tools::as_agent(|| {
        assert!(!names().contains(&"testLong".to_string()));
        assert!(filtered().is_err());
        let entity = definition(&facade, &entity_name).unwrap();
        let moved = change(&[], &[("testLong", "1")]);
        let refused = check_change(&facade, &entity, &[], "create", 0, &moved, false)
            .unwrap()
            .unwrap();
        assert!(refused.field_errors["testLong"].contains("kept from AI"));
    });
}

/// A value is stored as its check shows it, or refused: never read as another.
#[test]
fn a_save_stores_what_its_check_shows_and_refuses_the_rest() {
    let (ctx, facade) = setup();
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let entity = "moqui.test.TestEntity";
    let create = |id: &str, fields: &[(&str, &str)]| {
        let mut all = vec![("testId", id)];
        all.extend(fields);
        change(&[], &all)
    };
    let refused = |changes: &Changes| -> Vec<String> {
        let told = check(&facade, entity, changes).unwrap();
        let saved = save(&facade, entity, changes, &Actor::default()).unwrap();
        assert_eq!(told.refused, saved.refused, "the card and the save say the same");
        assert!(!saved.saved);
        told.refused
            .iter()
            .map(|row| {
                let errors: Vec<&str> = row.field_errors.values().map(String::as_str).collect();
                format!(
                    "{} {} {}",
                    row.kind,
                    row.index,
                    if errors.is_empty() {
                        row.message.clone()
                    } else {
                        errors.join(", ")
                    }
                )
            })
            .collect()
    };
    let creates = |creates: Vec<Change>| Changes {
        creates,
        ..Changes::default()
    };
    // what a looser reading stores as 15, as 3, as a day of the year 3
    let wrong = [
        ("testNumberDecimal", "1,5", "not a number"),
        ("testNumberDecimal", "1.1234567", "more than the 6 decimals"),
        ("testNumberInteger", "3.7", "not a whole number"),
        ("testDate", "03/04/2026", "write it as 2026-12-31"),
        ("testDate", "2026-02-30", "not a date"),
        ("testDateTime", "2026", "write it as 2026-12-31 14:30"),
        ("testIndicator", "yes", "neither Y nor N"),
    ];
    for (field, value, why) in wrong {
        let told = refused(&creates(vec![create("GridRow", &[(field, value)])]));
        assert!(told.len() == 1 && told[0].contains(why), "{field} {value}: {told:?}");
    }
    let right = create(
        "GridRow",
        &[
            ("testNumberDecimal", "1,234.50"),
            ("testNumberInteger", "12"),
            ("testDate", "2026-12-31"),
            ("testDateTime", "2026-12-31 14:30"),
            ("testIndicator", "Y"),
        ],
    );
    let changes = creates(vec![right]);
    let told = check(&facade, entity, &changes).unwrap();
    assert!(told.refused.is_empty(), "{:?}", told.refused);
    assert!(save(&facade, entity, &changes, &Actor::default()).unwrap().saved);
    let find = || facade.find(entity).unwrap().eq("testId", Value::string("GridRow"));
    let stored = find().one().unwrap().unwrap();
    let Value::Map(row) = &told.rows[0] else { panic!() };
    let Some(Value::List(fields)) = row.get("fields") else {
        panic!()
    };
    assert_eq!(fields.len(), 6);
    for field in fields {
        let Value::Map(field) = field else { panic!() };
        let name = moqui_lib::object::to_plain_string(&field["name"]);
        assert_eq!(stored.get(&name), field.get("after"), "{name}");
    }

    let stamped = |fields: &[(&str, &str)]| Change {
        stamp: stored.get("lastUpdatedStamp").map(moqui_lib::object::to_plain_string),
        ..change(&[("testId", "GridRow")], fields)
    };
    assert_eq!(
        refused(&creates(vec![
            create("GridRow", &[]),
            create("GridTwo", &[]),
            create("GridTwo", &[])
        ])),
        [
            "create 0 A row with this key is there already",
            "create 2 Another change is of a row with this key"
        ]
    );
    let both = Changes {
        updates: vec![stamped(&[("testMedium", "a")]), stamped(&[("testMedium", "b")])],
        deletes: vec![stamped(&[])],
        ..Changes::default()
    };
    let twice = "Another change is of the same row: give one";
    assert_eq!(
        refused(&both),
        [format!("update 1 {twice}"), format!("delete 0 {twice}")]
    );
}
