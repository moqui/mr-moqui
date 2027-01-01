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

use std::path::{Path, PathBuf};

use moqui_core::driver::{DbConnection, DbDriver};
use moqui_lib::object::{basic_convert, Value};

use super::super::super::postgres::PostgresConn;
use super::super::{APP_PASSWORD_FILE, REPLICATION_PASSWORD_FILE};
use super::*;

/// The crate keeps the text alone of why a program did not start, so that text is what tells a busy file.
#[cfg(unix)]
#[test]
fn a_busy_program_is_known_by_its_text() {
    let started = |code| {
        let why = std::io::Error::from_raw_os_error(code).to_string();
        postgresql_embedded::Error::DatabaseInitializationError(why)
    };
    assert!(busy(&started(rustix::io::Errno::TXTBSY.raw_os_error())));
    let of_initdb =
        "Command error: stdout=; stderr=sh: 1: /x/bin/postgres: Text file busy\nno data was returned by command";
    assert!(busy(&postgresql_embedded::Error::DatabaseInitializationError(
        of_initdb.to_string()
    )));
    assert!(!busy(&started(rustix::io::Errno::NOENT.raw_os_error())));
}

pub(super) struct DirGuard(pub(super) PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_archive_unpacks_once_without_its_top_directory() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let install_dir = dir.join("install").join(SHIPPED_VERSION);
    install(&install_dir).unwrap();
    let postgres = install_dir.join("bin/postgres");
    assert!(postgres.is_file(), "{} is unpacked", postgres.display());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(
            postgres.metadata().unwrap().permissions().mode() & 0o111,
            0,
            "postgres is executable"
        );
    }
    assert!(!install_dir.join("bin/psql").exists(), "psql is not shipped");
    // a hard link of the archive: another name of a time zone
    let zone = |name: &str| std::fs::read(install_dir.join("share/timezone").join(name)).unwrap();
    assert_eq!(zone("GMT-0"), zone("Greenwich"));
    install(&install_dir).unwrap();
    let left: Vec<_> = std::fs::read_dir(dir.join("install"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(
        left,
        vec![std::ffi::OsString::from(SHIPPED_VERSION)],
        "no unpack directory is left"
    );
}

#[test]
fn the_shipped_version_is_of_the_shipped_major() {
    assert!(SHIPPED_VERSION.starts_with(&format!("{SHIPPED_MAJOR}.")));
}

/// The conf's `work-mem` reaches the cluster it starts; a setting not given keeps the default from code.
#[test]
fn a_cluster_started_with_work_mem_runs_with_it() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let options = StartOptions {
        settings: moqui_core::entity::datasource::EmbeddedSettings {
            work_mem: Some("7MB".to_string()),
            ..Default::default()
        },
        ..StartOptions::new(20)
    };
    let (cluster, driver) = EmbeddedCluster::start_with(&dir, &options).unwrap();
    let mut conn = driver.connect_postgres().unwrap();
    let rows = conn
        .query_once(
            "SELECT setting, unit, source FROM pg_settings WHERE name = 'work_mem'",
            &[],
        )
        .unwrap();
    // pg_settings gives work_mem in kB
    assert_eq!(rows[0].get("setting"), Some(&Value::string("7168")), "{rows:?}");
    assert_eq!(rows[0].get("unit"), Some(&Value::string("kB")));
    let buffers = show(&mut conn, "shared_buffers");
    assert!(buffers == "128MB" || buffers == "131072kB", "shared_buffers={buffers}");
    drop(conn);
    drop(cluster);
}

/// A datasource with `pg-stat-statements` on starts the cluster with the library preloaded and `track_io_timing` on,
/// and its database has the extension, whose view then reads (it refuses to without the preload).
#[test]
fn a_datasource_with_pg_stat_statements_has_the_extension_loaded() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let conf = moqui_lib::node::MNode::parse_text(
        "conf",
        r#"<moqui-conf><database-list><database name="postgres"/></database-list><entity-facade>
            <datasource group-name="transactional" database-conf-name="" pg-stat-statements="true"/>
        </entity-facade></moqui-conf>"#,
    )
    .unwrap();
    let conf = moqui_core::entity::datasource::datasource_conf(&conf, "transactional").unwrap();
    assert!(conf.pg_stat_statements && conf.preload_pg_stat_statements);
    std::fs::create_dir_all(&dir).unwrap();
    let db = crate::entity_db::open(conf, &dir, ClusterPasswords::default(), &dir.join("install"), 10).unwrap();
    let mut conn = db.driver.connect().unwrap();
    let rows = conn
        .query_once(
            "SELECT extname FROM pg_extension WHERE extname = 'pg_stat_statements'",
            &[],
        )
        .unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let rows = conn
        .query_once("SELECT current_setting('track_io_timing') AS io", &[])
        .unwrap();
    assert_eq!(rows[0].get("io"), Some(&Value::string("on")));
    conn.query_once("SELECT count(*) FROM pg_stat_statements", &[]).unwrap();
    // the extension is the superuser's; the application's role reads it and resets its counts (Tools, Queries)
    conn.query_once("SELECT pg_stat_statements_reset() AS reset", &[])
        .unwrap();
    drop(conn);
    drop(db);
}

#[test]
fn embedded_cluster_queries_stream_cache_and_drops() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    // its libraries are in the install's lib, which its programs search: this process's environment is left alone
    let library_path = std::env::var_os("LD_LIBRARY_PATH");
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    assert_eq!(std::env::var_os("LD_LIBRARY_PATH"), library_path);
    let data_dir = cluster.data_dir().to_path_buf();
    assert!(
        data_dir.join(".s.PGSQL.5432").exists(),
        "socket missing in {}",
        data_dir.display()
    );

    let mut conn = driver.connect_postgres().unwrap();
    assert_eq!(show(&mut conn, "fsync"), "on");
    assert_eq!(show(&mut conn, "logging_collector"), "off");
    assert_eq!(show(&mut conn, "max_connections"), "20");
    assert_eq!(show(&mut conn, "listen_addresses"), "");
    let buffers = show(&mut conn, "shared_buffers");
    assert!(buffers == "128MB" || buffers == "131072kB", "shared_buffers={buffers}");

    // a function of libxml2, which is in the install's lib
    let selected = conn
        .query_once(
            "SELECT cardinality(xpath('/root/item', '<root><item/></root>'::xml))",
            &[],
        )
        .unwrap();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].columns[0].1, Value::I32(1));

    let mut boxed = driver.connect().unwrap();
    let boxed_rows = boxed.query_once("SELECT 1", &[]).unwrap();
    assert_eq!(boxed_rows[0].columns[0].1, Value::I32(1));
    drop(boxed);

    conn.execute("CREATE TABLE note (body text)", &[]).unwrap();
    let inserted = conn
        .execute("INSERT INTO note (body) VALUES (?)", &[Value::string("hello?")])
        .unwrap();
    assert_eq!(inserted, 1);
    let notes = conn
        .query(
            "SELECT body FROM note WHERE body = ? AND '?' = '?'",
            &[Value::string("hello?")],
        )
        .unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].get("body"), Some(&Value::string("hello?")));

    round_trip_scalars(&mut conn);
    savepoint_keeps_the_first_row(&mut conn);
    a_savepoint_waits_with_the_statements_after_it(&mut conn);
    stream_requires_a_transaction(&mut conn);
    stream_reads_every_inserted_row(&mut conn);
    a_refused_stream_fails_at_open_and_a_closed_one_reopens(&mut conn);
    deferred_rows_go_out_as_statements_of_many_rows(&mut conn);
    rollback_ends_an_aborted_transaction_with_an_open_stream(&mut conn);
    statement_timeout_is_never_lifted_by_rounding(&mut conn);
    a_pipelined_begin_starts_the_transaction_its_first_statement_runs_in(&mut conn);
    deferred_writes_run_in_order_and_commit(&mut conn);
    a_deferred_failure_is_the_next_error_and_stops_the_commit(&mut conn);
    a_first_run_prepares_and_a_failed_one_keeps_no_statement(&mut conn);

    let mut other = driver.connect_postgres().unwrap();
    conn.begin().unwrap();
    conn.execute("INSERT INTO note (body) VALUES (?)", &[Value::string("hidden")])
        .unwrap();
    let unseen = other
        .query("SELECT body FROM note WHERE body = ?", &[Value::string("hidden")])
        .unwrap();
    assert!(unseen.is_empty(), "{unseen:?}");
    conn.commit().unwrap();
    let seen = other
        .query("SELECT body FROM note WHERE body = ?", &[Value::string("hidden")])
        .unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].get("body"), Some(&Value::string("hidden")));
    drop(other);

    let mut cached = driver.connect_postgres().unwrap();
    assert_eq!(cached.statement_cache_len(), 0);
    cached.query("SELECT 1", &[]).unwrap();
    cached.query("SELECT 1", &[]).unwrap();
    assert_eq!(cached.statement_cache_len(), 1);
    cached.query_once("SELECT 1", &[]).unwrap();
    cached.query_once("SELECT 2", &[]).unwrap();
    assert_eq!(cached.statement_cache_len(), 1);
    cached.canceller().cancel().unwrap();
    drop(cached);
    drop(conn);

    let pid = postmaster_pid(&data_dir);
    drop(cluster);
    assert!(
        !data_dir.join("postmaster.pid").exists(),
        "postmaster.pid still present"
    );
    assert!(!process_live(pid), "postmaster {pid} still alive");
}

/// The figures in plans/archive/EmbeddedPostgres.md: `cargo test -p moqui-host --lib postmaster_memory -- --nocapture`.
/// PSS splits shared_buffers across the processes that map it, so its sum is the cluster's share of RAM.
#[cfg(target_os = "linux")]
#[test]
fn postmaster_memory_stays_small_for_both_roles() {
    for role in [ClusterRole::Entity, ClusterRole::Sim] {
        let dir = temp_cluster_dir();
        let _guard = DirGuard(dir.clone());
        let options = StartOptions {
            role,
            ..StartOptions::new(20)
        };
        let (cluster, driver) = EmbeddedCluster::start_with(&dir, &options).unwrap();
        let mut conn = driver.connect_postgres().unwrap();
        conn.execute(
            "CREATE TABLE filler AS SELECT g, md5(g::text) AS t FROM generate_series(1, 20000) g",
            &[],
        )
        .unwrap();
        conn.query_once("SELECT count(*) FROM filler", &[]).unwrap();
        let pid = postmaster_pid(cluster.data_dir());
        let (processes, rss_kb, pss_kb) = cluster_memory(pid);
        println!(
            "{role:?}: {processes} processes, RSS sum {} MB, PSS sum {} MB",
            rss_kb / 1024,
            pss_kb / 1024
        );
        assert!(pss_kb < 200 * 1024, "{role:?} PSS {pss_kb} kB");
        drop(conn);
        drop(cluster);
    }
}

