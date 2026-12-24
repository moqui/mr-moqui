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

//! Entity filter timings and allocations: finds and writes under a grant whose filter set is of an application's size
//! ([`OTHER_FILTERS`] on other entities), for an entity the set has nothing for, one it holds by a field of its own, one
//! held as its header is (`relationship@filter-through`), one held as a part of that, one held by either of two, and two
//! held by the records that name them: by a list of their ids that the map reads, and by `_exists`.
//!
//! Out of the default `cargo test` link, and ignored so naming the binary does not start a postmaster.
//!
//! ```text
//! CARGO_PROFILE_RELEASE_DEBUG=1 cargo test --release -p moqui-host --test filter_speed -- --ignored --nocapture
//! ```
//!
//! `FILTER_SPEED_CALLS` (default 500) and `FILTER_SPEED_BATCHES` (default 5) size it. Each entity has [`ORDERS`] orders
//! of [`PARTS`] rows, every second order the user's. See `speed/mod.rs` for the columns; `SPEED_PG_HOST` runs it on an
//! external Postgres (`speed::SpeedDb`). Finds are in one transaction for the batch, and so are the writes of a row, but
//! for the rows that say another.

#![cfg(all(unix, feature = "embedded-postgres"))]

mod speed;

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::{BootOptions, ExecutionContextFactory, Executor};
use moqui_core::driver::DbDriver;
use moqui_core::entity::load_feed::{load_entity_data, LoadOptions};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::PoolConfig;
use moqui_host::db::entity_facade::{attach, open_entity_facade};
use moqui_lib::object::Value;

use speed::{env_usize, DirGuard, Rows};

const WARMUP: usize = 8;
const USER: &str = "speed.filter";
const OTHER_FILTERS: usize = 250;
const ORDERS: usize = 200;
const PARTS: usize = 50;
const ORDER: &str = "speed.hold.Order";
const ASSET: &str = "speed.hold.Asset";

/// The entities timed, each with the same fields and rows, and what holds them.
const TIMED: [(&str, &str); 7] = [
    ("speed.hold.Free", "no rule"),
    ("speed.hold.Own", "own field"),
    ("speed.hold.Part", "one parent"),
    ("speed.hold.Note", "chain of two"),
    ("speed.hold.Reservation", "any of two"),
    ("speed.hold.Listed", "a list of ids"),
    ("speed.hold.Named", "a record that names it"),
];

/// Names the orders a party has a part in: the owner, and [`GUESTS`] others for each.
const MEMBER: &str = "speed.hold.Member";
const GUESTS: usize = 3;

const FIELDS: &str = r#"<field name="rowId" type="id" is-pk="true"/><field name="orderId" type="id"/>
    <field name="assetId" type="id"/><field name="partId" type="id"/><field name="ownerPartyId" type="id"/>
    <field name="rowName" type="text-medium"/>"#;

fn entities() -> String {
    let header = |name: &str, key: &str| {
        format!(
            r#"<entity entity-name="{name}" package="speed.hold"><field name="{key}" type="id" is-pk="true"/>
            <field name="ownerPartyId" type="id"/></entity>"#
        )
    };
    let timed = |name: &str, marks: &str| {
        format!(
            r#"<entity entity-name="{name}" package="speed.hold">{FIELDS}{marks}
            <index name="{name}_ORDER_SPD"><index-field name="orderId"/></index></entity>"#
        )
    };
    let mark = |related: &str, through: &str, keys: &str| {
        format!(
            r#"<relationship type="one-nofk" related="speed.hold.{related}" filter-through="{through}">{keys}</relationship>"#
        )
    };
    let part_key = r#"<key-map field-name="partId" related="rowId"/>"#;
    [
        "<entities>".to_string(),
        header("Order", "orderId"),
        header("Asset", "assetId"),
        r#"<entity entity-name="Member" package="speed.hold"><field name="orderId" type="id" is-pk="true"/>
            <field name="partyId" type="id" is-pk="true"/></entity>"#
            .to_string(),
        timed("Free", ""),
        timed("Own", ""),
        timed("Part", &mark("Order", "all", "")),
        timed("Note", &mark("Part", "all", part_key)),
        timed("Reservation", &(mark("Order", "any", "") + &mark("Asset", "any", ""))),
        timed("Listed", ""),
        timed("Named", ""),
        "</entities>".to_string(),
    ]
    .join("\n")
}

