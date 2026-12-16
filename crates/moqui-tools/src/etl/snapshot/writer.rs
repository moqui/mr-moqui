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

//! The offline target uses ordinary entity authorization, encryption and foreign keys.
//! Only product mappings can invoke it. No switches on regular ETL services change.

use moqui_core::context::ExecutionContext;
use moqui_core::entity::{crypto, field_rw, EntityFacade, EntityValue, WriteSwitches};
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::error::Error;
use moqui_lib::object::{Value, ValueMap};

use super::{preferences::COUNTERS, sequences::SEQUENCE, shared::number, Mapping, Target, Write};

/// A mapping field explicitly marked as encrypted must decrypt. Returning an error lets the mapping
/// quarantine just this row. Never pass undeciphered data to the target encryption layer.
pub fn java_secret(
    value: &Value,
    config: &crypto::CryptConfig,
    alternates: &[crypto::CryptConfig],
) -> Result<Value, Error> {
    match value {
        Value::Null => Ok(Value::Null),
        Value::String(stored) => crypto::decrypt_with_alts(stored, config, alternates).map(Value::string),
        _ => Err(Error::new("Invalid Java encrypted field type")),
    }
}

/// Unlike a regular field, an audit copy is sealed using the mapped subject, field, audit id and side.
pub fn audit_secret(
    facade: &EntityFacade,
    row: &ValueMap,
    side: field_rw::AuditSide,
    plain: &str,
) -> Result<String, Error> {
    let text = |key: &str| {
        row.get(key)
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty())
            .ok_or_else(|| Error::new(format!("Missing audit binding {key}")))
    };
    let entity = text("changedEntityName")?;
    let field = text("changedFieldName")?;
    let id = text("auditHistorySeqId")?;
    let sealed = field_rw::seal_audit_copy(facade, entity, field, id, side, plain)?;
    if field_rw::open_audit_copy(facade, entity, field, id, side, &[], &sealed)? != plain {
        return Err(Error::new("Audit copy did not round-trip under the new key"));
    }
    Ok(sealed)
}

// Audit ciphertext is randomized. Compare authenticated plaintext for a replay, never the nonce.
fn same_copy(
    facade: &EntityFacade,
    row: &ValueMap,
    field: &str,
    saved: &Value,
    expected: &Value,
) -> Result<bool, Error> {
    let side = match field {
        "oldValueText" => field_rw::AuditSide::Old,
        "newValueText" => field_rw::AuditSide::New,
        _ => return Ok(false),
    };
    let text = |key: &str| {
        row.get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| Error::new("Missing audit binding"))
    };
    let open = |v: &Value| {
        field_rw::open_audit_copy(
            facade,
            text("changedEntityName")?,
            text("changedFieldName")?,
            text("auditHistorySeqId")?,
            side,
            &[],
            v.as_str().ok_or_else(|| Error::new("Invalid audit copy"))?,
        )
    };
    Ok(open(saved)? == open(expected)?)
}

pub struct EntityTarget<'a> {
    pub facade: &'a EntityFacade,
}