/// Only a cluster marked as scratch can parallelize restores and run without waiting for the disk.
#[test]
fn a_scratch_cluster_alone_does_not_sync() {
    for (scratch, expected) in [(false, "on"), (true, "off")] {
        let dir = temp_cluster_dir();
        let _guard = DirGuard(dir.clone());
        if scratch {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(SCRATCH_MARK), "").unwrap();
        }
        let (cluster, driver) = EmbeddedCluster::start_with(&dir, &StartOptions::new(20)).unwrap();
        assert_eq!(cluster.restore_jobs(DATABASE, 4), 1);
        assert_eq!(cluster.restore_jobs(DATABASE, 8), if scratch { 2 } else { 1 });
        assert_eq!(cluster.restore_jobs(DATABASE, 32), if scratch { 4 } else { 1 });
        assert_eq!(cluster.restore_jobs("moqui_content", 32), 1);
        let mut conn = driver.connect_postgres().unwrap();
        for name in ["fsync", "full_page_writes", "synchronous_commit"] {
            let rows = conn
                .query_once(&format!("SELECT current_setting('{name}') AS value"), &[])
                .unwrap();
            assert_eq!(
                rows[0].get("value"),
                Some(&Value::string(expected)),
                "{name}, scratch {scratch}"
            );
        }
    }
}

/// Process count and the RSS and PSS sums, in kB, of a postmaster and its children.
#[cfg(target_os = "linux")]
fn cluster_memory(postmaster: u32) -> (usize, u64, u64) {
    let mut pids = vec![postmaster];
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let ppid = stat
            .rfind(')')
            .and_then(|end| stat[end + 1..].split_whitespace().nth(1))
            .and_then(|field| field.parse::<u32>().ok());
        if ppid == Some(postmaster) {
            pids.push(pid);
        }
    }
    let mut rss = 0;
    let mut pss = 0;
    for pid in &pids {
        let rollup = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).unwrap_or_default();
        for line in rollup.lines() {
            let mut parts = line.split_whitespace();
            let (Some(name), Some(kb)) = (parts.next(), parts.next().and_then(|kb| kb.parse::<u64>().ok())) else {
                continue;
            };
            match name {
                "Rss:" => rss += kb,
                "Pss:" => pss += kb,
                _ => {}
            }
        }
    }
    (pids.len(), rss, pss)
}

/// A session the server ends or cancels fails the call that finds it with the server's reason, and leaves
/// the connection closed (or, for a cancel or a timeout, usable after a rollback); the pool then opens a new
/// one. The session is ended with `pg_terminate_backend`, as an administrator or a server shutdown ends it.
#[test]
fn connections_fail_cleanly_when_the_server_ends_or_cancels_them() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (_cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let mut admin = driver.connect_postgres().unwrap();
    admin
        .execute("CREATE TABLE ended (id text PRIMARY KEY, n int)", &[])
        .unwrap();
    for n in 0..120 {
        admin
            .execute(
                "INSERT INTO ended (id, n) VALUES (?, ?)",
                &[Value::string(format!("e{n}")), Value::I32(n)],
            )
            .unwrap();
    }
    let pid_of = |conn: &mut PostgresConn| {
        let rows = conn.query_once("SELECT pg_backend_pid() AS pid", &[]).unwrap();
        match rows[0].get("pid") {
            Some(Value::I32(pid)) => *pid,
            other => panic!("pid {other:?}"),
        }
    };
    /// End the session `pid` and wait until it is gone, and past the client's quiet time.
    fn end(admin: &mut PostgresConn, pid: i32) {
        admin
            .query_once("SELECT pg_terminate_backend(?)", &[Value::I32(pid)])
            .unwrap();
        let alive = "SELECT count(*) AS c FROM pg_stat_activity WHERE pid = ?";
        while admin.query_once(alive, &[Value::I32(pid)]).unwrap()[0].get("c") != Some(&Value::I64(0)) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }

    // Mid-transaction: the next statement fails and the connection is closed.
    let mut conn = driver.connect_postgres().unwrap();
    let pid = pid_of(&mut conn);
    conn.begin().unwrap();
    conn.execute("UPDATE ended SET n = n + 1 WHERE id = ?", &[Value::string("e1")])
        .unwrap();
    end(&mut admin, pid);
    let err = conn
        .execute("UPDATE ended SET n = n + 1 WHERE id = ?", &[Value::string("e2")])
        .unwrap_err();
    assert!(err.message().contains("terminating connection"), "{err}");
    assert!(DbConnection::is_closed(&conn));
    let _ = conn.rollback();

    // Mid-pipeline: rows held and writes sent unanswered; the commit fails and nothing is written.
    let mut conn = driver.connect_postgres().unwrap();
    let pid = pid_of(&mut conn);
    conn.begin().unwrap();
    let upsert = "INSERT INTO ended (id, n) VALUES (?, ?) ON CONFLICT (id) DO UPDATE SET n = EXCLUDED.n";
    for n in 0..40_u32 {
        let row = vec![Value::string(format!("p{n}")), Value::I64(i64::from(n))];
        conn.execute_deferred_row(upsert, row, u64::from(n)).unwrap();
    }
    conn.execute_deferred("UPDATE ended SET n = 0 WHERE id = ?", vec![Value::string("e3")], None)
        .unwrap();
    end(&mut admin, pid);
    assert!(conn.commit().is_err());
    assert!(DbConnection::is_closed(&conn));
    let _ = conn.rollback();
    let written = admin
        .query_once("SELECT count(*) AS c FROM ended WHERE id LIKE 'p%'", &[])
        .unwrap();
    assert_eq!(written[0].get("c"), Some(&Value::I64(0)));

    // Mid-stream: the rows already fetched are read, then the next fetch fails.
    let mut conn = driver.connect_postgres().unwrap();
    let pid = pid_of(&mut conn);
    conn.begin().unwrap();
    conn.open_stream("SELECT id FROM ended ORDER BY n", &[]).unwrap();
    assert!(conn.next_row().unwrap().is_some());
    end(&mut admin, pid);
    let mut failed = None;
    for _ in 0..200 {
        match conn.next_row() {
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(err) => {
                failed = Some(err);
                break;
            }
        }
    }
    assert!(failed.is_some(), "the stream ended without an error");
    assert!(DbConnection::is_closed(&conn));
    let _ = conn.rollback();

    // A statement timeout fires: the statement fails, and after the rollback the connection is used again.
    let mut conn = driver.connect_postgres().unwrap();
    conn.begin().unwrap();
    conn.set_statement_timeout(Some(std::time::Duration::from_millis(50)))
        .unwrap();
    let err = conn.query_once("SELECT pg_sleep(5)", &[]).unwrap_err();
    assert!(err.message().contains("statement timeout"), "{err}");
    conn.rollback().unwrap();
    assert!(!DbConnection::is_closed(&conn));
    assert_eq!(conn.query_once("SELECT 1", &[]).unwrap().len(), 1);

    // A cancel from another thread, as the deadline thread sends it.
    let canceller = conn.canceller();
    let cancelling = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        canceller.cancel().unwrap();
    });
    let err = conn.query_once("SELECT pg_sleep(5)", &[]).unwrap_err();
    cancelling.join().unwrap();
    assert!(err.message().contains("canceling statement"), "{err}");
    assert_eq!(conn.query_once("SELECT 1", &[]).unwrap().len(), 1);

    // The pool: a connection the server ended fails one call; the next has a new connection.
    let tx = moqui_core::transaction::TransactionManager::new(
        std::sync::Arc::new(driver.clone()) as std::sync::Arc<dyn DbDriver>,
        moqui_core::transaction::PoolConfig {
            min: 0,
            max: 4,
            reserve: 1,
            ..Default::default()
        },
    )
    .unwrap();
    let pid = tx
        .with_connection(|conn| conn.query_once("SELECT pg_backend_pid() AS pid", &[]))
        .unwrap()[0]
        .get("pid")
        .cloned();
    let Some(Value::I32(pid)) = pid else {
        panic!("pid {pid:?}")
    };
    end(&mut admin, pid);
    assert!(tx.with_connection(|conn| conn.query_once("SELECT 1", &[])).is_err());
    let again = tx.with_connection(|conn| conn.query_once("SELECT pg_backend_pid() AS pid", &[]));
    assert_ne!(again.unwrap()[0].get("pid"), Some(&Value::I32(pid)));
    let _ = tx.destroy_all_in_thread();
}

#[test]
fn same_version_restart_keeps_the_row() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    {
        let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
        let mut conn = driver.connect_postgres().unwrap();
        conn.execute("CREATE TABLE kept (n int)", &[]).unwrap();
        conn.execute("INSERT INTO kept (n) VALUES (?)", &[Value::I32(7)])
            .unwrap();
        drop(conn);
        drop(cluster);
    }
    let (_cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let mut conn = driver.connect_postgres().unwrap();
    let rows = conn.query("SELECT n FROM kept", &[]).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("n"), Some(&Value::I32(7)));
}

