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

//! The entity database a conf names (A3 of the plan): `database-conf-name="postgres"` (by its environment name) loads into that
//! server, here a second embedded cluster reached through its socket directory, and starts no
//! postmaster in the cluster directory. It sets process properties, so it holds the serial lock.

#![cfg(all(unix, feature = "embedded-postgres"))]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::common::load_data;
use moqui_core::driver::DbDriver;
use moqui_core::entity::cache::{enter_sim, exit_sim};
use moqui_core::transaction::{PoolConfig, TransactionManager};
use moqui_host::db::embedded::EmbeddedCluster;
use moqui_host::db::entity_facade::open_entity_facade;
use moqui_host::LoadFlags;
use moqui_lib::object::Value;

#[test]
fn an_external_postgres_from_the_conf_is_loaded_and_no_postmaster_starts() {
    if !crate::common::own_process() {
        return;
    }
    let _serial = crate::common::serial();
    // The properties name this test's server, and no other test may start on it.
    let _properties = crate::common::PropertyReset::of(&[
        "moqui_conf__entity_facade__datasource__TRANSACTIONAL__database_conf_name",
        "moqui_conf__entity_facade__datasource__TRANSACTIONAL__host",
        "moqui_conf__entity_facade__datasource__TRANSACTIONAL__port",
        "moqui_conf__entity_facade__datasource__TRANSACTIONAL__user",
        "moqui_conf__entity_facade__datasource__TRANSACTIONAL__password",
        "moqui_conf__entity_facade__datasource__TRANSACTIONAL__database",
    ]);
    let server_dir = temp_dir("moqui-ext");
    let runtime = temp_dir("moqui-ext-rt");
    let cluster_dir = temp_dir("moqui-ext-unused");
    let _guards = (
        DirGuard(server_dir.clone()),
        DirGuard(runtime.clone()),
        DirGuard(cluster_dir.clone()),
    );
    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::create_dir_all(&server_dir).unwrap();
    let (server, driver) = EmbeddedCluster::start(&server_dir, 20).unwrap();
    let (user, password) = server.app_login();

    for (name, value) in [
        (
            "moqui_conf__entity_facade__datasource__TRANSACTIONAL__database_conf_name",
            "postgres",
        ),
        (
            "moqui_conf__entity_facade__datasource__TRANSACTIONAL__host",
            server.data_dir().to_str().unwrap(),
        ),
        ("moqui_conf__entity_facade__datasource__TRANSACTIONAL__port", "5432"),
        (
            "moqui_conf__entity_facade__datasource__TRANSACTIONAL__user",
            user.as_str(),
        ),
        (
            "moqui_conf__entity_facade__datasource__TRANSACTIONAL__password",
            password.trim(),
        ),
        (
            "moqui_conf__entity_facade__datasource__TRANSACTIONAL__database",
            "moqui",
        ),
    ] {
        moqui_lib::env::set_property(name, value.to_string());
    }
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let report = load_data(&runtime, &framework, &cluster_dir, &LoadFlags::default());
    assert!(report.enumeration > 0, "enumeration {}", report.enumeration);
    assert!(
        !cluster_dir.join("data").exists(),
        "an external datasource started a postmaster in {}",
        cluster_dir.display()
    );

    let mut conn = driver.connect().unwrap();
    let rows = conn.query("SELECT COUNT(*) AS n FROM enumeration", &[]).unwrap();
    let count = match rows[0].get("n") {
        Some(Value::I64(n)) => *n,
        other => panic!("count {other:?}"),
    };
    assert_eq!(count, report.enumeration);
    drop(conn);
    drop(server);
}

