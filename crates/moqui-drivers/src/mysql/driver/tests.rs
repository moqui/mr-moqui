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

fn must<T>(result: Result<T, Error>) -> T {
    match result {
        Ok(value) => value,
        Err(err) => panic!("{err}"),
    }
}

fn column(column_type: ColumnType) -> mysql::Column {
    mysql::Column::new(column_type).with_character_set(45)
}

#[test]
fn types_are_send() {
    fn assert_send<T: Send>() {}
    fn assert_sync<T: Send + Sync>() {}
    assert_send::<MysqlConn>();
    assert_sync::<MysqlCancel>();
    assert_sync::<MysqlDriver>();
}

/// Each connection sets the datasource's isolation level for its session, as Java's pool does; with none it keeps the
/// server's default.
#[test]
fn a_connection_sets_the_isolation_level_it_is_given() {
    let driver = MysqlDriver::new("my.example", 3306, "u", "p", "moqui", false);
    assert_eq!(driver.endpoint.init(), ["SET NAMES utf8mb4"]);
    let driver = driver.isolation(Some("READ COMMITTED"));
    assert_eq!(
        driver.endpoint.init(),
        [
            "SET NAMES utf8mb4",
            "SET SESSION TRANSACTION ISOLATION LEVEL READ COMMITTED"
        ]
    );
}

/// On a server, whose default is InnoDB's REPEATABLE READ, the session runs at the level the driver was given.
#[test]
fn a_session_on_the_server_runs_at_the_level_given() {
    let Some(driver) = test_driver() else {
        tracing::debug!("MySQL was not reachable");
        return;
    };
    let mut conn = must(driver.isolation(Some("READ COMMITTED")).connect_mysql());
    let rows = must(conn.query("SELECT @@SESSION.transaction_isolation AS level", &[]));
    assert_eq!(rows[0].get("level"), Some(&Value::string("READ-COMMITTED")));
}

#[test]
fn maps_mysql_values() {
    assert_eq!(
        must(map_cell(&column(ColumnType::MYSQL_TYPE_LONG), MysqlValue::NULL)),
        Value::Null
    );
    assert_eq!(
        must(map_cell(&column(ColumnType::MYSQL_TYPE_LONG), MysqlValue::Int(7))),
        Value::I32(7)
    );
    assert_eq!(
        must(map_cell(&column(ColumnType::MYSQL_TYPE_LONGLONG), MysqlValue::Int(7))),
        Value::I64(7)
    );
    let unsigned_int = column(ColumnType::MYSQL_TYPE_LONG).with_flags(ColumnFlags::UNSIGNED_FLAG);
    assert_eq!(
        must(map_cell(&unsigned_int, MysqlValue::Int(3_000_000_000))),
        Value::I64(3_000_000_000)
    );
    let big = must(map_cell(
        &column(ColumnType::MYSQL_TYPE_LONGLONG).with_flags(ColumnFlags::UNSIGNED_FLAG),
        MysqlValue::UInt(u64::MAX),
    ));
    assert_eq!(
        big,
        basic_convert(&Value::String(u64::MAX.to_string()), "BigDecimal").value
    );
    assert_eq!(
        must(map_cell(
            &column(ColumnType::MYSQL_TYPE_DOUBLE),
            MysqlValue::Double(1.5)
        )),
        Value::F64(1.5)
    );
    let decimal = must(map_cell(
        &column(ColumnType::MYSQL_TYPE_NEWDECIMAL),
        MysqlValue::Bytes(b"12.50".to_vec()),
    ));
    assert_eq!(
        decimal,
        basic_convert(&Value::String("12.50".into()), "BigDecimal").value
    );
    let date = must(map_cell(
        &column(ColumnType::MYSQL_TYPE_DATE),
        MysqlValue::Date(2020, 1, 2, 0, 0, 0, 0),
    ));
    assert_eq!(date, basic_convert(&Value::String("2020-01-02".into()), "Date").value);
    let time = must(map_cell(
        &column(ColumnType::MYSQL_TYPE_TIME),
        MysqlValue::Time(false, 0, 3, 4, 5, 6),
    ));
    assert_eq!(
        time,
        basic_convert(&Value::String("03:04:05.000006".into()), "Time").value
    );
    let stamp = must(map_cell(
        &column(ColumnType::MYSQL_TYPE_DATETIME),
        MysqlValue::Date(2020, 1, 2, 3, 4, 5, 0),
    ));
    assert_eq!(
        stamp,
        basic_convert(&Value::String("2020-01-02 03:04:05".into()), "Timestamp").value
    );
    assert_eq!(
        must(map_cell(
            &column(ColumnType::MYSQL_TYPE_VARCHAR),
            MysqlValue::Bytes(b"one".to_vec())
        )),
        Value::string("one")
    );
    let binary = mysql::Column::new(ColumnType::MYSQL_TYPE_BLOB).with_character_set(CHARSET_BINARY);
    assert_eq!(
        must(map_cell(&binary, MysqlValue::Bytes(b"\0\xff".to_vec()))),
        Value::Bytes(vec![0, 255])
    );
    assert_eq!(
        must(map_cell(
            &column(ColumnType::MYSQL_TYPE_BIT),
            MysqlValue::Bytes(vec![0x01])
        )),
        Value::I64(1)
    );
    assert!(to_mysql_value(&Value::List(vec![])).is_err());
    assert_eq!(must(quote_ident("a`b")), "`a``b`");
    assert!(quote_ident("").is_err());
}