/// S4 (plans/archive/Sealed-Secrets.md §3.1): with the roles' passwords given (from `seal.json`), no file under the
/// cluster holds one, a cold start with them serves the data, and one with another superuser's password is refused.
#[test]
fn a_cluster_with_its_passwords_given_keeps_no_password_file_and_a_cold_start_opens_with_them() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (app, replication) = ("the-sealed-app-password-91c2", "the-sealed-replication-password-e05b");
    let with = |password: &str| StartOptions {
        passwords: ClusterPasswords {
            superuser: Some(password.to_string()),
            app: Some(app.to_string()),
            replication: Some(replication.to_string()),
        },
        ..StartOptions::new(20)
    };
    // its tools put the password into a URL as it is: base64's / and + are refused before anything starts
    let err = EmbeddedCluster::start_with(&dir, &with("a/b+c="))
        .map(|_| ())
        .unwrap_err();
    assert!(err.to_string().contains("letters, digits"), "{err}");
    let password = "the-sealed-superuser-password-7f3a";
    {
        let (mut cluster, driver) = EmbeddedCluster::start_with(&dir, &with(password)).unwrap();
        // adopting it with another password fails, and leaves the postmaster serving
        let owner = postmaster_pid(cluster.data_dir());
        assert!(EmbeddedCluster::start_with(&dir, &with("not-the-password")).is_err());
        assert!(process_live(owner), "a failed adoption stopped the postmaster");
        let mut conn = driver.connect_postgres().unwrap();
        conn.execute("CREATE TABLE kept (n int)", &[]).unwrap();
        conn.execute("INSERT INTO kept (n) VALUES (?)", &[Value::I32(7)])
            .unwrap();
        drop(conn);
        cluster.stop().unwrap();
    }
    let mut files = Vec::new();
    let mut stack = vec![dir.clone()];
    while let Some(next) = stack.pop() {
        for entry in std::fs::read_dir(&next).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() && entry.file_name() != "install" {
                stack.push(path);
            } else if path.is_file() {
                files.push(path);
            }
        }
    }
    for file in ["pgpass", APP_PASSWORD_FILE, REPLICATION_PASSWORD_FILE] {
        assert!(!dir.join(file).exists(), "{file}");
    }
    for file in &files {
        let bytes = std::fs::read(file).unwrap();
        for password in [password, app, replication] {
            assert!(
                !bytes
                    .windows(password.len())
                    .any(|window| window == password.as_bytes()),
                "{} holds {password}",
                file.display()
            );
        }
    }
    // a cold start: another password is refused, the given one serves the row
    let refused = EmbeddedCluster::start_with(&dir, &with("not-the-password"))
        .and_then(|(cluster, driver)| driver.connect_postgres().map(|conn| (cluster, conn)));
    if let Ok((mut cluster, _)) = refused {
        let _ = cluster.stop();
        panic!("another password connected");
    }
    let (_cluster, driver) = EmbeddedCluster::start_with(&dir, &with(password)).unwrap();
    let mut conn = driver.connect_postgres().unwrap();
    let rows = conn.query("SELECT n FROM kept", &[]).unwrap();
    assert_eq!(rows[0].get("n"), Some(&Value::I32(7)));
}

/// `save-db` and `load-save` on a runtime whose seal is closed (a passphrase seal no operator opened): the cluster's
/// `pgpass` when it has one, as a cluster made before S4 does, else an error, never a new `pgpass` the postmaster does
/// not know.
#[test]
fn a_closed_seal_falls_back_to_pgpass_only_when_the_cluster_has_one() {
    use moqui_core::seal::{keeper_for, Init, MethodKind, Mode, SealConf};
    let runtime = temp_cluster_dir();
    let _guard = DirGuard(runtime.clone());
    let dir = runtime.join("db").join("embedded");
    std::fs::create_dir_all(&dir).unwrap();
    let keeper = keeper_for(&runtime, SealConf::with_purpose("production")).unwrap();
    keeper.start(Mode::Operator).unwrap();
    keeper
        .init(Init {
            method: MethodKind::Passphrase,
            passphrase: Some(zeroize::Zeroizing::new("a closed seal's passphrase".to_string())),
        })
        .unwrap();
    keeper.seal();
    let err = sealed_passwords(&runtime, &dir).unwrap_err();
    assert!(err.to_string().contains("no pgpass"), "{err}");
    assert!(!dir.join("pgpass").exists());
    std::fs::write(dir.join("pgpass"), "a-cluster-made-before-s4").unwrap();
    assert!(sealed_passwords(&runtime, &dir).unwrap().superuser.is_none());
}

static RELATIVE_CLUSTER_SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Regression: `moqui load` passed the relative `runtime/db/embedded` straight into
/// postgresql_embedded, and the postmaster could not create its lock file because a
/// relative socket dir resolves against the wrong base. `start` must resolve to
/// absolute install/data/socket paths, so a relative dir boots and serves its socket.
#[test]
fn relative_cluster_dir_starts_and_serves_its_socket() {
    let name = format!(
        "pg-{}-{}",
        std::process::id(),
        RELATIVE_CLUSTER_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let rel = PathBuf::from(&name);
    let abs = std::env::current_dir().unwrap().join(&rel);
    let _guard = DirGuard(abs.clone());
    let (cluster, driver) = EmbeddedCluster::start(&rel, 20).unwrap();
    let data_dir = cluster.data_dir().to_path_buf();
    assert!(
        data_dir.is_absolute(),
        "data dir still relative: {}",
        data_dir.display()
    );
    let socket_dir = socket_dir_for(&data_dir, &std::env::temp_dir());
    assert!(
        socket_dir.join(".s.PGSQL.5432").exists(),
        "socket missing in {}",
        socket_dir.display()
    );
    let mut conn = driver.connect_postgres().unwrap();
    let rows = conn.query_once("SELECT 1", &[]).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].columns[0].1, Value::I32(1));
    drop(conn);
    drop(cluster);
    remove_scratch_socket(&data_dir);
}

#[test]
fn adopt_live_postmaster_keeps_the_same_pid() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    // Keep the original owner for normal cleanup: SIGKILL would strand Postgres's SysV interlock segment.
    let (mut owner, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let data_dir = owner.data_dir().to_path_buf();
    drop(driver);
    let pid = postmaster_pid(&data_dir);
    // initdb's clear-text `password` on the host lines is SCRAM after a start; one put back is rewritten again, and the
    // live postmaster adopted below is reloaded with it
    let hba = data_dir.join("pg_hba.conf");
    let host_methods = |text: &str| -> Vec<String> {
        text.lines()
            .map(str::trim)
            .filter(|line| line.starts_with("host"))
            .filter_map(|line| line.split_whitespace().nth(4).map(str::to_string))
            .collect()
    };
    let started = std::fs::read_to_string(&hba).unwrap();
    let methods = host_methods(&started);
    assert!(
        !methods.is_empty() && methods.iter().all(|method| method == "scram-sha-256"),
        "{started}"
    );
    std::fs::write(&hba, started.replace("scram-sha-256", "password")).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let adopted = std::fs::read_to_string(&hba).unwrap();
    assert!(
        host_methods(&adopted).iter().all(|method| method == "scram-sha-256"),
        "{adopted}"
    );
    assert_eq!(postmaster_pid(&data_dir), pid);
    let mut conn = driver.connect_postgres().unwrap();
    let rows = conn.query_once("SELECT 1", &[]).unwrap();
    assert_eq!(rows[0].columns[0].1, Value::I32(1));
    drop(conn);
    drop(cluster);
    assert_eq!(postmaster_pid(&data_dir), pid, "adopted postmaster was stopped");
    assert!(process_live(pid), "adopted postmaster {pid} must keep running");
    drop(driver);
    owner.stop().unwrap();
    assert!(!process_live(pid), "the original owner did not stop postmaster {pid}");
    assert!(!data_dir.join("postmaster.pid").exists());
}

#[test]
fn live_major_mismatch_refuses_with_the_pid() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (mut owner, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let data_dir = owner.data_dir().to_path_buf();
    drop(driver);
    let pid = postmaster_pid(&data_dir);
    std::fs::write(data_dir.join("PG_VERSION"), "17\n").unwrap();
    let err = start_error(&dir);
    assert!(err.message().contains(&pid.to_string()), "{err}");
    assert!(err.message().contains("17"), "{err}");
    assert!(err.message().contains(SHIPPED_VERSION), "{err}");
    assert!(process_live(pid), "refusing to adopt killed postmaster {pid}");
    // The mismatch was synthetic; restore it and let the existing owner perform pg_ctl's fast, waited shutdown.
    std::fs::write(data_dir.join("PG_VERSION"), format!("{SHIPPED_MAJOR}\n")).unwrap();
    owner.stop().unwrap();
    assert!(!process_live(pid), "the original owner did not stop postmaster {pid}");
    assert!(!data_dir.join("postmaster.pid").exists());
}

#[test]
fn a_lock_copied_from_another_live_cluster_is_not_adopted() {
    let live = temp_cluster_dir();
    let copy = temp_cluster_dir();
    let _guards = (DirGuard(live.clone()), DirGuard(copy.clone()));
    let (cluster, driver) = EmbeddedCluster::start(&live, 20).unwrap();
    drop(driver);
    let (stopped, stopped_driver) = EmbeddedCluster::start(&copy, 20).unwrap();
    drop(stopped_driver);
    let copy_data = stopped.data_dir().to_path_buf();
    drop(stopped);
    let pid = postmaster_pid(cluster.data_dir());
    std::fs::copy(
        cluster.data_dir().join("postmaster.pid"),
        copy_data.join("postmaster.pid"),
    )
    .unwrap();
    let err = start_error(&copy);
    assert!(err.message().contains(&pid.to_string()), "{err}");
    assert!(err.message().contains("copied lock"), "{err}");
    assert!(process_live(pid), "the live postmaster was touched");
    drop(cluster);
}

/// Process ids begin again in each run of a container or a Flatpak, so the lock a killed server left names whatever has
/// the id now, a thread of the server itself too. It is no postmaster to adopt, and does not stop the next start.
#[cfg(target_os = "linux")]
#[test]
fn a_left_lock_that_names_another_program_does_not_stop_the_start() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let data_dir = cluster.data_dir().to_path_buf();
    let lock = std::fs::read_to_string(data_dir.join("postmaster.pid")).unwrap();
    // the socket has a lock of its own, named by the port and in the directory that the first one says
    let lines: Vec<&str> = lock.lines().collect();
    let socket_lock = Path::new(lines[4]).join(format!(".s.PGSQL.{}.lock", lines[3]));
    let socket_text = std::fs::read_to_string(&socket_lock).unwrap();
    drop(driver);
    drop(cluster);
    // this test's own thread, which is alive and is no process of its own
    let thread = std::fs::read_link("/proc/thread-self").unwrap();
    let thread = thread.file_name().unwrap().to_str().unwrap();
    for (path, text) in [(data_dir.join("postmaster.pid"), &lock), (socket_lock, &socket_text)] {
        let (_, rest) = text.split_once('\n').unwrap();
        std::fs::write(path, format!("{thread}\n{rest}")).unwrap();
    }
    assert!(process_live(thread.parse().unwrap()) && !postmaster_live(&data_dir));
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    assert!(postmaster_live(&data_dir));
    drop(driver);
    drop(cluster);
}