/// A foreign key is found by its columns, whatever its name, as Java's `foreignKeyExists` (P3-21): after the key is
/// renamed, as MySQL names a `name_fk` key `{table}_ibfk_N`, the check of a new facade adds no second one.
#[test]
fn a_foreign_key_under_another_name_is_not_added_again() {
    let _lock = crate::common::shared();
    let dir = temp_dir("moqui-fk");
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let pool = || PoolConfig {
        min: 0,
        max: 4,
        reserve: 1,
        acquire_timeout: Duration::from_secs(30),
        ..Default::default()
    };
    let names = ["moqui.basic.EnumerationType", "moqui.basic.Enumeration"];
    let facade = open_entity_facade(&framework, Arc::clone(&driver), pool()).unwrap();
    facade.check_tables(&names).unwrap();
    drop(facade);

    let keys = || {
        let mut conn = driver.connect().unwrap();
        let rows = conn
            .query(
                "SELECT c.conname AS name FROM pg_constraint c JOIN pg_class cl ON cl.oid = c.conrelid \
                 JOIN pg_class rf ON rf.oid = c.confrelid \
                 WHERE c.contype = 'f' AND cl.relname = 'enumeration' AND rf.relname = 'enumeration_type'",
                &[],
            )
            .unwrap();
        rows.iter()
            .filter_map(|row| row.get("name").and_then(Value::as_str).map(str::to_string))
            .collect::<Vec<_>>()
    };
    let before = keys();
    assert_eq!(before.len(), 1, "{before:?}");
    let mut conn = driver.connect().unwrap();
    conn.execute(
        &format!(
            "ALTER TABLE enumeration RENAME CONSTRAINT \"{}\" TO enumeration_ibfk_1",
            before[0]
        ),
        &[],
    )
    .unwrap();
    drop(conn);

    let facade = open_entity_facade(&framework, Arc::clone(&driver), pool()).unwrap();
    facade.check_tables(&names).unwrap();
    drop(facade);
    assert_eq!(keys(), ["enumeration_ibfk_1"]);
    drop(cluster);
}

/// Big-Reviews1 4.2 on Postgres: `like` on a `text-fts` field is SQL `LIKE`, the pattern as given, case and all;
/// `contains`, `not-contains` and `begins` take the text as typed, its `%`, `_` and `!` too; and the full-text search of
/// the generated column is `full_text`.
#[test]
fn like_contains_and_begins_on_a_text_fts_field_on_postgres() {
    let _lock = crate::common::shared();
    let dir = temp_dir("moqui-fts");
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let facade = open_entity_facade(
        &framework,
        Arc::clone(&driver),
        PoolConfig {
            min: 0,
            max: 4,
            reserve: 1,
            acquire_timeout: Duration::from_secs(30),
            ..Default::default()
        },
    )
    .unwrap();
    facade.check_tables(&["moqui.test.TestFts"]).unwrap();
    use moqui_core::entity::Condition;
    for (id, body) in [
        ("F1", "The big warehouse on the river"),
        ("F2", "A small warehouse"),
        ("F3", "Big boats 50% off"),
        ("F4", "合同管理手册"),
        ("F5", "Big boats 50 off_road!"),
    ] {
        let mut row = facade.make_value("moqui.test.TestFts").unwrap();
        row.set("testFtsId", Value::string(id));
        row.set("body", Value::string(body));
        row.create(&facade).unwrap();
    }
    let ids = |condition: Condition| {
        let mut ids: Vec<String> = facade
            .find("moqui.test.TestFts")
            .unwrap()
            .condition(condition)
            .list()
            .unwrap()
            .iter()
            .filter_map(|row| row.get("testFtsId").and_then(Value::as_str).map(str::to_string))
            .collect();
        ids.sort();
        ids
    };
    let text = Value::string;
    assert_eq!(ids(Condition::like("body", text("%warehouse%"))), ["F1", "F2"]);
    assert!(ids(Condition::like("body", text("%BIG warehouse%"))).is_empty());
    assert_eq!(ids(Condition::like("body", text("%big warehouse%"))), ["F1"]);
    assert_eq!(
        ids(Condition::not_like("body", text("%warehouse%"))),
        ["F3", "F4", "F5"]
    );
    assert_eq!(ids(Condition::like("body", text("Big%"))), ["F3", "F5"]);
    assert_eq!(ids(Condition::like("body", text("%50%off%"))), ["F3", "F5"]);
    assert_eq!(ids(Condition::like("body", text("%合同管理%"))), ["F4"]);

    assert_eq!(ids(Condition::contains("body", text("50% off"))), ["F3"]);
    assert_eq!(ids(Condition::contains("body", text("_"))), ["F5"]);
    assert_eq!(ids(Condition::contains("body", text("road!"))), ["F5"]);
    assert_eq!(ids(Condition::contains("body", text("合同"))), ["F4"]);
    assert_eq!(
        ids(Condition::not_contains("body", text("%"))),
        ["F1", "F2", "F4", "F5"]
    );
    assert_eq!(ids(Condition::begins("body", text("Big"))), ["F3", "F5"]);
    assert_eq!(ids(Condition::begins("body", text("Big boats 50%"))), ["F3"]);
    assert_eq!(
        ids(Condition::ignore_case(Condition::contains("body", text("WAREHOUSE")))),
        ["F1", "F2"]
    );
    assert_eq!(ids(Condition::full_text("body", text("warehouses"))), ["F1", "F2"]);
    drop(facade);
    drop(cluster);
}

