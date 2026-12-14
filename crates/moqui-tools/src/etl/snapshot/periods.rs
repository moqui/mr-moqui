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

//! Legacy periods whose business match is the original key without from_date.
//! Check the complete schedule before writing. A collision holds both rows for review.

use super::{
    journal::{db, encode},
    proof::project_columns,
    source::{SnapshotSource, Table},
    Journal, Mapper, Mapping, Outcome, Set,
};
use moqui_lib::{
    codec::hex_encode,
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::params;
use sha2::{Digest, Sha256};

struct Link {
    entity: &'static str,
    table: &'static str,
    scope: &'static str,
    fields: &'static str,
}

struct Periods;

pub fn party_contacts(snapshot: &str) -> (Set, impl Mapper) {
    prepare(snapshot, "java-party-contacts-1", &[Link {
        entity: "mantle.party.contact.PartyContactMech",
        table: "party_contact_mech",
        scope: "party_id contact_mech_id contact_mech_purpose_id",
        fields: "extension comments allow_solicitation used_since used_until verify_code verify_code_date verify_code_attempts",
    }])
}

pub fn facilities(snapshot: &str) -> (Set, impl Mapper) {
    let links = [
        Link {
            entity: "mantle.facility.FacilityGroupMember",
            table: "facility_group_member",
            scope: "facility_id facility_group_id",
            fields: "sequence_num",
        },
        Link {
            entity: "mantle.facility.FacilityContactMech",
            table: "facility_contact_mech",
            scope: "facility_id contact_mech_id contact_mech_purpose_id",
            fields: "extension comments",
        },
        Link {
            entity: "mantle.facility.FacilityParty",
            table: "facility_party",
            scope: "facility_id party_id role_type_id",
            fields: "",
        },
    ];
    prepare(snapshot, "java-facility-links-1", &links)
}

fn prepare(snapshot: &str, revision: &str, links: &[Link]) -> (Set, Periods) {
    let mappings = links
        .iter()
        .map(|link| {
            let key: Vec<_> = link
                .scope
                .split_whitespace()
                .chain(["from_date"])
                .map(String::from)
                .collect();
            let columns = key
                .iter()
                .cloned()
                .chain(
                    ["thru_date", "last_updated_stamp"]
                        .into_iter()
                        .chain(link.fields.split_whitespace())
                        .map(String::from),
                )
                .collect();
            Mapping {
                name: link.table.into(),
                entity: link.entity.into(),
                role: "primary".into(),
                table: Table {
                    name: link.table.into(),
                    schema: "public".into(),
                    key,
                    columns,
                },
            }
        })
        .collect();
    (
        Set {
            snapshot: snapshot.into(),
            revision: revision.into(),
            mappings,
        },
        Periods,
    )
}

impl Mapper for Periods {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        let tx = journal.conn.transaction().map_err(db)?;
        tx.execute_batch(
            "
            DROP TABLE IF EXISTS temp.link_periods;
            CREATE TEMP TABLE link_periods (
                mapping TEXT, source_key TEXT, scope TEXT, start INTEGER, finish INTEGER,
                conflict INTEGER DEFAULT 0, PRIMARY KEY (mapping,source_key)
            );",
        )
        .map_err(db)?;
        for m in mappings {
            let mut insert = tx
                .prepare("INSERT INTO link_periods(mapping, source_key, scope, start, finish) VALUES (?,?,?,?,?)")
                .map_err(db)?;
            let mut cursor = None;
            loop {
                let page = source.page(&m.table, cursor.as_deref(), limit)?;
                let Some(last) = page.last() else { break };
                cursor = Some(m.table.key(last)?);
                for row in page {
                    let key = m.table.key(&row)?;
                    let (start, end) = match (&row["from_date"], &row["thru_date"]) {
                        (Value::Timestamp(a), Value::Timestamp(b)) if a <= b => {
                            (a.as_microsecond(), b.as_microsecond())
                        }
                        (Value::Timestamp(a), Value::Null) => (a.as_microsecond(), i64::MAX),
                        _ => continue,
                    };
                    let scope = &key[..key.len() - 1];
                    if !scope.iter().all(|v| v.as_str().is_some_and(|s| !s.trim().is_empty())) {
                        continue;
                    }
                    insert
                        .execute(params![m.name, encode(&key)?, encode(scope)?, start, end])
                        .map_err(db)?;
                }
            }
        }
        // An interval intersects an earlier one iff any earlier end exceeds its start.
        // The next start is sufficient in the opposite direction. Skip empty cancellations.
        tx.execute_batch(
            "
            WITH schedule AS (
                SELECT rowid AS ordinal, start, finish,
                       max(finish) OVER (w ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING) AS prior_end,
                       lead(start) OVER w AS next_start
                FROM link_periods WHERE start < finish
                WINDOW w AS (PARTITION BY mapping,scope ORDER BY start,rowid)
            )
            UPDATE link_periods SET conflict=1
            WHERE rowid IN (SELECT ordinal FROM schedule WHERE start < prior_end OR next_start < finish);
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
        use rusqlite::OptionalExtension;
        let key = encode(&mapping.table.key(source)?)?;
        let conflict: Option<bool> = journal
            .conn
            .prepare_cached("SELECT conflict FROM link_periods WHERE mapping=?1 AND source_key=?2")
            .map_err(db)?
            .query_row(params![mapping.name, key], |r| r.get(0))
            .optional()
            .map_err(db)?;
        match conflict {
            None => return Ok(Outcome::Failed("invalid-period")),
            Some(true) => return Ok(Outcome::Failed("overlapping-periods")),
            Some(false) => {}
        }
        // A Java address flag has no organization, marketing purpose, actor or grant time.
        // Retain refusals. Never turn an unverified grant into a permission for all organizations.
        if mapping.name == "party_contact_mech" {
            let flag = &source["allow_solicitation"];
            if !flag.is_null() && !matches!(flag.as_str(), Some("N" | "")) {
                return Ok(Outcome::Failed("review-contact-consent"));
            }
        }
        let digest = Sha256::new().chain_update(&mapping.name).chain_update(key).finalize();
        let id = Value::string(format!("JAVA_PD_{}", hex_encode(&digest[..16])));
        let mut row = project_columns(source);
        let short = mapping.entity.rsplit('.').next().unwrap_or_default();
        let field = format!("{}{}Id", short[..1].to_ascii_lowercase(), &short[1..]);
        row.insert(field, id.clone());
        Ok(Outcome::Write { key: vec![id], row })
    }
}
