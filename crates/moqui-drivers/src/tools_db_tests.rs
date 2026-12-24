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

//! The entity layer's pieces of the Tools app's database sections on an embedded cluster
//! (plans/archive/Tools-Database.md): the schema comparison's catalog queries and names (5.1), the SQL runner's
//! read-only transaction and cancel (8.2, 8.3), result column origins (9.5) and the sessions' application name (7.3).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::driver::{ColumnOrigin, DbCancel, DbDriver};
use moqui_core::entity::info::{self, SqlRunOptions, SqlStart};
use moqui_core::entity::EntityFacade;
use moqui_core::transaction::{PoolConfig, TransactionAttribute};
use moqui_lib::object::Value;

use super::super::embedded::{EmbeddedCluster, APP_ROLE};
use super::super::postgres::PostgresDriver;
use super::open_entity_facade;
use super::tests::{temp_cluster_dir, DirGuard};

fn facade_on(driver: Arc<dyn DbDriver>) -> EntityFacade {
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    open_entity_facade(
        &framework,
        driver,
        PoolConfig {
            min: 0,
            max: 4,
            reserve: 1,
            acquire_timeout: Duration::from_secs(30),
            ..Default::default()
        },
    )
    .unwrap()
}

fn run(facade: &EntityFacade, sql: &str) -> info::SqlResult {
    info::run_sql(facade, "transactional", sql, 0).unwrap_or_else(|err| panic!("{sql}: {err}"))
}

fn names(diff: &[impl AsRef<str>]) -> Vec<String> {
    diff.iter().map(|name| name.as_ref().to_ascii_lowercase()).collect()
}

/// The tables the check made compare clean through the real catalog queries; then a dropped index, an extra index and
/// a dropped foreign key are each reported, and the type of a column the check did not make.
#[test]
fn the_schema_comparison_reads_the_catalog_as_the_check_made_it() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (_cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let facade = facade_on(Arc::new(driver));
    let entities = [
        "moqui.basic.EnumerationType",
        "moqui.basic.StatusFlow",
        "moqui.basic.Enumeration",
        "moqui.test.TestEntity",
        "moqui.test.TestFts",
        "moqui.test.FooBar",
    ];
    facade.check_tables(&entities).unwrap();
    let clean = facade.meta().compare(&entities).unwrap();
    assert!(clean.errors.is_empty(), "{:?}", clean.errors);
    // The view counts its two members.
    assert_eq!(clean.checked, 7, "{clean:#?}");
    assert!(clean.tables.is_empty(), "{clean:#?}");

    let index = run(
        &facade,
        "SELECT indexname FROM pg_indexes WHERE schemaname = current_schema() AND tablename = 'enumeration' \
         AND indexname NOT LIKE '%pkey' ORDER BY indexname",
    );
    let dropped = index.records[0][0].as_str().unwrap().to_string();
    run(&facade, &format!("DROP INDEX \"{dropped}\""));
    run(&facade, "CREATE INDEX stray_idx ON enumeration (enum_code)");
    let key = run(
        &facade,
        "SELECT c.conname FROM pg_constraint c JOIN pg_class r ON r.oid = c.confrelid \
         WHERE c.contype = 'f' AND r.relname = 'status_flow'",
    );
    let key = key.records[0][0].as_str().unwrap().to_string();
    run(&facade, &format!("ALTER TABLE enumeration DROP CONSTRAINT \"{key}\""));
    run(
        &facade,
        "ALTER TABLE test_entity ALTER COLUMN test_medium TYPE varchar(20)",
    );

    let diff = facade.meta().compare(&entities).unwrap();
    assert!(diff.errors.is_empty(), "{:?}", diff.errors);
    let enumeration = diff
        .tables
        .iter()
        .find(|table| table.entity_name == "moqui.basic.Enumeration")
        .unwrap_or_else(|| panic!("{diff:#?}"));
    let missing: Vec<&str> = enumeration
        .missing_indexes
        .iter()
        .map(|index| index.name.as_str())
        .collect();
    assert_eq!(names(&missing), [dropped], "{enumeration:#?}");
    let extra: Vec<&str> = enumeration
        .extra_indexes
        .iter()
        .map(|index| index.name.as_str())
        .collect();
    assert_eq!(extra, ["stray_idx"], "{enumeration:#?}");
    let keys: Vec<&str> = enumeration
        .missing_foreign_keys
        .iter()
        .map(|key| key.related_entity.as_str())
        .collect();
    assert_eq!(keys, ["moqui.basic.StatusFlow"], "{enumeration:#?}");
    // The plan's statements run and put it back.
    for statement in enumeration.missing_indexes.iter().flat_map(|index| &index.ddl) {
        run(&facade, statement);
    }
    for key in &enumeration.missing_foreign_keys {
        run(&facade, key.ddl.as_deref().unwrap());
    }
    let test_entity = diff
        .tables
        .iter()
        .find(|table| table.entity_name == "moqui.test.TestEntity")
        .unwrap_or_else(|| panic!("{diff:#?}"));
    assert_eq!(test_entity.column_types.len(), 1, "{test_entity:#?}");
    assert_eq!(test_entity.column_types[0].actual, "character varying(20)");

    run(&facade, "DROP INDEX stray_idx");
    let again = facade.meta().compare(&["moqui.basic.Enumeration"]).unwrap();
    assert!(again.tables.is_empty(), "{again:#?}");
}

