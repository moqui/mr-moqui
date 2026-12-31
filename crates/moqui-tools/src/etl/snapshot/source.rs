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

//! The offline import reads one frozen source on its own read-only connection. Never expose the
//! connection or accept a SQL fragment from a mapping. Each page starts after a full physical key.

use std::collections::{BTreeMap, BTreeSet};

use jiff::tz::TimeZone;
use moqui_core::driver::{conf_driver, ConfDb, DbConnection, DbDriver, DbRow};
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value, ValueMap};

pub const MAX_PAGE_SIZE: usize = 4096;

/// The password hash type of Moqui Java's default conf (`MoquiDefaultConf.xml`, `password/@encrypt-hash-type`).
pub const JAVA_PASSWORD_HASH: &str = "SHA-256";

/// Names are the snapshot database's actual identifiers, including their case.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Table {
    pub schema: String,
    pub name: String,
    pub columns: Vec<String>,
    pub key: Vec<String>,
}

impl Table {
    fn check_key(&self, values: &[Value]) -> Result<(), Error> {
        if self.key.is_empty()
            || values.len() != self.key.len()
            || values.iter().any(|value| {
                matches!(
                    value,
                    Value::Null | Value::List(_) | Value::Map(_) | Value::Object(_) | Value::F64(_)
                )
            })
        {
            return Err(Error::new(format!(
                "{}.{} needs a complete non-null source key",
                self.schema, self.name
            )));
        }
        Ok(())
    }

    /// Native values in index order. Converting a timestamp to a display string can lose precision.
    pub fn key(&self, row: &ValueMap) -> Result<Vec<Value>, Error> {
        let key: Vec<_> = self
            .key
            .iter()
            .map(|name| row.get(name).cloned().unwrap_or(Value::Null))
            .collect();
        self.check_key(&key)?;
        Ok(key)
    }

    fn page_bounds(&self, after: Option<&[Value]>, limit: usize) -> Result<(), Error> {
        if !(1..=MAX_PAGE_SIZE).contains(&limit) {
            return Err(Error::new(format!(
                "snapshot page size must be 1 through {MAX_PAGE_SIZE}"
            )));
        }
        if let Some(key) = after {
            self.check_key(key)?;
        }
        Ok(())
    }
}

/// The zones of a frozen source: its database's, in which Java wrote the columns that keep no zone, and its server's, in
/// which it printed the instants of the audit log's keys. Both are UTC unless a [`super::Converting`] reader says
/// otherwise.
#[derive(Clone, Debug)]
pub struct Zones {
    pub database: TimeZone,
    pub server: TimeZone,
}

impl Default for Zones {
    fn default() -> Self {
        Self {
            database: TimeZone::UTC,
            server: TimeZone::UTC,
        }
    }
}

pub trait SnapshotSource {
    /// Whether the source has this table at all: one of an optional part of Java may be missing, where one with another
    /// key or other columns is an error of [`Self::table`].
    ///
    /// # Errors
    ///
    /// Returns an error when the source's catalog cannot be read.
    fn has_table(&mut self, schema: &str, table: &str) -> Result<bool, Error>;
    /// Resolve a projection (empty means all columns) and prove that the proposed order is a complete
    /// unique key. This preflight must succeed before a mapping starts or resumes.
    fn table(&mut self, schema: &str, table: &str, columns: &[String], key: &[String]) -> Result<Table, Error>;
    fn page(&mut self, table: &Table, after: Option<&[Value]>, limit: usize) -> Result<Vec<ValueMap>, Error>;
    fn lookup(&mut self, table: &Table, key: &[Value]) -> Result<Option<ValueMap>, Error>;
    fn count(&mut self, table: &Table) -> Result<i64, Error>;

    /// The zones the rows are read in.
    fn zones(&self) -> Zones {
        Zones::default()
    }

    /// The hash type Java's conf gave a password it stored with none (`password/@encrypt-hash-type`): Moqui Java's
    /// default, SHA-256, unless the source settings name another ([`super::Converting::with_password_hash_type`]).
    fn password_hash_type(&self) -> String {
        JAVA_PASSWORD_HASH.into()
    }

