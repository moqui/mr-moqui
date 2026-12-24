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

use moqui_lib::object::{Value, ValueMap};

use super::{custom_fields, CustomFieldAccess, CustomFieldLimits, CustomFieldType, Viewer};
use crate::entity::cache::{clear_one_cache, custom_field_generation, feed_definition_generation, peers_may_cache};
use crate::entity::{sensitive, EntityFacade};
use crate::hooks::viewer::as_user;

const CUSTOM: &str = "moqui.test.TestCustom";
const VIEW: &str = "moqui.test.TestCustomView";

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (name, text) in fields {
        value.set(*name, Value::string(*text));
    }
    value.create(facade).unwrap();
}

/// Fields of `TestCustom`: `open` for all, `shut` for the groups G1 (sees) and G2 (changes), `lost` limited with no
/// group left, and `past`, which ended.
fn define(facade: &EntityFacade) {
    let field = |id: &str, key: &str, more: &[(&str, &str)]| {
        let mut fields = vec![
            ("customFieldId", id),
            ("entityName", CUSTOM),
            ("fieldKey", key),
            ("fieldTypeEnumId", "CftText"),
        ];
        fields.extend(more);
        row(facade, super::DEFINITION, &fields);
    };
    field("F1", "open", &[("sequenceNum", "5"), ("label", "Open")]);
    field("F2", "shut", &[("sequenceNum", "2"), ("limitToGroups", "Y")]);
    field("F3", "lost", &[("limitToGroups", "Y")]);
    field(
        "F4",
        "past",
        &[("sequenceNum", "9"), ("thruDate", "2020-01-01 00:00:00")],
    );
    for (group, change) in [("G1", "N"), ("G2", "Y")] {
        let fields = [("customFieldId", "F2"), ("userGroupId", group), ("mayChange", change)];
        row(facade, super::USER_GROUP, &fields);
    }
    row(
        facade,
        super::SCREEN,
        &[("customFieldId", "F1"), ("screenPath", "App/One")],
    );
}

fn document(keys: &[&str]) -> Value {
    let entries: ValueMap = keys.iter().map(|key| ((*key).into(), Value::string("v"))).collect();
    Value::Map(entries)
}

#[test]
fn definitions_are_read_in_order_and_again_when_one_changes() {
    let facade = crate::testing::open();
    assert!(custom_fields(&facade, CUSTOM).unwrap().is_none());
    define(&facade);
    let defined = custom_fields(&facade, CUSTOM).unwrap().unwrap();
    let keys: Vec<&str> = defined.fields.iter().map(|field| field.key.as_str()).collect();
    assert_eq!(keys, ["shut", "open", "past", "lost"], "by number, then without one");
    let open = defined.field("open").unwrap();
    assert_eq!((open.label.as_str(), open.ended()), ("Open", false));
    assert_eq!(open.typed_name(), "customFields.open:text-medium");
    assert!(open.on_screen("App/One") && !open.on_screen("App/Two"));
    assert!(defined.field("past").unwrap().ended() && defined.field("past").unwrap().on_screen("App/Two"));
    assert!(custom_fields(&facade, "moqui.test.TestCustomLocked").unwrap().is_none());

    // kept until a definition is written here or on another server
    let again = custom_fields(&facade, CUSTOM).unwrap().unwrap();
    assert!(std::sync::Arc::ptr_eq(&defined, &again));
    row(&facade, super::OPTION, &[("customFieldId", "F1"), ("optionValue", "a")]);
    let changed = custom_fields(&facade, CUSTOM).unwrap().unwrap();
    assert_eq!(changed.field("open").unwrap().options[0].label, "a");
    for entity in ["", "Option", "Screen", "RecordType", "UserGroup"] {
        let entity = format!("{}{entity}", super::DEFINITION);
        let before = (custom_field_generation(&facade), feed_definition_generation(&facade));
        clear_one_cache(&facade, &entity, None).unwrap();
        let after = (custom_field_generation(&facade), feed_definition_generation(&facade));
        assert!(after.0 > before.0 && after.1 > before.1, "{entity}");
        assert!(peers_may_cache(&facade, &entity), "{entity}");
    }
    let before = custom_field_generation(&facade);
    facade.begin(CUSTOM, None).unwrap();
    row(
        &facade,
        super::RECORD_TYPE,
        &[("customFieldId", "F1"), ("typeValue", "T")],
    );
    let open = custom_field_generation(&facade);
    facade.rollback(CUSTOM).unwrap();
    assert!(
        open > before && custom_field_generation(&facade) > open,
        "again at the rollback"
    );
    let rolled = custom_fields(&facade, CUSTOM).unwrap().unwrap();
    assert!(rolled.field("open").unwrap().record_types.is_empty());
}