#[test]
fn zero_dates_are_null() {
    let date = column(ColumnType::MYSQL_TYPE_DATE);
    let stamp = column(ColumnType::MYSQL_TYPE_DATETIME);
    assert_eq!(
        must(map_cell(&date, MysqlValue::Date(0, 0, 0, 0, 0, 0, 0))),
        Value::Null
    );
    assert_eq!(
        must(map_cell(&date, MysqlValue::Date(2020, 0, 0, 0, 0, 0, 0))),
        Value::Null
    );
    assert_eq!(
        must(map_cell(&stamp, MysqlValue::Date(0, 0, 0, 0, 0, 0, 0))),
        Value::Null
    );
    assert_eq!(
        must(map_cell(&date, MysqlValue::Bytes(b"0000-00-00".to_vec()))),
        Value::Null
    );
    assert_eq!(
        must(map_cell(&stamp, MysqlValue::Bytes(b"0000-00-00 00:00:00".to_vec()))),
        Value::Null
    );
    assert_eq!(
        must(map_cell(&stamp, MysqlValue::Bytes(b"2020-01-02 03:04:05".to_vec()))),
        basic_convert(&Value::String("2020-01-02 03:04:05".into()), "Timestamp").value
    );
}

#[test]
fn the_statement_timeout_suits_the_server_and_never_lifts_by_rounding() {
    use std::time::Duration;

    assert_eq!(
        must(timeout_sql(false, Some(Duration::from_millis(2500)))),
        "SET SESSION max_execution_time = 2500"
    );
    assert_eq!(
        must(timeout_sql(true, Some(Duration::from_millis(2500)))),
        "SET SESSION max_statement_time = 2.500"
    );
    assert_eq!(
        must(timeout_sql(false, Some(Duration::from_micros(300)))),
        "SET SESSION max_execution_time = 1"
    );
    assert_eq!(
        must(timeout_sql(true, Some(Duration::from_micros(300)))),
        "SET SESSION max_statement_time = 0.001"
    );
    assert!(timeout_sql(false, Some(Duration::ZERO)).is_err());
    assert!(timeout_sql(true, Some(Duration::ZERO)).is_err());
    assert_eq!(must(timeout_sql(false, None)), "SET SESSION max_execution_time = 0");
    assert_eq!(must(timeout_sql(true, None)), "SET SESSION max_statement_time = 0.000");
    assert!(is_mariadb("10.11.6-MariaDB-0+deb12u1"));
    assert!(!is_mariadb("8.0.36"));
}

fn parse_test_spec(spec: &str) -> Option<(&str, &str, &str, u16, &str)> {
    let spec = spec.trim();
    let (userinfo, rest) = spec.rsplit_once('@')?;
    let (username, password) = userinfo.split_once(':')?;
    let (hostport, database) = rest.split_once('/')?;
    let (host, port) = hostport.rsplit_once(':')?;
    let port = port.parse().ok()?;
    if host.is_empty() || database.is_empty() {
        return None;
    }
    Some((username, password, host, port, database))
}

fn test_driver() -> Option<MysqlDriver> {
    if let Ok(spec) = std::env::var("MOQUI_TEST_MYSQL") {
        let (username, password, host, port, database) =
            parse_test_spec(&spec).expect("MOQUI_TEST_MYSQL must be user:pass@host:port/database");
        let driver = MysqlDriver::new(host, port, username, password, database, false);
        return driver.connect_mysql().ok().map(|_| driver);
    }
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], 3306));
    if std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_secs(1)).is_err() {
        return None;
    }
    let driver = MysqlDriver::new("127.0.0.1", 3306, "root", "", "mysql", false);
    driver.connect_mysql().ok().map(|_| driver)
}

