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

//! Java grant periods and their audit subjects (Data-Model-Review K1, F6).
//! Index complete overlap chains before writing. The journal retains each original
//! interval and stamp even when several former keys resolve to one grant.

use super::{
    db, decode, encode, proof::project_columns, Journal, Mapper, Mapping, Outcome, Set, SnapshotSource, Table,
};
use jiff::Timestamp;
use moqui_core::entity::{audit_identity, EntityFacade};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};
use rusqlite::params;
use sha2::{Digest, Sha256};

const MEMBER: &str = "moqui.security.UserGroupMember";
const PERMISSION: &str = "moqui.security.UserGroupPermission";
const AUDIT: &str = "moqui.entity.EntityAuditLog";

struct Grants<'a>(&'a EntityFacade);

pub fn prepare<'a>(snapshot: &str, facade: &'a EntityFacade) -> (Set, impl Mapper + 'a) {
    let mapping = |name: &str, entity: &str, columns: &str, n: usize| {
        let columns: Vec<_> = columns.split_whitespace().map(String::from).collect();
        Mapping {
            name: name.into(),
            entity: entity.into(),
            role: "primary".into(),
            table: Table {
                schema: "public".into(),
                name: name.into(),
                key: columns[..n].to_vec(),
                columns,
            },
        }
    };
    let mappings = vec![
        mapping("user_group_member", MEMBER, "user_group_id user_id from_date thru_date last_updated_stamp", 3),
        mapping("user_group_permission", PERMISSION, "user_group_id user_permission_id from_date thru_date last_updated_stamp", 3),
        mapping("entity_audit_log", AUDIT, "audit_history_seq_id changed_entity_name changed_field_name pk_primary_value pk_secondary_value pk_rest_combined_value old_value_text new_value_text change_reason changed_date changed_by_user_id changed_in_visit_id artifact_stack last_updated_stamp", 1),
    ];
    (
        Set {
            snapshot: snapshot.into(),
            revision: "java-grants-1".into(),
            mappings,
        },
        Grants(facade),
    )
}

fn grant_fields(entity: &str) -> (&'static str, &'static str) {
    if entity == MEMBER {
        ("userId", "userGroupMemberId")
    } else {
        ("userPermissionId", "userGroupPermissionId")
    }
}

// A separate namespace from numeric sequences and installed seeds. Hash the typed
// key, including the entity, so both targets agree independently of page size.
fn identity(prefix: &str, entity: &str, key: &str) -> Value {
    let hash = Sha256::digest(format!("{entity}\0{key}").as_bytes());
    Value::string(format!("{prefix}{:.36}", moqui_lib::codec::hex_encode(&hash)))
}

fn stamp(v: &Value) -> Option<Timestamp> {
    if let Value::Timestamp(t) = v {
        Some(*t)
    } else {
        None
    }
}

struct Chain {
    scope: [Value; 2],
    first: String,
    end: Option<Timestamp>,
}

fn index_periods(
    m: &Mapping,
    source: &mut dyn SnapshotSource,
    tx: &rusqlite::Transaction<'_>,
    limit: usize,
) -> Result<(), Error> {
    // Unknown grant columns could change entitlement. Never silently drop an extension.
    let actual = source.table(&m.table.schema, &m.table.name, &[], &m.table.key)?;
    if actual.columns.len() != m.table.columns.len() || actual.columns.iter().any(|c| !m.table.columns.contains(c)) {
        return Err(Error::new(format!("Unmapped grant attributes on {}", m.name)));
    }
    let mut cursor = None;
    let mut chain: Option<Chain> = None;
    let mut insert = tx
        .prepare("INSERT INTO grant_source(mapping,source_key,canonical,original_end,source_stamp,audit_key,combined_end) VALUES(?,?,?,?,?,?,?)")
        .map_err(db)?;
    let mut update = tx
        .prepare("UPDATE grant_source SET combined_end=? WHERE mapping=? AND source_key=?")
        .map_err(db)?;
    loop {
        let rows = source.page(&m.table, cursor.as_deref(), limit)?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            let key = m.table.key(&row)?;
            let original = encode(&key)?;
            let scope = [key[0].clone(), key[1].clone()];
            let start = stamp(&key[2]);
            cursor = Some(key);
            let end = stamp(&row["thru_date"]);
            let updated = stamp(&row["last_updated_stamp"]);
            // Java serializes Timestamp.getTime() in the audit key. Keep the precise
            // source key as well, since several starts may share one millisecond.
            let audit_key = start
                .map(|t| {
                    let millis = i64::try_from(t.as_nanosecond().div_euclid(1_000_000))
                        .map_err(|_| Error::new("Invalid grant date"))?;
                    encode(&[scope[0].clone(), scope[1].clone(), Value::I64(millis)])
                })
                .transpose()?;
            let valid = start.is_some_and(|s| end.is_none_or(|e| e >= s))
                && (row["thru_date"].is_null() || end.is_some())
                && scope.iter().all(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()));
            let mut canonical = None;
            if valid && start == end {
                // An immediate cancellation has its own identity and does not split a live chain.
                canonical = Some(original.as_str());
            } else if valid {
                let current = match &mut chain {
                    Some(c) if c.scope == scope && c.end.is_none_or(|e| start < Some(e)) => {
                        c.end = match (c.end, end) {
                            (Some(a), Some(b)) => Some(a.max(b)),
                            _ => None,
                        };
                        update
                            .execute(params![c.end.map(|t| t.to_string()), m.name, c.first])
                            .map_err(db)?;
                        c
                    }
                    _ => chain.insert(Chain {
                        scope,
                        first: original.clone(),
                        end,
                    }),
                };
                canonical = Some(current.first.as_str());
            }
            insert
                .execute(params![
                    m.name,
                    original,
                    canonical,
                    end.map(|t| t.to_string()),
                    updated.map(|t| t.to_string()),
                    audit_key,
                    end.map(|t| t.to_string())
                ])
                .map_err(db)?;
        }
    }
    Ok(())
}

