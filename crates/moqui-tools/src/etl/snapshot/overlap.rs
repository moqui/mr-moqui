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

//! The overlap check of dated rows. Historical imports turn the entity rules off, so each set compares its whole
//! schedule before the first write: source rows with each other, and with the rows the target already holds (its seed
//! and install data, or rows loaded by hand). A collision in the source holds both rows for review; one with an
//! installed row holds the source row, and the rest goes on.

use moqui_core::{
    context::ExecutionContext,
    entity::{EntityFacade, EntityValue},
    transaction::TransactionAttribute,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::{params, Connection, OptionalExtension};

use super::{journal::db, journal::encode, shared::stamp, Journal};

/// `conflict` of a row whose period overlaps another source row's.
pub(super) const OVERLAP: i64 = 1;
/// `conflict` of a row whose period overlaps one installed in the target.
pub(super) const INSTALLED: i64 = 6;
/// The journal's reason for [`INSTALLED`], the same in every set.
pub(super) const INSTALLED_REASON: &str = "overlaps-installed-period";

/// The rows a target holds. The facade in an import, a list in a test.
pub(super) trait Installed {
    /// Each row of `entity`, or each with `by`'s field at its value, with `fields` by name.
    fn rows(
        &self,
        entity: &str,
        fields: &[String],
        by: Option<(&str, &Value)>,
        visit: &mut dyn FnMut(ValueMap) -> Result<(), Error>,
    ) -> Result<(), Error>;
}

/// How long one entity's rows may take to read.
const READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3600);

impl Installed for EntityFacade {
    fn rows(
        &self,
        entity: &str,
        fields: &[String],
        by: Option<(&str, &Value)>,
        visit: &mut dyn FnMut(ValueMap) -> Result<(), Error>,
    ) -> Result<(), Error> {
        // A row the operator may not view is still in the way: with a permission or a filter in force the check would
        // pass over it and the import would write the overlap. Only the outcome's reason says it was there.
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        self.transactions_for(entity)?
            .run(TransactionAttribute::UseOrBegin, Some(READ_TIMEOUT), || {
                let mut find = self.find(entity)?.use_cache(false);
                for field in fields {
                    find = find.select_field(field);
                }
                let named = |saved: &EntityValue| -> ValueMap {
                    let value = |field: &String| saved.get(field).cloned().unwrap_or(Value::Null);
                    fields.iter().map(|field| (field.clone(), value(field))).collect()
                };
                // few rows, and asked for while an entity's rows are read: a transaction has one cursor at a time
                if let Some((field, value)) = by {
                    let rows = find.eq(field, value.clone()).list()?;
                    return rows.iter().try_for_each(|saved| visit(named(saved)));
                }
                let mut rows = find.iterator()?;
                while let Some(saved) = rows.next_value()? {
                    visit(named(&saved))?;
                }
                rows.close()
            })
    }
}

/// The bounds of a period in microseconds. Null is open on that side: an undated row was already in effect.
pub(super) fn bounds(start: &Value, end: &Value) -> Option<(i64, i64)> {
    let at = |value: &Value, open: i64| match value {
        Value::Timestamp(at) => Some(at.as_microsecond()),
        Value::Null => Some(open),
        _ => None,
    };
    Some((at(start, i64::MIN)?, at(end, i64::MAX)?))
}

/// Whether two periods share no time, null being open and an empty period taking none.
pub(super) fn disjoint(a: &Value, b: &Value, c: &Value, d: &Value) -> bool {
    a == b
        || c == d
        || stamp(b).zip(stamp(c)).is_some_and(|(end, start)| end <= start)
        || stamp(d).zip(stamp(a)).is_some_and(|(end, start)| end <= start)
}

/// One period of a schedule.
pub(super) struct Period<'a> {
    /// The mapping and the source key, or `None` for a row of the target.
    pub source: Option<(&'a str, &'a str)>,
    /// The schedules compared with each other, the mapping's name unless several mappings share one.
    pub pool: &'a str,
    /// What holds one period at a time.
    pub scope: &'a [Value],
    pub start: i64,
    pub finish: i64,
    /// Child and parent, for a link that must not lead back to itself.
    pub edge: Option<(&'a str, &'a str)>,
}

/// The periods of a set, in the journal's temporary database: made again at every start, on disk when they are many.
pub(super) struct Schedule<'c>(&'c Connection);