    /// The columns of a table's projection that keep no zone, whose wall time the reader gives as UTC. A fixture's are
    /// all of them.
    ///
    /// # Errors
    ///
    /// Returns an error when the source's catalog cannot be read.
    fn zoneless(&mut self, table: &Table) -> Result<BTreeSet<String>, Error> {
        Ok(table.columns.iter().cloned().collect())
    }
}

#[derive(Clone, Copy)]
enum Backend {
    Postgres,
    Mysql,
}

impl Backend {
    fn parse(name: &str) -> Result<Self, Error> {
        match name {
            "postgres" => Ok(Self::Postgres),
            "mysql" | "mysql8" => Ok(Self::Mysql),
            _ => Err(Error::new("snapshot sources support PostgreSQL and MySQL")),
        }
    }

    fn quote(self, name: &str) -> String {
        let delimiter = match self {
            Self::Postgres => '"',
            Self::Mysql => '`',
        };
        format!(
            "{delimiter}{}{delimiter}",
            name.replace(delimiter, &format!("{delimiter}{delimiter}"))
        )
    }

    fn qualified(self, table: &Table) -> String {
        format!("{}.{}", self.quote(&table.schema), self.quote(&table.name))
    }

    fn select(self, table: &Table, after: bool, limit: Option<usize>) -> String {
        let fields = table
            .columns
            .iter()
            .map(|c| self.quote(c))
            .collect::<Vec<_>>()
            .join(", ");
        let key = table.key.iter().map(|c| self.quote(c)).collect::<Vec<_>>();
        let order = key.join(", ");
        let mut sql = format!("SELECT {fields} FROM {}", self.qualified(table));
        if let Some(limit) = limit {
            if after {
                let params = vec!["?"; key.len()].join(", ");
                sql.push_str(&format!(" WHERE ({order}) > ({params})"));
            }
            sql.push_str(&format!(" ORDER BY {order} LIMIT {limit}"));
        } else {
            let equals = key.iter().map(|c| format!("{c} = ?")).collect::<Vec<_>>().join(" AND ");
            sql.push_str(&format!(" WHERE {equals} LIMIT 2"));
        }
        sql
    }
}

// One row per key part in physical order. Treat a nullable or prefix part as invalidating the
// entire index. Filtering just that part would let a non-unique prefix pass as a complete key.
const POSTGRES_KEYS: &str = "
    SELECT i.indexrelid::text AS idx,
           CASE WHEN a.attnotnull AND a.attcollation = i.indcollation[k.ord::int - 1] THEN a.attname::text END AS part
      FROM pg_catalog.pg_class t
      JOIN pg_catalog.pg_namespace n ON n.oid = t.relnamespace
      JOIN pg_catalog.pg_index i ON i.indrelid = t.oid
      CROSS JOIN LATERAL unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord)
      JOIN pg_catalog.pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.attnum
     WHERE n.nspname = ? AND t.relname = ? AND t.relkind IN ('r','p')
       AND (t.relkind = 'p' OR NOT EXISTS (SELECT 1 FROM pg_catalog.pg_inherits h WHERE h.inhparent = t.oid))
       AND i.indisunique AND i.indisvalid AND i.indisready AND i.indpred IS NULL
       AND i.indexprs IS NULL AND k.ord <= i.indnkeyatts
     ORDER BY i.indexrelid, k.ord";
const MYSQL_KEYS: &str = "
    SELECT s.INDEX_NAME AS idx,
           CASE WHEN c.IS_NULLABLE = 'NO' AND s.SUB_PART IS NULL THEN s.COLUMN_NAME END AS part
      FROM information_schema.STATISTICS s
      LEFT JOIN information_schema.COLUMNS c ON c.TABLE_SCHEMA = s.TABLE_SCHEMA
       AND c.TABLE_NAME = s.TABLE_NAME AND c.COLUMN_NAME = s.COLUMN_NAME
     WHERE CAST(s.TABLE_SCHEMA AS BINARY) = CAST(? AS BINARY)
       AND CAST(s.TABLE_NAME AS BINARY) = CAST(? AS BINARY) AND s.NON_UNIQUE = 0
     ORDER BY s.INDEX_NAME, s.SEQ_IN_INDEX";