impl Target for EntityTarget<'_> {
    fn write(&mut self, m: &Mapping, rows: &[Write]) -> Result<(), Error> {
        let facade = self.facade;
        let _authz = ExecutionContext::with_current(ExecutionContext::require_authz)
            .ok_or_else(|| Error::new("Snapshot import requires an authenticated execution context"))?;
        if moqui_core::user::current_user_id()?.is_none() || facade.sim_active() {
            return Err(Error::new("A named import operator on a clean target is required"));
        }
        let _scope = WriteSwitches {
            disable_entity_eca: true,
            disable_audit_log: true,
            disable_data_feed: true,
            preserve_source_stamps: true,
            ..Default::default()
        }
        .enter();
        let (keys, stamps) = facade.with_entity(&m.entity, |def, _, _| {
            if def.is_view || def.runtime || def.rebuilt {
                return Err(Error::new(
                    "A view, runtime or rebuilt table cannot receive historical rows",
                ));
            }
            let keys = def.pk_field_names().into_iter().map(str::to_owned).collect::<Vec<_>>();
            let stamps = def
                .fields
                .iter()
                .filter(|field| field.is_creation_stamp() || field.name == "lastUpdatedStamp")
                .map(|field| field.name.clone())
                .collect::<Vec<_>>();
            if def.fields.iter().any(|field| {
                field.encrypt
                    && rows
                        .iter()
                        .any(|row| row.row.get(&field.name).is_some_and(|v| !v.is_null()))
            }) && facade.field_keys()?.is_none()
            {
                return Err(Error::new("Target field encryption is required"));
            }
            for input in rows {
                if input.key.len() != keys.len()
                    || keys.iter().zip(&input.key).any(|(k, v)| input.row.get(k) != Some(v))
                    || input.row.keys().any(|k| !def.has_field(k))
                {
                    return Err(Error::new("Snapshot row does not match target definition or identity"));
                }
            }
            Ok((keys, stamps))
        })?;
        let tx = facade.transactions_for(&m.entity)?;
        tx.run(TransactionAttribute::ForceNew, None, || {
            let mut inserts = Vec::with_capacity(rows.len());
            for input in rows {
                let mut row = facade.make_value(&m.entity)?;
                for field in &stamps {
                    row.set(field, Value::Null);
                }
                for (field, value) in &input.row {
                    row.set(field, value.clone());
                }
                // Only fill forward references between rows already written by this journal.
                let links: &[&str] = match (m.name.as_str(), m.entity.as_str()) {
                    ("acctg_trans_links", "mantle.ledger.transaction.AcctgTrans") => {
                        &["reversedByAcctgTransId", "reverseOfAcctgTransId"]
                    }
                    ("communication_event_links", "mantle.party.communication.CommunicationEvent") => {
                        &["parentCommEventId", "rootCommEventId"]
                    }
                    ("shipment_links", "mantle.shipment.Shipment") => {
                        &["shipWorkEffortId", "receiveWorkEffortId", "assemblyWorkEffortId"]
                    }
                    _ => &[],
                };
                let link = !links.is_empty();
                // A sequence is only ever raised: the target can have given out ids of its own.
                let raise = m.entity == SEQUENCE;
                // an organization's document counters are raised to Java's, as a sequence is, never lowered
                let counters: &[&str] = if m.name == COUNTERS {
                    &["invoiceLastNumber", "orderLastNumber", "invoiceLastRestartDate"]
                } else {
                    &[]
                };
                if !counters.is_empty() {
                    let mut lookup = facade.find(&m.entity)?.use_cache(false).for_update(true);
                    for (name, value) in keys.iter().zip(&input.key) {
                        lookup = lookup.eq(name, value.clone());
                    }
                    let mut existing = lookup
                        .one()?
                        .ok_or_else(|| Error::new("Original row missing while raising its counters"))?;
                    let mut changed = false;
                    for field in counters {
                        let given = row.get(field).cloned().unwrap_or(Value::Null);
                        let saved = existing.get(field).cloned().unwrap_or(Value::Null);
                        let higher = match (&saved, &given) {
                            (_, Value::Null) => false,
                            (Value::Null, _) => true,
                            (Value::Timestamp(a), Value::Timestamp(b)) => b > a,
                            (a, b) => number(b) > number(a),
                        };
                        if higher {
                            existing.set(*field, given);
                            changed = true;
                        }
                    }
                    if changed {
                        existing.update(facade)?;
                    }
                    continue;
                }
                if link || raise || input.replay {
                    let mut lookup = facade.find(&m.entity)?.use_cache(false).for_update(true);
                    for (name, value) in keys.iter().zip(&input.key) {
                        lookup = lookup.eq(name, value.clone());
                    }
                    if let Some(mut existing) = lookup.one()? {
                        if raise {
                            let last = |row: &EntityValue| row.get("seqNum").and_then(number);
                            if last(&existing) < last(&row) {
                                existing.set("seqNum", row.get("seqNum").cloned().unwrap_or(Value::Null));
                                existing.update(facade)?;
                            }
                            continue;
                        }
                        let mut changed = false;
                        // Compared as the insert stored them: converted to the fields' types, a number by value.
                        for key in facade.fields_unlike_stored(&m.entity, row.fields(), &existing)? {
                            let saved = existing.get(&key).unwrap_or(&Value::Null);
                            let given = row.get(&key).unwrap_or(&Value::Null);
                            if link && links.contains(&key.as_ref()) && saved.is_null() && !given.is_null() {
                                existing.set(key, given.clone());
                                changed = true;
                                continue;
                            }
                            if !(m.entity == "moqui.entity.EntityAuditLog"
                                && same_copy(facade, &input.row, &key, saved, given)?)
                            {
                                return Err(Error::new("An interrupted write conflicts with the target row"));
                            }
                        }
                        if changed {
                            // the link completes the original insert, so the row keeps its source stamp
                            let _link = WriteSwitches {
                                keep_update_stamps: true,
                                ..Default::default()
                            }
                            .enter();
                            existing.update(facade)?;
                        }
                        continue;
                    }
                    if link {
                        return Err(Error::new("Original row missing during reference linking"));
                    }
                }
                inserts.push(row);
            }
            facade.create_values(&m.entity, inserts)?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use field_rw::AuditSide;

    #[test]
    fn encrypted_audit_replay_checks_the_mapped_identity_and_never_writes_plaintext() {
        let facade = moqui_core::testing::open();
        let mut row: ValueMap = [
            (
                "changedEntityName".to_owned(),
                Value::string("moqui.database.DatabaseConnection"),
            ),
            ("changedFieldName".to_owned(), Value::string("password")),
            ("auditHistorySeqId".to_owned(), Value::string("mapped")),
        ]
        .into_iter()
        .collect();
        assert!(audit_secret(&facade, &row, AuditSide::New, "private").is_err());
        let config = || crypto::CryptConfig {
            pass: "isolated-snapshot-test".into(),
            salt: "20201202".into(),
            iterations: 10,
            algorithm: "PBEWithHmacSHA256AndAES_128".into(),
        };
        facade.set_crypt(config(), Vec::new());
        let java = crypto::encrypt("private", &config()).unwrap();
        let plain = java_secret(&Value::string(java), &config(), &[]).unwrap();
        assert!(java_secret(&Value::string("broken"), &config(), &[]).is_err());
        let seal = || Value::string(audit_secret(&facade, &row, AuditSide::New, plain.as_str().unwrap()).unwrap());
        let (a, b) = (seal(), seal());
        assert_ne!(a, plain);
        assert_ne!(a, b);
        assert!(same_copy(&facade, &row, "newValueText", &a, &b).unwrap());
        assert!(same_copy(&facade, &row, "oldValueText", &a, &b).is_err());
        row.insert("auditHistorySeqId".into(), Value::string("different"));
        assert!(same_copy(&facade, &row, "newValueText", &a, &b).is_err());
        assert!(audit_secret(&facade, &row, AuditSide::New, &"x".repeat(50000)).is_err());
    }
}