/// A lock file with a negative pid is a standalone backend's (initdb's own, `postgres --single`): one of a process that is
/// gone, as a first start killed at the wrong moment leaves, does not stop the next start; one of a live process does,
/// and says whose it is.
#[test]
fn a_standalone_backends_lock_stops_a_start_only_while_the_process_lives() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let lock = cluster.data_dir().join("postmaster.pid");
    let data = cluster.data_dir().display().to_string();
    drop(driver);
    drop(cluster);
    let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
    let left = format!("-{}\n{data}\n1766500000\n0\n\n", child.id());
    std::fs::write(&lock, &left).unwrap();
    let err = start_error(&dir);
    assert!(
        err.message()
            .contains(&format!("standalone Postgres process {}", child.id())),
        "{err}"
    );
    assert_eq!(std::fs::read_to_string(&lock).unwrap(), left);
    child.kill().unwrap();
    child.wait().unwrap();
    let (_cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    driver.connect_postgres().unwrap();
}

/// A postmaster whose owner process is gone, as one a killed node leaves, is taken over: the next start keeps the same
/// postmaster, names itself the owner and stops it on drop.
#[test]
fn a_postmaster_whose_owner_is_gone_is_taken_over_and_stopped() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let data_dir = cluster.data_dir().to_path_buf();
    drop(driver);
    assert_eq!(owner_pid(&data_dir), Some(std::process::id()));
    let pid = postmaster_pid(&data_dir);
    let _kill = KillGuard(pid);
    std::mem::forget(cluster);
    std::fs::write(data_dir.join(OWNER_FILE), format!("{}\n", gone_pid())).unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    assert_eq!(
        postmaster_pid(&data_dir),
        pid,
        "the postmaster was taken over, not restarted"
    );
    assert_eq!(owner_pid(&data_dir), Some(std::process::id()));
    drop(driver);
    drop(cluster);
    assert!(!process_live(pid), "the taken-over postmaster {pid} was not stopped");
    assert_eq!(owner_pid(&data_dir), None, "the owner file stays after the stop");
}

/// A postmaster an earlier image of this process started, as one a restart's exec leaves when its stop did not finish,
/// is taken over by this image and stopped on drop: the process id is the same, the image is not.
#[test]
fn a_postmaster_of_an_earlier_image_is_taken_over_and_stopped() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let data_dir = cluster.data_dir().to_path_buf();
    drop(driver);
    let pid = postmaster_pid(&data_dir);
    let _kill = KillGuard(pid);
    std::mem::forget(cluster);
    std::fs::write(
        data_dir.join(OWNER_FILE),
        format!("{} before-exec\n", std::process::id()),
    )
    .unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    assert_eq!(postmaster_pid(&data_dir), pid, "taken over, not restarted");
    assert_eq!(
        users_of(&data_dir).first().and_then(|owner| owner.image.clone()),
        Some(image_token().to_string())
    );
    drop(driver);
    drop(cluster);
    assert!(!process_live(pid), "the taken-over postmaster {pid} was not stopped");
}

/// A command (`moqui save-db` of a stopped server) stops the postmaster it started, and a second handle in one process
/// stops nothing.
#[test]
fn a_command_stops_its_own_postmaster() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let mut options = StartOptions::new(20);
    options.command = true;
    let (command, driver) = EmbeddedCluster::start_with(&dir, &options).unwrap();
    let data_dir = command.data_dir().to_path_buf();
    drop(driver);
    let pid = postmaster_pid(&data_dir);
    let _kill = KillGuard(pid);
    let (second, driver) = EmbeddedCluster::start_with(&dir, &options).unwrap();
    drop((second, driver));
    assert!(process_live(pid), "a second handle stops nothing");
    drop(command);
    assert!(!process_live(pid), "the command left postmaster {pid}");
}

/// A server that starts beside a command (`moqui save-db`) and ends before it leaves the postmaster to it, so the dump is
/// whole; the command stops it then.
#[test]
fn a_server_that_ends_first_leaves_the_postmaster_to_the_command() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let mut options = StartOptions::new(20);
    options.command = true;
    let (command, driver) = EmbeddedCluster::start_with(&dir, &options).unwrap();
    let data_dir = command.data_dir().to_path_buf();
    let pid = postmaster_pid(&data_dir);
    let _kill = KillGuard(pid);
    // what a server beside it is told of comes from the postmaster itself
    assert_eq!(running_settings(&data_dir), Some((20, false)));
    let (server, servers_driver) = EmbeddedCluster::start(&dir, 30).unwrap();
    assert_eq!(running_settings(&data_dir), Some((20, false)));
    drop((servers_driver, server));
    assert!(process_live(pid), "the server stopped the command's postmaster {pid}");
    driver.connect_postgres().unwrap();
    drop((driver, command));
    assert!(!process_live(pid), "the command left postmaster {pid}");
    assert_eq!(owner_pid(&data_dir), None);
}

/// Whoever ends last stops the postmaster: one another process still uses goes on after its owner, and is that
/// process's then. A process that was killed counts for nothing.
#[cfg(target_os = "linux")]
#[test]
fn the_last_process_that_uses_a_postmaster_stops_it() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let data_dir = cluster.data_dir().to_path_buf();
    drop(driver);
    let pid = postmaster_pid(&data_dir);
    let _kill = KillGuard(pid);
    let mut user = std::process::Command::new("sleep").arg("60").spawn().unwrap();
    let file = data_dir.join(OWNER_FILE);
    let mut named = std::fs::read_to_string(&file).unwrap();
    let namespace = pid_namespace().unwrap();
    named.push_str(&format!(
        "{} other {namespace}\n{} gone {namespace}\n",
        user.id(),
        gone_pid()
    ));
    std::fs::write(&file, named).unwrap();
    drop(cluster);
    assert!(process_live(pid), "stopped under process {}", user.id());
    assert_eq!(owner_pid(&data_dir), Some(user.id()));

    // one that starts beside it is a user too, and leaves the postmaster to it
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let named: Vec<u32> = users_of(&data_dir).iter().map(|user| user.pid).collect();
    assert_eq!(named, [user.id(), std::process::id()]);
    drop((driver, cluster));
    assert!(process_live(pid), "stopped under process {}", user.id());
    assert_eq!(users_of(&data_dir).len(), 1);

    // it was killed: the next start takes the postmaster over and stops it
    user.kill().unwrap();
    user.wait().unwrap();
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    assert_eq!(postmaster_pid(&data_dir), pid, "taken over, not restarted");
    drop((driver, cluster));
    assert!(!process_live(pid), "postmaster {pid} was left");
}

#[test]
fn only_a_gone_owner_hands_its_postmaster_over() {
    let live = |pid: u32| pid == 100 || pid == 200;
    let owner = |pid: u32, image: Option<&str>, namespace: Option<&str>| Owner {
        pid,
        image: image.map(str::to_string),
        namespace: namespace.map(str::to_string),
        command: false,
    };
    let me = owner(100, Some("a"), Some("pid:[1]"));
    assert!(!takes_over(None, &me, live), "no owner file: adopted as before");
    assert!(
        !takes_over(Some(&owner(200, Some("b"), Some("pid:[1]"))), &me, live),
        "a live owner keeps its postmaster"
    );
    assert!(
        !takes_over(Some(&owner(100, Some("a"), Some("pid:[1]"))), &me, live),
        "a second handle in the owner's image"
    );
    assert!(
        takes_over(Some(&owner(300, Some("b"), Some("pid:[1]"))), &me, live),
        "the owner is gone"
    );
    // an exec keeps the process id: the image that wrote the file is gone, and this one takes the postmaster over
    assert!(
        takes_over(Some(&owner(100, Some("before"), Some("pid:[1]"))), &me, live),
        "an earlier image of this process"
    );
    assert!(
        takes_over(Some(&owner(100, None, None)), &me, live),
        "this process's id from an older build's file"
    );
    // another PID namespace (a second container on the runtime's volume, each its pid 1): another process, whose
    // liveness this one cannot tell, whatever its id
    let container = owner(1, Some("a"), Some("pid:[1]"));
    assert!(
        !takes_over(Some(&owner(1, Some("b"), Some("pid:[2]"))), &container, |_| false),
        "the same id in another namespace"
    );
    assert!(
        !takes_over(Some(&owner(7, Some("b"), Some("pid:[2]"))), &container, |_| false),
        "another id in another namespace"
    );
    assert!(
        takes_over(Some(&owner(1, Some("b"), None)), &container, |_| false),
        "a file with no namespace counts as this one's"
    );
}

#[test]
fn the_owner_file_round_trips() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(owner_pid(&dir), None);
    let (me, command) = (Owner::this_image(false), Owner::this_image(true));
    write_users(&dir, std::slice::from_ref(&me));
    assert_eq!(users_of(&dir), std::slice::from_ref(&me));
    #[cfg(target_os = "linux")]
    assert!(
        Owner::this_image(false)
            .namespace
            .is_some_and(|namespace| namespace.starts_with("pid:[")),
        "{:?}",
        Owner::this_image(false)
    );
    // the image token: time and a random part, never empty or the clock alone
    let token = image_token();
    let (time, random) = token.split_once('-').unwrap_or_else(|| panic!("{token}"));
    assert!(!time.is_empty() && random.len() == 16, "{token}");
    // an older build's file names the process alone
    std::fs::write(dir.join(OWNER_FILE), "1234\n").unwrap();
    assert_eq!(
        users_of(&dir),
        [Owner {
            pid: 1234,
            image: None,
            namespace: None,
            command: false
        }]
    );
    write_users(&dir, &[command.clone(), me.clone()]);
    assert_eq!(users_of(&dir), [command, me]);
    assert_eq!(owner_pid(&dir), Some(std::process::id()));
    remove_owner(&dir);
    assert_eq!(owner_pid(&dir), None);
    remove_owner(&dir);
}

/// The id of a process that has ended and been reaped.
fn gone_pid() -> u32 {
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    assert!(!process_live(pid));
    pid
}

