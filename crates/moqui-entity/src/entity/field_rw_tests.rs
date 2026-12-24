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

use super::{raw_read, ConditionSeal, EncryptedField, RawReadGuard};
use moqui_db::sql::Condition;
use moqui_lib::object::Value;

use crate::entity::{EntityFacade, EntityList};

fn audit_facade() -> EntityFacade {
    let facade = crate::testing::open();
    facade.set_disable_audit_log(false);
    facade
}

fn write_username(facade: &EntityFacade, username: &str, create: bool) {
    let mut user = facade.make_value("moqui.security.UserAccount").unwrap();
    user.set("userId", Value::string("AUDIT_STACK"));
    user.set("username", Value::string(username));
    if create {
        user.create(facade).unwrap();
    } else {
        user.update(facade).unwrap();
    }
}

fn username_audits(facade: &EntityFacade) -> EntityList {
    facade
        .find("moqui.entity.EntityAuditLog")
        .unwrap()
        .eq("changedEntityName", Value::string("moqui.security.UserAccount"))
        .eq("changedFieldName", Value::string("username"))
        .list()
        .unwrap()
}

#[test]
fn audit_stack_without_an_entered_context_is_empty_not_null() {
    let facade = audit_facade();
    write_username(&facade, "alice", true);
    write_username(&facade, "alice2", false);
    let audits = username_audits(&facade);
    assert_eq!(audits.len(), 2);
    for row in audits.iter() {
        assert_eq!(row.get("artifactStack").and_then(Value::as_str), Some(""));
    }
}

/// An audit row as (field, operation, old, new, changeId, changedDate).
type AuditRow = (String, String, Option<String>, Option<String>, String, String);

/// The audit rows of `user_id`'s account.
fn account_audits(facade: &EntityFacade, user_id: &str) -> Vec<AuditRow> {
    let text = |row: &crate::entity::EntityValue, name: &str| {
        row.get(name)
            .filter(|v| !v.is_null())
            .map(moqui_lib::object::to_plain_string)
    };
    facade
        .find("moqui.entity.EntityAuditLog")
        .unwrap()
        .eq("changedEntityName", Value::string("moqui.security.UserAccount"))
        .eq("pkPrimaryValue", Value::string(user_id))
        .order_by("auditHistorySeqId", false)
        .list()
        .unwrap()
        .iter()
        .map(|row| {
            (
                text(row, "changedFieldName").unwrap_or_default(),
                text(row, "changeOperation").unwrap_or_default(),
                text(row, "oldValueText"),
                text(row, "newValueText"),
                text(row, "changeId").unwrap_or_default(),
                text(row, "changedDate").unwrap_or_default(),
            )
        })
        .collect()
}

fn make_account(facade: &EntityFacade, user_id: &str, username: &str) {
    let mut user = facade.make_value("moqui.security.UserAccount").unwrap();
    user.set("userId", Value::string(user_id));
    user.set("username", Value::string(username));
    user.set("ipAllowed", Value::string("10.0.0.0/8"));
    user.create(facade).unwrap();
}

/// A delete logs each audited field's stored value as the old one, the rows of one write share a change id and a
/// date, and each row says its operation (plans/archive/Data-Model-Review.md F6, fault S8).
#[test]
fn a_delete_is_audited_and_the_rows_of_one_write_share_a_change() {
    let facade = audit_facade();
    make_account(&facade, "AUDIT_DEL", "dora");
    let mut user = facade.make_value("moqui.security.UserAccount").unwrap();
    user.set("userId", Value::string("AUDIT_DEL"));
    user.set("username", Value::string("dora2"));
    user.set("ipAllowed", Value::string("10.1.0.0/16"));
    user.update(&facade).unwrap();
    // deleted by its key alone: the stored values are read for the log
    let mut key = facade.make_value("moqui.security.UserAccount").unwrap();
    key.set("userId", Value::string("AUDIT_DEL"));
    key.delete(&facade).unwrap();
    let audits = account_audits(&facade, "AUDIT_DEL");
    let of = |operation: &str| audits.iter().filter(|row| row.1 == operation).collect::<Vec<_>>();
    let (created, updated, deleted) = (of("create"), of("update"), of("delete"));
    assert_eq!(created.len(), 2, "{audits:?}");
    assert_eq!(updated.len(), 2, "{audits:?}");
    for rows in [&created, &updated, &deleted] {
        assert!(!rows[0].4.is_empty(), "{audits:?}");
        assert!(
            rows.iter().all(|row| row.4 == rows[0].4 && row.5 == rows[0].5),
            "{audits:?}"
        );
    }
    assert_ne!(created[0].4, updated[0].4);
    // the first row of a change, whose id is the change's, holds its value as any other (not sealed as an encrypted
    // field's copy is)
    assert!(
        created
            .iter()
            .any(|row| row.0 == "username" && row.3.as_deref() == Some("dora")),
        "{audits:?}"
    );
    let username = deleted
        .iter()
        .find(|row| row.0 == "username")
        .expect("the username's delete row");
    assert_eq!(username.2.as_deref(), Some("dora2"));
    assert_eq!(username.3, None);
    assert!(deleted
        .iter()
        .any(|row| row.0 == "ipAllowed" && row.2.as_deref() == Some("10.1.0.0/16")));
    // a field with no value is not logged
    assert!(!deleted.iter().any(|row| row.0 == "terminateDate"), "{audits:?}");
}