/// A row held by one of two records, on Postgres: with an empty key in the row too, in a page, a count and an update by
/// condition, and the rows that neither holds.
#[test]
fn a_row_is_held_by_one_of_two_records_on_postgres() {
    use moqui_db::sql::{Condition, Exists, FieldRef};
    let _lock = crate::common::shared();
    let dir = temp_dir("moqui-held");
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let facade = open_entity_facade(&framework, Arc::clone(&driver), pool()).unwrap();
    let (kind, enumeration) = ("moqui.basic.EnumerationType", "moqui.basic.Enumeration");
    facade.check_tables(&[kind, enumeration]).unwrap();
    let put = |entity: &str, fields: &[(&str, &str)]| {
        let mut row = facade.make_value(entity).unwrap();
        for (name, value) in fields {
            row.set(*name, Value::string(*value));
        }
        row.create(&facade).unwrap();
    };
    for (id, whose) in [("HA", "ME"), ("HB", "OTHER")] {
        put(kind, &[("enumTypeId", id), ("description", whose)]);
    }
    for (id, fields) in [
        ("H1", &[("enumTypeId", "HA"), ("relatedEnumTypeId", "HB")][..]),
        ("H2", &[("enumTypeId", "HB"), ("relatedEnumTypeId", "HA")]),
        ("H3", &[("relatedEnumTypeId", "HA")]),
        ("H4", &[("enumTypeId", "HB")]),
        ("H5", &[]),
    ] {
        let mut all = vec![("enumId", id)];
        all.extend(fields);
        put(enumeration, &all);
    }
    let held = |field: &str| -> Condition {
        let keys = vec![(FieldRef::new(field), "enumTypeId".to_string())];
        let mine = Condition::equals("description", Value::string("ME"));
        Exists::new(facade.shared_model(), kind, keys, mine).into()
    };
    let any = Condition::or(vec![held("enumTypeId"), held("relatedEnumTypeId")]);
    let find = |condition: &Condition| facade.find(enumeration).unwrap().condition(condition.clone());
    let ids = |condition: &Condition| -> Vec<String> {
        let page = find(condition).order_by("enumId", false).limit(3).list().unwrap();
        page.iter()
            .filter_map(|row| row.get("enumId").and_then(Value::as_str).map(str::to_string))
            .collect()
    };
    assert_eq!(ids(&any), ["H1", "H2", "H3"]);
    assert_eq!(find(&any).count().unwrap(), 3);
    let code = [("enumCode".to_string(), Value::string("held"))];
    assert_eq!(find(&any).update_all(code).unwrap(), 3);
    assert_eq!(ids(&Condition::negate(any)), ["H4", "H5"]);
    drop(facade);
    drop(cluster);
}