/// An administrator of the fields sees those of a limited one too, and changes them only as a member of its groups.
#[test]
fn a_limited_field_is_changed_by_its_groups_alone_and_seen_by_an_administrator() {
    let facade = crate::testing::open();
    define(&facade);
    let defined = custom_fields(&facade, CUSTOM).unwrap().unwrap();
    let access = |signed_in: bool, group: &'static str, administers: bool| {
        CustomFieldAccess::new(
            CUSTOM,
            Some(&defined),
            &Viewer {
                signed_in,
                in_group: &|asked| asked == group,
                administers: &|| administers,
            },
        )
    };
    for (viewer, sees, changes) in [
        // a group with the name of the administrators' is one as any other
        (access(true, "ADMIN", false), false, false),
        (access(true, "G1", false), true, false),
        (access(true, "G2", false), true, true),
        // a job, whoever its groups say it is
        (access(false, "G2", true), false, false),
    ] {
        assert_eq!((viewer.may_see("shut"), viewer.may_change("shut")), (sees, changes));
        assert!(viewer.may_see("open") && viewer.may_change("open"));
        assert!(viewer.may_see("past"), "an ended field's values stay");
        assert!(!viewer.may_see("lost"), "a limit with no group left shows it to nobody");
        assert!(!viewer.may_see("other") && !viewer.may_change("other"), "not defined");
        let seen = viewer.limit(document(&["open", "shut", "lost", "other"]));
        let expected = if sees {
            document(&["open", "shut"])
        } else {
            document(&["open"])
        };
        assert_eq!(seen, expected);
        let refused = viewer.refused(&document(&["open:text-medium", "shut:id", "other"]));
        assert_eq!(refused.contains(&"shut".to_string()), !changes, "{refused:?}");
        assert!(refused.contains(&"other".to_string()) && !refused.contains(&"open".to_string()));
    }
    let nobody = access(true, "", false);
    assert_eq!(nobody.limit(document(&["shut"])), Value::Null);
    assert_eq!(nobody.limit(Value::string(r#"{"shut": "v"}"#)), Value::Null);
    for (administrator, changes) in [(access(true, "", true), false), (access(true, "G2", true), true)] {
        assert!(administrator.may_see("shut") && administrator.may_see("lost"));
        assert_eq!(administrator.may_change("shut"), changes);
        assert!(!administrator.may_change("lost"));
    }
    as_user("admin", || {
        let all = document(&["open", "shut", "lost", "other"]);
        let administrator = super::custom_field_access(&facade, CUSTOM);
        assert_eq!(administrator.limit(all.clone()), all);
        assert_eq!(administrator.refused(&all), ["shut", "lost", "other"]);
    });
}

/// With no user, as here, a limited key is hidden in every form a find or an answer names it.
#[test]
fn generic_access_hides_a_limited_key_in_entities_and_views() {
    let facade = crate::testing::open();
    define(&facade);
    let access = sensitive::generic_access(&facade, CUSTOM);
    for hidden in [
        "customFields.shut",
        "customFields.shut:number-decimal",
        "customFields.other",
    ] {
        assert!(access.hidden(hidden), "{hidden}");
    }
    for shown in [
        "customFields",
        "customFields.open",
        "testMedium",
        "extraMap",
        "extraMap.shut",
    ] {
        assert!(!access.hidden(shown), "{shown}");
    }
    let record = vec![
        ("testId".to_string(), Value::string("1")),
        ("customFields".to_string(), document(&["open", "shut"])),
        ("extraMap".to_string(), document(&["shut"])),
    ];
    let mut expected = record.clone();
    expected[1].1 = document(&["open"]);
    assert_eq!(access.conceal(record.clone()), expected);
    assert_eq!(access.drop_hidden(record), expected);

    // a view's aliases of a key, and its whole map
    let viewed = CustomFieldLimits::of(&facade, VIEW);
    assert!(viewed.document("customFields").is_some());
    assert!(viewed.hides("severity") && viewed.hides("weight"), "not defined");
    assert!(!viewed.hides("testId") && !viewed.hides("testMedium"));
    let severity = [
        ("customFieldId", "F5"),
        ("entityName", CUSTOM),
        ("fieldKey", "severity"),
        ("fieldTypeEnumId", CustomFieldType::Choice.enum_id()),
    ];
    row(&facade, super::DEFINITION, &severity);
    let viewed = CustomFieldLimits::of(&facade, VIEW);
    assert!(!viewed.hides("severity") && viewed.hides("weight"));
    assert!(CustomFieldLimits::of(&facade, "moqui.test.TestCustomCount").hides("weightTotal"));
    assert!(CustomFieldLimits::of(&facade, "moqui.test.Foo")
        .document("customFields")
        .is_none());
}

/// The audit log has the changes of every field: those of a limited one are left out of a find a request words, and
/// their values out of a row read by its key.
#[test]
fn the_audit_log_shows_no_change_of_a_limited_field() {
    let facade = crate::testing::open();
    define(&facade);
    let limited = crate::testing::json_fields::SHUT_VALUE;
    for (id, entity, field, value) in [
        ("A1", CUSTOM, "customFields.open", "v"),
        ("A2", CUSTOM, "customFields.shut", limited),
        ("A3", CUSTOM, "testMedium", "v"),
        ("A4", "moqui.test.Other", "testMedium", "v"),
        ("A5", "moqui.test.Other", "customFields.open", "v"),
        ("A6", CUSTOM, "customFields.other", "v"),
    ] {
        let fields = [
            ("auditHistorySeqId", id),
            ("changedEntityName", entity),
            ("changedFieldName", field),
            ("pkPrimaryValue", "1"),
            ("newValueText", value),
        ];
        row(&facade, super::AUDIT_LOG, &fields);
    }
    let find = |generic: bool| {
        let find = facade.find(super::AUDIT_LOG).unwrap().generic_input(generic);
        let input = [("pkPrimaryValue".to_string(), Value::string("1"))]
            .into_iter()
            .collect();
        find.search_form_map(
            &input,
            &std::collections::BTreeMap::new(),
            "",
            "auditHistorySeqId",
            false,
        )
        .unwrap()
        .find
    };
    let ids = |find: crate::entity::EntityFind| -> Vec<String> {
        let rows = find.list().unwrap();
        rows.iter()
            .map(|row| super::text(row, "auditHistorySeqId").unwrap())
            .collect()
    };
    assert_eq!(
        ids(find(true)),
        ["A1", "A3", "A4"],
        "the change of a key no definition of that entity names is for the administrator of the fields"
    );
    assert_eq!(
        ids(find(false)),
        ["A1", "A2", "A3", "A4", "A5", "A6"],
        "a screen's own find says which it wants"
    );
    for (entities, seen) in [
        (vec![CUSTOM], vec!["A1", "A3", "A4", "A5"]),
        (vec!["moqui.test.Other"], vec!["A1", "A2", "A3", "A4", "A6"]),
        (vec![CUSTOM, "moqui.test.Other"], vec!["A1", "A3", "A4"]),
    ] {
        let entities = entities.into_iter().map(str::to_string).collect();
        let condition = super::audit_condition(&facade, entities).unwrap();
        assert_eq!(ids(find(false).condition(condition)), seen);
    }

    as_user("member", || assert_eq!(ids(find(true)), ["A1", "A2", "A3", "A4"]));
    as_user("admin", || {
        assert_eq!(ids(find(true)), ["A1", "A2", "A3", "A4", "A5", "A6"]);
        assert!(super::audit_condition(&facade, vec![CUSTOM.to_string()]).is_none());
    });

    let names = |field: &str| -> Vec<String> {
        let access = sensitive::generic_access(&facade, super::AUDIT_LOG);
        let record = [
            ("changedEntityName", CUSTOM),
            ("changedFieldName", field),
            ("oldValueText", "u"),
            ("newValueText", limited),
        ];
        let record = record.map(|(name, text)| (name.to_string(), Value::string(text)));
        access
            .conceal(record.to_vec())
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    };
    assert_eq!(names("customFields.shut"), ["changedEntityName", "changedFieldName"]);
    assert_eq!(names("customFields.open").len(), 4);
    assert_eq!(names("testMedium").len(), 4);
    for user in ["member", "admin"] {
        assert_eq!(as_user(user, || names("customFields.shut").len()), 4, "{user}");
    }
}

#[test]
fn a_document_leaves_a_limited_field_out() {
    let facade = crate::testing::open();
    let document = |id: &str, entity: &str, paths: &[&str]| {
        let fields = [("dataDocumentId", id), ("primaryEntityName", entity)];
        row(&facade, "moqui.entity.document.DataDocument", &fields);
        for (seq, path) in paths.iter().enumerate() {
            let seq = seq.to_string();
            let fields = [
                ("dataDocumentId", id),
                ("fieldSeqId", seq.as_str()),
                ("fieldPath", path),
                // its default is a script, and there is no script runtime here
                ("sequenceNum", seq.as_str()),
            ];
            row(&facade, "moqui.entity.document.DataDocumentField", &fields);
        }
    };
    let omitted = |id: &str| {
        crate::entity::document::document_info(&facade, id)
            .unwrap()
            .omitted
            .clone()
    };
    let audited = ["changedFieldName", "newValueText", "oldValueText"];
    document("CfAuditBefore", super::AUDIT_LOG, &audited);
    assert!(omitted("CfAuditBefore").is_empty(), "no field is limited");

    crate::testing::json_fields::limited_record(&facade);
    let paths = ["testId", "customFields.open", "customFields.shut", "customFields"];
    document("CfDoc", CUSTOM, &paths);
    assert_eq!(
        omitted("CfDoc"),
        ["shut (moqui.test.TestCustom)", "customFields (moqui.test.TestCustom)"]
    );
    // whoever asks first, as the document is every reader's
    for (user, id) in [("member", "CfDocMember"), ("admin", "CfDocAdmin")] {
        document(id, CUSTOM, &paths);
        assert_eq!(as_user(user, || omitted(id)), omitted("CfDoc"), "{user}");
    }
    document("CfAudit", super::AUDIT_LOG, &audited);
    assert_eq!(
        omitted("CfAudit"),
        [
            "newValueText (moqui.entity.EntityAuditLog)",
            "oldValueText (moqui.entity.EntityAuditLog)"
        ]
    );
    // of a field that is no custom field, as an order's changes of status, they stay
    let logs = ["testId", "mediumLogs:newValueText", "shutLogs:newValueText"];
    document("CfLogs", CUSTOM, &logs);
    assert_eq!(omitted("CfLogs"), ["newValueText (moqui.entity.EntityAuditLog)"]);
}

/// The rows a search takes and their order say nothing of a limited value: a condition or an order on it is left out, and a
/// bulk change by one is refused.
#[test]
fn a_search_takes_no_condition_or_order_on_a_limited_field() {
    use crate::testing::json_fields::SHUT_VALUE;
    let facade = crate::testing::open();
    crate::testing::json_fields::limited_record(&facade);
    for name in [
        "customFields.shut",
        "customFields.shut:text-medium",
        "customFields.shut_from",
    ] {
        for value in [SHUT_VALUE, "another"] {
            let input = [
                (name.to_string(), Value::string(value)),
                (
                    "orderByField".to_string(),
                    Value::string("customFields.shut,-customFields.shut:id,customFields"),
                ),
            ];
            let find = facade.find(CUSTOM).unwrap().generic_input(true);
            let searched = find
                .search_form_map(
                    &input.into_iter().collect(),
                    &std::collections::BTreeMap::new(),
                    "",
                    "",
                    false,
                )
                .unwrap();
            assert_eq!(searched.context.get("orderByField"), None, "{name}");
            assert_eq!(searched.find.clone().count().unwrap(), 1, "{name} {value}");
            assert!(searched.find.delete_all().is_err(), "{name}");
        }
    }
    // nor on one that ended, which has no find option
    let search = || {
        let input = [("customFields.open".to_string(), Value::string("another"))];
        let find = facade.find(CUSTOM).unwrap().generic_input(true);
        let none = std::collections::BTreeMap::new();
        let searched = find.search_form_map(&input.into_iter().collect(), &none, "", "", false);
        searched.unwrap().find
    };
    assert_eq!(search().conditions().len(), 1);
    let mut open = facade.find(super::DEFINITION).unwrap();
    open = open.eq("customFieldId", Value::string("TestCustom.open"));
    let mut open = open.one().unwrap().unwrap();
    open.set("thruDate", Value::string("2020-01-01 00:00:00"));
    open.update(&facade).unwrap();
    assert!(search().conditions().is_empty());
    assert_eq!(search().count().unwrap(), 1);
    assert!(search().delete_all().is_err());

    let order = |user: &'static str| {
        let input = [(
            "orderByField".to_string(),
            Value::string("customFields.shut,customFields"),
        )];
        let find = facade.find(CUSTOM).unwrap().generic_input(true);
        let none = std::collections::BTreeMap::new();
        let searched = as_user(user, || {
            find.search_form_map(&input.into_iter().collect(), &none, "", "", false)
        });
        searched.unwrap().context.get("orderByField").cloned()
    };
    for (user, sees, _) in crate::testing::json_fields::VIEWERS {
        assert_eq!(order(user), sees.then(|| Value::string("customFields.shut")), "{user}");
    }
}

/// Each way out of a record's custom fields is a line of the guide's table, with the test that no value of a field limited
/// to others gets out there, or no write of one gets in: a new way out is a new line, so a new test. Each uses the
/// fixture's value.
#[test]
fn every_way_out_in_the_guide_has_its_test() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let guide = std::fs::read_to_string(root.join("docs/data/Custom-Fields.md")).unwrap();
    let (_, table) = guide.split_once("<!-- ways out -->").expect("the guide's table");
    let (table, _) = table.split_once("<!-- end of the ways out -->").expect("its end");
    let rows: Vec<Vec<&str>> = table
        .lines()
        .filter(|line| line.starts_with('|') && !line.starts_with("|---"))
        .map(|line| line.trim_matches('|').split('|').map(str::trim).collect())
        .collect();
    assert!(rows.len() > 15, "{rows:?}");
    for row in &rows[1..] {
        let [way, _, tests] = row.as_slice() else {
            panic!("{row:?} has three columns")
        };
        assert!(!tests.is_empty(), "{way} has no test");
        for test in tests.split(',') {
            let (path, name) = test
                .trim()
                .trim_matches('`')
                .split_once("::")
                .unwrap_or_else(|| panic!("{way}: {test} is no crate/file.rs::test"));
            let source = std::fs::read_to_string(root.join("crates").join(path));
            let source = source.unwrap_or_else(|error| panic!("{way}: {path}: {error}"));
            let body = source
                .split_once(&format!("fn {name}("))
                .and_then(|(_, after)| after.split("#[test]").next())
                .unwrap_or_else(|| panic!("{way}: {path} has no test {name}"));
            let fixture = ["limited_record", "SHUT_VALUE", crate::testing::json_fields::SHUT_VALUE];
            assert!(
                fixture.iter().any(|name| body.contains(name)),
                "{way}: {name} does not use the limited value of the fixture"
            );
        }
    }
}

/// A key is written into SQL and into a form's script, so a row loaded with anything else is no field.
#[test]
fn a_definition_whose_key_is_none_is_left_out() {
    let facade = crate::testing::open();
    define(&facade);
    for (id, key) in [("B1", "b']||'x"), ("B2", "Big"), ("B3", "a.b"), ("B4", "a:id")] {
        let fields = [
            ("customFieldId", id),
            ("entityName", CUSTOM),
            ("fieldKey", key),
            ("fieldTypeEnumId", "CftText"),
        ];
        row(&facade, super::DEFINITION, &fields);
    }
    let defined = custom_fields(&facade, CUSTOM).unwrap().unwrap();
    let keys: Vec<&str> = defined.fields.iter().map(|field| field.key.as_str()).collect();
    assert_eq!(keys, ["shut", "open", "past", "lost"], "and the others are there");
}
