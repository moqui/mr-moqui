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

/// A purge of the audit log that could not delete is an error that names the entity, and the next one deletes.
#[test]
fn an_audit_log_purge_that_could_not_delete_says_so() {
    const NAME: &str = "moqui.test.TestEntity";
    let facade = crate::testing::open();
    let context = crate::context::ExecutionContextFactory::test_context();
    context.factory().set_entity(facade.clone());
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let mut row = facade.make_value(AUDIT_LOG).unwrap();
    row.set("auditHistorySeqId", Value::string("PURGE_1"));
    row.set("changedEntityName", Value::string(NAME));
    row.set("changedDate", Value::Timestamp(jiff::Timestamp::UNIX_EPOCH));
    row.create(&facade).unwrap();
    let parameters = BTreeMap::from([
        ("entityNames".to_string(), Value::string(NAME)),
        ("daysToKeep".to_string(), Value::I64(30)),
        ("maxSeconds".to_string(), Value::I64(60)),
    ]);
    {
        let _failing = crate::testing::FailTable::new("entity_audit_log");
        let refused = purge_entity_audit_log(&parameters, &facade).unwrap_err();
        assert!(refused.to_string().contains(NAME), "{refused}");
    }
    let removed = purge_entity_audit_log(&parameters, &facade).unwrap();
    assert_eq!(removed.get("recordsRemoved"), Some(&Value::I64(1)));
}