/// A `TestFts` row created in a sim is found by a `LIKE` of both of its tokens, and a select on the production
/// database does not see it.
#[test]
fn a_text_fts_row_written_in_a_sim_is_found_by_both_tokens_and_not_on_production() {
    let _lock = crate::common::shared();
    let main_dir = temp_dir("moqui-fts-sim");
    let overlay_dir = temp_dir("moqui-fts-overlay");
    let _main_guard = DirGuard(main_dir.clone());
    let _overlay_guard = DirGuard(overlay_dir.clone());
    std::fs::create_dir_all(&main_dir).unwrap();
    std::fs::create_dir_all(&overlay_dir).unwrap();
    let (main_cluster, main_driver) = EmbeddedCluster::start(&main_dir, 20).unwrap();
    let (overlay_cluster, overlay_driver) = EmbeddedCluster::start(&overlay_dir, 20).unwrap();
    let main_driver: Arc<dyn DbDriver> = Arc::new(main_driver);
    let overlay_driver: Arc<dyn DbDriver> = Arc::new(overlay_driver);
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let facade = open_entity_facade(&framework, Arc::clone(&main_driver), pool()).unwrap();
    facade.set_sim_transactions(Some(TransactionManager::new(overlay_driver, pool()).unwrap()));
    facade.check_tables(&["moqui.test.TestFts"]).unwrap();

    enter_sim(&facade).unwrap();
    let mut row = facade.make_value("moqui.test.TestFts").unwrap();
    row.set("testFtsId", Value::string("FTSHOLD"));
    row.set("body", Value::string("overlay hello"));
    row.create(&facade).unwrap();

    use moqui_core::entity::Condition;
    let found = facade
        .find("moqui.test.TestFts")
        .unwrap()
        .eq("testFtsId", Value::string("FTSHOLD"))
        .condition(Condition::like("body", Value::string("%overlay hello%")))
        .one()
        .unwrap()
        .expect("sim row");
    assert_eq!(found.get("body").and_then(Value::as_str), Some("overlay hello"));
    let mut conn = main_driver.connect().unwrap();
    let production = conn
        .query(
            "SELECT test_fts_id FROM test_fts WHERE test_fts_id = ?",
            &[Value::string("FTSHOLD")],
        )
        .unwrap();
    assert!(production.is_empty(), "{production:?}");
    drop(conn);
    exit_sim(&facade).unwrap();
    drop(facade);
    drop(main_cluster);
    drop(overlay_cluster);
}

/// A `LIKE` of only `%` or only a short token finds the row, and `%mixed case%` finds `Mixed Case` only ignoring case.
#[test]
fn a_short_or_wildcard_like_on_a_text_fts_field_is_sql_like() {
    let _lock = crate::common::shared();
    let dir = temp_dir("moqui-fts-like");
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let facade = open_entity_facade(&framework, driver, pool()).unwrap();
    facade.check_tables(&["moqui.test.TestFts"]).unwrap();
    let mut row = facade.make_value("moqui.test.TestFts").unwrap();
    row.set("testFtsId", Value::string("FTSSHORT"));
    row.set("body", Value::string("Zz abQxyz Mixed Case"));
    row.create(&facade).unwrap();

    use moqui_core::entity::Condition;
    let hits = |condition: Condition| {
        facade
            .find("moqui.test.TestFts")
            .unwrap()
            .eq("testFtsId", Value::string("FTSSHORT"))
            .condition(condition)
            .list()
            .unwrap()
            .len()
    };
    let like = |pattern: &str| Condition::like("body", Value::string(pattern));
    assert_eq!(hits(like("%")), 1);
    assert_eq!(hits(like("%Zz%")), 1);
    assert_eq!(hits(like("%mixed case%")), 0);
    assert_eq!(hits(Condition::ignore_case(like("%mixed case%"))), 1);
    drop(facade);
    drop(cluster);
}

