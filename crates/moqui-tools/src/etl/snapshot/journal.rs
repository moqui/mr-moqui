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

//! A disk-backed key map belongs to one frozen source and mapping revision.
//! Outcomes and checkpoints are per target. A new target reuses IDs but must perform its own writes.

use std::path::Path;

use moqui_lib::error::Error;
use moqui_lib::object::Value;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{Mapping, Set};

#[derive(Serialize, Deserialize)]
enum Scalar {
    Text(String),
    Int(i32),
    Long(i64),
    Bool(bool),
    Binary(Vec<u8>),
    Decimal(String),
    Date(String),
    Time(String),
    Stamp(String),
}

impl Scalar {
    fn encode(value: &Value) -> Result<Self, Error> {
        Ok(match value {
            Value::String(x) => Self::Text(x.clone()),
            Value::I32(x) => Self::Int(*x),
            Value::I64(x) => Self::Long(*x),
            Value::Bool(x) => Self::Bool(*x),
            Value::Bytes(x) => Self::Binary(x.clone()),
            Value::Decimal(x) => Self::Decimal(x.to_string()),
            Value::Date(x) => Self::Date(x.to_string()),
            Value::Time(x) => Self::Time(x.to_string()),
            Value::Timestamp(x) => Self::Stamp(x.to_string()),
            _ => return Err(Error::new("A snapshot key must be a non-null exact scalar")),
        })
    }
    fn decode(self) -> Result<Value, Error> {
        let invalid = |_| Error::new("Invalid temporal key in snapshot journal");
        Ok(match self {
            Self::Text(x) => Value::string(x),
            Self::Int(x) => Value::I32(x),
            Self::Long(x) => Value::I64(x),
            Self::Bool(x) => Value::Bool(x),
            Self::Binary(x) => Value::Bytes(x),
            Self::Decimal(x) => Value::Decimal(
                x.parse()
                    .map_err(|_| Error::new("Invalid decimal key in snapshot journal"))?,
            ),
            Self::Date(x) => Value::Date(x.parse().map_err(invalid)?),
            Self::Time(x) => Value::Time(x.parse().map_err(invalid)?),
            Self::Stamp(x) => Value::Timestamp(x.parse().map_err(invalid)?),
        })
    }
}

pub(super) fn encode(values: &[Value]) -> Result<String, Error> {
    let key = values.iter().map(Scalar::encode).collect::<Result<Vec<_>, _>>()?;
    if key.is_empty() {
        return Err(Error::new("Missing snapshot key"));
    }
    serde_json::to_string(&key).map_err(|_| Error::new("Cannot encode snapshot identity"))
}

pub(super) fn decode(text: &str) -> Result<Vec<Value>, Error> {
    let fields: Vec<Scalar> = serde_json::from_str(text).map_err(|_| Error::new("Corrupt snapshot identity"))?;
    if fields.is_empty() {
        return Err(Error::new("Empty persisted snapshot key"));
    }
    fields.into_iter().map(Scalar::decode).collect()
}

pub(super) fn db(err: rusqlite::Error) -> Error {
    Error::new(format!("Snapshot journal: {err}"))
}

const SCHEMA: &str = r#"
CREATE TABLE manifest (id INTEGER PRIMARY KEY CHECK (id=1), snapshot TEXT NOT NULL, revision TEXT NOT NULL, plan TEXT NOT NULL);
CREATE TABLE etl_key_map (
    mapping TEXT NOT NULL, source_key TEXT NOT NULL, target_key TEXT NOT NULL,
    PRIMARY KEY(mapping, source_key)
) WITHOUT ROWID;
CREATE TABLE etl_set_run (
    target TEXT PRIMARY KEY, operator TEXT NOT NULL, started TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE checkpoint (
    target TEXT NOT NULL, mapping TEXT NOT NULL, through_key TEXT NOT NULL,
    PRIMARY KEY(target,mapping)
) WITHOUT ROWID;
CREATE TABLE outcome (
    target TEXT NOT NULL, mapping TEXT NOT NULL, source_key TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('pending','written','excluded','blocked','failed')),
    reason TEXT, attempts INTEGER NOT NULL,
    PRIMARY KEY(target,mapping,source_key)
) WITHOUT ROWID;
CREATE INDEX retry ON outcome(target,mapping,state,source_key);
"#;

/// Paths belong in the operator's private migration directory outside both databases.
pub struct Journal {
    pub(super) conn: Connection,
    pub(super) target: String,
    pub(super) plan: String,
}