fn complete_index(rows: &[DbRow], key: &[String]) -> bool {
    let mut indexes = BTreeMap::<&str, Vec<Option<&str>>>::new();
    for row in rows {
        let Some(id) = row.get("idx").and_then(Value::as_str) else {
            return false;
        };
        indexes
            .entry(id)
            .or_default()
            .push(row.get("part").and_then(Value::as_str));
    }
    !key.is_empty()
        && indexes
            .values()
            .any(|parts| parts.iter().copied().eq(key.iter().map(|name| Some(name.as_str()))))
}

/// A dedicated connection, independent of the target's pool, transactions and application context.
/// The caller pins the identity of the frozen dump separately for a restart in another process.
pub struct Reader {
    backend: Backend,
    connection: Box<dyn DbConnection>,
    checked: BTreeSet<Table>,
}

impl Reader {
    /// Only the offline operator supplies this connection. The external-connection services keep their own gate.
    pub fn open(conf: &ConfDb) -> Result<Self, Error> {
        if moqui_core::web::is_production() {
            return Err(Error::new(crate::NOT_AVAILABLE));
        }
        let backend = Backend::parse(&conf.db_type)?;
        Self::connect(backend, conf_driver(conf)?.as_ref())
    }

    fn connect(backend: Backend, driver: &dyn DbDriver) -> Result<Self, Error> {
        let mut connection = driver.connect()?;
        match backend {
            Backend::Postgres => {
                connection.begin()?;
                connection.execute("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ", &[])?;
                connection.set_transaction_read_only()?;
                connection.execute("SET LOCAL TIME ZONE 'UTC'", &[])?;
            }
            Backend::Mysql => {
                connection.execute("SET time_zone = '+00:00'", &[])?;
                connection.execute("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ", &[])?;
                // MysqlConn starts the read-only transaction here.
                connection.set_transaction_read_only()?;
            }
        }
        Ok(Self {
            backend,
            connection,
            checked: BTreeSet::new(),
        })
    }

    fn require(&self, table: &Table) -> Result<(), Error> {
        if !self.checked.contains(table) {
            return Err(Error::new("unverified snapshot table or projection"));
        }
        Ok(())
    }

    fn rows(&mut self, table: &Table, key: &[Value], limit: Option<usize>) -> Result<Vec<ValueMap>, Error> {
        self.require(table)?;
        let sql = self.backend.select(table, !key.is_empty(), limit);
        let rows = self.connection.query(&sql, key)?;
        let mut result = Vec::with_capacity(rows.len());
        for row in rows {
            let values: ValueMap = row
                .columns
                .into_iter()
                .map(|(name, value)| (name.to_string(), value))
                .collect();
            if !values.keys().eq(table.columns.iter()) {
                return Err(Error::new("source projection changed"));
            }
            let current = table.key(&values)?;
            if limit.is_some() && current == key {
                return Err(Error::new("source page did not advance past its checkpoint"));
            }
            result.push(values);
        }
        Ok(result)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.connection.rollback();
    }
}

impl SnapshotSource for Reader {
    fn has_table(&mut self, schema: &str, table: &str) -> Result<bool, Error> {
        // PostgreSQL's own catalog also names a table that the source's user may not read
        let sql = match self.backend {
            Backend::Postgres => "SELECT 1 AS found FROM pg_catalog.pg_class t
                JOIN pg_catalog.pg_namespace n ON n.oid = t.relnamespace WHERE n.nspname = ? AND t.relname = ?",
            Backend::Mysql => "SELECT 1 AS found FROM information_schema.TABLES
                WHERE CAST(TABLE_SCHEMA AS BINARY) = CAST(? AS BINARY) AND CAST(TABLE_NAME AS BINARY) = CAST(? AS BINARY)",
        };
        let args = [Value::string(schema), Value::string(table)];
        Ok(!self.connection.query(sql, &args)?.is_empty())
    }