impl Mapper for Grants<'_> {
    fn preflight(
        &mut self,
        mappings: &[Mapping],
        source: &mut dyn SnapshotSource,
        journal: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        let tx = journal.conn.transaction().map_err(db)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS grant_source (
                mapping TEXT NOT NULL, source_key TEXT NOT NULL, canonical TEXT,
                original_end TEXT, source_stamp TEXT, audit_key TEXT, combined_end TEXT,
                PRIMARY KEY(mapping,source_key)) WITHOUT ROWID;
            CREATE INDEX IF NOT EXISTS grant_audit_lookup ON grant_source(mapping,audit_key);
            DELETE FROM grant_source;",
        )
        .map_err(db)?;
        for m in mappings {
            if m.entity != AUDIT {
                index_periods(m, source, &tx, limit)?;
            }
        }
        tx.commit().map_err(db)
    }

    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let mut row = project_columns(source);
        if m.entity == AUDIT {
            return audit(row, journal);
        }
        let key = encode(&m.table.key(source)?)?;
        let (canonical, combined): (Option<String>, Option<String>) = journal
            .conn
            .query_row(
                "SELECT canonical,combined_end FROM grant_source WHERE mapping=? AND source_key=?",
                params![m.name, key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(db)?;
        let Some(first) = canonical else {
            return Ok(Outcome::Failed("invalid-grant-period"));
        };
        if first != key {
            return Ok(Outcome::Blocked {
                mapping: m.name.clone(),
                key: decode(&first)?,
            });
        }
        let end = combined
            .map(|s| {
                s.parse::<Timestamp>()
                    .map(Value::Timestamp)
                    .map_err(|_| Error::new("Invalid grant journal bound"))
            })
            .transpose()?
            .unwrap_or(Value::Null);
        row.insert("thruDate".into(), end);
        let (subject, field) = grant_fields(&m.entity);
        let id = identity("JG", &m.entity, &key);
        let installed = self
            .0
            .find(&m.entity)?
            .use_cache(false)
            .eq("userGroupId", row["userGroupId"].clone())
            .eq(subject, row[subject].clone())
            .list()?;
        let mut seed = None;
        for saved in installed.iter() {
            let Some(saved_id) = saved.get(field) else {
                return Ok(Outcome::Failed("missing-grant-id"));
            };
            if saved_id == &id && assigned == Some(std::slice::from_ref(&id)) {
                // A pending replay must be verified by the writer, including its source stamp.
                continue;
            }
            let from = saved.get("fromDate").unwrap_or(&Value::Null);
            let thru = saved.get("thruDate").unwrap_or(&Value::Null);
            if from == &row["fromDate"] && thru == &row["thruDate"] && seed.is_none() && saved_id != &id {
                seed = Some(saved_id.clone());
            } else if from == &row["fromDate"] || !disjoint(from, thru, &row["fromDate"], &row["thruDate"]) {
                return Ok(Outcome::Failed("conflicting-seed-override"));
            }
        }
        if let Some(seed) = seed {
            return Ok(Outcome::Reconciled(vec![seed]));
        }
        if assigned.is_some_and(|a| a != std::slice::from_ref(&id)) {
            return Ok(Outcome::Failed("missing-seed-override"));
        }
        row.insert(field.into(), id.clone());
        Ok(Outcome::Write { key: vec![id], row })
    }

    fn finish(&mut self, m: &Mapping, j: &mut Journal) -> Result<(), Error> {
        if m.entity == AUDIT {
            return Ok(());
        }
        // An alias is successful only on targets where its survivor committed. This also
        // covers retries ordered by journal key instead of source time.
        let tx = j.conn.transaction().map_err(db)?;
        let args = params![m.name, j.target];
        tx.execute(
            "INSERT OR IGNORE INTO etl_key_map
            SELECT g.mapping,g.source_key,k.target_key FROM grant_source g
            JOIN etl_key_map k ON k.mapping=g.mapping AND k.source_key=g.canonical
            JOIN outcome o ON o.mapping=g.mapping AND o.source_key=g.canonical
            WHERE g.mapping=?1 AND g.source_key<>g.canonical AND o.target=?2 AND o.state='written'",
            args,
        )
        .map_err(db)?;
        tx.execute(
            "UPDATE outcome SET state='written',reason=NULL
            WHERE mapping=?1 AND target=?2 AND state='blocked' AND source_key IN (
                SELECT g.source_key FROM grant_source g
                JOIN outcome o ON o.mapping=g.mapping AND o.source_key=g.canonical
                JOIN etl_key_map k ON k.mapping=g.mapping AND k.source_key=g.canonical
                JOIN etl_key_map a ON a.mapping=g.mapping AND a.source_key=g.source_key AND a.target_key=k.target_key
                WHERE g.mapping=?1 AND g.source_key<>g.canonical AND o.target=?2 AND o.state='written')",
            args,
        )
        .map_err(db)?;
        tx.commit().map_err(db)
    }
}

