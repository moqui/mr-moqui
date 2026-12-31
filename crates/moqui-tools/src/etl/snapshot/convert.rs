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

//! A reader of a source whose Java wrote its columns in another zone than UTC (plans/archive/data-model-review/import/README.md,
//! "The source's time zone"). The source's own reader reads a column that keeps no zone as UTC; this one reads its wall
//! time in the database's zone, as Java did, and gives the instant. A page or lookup key goes back the other way.
//!
//! The hour an autumn change repeats is two instants for one wall time. Java's driver read it as the later, standard time
//! one (`GregorianCalendar`), so every screen, report and posting of Java had that instant, and the import takes it too
//! and counts each such value ([`Converting::repeated`]); the source keeps nothing that tells the other. A wall time the
//! spring change skips names no instant and Java never wrote one from an instant: it is read as Java read it (the
//! offset before the change), and stops the run when it is in a key, where it would sort beside another instant.

use std::collections::{BTreeMap, BTreeSet};

use jiff::{
    tz::{AmbiguousOffset, TimeZone},
    Timestamp,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

use super::{
    encode,
    source::{SnapshotSource, Table, Zones},
};

/// A source read in its database's zone. See the module.
pub struct Converting<S> {
    inner: S,
    zones: Zones,
    /// The columns that keep no zone, by projection: the source answers them for the projection asked.
    zoneless: BTreeMap<Table, BTreeSet<String>>,
    /// The rows with a value in an autumn's repeated hour, by table and column: their source keys.
    repeated: BTreeMap<(String, String), BTreeSet<String>>,
    /// The source settings' `password_hash_type`, when they give one.
    hash_type: Option<String>,
}

impl<S: SnapshotSource> Converting<S> {
    #[must_use]
    pub fn new(inner: S, zones: Zones) -> Self {
        Self {
            inner,
            zones,
            zoneless: BTreeMap::new(),
            repeated: BTreeMap::new(),
            hash_type: None,
        }
    }

    /// The hash type Java's conf gave a password it stored with none, as the source settings name it.
    #[must_use]
    pub fn with_password_hash_type(mut self, kind: &str) -> Self {
        self.hash_type = Some(kind.trim().to_string()).filter(|kind| !kind.is_empty());
        self
    }

    /// How many values of each table and column were in the hour an autumn change repeats, each read as the later of
    /// its two instants, as Java read it. For the operator's report.
    #[must_use]
    pub fn repeated(&self) -> Vec<(String, String, u64)> {
        self.repeated
            .iter()
            .map(|((table, column), keys)| (table.clone(), column.clone(), keys.len() as u64))
            .collect()
    }

    fn columns(&mut self, table: &Table) -> Result<BTreeSet<String>, Error> {
        if let Some(columns) = self.zoneless.get(table) {
            return Ok(columns.clone());
        }
        let columns = self.inner.zoneless(table)?;
        self.zoneless.insert(table.clone(), columns.clone());
        Ok(columns)
    }

    /// The instant of a wall time the reader gave as UTC, and how the database's zone has that wall time.
    fn instant(&self, table: &Table, column: &str, wall: Timestamp) -> Result<(Timestamp, AmbiguousOffset), Error> {
        let civil = TimeZone::UTC.to_datetime(wall);
        let ambiguous = self.zones.database.to_ambiguous_timestamp(civil);
        let at = ambiguous
            .later()
            .map_err(|err| Error::new(format!("{}.{column}: {err}", table.name)))?;
        Ok((at, ambiguous.offset()))
    }

    /// The wall time of an instant in the database's zone, as the reader takes it: labelled UTC.
    fn wall(&self, at: Timestamp) -> Result<Timestamp, Error> {
        TimeZone::UTC
            .to_timestamp(self.zones.database.to_datetime(at))
            .map_err(|err| Error::new(format!("Invalid source key instant: {err}")))
    }

    fn convert(&mut self, table: &Table, rows: Vec<ValueMap>) -> Result<Vec<ValueMap>, Error> {
        let columns = self.columns(table)?;
        let mut converted = Vec::with_capacity(rows.len());
        for mut row in rows {
            let key = encode(&table.key(&row)?)?;
            for column in &columns {
                let Some(Value::Timestamp(wall)) = row.get(column) else {
                    continue;
                };
                let (at, offset) = self.instant(table, column, *wall)?;
                match offset {
                    AmbiguousOffset::Fold { .. } => {
                        let keys = self.repeated.entry((table.name.clone(), column.clone())).or_default();
                        if keys.is_empty() {
                            tracing::warn!(table=%table.name, column=%column, key=%key,
                                "a value in the hour an autumn change repeats is read as the later instant");
                        }
                        keys.insert(key.clone());
                    }
                    AmbiguousOffset::Gap { .. } if table.key.contains(column) => {
                        return Err(Error::new(format!(
                            "{}.{column} has a wall time in a key that the spring change of {} skips: it names no \
                             instant and would sort beside another. Correct the source row and freeze it again",
                            table.name,
                            self.zones.database.iana_name().unwrap_or("the database's zone")
                        )));
                    }
                    _ => {}
                }
                row.insert(column.clone(), Value::Timestamp(at));
            }
            converted.push(row);
        }
        Ok(converted)
    }

    /// A key of instants as the reader compares it: each part of a column that keeps no zone as its wall time.
    fn raw_key(&mut self, table: &Table, key: &[Value]) -> Result<Vec<Value>, Error> {
        let columns = self.columns(table)?;
        table
            .key
            .iter()
            .zip(key)
            .map(|(name, value)| match value {
                Value::Timestamp(at) if columns.contains(name) => self.wall(*at).map(Value::Timestamp),
                value => Ok(value.clone()),
            })
            .collect()
    }
}

impl<S: SnapshotSource> SnapshotSource for Converting<S> {
    fn has_table(&mut self, schema: &str, table: &str) -> Result<bool, Error> {
        self.inner.has_table(schema, table)
    }

    fn table(&mut self, schema: &str, table: &str, columns: &[String], key: &[String]) -> Result<Table, Error> {
        self.inner.table(schema, table, columns, key)
    }

    fn page(&mut self, table: &Table, after: Option<&[Value]>, limit: usize) -> Result<Vec<ValueMap>, Error> {
        let after = after.map(|key| self.raw_key(table, key)).transpose()?;
        let rows = self.inner.page(table, after.as_deref(), limit)?;
        self.convert(table, rows)
    }

    fn lookup(&mut self, table: &Table, key: &[Value]) -> Result<Option<ValueMap>, Error> {
        let raw = self.raw_key(table, key)?;
        let Some(row) = self.inner.lookup(table, &raw)? else {
            return Ok(None);
        };
        Ok(self.convert(table, vec![row])?.pop())
    }

    fn count(&mut self, table: &Table) -> Result<i64, Error> {
        self.inner.count(table)
    }

    fn password_hash_type(&self) -> String {
        self.hash_type
            .clone()
            .unwrap_or_else(|| self.inner.password_hash_type())
    }

    fn zones(&self) -> Zones {
        self.zones.clone()
    }

    /// Its rows hold instants.
    fn zoneless(&mut self, _: &Table) -> Result<BTreeSet<String>, Error> {
        Ok(BTreeSet::new())
    }
}