    fn table(&mut self, schema: &str, name: &str, columns: &[String], key: &[String]) -> Result<Table, Error> {
        let args = [Value::string(schema), Value::string(name)];
        let keys = match self.backend {
            Backend::Postgres => POSTGRES_KEYS,
            Backend::Mysql => MYSQL_KEYS,
        };
        if !complete_index(&self.connection.query(keys, &args)?, key) {
            return Err(Error::new(format!(
                "{schema}.{name} needs an ordered, non-null unique source key"
            )));
        }
        let sql = match self.backend {
            Backend::Postgres => "SELECT column_name::text AS col FROM information_schema.columns
                WHERE table_schema = ? AND table_name = ? ORDER BY ordinal_position",
            Backend::Mysql => "SELECT COLUMN_NAME AS col FROM information_schema.COLUMNS
                WHERE CAST(TABLE_SCHEMA AS BINARY) = CAST(? AS BINARY) AND CAST(TABLE_NAME AS BINARY) = CAST(? AS BINARY)
                ORDER BY ORDINAL_POSITION",
        };
        let available: Vec<String> = self
            .connection
            .query(sql, &args)?
            .iter()
            .filter_map(|r| r.get("col").and_then(Value::as_str).map(String::from))
            .collect();
        let columns = if columns.is_empty() {
            available.clone()
        } else {
            columns.to_vec()
        };
        if columns.iter().collect::<BTreeSet<_>>().len() != columns.len()
            || columns.iter().any(|col| !available.contains(col))
            || key.iter().any(|part| !columns.contains(part))
        {
            return Err(Error::new(format!(
                "invalid or incomplete snapshot projection of {schema}.{name}"
            )));
        }
        let table = Table {
            schema: schema.into(),
            name: name.into(),
            columns,
            key: key.to_vec(),
        };
        self.checked.insert(table.clone());
        Ok(table)
    }

    fn page(&mut self, table: &Table, after: Option<&[Value]>, limit: usize) -> Result<Vec<ValueMap>, Error> {
        table.page_bounds(after, limit)?;
        self.rows(table, after.unwrap_or_default(), Some(limit))
    }

    fn lookup(&mut self, table: &Table, key: &[Value]) -> Result<Option<ValueMap>, Error> {
        table.check_key(key)?;
        let mut rows = self.rows(table, key, None)?;
        if rows.len() > 1 {
            return Err(Error::new("ambiguous snapshot lookup"));
        }
        // The unique index may use case-insensitive equality or ignore trailing spaces. A differently
        // spelled id is never the requested source key, even if the database returned it as equal.
        Ok(rows.pop().filter(|row| exact_text(table, row, key)))
    }

    fn zoneless(&mut self, table: &Table) -> Result<BTreeSet<String>, Error> {
        self.require(table)?;
        // Java's date-time is TIMESTAMP in PostgreSQL and DATETIME in MySQL; a column with a zone reads as an instant
        let sql = match self.backend {
            Backend::Postgres => "SELECT column_name::text AS col FROM information_schema.columns
                WHERE table_schema = ? AND table_name = ? AND data_type = 'timestamp without time zone'",
            Backend::Mysql => "SELECT COLUMN_NAME AS col FROM information_schema.COLUMNS
                WHERE CAST(TABLE_SCHEMA AS BINARY) = CAST(? AS BINARY) AND CAST(TABLE_NAME AS BINARY) = CAST(? AS BINARY)
                AND DATA_TYPE = 'datetime'",
        };
        let args = [Value::string(&table.schema), Value::string(&table.name)];
        Ok(self
            .connection
            .query(sql, &args)?
            .iter()
            .filter_map(|r| r.get("col").and_then(Value::as_str).map(String::from))
            .filter(|col| table.columns.contains(col))
            .collect())
    }

    fn count(&mut self, table: &Table) -> Result<i64, Error> {
        self.require(table)?;
        let sql = format!("SELECT COUNT(*) AS total FROM {}", self.backend.qualified(table));
        self.connection
            .query(&sql, &[])?
            .first()
            .and_then(|row| row.get("total"))
            .and_then(|value| to_plain_string(value).parse().ok())
            .ok_or_else(|| Error::new("invalid snapshot count"))
    }
}

fn exact_text(table: &Table, row: &ValueMap, key: &[Value]) -> bool {
    table
        .key
        .iter()
        .zip(key)
        .all(|(name, value)| match (row.get(name), value) {
            (Some(Value::String(_)), _) | (_, Value::String(_)) => row.get(name) == Some(value),
            _ => true,
        })
}

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;
#[cfg(test)]
pub use tests::MemorySource;