#[test]
fn parses_mysql_test_target() {
    assert_eq!(
        parse_test_spec("root:secret@127.0.0.1:3307/app"),
        Some(("root", "secret", "127.0.0.1", 3307, "app"))
    );
    assert_eq!(
        parse_test_spec("root:@127.0.0.1:3306/mysql"),
        Some(("root", "", "127.0.0.1", 3306, "mysql"))
    );
    assert!(parse_test_spec("not a target").is_none());
}

/// The server bounds only SELECT by `max_execution_time` (MariaDB bounds every statement by `max_statement_time`);
/// a statement of another kind that runs past the transaction's deadline is ended by the deadline timer's
/// `KILL QUERY`, so neither server keeps a timed-out write running.
#[test]
fn a_statement_past_the_transaction_deadline_is_killed() {
    let Some(driver) = test_driver() else {
        tracing::debug!("MySQL was not reachable");
        return;
    };
    let manager = must(moqui_core::transaction::TransactionManager::new(
        Arc::new(driver),
        moqui_core::transaction::PoolConfig {
            min: 0,
            max: 2,
            reserve: 1,
            acquire_timeout: std::time::Duration::from_secs(10),
            ..Default::default()
        },
    ));
    let started = std::time::Instant::now();
    let outcome = manager.run(
        moqui_core::transaction::TransactionAttribute::ForceNew,
        Some(std::time::Duration::from_secs(1)),
        || manager.with_connection(|conn| conn.execute("DO SLEEP(6)", &[])),
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(4),
        "ran {elapsed:?}: {outcome:?}"
    );
    // MySQL ends a killed DO SLEEP early with a result of 1 rather than an error; the frame is rollback-only
    // either way, so the run fails.
    assert!(outcome.is_err(), "{outcome:?}");
}

#[test]
fn round_trip_stream_and_statement_cache() {
    let Some(driver) = test_driver() else {
        tracing::debug!("MySQL was not reachable");
        return;
    };
    let mut conn = must(driver.connect_mysql());
    must(conn.execute(
        "CREATE TEMPORARY TABLE moqui_mysql_roundtrip (
                    id INT NOT NULL PRIMARY KEY,
                    name VARCHAR(64) NULL
                )",
        &[],
    ));
    let insert = "INSERT INTO moqui_mysql_roundtrip (id, name) VALUES (?, ?)";
    assert_eq!(must(conn.execute(insert, &[Value::I32(1), Value::string("one")])), 1);
    assert_eq!(must(conn.execute(insert, &[Value::I32(2), Value::string("two")])), 1);
    let select = "SELECT id, name FROM moqui_mysql_roundtrip ORDER BY id";
    let rows = must(conn.query(select, &[]));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].get("id"), Some(&Value::I32(1)));
    assert_eq!(rows[0].get("name"), Some(&Value::string("one")));
    assert_eq!(rows[1].get("id"), Some(&Value::I32(2)));
    assert_eq!(rows[1].get("name"), Some(&Value::string("two")));

    must(conn.open_stream(select, &[]));
    assert!(conn.stream_open());
    assert!(conn.execute("SELECT 1", &[]).is_err());
    let first = must(conn.next_row()).expect("first streamed row");
    let second = must(conn.next_row()).expect("second streamed row");
    assert!(must(conn.next_row()).is_none());
    must(conn.close_stream());
    assert!(!conn.stream_open());
    assert_eq!(first.get("id"), Some(&Value::I32(1)));
    assert_eq!(second.get("name"), Some(&Value::string("two")));

    let mut cached = must(driver.connect_mysql());
    let probe = "SELECT ? AS id";
    let first = must(cached.query(probe, &[Value::I32(1)]));
    let second = must(cached.query(probe, &[Value::I32(2)]));
    assert_eq!(cached.statement_cache_len(), 1);
    assert!(matches!(first[0].columns[0].1, Value::I32(1) | Value::I64(1)));
    assert!(matches!(second[0].columns[0].1, Value::I32(2) | Value::I64(2)));
    let len = cached.statement_cache_len();
    let once = must(cached.query_once("SELECT ? AS extra", &[Value::string("z")]));
    assert_eq!(cached.statement_cache_len(), len);
    assert_eq!(once[0].columns[0].1, Value::string("z"));

    let mut boxed = must(DbDriver::connect(&driver));
    must(boxed.query_once("SELECT 1", &[]));
}