/// Every framework table the check makes compares clean: no type, index or key the comparison reads differently from
/// how the DDL builders make it.
#[test]
fn the_whole_framework_schema_compares_clean() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (_cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let facade = facade_on(Arc::new(driver));
    facade.check_all_tables().unwrap();
    let started = Instant::now();
    let diff = facade.meta().compare(&[]).unwrap();
    eprintln!("compared {} tables in {:?}", diff.checked, started.elapsed());
    assert!(diff.errors.is_empty(), "{:?}", diff.errors);
    assert!(diff.checked > 100, "{}", diff.checked);
    assert!(diff.tables.is_empty(), "{:#?}", diff.tables);
}

/// A statement's canceller and backend id, as `on_start` hands them out.
type Started = (Box<dyn DbCancel>, Option<i64>);

/// A read-only run refuses a write, a data-modifying CTE among them, in the database; a cancel handed out when the
/// statement starts stops a `pg_sleep(30)`; a result's columns name the table they come from.
#[test]
fn read_only_runs_refuse_writes_and_a_cancel_stops_a_sleep() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (_cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let facade = facade_on(Arc::new(driver));
    facade.check_tables(&["moqui.test.TestEntity"]).unwrap();

    let read_only = |sql: &str| {
        info::run_sql_with(
            &facade,
            "transactional",
            sql,
            SqlRunOptions {
                read_only: true,
                ..SqlRunOptions::default()
            },
        )
    };
    // a data-modifying CTE is a query by its first word: the database refuses it
    let err = read_only(
        "with made as (insert into test_entity (test_id) values ('RO') returning test_id) select * from made",
    )
    .unwrap_err();
    assert!(err.to_string().contains("read-only transaction"), "{err}");
    for sql in [
        "insert into test_entity (test_id) values ('RO')",
        "create table ro_made (id int)",
    ] {
        let err = read_only(sql).unwrap_err();
        assert!(err.to_string().contains("only a query"), "{sql}: {err}");
    }
    run(
        &facade,
        "insert into test_entity (test_id, test_medium) values ('W1', 'written')",
    );
    let rows = read_only("select test_id, test_medium, 1 as one from test_entity").unwrap();
    assert_eq!(rows.records.len(), 1);
    assert!(
        matches!(rows.column_origins[0], Some(ColumnOrigin::Postgres { column: 1, .. })),
        "{:?}",
        rows.column_origins
    );
    assert_eq!(rows.column_origins[2], None);
    let sources = info::resolve_column_origins(&facade, "transactional", &rows.column_origins).unwrap();
    let source = sources[1].as_ref().unwrap();
    assert_eq!(
        (source.table.as_str(), source.column.as_str()),
        ("test_entity", "test_medium")
    );
    assert!(source.is_table);
    assert_eq!(sources[2], None);
    // A view's columns name the view.
    run(
        &facade,
        "create view test_entity_view as select test_id from test_entity",
    );
    let view = read_only("select test_id from test_entity_view").unwrap();
    let sources = info::resolve_column_origins(&facade, "transactional", &view.column_origins).unwrap();
    let source = sources[0].as_ref().unwrap();
    assert_eq!(source.table, "test_entity_view");
    assert!(!source.is_table);

    // Cancel: the canceller is handed out as the statement starts.
    let slot: Arc<Mutex<Option<Started>>> = Arc::new(Mutex::new(None));
    let cancelling = {
        let slot = Arc::clone(&slot);
        std::thread::spawn(move || {
            let started = Instant::now();
            loop {
                if let Some((canceller, backend)) = slot.lock().unwrap().take() {
                    std::thread::sleep(Duration::from_millis(200));
                    canceller.cancel().unwrap();
                    return backend;
                }
                assert!(
                    started.elapsed() < Duration::from_secs(10),
                    "the statement never started"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    };
    let mut on_start = |start: SqlStart| *slot.lock().unwrap() = Some((start.canceller, start.backend_id));
    let started = Instant::now();
    let err = info::run_sql_with(
        &facade,
        "transactional",
        "select pg_sleep(30)",
        SqlRunOptions {
            read_only: true,
            on_start: Some(&mut on_start),
            ..SqlRunOptions::default()
        },
    )
    .unwrap_err();
    assert!(err.to_string().contains("canceling statement"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    let backend = cancelling.join().unwrap();
    assert!(backend.is_some_and(|pid| pid > 0), "{backend:?}");
}

/// A statement that does not prepare reports its own error, read only (the failed describe once aborted the
/// read-only transaction first) and when asked whether it gives rows in a caller's transaction, which goes on.
#[test]
fn a_statement_that_does_not_prepare_reports_its_own_error() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (_cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let facade = facade_on(Arc::new(driver));
    let err = info::run_sql_with(
        &facade,
        "transactional",
        "select * from nosuch",
        SqlRunOptions {
            read_only: true,
            ..SqlRunOptions::default()
        },
    )
    .unwrap_err();
    assert!(err.to_string().contains("\"nosuch\" does not exist"), "{err}");

    let tx = facade.default_transactions().unwrap();
    let answer = tx
        .run(TransactionAttribute::UseOrBegin, None, || {
            run(&facade, "select 1");
            let gives = info::sql_gives_rows(&facade, "transactional", "select * from nosuch");
            // The caller's transaction is not aborted by the describe.
            run(&facade, "select 2");
            gives
        })
        .unwrap();
    assert!(answer, "a select by its first word");
}

/// A pool of one ordinary connection, so each run takes the same session unless one is discarded.
fn facade_of_one(driver: Arc<dyn DbDriver>) -> EntityFacade {
    let framework = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    open_entity_facade(
        &framework,
        driver,
        PoolConfig {
            min: 0,
            max: 2,
            reserve: 1,
            acquire_timeout: Duration::from_secs(30),
            ..Default::default()
        },
    )
    .unwrap()
}

fn session(facade: &EntityFacade) -> (Value, Value) {
    let row = run(
        facade,
        "select pg_backend_pid(), application_name from pg_stat_activity where pid = pg_backend_pid()",
    );
    (row.records[0][0].clone(), row.records[0][1].clone())
}

/// The sessions carry the process's application name, and the same pooled session takes a new one on its next
/// checkout; a canceller kept past its statement cancels nothing on that session; a read-only run's session, which it
/// may have changed, is closed rather than pooled.
#[test]
fn pooled_sessions_are_renamed_kept_from_late_cancels_and_read_only_ones_closed() {
    moqui_core::driver::set_application_name("moqui-tools-test-a");
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (_cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let facade = facade_of_one(Arc::new(driver));
    let (pid, name) = session(&facade);
    assert_eq!(name, Value::string("moqui-tools-test-a"));
    moqui_core::driver::set_application_name("moqui-tools-test-b");
    let (again, name) = session(&facade);
    assert_eq!(again, pid, "the same pooled session");
    assert_eq!(name, Value::string("moqui-tools-test-b"));

    // A cancel after the statement ended does nothing, and the next statement on the session runs.
    let mut kept: Option<Started> = None;
    let mut on_start = |start: SqlStart| kept = Some((start.canceller, start.backend_id));
    info::run_sql_with(
        &facade,
        "transactional",
        "select 1",
        SqlRunOptions {
            on_start: Some(&mut on_start),
            ..SqlRunOptions::default()
        },
    )
    .unwrap();
    let (canceller, backend) = kept.take().unwrap();
    assert_eq!(backend, Some(pid_of(&pid)));
    let next = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        canceller.cancel()
    });
    run(&facade, "select pg_sleep(0.4)");
    next.join().unwrap().unwrap();
    assert_eq!(session(&facade).0, pid);

    // A read-only run, which may have changed its session: the session is closed, the next run has a new one.
    info::run_sql_with(
        &facade,
        "transactional",
        "select 1",
        SqlRunOptions {
            read_only: true,
            ..SqlRunOptions::default()
        },
    )
    .unwrap();
    let (after, _) = session(&facade);
    assert_ne!(after, pid, "the read-only session was closed");
}

/// A read-only run of written SQL on the embedded cluster is the reader role's, not that of the pool, and refuses
/// `COPY … TO PROGRAM` and the server's file functions; it still reads the tables and the activity view, and the next
/// ordinary run is the pool's own role again, which is no superuser (SEC-TLS-86, ASVS 13.2.2). A connection of a
/// superuser, as an external server's conf may give, runs as the reader too, and not at all where there is none.
#[test]
fn a_read_only_run_on_the_embedded_cluster_is_the_reader_roles() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let facade = facade_on(Arc::new(driver));
    facade.check_tables(&["moqui.test.TestEntity"]).unwrap();
    run(&facade, "insert into test_entity (test_id) values ('R1')");
    let read_only_on = |facade: &EntityFacade, sql: &str| {
        info::run_sql_with(
            facade,
            "transactional",
            sql,
            SqlRunOptions {
                read_only: true,
                ..SqlRunOptions::default()
            },
        )
    };
    let read_only = |sql: &str| read_only_on(&facade, sql);
    let who = "select current_user, session_user, current_setting('is_superuser')";
    let reader = moqui_core::entity::sql_read_only::READER_ROLE;
    assert_eq!(
        read_only(who).unwrap().records[0],
        vec![Value::string(reader), Value::string(APP_ROLE), Value::string("off")]
    );
    assert_eq!(read_only("select test_id from test_entity").unwrap().records.len(), 1);
    assert!(!read_only("select pid, query from pg_stat_activity")
        .unwrap()
        .records
        .is_empty());
    for sql in [
        "copy (select 1) to program 'true'",
        "select pg_read_file('PG_VERSION')",
        "select set_config('session_authorization', 'postgres', true)",
        "select set_config('role', 'none', true)",
    ] {
        assert!(read_only(sql).is_err(), "{sql}");
    }
    // The privilege is the database's too: what only a superuser reads, and the list does not name, is refused for the
    // role, the password verifiers among them.
    for sql in ["select * from pg_hba_file_rules", "select rolpassword from pg_authid"] {
        let err = read_only(sql).unwrap_err();
        assert!(err.to_string().contains("permission denied"), "{sql}: {err}");
    }
    let back = run(&facade, who);
    assert_eq!(
        back.records[0],
        vec![Value::string(APP_ROLE), Value::string(APP_ROLE), Value::string("off")]
    );

    let (user, password) = cluster.superuser();
    let superuser = PostgresDriver::unix_socket(user, "moqui", socket_of(&cluster)).password(password);
    let superusers = facade_on(Arc::new(superuser));
    assert_eq!(
        read_only_on(&superusers, who).unwrap().records[0],
        vec![Value::string(reader), Value::string(reader), Value::string("off")]
    );
    // without the role a superuser's read-only run is refused, never run as the superuser; one of the application's
    // role goes on as that role
    run(&superusers, "drop owned by moqui_sql_reader");
    run(&superusers, "drop role moqui_sql_reader");
    let err = read_only_on(&superusers, "select 1").unwrap_err();
    assert!(err.to_string().contains("needs the role moqui_sql_reader"), "{err}");
    assert_eq!(read_only(who).unwrap().records[0][0], Value::string(APP_ROLE));
    assert!(read_only("delete from test_entity").is_err());
}

fn socket_of(cluster: &EmbeddedCluster) -> PathBuf {
    PathBuf::from(cluster.tool_connect("moqui").host)
}

fn pid_of(value: &Value) -> i64 {
    moqui_lib::object::to_plain_string(value).parse().unwrap()
}
