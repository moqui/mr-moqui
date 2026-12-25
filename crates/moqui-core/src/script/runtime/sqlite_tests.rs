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

//! `ec.resource.readSqlite` (script/host/sqlite.rs) and the http reference that sends no GET until it is read.

use crate::context::ExecutionContextFactory;
use crate::script::{clear_context_stack, eval_condition, run_script, set_context_name};

fn holds(expression: &str) {
    assert!(eval_condition(expression).unwrap(), "{expression}");
}

/// The error text of a script that throws.
fn fails(script: &str) -> String {
    run_script(script).expect_err(script).to_string()
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-sqlite-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A database in write-ahead-log mode with rows in the main file and more rows only in the log: its bytes, and the
/// log's bytes, read while the writer is still open so nothing is checkpointed.
fn database_with_wal(dir: &std::path::Path) -> (Vec<u8>, Vec<u8>) {
    let path = dir.join("source.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA user_version = 7;
         CREATE TABLE item (id INTEGER PRIMARY KEY, name TEXT, price REAL, data BLOB, note TEXT);
         CREATE VIEW cheap AS SELECT id, name FROM item WHERE price < 2;
         INSERT INTO item VALUES (1, 'first', 1.5, x'0102', NULL);
         PRAGMA wal_checkpoint(TRUNCATE);
         PRAGMA wal_autocheckpoint = 0;
         INSERT INTO item VALUES (2, 'second', 2.25, x'ff', 'only in the log');
         INSERT INTO item VALUES (9007199254740993, 'big', 0.5, NULL, NULL);",
    )
    .unwrap();
    let main = std::fs::read(&path).unwrap();
    let wal = std::fs::read(dir.join("source.db-wal")).unwrap();
    assert!(!wal.is_empty(), "the rows after the checkpoint are in the log");
    drop(conn);
    (main, wal)
}

#[test]
fn read_sqlite_reads_a_file_with_its_log_and_refuses_writes() {
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    clear_context_stack();
    let dir = scratch("read");
    let (main, wal) = database_with_wal(&dir);
    std::fs::write(dir.join("upload.db"), &main).unwrap();
    std::fs::write(dir.join("upload.db-wal"), &wal).unwrap();
    set_context_name(
        "dir",
        moqui_lib::object::Value::string(format!("file://{}", dir.display())),
    )
    .unwrap();
    set_context_name("mainBytes", moqui_lib::object::Value::Bytes(main.clone())).unwrap();
    set_context_name("walBytes", moqui_lib::object::Value::Bytes(wal)).unwrap();
    run_script(
        r#"const queries = { items: "SELECT id, name, price, data, note FROM item ORDER BY id",
            named: { sql: "SELECT name FROM item WHERE price > ?", params: [2] } };
        byLocation = ec.resource.readSqlite(dir + "/upload.db", { wal: dir + "/upload.db-wal", queries });
        byBytes = ec.resource.readSqlite(mainBytes, { wal: walBytes, queries });
        withoutLog = ec.resource.readSqlite(mainBytes, { queries: { n: "SELECT count(*) AS n FROM item" } });"#,
    )
    .unwrap();
    for name in ["byLocation", "byBytes"] {
        holds(&format!(
            r#"{name}.userVersion === 7
            && {name}.tables.map((t) => t.name + ":" + t.type).join() === "cheap:view,item:table"
            && {name}.results.items.length === 3
            && {name}.results.items[0].name === "first" && {name}.results.items[0].price === 1.5
            && {name}.results.items[0].data instanceof Uint8Array && {name}.results.items[0].data[1] === 2
            && {name}.results.items[0].note === null
            && {name}.results.items[1].note === "only in the log"
            && {name}.results.items[2].name === "big" && {name}.results.items[2].id === "9007199254740993"
            && {name}.results.items[1].id === 2
            && {name}.results.named.map((r) => r.name).join() === "second""#
        ));
    }
    // without the log, only the checkpointed row
    holds("withoutLog.results.n[0].n === 1");
    refuses_writes_and_bad_input();
    // the source files are unchanged and no copy is left behind, also by a call that failed
    assert_eq!(std::fs::read(dir.join("upload.db")).unwrap(), main);
    let private = context.factory().runtime_dir().join("tmp").join("private");
    let left: Vec<_> = std::fs::read_dir(&private)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("sqlite-"))
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "the copies are removed: {left:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each call refused, run in the test above: the two share the private directory, which that test sees empty after.
fn refuses_writes_and_bad_input() {
    let dir = scratch("refuse");
    let (main, _) = database_with_wal(&dir);
    set_context_name("mainBytes", moqui_lib::object::Value::Bytes(main)).unwrap();
    for sql in [
        "DELETE FROM item",
        "INSERT INTO item (id) VALUES (5)",
        "CREATE TABLE other (x)",
        "ATTACH DATABASE '/tmp/x.db' AS other",
        "PRAGMA user_version = 3",
    ] {
        let error = fails(&format!(
            r#"ec.resource.readSqlite(mainBytes, {{ queries: {{ q: {sql:?} }} }})"#
        ));
        assert!(error.contains("readSqlite"), "{sql}: {error}");
    }
    let error = fails(r#"ec.resource.readSqlite(mainBytes, { queries: { q: "SELECT * FROM item" }, maxRows: 0 })"#);
    assert!(error.contains("maxRows"), "{error}");
    let error = fails(
        r#"ec.resource.readSqlite(mainBytes, { maxResultBytes: 5000, queries: { q:
            "SELECT zeroblob(4000) AS part FROM item UNION ALL SELECT zeroblob(4000) FROM item" } })"#,
    );
    assert!(error.contains("query q passes maxResultBytes"), "{error}");
    // the columns of one row count as they come
    let error = fails(
        r#"ec.resource.readSqlite(mainBytes, { maxResultBytes: 9000, queries: { q:
            "SELECT zeroblob(4000) AS a, zeroblob(4000) AS b, zeroblob(4000) AS c, zeroblob(4000) AS d" } })"#,
    );
    assert!(error.contains("query q passes maxResultBytes"), "{error}");
    let error = fails(r#"ec.resource.readSqlite(mainBytes, { maxResultBytes: 10 })"#);
    assert!(error.contains("list of tables"), "{error}");
    let error = fails(r#"ec.resource.readSqlite(new Uint8Array(8192).fill(65))"#);
    assert!(error.contains("not a SQLite database"), "{error}");
    let error = fails(r#"ec.resource.readSqlite(mainBytes, { maxBytes: 10 })"#);
    assert!(error.contains("maxBytes"), "{error}");
    let error = fails(r#"ec.resource.readSqlite(mainBytes, { queries: { q: "SELECT nothing FROM nowhere" } })"#);
    assert!(error.contains("query q"), "{error}");
    let error = fails(
        r#"ec.resource.readSqlite(mainBytes, { timeoutSeconds: 0.05, queries: { q:
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n) SELECT count(*) FROM n" } })"#,
    );
    assert!(error.contains("timeoutSeconds"), "{error}");
    let error = fails(r#"ec.resource.readSqlite(null)"#);
    assert!(error.contains("needs a file"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server on a loopback port that answers `200 text` and counts the requests it gets.
#[cfg(feature = "http")]
fn counting_server() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = count.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut read = Vec::new();
            let mut buffer = [0_u8; 4096];
            while !read.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => read.extend_from_slice(&buffer[..n]),
                }
            }
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
            );
        }
    });
    (address, count)
}

