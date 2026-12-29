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

//! The table check on Postgres (plans/archive/Data-Model-Review2.md step 1): the column types and the indexes it makes read back
//! as the model has them, and a later start adds what a large table lacks in the online forms.

#![cfg(all(unix, feature = "embedded-postgres"))]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use moqui_core::driver::{DbConnection, DbDriver};
use moqui_core::entity::EntityFacade;
use moqui_core::transaction::PoolConfig;
use moqui_host::db::embedded::EmbeddedCluster;
use moqui_host::db::entity_facade::open_entity_facade;
use moqui_host::db::postgres::PostgresDriver;
use moqui_lib::object::Value;

const PARENT: &str = "test.check.Parent";
const PERIOD: &str = "test.check.Period";

/// A framework directory of its own: the default conf, and a model with `extra` in the period entity.
fn framework(dir: &Path, name: &str, extra: &str) -> PathBuf {
    let root = dir.join(name);
    std::fs::create_dir_all(root.join("conf")).unwrap();
    std::fs::create_dir_all(root.join("entity")).unwrap();
    let conf =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/conf/MoquiDefaultConf.xml");
    std::fs::copy(conf, root.join("conf/MoquiDefaultConf.xml")).unwrap();
    std::fs::write(
        root.join("entity/CheckEntities.xml"),
        format!(
            r#"<entities>
            <entity entity-name="Parent" package="test.check"><field name="parentId" type="id" is-pk="true"/></entity>
            <entity entity-name="Period" package="test.check">
                <field name="periodId" type="id" is-pk="true"/>
                <field name="parentId" type="id"/>
                <field name="roleId" type="id"/>
                <field name="changedByUserId" type="text-medium"/>
                <field name="thruDate" type="date-time"/>
                <field name="amount" type="number-integer"/>
                {extra}
            </entity></entities>"#
        ),
    )
    .unwrap();
    root
}

const INDEXES: &str = r#"
    <index name="PERIOD_ROLE" unique="true" nulls-equal="true"><index-field name="parentId"/><index-field name="roleId"/></index>
    <index name="PERIOD_OPEN"><index-field name="roleId"/><include-field name="amount"/>
        <econdition field-name="thruDate" operator="is-null"/></index>
    <index name="PERIOD_THRU"><index-field name="thruDate" descending="true"/></index>
    <index name="PERIOD_BRIN" method="brin"><index-field name="amount"/></index>"#;

fn open(framework: &Path, driver: &Arc<dyn DbDriver>) -> EntityFacade {
    let pool = PoolConfig {
        min: 0,
        max: 4,
        reserve: 1,
        acquire_timeout: Duration::from_secs(30),
        ..Default::default()
    };
    open_entity_facade(framework, Arc::clone(driver), pool).unwrap()
}

fn texts(conn: &mut dyn DbConnection, sql: &str) -> Vec<String> {
    conn.query(sql, &[])
        .unwrap()
        .iter()
        .map(|row| row.columns[0].1.as_str().unwrap_or_default().to_string())
        .collect()
}

/// Nothing to change: the model and the database say the same.
fn assert_in_line(facade: &EntityFacade) {
    let diff = facade.compare_schema(&[PARENT, PERIOD]).unwrap();
    assert!(diff.errors.is_empty(), "{:?}", diff.errors);
    for table in &diff.tables {
        assert!(
            table.column_types.is_empty()
                && table.missing_indexes.is_empty()
                && table.changed_indexes.is_empty()
                && table.extra_indexes.is_empty()
                && table.invalid_indexes.is_empty()
                && table.missing_foreign_keys.is_empty(),
            "{table:?}"
        );
    }
}