fn endpoint_at(port: u16) -> Endpoint {
    Endpoint {
        host: "127.0.0.1".to_string(),
        port,
        username: "moqui".to_string(),
        password: "secret".to_string(),
        database: "moqui".to_string(),
        tls: false,
        tls_verify: moqui_core::entity::datasource::TlsVerify::Full,
        tls_root_cert: None,
        read_timeout: Some(READ_TIMEOUT),
        isolation: None,
    }
}

/// A session connects, reads and writes within bounds and keeps TCP keepalive on (plans/archive/High-Level-Review.md HL-019).
#[test]
fn a_session_bounds_its_network_waits_and_keeps_alive() {
    let opts = mysql::Opts::from(endpoint_at(3306).opts());
    assert_eq!(opts.get_tcp_connect_timeout(), Some(CONNECT_TIMEOUT));
    assert_eq!(opts.get_read_timeout(), Some(&READ_TIMEOUT));
    assert_eq!(opts.get_write_timeout(), Some(&WRITE_TIMEOUT));
    assert_eq!(opts.get_tcp_keepalive_time_ms(), Some(KEEPALIVE_IDLE_MS));
    // the datasource's read-timeout, and 0 for none
    let driver = MysqlDriver::new("127.0.0.1", 3306, "u", "p", "moqui", false).read_timeout(Duration::from_secs(90));
    let opts = mysql::Opts::from(driver.endpoint.opts());
    assert_eq!(opts.get_read_timeout(), Some(&Duration::from_secs(90)));
    assert_eq!(opts.get_write_timeout(), Some(&WRITE_TIMEOUT));
    let unbounded = MysqlDriver::new("127.0.0.1", 3306, "u", "p", "moqui", false).read_timeout(Duration::ZERO);
    assert_eq!(mysql::Opts::from(unbounded.endpoint.opts()).get_read_timeout(), None);
}

/// A server that accepts TCP and then sends no greeting: a connection and a cancel (which signs in first) each end
/// within their time.
#[test]
fn a_server_that_stalls_after_accepting_bounds_connect_and_cancel() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let held = Arc::new(std::sync::Mutex::new(Vec::new()));
    let keep = Arc::clone(&held);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            keep.lock().unwrap().push(stream);
        }
    });
    let limit = Duration::from_millis(300);
    let started = std::time::Instant::now();
    assert!(mysql::Conn::new(endpoint_at(port).opts_within(limit, Some(limit), limit)).is_err());
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    let cancel = MysqlCancel {
        state: Arc::new(KillState {
            endpoint: endpoint_at(port),
            connection_id: AtomicU32::new(7),
            busy: AtomicBool::new(true),
        }),
    };
    let started = std::time::Instant::now();
    assert!(cancel.kill_within(limit).is_err());
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
}

/// A read past the read timeout, or a socket that failed, leaves the connection of no use: it reports itself closed,
/// so the pool drops it instead of sending a ROLLBACK that waits out the timeout again. A statement's own error does
/// not.
#[test]
fn a_lost_socket_marks_the_connection_lost_and_a_statement_error_does_not() {
    let timed_out = mysql_err(mysql::Error::IoError(std::io::Error::from(
        std::io::ErrorKind::WouldBlock,
    )));
    assert!(connection_lost(&timed_out));
    assert!(connection_lost(&mysql_err(mysql::Error::DriverError(
        mysql::DriverError::PacketOutOfSync
    ))));
    assert!(!connection_lost(&Error::new("mysql stream is open")));
    assert!(!connection_lost(&mysql_err(mysql::Error::DriverError(
        mysql::DriverError::MixedParams
    ))));
}

/// A column definition names the table column it comes from (`org_table`, `org_name`), not the alias; an expression
/// names none (plans/archive/Tools-Database.md 9.5).
#[test]
fn a_column_origin_is_its_org_table_and_name() {
    let column = mysql::Column::new(ColumnType::MYSQL_TYPE_LONG)
        .with_schema(b"app")
        .with_table(b"t")
        .with_org_table(b"widget")
        .with_name(b"id_alias")
        .with_org_name(b"widget_id");
    assert_eq!(
        column_origin(&column),
        Some(ColumnOrigin::Mysql {
            schema: "app".into(),
            table: "widget".into(),
            column: "widget_id".into(),
        })
    );
    assert_eq!(
        column_origin(&mysql::Column::new(ColumnType::MYSQL_TYPE_LONG).with_name(b"one")),
        None
    );
    let attrs = connect_attrs();
    assert_eq!(attrs.get("program_name").map(String::as_str), Some("moqui"));
}