#[test]
fn clusters_share_one_install_and_an_old_one_moves_there() {
    let root = temp_cluster_dir();
    let _guard = DirGuard(root.clone());
    let runtime = root.join("runtime");
    let first = runtime.join("db/first");
    // An install from an earlier build, inside the first cluster directory.
    let (cluster, driver) = EmbeddedCluster::start(&first, 20).unwrap();
    drop(driver);
    drop(cluster);
    assert!(first.join("install").join(SHIPPED_VERSION).is_dir());
    let shared = shared_install_dir(&runtime, &first);
    assert_eq!(
        shared,
        std::fs::canonicalize(&runtime).unwrap().join("install/postgres")
    );
    assert!(
        shared.join(SHIPPED_VERSION).join("bin").is_dir(),
        "the old install moved"
    );
    assert!(!first.join("install").exists());
    // The install a later build unpacked in runtime/db moves to runtime/install the same way.
    let other_runtime = root.join("other/runtime");
    std::fs::create_dir_all(other_runtime.join("db")).unwrap();
    std::fs::rename(&shared, other_runtime.join("db/install")).unwrap();
    let moved = shared_install_dir(&other_runtime, &other_runtime.join("db/embedded"));
    assert_eq!(
        moved,
        std::fs::canonicalize(&other_runtime).unwrap().join("install/postgres")
    );
    assert!(
        moved.join(SHIPPED_VERSION).join("bin").is_dir(),
        "the runtime/db install moved"
    );
    assert!(!other_runtime.join("db/install").exists());
    std::fs::rename(&moved, &shared).unwrap();
    let options = StartOptions {
        install_dir: Some(shared.clone()),
        ..StartOptions::new(20)
    };
    let (one, one_driver) = EmbeddedCluster::start_with(&first, &options).unwrap();
    let (two, two_driver) = EmbeddedCluster::start_with(runtime.join("db/second"), &options).unwrap();
    assert!(!runtime.join("db/second/install").exists());
    for driver in [&one_driver, &two_driver] {
        let rows = driver.connect_postgres().unwrap().query_once("SELECT 1", &[]).unwrap();
        assert_eq!(rows.len(), 1);
    }
    drop((one_driver, two_driver));
    drop(one);
    drop(two);
}

#[test]
fn dead_pid_starts_a_new_postmaster() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let data_dir = cluster.data_dir().to_path_buf();
    drop(driver);
    let pid = postmaster_pid(&data_dir);
    let _kill = KillGuard(pid);
    std::mem::forget(cluster);
    kill_pid(pid);
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let mut conn = driver.connect_postgres().unwrap();
    let rows = conn.query_once("SELECT 1", &[]).unwrap();
    assert_eq!(rows[0].columns[0].1, Value::I32(1));
    drop(conn);
    drop(cluster);
}

#[test]
fn stopped_major_mismatch_names_the_missing_binaries() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, _driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let data_dir = cluster.data_dir().to_path_buf();
    drop(cluster);
    std::fs::write(data_dir.join("PG_VERSION"), "17\n").unwrap();
    let err = start_error(&dir);
    assert!(err.message().contains("17"), "{err}");
    assert!(err.message().contains(SHIPPED_VERSION), "{err}");
    assert!(err.message().contains("binaries"), "{err}");
}

#[test]
fn stopped_major_mismatch_with_a_sibling_install_does_not_upgrade() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, _driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let data_dir = cluster.data_dir().to_path_buf();
    drop(cluster);
    std::fs::write(data_dir.join("PG_VERSION"), "17\n").unwrap();
    let upgrade = dir.join("postgresql-17").join("bin").join("pg_upgrade");
    std::fs::create_dir_all(upgrade.parent().unwrap()).unwrap();
    std::fs::write(&upgrade, b"").unwrap();
    let err = start_error(&dir);
    assert!(err.message().contains("17"), "{err}");
    assert!(err.message().contains(SHIPPED_VERSION), "{err}");
    assert!(err.message().contains("pg_upgrade"), "{err}");
    assert_eq!(std::fs::read(&upgrade).unwrap(), b"");
}

#[test]
fn save_db_round_trips_the_search_schema() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let mut conn = driver.connect_postgres().unwrap();
    conn.execute("CREATE SCHEMA search", &[]).unwrap();
    conn.execute("CREATE TABLE search.kept (body text)", &[]).unwrap();
    conn.execute("INSERT INTO search.kept (body) VALUES (?)", &[Value::string("kept")])
        .unwrap();
    let dump = dir.join("moqui.dump");
    // SEC-TLS-97: a plain dump is this user's alone, one written over a readable file too
    std::fs::write(&dump, b"").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&dump, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    cluster.save_db(&dump).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(std::fs::metadata(&dump).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let header = std::fs::read(&dump).unwrap();
    assert!(header.starts_with(b"PGDMP"), "dump is not custom format");
    let list = std::process::Command::new(dir.join("install").join(SHIPPED_VERSION).join("bin/pg_restore"))
        .arg("--list")
        .arg(&dump)
        .output()
        .unwrap();
    assert!(list.status.success(), "{}", String::from_utf8_lossy(&list.stderr));
    let listed = String::from_utf8_lossy(&list.stdout);
    assert!(listed.contains("search"), "{listed}");
    drop(conn);
    conn_drop_schema(&driver);
    cluster.load_save(&dump).unwrap();
    let mut conn = driver.connect_postgres().unwrap();
    let rows = conn.query("SELECT body FROM search.kept", &[]).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("body"), Some(&Value::string("kept")));
}

/// Another database of the cluster (the content group's): created on first use, listed, and dumped and restored on its
/// own; the dumps beside the main one are found by database name.
#[test]
fn a_second_database_is_created_listed_dumped_and_restored() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let (cluster, _driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    assert!(cluster.other_databases().unwrap().is_empty());
    let content = cluster.database_driver("moqui_content").unwrap();
    let mut conn = content.connect_postgres().unwrap();
    conn.execute("CREATE TABLE kept (body text)", &[]).unwrap();
    conn.execute("INSERT INTO kept (body) VALUES (?)", &[Value::string("content")])
        .unwrap();
    drop(conn);
    // a second call finds it there
    cluster.database_driver("moqui_content").unwrap();
    assert_eq!(cluster.other_databases().unwrap(), vec!["moqui_content".to_string()]);
    assert!(cluster.database_driver("bad name").is_err());
    let target = cluster.tool_connect_database("moqui_content", "moqui_content");
    assert_eq!(target.database, "moqui_content");

    let dump = dir.join("moqui_content.dump");
    cluster.save_database("moqui_content", &dump).unwrap();
    let mut conn = content.connect_postgres().unwrap();
    conn.execute("DROP TABLE kept", &[]).unwrap();
    drop(conn);
    cluster.load_database("moqui_content", &dump).unwrap();
    let mut conn = content.connect_postgres().unwrap();
    let rows = conn.query("SELECT body FROM kept", &[]).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("body"), Some(&Value::string("content")));

    let saves = dir.join("save");
    std::fs::create_dir_all(&saves).unwrap();
    for name in [
        "moqui.dump",
        "moqui_content.dump",
        "moqui.dump.part",
        "opensearch-data.tar.gz",
        "bad-name.dump",
        "moqui-20261103T101010Z-manual.dump",
        "moqui_content-20261103T101010Z-manual.dump",
        "moqui_content-20261102T020000Z-d.dump",
    ] {
        std::fs::write(saves.join(name), b"").unwrap();
    }
    assert_eq!(
        sibling_dumps(&saves.join("moqui.dump")),
        vec![("moqui_content".to_string(), saves.join("moqui_content.dump"))]
    );
    assert_eq!(
        sibling_dumps(&saves.join("moqui-20261103T101010Z-manual.dump")),
        vec![(
            "moqui_content".to_string(),
            saves.join("moqui_content-20261103T101010Z-manual.dump")
        )]
    );
    // the dump being written names the file it becomes
    assert_eq!(
        database_dump_path(&saves.join("moqui.dump.part"), "moqui_content"),
        saves.join("moqui_content.dump")
    );
    assert_eq!(
        database_dump_path(
            &saves.join("moqui-20261103T101010Z-manual.dump.partial"),
            "moqui_content"
        ),
        saves.join("moqui_content-20261103T101010Z-manual.dump")
    );
    assert_eq!(
        database_dump_path(&saves.join("backup.dump"), "moqui_content"),
        saves.join("moqui_content-backup.dump")
    );
}

fn start_error(dir: &Path) -> moqui_lib::error::Error {
    match EmbeddedCluster::start(dir, 20) {
        Err(err) => err,
        Ok((cluster, _driver)) => {
            panic!("start succeeded for {}", cluster.data_dir().display());
        }
    }
}

fn conn_drop_schema(driver: &PostgresDriver) {
    let mut conn = driver.connect_postgres().unwrap();
    conn.execute("DROP SCHEMA search CASCADE", &[]).unwrap();
}

/// Stops a postmaster a test left running, as when it panics. SIGQUIT is Postgres's immediate shutdown, which still
/// removes its SysV interlock segment; SIGKILL would strand that segment (macOS allows 32), so it is only the fallback.
struct KillGuard(u32);

impl Drop for KillGuard {
    fn drop(&mut self) {
        let signal = |name: &str| {
            let _ = std::process::Command::new("kill")
                .args([name, &self.0.to_string()])
                .status();
        };
        if !process_live(self.0) {
            return;
        }
        signal("-QUIT");
        for _ in 0..50 {
            if !process_live(self.0) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        signal("-9");
    }
}

fn kill_pid(pid: u32) {
    let status = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .expect("kill");
    assert!(status.success(), "kill {pid}");
    for _ in 0..50 {
        if !process_live(pid) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("postmaster {pid} still present after kill");
}

fn round_trip_scalars(conn: &mut PostgresConn) {
    conn.execute(
        "CREATE TABLE sample (
                    txt text,
                    flag boolean,
                    i2 int2,
                    i4 int4,
                    i8 int8,
                    f4 float4,
                    f8 float8,
                    n numeric,
                    ts timestamptz,
                    d date,
                    t time,
                    b bytea,
                    z int4
                )",
        &[],
    )
    .unwrap();
    let timestamp = kind("2024-07-15 01:14:00", "Timestamp");
    let date = kind("2024-07-15", "Date");
    let time = kind("01:14:00", "Time");
    let decimal = kind("3950.123456", "BigDecimal");
    let bytes = Value::Bytes(vec![1, 2, 3, 255]);
    conn.execute(
        "INSERT INTO sample (txt, flag, i2, i4, i8, f4, f8, n, ts, d, t, b, z) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        &[
            Value::string("alpha"),
            Value::Bool(true),
            Value::I32(4),
            Value::I32(7),
            Value::I64(9),
            Value::F64(1.5),
            Value::F64(2.25),
            decimal.clone(),
            timestamp.clone(),
            date.clone(),
            time.clone(),
            bytes.clone(),
            Value::Null,
        ],
    )
    .unwrap();
    let rows = conn
        .query(
            "SELECT txt, flag, i2, i4, i8, f4, f8, n, ts, d, t, b, z FROM sample",
            &[],
        )
        .unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.get("txt"), Some(&Value::string("alpha")));
    assert_eq!(row.get("flag"), Some(&Value::Bool(true)));
    assert_eq!(row.get("i2"), Some(&Value::I32(4)));
    assert_eq!(row.get("i4"), Some(&Value::I32(7)));
    assert_eq!(row.get("i8"), Some(&Value::I64(9)));
    assert_eq!(row.get("f4"), Some(&Value::F64(1.5)));
    assert_eq!(row.get("f8"), Some(&Value::F64(2.25)));
    assert_eq!(row.get("n"), Some(&decimal));
    assert_eq!(row.get("ts"), Some(&timestamp));
    assert_eq!(row.get("d"), Some(&date));
    assert_eq!(row.get("t"), Some(&time));
    assert_eq!(row.get("b"), Some(&bytes));
    assert_eq!(row.get("z"), Some(&Value::Null));
}