/// A bulk delete logs each row it deletes, as a delete of each would.
#[test]
fn a_bulk_delete_is_audited_row_by_row() {
    let facade = audit_facade();
    make_account(&facade, "AUDIT_BULK1", "erin");
    make_account(&facade, "AUDIT_BULK2", "finn");
    let deleted = facade
        .find("moqui.security.UserAccount")
        .unwrap()
        .condition(Condition::is_in(
            "userId",
            vec![Value::string("AUDIT_BULK1"), Value::string("AUDIT_BULK2")],
        ))
        .delete_all()
        .unwrap();
    assert_eq!(deleted, 2);
    for (user_id, username) in [("AUDIT_BULK1", "erin"), ("AUDIT_BULK2", "finn")] {
        let audits = account_audits(&facade, user_id);
        assert!(
            audits
                .iter()
                .any(|row| row.0 == "username" && row.1 == "delete" && row.2.as_deref() == Some(username)),
            "{audits:?}"
        );
    }
}

/// A create-or-update that creates the row audits it once it has inserted (the insert does nothing when another
/// transaction made the row first, and is then not audited as a create), and one that updates it audits the update.
#[test]
fn create_or_update_audits_the_create_and_the_update() {
    let facade = audit_facade();
    for username in ["bob", "bob2"] {
        let mut user = facade.make_value("moqui.security.UserAccount").unwrap();
        user.set("userId", Value::string("AUDIT_STACK"));
        user.set("username", Value::string(username));
        user.create_or_update(&facade).unwrap();
    }
    let audits = username_audits(&facade);
    let values: Vec<(Option<&str>, Option<&str>)> = audits
        .iter()
        .map(|row| {
            (
                row.get("oldValueText").and_then(Value::as_str),
                row.get("newValueText").and_then(Value::as_str),
            )
        })
        .collect();
    assert_eq!(values.len(), 2, "{values:?}");
    assert!(values.contains(&(None, Some("bob"))), "{values:?}");
    assert!(values.contains(&(Some("bob"), Some("bob2"))), "{values:?}");
}

fn legacy_config() -> crate::entity::crypto::CryptConfig {
    crate::entity::crypto::CryptConfig {
        pass: "MoquiDefaultPassword:CHANGEME".to_string(),
        salt: "20201202".to_string(),
        iterations: 10,
        algorithm: "PBEWithHmacSHA256AndAES_128".to_string(),
    }
}

fn encrypted(name: &str, blind_index: bool) -> EncryptedField<'_> {
    EncryptedField {
        name,
        entity: "test.Entity",
        field: name,
        pk_names: vec!["id"],
        blind_index,
        index_name: blind_index.then(|| format!("{name}Bidx")),
    }
}

fn seal_context<'a>(facade: &'a EntityFacade, fields: &'a [EncryptedField<'a>]) -> ConditionSeal<'a> {
    ConditionSeal {
        facade,
        entity: "test.Entity",
        fields,
        keys: std::cell::OnceCell::new(),
        checks: std::cell::RefCell::new(Vec::new()),
    }
}

/// A field found by value (`index="blind"`) is compared through its blind index column under every key version held,
/// by `equals` and `in`; each such comparison at the top of the condition is kept as a check on the decrypted row; a
/// condition on another field is left alone (plans/archive/Sealed-Secrets.md §3.2).
#[test]
fn a_blind_index_field_is_compared_through_its_index() {
    let facade = crate::testing::open();
    facade.set_crypt(legacy_config(), Vec::new());
    let keys = facade.field_keys().unwrap().expect("the test facade encrypts");
    let indexes = |plain: &str| -> Vec<Value> {
        crate::entity::crypto::blind_indexes(&keys, "test.Entity", "token", plain)
            .into_iter()
            .map(Value::string)
            .collect()
    };
    let fields = [encrypted("token", true)];
    let context = seal_context(&facade, &fields);
    let condition = Condition::and(vec![
        Condition::Equals("token".into(), Value::string("v")),
        Condition::In("token".into(), vec![Value::string("v"), Value::string("w")]),
        Condition::Equals("other".into(), Value::string("v")),
    ]);
    let Condition::And(list) = context.apply(condition, true).unwrap() else {
        panic!("an and");
    };
    assert_eq!(list[0], Condition::In("tokenBidx".into(), indexes("v")));
    let both: Vec<Value> = indexes("v").into_iter().chain(indexes("w")).collect();
    assert_eq!(list[1], Condition::In("tokenBidx".into(), both));
    assert_eq!(list[2], Condition::Equals("other".into(), Value::string("v")));
    let checks = context.checks.borrow();
    assert_eq!(checks.len(), 2);
    assert_eq!(checks[1].values, ["v", "w"]);
    // under an or, a row may meet the condition without the value, so nothing is checked on it
    drop(checks);
    let context = seal_context(&facade, &fields);
    context
        .apply(
            Condition::or(vec![
                Condition::Equals("token".into(), Value::string("v")),
                Condition::Equals("other".into(), Value::string("v")),
            ]),
            true,
        )
        .unwrap();
    assert!(context.checks.borrow().is_empty());
}

/// A v2 value's random nonce leaves nothing to compare: a condition that compares an encrypted field with a value is
/// refused, naming the field, except `equals` and `in` of a field found by value; a comparison with null is kept
/// (plans/archive/Sealed-Secrets.md §3.2).
#[test]
fn a_condition_comparing_an_encrypted_field_with_a_value_is_refused() {
    let facade = crate::testing::open();
    facade.set_crypt(legacy_config(), Vec::new());
    let fields = [encrypted("secret", false), encrypted("token", true)];
    let context = seal_context(&facade, &fields);
    for (name, condition) in [
        ("secret", Condition::Equals("secret".into(), Value::string("v"))),
        ("secret", Condition::Like("secret".into(), Value::string("v%"))),
        ("secret", Condition::In("secret".into(), vec![Value::string("v")])),
        (
            "secret",
            Condition::Not(Box::new(Condition::Between(
                "secret".into(),
                Value::string("a"),
                Value::string("b"),
            ))),
        ),
        ("token", Condition::Like("token".into(), Value::string("v%"))),
        ("token", Condition::NotEquals("token".into(), Value::string("v"))),
        ("token", Condition::Greater("token".into(), Value::string("v"))),
        (
            "token",
            Condition::IgnoreCase(Box::new(Condition::Equals("token".into(), Value::string("v")))),
        ),
    ] {
        let err = context.apply(condition, true).unwrap_err();
        assert!(
            err.message()
                .contains(&format!("field {name} of entity test.Entity is encrypted")),
            "{err}"
        );
    }
    for kept in [
        Condition::Equals("secret".into(), Value::Null),
        Condition::IsNotNull("token".into()),
        Condition::NotEquals("token".into(), Value::Null),
    ] {
        assert_eq!(context.apply(kept.clone(), true).unwrap(), kept);
    }
}