/// On a server: the catalog queries of the schema comparison parse and run, a result's rows carry their columns'
/// origins, the backend id is `CONNECTION_ID()`, and a read-only transaction refuses a write.
#[test]
fn on_a_server_catalog_queries_run_origins_are_kept_and_read_only_refuses_writes() {
    let Some(driver) = test_driver() else {
        tracing::debug!("MySQL was not reachable");
        return;
    };
    let mut conn = must(driver.connect_mysql());
    for sql in [
        moqui_db::sql::catalog::MYSQL_COLUMNS,
        moqui_db::sql::catalog::MYSQL_INDEXES,
        moqui_db::sql::catalog::MYSQL_FOREIGN_KEYS,
    ] {
        must(conn.query_once(sql, &[]));
    }
    let id = must(conn.query_once("SELECT CONNECTION_ID() AS id", &[]));
    let id = id[0].get("id").map(moqui_lib::object::to_plain_string);
    assert_eq!(conn.backend_id().map(|id| id.to_string()), id);

    let table = format!("moqui_ro_probe_{}", std::process::id());
    must(conn.execute(
        &format!("CREATE TABLE {table} (id INT PRIMARY KEY, label VARCHAR(20))"),
        &[],
    ));
    let mut probe = || {
        must(conn.execute(&format!("INSERT INTO {table} VALUES (1, 'a')"), &[]));
        let rows = must(conn.query_once(&format!("SELECT id AS ident, label, 1 AS one FROM {table}"), &[]));
        let origin = rows[0].origin(0).cloned();
        assert!(
            matches!(&origin, Some(ColumnOrigin::Mysql { table: t, column, .. }) if **t == *table && &**column == "id"),
            "{origin:?}"
        );
        assert_eq!(rows[0].origin(2), None);
        must(conn.begin());
        must(conn.set_transaction_read_only());
        let refused = conn.execute(&format!("INSERT INTO {table} VALUES (2, 'b')"), &[]);
        let _ = conn.rollback();
        refused
    };
    let refused = probe();
    let _ = conn.execute(&format!("DROP TABLE {table}"), &[]);
    let err = refused.expect_err("a write in a read-only transaction");
    assert!(format!("{err:?}").contains("READ ONLY"), "{err:?}");
}

/// On a server: the tables the check makes compare clean, foreign keys found by their columns whatever the server
/// named them (plans/archive/Tools-Database.md 5.1).
#[test]
fn on_a_server_the_schema_comparison_reads_what_the_check_made() {
    let Some(driver) = test_driver() else {
        tracing::debug!("MySQL was not reachable");
        return;
    };
    let mariadb = must(driver.connect_mysql()).mariadb;
    let framework =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let facade = must(crate::entity_facade::open_entity_facade_dialect(
        &framework,
        Arc::new(driver),
        moqui_core::transaction::PoolConfig {
            min: 0,
            max: 4,
            reserve: 1,
            ..Default::default()
        },
        if mariadb { "mysql" } else { "mysql8" },
    ));
    let entities = [
        "moqui.basic.EnumerationType",
        "moqui.basic.StatusFlow",
        "moqui.basic.Enumeration",
        "moqui.test.TestEntity",
        "moqui.test.TestFts",
    ];
    must(facade.check_tables(&entities));
    let diff = must(facade.meta().compare(&entities));
    assert!(diff.errors.is_empty(), "{:?}", diff.errors);
    assert_eq!(diff.checked, entities.len());
    assert!(diff.tables.is_empty(), "{:#?}", diff.tables);
    // a unique index the model does not have is a unique constraint on InnoDB, never an extra index
    let _ = moqui_core::entity::info::run_sql(
        &facade,
        "transactional",
        "CREATE UNIQUE INDEX MOQUI_EXTRA_UNIQUE ON ENUMERATION (ENUM_ID, ENUM_CODE)",
        0,
    );
    let diff = must(facade.meta().compare(&["moqui.basic.Enumeration"]));
    let _ = moqui_core::entity::info::run_sql(
        &facade,
        "transactional",
        "DROP INDEX MOQUI_EXTRA_UNIQUE ON ENUMERATION",
        0,
    );
    assert!(diff.tables.is_empty(), "{:#?}", diff.tables);

    // Read only on MySQL runs only a query: DDL or a CALL would commit the read-only transaction first.
    let read_only = |sql: &str| {
        moqui_core::entity::info::run_sql_with(
            &facade,
            "transactional",
            sql,
            moqui_core::entity::info::SqlRunOptions {
                read_only: true,
                ..Default::default()
            },
        )
    };
    let rows = must(read_only("SELECT enum_id FROM ENUMERATION"));
    assert!(rows.records.is_empty() || !rows.column_origins.is_empty());
    for sql in [
        "CREATE TABLE moqui_ro_made (id INT)",
        "CALL nothing()",
        "SET autocommit = 0",
    ] {
        let err = read_only(sql).expect_err(sql);
        assert!(err.to_string().contains("only a query"), "{sql}: {err}");
    }
}