/// Epoch 0 on `moqui.test.TestEntity` comes back as the same timestamp millis, local time, and local date. The session
/// zone is `Pacific/Kiritimati`. The datasource has no time zone: each connection runs `SET TIME ZONE 'UTC'`, so this
/// is not Java's `Pacific/Pago_Pago` (`US/Samoa`) database calendar.
#[test]
fn epoch_zero_date_time_and_timestamp_round_trip_in_the_session_zone() {
    let _lock = crate::common::shared();
    let dir = temp_dir("moqui-tz");
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let facade = open_entity_facade(&framework, driver, pool()).unwrap();
    facade.check_tables(&["moqui.test.TestEntity"]).unwrap();

    let context = moqui_core::context::ExecutionContextFactory::test_context();
    let _entered = context.enter();
    moqui_core::script::run_script("ec.user.setTimeZone('Pacific/Kiritimati')").unwrap();
    assert_eq!(
        moqui_core::user::time_zone().unwrap().as_deref(),
        Some("Pacific/Kiritimati")
    );
    let zoned = jiff::Timestamp::from_millisecond(0)
        .unwrap()
        .to_zoned_datetime(jiff::tz::TimeZone::get("Pacific/Kiritimati").unwrap());
    let epoch = zoned.timestamp();
    let local_date = zoned.date();
    let local_time = zoned.time();

    let mut row = facade.make_value("moqui.test.TestEntity").unwrap();
    row.set("testId", Value::string("TIMEZONE1"));
    row.set("testDateTime", Value::Timestamp(epoch));
    row.set("testTime", Value::Time(local_time));
    row.set("testDate", Value::Date(local_date));
    row.create(&facade).unwrap();
    row.refresh(&facade).unwrap();
    row.delete(&facade).unwrap();

    match row.get("testDateTime") {
        Some(Value::Timestamp(stamp)) => assert_eq!(stamp.as_millisecond(), 0),
        other => panic!("testDateTime {other:?}"),
    }
    match row.get("testTime") {
        Some(Value::Time(time)) => assert_eq!(*time, local_time),
        other => panic!("testTime {other:?}"),
    }
    match row.get("testDate") {
        Some(Value::Date(date)) => assert_eq!(*date, local_date),
        other => panic!("testDate {other:?}"),
    }
    drop(facade);
    drop(cluster);
}

