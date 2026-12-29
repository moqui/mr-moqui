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

//! Offline ordered snapshot imports. Register no service or web endpoint for these capabilities.
//! Persist IDs before touching the target. A target commit can be replayed before its checkpoint.

mod agents;
mod approvals;
mod audit;
mod boms;
mod classifications;
mod contact_consent;
mod content;
mod convert;
mod copy;
mod dimensions;
mod events;
mod files;
mod gateways;
mod grants;
mod held;
mod identifications;
mod invoices;
mod journal;
mod ledger;
mod ledger_config;
mod marketing;
mod notes;
mod orders;
mod overlap;
mod owners;
mod party_points;
mod payments;
mod people;
mod periods;
mod preferences;
mod prices;
mod proof;
mod rates;
mod registry;
mod sequences;
mod shared;
mod shipments;
pub mod source;
mod writer;
mod zone;

use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::params;

pub use convert::Converting;
pub use journal::Journal;
use journal::{db, decode, encode};
pub use registry::{Inputs, Prepared, SetDef, SetOption, SETS};
pub use source::Zones;
use source::{SnapshotSource, Table, MAX_PAGE_SIZE};
pub use writer::{audit_secret, java_secret, EntityTarget};
pub use zone::check_time_zone;

#[derive(Clone, Debug)]
pub struct Mapping {
    pub name: String,
    pub table: Table,
    pub entity: String,
    pub role: String,
}

#[derive(Clone, Debug)]
pub struct Set {
    pub snapshot: String,
    pub revision: String,
    pub mappings: Vec<Mapping>,
}

/// Only codes and typed dependency keys belong in diagnostics. Source payloads may contain secrets.
pub enum Outcome {
    /// An exact, verified seed override. Bind its existing identity without rewriting the target.
    Reconciled(Vec<Value>),
    Excluded(&'static str),
    Failed(&'static str),
    Blocked {
        mapping: String,
        key: Vec<Value>,
    },
    Write {
        key: Vec<Value>,
        row: ValueMap,
    },
}

/// A mapper is trusted product code. The set manifest binds each named mapping to its input key and output role.
/// Bump the set's revision in the registry for every transformation change.
pub trait Mapper {
    /// Inspect a frozen projection before the first write, including when resuming after a page.
    fn preflight(
        &mut self,
        _mappings: &[Mapping],
        _source: &mut dyn SnapshotSource,
        _journal: &mut Journal,
        _limit: usize,
    ) -> Result<(), Error> {
        Ok(())
    }

    /// How many of a mapping's rows to read at once, at most `limit`. Fewer where a row has no bound on its size.
    fn page_limit(&self, _mapping: &Mapping, limit: usize) -> usize {
        limit
    }

    /// What the operator is told of the whole source after a run, beside the counts of the outcomes.
    fn remarks(&self) -> Vec<String> {
        Vec::new()
    }

    /// Reconcile many-to-one references only after their surviving rows have committed.
    fn finish(&mut self, _mapping: &Mapping, _journal: &mut Journal) -> Result<(), Error> {
        Ok(())
    }

    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error>;
}

impl<M: Mapper + ?Sized> Mapper for Box<M> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        (**self).preflight(mappings, source, journal, limit)
    }

    fn remarks(&self) -> Vec<String> {
        (**self).remarks()
    }

    fn page_limit(&self, mapping: &Mapping, limit: usize) -> usize {
        (**self).page_limit(mapping, limit)
    }

    fn finish(&mut self, mapping: &Mapping, journal: &mut Journal) -> Result<(), Error> {
        (**self).finish(mapping, journal)
    }

    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        (**self).project(mapping, source, assigned, journal)
    }
}

pub struct Write {
    pub key: Vec<Value>,
    pub row: ValueMap,
    pub replay: bool,
}

/// A batch commits in one transaction. A refused batch is retried as independent rows. The writer
/// must compare a pending replay against the stored row before accepting an existing identity.
pub trait Target {
    fn write(&mut self, mapping: &Mapping, rows: &[Write]) -> Result<(), Error>;
}

struct Entry {
    key: String,
    state: &'static str,
    reason: Option<String>,
}