#[test]
fn a_nested_raw_read_restores_the_outer_flag() {
    assert!(!raw_read());
    {
        let _outer = RawReadGuard::enter();
        {
            let _inner = RawReadGuard::enter();
            assert!(raw_read());
        }
        assert!(raw_read());
    }
    assert!(!raw_read());
}

/// An update of an audited entity reads the stored row by its primary key converted to the fields' types, as the write
/// binds it: a date-time key given as epoch milliseconds (a service caller's `fromDate: 0`) finds the row, so the
/// update is written and audited, as it is with no audit log (Postgres refused the unconverted number).
#[test]
fn an_audited_update_finds_the_row_by_a_numeric_date_time_key() {
    // The grant entities no longer have date keys. Keep a fixture with that key shape for the regression.
    use moqui_lib::node::MNode;
    let file = std::env::temp_dir().join(format!("moqui-audited-period-{}.xml", std::process::id()));
    std::fs::write(
        &file,
        r#"<entities><entity entity-name="AuditPeriod" package="moqui.test">
            <field name="groupId" type="id" is-pk="true"/>
            <field name="fromDate" type="date-time" is-pk="true"/>
            <field name="thruDate" type="date-time" enable-audit-log="true"/>
        </entity></entities>"#,
    )
    .unwrap();
    let conf = MNode::parse_file(crate::testing::framework_dir().join("conf/MoquiDefaultConf.xml")).unwrap();
    let extra = MNode::parse_text("load", &format!(r#"<load-entity location="{}"/>"#, file.display())).unwrap();
    conf.first_named("entity-facade").unwrap().append_node(extra);
    let facade = crate::testing::open_with_conf(&conf);
    let _ = std::fs::remove_file(file);
    facade.set_disable_audit_log(false);
    let period = || {
        let mut row = facade.make_value("moqui.test.AuditPeriod").unwrap();
        row.set("groupId", Value::string("GROUP"));
        row.set("fromDate", Value::I64(0));
        row
    };
    period().create(&facade).unwrap();
    let mut ended = period();
    ended.set("thruDate", Value::I64(1_000));
    ended.update(&facade).unwrap();
    let rows = facade.find("moqui.test.AuditPeriod").unwrap().list().unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows
        .iter()
        .all(|row| row.get("thruDate").is_some_and(|value| !value.is_null())));
    let audits = facade
        .find("moqui.entity.EntityAuditLog")
        .unwrap()
        .eq("changedEntityName", Value::string("moqui.test.AuditPeriod"))
        .eq("changedFieldName", Value::string("thruDate"))
        .list()
        .unwrap();
    assert_eq!(audits.len(), 1);
    assert!(audits
        .iter()
        .all(|row| row.get("oldValueText").is_none_or(Value::is_null)
            && row.get("newValueText").is_some_and(|value| !value.is_null())));
}

#[test]
fn grant_period_audits_keep_the_business_identity_after_deletion() {
    use crate::entity::audit_identity::{business_identity, original_key, BusinessIdentity, OriginalKey};
    let facade = audit_facade();
    for (entity, id, subject) in [
        ("moqui.security.UserGroupMember", "userGroupMemberId", "userId"),
        (
            "moqui.security.UserGroupPermission",
            "userGroupPermissionId",
            "userPermissionId",
        ),
    ] {
        let period = || {
            let mut row = facade.make_value(entity).unwrap();
            row.set(id, Value::string("PERIOD_1"));
            row
        };
        let mut grant = period();
        grant.set("userGroupId", Value::string("GROUP"));
        grant.set(subject, Value::string("SUBJECT"));
        grant.set("fromDate", Value::I64(0));
        grant.create(&facade).unwrap();
        let mut end = period();
        end.set("thruDate", Value::I64(1_000));
        end.update(&facade).unwrap();
        period().delete(&facade).unwrap();
        assert_eq!(facade.find(entity).unwrap().count().unwrap(), 0);
        let audits = facade
            .find("moqui.entity.EntityAuditLog")
            .unwrap()
            .eq("changedEntityName", Value::string(entity))
            .list()
            .unwrap();
        // One start, one end, then both date fields removed on delete.
        assert_eq!(audits.len(), 4);
        for row in audits.iter() {
            assert_eq!(row.get("pkPrimaryValue").and_then(Value::as_str), Some("PERIOD_1"));
            assert_eq!(row.get("pkSecondaryValue").and_then(Value::as_str), Some("SUBJECT"));
            assert_eq!(row.get("pkRestCombinedValue").and_then(Value::as_str), Some("GROUP"));
            assert_eq!(
                original_key(row.fields()).unwrap(),
                OriginalKey::Named {
                    entity: entity.into(),
                    fields: std::collections::BTreeMap::from([(id.into(), "PERIOD_1".into())]),
                }
            );
            assert_eq!(
                business_identity(row.fields()).unwrap(),
                Some(BusinessIdentity::Named {
                    fields: std::collections::BTreeMap::from([
                        ("userGroupId".into(), Some("GROUP".into())),
                        (subject.into(), Some("SUBJECT".into())),
                        ("fromDate".into(), Some("0".into())),
                    ]),
                })
            );
        }
    }
}

/// As Java's `toString()`, the audit log keeps a date as text, not as epoch milliseconds.
#[test]
fn audit_text_of_a_date_is_iso_text() {
    use super::audit_value_text;
    let stamp = jiff::Timestamp::from_millisecond(1_767_366_245_007).unwrap();
    assert_eq!(audit_value_text(&Value::Timestamp(stamp)), "2026-01-02T15:04:05.007Z");
    let date = jiff::civil::Date::constant(2026, 1, 2);
    assert_eq!(audit_value_text(&Value::Date(date)), "2026-01-02");
    let time = jiff::civil::Time::constant(15, 4, 5, 0);
    assert_eq!(audit_value_text(&Value::Time(time)), "15:04:05");
    assert_eq!(audit_value_text(&Value::string("x")), "x");
    // the text reads back as the same instant
    let parsed = moqui_lib::object::parse_timestamp("2026-01-02T15:04:05.007Z", &jiff::tz::TimeZone::system());
    assert_eq!(parsed, Some(stamp));
}

fn secret_facade() -> EntityFacade {
    let facade = crate::testing::open();
    facade.set_crypt(legacy_config(), Vec::new());
    for (id, secret) in [("F1", "secret one"), ("F2", "secret two")] {
        let mut foo = facade.make_value("moqui.test.Foo").unwrap();
        foo.set("fooId", Value::string(id));
        foo.set("fooText", Value::string(format!("text of {id}")));
        foo.create(&facade).unwrap();
        let mut held = facade.make_value("moqui.test.TestSecret").unwrap();
        held.set("fooId", Value::string(id));
        held.set("secretText", Value::string(secret));
        held.create(&facade).unwrap();
    }
    facade
}

fn stored_secret(facade: &EntityFacade, id: &str) -> String {
    let tx = facade.transactions_for("moqui.test.TestSecret").unwrap();
    let rows = crate::entity::exec::query_tx(
        &tx,
        "SELECT \"secret_text\" FROM \"test_secret\" WHERE \"foo_id\" = ?",
        &[Value::string(id)],
    )
    .unwrap();
    rows[0].columns[0].1.as_str().unwrap().to_string()
}

/// A find that selects only an encrypted field reads the primary key its v2 value is bound to as well, decrypts, and
/// leaves the key out of the row; so does a view whose member's key is the field it is joined on (§4 S1, a partial
/// select and a view alias of an encrypted field decrypt).
#[test]
fn a_partial_select_and_a_view_alias_of_an_encrypted_field_decrypt() {
    let facade = secret_facade();
    assert!(stored_secret(&facade, "F1").starts_with("v2:"));
    let partial = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .select_field("secretText")
        .list()
        .unwrap();
    let texts: Vec<Option<&str>> = partial
        .iter()
        .map(|row| row.get("secretText").and_then(Value::as_str))
        .collect();
    assert_eq!(texts.len(), 2);
    assert!(
        texts.contains(&Some("secret one")) && texts.contains(&Some("secret two")),
        "{texts:?}"
    );
    assert!(partial.iter().all(|row| row.get("fooId").is_none()));

    let view = facade
        .find("moqui.test.FooAndSecret")
        .unwrap()
        .eq("fooId", Value::string("F2"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(view.get("secretText").and_then(Value::as_str), Some("secret two"));
    let view_partial = facade
        .find("moqui.test.FooAndSecret")
        .unwrap()
        .eq("fooText", Value::string("text of F1"))
        .select_field("secretText")
        .list()
        .unwrap();
    assert_eq!(view_partial.len(), 1);
    let row = view_partial.get(0).unwrap();
    assert_eq!(row.get("secretText").and_then(Value::as_str), Some("secret one"));
    assert!(row.get("fooId").is_none());

    let err = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .select_field("secretText")
        .distinct(true)
        .list()
        .unwrap_err();
    assert!(err.message().contains("cannot read an encrypted field"), "{err}");
}

/// A v2 value copied by a writer of the database into another row does not open there: the read gives the failed
/// placeholder, which a write refuses (§4 S1, a swapped ciphertext fails).
#[test]
fn a_ciphertext_swapped_into_another_row_does_not_open() {
    let facade = secret_facade();
    let other = stored_secret(&facade, "F2");
    let tx = facade.transactions_for("moqui.test.TestSecret").unwrap();
    crate::entity::exec::execute_tx(
        &tx,
        "UPDATE \"test_secret\" SET \"secret_text\" = ? WHERE \"foo_id\" = ?",
        &[Value::string(other), Value::string("F1")],
    )
    .unwrap();
    let read = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string("F1"))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(
        read.get("secretText").and_then(Value::as_str),
        Some(super::decrypt_failed())
    );
}

fn put_token(facade: &EntityFacade, id: &str, token: Option<&str>) {
    let mut held = facade.make_value("moqui.test.TestSecret").unwrap();
    held.set("fooId", Value::string(id));
    held.set("lookupToken", token.map_or(Value::Null, Value::string));
    held.update(facade).unwrap();
}

fn stored_token(facade: &EntityFacade, id: &str) -> (Option<String>, Option<String>) {
    let tx = facade.transactions_for("moqui.test.TestSecret").unwrap();
    let rows = crate::entity::exec::query_tx(
        &tx,
        "SELECT \"lookup_token\", \"lookup_token_bidx\" FROM \"test_secret\" WHERE \"foo_id\" = ?",
        &[Value::string(id)],
    )
    .unwrap();
    let text = |index: usize| rows[0].columns[index].1.as_str().map(str::to_string);
    (text(0), text(1))
}

fn by_token(facade: &EntityFacade, entity: &str, token: &str) -> Vec<String> {
    facade
        .find(entity)
        .unwrap()
        .eq("lookupToken", Value::string(token))
        .use_cache(false)
        .list()
        .unwrap()
        .iter()
        .map(|row| {
            assert!(row.get("lookupTokenBidx").is_none(), "a read answers no blind index");
            row.get("fooId").and_then(Value::as_str).unwrap_or_default().to_string()
        })
        .collect()
}

/// A field found by value is stored as `v2` with its blind index beside it; a find by equals or in finds it through the
/// index, on the entity and through a view; the row read holds no index; a null clears it (§4 S1, plans/archive/Sealed-Secrets.md
/// §3.2 Blind index).
#[test]
fn a_field_found_by_value_is_v2_and_found_through_its_blind_index() {
    let facade = secret_facade();
    put_token(&facade, "F1", Some("tok-1"));
    put_token(&facade, "F2", Some("tok-2"));
    let (stored, index) = stored_token(&facade, "F1");
    assert!(
        stored.as_deref().is_some_and(|text| text.starts_with("v2:")),
        "{stored:?}"
    );
    let index = index.expect("a blind index is written");
    assert!(!index.contains("tok-1"));
    assert_eq!(by_token(&facade, "moqui.test.TestSecret", "tok-1"), ["F1"]);
    assert_eq!(by_token(&facade, "moqui.test.FooAndSecret", "tok-2"), ["F2"]);
    assert!(by_token(&facade, "moqui.test.TestSecret", "tok-3").is_empty());
    let both = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .condition(moqui_db::sql::Condition::In(
            "lookupToken".into(),
            vec![Value::string("tok-1"), Value::string("tok-2")],
        ))
        .count()
        .unwrap();
    assert_eq!(both, 2);
    // a caller cannot set the index: it is the facade's
    let mut forged = facade.make_value("moqui.test.TestSecret").unwrap();
    forged.set("fooId", Value::string("F2"));
    forged.set("lookupTokenBidx", Value::string(index.clone()));
    forged.update(&facade).unwrap();
    assert_eq!(by_token(&facade, "moqui.test.TestSecret", "tok-1"), ["F1"]);
    put_token(&facade, "F1", None);
    assert_eq!(stored_token(&facade, "F1"), (None, None));
    assert!(by_token(&facade, "moqui.test.TestSecret", "tok-1").is_empty());
}

/// A writer of the database who copies one row's blind index into another does not make a find by value answer that
/// row: the find decrypts each row the index found and leaves out one whose value is not the one asked for (§3.2).
#[test]
fn a_blind_index_copied_into_another_row_does_not_find_it() {
    let facade = secret_facade();
    put_token(&facade, "F1", Some("tok-1"));
    put_token(&facade, "F2", Some("tok-2"));
    let (_, index) = stored_token(&facade, "F1");
    let tx = facade.transactions_for("moqui.test.TestSecret").unwrap();
    crate::entity::exec::execute_tx(
        &tx,
        "UPDATE \"test_secret\" SET \"lookup_token_bidx\" = ? WHERE \"foo_id\" = ?",
        &[Value::string(index.unwrap()), Value::string("F2")],
    )
    .unwrap();
    assert_eq!(by_token(&facade, "moqui.test.TestSecret", "tok-1"), ["F1"]);
    let mut iter = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("lookupToken", Value::string("tok-1"))
        .iterator()
        .unwrap();
    let mut ids = Vec::new();
    while let Some(row) = iter.next_value().unwrap() {
        ids.push(row.get("fooId").and_then(Value::as_str).unwrap_or_default().to_string());
    }
    iter.close().unwrap();
    assert_eq!(ids, ["F1"]);
    // a count agrees with the list, from the database and from the entity cache alike
    for cached in [false, true] {
        let count = facade
            .find("moqui.test.TestSecret")
            .unwrap()
            .eq("lookupToken", Value::string("tok-1"))
            .use_cache(cached)
            .count()
            .unwrap();
        assert_eq!(count, 1, "cached {cached}");
    }
}

/// A find cannot match a pattern on, take a range of, or order by an encrypted field: each is refused, naming it (§3.2).
#[test]
fn a_pattern_range_or_order_on_an_encrypted_field_is_refused() {
    let facade = secret_facade();
    let like = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .condition(moqui_db::sql::Condition::Like(
            "lookupToken".into(),
            Value::string("tok%"),
        ))
        .list()
        .unwrap_err();
    assert!(
        like.message()
            .contains("field lookupToken of entity moqui.test.TestSecret is encrypted"),
        "{like}"
    );
    let order = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .order_by("secretText", false)
        .list()
        .unwrap_err();
    assert!(order.message().contains("cannot order by it"), "{order}");
}

fn audit_copies(facade: &EntityFacade, id: &str) -> Vec<(String, Option<String>, Option<String>)> {
    facade
        .find("moqui.entity.EntityAuditLog")
        .unwrap()
        .eq("changedEntityName", Value::string("moqui.test.TestSecret"))
        .eq("pkPrimaryValue", Value::string(id))
        .order_by("auditHistorySeqId", false)
        .list()
        .unwrap()
        .iter()
        .map(|row| {
            let text = |name: &str| row.get(name).and_then(Value::as_str).map(str::to_string);
            (
                text("auditHistorySeqId").unwrap_or_default(),
                text("oldValueText"),
                text("newValueText"),
            )
        })
        .collect()
}

/// An audit copy of an encrypted field is `v2` bound to the audit row it is in and to its side: it opens there, not as
/// the other side of the row, and a copy put back into the live row does not open there (§4 S1, an audit copy put into
/// the live row fails; plans/archive/Sealed-Secrets.md §3.2).
#[test]
fn an_audit_copy_opens_only_in_its_own_audit_row() {
    use super::{open_audit_copy, AuditSide};
    let facade = secret_facade();
    facade.set_disable_audit_log(false);
    let mut held = facade.make_value("moqui.test.TestSecret").unwrap();
    held.set("fooId", Value::string("F1"));
    held.set("secretText", Value::string("secret three"));
    held.update(&facade).unwrap();
    let copies = audit_copies(&facade, "F1");
    let (audit_id, old, new) = copies.last().cloned().expect("an audit row of the update");
    let (old, new) = (old.unwrap(), new.unwrap());
    assert!(old.starts_with("v2:") && new.starts_with("v2:"), "{old} {new}");
    let live_pk = ["F1".to_string()];
    let open = |side, stored: &str| {
        open_audit_copy(
            &facade,
            "moqui.test.TestSecret",
            "secretText",
            &audit_id,
            side,
            &live_pk,
            stored,
        )
    };
    assert_eq!(open(AuditSide::New, &new).unwrap(), "secret three");
    assert_eq!(open(AuditSide::Old, &old).unwrap(), "secret one");
    assert!(
        open(AuditSide::Old, &new).is_err(),
        "the new value moved into the old column does not open"
    );
    let other = open_audit_copy(
        &facade,
        "moqui.test.TestSecret",
        "secretText",
        "OTHER",
        AuditSide::New,
        &live_pk,
        &new,
    );
    assert!(other.is_err(), "a copy moved to another audit row does not open");

    let tx = facade.transactions_for("moqui.test.TestSecret").unwrap();
    crate::entity::exec::execute_tx(
        &tx,
        "UPDATE \"test_secret\" SET \"secret_text\" = ? WHERE \"foo_id\" = ?",
        &[Value::string(new), Value::string("F1")],
    )
    .unwrap();
    let read = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string("F1"))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(
        read.get("secretText").and_then(Value::as_str),
        Some(super::decrypt_failed())
    );
}

/// A sealed audit copy longer than the audit column takes is never clipped: the row holds a marker and its length
/// (plans/archive/Sealed-Secrets.md §3.2).
#[test]
fn a_long_audit_copy_is_a_marker_not_a_clipped_ciphertext() {
    let facade = secret_facade();
    facade.set_disable_audit_log(false);
    let mut held = facade.make_value("moqui.test.TestSecret").unwrap();
    held.set("fooId", Value::string("F2"));
    held.set("secretText", Value::string("x".repeat(5_000)));
    held.update(&facade).unwrap();
    let (_, _, new) = audit_copies(&facade, "F2").last().cloned().unwrap();
    let new = new.unwrap();
    assert!(new.starts_with(super::AUDIT_TOO_LONG), "{}", &new[..40.min(new.len())]);
    let length: usize = new[super::AUDIT_TOO_LONG.len()..].parse().unwrap();
    assert!(length > 4_000);
}

fn opened_count() -> u64 {
    super::OPENED.with(std::cell::Cell::get)
}

/// A find leaves each `v2` value as stored: a find that never reads an encrypted field decrypts nothing, a read of one
/// opens it once for that copy, and the entity cache keeps the stored text, which a value served from it opens again
/// (plans/archive/Sealed-Secrets.md §3.5).
#[test]
fn a_find_opens_an_encrypted_field_only_when_it_is_read_and_the_cache_keeps_ciphertext() {
    let facade = secret_facade();
    let before = opened_count();
    let found = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string("F1"))
        .use_cache(true)
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(found.get("fooId").and_then(Value::as_str), Some("F1"));
    assert_eq!(opened_count(), before, "a read of the key alone opens nothing");

    assert_eq!(found.get("secretText").and_then(Value::as_str), Some("secret one"));
    assert_eq!(found.get("secretText").and_then(Value::as_str), Some("secret one"));
    assert_eq!(opened_count(), before + 1, "opened once for the copy that read it");
    assert_eq!(
        found.fields().get("secretText").and_then(Value::as_str),
        Some("secret one")
    );
    assert_eq!(opened_count(), before + 1);

    // the cache answers the same row: it holds the stored text, and its copy opens again
    let cached = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string("F1"))
        .use_cache(true)
        .one()
        .unwrap()
        .unwrap();
    assert!(cached.shares_fields(&found), "served from the entity cache");
    let held = cached
        .stored_fields()
        .get("secretText")
        .and_then(Value::as_str)
        .unwrap();
    assert!(held.starts_with("v2:") && !held.contains("secret one"), "{held}");
    assert_eq!(cached.sealed_field("secretText").map(|field| field.stored), Some(held));
    assert_eq!(cached.get("secretText").and_then(Value::as_str), Some("secret one"));
    assert_eq!(opened_count(), before + 2);

    // a set field is the caller's text, and a write of a value read keeps the stored text of a field it did not set
    let mut copy = cached.clone();
    copy.set("lookupToken", Value::string("tok-9"));
    copy.update(&facade).unwrap();
    assert_eq!(stored_secret(&facade, "F1"), held);
    assert!(!copy.is_field_modified("secretText"));
    copy.set("secretText", Value::string("secret one"));
    assert!(!copy.is_field_modified("secretText"), "set to what it held, opened");
    assert!(copy.sealed_field("secretText").is_none());
}