/// A transaction-cache frame's commit batch goes out with the `COMMIT`: an update of a row the frame locked and a
/// create commit in the lock's round trip and the commit's. A held create of a row that is there fails at the commit,
/// and nothing of the frame is written.
#[test]
fn a_cache_frames_batch_goes_with_its_commit_on_postgres() {
    use moqui_core::transaction::TransactionAttribute;
    let _lock = crate::common::shared();
    let dir = temp_dir("moqui-txc-commit");
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let facade = open_entity_facade(&framework, Arc::clone(&driver), pool()).unwrap();
    let entity = "moqui.test.TestFts";
    facade.check_tables(&[entity]).unwrap();
    let make = |id: &str, body: &str| {
        let mut row = facade.make_value(entity).unwrap();
        row.set("testFtsId", Value::string(id));
        row.set("body", Value::string(body));
        row
    };
    make("C1", "stored").create(&facade).unwrap();
    let body_of = |id: &str| {
        facade
            .find(entity)
            .unwrap()
            .eq("testFtsId", Value::string(id))
            .one()
            .unwrap()
            .and_then(|row| row.get("body").cloned())
    };
    let tx = facade.transactions_for(entity).unwrap();
    // warm: the statements prepared, so the count below is of this frame's waits only
    for warm in ["W1", "W2"] {
        tx.run(TransactionAttribute::Cache, None, || {
            facade
                .find(entity)?
                .eq("testFtsId", Value::string("C1"))
                .for_update(true)
                .one()?;
            make("C1", "warm").update(&facade)?;
            make(warm, "warm").create(&facade)
        })
        .unwrap();
    }
    let before = moqui_core::driver::thread_round_trips();
    tx.run(TransactionAttribute::Cache, None, || {
        let locked = facade
            .find(entity)?
            .eq("testFtsId", Value::string("C1"))
            .for_update(true)
            .one()?;
        assert!(locked.is_some());
        make("C1", "locked and changed").update(&facade)?;
        make("C2", "created").create(&facade)?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        moqui_core::driver::thread_round_trips() - before,
        2,
        "the lock, and the commit with the batch"
    );
    assert_eq!(body_of("C1"), Some(Value::string("locked and changed")));
    assert_eq!(body_of("C2"), Some(Value::string("created")));

    let failed = tx.run(TransactionAttribute::Cache, None, || {
        make("C3", "never").create(&facade)?;
        make("C2", "again").create(&facade)
    });
    let err = failed.unwrap_err();
    assert!(format!("{err:?}").contains("duplicate key"), "{err:?}");
    assert_eq!(body_of("C3"), None);
    assert_eq!(body_of("C2"), Some(Value::string("created")));
    drop(facade);
    drop(cluster);
}

/// A row a transaction-cache frame created reads back in the frame as the database gives it after the commit, every
/// field there (null where the create set none), so a fingerprint of the row made in the frame matches one made later
/// from the database. (A time stamp finer than the database keeps, microseconds on Postgres, still reads back finer in
/// the frame.)
#[test]
fn a_held_row_reads_in_its_frame_as_the_database_gives_it() {
    use moqui_core::transaction::TransactionAttribute;
    let _lock = crate::common::shared();
    let dir = temp_dir("moqui-txc-values");
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let facade = open_entity_facade(&framework, Arc::clone(&driver), pool()).unwrap();
    let entity = "moqui.test.TestEntity";
    facade.check_tables(&[entity]).unwrap();
    let fields = [
        "testNumberDecimal",
        "testCurrencyAmount",
        "testCurrencyPrecise",
        "testNumberFloat",
        "testNumberInteger",
        "testDateTime",
        "testDate",
        "testTime",
        "lastUpdatedStamp",
        "testMedium",
    ];
    let read = |label: &str| -> Vec<String> {
        let row = facade
            .find(entity)
            .unwrap()
            .eq("testId", Value::string("VALS"))
            .one()
            .unwrap()
            .unwrap();
        let mut seen: Vec<String> = fields
            .iter()
            .map(|name| format!("{label} {name}={:?}", row.get(name)))
            .collect();
        // a field the create left out is there, null, as the database gives it
        seen.push(format!("{label} names={:?}", row.fields().keys().collect::<Vec<_>>()));
        seen
    };
    let tx = facade.transactions_for(entity).unwrap();
    let held = tx
        .run(TransactionAttribute::Cache, None, || {
            let mut row = facade.make_value(entity)?;
            row.set("testId", Value::string("VALS"));
            row.set("testNumberDecimal", Value::I64(10));
            row.set("testCurrencyAmount", Value::Decimal("2.5".parse().unwrap()));
            row.set("testCurrencyPrecise", Value::string("1.25"));
            row.set("testNumberFloat", Value::F64(0.5));
            row.set("testNumberInteger", Value::I32(7));
            row.set(
                "testDateTime",
                // finer than Postgres keeps: it reads back at the microsecond, rounded
                Value::Timestamp(jiff::Timestamp::from_nanosecond(1_793_980_786_123_456_789).unwrap()),
            );
            row.set("testDate", Value::string("2026-11-06"));
            row.set("testTime", Value::string("10:11:12"));
            row.create(&facade)?;
            Ok(read("row"))
        })
        .unwrap();
    let stored = read("row");
    assert_eq!(held, stored);
    drop(facade);
    drop(cluster);
}

fn pool() -> PoolConfig {
    PoolConfig {
        min: 0,
        max: 4,
        reserve: 1,
        acquire_timeout: Duration::from_secs(30),
        ..Default::default()
    }
}

fn temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let name = format!("{prefix}-{}-{nanos}", std::process::id());
    if Path::new("/tmp").is_dir() {
        PathBuf::from("/tmp").join(name)
    } else {
        std::env::temp_dir().join(name)
    }
}