fn savepoint_keeps_the_first_row(conn: &mut PostgresConn) {
    conn.execute("CREATE TABLE sp (n int)", &[]).unwrap();
    conn.begin().unwrap();
    conn.execute("INSERT INTO sp (n) VALUES (?)", &[Value::I32(1)]).unwrap();
    conn.savepoint("my sp").unwrap();
    conn.execute("INSERT INTO sp (n) VALUES (?)", &[Value::I32(2)]).unwrap();
    conn.rollback_to_savepoint("my sp").unwrap();
    conn.release_savepoint("my sp").unwrap();
    conn.commit().unwrap();
    let rows = conn.query("SELECT n FROM sp", &[]).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("n"), Some(&Value::I32(1)));
}

/// A savepoint with nothing unanswered before it, and a release, go out with the next statement that waits: a savepoint
/// around deferred rows is one round trip, and its release goes with the commit. With a write unanswered the savepoint
/// waits, and the write's failure is its error. A commit goes out with the writes before it unless one is checked here.
fn a_savepoint_waits_with_the_statements_after_it(conn: &mut PostgresConn) {
    conn.execute("CREATE TABLE sp_trips (n int PRIMARY KEY)", &[]).unwrap();
    let insert = "INSERT INTO sp_trips (n) VALUES (?)";
    conn.begin().unwrap();
    // the statement prepared first (a cold deferred statement waits to prepare)
    conn.execute_deferred(insert, vec![Value::I32(1)], None).unwrap();
    conn.finish_deferred().unwrap();
    let before = moqui_core::driver::thread_round_trips();
    conn.savepoint("trips").unwrap();
    conn.execute_deferred(insert, vec![Value::I32(2)], None).unwrap();
    conn.finish_deferred().unwrap();
    conn.release_savepoint("trips").unwrap();
    conn.commit().unwrap();
    assert_eq!(moqui_core::driver::thread_round_trips() - before, 2);

    conn.begin().unwrap();
    conn.savepoint("undo").unwrap();
    let duplicate = conn.execute(insert, &[Value::I32(1)]).unwrap_err();
    assert!(duplicate.message().contains("duplicate key"), "{duplicate}");
    conn.rollback_to_savepoint("undo").unwrap();
    conn.release_savepoint("undo").unwrap();
    conn.execute(insert, &[Value::I32(3)]).unwrap();
    conn.commit().unwrap();

    conn.begin().unwrap();
    conn.execute_deferred(insert, vec![Value::I32(1)], None).unwrap();
    let earlier = conn.savepoint("late").unwrap_err();
    assert!(earlier.message().contains("duplicate key"), "{earlier}");
    conn.rollback().unwrap();

    // the COMMIT goes out with the writes; a write that fails is the commit's error, and nothing of it is written
    conn.begin().unwrap();
    conn.execute_deferred(insert, vec![Value::I32(4)], None).unwrap();
    let before = moqui_core::driver::thread_round_trips();
    conn.commit().unwrap();
    assert_eq!(moqui_core::driver::thread_round_trips() - before, 1);
    conn.begin().unwrap();
    conn.execute_deferred(insert, vec![Value::I32(5)], None).unwrap();
    conn.execute_deferred(insert, vec![Value::I32(1)], None).unwrap();
    let failed = conn.commit().unwrap_err();
    assert!(failed.message().contains("duplicate key"), "{failed}");
    conn.rollback().unwrap();
    // an update that must change a row is waited for first, and one that changed none stops the commit
    conn.begin().unwrap();
    conn.execute_deferred(insert, vec![Value::I32(6)], None).unwrap();
    conn.execute_deferred(
        "UPDATE sp_trips SET n = 7 WHERE n = ?",
        vec![Value::I32(99)],
        Some("no row changed".to_string()),
    )
    .unwrap();
    let unchanged = conn.commit().unwrap_err();
    assert!(unchanged.message().contains("no row changed"), "{unchanged}");
    conn.rollback().unwrap();

    // an update the server checks goes with the commit: one round trip, and one that changes no row fails it
    let update = "UPDATE sp_trips SET n = ? WHERE n = ?";
    for _ in 0..2 {
        conn.begin().unwrap();
        conn.execute_deferred_update(update, vec![Value::I32(4), Value::I32(4)], "not there".to_string())
            .unwrap();
        conn.commit().unwrap();
    }
    conn.begin().unwrap();
    conn.execute_deferred_update(update, vec![Value::I32(4), Value::I32(4)], "not there".to_string())
        .unwrap();
    let before = moqui_core::driver::thread_round_trips();
    conn.commit().unwrap();
    assert_eq!(moqui_core::driver::thread_round_trips() - before, 1);
    conn.begin().unwrap();
    conn.execute_deferred(insert, vec![Value::I32(8)], None).unwrap();
    conn.execute_deferred_update(
        update,
        vec![Value::I32(9), Value::I32(99)],
        "row 99 not there".to_string(),
    )
    .unwrap();
    let missing = conn.commit().unwrap_err();
    assert_eq!(missing.message(), "row 99 not there");
    conn.rollback().unwrap();

    // a deferred statement never prepared on this connection is prepared as it goes: no wait of its own
    let cold = "UPDATE sp_trips SET n = n WHERE n = ? AND 'cold' = 'cold'";
    conn.begin().unwrap();
    let before = moqui_core::driver::thread_round_trips();
    conn.execute_deferred(cold, vec![Value::I32(1)], None).unwrap();
    conn.commit().unwrap();
    assert_eq!(moqui_core::driver::thread_round_trips() - before, 1);
    // one sent behind a failed write was never prepared: the rollback forgets it, and the next use prepares it
    let later = "UPDATE sp_trips SET n = n WHERE n = ? AND 'later' = 'later'";
    conn.begin().unwrap();
    conn.execute_deferred(insert, vec![Value::I32(1)], None).unwrap();
    conn.execute_deferred(later, vec![Value::I32(1)], None).unwrap();
    assert!(conn.commit().is_err());
    conn.rollback().unwrap();
    conn.begin().unwrap();
    conn.execute_deferred(later, vec![Value::I32(1)], None).unwrap();
    conn.execute_deferred(later, vec![Value::I32(2)], None).unwrap();
    conn.commit().unwrap();
    // a statement prepared deferred is prepared again, with its types, for a waited call
    assert_eq!(conn.execute(cold, &[Value::I32(1)]).unwrap(), 1);

    let rows = conn.query("SELECT n FROM sp_trips ORDER BY n", &[]).unwrap();
    let numbers: Vec<_> = rows.iter().filter_map(|row| row.get("n").cloned()).collect();
    assert_eq!(
        numbers,
        vec![Value::I32(1), Value::I32(2), Value::I32(3), Value::I32(4)]
    );
}

fn stream_requires_a_transaction(conn: &mut PostgresConn) {
    let err = conn.open_stream("SELECT 1", &[]).unwrap_err();
    assert!(err.message().contains("transaction is required"), "{err}");
    assert!(!conn.stream_open());
}

fn stream_reads_every_inserted_row(conn: &mut PostgresConn) {
    conn.execute("CREATE TABLE streamed (n int)", &[]).unwrap();
    conn.begin().unwrap();
    for n in 1..=51 {
        conn.execute("INSERT INTO streamed (n) VALUES (?)", &[Value::I32(n)])
            .unwrap();
    }
    conn.open_stream("SELECT n FROM streamed ORDER BY n", &[]).unwrap();
    assert!(conn.stream_open());
    for n in 1..=51 {
        let row = conn.next_row().unwrap().unwrap_or_else(|| panic!("missing row {n}"));
        assert_eq!(row.get("n"), Some(&Value::I32(n)));
    }
    assert!(conn.next_row().unwrap().is_none());
    assert!(conn.stream_open());
    conn.close_stream().unwrap();
    assert!(!conn.stream_open());
    conn.commit().unwrap();
}

/// The `DECLARE` goes out with the first `FETCH`, so a query the server refuses still fails at the open, with its
/// own error. The `CLOSE` goes out with the next request, so the cursor can be declared again right after it.
fn a_refused_stream_fails_at_open_and_a_closed_one_reopens(conn: &mut PostgresConn) {
    conn.begin().unwrap();
    let err = conn
        .open_stream("SELECT no_such_column FROM streamed", &[])
        .unwrap_err();
    assert!(err.message().contains("no_such_column"), "{err}");
    assert!(!conn.stream_open());
    conn.rollback().unwrap();

    conn.begin().unwrap();
    conn.open_stream("SELECT n FROM streamed WHERE n > ? ORDER BY n", &[Value::I32(49)])
        .unwrap();
    assert_eq!(conn.next_row().unwrap().unwrap().get("n"), Some(&Value::I32(50)));
    conn.close_stream().unwrap();
    conn.open_stream("SELECT n FROM streamed ORDER BY n", &[]).unwrap();
    let mut count = 0;
    while conn.next_row().unwrap().is_some() {
        count += 1;
    }
    assert_eq!(count, 51);
    conn.close_stream().unwrap();
    conn.commit().unwrap();
}