/// An answer that leaves the server says of an encrypted field only whether it is set, for a view's alias of one too, and
/// opens none for it; an entity that hides nothing says so, and one built again is asked again.
#[test]
fn an_answer_says_only_whether_an_encrypted_field_is_set_and_opens_none() {
    use crate::entity::{query_rest, sensitive};
    let facade = secret_facade();
    let answered = |entity: &str, change: &dyn Fn(&mut crate::entity::EntityValue)| {
        let mut row = facade
            .find(entity)
            .unwrap()
            .eq("fooId", Value::string("F1"))
            .one()
            .unwrap()
            .unwrap();
        change(&mut row);
        let access = sensitive::generic_access(&facade, entity);
        query_rest::concealed_fields(&facade, &row, &access)
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let before = opened_count();
    for entity in ["moqui.test.TestSecret", "moqui.test.FooAndSecret"] {
        assert!(sensitive::hides_fields(&facade, entity), "{entity}");
        let fields = answered(entity, &|_| ());
        assert_eq!(fields.get("fooId"), Some(&Value::string("F1")), "{entity}");
        assert_eq!(fields.get("secretTextIsSet"), Some(&Value::Bool(true)), "{entity}");
        assert!(!fields.contains_key("secretText"), "{entity} {fields:?}");
    }
    assert_eq!(opened_count(), before, "nothing is decrypted for an answer");
    // never set in the record
    let fields = answered("moqui.test.TestSecret", &|_| ());
    assert_eq!(fields.get("lookupTokenIsSet"), Some(&Value::Bool(false)), "{fields:?}");
    // emptied in the copy that is answered: not said to be unset, nor told from one that had no value
    for empty in [Value::Null, Value::string("")] {
        for name in ["secretText", "lookupToken"] {
            let fields = answered("moqui.test.TestSecret", &|row| row.set(name, empty.clone()));
            assert!(
                !fields.contains_key(name) && !fields.contains_key(&format!("{name}IsSet")),
                "{name} {empty:?} {fields:?}"
            );
        }
    }
    assert!(
        sensitive::hides_fields(&facade, "moqui.security.UserAccount"),
        "a password field"
    );
    assert!(
        sensitive::hides_fields(&facade, "moqui.test.TestCustomView"),
        "aliases of custom fields"
    );
    for entity in ["moqui.test.Foo", "moqui.test.TestCustom", "moqui.test.NoSuchEntity"] {
        assert!(!sensitive::hides_fields(&facade, entity), "{entity}");
    }
}

/// With the keys gone, a value the cache keeps does not open: it holds no plaintext.
#[test]
fn a_cached_value_does_not_open_once_the_keys_are_gone() {
    let facade = secret_facade();
    let found = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string("F2"))
        .use_cache(true)
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(found.get("secretText").and_then(Value::as_str), Some("secret two"));
    let mut another = legacy_config();
    another.pass = "another pass".into();
    facade.set_crypt(another, Vec::new());
    facade.clear_field_keys();
    let cached = facade
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string("F2"))
        .use_cache(true)
        .one()
        .unwrap()
        .unwrap();
    assert!(cached.shares_fields(&found), "served from the entity cache");
    assert_eq!(
        cached.get("secretText").and_then(Value::as_str),
        Some(super::decrypt_failed())
    );
}