struct DirGuard(PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A view read, and a distinct find or count, in a transaction-cache frame sees the frame's held rows through shadowed
/// tables, on Postgres:
/// a join of a created, a moved and a deleted row, and a grouped count, minimum and sum, with nothing written before
/// the commit, and the same rows after it.
#[test]
fn a_view_read_sees_the_frames_held_rows_through_shadowed_tables() {
    use moqui_core::transaction::TransactionAttribute;
    let _lock = crate::common::shared();
    let dir = temp_dir("moqui-txc-shadow");
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let facade = open_entity_facade(&framework, Arc::clone(&driver), pool()).unwrap();
    let (kind, enumeration, queue) = (
        "moqui.basic.EnumerationType",
        "moqui.basic.Enumeration",
        "moqui.edge.EdgeQueueItem",
    );
    facade
        .check_tables(&[kind, enumeration, "moqui.basic.StatusItem", queue])
        .unwrap();
    let put = |entity: &str, fields: &[(&str, Value)]| {
        let mut row = facade.make_value(entity).unwrap();
        for (name, value) in fields {
            row.set(*name, value.clone());
        }
        row.create(&facade).unwrap();
    };
    for id in ["SHA", "SHB", "SHQ"] {
        put(kind, &[("enumTypeId", Value::string(id))]);
    }
    // the queue item's direction and status
    put(
        enumeration,
        &[
            ("enumId", Value::string("EdqOut")),
            ("enumTypeId", Value::string("SHQ")),
        ],
    );
    put("moqui.basic.StatusItem", &[("statusId", Value::string("EdqsQueued"))]);
    for (id, of) in [("SH1", "SHA"), ("SH2", "SHA"), ("SH3", "SHA")] {
        put(
            enumeration,
            &[
                ("enumId", Value::string(id)),
                ("enumTypeId", Value::string(of)),
                ("description", Value::string(id)),
            ],
        );
    }
    let item = |id: &str, size: i64, millis: i64| {
        vec![
            ("queueItemId", Value::string(id)),
            ("pairedNodeId", Value::string("N1")),
            ("directionEnumId", Value::string("EdqOut")),
            ("sequenceNum", Value::I64(size)),
            ("kind", Value::string("k")),
            ("conversationKey", Value::string("c")),
            ("idempotencyKey", Value::string(id)),
            ("payloadSize", Value::I64(size)),
            ("statusId", Value::string("EdqsQueued")),
            (
                "createdDate",
                Value::Timestamp(jiff::Timestamp::from_millisecond(millis).unwrap()),
            ),
        ]
    };
    put(queue, &item("Q1", 10, 2_000_000_000_000));
    put(queue, &item("Q2", 20, 2_000_000_001_000));
    let view = "moqui.basic.EnumerationAndType";
    let ids = |of: &str| -> Vec<String> {
        let mut ids: Vec<String> = facade
            .find(view)
            .unwrap()
            .eq("enumTypeId", Value::string(of))
            .list()
            .unwrap()
            .values()
            .iter()
            .map(|row| {
                row.get("enumId")
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            })
            .collect();
        ids.sort();
        ids
    };
    let counted = || -> (String, String, String) {
        let rows = facade
            .find("moqui.edge.EdgeQueueCount")
            .unwrap()
            .eq("pairedNodeId", Value::string("N1"))
            .list()
            .unwrap();
        let row = &rows.values()[0];
        let text = |name: &str| {
            row.get(name)
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default()
        };
        (text("itemCount"), text("payloadBytes"), text("oldestCreatedDate"))
    };
    let stored_count = counted();
    let tx = facade.transactions_for(enumeration).unwrap();
    let before = moqui_core::entity::cache::tx_cache_stats();
    let seen = tx
        .run(TransactionAttribute::Cache, None, || {
            put(
                enumeration,
                &[("enumId", Value::string("SH4")), ("enumTypeId", Value::string("SHA"))],
            );
            let mut moved = facade.make_value(enumeration)?;
            moved.set("enumId", Value::string("SH2"));
            moved.set("enumTypeId", Value::string("SHB"));
            moved.update(&facade)?;
            let mut gone = facade.make_value(enumeration)?;
            gone.set("enumId", Value::string("SH3"));
            gone.delete(&facade)?;
            put(queue, &item("Q3", 5, 1_900_000_000_000));
            let mut grown = facade.make_value(queue)?;
            grown.set("queueItemId", Value::string("Q1"));
            grown.set("payloadSize", Value::I64(100));
            grown.update(&facade)?;
            Ok((ids("SHA"), ids("SHB"), counted()))
        })
        .unwrap();
    let stats = moqui_core::entity::cache::tx_cache_stats().since(&before);
    assert_eq!(stats.early_flush_count(), 0, "{stats:?}");
    assert_eq!(stats.shadowed_reads, 3, "{stats:?}");
    assert_eq!(seen.0, ["SH1", "SH4"]);
    assert_eq!(seen.1, ["SH2"]);
    assert_eq!(seen.2 .0, "3");
    assert_eq!(seen.2 .1, "125");
    assert_ne!(seen.2 .2, stored_count.2, "the held item is the oldest");
    assert_eq!((ids("SHA"), ids("SHB"), counted()), seen, "the same after the commit");

    // A distinct find and a distinct count of one entity read its held rows through a shadow too.
    let kinds = || -> (Vec<String>, i64) {
        let mut kinds: Vec<String> = facade
            .find(enumeration)
            .unwrap()
            .condition(moqui_db::sql::Condition::is_in(
                "enumId",
                vec![Value::string("SH1"), Value::string("SH2"), Value::string("SH5")],
            ))
            .select_field("enumTypeId")
            .distinct(true)
            .list()
            .unwrap()
            .values()
            .iter()
            .map(|row| {
                row.get("enumTypeId")
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            })
            .collect();
        kinds.sort();
        let count = facade
            .find(enumeration)
            .unwrap()
            .eq("enumTypeId", Value::string("SHQ"))
            .select_field("enumTypeId")
            .distinct(true)
            .count()
            .unwrap();
        (kinds, count)
    };
    let before = moqui_core::entity::cache::tx_cache_stats();
    let distinct = tx
        .run(TransactionAttribute::Cache, None, || {
            put(
                enumeration,
                &[("enumId", Value::string("SH5")), ("enumTypeId", Value::string("SHQ"))],
            );
            Ok(kinds())
        })
        .unwrap();
    let stats = moqui_core::entity::cache::tx_cache_stats().since(&before);
    assert_eq!(stats.early_flush_count(), 0, "{stats:?}");
    assert_eq!(stats.shadowed_reads, 2, "{stats:?}");
    assert_eq!(
        distinct,
        (vec!["SHA".to_string(), "SHB".to_string(), "SHQ".to_string()], 1)
    );
    assert_eq!(kinds(), distinct, "the same after the commit");

    // Past 16 held rows a shadow goes as arrays, one parameter a column: 40 created rows of a new type, 3 stored rows
    // moved to it, text that must be quoted in an array, a null, and the same rows after the commit.
    put(kind, &[("enumTypeId", Value::string("SHBULK"))]);
    for at in 0..3 {
        put(
            enumeration,
            &[
                ("enumId", Value::string(format!("SHS{at}"))),
                ("enumTypeId", Value::string("SHQ")),
            ],
        );
    }
    let bulk = || -> (Vec<String>, i64) {
        let mut rows: Vec<String> = facade
            .find(view)
            .unwrap()
            .eq("enumTypeId", Value::string("SHBULK"))
            .list()
            .unwrap()
            .values()
            .iter()
            .map(|row| {
                let text = |name: &str| {
                    row.get(name)
                        .map(moqui_lib::object::to_plain_string)
                        .unwrap_or_default()
                };
                format!("{}|{}", text("enumId"), text("description"))
            })
            .collect();
        rows.sort();
        let count = facade
            .find(view)
            .unwrap()
            .eq("enumTypeId", Value::string("SHBULK"))
            .count()
            .unwrap();
        (rows, count)
    };
    let tricky = r#"a "q" \ b, {c} NULL"#;
    let before = moqui_core::entity::cache::tx_cache_stats();
    let held = tx
        .run(TransactionAttribute::Cache, None, || {
            for at in 0..40 {
                let description = if at == 0 {
                    Value::string(tricky)
                } else if at == 1 {
                    Value::Null
                } else {
                    Value::string(format!("d{at}"))
                };
                put(
                    enumeration,
                    &[
                        ("enumId", Value::string(format!("SHB{at:02}"))),
                        ("enumTypeId", Value::string("SHBULK")),
                        ("description", description),
                    ],
                );
            }
            for at in 0..3 {
                let mut moved = facade.make_value(enumeration)?;
                moved.set("enumId", Value::string(format!("SHS{at}")));
                moved.set("enumTypeId", Value::string("SHBULK"));
                moved.update(&facade)?;
            }
            Ok(bulk())
        })
        .unwrap();
    let stats = moqui_core::entity::cache::tx_cache_stats().since(&before);
    assert_eq!(stats.early_flush_count(), 0, "{stats:?}");
    assert_eq!(held.1, 43);
    assert_eq!(held.0.len(), 43);
    assert!(held.0.contains(&format!("SHB00|{tricky}")), "{:?}", &held.0[..3]);
    assert!(held.0.contains(&"SHB01|".to_string()), "a null stays null");
    assert_eq!(bulk(), held, "the same after the commit");
    drop(facade);
    drop(cluster);
}
