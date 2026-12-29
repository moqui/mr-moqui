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

//! `ec.resource.readSqlite`: read an uploaded SQLite file with SQL, in native code, so a script does not parse the file
//! format itself (docs/dev/Fast-Bulk-Import.md). Hidden functions of the tools shim, which puts them on `ec.resource`:
//!
//! ```text
//! ec.resource.readSqlite(source, options) -> {tables: [{name, type, sql}], userVersion, results: {key: [row]}}
//!     source: a location, a Uint8Array, an uploaded file or a stream; options: {wal, queries: {key: sql or
//!     {sql, params}}, maxRows (1000000), maxBytes (1 GiB), maxResultBytes (256 MiB), timeoutSeconds (60)}
//! ```
//!
//! The file (and its write-ahead log, `wal`, when given) is copied into a new private directory under
//! `runtime/tmp/private`, opened there, and removed when the call ends, so the source is never changed and two calls
//! never share a file. Each query runs on the copy with `PRAGMA query_only`, the defensive and untrusted-schema
//! settings, and a deadline; a statement that writes is refused before it runs. A row is an object by column name: an
//! INTEGER is a number (one past 2^53 is its digits as a string), a REAL a number, TEXT a string, a BLOB a Uint8Array and NULL null.

use moqui_lib::object::Value;

use super::{method, Call, HostError, Method, Ret};

/// The SQLite functions of the tools shim.
pub(super) static METHODS: &[Method] = &[method!(
    "tools",
    "sqliteRead",
    [Value, Value, Value, Value],
    sqlite_read
)];

/// `(function (ec, host) { ... })`: `ec.resource.readSqlite` over the hidden function.
macro_rules! sqlite_js {
    () => {
        r#"(function (ec, host) {
    // a location as it is; the bytes of a Uint8Array, an uploaded file or a stream
    const part = (value) => {
        if (value == null) return null;
        if (typeof value === "string") return value;
        if (typeof value.readAllBytes === "function") return value.readAllBytes();
        return value;
    };
    ec.resource.readSqlite = function (source, options) {
        const opts = options || {};
        const queries = {};
        for (const [key, query] of Object.entries(opts.queries || {})) {
            queries[key] = typeof query === "string" ? { sql: query, params: [] }
                : { sql: String(query.sql), params: Array.from(query.params || []) };
        }
        const limits = {
            maxRows: opts.maxRows == null ? 1000000 : Number(opts.maxRows),
            maxBytes: opts.maxBytes == null ? 1024 * 1024 * 1024 : Number(opts.maxBytes),
            maxResultBytes: opts.maxResultBytes == null ? 256 * 1024 * 1024 : Number(opts.maxResultBytes),
            timeoutSeconds: opts.timeoutSeconds == null ? 60 : Number(opts.timeoutSeconds)
        };
        return host.sqliteRead(part(source), part(opts.wal), queries, limits);
    };
})"#
    };
}
pub(super) use sqlite_js;

fn sqlite_read(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let source = call.value(0).cloned().unwrap_or(Value::Null);
    let wal = call.value(1).cloned().unwrap_or(Value::Null);
    let queries = call.value(2).cloned().unwrap_or(Value::Null);
    let limits = call.value(3).cloned().unwrap_or(Value::Null);
    read(&source, &wal, &queries, &limits)
}

#[cfg(not(feature = "sqlite"))]
fn read(_source: &Value, _wal: &Value, _queries: &Value, _limits: &Value) -> Result<Ret, HostError> {
    Err(HostError::message(
        "readSqlite is not in this build (moqui-core's sqlite feature)",
    ))
}

#[cfg(feature = "sqlite")]
fn read(source: &Value, wal: &Value, queries: &Value, limits: &Value) -> Result<Ret, HostError> {
    native::read(source, wal, queries, limits)
}