impl<'c> Schedule<'c> {
    /// An empty schedule.
    pub(super) fn open(conn: &'c Connection) -> Result<Self, Error> {
        conn.execute_batch(
            "
            DROP TABLE IF EXISTS temp.link_periods;
            DROP TABLE IF EXISTS temp.made_ids;
            CREATE TEMP TABLE link_periods (
                mapping TEXT, source_key TEXT, pool TEXT, scope TEXT, start INTEGER, finish INTEGER,
                child TEXT, parent TEXT, conflict INTEGER DEFAULT 0, PRIMARY KEY (mapping,source_key)
            );
            CREATE INDEX temp.link_installed ON link_periods(pool,scope,start) WHERE mapping IS NULL;
            CREATE TEMP TABLE made_ids (pool TEXT, id TEXT, PRIMARY KEY (pool,id)) WITHOUT ROWID;",
        )
        .map_err(db)?;
        Ok(Self(conn))
    }

    /// The schedule a set's other mapper opened.
    pub(super) fn opened(conn: &'c Connection) -> Self {
        Self(conn)
    }

    pub(super) fn add(&self, period: &Period<'_>) -> Result<(), Error> {
        let (mapping, key) = period.source.unzip();
        let (child, parent) = period.edge.unzip();
        self.0
            .prepare_cached(
                "INSERT INTO link_periods(mapping,source_key,pool,scope,start,finish,child,parent)
                VALUES (?,?,?,?,?,?,?,?)",
            )
            .map_err(db)?
            .execute(params![
                mapping,
                key,
                period.pool,
                encode(period.scope)?,
                period.start,
                period.finish,
                child,
                parent
            ])
            .map_err(db)?;
        Ok(())
    }

    /// Note an id this set makes of a source row in `pool`, so a resume does not take the row it wrote for an
    /// installed one.
    pub(super) fn make(&self, pool: &str, id: &Value) -> Result<(), Error> {
        self.0
            .prepare_cached("INSERT OR IGNORE INTO made_ids VALUES (?,?)")
            .map_err(db)?
            .execute(params![pool, id.as_str()])
            .map_err(db)?;
        Ok(())
    }

    /// Whether the target's row `id` is one this set makes.
    pub(super) fn made(&self, pool: &str, id: &Value) -> Result<bool, Error> {
        self.0
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM made_ids WHERE pool=? AND id=?)")
            .map_err(db)?
            .query_row(params![pool, id.as_str()], |r| r.get(0))
            .map_err(db)
    }

    /// Mark each source period that overlaps another one of its scope. A period that ends as it starts takes no time.
    pub(super) fn mark_overlaps(&self) -> Result<(), Error> {
        // An interval intersects an earlier one iff any earlier end exceeds its start.
        // The next start is sufficient in the opposite direction.
        self.0
            .execute_batch(&format!(
                "
            WITH schedule AS (
                SELECT rowid AS ordinal, start, finish,
                       max(finish) OVER (w ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING) AS prior_end,
                       lead(start) OVER w AS next_start
                FROM link_periods WHERE start < finish AND mapping IS NOT NULL
                WINDOW w AS (PARTITION BY pool,scope ORDER BY start,rowid)
            )
            UPDATE link_periods SET conflict={OVERLAP}
            WHERE rowid IN (SELECT ordinal FROM schedule WHERE start < prior_end OR next_start < finish);
            UPDATE link_periods SET conflict={INSTALLED}
            WHERE mapping IS NOT NULL AND conflict=0 AND start < finish AND EXISTS (
                SELECT 1 FROM link_periods held WHERE held.mapping IS NULL AND held.start < held.finish
                    AND held.pool=link_periods.pool AND held.scope=link_periods.scope
                    AND held.start < link_periods.finish AND held.finish > link_periods.start);"
            ))
            .map_err(db)
    }
}

/// What the check found for a source row: `None` when it has no period to check, 0 when nothing is in its way.
pub(super) fn conflict(journal: &Journal, mapping: &str, key: &str) -> Result<Option<i64>, Error> {
    journal
        .conn
        .prepare_cached("SELECT conflict FROM link_periods WHERE mapping=?1 AND source_key=?2")
        .map_err(db)?
        .query_row(params![mapping, key], |r| r.get(0))
        .optional()
        .map_err(db)
}

/// Whether a source row's period overlaps one the target already holds.
pub(super) fn held(journal: &Journal, mapping: &str, key: &str) -> Result<bool, Error> {
    Ok(conflict(journal, mapping, key)? == Some(INSTALLED))
}