/// A field key source as a keyring is: it gives its keys, or says why not.
#[derive(Default)]
struct Source {
    answer: std::sync::Mutex<Answer>,
}

#[derive(Clone, Copy, Default)]
enum Answer {
    #[default]
    Keys,
    Unavailable,
    Refused,
}

impl crate::entity::FieldKeySource for Source {
    fn field_keys(
        &self,
        _facade: &EntityFacade,
        _pass_keys: &[(String, moqui_vault::keys::Key32)],
    ) -> Result<Option<crate::entity::crypto::FieldKeys>, crate::entity::FieldKeysError> {
        use crate::entity::FieldKeysError;
        use moqui_lib::error::Error;
        match *self.answer.lock().unwrap() {
            Answer::Keys => {
                let key = moqui_vault::keys::Key32::from_bytes([7u8; 32]);
                Ok(Some(crate::entity::crypto::FieldKeys::new("field.1", key).unwrap()))
            }
            Answer::Unavailable => Err(FieldKeysError::Unavailable(Error::new("no connection now"))),
            Answer::Refused => Err(FieldKeysError::Refused(Error::new("sealed"))),
        }
    }

    // each use asks for them again
    fn still_held(&self) -> bool {
        false
    }

    fn check_key_row(&self, _row: &crate::entity::EntityValue) -> Result<(), moqui_lib::error::Error> {
        Ok(())
    }
}

