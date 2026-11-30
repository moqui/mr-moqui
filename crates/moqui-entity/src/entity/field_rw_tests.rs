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
    }
}

/// A field found by value (`index="blind"`) is compared with its stored form, which until the blind index is Java's
/// deterministic one, whatever the operator; another field's condition is left alone.
#[test]
fn a_blind_index_field_is_compared_with_its_stored_form() {
    let config = legacy_config();
    let sealed = Value::string(crate::entity::crypto::encrypt("v", &config).unwrap());
    let plain = || Value::string("v");
    let fields = [encrypted("token", true)];
    let context = ConditionSeal {
        entity: "test.Entity",
        fields: &fields,
        config: Some(&config),
    };
    let condition = Condition::and(vec![
        Condition::Equals("token".into(), plain()),
        Condition::In("token".into(), vec![plain()]),
        Condition::IgnoreCase(Box::new(Condition::Equals("token".into(), plain()))),
        Condition::Equals("other".into(), plain()),
    ]);
    let Condition::And(list) = context.apply(condition).unwrap() else {
        panic!("an and");
    };
    assert_eq!(list[0], Condition::Equals("token".into(), sealed.clone()));
    assert_eq!(list[1], Condition::In("token".into(), vec![sealed.clone()]));
    assert_eq!(
        list[2],
        Condition::IgnoreCase(Box::new(Condition::Equals("token".into(), sealed)))
    );
    assert_eq!(list[3], Condition::Equals("other".into(), plain()));
}

/// A v2 value's random nonce leaves nothing to compare: a condition that compares another encrypted field with a value
/// is refused, naming the field, whatever the operator, and a comparison with null is kept (plans/Sealed-Secrets.md
/// §3.2).
#[test]
fn a_condition_comparing_an_encrypted_field_with_a_value_is_refused() {
    let config = legacy_config();
    let fields = [encrypted("secret", false)];
    let context = ConditionSeal {
        entity: "test.Entity",
        fields: &fields,
        config: Some(&config),
    };
    for condition in [
        Condition::Equals("secret".into(), Value::string("v")),
        Condition::Like("secret".into(), Value::string("v%")),
        Condition::In("secret".into(), vec![Value::string("v")]),
        Condition::Not(Box::new(Condition::Between(
            "secret".into(),
            Value::string("a"),
            Value::string("b"),
        ))),
    ] {
        let err = context.apply(condition).unwrap_err();
        assert!(
            err.message()
                .contains("field secret of entity test.Entity is encrypted"),
            "{err}"
        );
    }
    let null = Condition::Equals("secret".into(), Value::Null);
    assert_eq!(context.apply(null.clone()).unwrap(), null);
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
    let facade = audit_facade();
    let mut grant = facade.make_value("moqui.security.UserGroupPermission").unwrap();
    grant.set("userGroupId", Value::string("AUDIT_GROUP"));
    grant.set("userPermissionId", Value::string("AUDIT_PERM"));
    grant.set("fromDate", Value::I64(0));
    grant.create(&facade).unwrap();

    let mut ended = facade.make_value("moqui.security.UserGroupPermission").unwrap();
    ended.set("userGroupId", Value::string("AUDIT_GROUP"));
    ended.set("userPermissionId", Value::string("AUDIT_PERM"));
    ended.set("fromDate", Value::I64(0));
    ended.set("thruDate", Value::I64(1_000));
    ended.update(&facade).unwrap();

    let rows = facade
        .find("moqui.security.UserGroupPermission")
        .unwrap()
        .eq("userGroupId", Value::string("AUDIT_GROUP"))
        .list()
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows
        .iter()
        .all(|row| row.get("thruDate").is_some_and(|value| !value.is_null())));
    let audits = facade
        .find("moqui.entity.EntityAuditLog")
        .unwrap()
        .eq("changedEntityName", Value::string("moqui.security.UserGroupPermission"))
        .eq("changedFieldName", Value::string("thruDate"))
        .list()
        .unwrap();
    assert_eq!(audits.len(), 1);
    assert!(audits
        .iter()
        .all(|row| row.get("oldValueText").is_none_or(Value::is_null)
            && row.get("newValueText").is_some_and(|value| !value.is_null())));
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
        Some(super::DECRYPT_FAILED)
    );
}