pub(super) fn disjoint(a: &Value, b: &Value, c: &Value, d: &Value) -> bool {
    a == b
        || c == d
        || stamp(b).zip(stamp(c)).is_some_and(|(end, start)| end <= start)
        || stamp(d).zip(stamp(a)).is_some_and(|(end, start)| end <= start)
}

fn audit(mut row: ValueMap, j: &Journal) -> Result<Outcome, Error> {
    let (entity, mapping) = match row["changedEntityName"].as_str() {
        Some(MEMBER) => (MEMBER, "user_group_member"),
        Some(PERMISSION) => (PERMISSION, "user_group_permission"),
        _ => return Ok(Outcome::Excluded("outside-grant-audit")),
    };
    let Some(millis) = row["pkRestCombinedValue"]
        .as_str()
        .and_then(|s| s.strip_prefix("fromDate:'"))
        .and_then(|s| s.strip_suffix('\''))
        .and_then(|s| s.parse::<i64>().ok())
    else {
        return Ok(Outcome::Failed("invalid-grant-audit-start"));
    };
    let Ok(start) = Timestamp::from_millisecond(millis) else {
        return Ok(Outcome::Failed("invalid-grant-audit-start"));
    };
    let (Some(group), Some(subject)) = (row["pkPrimaryValue"].as_str(), row["pkSecondaryValue"].as_str()) else {
        return Ok(Outcome::Failed("invalid-grant-audit-scope"));
    };
    if group.trim().is_empty() || subject.trim().is_empty() {
        return Ok(Outcome::Failed("invalid-grant-audit-scope"));
    }
    let key = vec![Value::string(group), Value::string(subject), Value::Timestamp(start)];
    let audit_key = encode(&[key[0].clone(), key[1].clone(), Value::I64(millis)])?;
    let mut query = j
        .conn
        .prepare_cached("SELECT source_key FROM grant_source WHERE mapping=? AND audit_key=? LIMIT 2")
        .map_err(db)?;
    let matches = query
        .query_map(params![mapping, audit_key], |r| r.get::<_, String>(0))
        .map_err(db)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db)?;
    let id = match matches.as_slice() {
        [] => identity("JH", entity, &encode(&key)?),
        [exact] => {
            let source_key = decode(exact)?;
            let Some(parent) = j.resolve(mapping, &source_key)? else {
                return Ok(Outcome::Blocked {
                    mapping: mapping.into(),
                    key: source_key,
                });
            };
            parent[0].clone()
        }
        _ => return Ok(Outcome::Failed("ambiguous-grant-audit-start")),
    };
    let fields = row.iter().map(|(name, v)| (name.as_str().into(), v.clone())).collect();
    let business = serde_json::json!({"format":"business-v1","fields":{
        "userGroupId":group,(grant_fields(entity).0):subject,"fromDate":millis.to_string()}});
    row.insert(
        "originalKeyJson".into(),
        Value::string(audit_identity::original_key_json(&fields)?),
    );
    row.insert("businessIdentityJson".into(), Value::string(business.to_string()));
    row.insert("pkPrimaryValue".into(), id);
    row.insert("pkRestCombinedValue".into(), key[0].clone());
    let audit_id = identity("JA", AUDIT, &encode(&[row["auditHistorySeqId"].clone()])?);
    row.insert("auditHistorySeqId".into(), audit_id.clone());
    Ok(Outcome::Write {
        key: vec![audit_id],
        row,
    })
}
