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

use crate::context::ExecutionContextFactory;
use crate::entity::{EntityFacade, EntityList};
use crate::transaction::TransactionAttribute;
use moqui_lib::object::Value;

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
fn audit_stack_follows_create_update_and_scoped_contexts() {
    let facade = audit_facade();
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    assert!(facade.begin("moqui.security.UserAccount", None).unwrap());
    context.push("AT_OTHER", "data load", "all");
    context.push("AT_SERVICE", "create#Account", "create");
    write_username(&facade, "alice", true);
    context.pop().unwrap();
    assert_eq!(context.artifact_stack_names(), "data load");

    // A nested execution context must not pick up the outer context's stack.
    let inner = ExecutionContextFactory::test_context();
    {
        let _entered = inner.enter();
        let _authz = inner.disable_authz();
        inner.push("AT_SERVICE", "update#Account", "update");
        write_username(&facade, "alice2", false);
        assert_eq!(inner.artifact_stack_names(), "update#Account");
    }
    write_username(&facade, "alice3", false);
    assert_eq!(context.artifact_stack_names(), "data load");
    facade.commit("moqui.security.UserAccount").unwrap();

    // Stack capture must not move audit writes out of the entity's transaction.
    assert!(facade.begin("moqui.security.UserAccount", None).unwrap());
    write_username(&facade, "rolled-back", false);
    facade.rollback("moqui.security.UserAccount").unwrap();
    let audits = username_audits(&facade);
    assert_eq!(audits.len(), 3);
    for (username, expected) in [
        ("alice", "moqui.security.UserAccount, create#Account, data load"),
        ("alice2", "moqui.security.UserAccount, update#Account"),
        ("alice3", "moqui.security.UserAccount, data load"),
    ] {
        let row = audits
            .iter()
            .find(|row| row.get("newValueText").and_then(Value::as_str) == Some(username))
            .unwrap();
        assert_eq!(row.get("artifactStack").and_then(Value::as_str), Some(expected));
    }
}

#[test]
fn audit_stack_of_an_entered_empty_context_is_empty() {
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    assert_eq!((moqui_entity::hooks::get().stack_names)(), "");
}

#[test]
fn audit_stack_truncates_to_java_utf16_length() {
    let facade = audit_facade();
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let prefix = "moqui.security.UserAccount, ";
    // Non-BMP characters count as two Java string characters, not one Rust char or four bytes.
    let name = format!("{}😀tail", "é".repeat(3997 - prefix.len()));
    context.push("AT_OTHER", &name, "all");
    write_username(&facade, "alice", true);
    let audits = username_audits(&facade);
    let stack = audits
        .get(0)
        .unwrap()
        .get("artifactStack")
        .and_then(Value::as_str)
        .unwrap();
    assert_eq!(stack, format!("{prefix}{}😀t", "é".repeat(3997 - prefix.len())));
    assert_eq!(stack.encode_utf16().count(), 4000);
    context.pop().unwrap();

    // Java substring can split a surrogate pair. Rust strings represent that orphan lossily.
    context.push("AT_OTHER", &format!("{}😀", "a".repeat(3999 - prefix.len())), "all");
    write_username(&facade, "alice2", false);
    let audits = username_audits(&facade);
    let row = audits
        .iter()
        .find(|row| row.get("newValueText").and_then(Value::as_str) == Some("alice2"))
        .unwrap();
    let stack = row.get("artifactStack").and_then(Value::as_str).unwrap();
    assert_eq!(stack, format!("{prefix}{}\u{fffd}", "a".repeat(3999 - prefix.len())));
    assert_eq!(stack.encode_utf16().count(), 4000);
}

/// Each audit row says which transaction wrote it, one that code writes itself among them; one a data load brings says
/// what its data does. It is the same for the writes a transaction cache holds until the commit.
#[test]
fn an_audit_row_has_the_id_of_its_transaction() {
    audit_transactions(false);
    audit_transactions(true);
}

fn audit_transactions(cached: bool) {
    const LOG: &str = "moqui.entity.EntityAuditLog";
    let facade = audit_facade();
    let context = ExecutionContextFactory::test_context();
    context.factory().set_entity(facade.clone());
    let _entered = context.enter();
    let _authz = context.disable_authz();
    // two keys of a json field, so two rows
    let custom = |id: &str| {
        let fields = ["a", "b"].map(|key| (key.to_string(), Value::string("x")));
        let mut value = facade.make_value("moqui.test.TestCustom").unwrap();
        value.set("testId", Value::string(id));
        value.set("customFields", Value::Map(fields.into_iter().collect()));
        value.create(&facade).unwrap();
    };
    let by_hand = |id: &str| {
        crate::script::run_script(&format!(
            r#"ec.service.sync().name("create#{LOG}").parameters({{pkPrimaryValue: "{id}"}}).call()"#
        ))
        .unwrap();
    };
    // the ids in the rows of a record
    let of = |record: &str| {
        let find = facade.find(LOG).unwrap().eq("pkPrimaryValue", Value::string(record));
        let rows = find.list().unwrap();
        assert!(!rows.is_empty(), "{record}");
        let ids: std::collections::BTreeSet<String> = rows
            .iter()
            .map(|row| {
                row.get("changedInTransactionId")
                    .map(moqui_lib::object::to_plain_string)
            })
            .map(Option::unwrap_or_default)
            .collect();
        ids.into_iter().collect::<Vec<_>>().join(" ")
    };
    let tx = facade.transactions_for(LOG).unwrap();
    tx.begin(None).unwrap();
    if cached {
        // a call that joins with the cache leaves it on
        tx.run(TransactionAttribute::Cache, None, || Ok(())).unwrap();
    }
    assert_eq!(tx.transaction_cache_active(), cached);
    write_username(&facade, "first", true);
    custom("C1");
    by_hand("H1");
    tx.force_new(None).unwrap();
    custom("C2");
    tx.commit().unwrap();
    // a transaction joined is the same one, a suspended one is none
    tx.begin(None).unwrap();
    custom("C3");
    tx.commit().unwrap();
    tx.suspend().unwrap();
    custom("C4");
    tx.resume().unwrap();
    write_username(&facade, "second", false);
    tx.commit().unwrap();
    tx.begin(None).unwrap();
    custom("C5");
    tx.commit().unwrap();
    custom("C6");

    let first = of("AUDIT_STACK");
    assert!(first.len() > 22 && first.len() <= 40 && !first.contains(' '), "{first}");
    for record in ["C1", "H1", "C3"] {
        assert_eq!(of(record), first, "{record}");
    }
    let others: std::collections::BTreeSet<String> = ["C2", "C4", "C5", "C6"].into_iter().map(of).collect();
    assert_eq!(others.len(), 4, "{others:?}");
    assert!(
        others.iter().all(|id| *id != first && !id.contains(' ')),
        "{first}: {others:?}"
    );

    crate::script::run_script(&format!(
        r#"ec.entity.makeDataLoader().xmlText('<entity-facade-xml type="seed"><{LOG} auditHistorySeqId="L1" pkPrimaryValue="L1"/>'
            + '<{LOG} auditHistorySeqId="L2" pkPrimaryValue="L2" changedInTransactionId="theirs"/></entity-facade-xml>').load()"#
    ))
    .unwrap();
    assert_eq!((of("L1").as_str(), of("L2").as_str()), ("", "theirs"));
}