/// The keys held stay in use, to read and to write, while the source cannot read newer ones; a refusal drops them.
#[test]
fn field_keys_stay_in_use_until_a_reload_succeeds_or_is_refused() {
    let facade = crate::testing::open();
    let source = std::sync::Arc::new(Source::default());
    facade.set_field_key_source(source.clone());
    for id in ["F1", "F2"] {
        let mut foo = facade.make_value("moqui.test.Foo").unwrap();
        foo.set("fooId", Value::string(id));
        foo.create(&facade).unwrap();
    }
    let write = |id: &str| {
        let mut held = facade.make_value("moqui.test.TestSecret").unwrap();
        held.set("fooId", Value::string(id));
        held.set("secretText", Value::string("kept"));
        held.create(&facade)
    };
    let read = |id: &str| {
        let find = facade.find("moqui.test.TestSecret").unwrap();
        let find = find.eq("fooId", Value::string(id)).use_cache(false);
        find.one().unwrap().unwrap()
    };
    write("F1").unwrap();
    *source.answer.lock().unwrap() = Answer::Unavailable;
    write("F2").unwrap();
    for id in ["F1", "F2"] {
        assert_eq!(read(id).get("secretText").and_then(Value::as_str), Some("kept"), "{id}");
    }
    *source.answer.lock().unwrap() = Answer::Refused;
    assert!(read("F1").is_unreadable("secretText"));
    assert!(facade.field_keys().is_err());
    // none are held now, so there is nothing to go on with
    *source.answer.lock().unwrap() = Answer::Unavailable;
    assert!(facade.field_keys().is_err());
    *source.answer.lock().unwrap() = Answer::Keys;
    assert_eq!(read("F1").get("secretText").and_then(Value::as_str), Some("kept"));
}

