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

//! The grant writer serializes periods by business match even when the first grant does not yet exist.
//! Exercise the actual database lock on distinct connections with audit and ECA rules off.

#![cfg(all(unix, feature = "embedded-postgres"))]

use std::sync::{Arc, Barrier};

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::{PoolConfig, TransactionAttribute};
use moqui_host::db::embedded::EmbeddedCluster;
use moqui_host::db::entity_facade::open_entity_facade;
use moqui_lib::object::Value;

const MEMBER: &str = "moqui.security.UserGroupMember";
const PERMISSION: &str = "moqui.security.UserGroupPermission";
const PHONE: &str = "moqui.call.PhoneNumberUser";
const DIRECTOR: &str = "moqui.agent.AgentPresenterDirector";
const MAIL: &str = "moqui.basic.email.EmailAccountUser";

fn row(facade: &EntityFacade, entity: &str, id: &str, start: i64, end: Option<i64>) -> EntityValue {
    let mut value = facade.make_value(entity).unwrap();
    let (key, owner) = match entity {
        MEMBER => ("userGroupMemberId", "userGroupId"),
        PERMISSION => ("userGroupPermissionId", "userGroupId"),
        PHONE => ("phoneNumberUserId", "phoneNumber"),
        DIRECTOR => ("agentPresenterDirectorId", "presenterSessionId"),
        MAIL => ("emailAccountUserId", "emailAccountId"),
        _ => panic!("unexpected grant {entity}"),
    };
    if entity == PERMISSION {
        // A maximum-width permission plus its group exceeds the NamedLock column.
        value.set("userPermissionId", Value::string("P".repeat(255)));
    } else {
        value.set("userId", Value::string("PERIOD_SUBJECT"));
    }
    value.set(key, Value::string(id));
    value.set(owner, Value::string("PERIOD_GROUP"));
    value.set("fromDate", Value::I64(start));
    value.set("thruDate", end.map_or(Value::Null, Value::I64));
    value
}

#[test]
fn racing_first_grants_leave_exclusive_correctable_periods() {
    if !crate::common::own_process() {
        return;
    }
    let _serial = crate::common::serial();
    let dir = crate::common::temp_dir("moqui-grant-periods");
    let _guard = crate::common::DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (_cluster, driver) = EmbeddedCluster::start(&dir, 12).unwrap();
    let framework = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let facade = open_entity_facade(
        &framework,
        Arc::new(driver),
        PoolConfig {
            min: 0,
            max: 5,
            reserve: 1,
            ..Default::default()
        },
    )
    .unwrap();
    facade.set_disable_audit_log(true);
    let owners = [
        ("moqui.security.UserGroup", "userGroupId"),
        ("moqui.call.PhoneNumber", "phoneNumber"),
        ("moqui.agent.AgentPresenterSession", "presenterSessionId"),
        ("moqui.basic.email.EmailAccount", "emailAccountId"),
    ];
    let entities = [MEMBER, PERMISSION, PHONE, DIRECTOR, MAIL];
    let mut tables = vec!["moqui.server.NamedLock"];
    tables.extend(owners.map(|(name, _)| name));
    tables.extend(entities);
    facade.check_tables(&tables).unwrap();
    for (name, key) in owners {
        let mut owner = facade.make_value(name).unwrap();
        owner.set(key, Value::string("PERIOD_GROUP"));
        owner.create(&facade).unwrap();
    }
    for entity in entities {
        // Different ids and starts so uniqueness alone cannot serialize these writes.
        let barrier = Barrier::new(2);
        let outcomes = std::thread::scope(|threads| {
            [("A", 1000), ("B", 2000)]
                .map(|(id, start)| {
                    let facade = &facade;
                    let barrier = &barrier;
                    threads.spawn(move || {
                        let value = row(facade, entity, id, start, Some(4000));
                        barrier.wait();
                        value.create(facade)
                    })
                })
                .map(|thread| thread.join().unwrap())
        });
        assert_eq!(
            outcomes.iter().filter(|result| result.is_ok()).count(),
            1,
            "{outcomes:?}"
        );
        let error = outcomes.into_iter().find_map(Result::err).unwrap();
        assert!(error.to_string().contains("overlaps"), "{error}");
        let first = facade.find(entity).unwrap().list().unwrap();
        assert_eq!(first.len(), 1);
        let mut first = first.into_values().pop().unwrap();
        first.set("fromDate", Value::I64(0));
        first.update(&facade).unwrap();
        row(&facade, entity, "NEXT", 4000, Some(5000)).create(&facade).unwrap();
        row(&facade, entity, "LATER", 7000, None).create(&facade).unwrap();
        row(&facade, entity, "EMPTY", 1500, Some(1500)).create(&facade).unwrap();
        first.set("thruDate", Value::I64(4001));
        assert!(first.update(&facade).unwrap_err().to_string().contains("overlaps"));
        first.set("thruDate", Value::I64(3000));
        first.update(&facade).unwrap();
        assert!(row(&facade, entity, "REVERSED", 6500, Some(6000))
            .create(&facade)
            .is_err());
        // A transaction cache must not hide an overlapping insert in the same batch.
        let tx = facade.transactions_for(entity).unwrap();
        let err = tx
            .run(TransactionAttribute::Cache, None, || {
                facade.create_values(
                    entity,
                    [
                        row(&facade, entity, "X", 5000, Some(6500)),
                        row(&facade, entity, "Y", 6000, Some(7000)),
                    ],
                )
            })
            .unwrap_err();
        assert!(err.to_string().contains("overlaps"), "{err}");
        assert_eq!(facade.find(entity).unwrap().list().unwrap().len(), 4);
    }
}