#[test]
fn columns_and_indexes_read_back_as_the_model_has_them() {
    let _lock = crate::common::shared();
    let dir = crate::common::temp_dir("moqui-check");
    let _guard = crate::common::DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (_cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let root = framework(&dir, "one", INDEXES);
    let facade = open(&root, &driver);
    facade.check_tables(&[PARENT, PERIOD]).unwrap();
    assert_in_line(&facade);
    // a second check finds nothing to do
    let again = facade.check_tables_ddl(&[PARENT, PERIOD]).unwrap();
    assert!(again.ddl.is_empty() && again.errors == 0, "{:?}", again.ddl);

    let mut conn = driver.connect().unwrap();
    let conn = conn.as_mut();
    assert_eq!(
        texts(
            conn,
            "SELECT a.attname || ' ' || format_type(a.atttypid, a.atttypmod) || coalesce(' ' || c.collname, '') \
             FROM pg_attribute a LEFT JOIN pg_collation c ON c.oid = a.attcollation AND c.collname <> 'default' \
             WHERE a.attrelid = 'period'::regclass AND a.attname IN ('role_id', 'changed_by_user_id', 'thru_date', 'amount') \
             ORDER BY a.attnum"
        ),
        [
            "role_id character varying(40) C",
            "changed_by_user_id text",
            "thru_date timestamp with time zone",
            "amount bigint"
        ]
    );
    // two rows alike with the role empty are one key
    conn.execute("INSERT INTO parent (parent_id) VALUES ('P')", &[])
        .unwrap();
    let insert = |conn: &mut dyn DbConnection, id: &str| {
        conn.execute(
            "INSERT INTO period (period_id, parent_id, changed_by_user_id, thru_date, amount) VALUES (?, 'P', ?, ?, ?)",
            &[
                Value::string(id),
                Value::string("P"),
                moqui_lib::object::basic_convert(&Value::string("2026-12-18 23:30:00.125"), "Timestamp").value,
                Value::I64(9_007_199_254_740_993),
            ],
        )
    };
    insert(conn, "1").unwrap();
    let err = insert(conn, "2").unwrap_err();
    assert!(format!("{err:?}").contains("period_role"), "{err:?}");
    // an id column joins a text one, whose collation is the database's
    let joined = texts(
        conn,
        "SELECT p.period_id FROM period p JOIN parent q ON q.parent_id = p.changed_by_user_id \
         WHERE p.changed_by_user_id >= q.parent_id ORDER BY q.parent_id",
    );
    assert_eq!(joined, ["1"]);
    let value = facade
        .find(PERIOD)
        .unwrap()
        .eq("periodId", Value::string("1"))
        .one()
        .unwrap()
        .unwrap();
    assert!(
        matches!(value.get("amount"), Some(Value::I64(9_007_199_254_740_993))),
        "{:?}",
        value.get("amount")
    );
}

/// A start with a newer model over a large table: a failed build's index is dropped and made again, the new index and
/// foreign key are made in the online forms, and a key left unvalidated is validated.
#[test]
fn a_later_start_adds_to_a_large_table_online() {
    let _lock = crate::common::shared();
    let dir = crate::common::temp_dir("moqui-check-large");
    let _guard = crate::common::DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    open(&framework(&dir, "old", ""), &driver)
        .check_tables(&[PARENT, PERIOD])
        .unwrap();
    let mut conn = driver.connect().unwrap();
    let conn = conn.as_mut();
    for sql in [
        "INSERT INTO parent (parent_id) VALUES ('P')",
        "INSERT INTO period (period_id, parent_id, role_id, changed_by_user_id, amount) \
         SELECT n::text, 'P', n::text, repeat('x', 200), n FROM generate_series(1, 80000) n",
        "CREATE INDEX period_thru ON period (thru_date DESC)",
    ] {
        conn.execute(sql, &[]).unwrap_or_else(|err| panic!("{sql}: {err}"));
    }
    // only the superuser writes the catalog by hand
    let (user, password) = cluster.superuser();
    let mut admin = PostgresDriver::unix_socket(user, "moqui", cluster.data_dir())
        .password(password)
        .connect()
        .unwrap();
    // what a build that failed leaves
    admin
        .execute(
            "UPDATE pg_index SET indisvalid = false WHERE indexrelid = 'period_thru'::regclass",
            &[],
        )
        .unwrap();
    let invalid = "SELECT i.relname FROM pg_index x JOIN pg_class i ON i.oid = x.indexrelid WHERE NOT x.indisvalid";
    assert_eq!(texts(conn, invalid), ["period_thru"]);

    let newer = format!("{INDEXES}<relationship type=\"one\" related=\"test.check.Parent\"/>");
    let facade = open(&framework(&dir, "new", &newer), &driver);
    // a find in the middle of the check is not in the way, and neither is the check's lock left behind
    facade.check_tables(&[PARENT, PERIOD]).unwrap();
    assert_in_line(&facade);
    assert!(texts(conn, invalid).is_empty());
    let keys = "SELECT convalidated::text FROM pg_constraint WHERE contype = 'f' AND conrelid = 'period'::regclass";
    assert_eq!(texts(conn, keys), ["true"]);
    assert!(texts(conn, "SELECT locktype FROM pg_locks WHERE locktype = 'advisory'").is_empty());

    // a key whose validation failed is validated by a later start
    admin
        .execute(
            "UPDATE pg_constraint SET convalidated = false WHERE contype = 'f' AND conrelid = 'period'::regclass",
            &[],
        )
        .unwrap();
    facade.check_tables(&[PARENT, PERIOD]).unwrap();
    assert_eq!(texts(conn, keys), ["true"]);
}

/// A table a DBA made partitioned by time, its key in the database wider than the model's: the check adds what it lacks,
/// and rows are written, read, changed and deleted by the model's key.
#[test]
fn a_table_partitioned_by_time_in_the_database_serves_the_model() {
    let _lock = crate::common::shared();
    let dir = crate::common::temp_dir("moqui-check-part");
    let _guard = crate::common::DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let (_cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let driver: Arc<dyn DbDriver> = Arc::new(driver);
    let mut conn = driver.connect().unwrap();
    let conn = conn.as_mut();
    for sql in [
        "CREATE TABLE period (period_id VARCHAR(40) COLLATE \"C\" NOT NULL, thru_date TIMESTAMPTZ NOT NULL, \
         CONSTRAINT pk_period PRIMARY KEY (period_id, thru_date)) PARTITION BY RANGE (thru_date)",
        "CREATE TABLE period_2025 PARTITION OF period FOR VALUES FROM ('2025-01-01Z') TO ('2026-01-01Z')",
        "CREATE TABLE period_2026 PARTITION OF period FOR VALUES FROM ('2026-01-01Z') TO ('2027-01-01Z')",
    ] {
        conn.execute(sql, &[]).unwrap_or_else(|err| panic!("{sql}: {err}"));
    }
    let model = r#"<index name="PERIOD_THRU"><index-field name="thruDate" descending="true"/></index>
        <relationship type="one" related="test.check.Parent"/>"#;
    let facade = open(&framework(&dir, "one", model), &driver);
    let check = facade.check_tables_ddl(&[PARENT, PERIOD]).unwrap();
    assert_eq!(check.errors, 0, "{:?}", check.ddl);
    let again = facade.check_tables_ddl(&[PARENT, PERIOD]).unwrap();
    assert!(again.ddl.is_empty() && again.errors == 0, "{:?}", again.ddl);

    let stamp = |text: &str| moqui_lib::object::basic_convert(&Value::string(text), "Timestamp").value;
    for (id, thru) in [("1", "2025-06-01 00:00:00"), ("2", "2026-06-01 00:00:00")] {
        let mut row = facade.make_value(PERIOD).unwrap();
        row.set("periodId", Value::string(id));
        row.set("thruDate", stamp(thru));
        row.set("amount", Value::I64(1));
        row.create(&facade).unwrap();
    }
    let one = |id: &str| {
        facade
            .find(PERIOD)
            .unwrap()
            .eq("periodId", Value::string(id))
            .one()
            .unwrap()
    };
    let mut row = one("1").unwrap();
    row.set("amount", Value::I64(5));
    row.update(&facade).unwrap();
    assert!(matches!(one("1").unwrap().get("amount"), Some(Value::I64(5))));
    one("2").unwrap().delete(&facade).unwrap();
    assert!(one("2").is_none());
    let stored = "SELECT tableoid::regclass::text || ' ' || period_id FROM period ORDER BY 1";
    assert_eq!(texts(conn, stored), ["period_2025 1"]);
    // a year of rows goes with its partition
    conn.execute("DROP TABLE period_2025", &[]).unwrap();
    assert!(one("1").is_none());
}