#[cfg(feature = "http")]
#[test]
fn an_http_reference_sends_no_request_until_it_is_read() {
    use std::sync::atomic::Ordering;
    let context = ExecutionContextFactory::test_context();
    let _entered = context.enter();
    clear_context_stack();
    let (address, count) = counting_server();
    set_context_name("base", moqui_lib::object::Value::string(&address)).unwrap();
    // the name's content type needs no request
    holds(
        r#"(() => { const ref = ec.resource.getLocationReference(base + "/notes.txt");
            return ref.isText() && !ref.isBinary() && ref.getFileName() === "notes.txt" && !ref.isDirectory()
                && ref.getContentType() === "text/plain"; })()"#,
    );
    assert_eq!(count.load(Ordering::SeqCst), 0, "no request for the file name");
    // nor when the reference is kept in the context, as an XML action's set does
    run_script(
        r#"contentRef = ec.resource.getLocationReference(base + "/cover.jpg"); ec.context.put("kept", contentRef)"#,
    )
    .unwrap();
    holds(r#"contentRef != null && !contentRef.isText() && kept != null"#);
    assert_eq!(count.load(Ordering::SeqCst), 0, "no request for a kept reference");
    // exists and the text do the GET
    holds(
        r#"(() => { const ref = ec.resource.getLocationReference(base + "/notes.txt");
            return ref.getExists() && ref.isFile() && ref.getText() === "hello" && kept.getExists() && kept.isFile(); })()"#,
    );
    assert!(count.load(Ordering::SeqCst) >= 1, "a request once it is read");
}