#[test]
#[ignore = "entity filter timings: cargo test --release -p moqui-host --test filter_speed -- --ignored --nocapture"]
fn filter_speed() {
    speed::warn_if_debug("filter_speed");
    moqui_host::logging::install_with_console(Some(tracing::Level::WARN));
    let calls = env_usize("FILTER_SPEED_CALLS", 500);
    let batches = env_usize("FILTER_SPEED_BATCHES", 5);
    moqui_lib::env::set_property("moqui_conf__service_facade__scheduled_job_check_time", "0");

    let runtime = speed::temp_dir("filter-speed-rt");
    let cluster_dir = speed::temp_dir("filter-speed-pg");
    let model = speed::temp_dir("filter-speed-fw");
    let _guards = (
        DirGuard(runtime.clone()),
        DirGuard(cluster_dir.clone()),
        DirGuard(model.clone()),
    );
    std::fs::create_dir_all(&runtime).expect("runtime dir");
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    model_dir(&framework, &model);
    let (cluster, driver) = speed::SpeedDb::start(&cluster_dir, 20);
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let options = BootOptions {
        executor: Executor::Inline,
        ..BootOptions::default()
    };
    let factory = ExecutionContextFactory::boot_with_options(&runtime, &framework, options).expect("boot");
    let facade = open_entity_facade(&model, Arc::clone(&driver), pool()).expect("open entity facade");
    attach(&factory, facade.clone());
    facade.check_all_tables().expect("check tables");

    {
        let context = factory.new_context();
        let _entered = context.enter();
        {
            let _authz = context.disable_authz();
            seed(&facade, &runtime);
            moqui_core::user::internal_login_user(USER).expect("login");
        }
        context.user_context().insert(
            "filterOrgIds".to_string(),
            Value::List(vec![Value::string("ORG0"), Value::string("ORG2")]),
        );
        println!();
        println!(
            "entity filters, {calls} calls x {batches} batches, warmup {WARMUP}. A grant with {OTHER_FILTERS} filters on \
             other entities; {ORDERS} orders of {PARTS} rows, half of them the user's."
        );
        for (entity, held_by) in TIMED {
            println!("\n== {entity}: {held_by}");
            let mut rows = Rows::default();
            one_batch(&facade, entity, WARMUP, 0, &mut rows);
            rows.record = true;
            for batch in 1..=batches {
                eprintln!("  batch {batch}/{batches}");
                one_batch(&facade, entity, calls, batch, &mut rows);
            }
            rows.print();
        }
    }

    drop(factory);
    drop(facade);
    drop(driver);
    drop(cluster);
}

fn pool() -> PoolConfig {
    PoolConfig {
        min: 1,
        max: 4,
        reserve: 1,
        acquire_timeout: Duration::from_secs(30),
        ..Default::default()
    }
}

/// The framework's conf and entities, and those timed here.
fn model_dir(framework: &Path, model: &Path) {
    std::fs::create_dir_all(model.join("conf")).expect("conf dir");
    std::fs::create_dir_all(model.join("entity")).expect("entity dir");
    let conf = "conf/MoquiDefaultConf.xml";
    std::fs::copy(framework.join(conf), model.join(conf)).expect("copy the conf");
    for entry in std::fs::read_dir(framework.join("entity")).expect("entity files") {
        let path = entry.expect("entity file").path();
        if let Some(name) = path.file_name().filter(|_| path.is_file()) {
            std::fs::copy(&path, model.join("entity").join(name)).expect("copy an entity file");
        }
    }
    std::fs::write(model.join("entity/SpeedHoldEntities.xml"), entities()).expect("entity file");
}