/// Continue a particular target. The hook is after committed target writes, before the checkpoint.
/// Returning an error here models interruption at the only cross-database commit boundary.
pub fn run(
    set: &Set,
    source: &mut impl SnapshotSource,
    journal: &mut Journal,
    mapper: &mut impl Mapper,
    target: &mut impl Target,
    limit: usize,
    mut after_write: impl FnMut(&Mapping) -> Result<(), Error>,
) -> Result<(), Error> {
    if !(1..=MAX_PAGE_SIZE).contains(&limit) || journal::plan(set)? != journal.plan {
        return Err(Error::new("Invalid snapshot page size or changed mapping set"));
    }
    // Preflight the whole set before committing anything from it.
    let mut mappings = set.mappings.clone();
    for m in &mut mappings {
        let table = &m.table;
        m.table = source.table(&table.schema, &table.name, &table.columns, &table.key)?;
    }
    mapper.preflight(&mappings, source, journal, limit)?;
    for m in &mappings {
        let limit = mapper.page_limit(m, limit);
        let mut cursor = journal.position(m)?;
        // Walk earlier exceptions once in bounded pages, including failures behind a successful checkpoint.
        // Pending pages are replayed by the ordinary keyset scan, never skipped.
        let mut through = String::new();
        loop {
            let errors = {
                let mut query=journal.conn.prepare("SELECT source_key FROM outcome WHERE target=?1 AND mapping=?2
                    AND (state IN ('failed','blocked') OR (state='pending' AND attempts>0)) AND source_key>?3 ORDER BY source_key LIMIT ?4").map_err(db)?;
                let rows = query
                    .query_map(params![journal.target, m.name, through, limit as i64], |r| {
                        r.get::<_, String>(0)
                    })
                    .map_err(db)?;
                rows.collect::<Result<Vec<_>, _>>().map_err(db)?
            };
            if errors.is_empty() {
                break;
            }
            let mut rows = Vec::with_capacity(errors.len());
            for key in errors {
                let row = source
                    .lookup(&m.table, &decode(&key)?)?
                    .ok_or_else(|| Error::new("Frozen source row disappeared"))?;
                rows.push(row);
                through = key;
            }
            page(m, rows, journal, mapper, target, None, &mut after_write)?;
        }
        loop {
            let rows = source.page(&m.table, cursor.as_deref(), limit)?;
            let Some(last) = rows.last() else { break };
            let next = m.table.key(last)?;
            if cursor.as_deref() == Some(&next) || rows.len() > limit {
                return Err(Error::new("Snapshot reader did not advance by a bounded page"));
            }
            page(m, rows, journal, mapper, target, Some(encode(&next)?), &mut after_write)?;
            cursor = Some(next);
        }
        mapper.finish(m, journal)?;
    }
    Ok(())
}

fn page(
    m: &Mapping,
    rows: Vec<ValueMap>,
    journal: &mut Journal,
    mapper: &mut impl Mapper,
    target: &mut impl Target,
    cursor: Option<String>,
    hook: &mut impl FnMut(&Mapping) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut entries = Vec::with_capacity(rows.len());
    let mut writes = Vec::new();
    let mut indices = Vec::new();
    let mut seeds = Vec::new();
    for row in rows {
        let key = encode(&m.table.key(&row)?)?;
        let assigned = journal.assigned(m, &key)?;
        let mut entry = Entry {
            key,
            state: "pending",
            reason: None,
        };
        match mapper.project(m, &row, assigned.as_deref(), journal)? {
            Outcome::Write { key, row } => {
                if let Some(saved) = &assigned {
                    if encode(saved)? != encode(&key)? {
                        return Err(Error::new("Mapping changed a reserved key"));
                    }
                }
                indices.push(entries.len());
                // A row with a reserved key and an earlier attempt may be in the target already: an interrupted write
                // (`pending`), or one that committed while it reported a failure, whose one-row retry then failed on
                // the duplicate key (`failed`). The write looks it up first and compares it, so a replay is idempotent.
                let replay = assigned.is_some()
                    && journal
                        .conn
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM outcome WHERE target=?1 AND mapping=?2 AND source_key=?3
                                AND state IN ('pending','failed'))",
                            params![journal.target, m.name, entry.key],
                            |r| r.get::<_, bool>(0),
                        )
                        .map_err(db)?;
                writes.push(Write { key, row, replay });
            }
            Outcome::Reconciled(identity) => {
                let identity = encode(&identity)?;
                // A target whose seed holds this row under another id than the key map's (one target had no matching
                // seed, this one has) fails the row for review; the rest of the page goes on.
                if assigned
                    .as_ref()
                    .map(|saved| encode(saved))
                    .transpose()?
                    .is_some_and(|saved| saved != identity)
                {
                    entry.state = "failed";
                    entry.reason = Some("seed-override-differs".into());
                } else {
                    seeds.push((entries.len(), identity));
                    entry.state = "written";
                }
            }
            Outcome::Blocked { mapping, key } => {
                entry.state = "blocked";
                entry.reason = Some(serde_json::json!([mapping, encode(&key)?]).to_string());
            }
            Outcome::Failed(reason) => {
                entry.state = "failed";
                entry.reason = Some(reason.into());
            }
            Outcome::Excluded(reason) => {
                entry.state = "excluded";
                entry.reason = Some(reason.into());
            }
        }
        entries.push(entry);
    }
    {
        let tx = journal.conn.transaction().map_err(db)?;
        for (write, &i) in writes.iter().zip(&indices) {
            let source_key = &entries[i].key;
            if !write.replay {
                tx.prepare_cached("INSERT OR IGNORE INTO etl_key_map VALUES(?1,?2,?3)")
                    .map_err(db)?
                    .execute(params![m.name, source_key, encode(&write.key)?])
                    .map_err(db)?;
            }
            tx.prepare_cached(
                "INSERT INTO outcome VALUES(?1,?2,?3,'pending',NULL,0)
                ON CONFLICT(target,mapping,source_key) DO UPDATE SET state='pending', reason=NULL",
            )
            .map_err(db)?
            .execute(params![journal.target, m.name, source_key])
            .map_err(db)?;
        }
        tx.commit().map_err(db)?;
    }
    if !writes.is_empty() {
        let batch = target.write(m, &writes);
        for (write, &i) in writes.iter().zip(&indices) {
            let result = match &batch {
                Ok(()) => Ok(()),
                Err(_) if writes.len() > 1 => target.write(m, std::slice::from_ref(write)),
                Err(err) => Err(Error::new(err.to_string())),
            };
            entries[i].state = match &result {
                Ok(()) => "written",
                Err(err) => {
                    entries[i].reason = Some("target-write-refused".to_string());
                    // what the target said, to its first detail: a database's DETAIL line quotes the row's values
                    let said = err.to_string();
                    let said = said.split("DETAIL").next().unwrap_or_default().trim();
                    let said: String = said.chars().take(300).collect();
                    tracing::error!(mapping=%m.name,key=%entries[i].key,error=%said,"snapshot target refused row");
                    "failed"
                }
            };
        }
        hook(m)?;
    }
    let tx = journal.conn.transaction().map_err(db)?;
    for (i, identity) in seeds {
        tx.prepare_cached("INSERT OR IGNORE INTO etl_key_map VALUES(?1,?2,?3)")
            .map_err(db)?
            .execute(params![m.name, entries[i].key, identity])
            .map_err(db)?;
    }
    for entry in entries {
        tx.prepare_cached("INSERT INTO outcome VALUES(?1,?2,?3,?4,?5,1)
            ON CONFLICT(target,mapping,source_key) DO UPDATE SET state=excluded.state,reason=excluded.reason,attempts=outcome.attempts+1").map_err(db)?
            .execute(params![journal.target,m.name,entry.key,entry.state,entry.reason]).map_err(db)?;
    }
    if let Some(key) = cursor {
        tx.execute(
            "INSERT OR REPLACE INTO checkpoint VALUES(?1,?2,?3)",
            params![journal.target, m.name, key],
        )
        .map_err(db)?;
    }
    tx.commit().map_err(db)?;
    Ok(())
}

#[cfg(test)]
mod tests;
