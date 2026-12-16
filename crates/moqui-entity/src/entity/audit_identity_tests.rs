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

use super::*;
use moqui_db::model::FieldDefinition;

fn association() -> EntityDefinition {
    EntityDefinition {
        full_name: "t.Membership".into(),
        fields: ["periodId", "userId", "groupId", "fromDate", "other"]
            .into_iter()
            .map(|name| FieldDefinition {
                name: name.into(),
                is_pk: name == "periodId",
                audit_identity: matches!(name, "userId" | "groupId" | "fromDate"),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn identity_uses_the_complete_row_and_preserves_nulls() {
    let stored = FieldMap::from([
        ("periodId".into(), Value::string("456")),
        ("userId".into(), Value::string("A,'B")),
        ("groupId".into(), Value::string("ADMIN")),
        ("fromDate".into(), Value::I64(123)),
        ("other".into(), Value::string("hidden")),
    ]);
    let input = FieldMap::from([
        ("periodId".into(), Value::string("456")),
        ("groupId".into(), Value::string("WRONG")),
        ("fromDate".into(), Value::Null),
    ]);
    for delete in [true, false] {
        let identity = capture(&association(), &input, &stored, delete).unwrap();
        let row = FieldMap::from([
            ("originalKeyJson".into(), Value::string(&identity.original)),
            ("businessIdentityJson".into(), Value::string(identity.business.unwrap())),
        ]);
        assert_eq!(
            original_key(&row).unwrap(),
            OriginalKey::Named {
                entity: "t.Membership".into(),
                fields: BTreeMap::from([("periodId".into(), "456".into())]),
            }
        );
        assert_eq!(
            business_identity(&row).unwrap(),
            Some(BusinessIdentity::Named {
                fields: BTreeMap::from([
                    ("userId".into(), Some("A,'B".into())),
                    ("groupId".into(), Some(if delete { "ADMIN" } else { "WRONG" }.into())),
                    ("fromDate".into(), delete.then(|| "123".into())),
                ]),
            })
        );
    }
    let mut secret = association();
    secret.fields[1].encrypt = true;
    assert!(capture(&secret, &input, &stored, true).is_err());
}

#[test]
fn translating_or_replaying_a_historical_key_never_changes_the_original() {
    let mut history = FieldMap::from([
        ("changedEntityName".into(), Value::string("legacy.Grant")),
        ("pkPrimaryValue".into(), Value::string("A")),
        ("pkSecondaryValue".into(), Value::string("B")),
        (
            "pkRestCombinedValue".into(),
            Value::string("fromDate:'123',name:'A,'B'"),
        ),
    ]);
    let expected = OriginalKey::Positional {
        entity: "legacy.Grant".into(),
        primary: Some("A".into()),
        secondary: Some("B".into()),
        rest: Some("fromDate:'123',name:'A,'B'".into()),
    };
    assert_eq!(original_key(&history).unwrap(), expected);
    preserve_original_key(&mut history).unwrap();
    history.insert("changedEntityName".into(), Value::string("current.Grant"));
    history.insert("pkPrimaryValue".into(), Value::string("period1"));
    history.remove("pkSecondaryValue");
    history.remove("pkRestCombinedValue");
    preserve_original_key(&mut history).unwrap();
    assert_eq!(original_key(&history).unwrap(), expected);
    assert_eq!(business_identity(&history).unwrap(), None);
    history.insert("originalKeyJson".into(), Value::string("{}"));
    assert!(preserve_original_key(&mut history).is_err());
}

#[test]
fn grant_identity_uses_the_stored_subject_on_end_and_delete() {
    for (name, id, subject) in [
        ("UserGroupMember", "userGroupMemberId", "userId"),
        ("UserGroupPermission", "userGroupPermissionId", "userPermissionId"),
    ] {
        let mut entity = association();
        entity.full_name = format!("moqui.security.{name}");
        for (field, key) in entity.fields.iter_mut().zip([id, subject, "userGroupId"]) {
            field.name = key.into();
        }
        let stored = FieldMap::from([
            (id.into(), Value::string("123")),
            (subject.into(), Value::string("SUBJECT")),
            ("userGroupId".into(), Value::string("GROUP")),
        ]);
        let mut write = FieldMap::from([(id.into(), Value::string("123"))]);
        for delete in [false, true] {
            if delete {
                write.insert(subject.into(), Value::string("FORGED"));
            }
            let change = capture(&entity, &write, &stored, delete).unwrap();
            assert_eq!(change.grant, Some(("SUBJECT".into(), "GROUP".into())));
        }
    }
}
