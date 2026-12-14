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

//! Closed migration rehearsal for the disposable Java dataset. No general grant or account loader.
//! The operator reserves the numeric import interval on *each* clean target before opening it.

use super::{java_secret, source::Table, Journal, Mapper, Mapping, Outcome, Set};
use moqui_core::entity::{audit_identity, crypto::CryptConfig, EntityFacade};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

const MEMBER: &str = "moqui.security.UserGroupMember";
const PERMISSION: &str = "moqui.security.UserGroupPermission";
const LOGIN: &str = "moqui.security.UserLoginHistory";
const FACTOR: &str = "moqui.security.UserAuthcFactor";
const AUDIT: &str = "moqui.entity.EntityAuditLog";

struct Proof<'a> {
    facade: &'a EntityFacade,
    crypt: CryptConfig,
    next_login: Option<i64>,
}

pub fn prepare<'a>(
    snapshot: &str,
    facade: &'a EntityFacade,
    crypt: Option<CryptConfig>,
) -> Result<(Set, impl Mapper + 'a), Error> {
    let crypt = crypt.ok_or_else(|| Error::new("The Java rehearsal needs a private source encryption key"))?;
    let map = |table: &str, entity: &str, fields: &str, key_parts: usize| {
        let columns: Vec<_> = fields.split_whitespace().map(String::from).collect();
        Mapping {
            name: table.into(),
            entity: entity.into(),
            role: "primary".into(),
            table: Table {
                name: table.into(),
                schema: "public".into(),
                key: columns[..key_parts].to_vec(),
                columns,
            },
        }
    };
    let mappings=vec![
        map("user_group_member",MEMBER,"user_group_id user_id from_date thru_date last_updated_stamp",3),
        map("user_group_permission",PERMISSION,"user_group_id user_permission_id from_date thru_date last_updated_stamp",3),
        map("entity_audit_log",AUDIT,"audit_history_seq_id changed_entity_name changed_field_name pk_primary_value pk_secondary_value pk_rest_combined_value old_value_text new_value_text changed_date last_updated_stamp",1),
        map("user_authc_factor",FACTOR,"factor_id user_id factor_type_enum_id from_date thru_date factor_option needs_validation last_updated_stamp",1),
        // Never request access to password_used, even for the rehearsal.
        map("user_login_history",LOGIN,"user_id from_date thru_date visit_id successful_login last_updated_stamp",2),
    ];
    let set = Set {
        snapshot: snapshot.into(),
        revision: "java-proof-1".into(),
        mappings,
    };
    Ok((
        set,
        Proof {
            facade,
            crypt,
            next_login: None,
        },
    ))
}

pub(super) fn project_columns(source: &ValueMap) -> ValueMap {
    source
        .iter()
        .map(|(name, value)| {
            let mut upper = false;
            let name = name
                .chars()
                .filter_map(|c| {
                    if c == '_' {
                        upper = true;
                        None
                    } else if std::mem::take(&mut upper) {
                        Some(c.to_ascii_uppercase())
                    } else {
                        Some(c)
                    }
                })
                .collect();
            (name, value.clone())
        })
        .collect()
}

fn write(mut row: ValueMap, field: &str, id: Value) -> Outcome {
    row.insert(field.into(), id.clone());
    Outcome::Write { key: vec![id], row }
}

impl Mapper for Proof<'_> {
    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        assigned: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        let text = |name: &str| source.get(name).and_then(Value::as_str).unwrap_or("");
        let mut row = project_columns(source);
        let excluded = Outcome::Excluded("outside-rehearsal");
        if m.entity != AUDIT && !matches!(source["from_date"], Value::Timestamp(_)) {
            return Ok(Outcome::Failed("missing-start"));
        }
        Ok(match m.entity.as_str() {
            MEMBER if text("user_group_id") == "ProofGroup" && text("user_id") == "ProofExternal" => {
                let Value::Timestamp(from) = source["from_date"] else {
                    unreachable!()
                };
                let id = match from.as_nanosecond() {
                    1_577_836_800_000_000_000 => "900001",
                    4_102_444_800_000_000_000 => "900002",
                    _ => return Ok(Outcome::Failed("unexpected-period")),
                };
                write(row, "userGroupMemberId", Value::string(id))
            }
            PERMISSION if text("user_group_id") == "ADMIN" && text("user_permission_id") == "ADMIN_PASSWORD" => {
                // Verify both start and custom end. Never change an installed grant during reconciliation.
                let seed = self
                    .facade
                    .find(PERMISSION)?
                    .use_cache(false)
                    .eq("userGroupPermissionId", Value::string("SEED_UGP_0020"))
                    .one()?;
                if seed.is_some_and(|r| {
                    ["userGroupId", "userPermissionId", "fromDate", "thruDate"]
                        .iter()
                        .all(|&name| r.get(name).unwrap_or(&Value::Null) == &row[name])
                }) {
                    Outcome::Reconciled(vec![Value::string("SEED_UGP_0020")])
                } else {
                    Outcome::Failed("conflicting-seed-override")
                }
            }
            PERMISSION if text("user_group_id") == "ProofGroup" && text("user_permission_id") == "PROOF_READ" => {
                if !matches!(source["from_date"],Value::Timestamp(t) if t.as_nanosecond()==1_577_836_800_000_000_000) {
                    return Ok(Outcome::Failed("unexpected-period"));
                }
                write(row, "userGroupPermissionId", Value::string("900003"))
            }
            AUDIT if matches!(text("audit_history_seq_id"), "ProofChange" | "ProofDeleted") => {
                self.audit(row, journal)?
            }
            FACTOR if text("factor_id") == "ProofFactor" && text("user_id") == "ProofExternal" => {
                let Ok(Value::String(plain)) = java_secret(&row["factorOption"], &self.crypt, &[]) else {
                    return Ok(Outcome::Failed("source-decryption"));
                };
                row.insert("factorOption".into(), Value::String(plain));
                write(row, "factorId", Value::string("MigratedFactor"))
            }
            LOGIN if text("user_id") == "ProofExternal" => {
                let id = if let Some([saved]) = assigned {
                    saved.clone()
                } else {
                    // This set reserves 1000000..=1999999, before ordinary allocation, on both targets.
                    if self.next_login.is_none() {
                        let n: i64 = journal
                            .conn
                            .query_row("SELECT count(*) FROM etl_key_map WHERE mapping=?1", [&m.name], |r| {
                                r.get(0)
                            })
                            .map_err(super::journal::db)?;
                        self.next_login = Some(1_000_000 + n);
                    }
                    let id = self.next_login.unwrap();
                    if id > 1_999_999 {
                        return Err(Error::new("Reserved login range exhausted"));
                    }
                    self.next_login = Some(id + 1);
                    Value::string(id.to_string())
                };
                write(row, "userLoginHistoryId", id)
            }
            _ => excluded,
        })
    }
}