/// Rows of one upsert go out several to a statement. A key the held rows already have goes after them (one upsert
/// cannot change a row twice), another statement or a query sends them first, a rollback drops them, and a
/// row the server refuses fails the commit.
fn deferred_rows_go_out_as_statements_of_many_rows(conn: &mut PostgresConn) {
    conn.execute("CREATE TABLE batched (id text PRIMARY KEY, n int NOT NULL)", &[])
        .unwrap();
    conn.execute("CREATE TABLE beside (id text PRIMARY KEY)", &[]).unwrap();
    let upsert = "INSERT INTO batched (id, n) VALUES (?, ?) ON CONFLICT (id) DO UPDATE SET n = EXCLUDED.n";
    let key = |id: &str| {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        id.hash(&mut hasher);
        hasher.finish()
    };
    let row = |conn: &mut PostgresConn, id: &str, n: i32| {
        conn.execute_deferred_row(upsert, vec![Value::string(id), Value::I32(n)], key(id))
            .unwrap();
    };
    conn.begin().unwrap();
    for n in 0..125 {
        row(conn, &format!("r{n}"), n);
        if n == 60 {
            // The same key again, and a row of another statement between.
            row(conn, "r7", 700);
            conn.execute_deferred_row("INSERT INTO beside (id) VALUES (?)", vec![Value::string("b")], 1)
                .unwrap();
        }
    }
    // A query sends what is held first, and sees it.
    let counted = conn.query("SELECT count(*) AS c FROM batched", &[]).unwrap();
    assert_eq!(counted[0].get("c"), Some(&Value::I64(125)));
    row(conn, "r124", 1240);
    conn.commit().unwrap();
    let rows = conn.query(
        "SELECT id, n FROM batched WHERE id IN (?, ?, ?)",
        &[Value::string("r7"), Value::string("r100"), Value::string("r124")],
    );
    let rows = rows.unwrap();
    let n_of = |id: &str| {
        rows.iter()
            .find(|row| row.get("id") == Some(&Value::string(id)))
            .and_then(|row| row.get("n").cloned())
    };
    assert_eq!(n_of("r7"), Some(Value::I32(700)));
    assert_eq!(n_of("r100"), Some(Value::I32(100)));
    assert_eq!(n_of("r124"), Some(Value::I32(1240)));
    assert_eq!(conn.query("SELECT id FROM beside", &[]).unwrap().len(), 1);

    conn.begin().unwrap();
    row(conn, "dropped", 1);
    conn.rollback().unwrap();
    let dropped = conn.query("SELECT id FROM batched WHERE id = ?", &[Value::string("dropped")]);
    assert!(dropped.unwrap().is_empty());

    conn.begin().unwrap();
    row(conn, "fine", 1);
    conn.execute_deferred_row(upsert, vec![Value::string("refused"), Value::Null], key("refused"))
        .unwrap();
    let err = conn.commit().unwrap_err();
    assert!(err.message().contains("null value"), "{err}");
    conn.rollback().unwrap();
    let fine = conn.query("SELECT id FROM batched WHERE id = ?", &[Value::string("fine")]);
    assert!(fine.unwrap().is_empty());
}

/// ROLLBACK closes the cursor itself, so a stream left open in an aborted transaction does not stop it.
fn rollback_ends_an_aborted_transaction_with_an_open_stream(conn: &mut PostgresConn) {
    conn.begin().unwrap();
    conn.open_stream("SELECT n FROM streamed ORDER BY n", &[]).unwrap();
    assert!(conn.next_row().unwrap().is_some());
    assert!(conn.query_once("SELECT 1 / 0", &[]).is_err());
    conn.rollback().unwrap();
    assert!(!conn.stream_open());
    assert_eq!(conn.query_once("SELECT 1", &[]).unwrap().len(), 1);
}

/// A deadline that has passed is an error, and a sub-millisecond remainder still sets a limit.
fn statement_timeout_is_never_lifted_by_rounding(conn: &mut PostgresConn) {
    conn.begin().unwrap();
    assert!(conn.set_statement_timeout(Some(std::time::Duration::ZERO)).is_err());
    conn.rollback().unwrap();
    conn.begin().unwrap();
    conn.set_statement_timeout(Some(std::time::Duration::from_micros(300)))
        .unwrap();
    assert_eq!(show(conn, "statement_timeout"), "1ms");
    conn.rollback().unwrap();
}

/// `BEGIN` is sent without waiting, and the statement after it runs in the transaction it starts.
fn a_pipelined_begin_starts_the_transaction_its_first_statement_runs_in(conn: &mut PostgresConn) {
    conn.execute("CREATE TABLE piped (n int PRIMARY KEY)", &[]).unwrap();
    conn.begin().unwrap();
    conn.execute("INSERT INTO piped (n) VALUES (?)", &[Value::I32(1)])
        .unwrap();
    conn.rollback().unwrap();
    assert!(conn.query("SELECT n FROM piped", &[]).unwrap().is_empty());
    // `SET LOCAL` outside a transaction does nothing.
    conn.begin().unwrap();
    conn.query_once("SET LOCAL application_name = 'piped'", &[]).unwrap();
    assert_eq!(show(conn, "application_name"), "piped");
    conn.commit().unwrap();
    assert_ne!(show(conn, "application_name"), "piped");
}

/// Deferred writes run in the order sent, a read on the connection sees them, and more than the pipeline
/// holds commit.
fn deferred_writes_run_in_order_and_commit(conn: &mut PostgresConn) {
    conn.begin().unwrap();
    for n in 1..=600 {
        conn.execute_deferred("INSERT INTO piped (n) VALUES (?)", vec![Value::I32(n)], None)
            .unwrap();
    }
    conn.execute_deferred(
        "UPDATE piped SET n = ? WHERE n = ?",
        vec![Value::I32(1000), Value::I32(600)],
        Some("no row 600".to_string()),
    )
    .unwrap();
    let rows = conn.query("SELECT count(*) AS c, max(n) AS m FROM piped", &[]).unwrap();
    assert_eq!(rows[0].get("c"), Some(&Value::I64(600)));
    assert_eq!(rows[0].get("m"), Some(&Value::I32(1000)));
    conn.execute_deferred("DELETE FROM piped WHERE n > ?", vec![Value::I32(500)], None)
        .unwrap();
    conn.commit().unwrap();
    let rows = conn.query("SELECT count(*) AS c FROM piped", &[]).unwrap();
    assert_eq!(rows[0].get("c"), Some(&Value::I64(500)));
    // Out of a transaction it runs at once.
    conn.execute_deferred("DELETE FROM piped WHERE n > ?", vec![Value::I32(10)], None)
        .unwrap();
    let rows = conn.query("SELECT count(*) AS c FROM piped", &[]).unwrap();
    assert_eq!(rows[0].get("c"), Some(&Value::I64(10)));
}

/// A deferred statement that fails is the error of the next call that waits, not the "transaction is aborted"
/// of that call's own statement. Left to the commit, it fails the commit (which would otherwise roll back
/// without an error), and so does a deferred update that changed no row.
fn a_deferred_failure_is_the_next_error_and_stops_the_commit(conn: &mut PostgresConn) {
    conn.begin().unwrap();
    conn.execute_deferred("INSERT INTO piped (n) VALUES (?)", vec![Value::I32(1)], None)
        .unwrap();
    let err = conn.query("SELECT n FROM piped", &[]).unwrap_err();
    assert!(err.message().contains("duplicate key"), "{err}");
    conn.rollback().unwrap();

    conn.begin().unwrap();
    conn.execute_deferred("INSERT INTO piped (n) VALUES (?)", vec![Value::I32(11)], None)
        .unwrap();
    conn.execute_deferred("INSERT INTO piped (n) VALUES (?)", vec![Value::I32(2)], None)
        .unwrap();
    conn.execute_deferred("INSERT INTO piped (n) VALUES (?)", vec![Value::I32(12)], None)
        .unwrap();
    let err = conn.commit().unwrap_err();
    assert!(err.message().contains("duplicate key"), "{err}");
    conn.rollback().unwrap();

    conn.begin().unwrap();
    conn.execute_deferred(
        "UPDATE piped SET n = n WHERE n = ?",
        vec![Value::I32(99)],
        Some("no row 99".to_string()),
    )
    .unwrap();
    let err = conn.finish_deferred().unwrap_err();
    assert_eq!(err.message(), "no row 99");
    conn.rollback().unwrap();
    let rows = conn.query("SELECT count(*) AS c FROM piped", &[]).unwrap();
    assert_eq!(rows[0].get("c"), Some(&Value::I64(10)));
}

/// A statement's first run prepares it in the same round trip, and later runs use it. A first run that fails
/// after the statement parsed keeps none, and the next run prepares it again.
fn a_first_run_prepares_and_a_failed_one_keeps_no_statement(conn: &mut PostgresConn) {
    let before = conn.statement_cache_len();
    let select = "SELECT n FROM piped WHERE n <= ? ORDER BY n";
    for _ in 0..2 {
        let rows = conn.query(select, &[Value::I32(2)]).unwrap();
        let numbers: Vec<_> = rows.iter().map(|row| row.get("n").cloned()).collect();
        assert_eq!(numbers, [Some(Value::I32(1)), Some(Value::I32(2))]);
        assert_eq!(conn.statement_cache_len(), before + 1);
    }
    let insert = "INSERT INTO piped (n) SELECT ?";
    let err = conn.execute(insert, &[Value::I32(1)]).unwrap_err();
    assert!(err.message().contains("duplicate key"), "{err}");
    assert_eq!(conn.statement_cache_len(), before + 1);
    assert_eq!(conn.execute(insert, &[Value::I32(77)]).unwrap(), 1);
    assert_eq!(conn.execute(insert, &[Value::I32(78)]).unwrap(), 1);
    assert_eq!(conn.statement_cache_len(), before + 2);
}

fn show(conn: &mut PostgresConn, name: &str) -> String {
    let rows = conn.query_once(&format!("SHOW {name}"), &[]).unwrap();
    match &rows[0].columns[0].1 {
        Value::String(text) => text.clone(),
        other => panic!("show {name}: {other:?}"),
    }
}

fn kind(text: &str, java_type: &str) -> Value {
    let converted = basic_convert(&Value::string(text), java_type);
    assert!(
        !matches!(converted.value, Value::String(_)),
        "{text} did not convert to {java_type}: {:?}",
        converted.value
    );
    converted.value
}