/// A secret about to be used is its text, none when the row has none, and an error naming the row and never the value
/// when it could not be decrypted; a field that is not encrypted is never unreadable.
#[test]
fn a_secret_is_read_as_its_text_or_an_error_that_names_the_row() {
    let facade = secret_facade();
    let row = |id: &str| {
        let find = facade.find("moqui.test.TestSecret").unwrap();
        let find = find.eq("fooId", Value::string(id)).use_cache(false);
        find.one().unwrap().unwrap()
    };
    let readable = row("F1");
    assert!(!readable.is_unreadable("secretText") && !readable.is_unreadable("fooId"));
    assert_eq!(
        readable.secret_text("secretText").unwrap().as_deref(),
        Some("secret one")
    );
    assert_eq!(readable.secret_text("lookupToken").unwrap(), None);
    let mut another = legacy_config();
    another.pass = "another pass".into();
    facade.set_crypt(another, Vec::new());
    let unreadable = row("F1");
    assert!(unreadable.is_unreadable("secretText"));
    let err = unreadable.secret_text("secretText").unwrap_err();
    for part in ["secretText", "moqui.test.TestSecret", "F1"] {
        assert!(err.message().contains(part), "{err}");
    }
    assert!(!err.message().contains(super::decrypt_failed()), "{err}");
}

