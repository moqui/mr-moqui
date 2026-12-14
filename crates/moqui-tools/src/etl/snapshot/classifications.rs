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

//! Import Java party classifications after parties and the classification catalog (Party.md §7).
//! Classifications are exclusive by type. Inspect the whole frozen schedule before the first write:
//! conflicts can cross both page and classification boundaries in the source's primary-key order.

use super::{
    journal::{db, encode},
    proof::project_columns,
    source::{SnapshotSource, Table},
    Journal, Mapper, Mapping, Outcome, Set,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::params;

const TABLE: &str = "party_classification_appl";

struct Classifications;

pub fn prepare(snapshot: &str) -> (Set, impl Mapper) {
    let table = Table {
        name: TABLE.into(),
        schema: "public".into(),
        key: ["party_id", "party_classification_id", "from_date"]
            .map(String::from)
            .into(),
        columns: [
            "party_id",
            "party_classification_id",
            "from_date",
            "thru_date",
            "last_updated_stamp",
        ]
        .map(String::from)
        .into(),
    };
    let mapping = Mapping {
        name: TABLE.into(),
        entity: "mantle.party.PartyClassificationAppl".into(),
        role: "primary".into(),
        table,
    };
    (
        Set {
            snapshot: snapshot.into(),
            revision: "java-classifications-1".into(),
            mappings: vec![mapping],
        },
        Classifications,
    )
}

fn scan(
    source: &mut dyn SnapshotSource,
    table: &Table,
    limit: usize,
    mut visit: impl FnMut(&ValueMap) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut cursor = None;
    loop {
        let rows = source.page(table, cursor.as_deref(), limit)?;
        let Some(last) = rows.last() else { return Ok(()) };
        cursor = Some(table.key(last)?);
        for row in rows {
            visit(&row)?;
        }
    }
}

impl Mapper for Classifications {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        let [mapping] = mappings else {
            return Err(Error::new("Expected the party classification mapping"));
        };
        let classes = source.table(
            "public",
            "party_classification",
            &["party_classification_id".into(), "classification_type_enum_id".into()],
            &["party_classification_id".into()],
        )?;
        let tx = journal.conn.transaction().map_err(db)?;
        tx.execute_batch(
            "
            DROP TABLE IF EXISTS temp.pca_types;
            DROP TABLE IF EXISTS temp.pca_periods;
            CREATE TEMP TABLE pca_types (class TEXT PRIMARY KEY, kind TEXT);
            CREATE TEMP TABLE pca_periods (
                ordinal INTEGER PRIMARY KEY, source_key TEXT UNIQUE, party TEXT, class TEXT,
                start INTEGER, finish INTEGER, failure TEXT
            );",
        )
        .map_err(db)?;
        scan(source, &classes, limit, |row| {
            tx.prepare_cached("INSERT INTO pca_types VALUES (?1,?2)")
                .map_err(db)?
                .execute(params![
                    row["party_classification_id"].as_str(),
                    row["classification_type_enum_id"].as_str()
                ])
                .map_err(db)?;
            Ok(())
        })?;
        scan(source, &mapping.table, limit, |row| {
            let key = encode(&mapping.table.key(row)?)?;
            let (start, finish, failure) = match (&row["from_date"], &row["thru_date"]) {
                (Value::Timestamp(a), Value::Timestamp(b)) if a <= b => (a.as_microsecond(), b.as_microsecond(), None),
                (Value::Timestamp(a), Value::Null) => (a.as_microsecond(), i64::MAX, None),
                _ => (0, 0, Some("invalid-period")),
            };
            tx.prepare_cached(
                "INSERT INTO pca_periods(source_key,party,class,start,finish,failure) VALUES (?1,?2,?3,?4,?5,?6)",
            )
            .map_err(db)?
            .execute(params![
                key,
                row["party_id"].as_str(),
                row["party_classification_id"].as_str(),
                start,
                finish,
                failure
            ])
            .map_err(db)?;
            Ok(())
        })?;
        // The largest preceding end catches nested periods too. Empty periods are historical
        // set-and-remove events at one instant. Preserve them without blocking adjacent periods.
        tx.execute_batch(
            "
            UPDATE pca_periods SET failure='missing-classification'
            WHERE class NOT IN (SELECT class FROM pca_types);
            WITH schedule AS (
                SELECT ordinal, start, finish,
                       max(finish) OVER (w ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING) AS prior_end,
                       lead(start) OVER w AS next_start
                FROM pca_periods JOIN pca_types USING (class)
                WHERE start < finish
                WINDOW w AS (PARTITION BY party,kind ORDER BY start,ordinal)
            )
            UPDATE pca_periods SET failure='overlapping-classifications'
            WHERE ordinal IN (SELECT ordinal FROM schedule WHERE start < prior_end OR next_start < finish);
        ",
        )
        .map_err(db)?;
        tx.commit().map_err(db)
    }

    fn project(
        &mut self,
        mapping: &Mapping,
        source: &ValueMap,
        _assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let key = encode(&mapping.table.key(source)?)?;
        let (n, failure): (i64, Option<String>) = journal
            .conn
            .prepare_cached("SELECT ordinal, failure FROM pca_periods WHERE source_key=?1")
            .map_err(db)?
            .query_row([key], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db)?;
        match failure.as_deref() {
            Some("missing-classification") => return Ok(Outcome::Failed("missing-classification")),
            Some("invalid-period") => return Ok(Outcome::Failed("invalid-period")),
            Some(_) => return Ok(Outcome::Failed("overlapping-classifications")),
            None => {}
        }
        // All source rows participate in the ordinal, even those refused. A separate namespace
        // keeps these IDs disjoint from normal numeric sequences and installed demo data.
        let id = Value::string(format!("JAVA_PCA_{n}"));
        let mut row = project_columns(source);
        row.insert("partyClassificationApplId".into(), id.clone());
        Ok(Outcome::Write { key: vec![id], row })
    }
}