#[cfg(feature = "sqlite")]
pub(crate) use native::{document, scratch_for_document};
#[cfg(not(feature = "sqlite"))]
pub(crate) fn document(_: &[u8], _: &mut crate::document::Document) -> Result<(), &'static str> {
    Err("featureOff")
}

/// No directory: a build that reads no SQLite file gives its reader none.
#[cfg(not(feature = "sqlite"))]
pub(crate) struct Scratch;

#[cfg(not(feature = "sqlite"))]
impl Scratch {
    pub(crate) fn path(&self) -> &std::path::Path {
        std::path::Path::new("")
    }
}

#[cfg(not(feature = "sqlite"))]
pub(crate) fn scratch_for_document() -> Result<Scratch, &'static str> {
    Err("featureOff")
}

#[cfg(feature = "sqlite")]
mod native {
    /// Enumerate ordinary tables, and read only a selected table by its verified name.
    /// Never run a caller's SQL or return blobs, virtual tables, views or schema definitions.
    /// A value longer than [`LONGEST_SHOWN`] is left out as a blob is.
    pub(crate) fn document(bytes: &[u8], doc: &mut crate::document::Document) -> Result<(), &'static str> {
        use serde_json::json;
        // a process of its own was given one, which the server removes
        let own = match &doc.scratch {
            Some(_) => None,
            None => Some(scratch().map_err(|_| "unavailable")?),
        };
        let given = doc.scratch.clone();
        let dir = own.as_ref().map(|own| own.0.clone()).or(given).ok_or("unavailable")?;
        let path = dir.join("data.db");
        copy_to(&path, &Value::Bytes(bytes.to_vec()), bytes.len() as u64, "file").map_err(|_| "unavailable")?;
        let conn = open(&path, Instant::now() + Duration::from_secs(5), LONGEST_SHOWN).map_err(|_| "malformed")?;
        // Use the pragma directly. A file can contain a view named pragma_table_list.
        let mut names = conn.prepare("PRAGMA main.table_list").map_err(|_| "malformed")?;
        let mut entries = names.query([]).map_err(|_| "malformed")?;
        let mut tables = Vec::new();
        while let Some(row) = entries.next().map_err(|_| "malformed")? {
            let name: String = row.get(1).map_err(|_| "malformed")?;
            let kind: String = row.get(2).map_err(|_| "malformed")?;
            if kind == "table" && !name.to_ascii_lowercase().starts_with("sqlite_") {
                tables.push(name);
                if tables.len() > 1000 {
                    return Err("limit");
                }
            }
        }
        tables.sort_unstable();
        doc.views.push("rows");
        for name in &tables {
            doc.outline.push(json!({"table":name}));
        }
        let name = doc.range["table"].as_str().filter(|s| tables.iter().any(|t| t == s));
        let first = tables.first().filter(|_| doc.first_rows.is_some());
        let Some(name) = name.or(first.map(String::as_str)).map(str::to_owned) else {
            // the list of tables is all there is to say
            let is_list = doc.info || (doc.first_rows.is_some() && tables.is_empty());
            return if is_list { Ok(()) } else { Err("invalidRange") };
        };
        if doc.first_rows.is_some() {
            doc.range = json!({"table": name});
        }
        let quoted = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));
        // the columns the rows hold: one that is worked out as it is read runs the file's own expression
        let (mut fields, mut worked_out) = (Vec::new(), Vec::new());
        let mut columns = conn
            .prepare(&format!("PRAGMA main.table_xinfo({})", quoted(&name)))
            .map_err(|_| "malformed")?;
        let mut found = columns.query([]).map_err(|_| "malformed")?;
        while let Some(row) = found.next().map_err(|_| "malformed")? {
            let column: String = row.get(1).map_err(|_| "malformed")?;
            // 2 is a VIRTUAL generated column; a STORED one (3) is in the row
            match row.get::<_, i64>(6).map_err(|_| "malformed")? {
                2 => worked_out.push(column),
                _ => fields.push(column),
            }
        }
        if !worked_out.is_empty() {
            doc.warn(&format!(
                "Columns that are worked out when read are left out: {}",
                worked_out.join(", ")
            ));
        }
        if fields.len() > 26 {
            fields.truncate(26);
            doc.warn("Only the first 26 columns are shown.")
        }
        // a row's values are in the order of their names
        if let Some(table) = doc.outline.iter_mut().find(|table| table["table"] == name.as_str()) {
            table["columns"] = json!(fields);
        }
        if fields.is_empty() || doc.info {
            return Ok(());
        }
        // told by its type and length alone, so a row with a long one is read and not refused
        let shown = |field: &String| {
            let field = quoted(field);
            format!(
                "CASE WHEN typeof({field}) = 'blob' OR octet_length({field}) > {LONGEST_SHOWN} THEN '[blob omitted]' \
                 ELSE {field} END"
            )
        };
        let list: Vec<_> = fields.iter().map(shown).collect();
        let most = doc.first_rows.map_or(10_000, |rows| rows.min(10_000));
        let sql = format!(
            "SELECT {} FROM main.{} LIMIT {}",
            list.join(", "),
            quoted(&name),
            most + 1
        );
        let mut stmt = conn.prepare(&sql).map_err(|_| "malformed")?;
        let mut rows = stmt.query([]).map_err(|_| "malformed")?;
        let mut i = 0;
        while let Some(row) = rows.next().map_err(|_| "malformed")? {
            i += 1;
            if i > most {
                if doc.first_rows.is_some() {
                    doc.cut = true;
                } else {
                    doc.warn("Only the first 10000 rows were inspected.");
                }
                break;
            }
            let mut values = serde_json::Map::new();
            for (n, k) in fields.iter().enumerate() {
                let value = cell(row.get_ref(n).map_err(|_| "malformed")?);
                values.insert(k.clone(), moqui_lib::json::to_json(&value));
            }
            if !doc.push(json!({"table":name,"rows":[i,i]}), "rows", json!([values])) {
                break;
            }
        }
        Ok(())
    }

    use std::io::{Read, Write};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use moqui_lib::object::{to_plain_string, Value, ValueMap};
    use rusqlite::config::DbConfig;
    use rusqlite::limits::Limit;
    use rusqlite::types::ValueRef;
    use rusqlite::{Connection, OpenFlags};

    use super::super::{with_ec, HostError, Ret};

    /// The longest text or blob a row may hold, and so the longest statement.
    const MAX_VALUE_BYTES: i32 = 64 * 1024 * 1024;
    /// The longest value of a table that a document shows.
    const LONGEST_SHOWN: i32 = 1_000_000;
    /// The largest integer a script number holds exactly (`Number.MAX_SAFE_INTEGER`).
    const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;
    /// How many virtual machine steps run between two looks at the deadline.
    const STEPS_PER_CHECK: std::ffi::c_int = 500;
    /// The longest pattern of a LIKE or GLOB, whose cost is its length times the text's.
    const MAX_PATTERN_BYTES: i32 = 1_000;

    /// A new private directory, removed with what is in it when the call ends.
    pub(crate) struct Scratch(PathBuf);

    impl Scratch {
        pub(crate) fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            if let Err(err) = std::fs::remove_dir_all(&self.0) {
                tracing::warn!(dir = %self.0.display(), "readSqlite: the copy was not removed: {err}");
            }
        }
    }

    fn scratch() -> Result<Scratch, HostError> {
        let base = with_ec(|ec| ec.factory().runtime_dir().join("tmp").join("private"))?;
        moqui_lib::private_fs::create_dir_all(&base)
            .map_err(|err| HostError::message(format!("readSqlite: the private directory could not be made: {err}")))?;
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|err| HostError::message(err.to_string()))?;
        let name: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let dir = base.join(format!("sqlite-{name}"));
        // a new name: a directory planted there is never taken
        std::fs::create_dir(&dir)
            .map_err(|err| HostError::message(format!("readSqlite: the copy directory could not be made: {err}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|err| {
                HostError::message(format!("readSqlite: the copy directory could not be made: {err}"))
            })?;
        }
        Ok(Scratch(dir))
    }

    /// The directory a document's process may write in, removed when this drops.
    pub(crate) fn scratch_for_document() -> Result<Scratch, HostError> {
        scratch()
    }

    /// A reader that fails once more than `left` bytes pass through it.
    struct Limited<R> {
        inner: R,
        left: u64,
    }

    impl<R: Read> Read for Limited<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let count = self.inner.read(buf)?;
            if count as u64 > self.left {
                return Err(std::io::Error::other("the file passes maxBytes"));
            }
            self.left -= count as u64;
            Ok(count)
        }
    }

    /// Copy `source` (a location or bytes) to `path`. `what` names it in an error.
    fn copy_to(path: &Path, source: &Value, max_bytes: u64, what: &str) -> Result<(), HostError> {
        let mut file = moqui_lib::private_fs::file_options()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|err| {
                HostError::message(format!("readSqlite: the copy of the {what} could not be made: {err}"))
            })?;
        match source {
            Value::Bytes(bytes) => {
                if bytes.len() as u64 > max_bytes {
                    return Err(HostError::message(format!(
                        "readSqlite: the {what} passes maxBytes ({max_bytes})"
                    )));
                }
                file.write_all(bytes)
                    .map_err(|err| HostError::message(format!("readSqlite: the {what} could not be copied: {err}")))?;
            }
            Value::String(location) => {
                let opened = with_ec(|ec| ec.factory().resource().open(location))?
                    .map_err(HostError::Context)?
                    .ok_or_else(|| HostError::message(format!("readSqlite: no file at {location}")))?;
                let mut reader = Limited {
                    inner: crate::resource::source::SourceReader::from(opened.source, 0),
                    left: max_bytes,
                };
                std::io::copy(&mut reader, &mut file)
                    .map_err(|err| HostError::message(format!("readSqlite: {location} could not be copied: {err}")))?;
            }
            _ => {
                return Err(HostError::message(format!(
                    "readSqlite: the {what} is a location, a Uint8Array, an uploaded file or a stream"
                )))
            }
        }
        Ok(())
    }

    fn number(limits: &Value, name: &str, default: f64) -> f64 {
        match limits {
            Value::Map(map) => match map.get(name) {
                Some(Value::I32(n)) => f64::from(*n),
                #[allow(clippy::cast_precision_loss)]
                Some(Value::I64(n)) => *n as f64,
                Some(Value::F64(n)) if n.is_finite() => *n,
                _ => default,
            },
            _ => default,
        }
    }

    fn sql_text(err: &rusqlite::Error) -> String {
        match err {
            rusqlite::Error::SqliteFailure(code, _) if code.code == rusqlite::ErrorCode::NotADatabase => {
                "the file is not a SQLite database".to_string()
            }
            rusqlite::Error::SqliteFailure(code, _) if code.code == rusqlite::ErrorCode::OperationInterrupted => {
                "the query passed timeoutSeconds".to_string()
            }
            other => other.to_string(),
        }
    }

    fn sql_error(err: &rusqlite::Error) -> HostError {
        HostError::message(format!("readSqlite: {}", sql_text(err)))
    }

    /// Open the copy with the settings for a file from someone else: no write, no trust in its schema's functions, a
    /// check of each cell, no memory map, limits on the size of a value and of a pattern, and the deadline: all before the
    /// first statement.
    fn open(path: &Path, deadline: Instant, max_value: i32) -> Result<Connection, HostError> {
        // read-write on the private copy: a write-ahead log is read through its index file, which SQLite makes beside
        // the copy; query_only refuses every write after that
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|err| sql_error(&err))?;
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
            .and_then(|_| conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false))
            .and_then(|_| conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false))
            .map_err(|err| sql_error(&err))?;
        conn.set_limit(Limit::SQLITE_LIMIT_LENGTH, max_value)
            .map_err(|err| sql_error(&err))?;
        conn.set_limit(Limit::SQLITE_LIMIT_LIKE_PATTERN_LENGTH, MAX_PATTERN_BYTES)
            .map_err(|err| sql_error(&err))?;
        conn.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)
            .map_err(|err| sql_error(&err))?;
        conn.progress_handler(STEPS_PER_CHECK, Some(move || Instant::now() > deadline))
            .map_err(|err| sql_error(&err))?;
        conn.execute_batch("PRAGMA mmap_size = 0; PRAGMA cell_size_check = ON; PRAGMA query_only = ON;")
            .map_err(|err| sql_error(&err))?;
        Ok(conn)
    }

    fn param(value: &Value) -> rusqlite::types::Value {
        use rusqlite::types::Value as Sql;
        match value {
            Value::Null => Sql::Null,
            Value::Bool(flag) => Sql::Integer(i64::from(*flag)),
            Value::I32(n) => Sql::Integer(i64::from(*n)),
            Value::I64(n) => Sql::Integer(*n),
            Value::F64(n) => Sql::Real(*n),
            Value::String(text) => Sql::Text(text.clone()),
            Value::Bytes(bytes) => Sql::Blob(bytes.clone()),
            other => Sql::Text(to_plain_string(other)),
        }
    }

    fn cell(value: ValueRef<'_>) -> Value {
        match value {
            ValueRef::Null => Value::Null,
            // past 2^53 a script number would lose digits: the exact digits as text
            ValueRef::Integer(n) if n.unsigned_abs() > MAX_SAFE_INTEGER => Value::String(n.to_string()),
            ValueRef::Integer(n) => Value::I64(n),
            ValueRef::Real(n) => Value::F64(n),
            ValueRef::Text(text) => Value::String(String::from_utf8_lossy(text).into_owned()),
            ValueRef::Blob(bytes) => Value::Bytes(bytes.to_vec()),
        }
    }

    /// What a call may still answer: rows, and bytes of the rows and the table list together.
    struct Left {
        rows: u64,
        bytes: u64,
    }

    impl Left {
        /// A value of a row, once its bytes and what holding it takes are taken from what is left; none when they pass
        /// it, and then nothing of it is copied.
        fn take(&mut self, name: &str, value: ValueRef<'_>) -> Option<Value> {
            let own = match value {
                ValueRef::Text(bytes) | ValueRef::Blob(bytes) => bytes.len(),
                _ => 0,
            };
            self.bytes = self.bytes.checked_sub((name.len() + own + 32) as u64)?;
            Some(cell(value))
        }
    }

    /// The rows of one query, within what is `left` for all the queries of the call.
    fn query(conn: &Connection, key: &str, sql: &str, params: &[Value], left: &mut Left) -> Result<Value, HostError> {
        let mut statement = conn
            .prepare(sql)
            .map_err(|err| HostError::message(format!("readSqlite: query {key}: {}", sql_text(&err))))?;
        if !statement.readonly() {
            return Err(HostError::message(format!(
                "readSqlite: query {key} writes; only queries that read run"
            )));
        }
        let names: Vec<String> = statement.column_names().map(str::to_string).collect();
        let values: Vec<rusqlite::types::Value> = params.iter().map(param).collect();
        let mut rows = statement
            .query(rusqlite::params_from_iter(values))
            .map_err(|err| HostError::message(format!("readSqlite: query {key}: {}", sql_text(&err))))?;
        let mut out = Vec::new();
        loop {
            let row = match rows.next() {
                Ok(Some(row)) => row,
                Ok(None) => break,
                Err(err) => {
                    return Err(HostError::message(format!(
                        "readSqlite: query {key}: {}",
                        sql_text(&err)
                    )))
                }
            };
            if left.rows == 0 {
                return Err(HostError::message(format!(
                    "readSqlite: query {key} passes maxRows; select fewer rows"
                )));
            }
            left.rows -= 1;
            let mut map = ValueMap::default();
            for (index, name) in names.iter().enumerate() {
                let value = left.take(name, row.get_ref(index).unwrap_or(ValueRef::Null)).ok_or_else(|| {
                    HostError::message(format!(
                        "readSqlite: query {key} passes maxResultBytes; select fewer rows or columns, or read them in parts"
                    ))
                })?;
                map.insert(name.clone(), value);
            }
            out.push(Value::Map(map));
        }
        Ok(Value::List(out))
    }

    fn tables(conn: &Connection, left: &mut Left) -> Result<Value, HostError> {
        let mut statement = conn
            .prepare("SELECT name, type, sql FROM sqlite_schema WHERE type IN ('table', 'view') ORDER BY name")
            .map_err(|err| sql_error(&err))?;
        let mut rows = statement.query([]).map_err(|err| sql_error(&err))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(|err| sql_error(&err))? {
            let mut map = ValueMap::default();
            for (index, name) in ["name", "type", "sql"].into_iter().enumerate() {
                let value = row.get_ref(index).map_err(|err| sql_error(&err))?;
                let value = left
                    .take(name, value)
                    .ok_or_else(|| HostError::message("readSqlite: the file's list of tables passes maxResultBytes"))?;
                map.insert(name.to_string(), value);
            }
            out.push(Value::Map(map));
        }
        Ok(Value::List(out))
    }

    pub(super) fn read(source: &Value, wal: &Value, queries: &Value, limits: &Value) -> Result<Ret, HostError> {
        if matches!(source, Value::Null) {
            return Err(HostError::message("readSqlite needs a file: a location or its bytes"));
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let max_rows = number(limits, "maxRows", 1_000_000.0).max(0.0) as u64;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let max_bytes = number(limits, "maxBytes", 1024.0 * 1024.0 * 1024.0).max(0.0) as u64;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let max_result = number(limits, "maxResultBytes", 256.0 * 1024.0 * 1024.0).max(0.0) as u64;
        let timeout = number(limits, "timeoutSeconds", 60.0).clamp(0.001, 3600.0);
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        let dir = scratch()?;
        let path = dir.0.join("data.db");
        copy_to(&path, source, max_bytes, "file")?;
        if !matches!(wal, Value::Null) {
            copy_to(&dir.0.join("data.db-wal"), wal, max_bytes, "write-ahead log")?;
        }
        let conn = open(&path, deadline, MAX_VALUE_BYTES)?;
        let mut left = Left {
            rows: max_rows,
            bytes: max_result,
        };
        let tables = tables(&conn, &mut left)?;
        let user_version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|err| sql_error(&err))?;
        let mut results = ValueMap::default();
        if let Value::Map(map) = queries {
            for (key, query_value) in map {
                let (sql, params) = match query_value {
                    Value::String(sql) => (sql.clone(), Vec::new()),
                    Value::Map(parts) => (
                        parts.get("sql").map(to_plain_string).unwrap_or_default(),
                        match parts.get("params") {
                            Some(Value::List(list)) => list.clone(),
                            _ => Vec::new(),
                        },
                    ),
                    _ => return Err(HostError::message(format!("readSqlite: query {key} has no SQL"))),
                };
                results.insert(key.clone(), query(&conn, key, &sql, &params, &mut left)?);
            }
        }
        drop(conn);
        let mut out = ValueMap::default();
        out.insert("tables".to_string(), tables);
        out.insert("userVersion".to_string(), Value::I64(user_version));
        out.insert("results".to_string(), Value::Map(results));
        Ok(Ret::Value(Value::Map(out)))
    }
}