fn one_batch(facade: &EntityFacade, entity: &str, calls: usize, batch: usize, rows: &mut Rows) {
    let lists = (calls / 10).max(1);
    facade.begin(entity, None).expect("begin");
    rows.run("one by key", calls, || {
        for index in 0..calls {
            let found = find(facade, entity)
                .eq("rowId", Value::string(row_id(own_order(index), index % PARTS)))
                .one()
                .expect("one");
            assert!(black_box(found).is_some());
        }
    });
    rows.run(&format!("list the {PARTS} of one order"), lists, || {
        for index in 0..lists {
            let found = find(facade, entity)
                .eq("orderId", Value::string(order_id(own_order(index))))
                .list()
                .expect("list");
            assert_eq!(black_box(found).len(), PARTS);
        }
    });
    rows.run("page of 50 of all, in order", lists, || {
        for index in 0..lists {
            let found = find(facade, entity)
                .order_by("rowId", false)
                .limit(50)
                .offset(i64::try_from(index % 20).unwrap_or(0) * 50)
                .list()
                .expect("page");
            assert_eq!(black_box(found).len(), 50);
        }
    });
    rows.run("count all", lists, || {
        for _ in 0..lists {
            assert!(black_box(find(facade, entity).count().expect("count")) >= 1);
        }
    });
    facade.commit(entity).expect("commit");

    let made = |index: usize| row(facade, entity, own_order(index), &format!("n{batch}-{index}"));
    facade.begin(entity, None).expect("begin");
    let mut values = rows.run("create, each of another order", calls, || {
        (0..calls)
            .map(|index| {
                let mut value = made(index);
                value.create(facade).expect("create");
                value
            })
            .collect::<Vec<EntityValue>>()
    });
    rows.run("update a name", calls, || {
        for value in &mut values {
            value.set("rowName", Value::string("Changed"));
            value.update(facade).expect("update");
        }
    });
    rows.run("delete", calls, || {
        for value in &values {
            value.delete(facade).expect("delete");
        }
    });
    facade.commit(entity).expect("commit");

    let orders = (calls / 100).max(1);
    let mut under_one: Vec<EntityValue> = Vec::new();
    rows.run("transaction: 100 creates of one order", orders, || {
        for order in 0..orders {
            facade.begin(entity, None).expect("begin");
            for index in 0..100 {
                let mut value = row(facade, entity, own_order(order), &format!("o{batch}-{order}-{index}"));
                value.create(facade).expect("create");
                under_one.push(value);
            }
            facade.commit(entity).expect("commit");
        }
    });
    facade.begin(entity, None).expect("begin");
    for value in &under_one {
        value.delete(facade).expect("delete");
    }
    facade.commit(entity).expect("commit");
}

fn find(facade: &EntityFacade, entity: &str) -> moqui_core::entity::EntityFind {
    facade.find(entity).expect("find").use_cache(false)
}

/// An order of the user's.
fn own_order(index: usize) -> usize {
    (index * 2) % ORDERS
}

fn order_id(order: usize) -> String {
    format!("O{order:04}")
}

fn row_id(order: usize, part: usize) -> String {
    format!("{}-{part:03}", order_id(order))
}

/// Orders are of the user's organization and another in turn, the user's of ORG0 and ORG2.
fn owner(order: usize) -> String {
    format!("ORG{}", order % 4)
}

fn row(facade: &EntityFacade, entity: &str, order: usize, id: &str) -> EntityValue {
    let mut value = facade.make_value(entity).expect("make value");
    value.set("rowId", Value::string(id));
    value.set("orderId", Value::string(order_id(order)));
    value.set("assetId", Value::string(order_id(order)));
    value.set("partId", Value::string(row_id(order, 0)));
    value.set("ownerPartyId", Value::string(owner(order)));
    value.set("rowName", Value::string("Speed row"));
    value
}

fn store(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).expect("make value");
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap_or_else(|err| panic!("{entity}: {err}"));
}