/// SEC-TLS-101: with a guard, a connection goes to each address the guard took, by its text, so the client looks no name
/// up again; under verify-full the name stays for the certificate check.
#[test]
fn a_guarded_connection_goes_to_an_address_that_was_checked() {
    use moqui_core::driver::AddressGuard;
    use moqui_core::entity::datasource::TlsVerify;
    let hosts = |driver: &MysqlDriver| {
        driver
            .endpoints()
            .unwrap()
            .into_iter()
            .map(|endpoint| endpoint.host)
            .collect::<Vec<_>>()
    };
    let plain = MysqlDriver::new("localhost", 3306, "u", "p", "db", false).address_guard(AddressGuard::LinkLocal);
    let pinned = hosts(&plain);
    assert!(!pinned.is_empty());
    assert!(
        pinned
            .iter()
            .all(|host| host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())),
        "{pinned:?}"
    );
    let ca = MysqlDriver::new("localhost", 3306, "u", "p", "db", true)
        .tls_options(TlsVerify::Ca, "")
        .address_guard(AddressGuard::LinkLocal);
    assert!(hosts(&ca).iter().all(|host| host.parse::<std::net::IpAddr>().is_ok()));
    let full = MysqlDriver::new("localhost", 3306, "u", "p", "db", true).address_guard(AddressGuard::LinkLocal);
    assert_eq!(hosts(&full), ["localhost"]);
    let refused = MysqlDriver::new("localhost", 3306, "u", "p", "db", false).address_guard(AddressGuard::Internal);
    assert!(refused.endpoints().is_err());
    let off = MysqlDriver::new("localhost", 3306, "u", "p", "db", false);
    assert_eq!(hosts(&off), ["localhost"]);
}

/// Under verify-full the client connects by the name and looks it up again, as the mysql crate takes no TLS server
/// name apart from the address it connects to: so a name with an address the guard does not take (a link-local one
/// beside the others), in its one lookup, is refused, and one whose every address it takes connects by the name.
#[test]
fn under_verify_full_a_name_the_guard_narrowed_is_refused() {
    use moqui_core::driver::AddressGuard;
    use moqui_core::entity::datasource::TlsVerify;
    let at = |text: &str| text.parse::<std::net::SocketAddr>().unwrap();
    let public = [at("192.0.2.10:3306"), at("[2001:db8::10]:3306")];
    let with_link_local = [public[0], at("[fe80::1]:3306"), public[1]];
    let full = Endpoint {
        host: "db.example".to_string(),
        tls: true,
        ..endpoint_at(3306)
    };
    assert!(full.names_host());
    let err = full
        .by_name(AddressGuard::LinkLocal, &with_link_local)
        .err()
        .expect("refused");
    assert!(err.to_string().contains("fe80::1"), "{err}");
    assert_eq!(
        full.by_name(AddressGuard::LinkLocal, &public).unwrap().host,
        "db.example"
    );
    // a metadata address is link-local too; a private one passes the link-local guard and not the internal one
    let metadata = [public[0], at("169.254.169.254:3306")];
    assert!(full.by_name(AddressGuard::LinkLocal, &metadata).is_err());
    let private = [at("10.0.0.5:3306")];
    assert!(full.by_name(AddressGuard::LinkLocal, &private).is_ok());
    assert!(full.by_name(AddressGuard::Internal, &private).is_err());
    // under verify-ca the client goes to each address the guard kept, by its text
    let ca = Endpoint {
        tls_verify: TlsVerify::Ca,
        ..full.clone()
    };
    assert!(!ca.names_host());
    let hosts: Vec<String> = ca.pinned(&public).into_iter().map(|endpoint| endpoint.host).collect();
    assert_eq!(hosts, ["192.0.2.10", "2001:db8::10"]);
}