/// The placeholder is this process's own, and the one of another server or an earlier start is known by its beginning:
/// a write refuses each, and keeps what is stored.
#[test]
fn a_placeholder_is_known_whichever_process_made_it() {
    let here = super::decrypt_failed();
    assert!(here.len() > super::DECRYPT_FAILED_PREFIX.len());
    let elsewhere = format!("{}{}", super::DECRYPT_FAILED_PREFIX, "0".repeat(32));
    assert_ne!(here, elsewhere);
    assert!(super::is_decrypt_failed(here) && super::is_decrypt_failed(&elsewhere));
    assert!(!super::is_decrypt_failed("secret one") && !super::is_decrypt_failed(""));
    let facade = secret_facade();
    let stored = stored_secret(&facade, "F1");
    for text in [here, elsewhere.as_str()] {
        let mut back = facade.make_value("moqui.test.TestSecret").unwrap();
        back.set("fooId", Value::string("F1"));
        back.set("secretText", Value::string(text));
        let err = back.update(&facade).unwrap_err();
        assert!(err.message().contains("prevent data loss"), "{err}");
        assert_eq!(stored_secret(&facade, "F1"), stored);
    }
}

/// A row with a value that does not open is deleted as read, with that value's placeholder in it: a delete writes no field.
#[test]
fn a_row_whose_value_does_not_open_is_deleted() {
    let facade = secret_facade();
    stored_secret(&facade, "F1");
    let mut another = legacy_config();
    another.pass = "another pass".into();
    facade.set_crypt(another, Vec::new());
    let find = || {
        facade
            .find("moqui.test.TestSecret")
            .unwrap()
            .eq("fooId", Value::string("F1"))
            .use_cache(false)
            .one()
            .unwrap()
    };
    let row = find().unwrap();
    assert!(row.is_unreadable("secretText"));
    row.delete(&facade).unwrap();
    assert!(find().is_none());
}

/// With field encryption off, a whole `v2` envelope given on a write (a backup of a server that encrypts) is refused,
/// naming the field, not stored as if its ciphertext were the value; plain text is stored as given (batch 4 review).
#[test]
fn with_encryption_off_a_whole_envelope_is_refused() {
    let sealer = secret_facade();
    let envelope = stored_secret(&sealer, "F1");
    assert!(crate::entity::crypto::looks_sealed(&envelope), "{envelope}");
    let facade = crate::testing::open();
    let mut foo = facade.make_value("moqui.test.Foo").unwrap();
    foo.set("fooId", Value::string("F1"));
    foo.create(&facade).unwrap();
    let mut held = facade.make_value("moqui.test.TestSecret").unwrap();
    held.set("fooId", Value::string("F1"));
    held.set("secretText", Value::string(envelope));
    let err = held.create(&facade).unwrap_err();
    assert!(err.message().contains("secretText"), "{err}");
    let mut plain = facade.make_value("moqui.test.TestSecret").unwrap();
    plain.set("fooId", Value::string("F1"));
    plain.set("secretText", Value::string("v2:only looks like it"));
    plain.create(&facade).unwrap();
}

/// With no field key (a pass the framework refused, as a boot with no seal holds before `moqui operator init`), a row
/// that gives no encrypted value writes: the keys are asked for only to seal a value, as before the v2 format (the
/// browser build's seed data); one that gives a value is refused with the refusal's reason.
#[test]
fn a_row_with_no_encrypted_value_writes_with_no_field_key() {
    let facade = crate::testing::open();
    let mut refused = legacy_config();
    refused.pass = format!(
        "{}no field key on this boot",
        crate::entity::crypto::REFUSED_PASS_PREFIX
    );
    facade.set_crypt(refused, Vec::new());
    let mut plain = facade.make_value("moqui.test.TestSecret").unwrap();
    plain.set("fooId", Value::string("NOKEY1"));
    plain.create(&facade).unwrap();

    let mut secret = facade.make_value("moqui.test.TestSecret").unwrap();
    secret.set("fooId", Value::string("NOKEY2"));
    secret.set("secretText", Value::string("s"));
    let err = secret.create(&facade).unwrap_err();
    assert!(err.message().contains("no field key on this boot"), "{err}");
}

/// A read by key order gives the rows as their key sorts them, not as they were written, after an order it was given.
#[test]
fn order_by_key_orders_by_the_primary_key() {
    let facade = audit_facade();
    for id in ["KEY_C", "KEY_A", "KEY_B"] {
        make_account(
            &facade,
            id,
            &format!("{}name", if id == "KEY_A" { "z" } else { "a" }.to_owned() + id),
        );
    }
    let ids = |find: crate::entity::EntityFind| -> Vec<String> {
        let rows = find.list().unwrap();
        rows.iter()
            .filter_map(|row| row.get("userId"))
            .map(moqui_lib::object::to_plain_string)
            .filter(|id| id.starts_with("KEY_"))
            .collect()
    };
    let find = || facade.find("moqui.security.UserAccount").unwrap();
    assert_eq!(ids(find().order_by_key()), ["KEY_A", "KEY_B", "KEY_C"]);
    assert_eq!(ids(find().order_by("username", true).order_by_key())[0], "KEY_A");
}