/// The user and the grant with its filter set, as the data file they are loaded from: grants are not written directly.
fn grant_data() -> String {
    let filter = |id: &str, entity: &str, map: &str| {
        format!(
            r#"<moqui.security.EntityFilter entityFilterId="{id}" entityFilterSetId="SPEED_ORG" entityName="{entity}"
                filterMap="{map}"/>"#
        )
    };
    let others = (0..OTHER_FILTERS).map(|index| format!("speed.other.Entity{index}"));
    let held = [ORDER, ASSET, "speed.hold.Own"].map(String::from);
    let mut filters: Vec<String> = held
        .into_iter()
        .chain(others)
        .enumerate()
        .map(|(index, entity)| {
            filter(
                &format!("SPEED_ORG_{index}"),
                &entity,
                "({ ownerPartyId: filterOrgIds })",
            )
        })
        .collect();
    let listed = "({ orderId: Array.from(ec.entity.find('speed.hold.Member').condition('partyId', 'in', filterOrgIds)\
                  .disableAuthz().list(), row => row.orderId) })"
        .replace('>', "&gt;");
    let named = "({ _exists: 'speed.hold.Member', _on: { orderId: 'orderId' }, _where: { partyId: filterOrgIds } })";
    filters.push(filter("speed.hold.Listed", "speed.hold.Listed", &listed));
    filters.push(filter("speed.hold.Named", "speed.hold.Named", named));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<entity-facade-xml type="seed">
    <moqui.security.UserAccount userId="SPEED_FILTER" username="{USER}"/>
    <moqui.security.UserGroup userGroupId="ALL_USERS"/>
    <moqui.security.ArtifactGroup artifactGroupId="SPEED_HOLD"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="SPEED_HOLD" artifactName="speed\.hold\..*"
            artifactTypeEnumId="AT_ENTITY" nameIsPattern="Y"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="SPEED_HOLD_AUTHZ" userGroupId="ALL_USERS" artifactGroupId="SPEED_HOLD"
            authzTypeEnumId="AUTHZT_ALLOW" authzActionEnumId="AUTHZA_ALL"/>
    <moqui.security.EntityFilterSet entityFilterSetId="SPEED_ORG" organizationScope="Member"/>
    {}
    <moqui.security.ArtifactAuthzFilter artifactAuthzId="SPEED_HOLD_AUTHZ" entityFilterSetId="SPEED_ORG"/>
</entity-facade-xml>
"#,
        filters.join("\n    ")
    )
}

/// The user, the grant with its filter set, and the rows.
fn seed(facade: &EntityFacade, directory: &Path) {
    let file = directory.join("FilterSpeedData.xml");
    std::fs::write(&file, grant_data()).expect("grant data");
    let location = file.display().to_string();
    // the framework's own data is not loaded: its enumerations are stood in for
    let options = LoadOptions {
        dummy_fks: true,
        ..LoadOptions::default()
    };
    let loaded = load_entity_data(facade, &location, &options).expect("load the grant");
    assert!(loaded.failures.is_empty(), "load the grant: {:?}", loaded.failures);

    facade.begin(ORDER, None).expect("begin");
    for order in 0..ORDERS {
        let (id, owner) = (order_id(order), owner(order));
        store(facade, ORDER, &[("orderId", &id), ("ownerPartyId", &owner)]);
        store(facade, ASSET, &[("assetId", &id), ("ownerPartyId", &owner)]);
        store(facade, MEMBER, &[("orderId", &id), ("partyId", &owner)]);
        for guest in 0..GUESTS {
            store(
                facade,
                MEMBER,
                &[("orderId", &id), ("partyId", &format!("GUEST{guest}"))],
            );
        }
    }
    for (entity, _) in TIMED {
        let values = (0..ORDERS * PARTS).map(|index| {
            let (order, part) = (index / PARTS, index % PARTS);
            row(facade, entity, order, &row_id(order, part))
        });
        facade.create_values(entity, values).expect("rows");
    }
    facade.commit(ORDER).expect("commit");
}
