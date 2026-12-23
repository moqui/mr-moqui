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

#[test]
fn a_limited_field_is_seen_and_changed_by_its_groups_alone() {
    let facade = crate::testing::open();
    define(&facade);
    let defined = custom_fields(&facade, CUSTOM).unwrap().unwrap();
    let access = |signed_in: bool, group: &'static str| {
        CustomFieldAccess::new(
            CUSTOM,
            Some(&defined),
            &Viewer {
                signed_in,
                in_group: &|asked| asked == group,
            },
        )
    };
    for (viewer, sees, changes) in [
        // the administrators are a group as any other
        (access(true, "ADMIN"), false, false),
        (access(true, "G1"), true, false),
        (access(true, "G2"), true, true),
        // a job, whoever its groups say it is
        (access(false, "G2"), false, false),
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
    let nobody = access(true, "");
    assert_eq!(nobody.limit(document(&["shut"])), Value::Null);
    assert_eq!(nobody.limit(Value::string(r#"{"shut": "v"}"#)), Value::Null);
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
    for (id, entity, field) in [
        ("A1", CUSTOM, "customFields.open"),
        ("A2", CUSTOM, "customFields.shut"),
        ("A3", CUSTOM, "testMedium"),
        ("A4", "moqui.test.Other", "customFields.shut"),
    ] {
        let fields = [
            ("auditHistorySeqId", id),
            ("changedEntityName", entity),
            ("changedFieldName", field),
            ("pkPrimaryValue", "1"),
            ("newValueText", "v"),
        ];
        row(&facade, super::AUDIT_LOG, &fields);
    }
    let find = |generic: bool| {
        let find = facade.find(super::AUDIT_LOG).unwrap().generic_input(generic);
        let input = [("newValueText".to_string(), Value::string("v"))].into_iter().collect();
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
        "an entity with no such definition is not this one"
    );
    assert_eq!(
        ids(find(false)),
        ["A1", "A2", "A3", "A4"],
        "a screen's own find says which it wants"
    );
    let condition = super::audit_condition(&facade, vec![CUSTOM.to_string()]).unwrap();
    assert_eq!(ids(find(false).condition(condition)), ["A1", "A3", "A4"]);
    assert!(super::audit_condition(&facade, vec!["moqui.test.Foo".to_string()]).is_none());

    let access = sensitive::generic_access(&facade, super::AUDIT_LOG);
    let names = |field: &str| -> Vec<String> {
        let record = [
            ("changedEntityName", CUSTOM),
            ("changedFieldName", field),
            ("oldValueText", "u"),
            ("newValueText", "v"),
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
}

#[test]
fn a_document_leaves_a_limited_field_out() {
    let facade = crate::testing::open();
    crate::testing::json_fields::limited_record(&facade);
    row(
        &facade,
        "moqui.entity.document.DataDocument",
        &[("dataDocumentId", "CfDoc"), ("primaryEntityName", CUSTOM)],
    );
    for (seq, path, alias) in [
        ("1", "testId", "id"),
        ("2", "customFields.open", "open"),
        ("3", "customFields.shut", "shut"),
        ("4", "customFields", "all"),
    ] {
        let fields = [
            ("dataDocumentId", "CfDoc"),
            ("fieldSeqId", seq),
            ("fieldPath", path),
            ("fieldNameAlias", alias),
            // its default is a script, and there is no script runtime here
            ("sequenceNum", seq),
        ];
        row(&facade, "moqui.entity.document.DataDocumentField", &fields);
    }
    let info = crate::entity::document::document_info(&facade, "CfDoc").unwrap();
    assert_eq!(
        info.omitted,
        ["shut (moqui.test.TestCustom)", "all (moqui.test.TestCustom)"]
    );
}