impl Proof<'_> {
    fn audit(&self, mut row: ValueMap, journal: &Journal) -> Result<Outcome, Error> {
        let deleted = row["auditHistorySeqId"].as_str() == Some("ProofDeleted");
        let user = if deleted { "FormerUser" } else { "ProofExternal" };
        if row["changedEntityName"].as_str() != Some(MEMBER)
            || row["changedFieldName"].as_str() != Some("thruDate")
            || row["pkPrimaryValue"].as_str() != Some("ProofGroup")
            || row["pkSecondaryValue"].as_str() != Some(user)
            || row["pkRestCombinedValue"].as_str() != Some("fromDate:'1577836800000'")
        {
            return Ok(Outcome::Failed("invalid-legacy-subject"));
        }
        let fields = row.iter().map(|(name, v)| (name.as_str().into(), v.clone())).collect();
        row.insert(
            "originalKeyJson".into(),
            Value::string(audit_identity::original_key_json(&fields)?),
        );
        let business = serde_json::json!({"format":"business-v1","fields":{
            "userGroupId":"ProofGroup","userId":user,"fromDate":"1577836800000"}});
        row.insert("businessIdentityJson".into(), Value::string(business.to_string()));
        let subject = if deleted {
            // Explicit tombstone identity. No active grant is invented for this deleted subject.
            Value::string("RetiredProofMember")
        } else {
            let key = vec![
                row["pkPrimaryValue"].clone(),
                row["pkSecondaryValue"].clone(),
                Value::Timestamp(jiff::Timestamp::from_millisecond(1_577_836_800_000).unwrap()),
            ];
            let Some(parent) = journal.resolve("user_group_member", &key)? else {
                return Ok(Outcome::Blocked {
                    mapping: "user_group_member".into(),
                    key,
                });
            };
            parent[0].clone()
        };
        row.insert("pkPrimaryValue".into(), subject);
        row.insert("pkRestCombinedValue".into(), Value::string("ProofGroup"));
        let id = row["auditHistorySeqId"].clone();
        Ok(write(row, "auditHistorySeqId", id))
    }
}

/// Check the seed reservations even when the map originated on another target.
pub fn check_reservations(facade: &EntityFacade) -> Result<(), Error> {
    for (entity, minimum) in [(MEMBER, 900_010), (PERMISSION, 900_010), (LOGIN, 2_000_000)] {
        let saved = facade
            .find("moqui.entity.SequenceValueItem")?
            .use_cache(false)
            .eq("seqName", Value::string(entity))
            .one()?;
        if saved
            .as_ref()
            .and_then(|r| r.get("seqNum"))
            .and_then(|v| moqui_lib::object::to_plain_string(v).parse::<i64>().ok())
            .is_none_or(|n| n < minimum)
        {
            return Err(Error::new(format!("Missing reserved range for {entity}")));
        }
    }
    Ok(())
}

/// Verify decryption through the ordinary field reader with the new primary key. Check that the
/// first normal allocation on the target follows the import and all reserved seed ranges.
pub fn verify(facade: &EntityFacade) -> Result<(), Error> {
    let row = facade
        .find(FACTOR)?
        .use_cache(false)
        .eq("factorId", Value::string("MigratedFactor"))
        .one()?;
    if row.as_ref().and_then(|r| r.get("factorOption")).and_then(Value::as_str) != Some("snapshot@example.invalid") {
        return Err(Error::new("Rehearsal factor did not decrypt under the new identity"));
    }
    for (entity, minimum) in [(MEMBER, 900_010), (PERMISSION, 900_010), (LOGIN, 2_000_000)] {
        let id = moqui_core::entity::sequenced_id_primary(facade, entity, None, None)?;
        if id.parse::<i64>().ok().is_none_or(|n| n <= minimum) {
            return Err(Error::new(format!(
                "Allocation collided with reserved ids for {entity}"
            )));
        }
        println!("verified {entity} next={id}");
    }
    Ok(())
}