pub(super) fn temp_cluster_dir() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    // the clock is only microseconds on macOS, so parallel tests need the counter to get different directories
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = format!("moqui-pg-{}-{nanos}-{seq}", std::process::id());
    if Path::new("/tmp").is_dir() {
        PathBuf::from("/tmp").join(name)
    } else {
        std::env::temp_dir().join(name)
    }
}

fn postmaster_pid(data_dir: &Path) -> u32 {
    let text = std::fs::read_to_string(data_dir.join("postmaster.pid")).unwrap();
    text.lines().next().unwrap().trim().parse().unwrap()
}

#[test]
fn a_shell_safe_data_dir_keeps_its_socket() {
    let data_dir = Path::new("/srv/moqui/runtime/db/embedded/data");
    assert_eq!(socket_dir_for(data_dir, Path::new("/tmp")), data_dir);
}

#[test]
fn a_long_socket_path_uses_a_private_name_that_fits_on_this_platform() {
    use std::os::unix::net::SocketAddr;
    let temp = Path::new("/tmp");
    let mut direct = PathBuf::from("/test");
    while SocketAddr::from_pathname(direct.join("x/.s.PGSQL.5432")).is_ok() {
        direct.push("x");
    }
    assert_eq!(socket_dir_for(&direct, temp), direct);
    let long = direct.join("x");
    let socket = socket_dir_for(&long, temp);
    assert_eq!(socket.parent(), Some(temp));
    assert!(SocketAddr::from_pathname(socket.join(".s.PGSQL.5432")).is_ok());
    assert_eq!(socket_dir_for(&long, &long), socket);
    assert_ne!(socket_dir_for(&long.join("other"), &long), socket);
}

#[test]
fn a_data_dir_with_a_space_has_its_socket_in_temp_under_a_stable_name() {
    let data_dir = Path::new("/Users/x/Library/Application Support/org.moqui.desktop/runtime/db/embedded/data");
    let temp = Path::new("/var/folders/ab/cd/T");
    let socket = socket_dir_for(data_dir, temp);
    assert!(socket.starts_with(temp), "{}", socket.display());
    let name = socket.file_name().unwrap().to_str().unwrap();
    assert!(
        name.starts_with("moqui-pg-") && name.len() == "moqui-pg-".len() + 16,
        "{name}"
    );
    assert_eq!(
        socket_dir_for(data_dir, temp),
        socket,
        "the same data dir finds the same socket"
    );
    let other = Path::new("/Users/x/Library/Application Support/other/data");
    assert_ne!(socket_dir_for(other, temp), socket);
    // A temp dir that is not shell safe either falls back to /tmp.
    assert!(socket_dir_for(data_dir, Path::new("/odd temp")).starts_with("/tmp"));
}

#[test]
fn a_cluster_under_a_path_with_a_space_starts_with_its_socket_in_temp() {
    let root = temp_cluster_dir();
    let _guard = DirGuard(root.clone());
    let dir = root.join("Application Support").join("embedded");
    let (cluster, driver) = EmbeddedCluster::start(&dir, 20).unwrap();
    let socket_dir = socket_dir_for(cluster.data_dir(), &std::env::temp_dir());
    let _socket_guard = DirGuard(socket_dir.clone());
    remove_scratch_socket(cluster.data_dir());
    assert_ne!(socket_dir, cluster.data_dir());
    assert!(
        socket_dir.join(".s.PGSQL.5432").exists(),
        "socket missing in {}",
        socket_dir.display()
    );
    let mut conn = driver.connect_postgres().unwrap();
    let rows = conn.query_once("SELECT 1", &[]).unwrap();
    assert_eq!(rows[0].columns[0].1, Value::I32(1));
    let data_dir = cluster.data_dir().to_owned();
    drop(conn);
    drop(cluster);
    remove_scratch_socket(&data_dir);
    assert!(!socket_dir.exists());
    assert!(data_dir.is_dir());
}

/// SEC-DAT-06: the superuser's password file is written `0600` before the setup reads it, and one already there (an
/// older run's, made with the umask) is made so, its password kept.
#[cfg(unix)]
#[test]
fn the_password_file_is_this_user_s_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let fresh = dir.join("embedded/pgpass");
    private_password_file(&fresh, "pw-1").unwrap();
    assert_eq!(mode(&fresh), 0o600);
    assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "pw-1");
    std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o664)).unwrap();
    private_password_file(&fresh, "pw-2").unwrap();
    assert_eq!(mode(&fresh), 0o600);
    assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "pw-1");
}

/// SEC-OUT-06: a socket directory under temp that was already there is used only when it is this user's with mode
/// 0700; one another user could write in is refused before the server starts.
#[cfg(unix)]
#[test]
fn a_socket_dir_that_is_not_this_user_s_alone_is_refused() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    let owned = dir.join("pgpass");
    private_password_file(&owned, "pw").unwrap();
    let socket_dir = dir.join("socket");
    std::fs::create_dir(&socket_dir).unwrap();
    std::fs::set_permissions(&socket_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(socket_dir_private(&socket_dir, &owned).is_ok());
    std::fs::set_permissions(&socket_dir, std::fs::Permissions::from_mode(0o1777)).unwrap();
    let refused = socket_dir_private(&socket_dir, &owned).unwrap_err().to_string();
    assert!(refused.contains("not this user's alone"), "{refused}");
    // a symlink to a directory is not the directory
    std::fs::set_permissions(&socket_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let link = dir.join("link");
    std::os::unix::fs::symlink(&socket_dir, &link).unwrap();
    assert!(socket_dir_private(&link, &owned).is_err());
}

/// SEC-CLI-114: a sealed dump is opened for a restore only with its recipient's identity, read from an identity file
/// with its comments; it is decrypted whole into an owner-only file under the runtime's `db` directory, which goes
/// when the restore is done, and one that was changed opens to nothing and leaves nothing; a plain dump is used as it is.
#[test]
fn a_sealed_dump_opens_for_a_restore_only_with_its_key_and_leaves_no_plain_file() {
    use std::io::Write as _;

    let runtime = temp_cluster_dir();
    let _guard = DirGuard(runtime.clone());
    std::fs::create_dir_all(&runtime).unwrap();
    let identity = Identity::generate().unwrap();
    let file = format!(
        "# created: 2026-11-19T00:00:00Z\n# public key: {}\n{}\n",
        identity.recipient(),
        identity.secret_text()
    );
    let read = identity_of(&file).unwrap();
    assert_eq!(read.recipient(), identity.recipient());
    assert!(identity_of("# only a comment\n").is_err());

    let sealed = runtime.join("moqui-20261119T020000Z-manual.dump.age");
    let mut writer = moqui_lib::age::Encryptor::new(Vec::new(), &identity.recipient()).unwrap();
    writer.write_all(b"PGDMP and the rest of a dump").unwrap();
    std::fs::write(&sealed, writer.finish().unwrap()).unwrap();

    let refused = opened_dump(&runtime, "moqui", &sealed, None).err().unwrap();
    assert!(refused.message().contains("--identity"), "{refused}");
    let other = Identity::generate().unwrap();
    assert!(opened_dump(&runtime, "moqui", &sealed, Some(&other)).is_err());

    let opened = opened_dump(&runtime, "moqui", &sealed, Some(&identity)).unwrap();
    let path = opened.path().to_path_buf();
    assert!(path.starts_with(runtime.join("db")), "{}", path.display());
    assert_eq!(std::fs::read(&path).unwrap(), b"PGDMP and the rest of a dump");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    drop(opened);
    assert!(!path.exists(), "the plain file stays after the restore");

    let mut changed = std::fs::read(&sealed).unwrap();
    let last = changed.len() - 3;
    changed[last] ^= 1;
    std::fs::write(&sealed, &changed).unwrap();
    assert!(opened_dump(&runtime, "moqui", &sealed, Some(&identity)).is_err());
    let left: Vec<_> = std::fs::read_dir(runtime.join("db")).unwrap().flatten().collect();
    assert!(left.is_empty(), "a dump that did not open left {left:?}");

    let plain = runtime.join("moqui.dump");
    std::fs::write(&plain, b"PGDMP").unwrap();
    assert_eq!(
        opened_dump(&runtime, "moqui", &plain, None).unwrap().path(),
        plain.as_path()
    );
    assert!(plain.exists(), "a plain dump is deleted after");
}

/// SEC-TLS-98: a restore takes beside the chosen dump only the `moqui_<name>` dumps one save wrote with it; another file
/// that shares the suffix (a template's or the superuser database's name, one someone put in the folder) is not restored.
#[test]
fn a_restore_takes_only_moqui_sibling_dumps() {
    let saves = std::env::temp_dir().join(format!("moqui-sibling-dumps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&saves);
    std::fs::create_dir_all(&saves).unwrap();
    for name in [
        "moqui.dump",
        "moqui_content.dump",
        "template1.dump",
        "template0.dump",
        "postgres.dump",
        "planted.dump",
        "moqui_.dump",
    ] {
        std::fs::write(saves.join(name), b"").unwrap();
    }
    assert_eq!(
        sibling_dumps(&saves.join("moqui.dump")),
        vec![("moqui_content".to_string(), saves.join("moqui_content.dump"))]
    );
    let _ = std::fs::remove_dir_all(&saves);
}

/// While another process works on a stopped cluster no start opens it, and while one starts it no command takes it. The
/// lock goes with its holder, so the file that stays keeps nobody out.
#[test]
fn a_stopped_cluster_is_kept_to_the_command_that_works_on_it() {
    let dir = temp_cluster_dir();
    let _guard = DirGuard(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let dir = crate::embedded::plain_path(std::fs::canonicalize(&dir).unwrap());

    // another process's lock, as a file of its own
    let other = offline_file(&dir).unwrap();
    other.try_lock().unwrap();
    let refused = EmbeddedCluster::start(&dir, 5).map(drop).unwrap_err().to_string();
    assert!(
        refused.contains("a command works on the stopped database in"),
        "{refused}"
    );
    assert!(!dir.join("data").exists(), "nothing was started");
    assert!(lock_offline(&dir).is_err());
    drop(other);

    let start = starting(&dir).unwrap();
    assert!(start.is_some());
    assert!(
        lock_offline(&dir).is_err(),
        "a start holds it until its postmaster is there"
    );
    drop(start);

    let held = lock_offline(&dir).unwrap();
    assert!(starting(&dir).unwrap().is_none(), "the command's own start goes on");
    drop(held);
    assert!(dir.join(OFFLINE_FILE).exists());
    assert!(starting(&dir).unwrap().is_some());
}