pub(super) fn plan(set: &Set) -> Result<String, Error> {
    let mut seen = std::collections::BTreeSet::new();
    let mut entries = Vec::new();
    for m in &set.mappings {
        if !seen.insert(&m.name)
            || m.name.is_empty()
            || m.role.is_empty()
            || m.table.key.is_empty()
            || m.entity.is_empty()
        {
            return Err(Error::new(
                "Each mapping requires a unique name, table key, output role and target",
            ));
        }
        entries.push((
            &m.name,
            &m.table.schema,
            &m.table.name,
            &m.table.columns,
            &m.table.key,
            &m.entity,
            &m.role,
        ));
    }
    serde_json::to_string(&(&set.snapshot, &set.revision, entries)).map_err(|_| Error::new("Invalid mapping manifest"))
}

impl Journal {
    /// Create must be explicit. A missing or truncated journal on resume is fatal.
    pub fn open(path: &Path, set: &Set, target: &str, operator: &str, create: bool) -> Result<Self, Error> {
        if [set.snapshot.as_str(), set.revision.as_str(), target, operator]
            .iter()
            .any(|v| v.trim().is_empty())
            || path.as_os_str().is_empty()
            || path == Path::new(":memory:")
            || set.mappings.is_empty()
        {
            return Err(Error::new(
                "A snapshot, mapping revision, target, operator and durable journal are required",
            ));
        }
        let plan = plan(set)?;
        if create {
            let mut options = std::fs::OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options
                .open(path)
                .map_err(|err| Error::new(format!("Cannot create snapshot journal: {err}")))?;
        }
        let mut conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(db)?;
        conn.execute_batch("PRAGMA synchronous=FULL; PRAGMA trusted_schema=OFF; PRAGMA locking_mode=EXCLUSIVE;")
            .map_err(db)?;
        let tx = conn.transaction().map_err(db)?;
        if create {
            tx.execute_batch(SCHEMA).map_err(db)?;
            tx.execute(
                "INSERT INTO manifest VALUES(1,?1,?2,?3)",
                params![set.snapshot, set.revision, plan],
            )
            .map_err(db)?;
        }
        let stored: String = tx
            .query_row(
                "SELECT plan FROM manifest WHERE id=1 AND snapshot=?1 AND revision=?2",
                params![set.snapshot, set.revision],
                |r| r.get(0),
            )
            .optional()
            .map_err(db)?
            .ok_or_else(|| Error::new("Snapshot or mapping version mismatch"))?;
        if stored != plan {
            return Err(Error::new("Changed mapping set, key order or role on resume"));
        }
        if tx
            .query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))
            .map_err(db)?
            != "ok"
        {
            return Err(Error::new("Corrupt snapshot journal"));
        }
        tx.execute(
            "INSERT OR IGNORE INTO etl_set_run VALUES(?1,?2,?3)",
            params![target, operator, jiff::Timestamp::now().to_string()],
        )
        .map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(Self {
            conn,
            target: target.to_owned(),
            plan,
        })
    }

    pub(super) fn position(&self, m: &Mapping) -> Result<Option<Vec<Value>>, Error> {
        self.conn
            .query_row(
                "SELECT through_key FROM checkpoint WHERE target=?1 AND mapping=?2",
                params![self.target, m.name],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(db)?
            .map(|s| decode(&s))
            .transpose()
    }

    /// An exact, typed composite key. An allocated but failed parent is still a dependency.
    pub fn resolve(&self, mapping: &str, source: &[Value]) -> Result<Option<Vec<Value>>, Error> {
        let key = encode(source)?;
        self.conn
            .query_row(
                "SELECT k.target_key FROM etl_key_map k JOIN outcome o USING(mapping,source_key)
            WHERE k.mapping=?1 AND k.source_key=?2 AND o.target=?3 AND o.state='written'",
                params![mapping, key, self.target],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(db)?
            .map(|s| decode(&s))
            .transpose()
    }

    pub(super) fn assigned(&self, m: &Mapping, key: &str) -> Result<Option<Vec<Value>>, Error> {
        self.conn
            .query_row(
                "SELECT target_key FROM etl_key_map WHERE mapping=?1 AND source_key=?2",
                params![m.name, key],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(db)?
            .map(|s| decode(&s))
            .transpose()
    }

    pub fn counts(&self, mapping: &str) -> Result<std::collections::BTreeMap<String, i64>, Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT state,count(*) FROM outcome WHERE target=?1 AND mapping=?2 GROUP BY state")
            .map_err(db)?;
        let rows = stmt
            .query_map(params![self.target, mapping], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db)?;
        rows.collect::<Result<_, _>>().map_err(db)
    }
}
