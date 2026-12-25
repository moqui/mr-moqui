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

//! `org.moqui.admin.OperationServices.get#Keys` and `rotate#Key` (plans/archive/Sealed-Secrets.md §3.11, S14): the key
//! inventory for System › Security › Keys, and a rotation from there. The keyring's purposes with each version's
//! state, age and (for an encryption key) write count, warned of past the rotation policy (`seal@key-rotation-days`)
//! or well before the nonce limit; the other generated keys of the conf, which rotate by hand; and the external
//! credentials to change at their providers after a breach. Never a key or a secret's value.

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use serde_json::json;

use crate::context::conf_schema::{Secret, Unit, CATALOG};
use crate::context::ExecutionContext;
use crate::entity::EntityFacade;
use crate::seal::keyring::{self, Kind};
use crate::service::util::param_text;
use crate::transaction::TransactionAttribute;

/// A read needs one of these.
const VIEW_PERMISSIONS: [&str; 2] = ["ADMIN_OPERATION_VIEW", "ADMIN_OPERATION_MANAGE"];
/// A rotation needs this sealed permission, and a recent sign-in.
pub const ROTATE_PERMISSION: &str = "KEY_ROTATE";
/// A version of an encryption key past this many writes is warned of: a quarter of the nonce limit of a random
/// 96-bit nonce (about 2^32 values under one key, plans/archive/Sealed-Secrets.md §6).
pub const WRITE_WARNING: u64 = 1 << 30;
pub(super) const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, get_keys)?;
    rust_service!(map, rotate_key)?;
    Ok(())
}

fn require_any(permissions: &[&str]) -> Result<(), LibError> {
    if permissions
        .iter()
        .any(|permission| crate::user::has_permission(permission).unwrap_or(false))
    {
        Ok(())
    } else {
        Err(LibError::new(format!("{} is required", permissions[0])))
    }
}

pub(super) fn now_millis() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// `seal@key-rotation-days`: the age past which an active version is warned of; 0 warns of none.
pub(super) fn policy_days() -> i64 {
    crate::context::conf_env::setting("seal@key-rotation-days")
        .trim()
        .parse()
        .unwrap_or(365)
}

/// Each purpose of the keyring as the Keys screen shows it, from the rows [`keyring::inventory`] gives.
#[must_use]
pub fn purpose_report(rows: &[serde_json::Value], now: i64, policy_days: i64) -> Vec<serde_json::Value> {
    keyring::PURPOSES
        .iter()
        .map(|def| {
            let versions: Vec<&serde_json::Value> = rows
                .iter()
                .filter(|row| row["purpose"].as_str() == Some(def.name))
                .collect();
            let active = versions
                .iter()
                .filter(|row| row["state"].as_str() == Some(keyring::ACTIVE))
                .max_by_key(|row| row["generation"].as_u64().unwrap_or(0));
            let active_created = active.and_then(|row| row["createdMillis"].as_i64());
            let age_days = active_created.map(|created| (now - created).max(0) / DAY_MILLIS);
            let overdue = policy_days > 0 && age_days.is_some_and(|age| age >= policy_days);
            let encryption = def.kind == Kind::Encryption;
            let busiest = versions
                .iter()
                .map(|row| row["writeCount"].as_u64().unwrap_or(0))
                .max()
                .unwrap_or(0);
            let near_limit = encryption && busiest >= WRITE_WARNING;
            // of the version that is still written under: only this one's count is why to rotate
            let active_near_limit =
                encryption && active.is_some_and(|row| row["writeCount"].as_u64().unwrap_or(0) >= WRITE_WARNING);
            let mut warnings = Vec::new();
            if overdue {
                warnings.push(format!(
                    "The active version is {} days old, past the policy of {policy_days}",
                    age_days.unwrap_or(0)
                ));
            }
            if near_limit {
                warnings.push(format!(
                    "{busiest} values were sealed under one version: rotate it well before the nonce limit"
                ));
            }
            // a cluster's rotation waiting for its members (plans/archive/Sealed-Secrets.md §3.4)
            for pending in versions
                .iter()
                .filter(|row| row["state"].as_str() == Some(keyring::PENDING))
            {
                let waiting: Vec<&str> = pending["waitingFor"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(serde_json::Value::as_str)
                    .collect();
                warnings.push(format!(
                    "The rotation to {} is pending until every live member loaded it{}",
                    pending["keyId"].as_str().unwrap_or_default(),
                    if waiting.is_empty() {
                        String::new()
                    } else {
                        format!(" (waiting for {})", waiting.join(", "))
                    }
                ));
            }
            json!({
                "purpose": def.name,
                "protects": def.protects,
                "kind": if encryption { "encryption" } else { "signing" },
                "lifetimeDays": match def.kind {
                    Kind::Encryption => serde_json::Value::Null,
                    Kind::Signing { lifetime } => json!(lifetime.as_secs().div_ceil(24 * 60 * 60)),
                },
                "made": !versions.is_empty(),
                "activeKeyId": active.and_then(|row| row["keyId"].as_str()).unwrap_or_default(),
                "lastRotated": active.and_then(|row| row["createdDate"].as_str()).unwrap_or_default(),
                "ageDays": age_days,
                "overdue": overdue,
                "nearLimit": near_limit,
                "activeNearLimit": active_near_limit,
                "warning": warnings.join("; "),
                "versionList": versions.iter().map(|row| json!({
                    "keyId": row["keyId"],
                    "state": row["state"],
                    "generation": row["generation"],
                    "createdDate": row["createdDate"],
                    "verifyUntilMillis": row["verifyUntilMillis"],
                    "writeCount": if encryption { row["writeCount"].clone() } else { serde_json::Value::Null },
                })).collect::<Vec<_>>(),
            })
        })
        .collect()
}

/// The secret attributes of the conf schema of `kind`, as selectors (`element/child@attribute`), in schema order.
#[must_use]
pub fn conf_secrets(kind: Secret) -> Vec<String> {
    fn walk(units: &[Unit], prefix: &str, kind: Secret, out: &mut Vec<String>) {
        for unit in units {
            let path = if prefix.is_empty() {
                unit.name.to_string()
            } else {
                format!("{prefix}/{}", unit.name)
            };
            for (attr, class) in unit.secrets {
                if *class == kind {
                    out.push(format!("{path}@{attr}"));
                }
            }
            walk(unit.children, &path, kind, out);
        }
    }
    let mut out = Vec::new();
    walk(CATALOG, "", kind, &mut out);
    out
}

/// `get#Keys`: the keyring's purposes ([`purpose_report`]), whether this server has a keyring (`keyring`: false with no
/// seal, when the keys come from the conf), the conf's other generated keys (`generatedList`, rotated by hand), the
/// external credentials (`externalList`), the policy in days and whether the caller may rotate. Needs
/// ADMIN_OPERATION_VIEW.
fn get_keys(_parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Result<BTreeMap<String, Value>, LibError> {
    require_any(&VIEW_PERMISSIONS)?;
    let ring = keyring::ring();
    let rows = match &ring {
        Some(ring) => keyring::inventory(&ring.keeper, &ring.facade).map_err(|err| LibError::new(err.message()))?,
        None => {
            let _ = facade;
            Vec::new()
        }
    };
    let policy = policy_days();
    let purposes = purpose_report(&rows, now_millis(), policy);
    let keyring_ids: Vec<String> = keyring::PURPOSES.iter().map(|def| def.name.to_string()).collect();
    let out = json!({
        "keyring": ring.is_some(),
        "policyDays": policy,
        "purposeList": purposes,
        "generatedList": conf_secrets(Secret::Generated),
        "externalList": conf_secrets(Secret::Kept),
        "purposeNames": keyring_ids,
        "canRotate": crate::user::has_permission(ROTATE_PERMISSION).unwrap_or(false),
    });
    Ok(into_out(&out))
}

/// Whether an emergency rotation of `purpose` ends every session: of every key (`all`), or of the session key. An
/// emergency of another key alone (a bounce tag's, a field key's) leaves the sessions, which it does not sign.
#[must_use]
pub fn emergency_ends_sessions(purpose: &str) -> bool {
    purpose == "all" || purpose == keyring::SESSION
}

/// An audit row of a rotation, with no value: who rotated which purpose to which version, whether in an emergency, or
/// that it failed. Logged, not failed, when it cannot be written.
pub fn audit_rotation(facade: &EntityFacade, purpose: &str, summary: &str) {
    audit(facade, keyring::ENTITY, "rotation", purpose, summary);
}

/// An audit row of a command an operator ran on this server's seal, keys or stored secrets, with no value: `summary`
/// says which command, by whom and how it ended, on `subject`, a row of `entity` or the seal. Logged, not failed, when
/// it cannot be written.
pub fn audit_operator(facade: &EntityFacade, entity: &str, subject: &str, summary: &str) {
    audit(facade, entity, "operator", subject, summary);
}

fn audit(facade: &EntityFacade, entity: &str, field: &str, subject: &str, summary: &str) {
    const AUDIT_LOG: &str = "moqui.entity.EntityAuditLog";
    let written = facade.transactions_for(AUDIT_LOG).and_then(|tx| {
        tx.run(TransactionAttribute::ForceNew, None, || {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            let mut row = facade.make_value(AUDIT_LOG)?;
            row.set_sequenced_id_primary(facade)?;
            row.set("changedEntityName", Value::string(entity));
            row.set("changedFieldName", Value::string(field));
            row.set("pkPrimaryValue", Value::string(subject));
            row.set("newValueText", Value::string(summary));
            row.set("changedDate", Value::Timestamp(jiff::Timestamp::now()));
            if let Some(user_id) = crate::user::session::current_user_id().ok().flatten() {
                row.set("changedByUserId", Value::string(user_id));
            }
            row.create(facade)
        })
    });
    if let Err(err) = written {
        tracing::error!(
            subject,
            "the audit row of a change of the keys or the seal ({summary}) was not written: {err}"
        );
    }
}

/// The guard of a key rotation made outside the keyring, as a DKIM roll (plans/archive/Sealed-Secrets.md §3.11): the sealed
/// KEY_ROTATE and a sign-in in the last five minutes, as `rotate#Key` asks. A caller that disabled authorization (a
/// job, a setup service) answers for the rotation and passes. `Ok(false)` when a fresh sign-in is needed (the error
/// asking for it is added).
///
/// # Errors
///
/// The caller does not hold KEY_ROTATE.
pub fn rotation_allowed() -> Result<bool, LibError> {
    if ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false) {
        return Ok(true);
    }
    if !crate::user::has_permission(ROTATE_PERMISSION).unwrap_or(false) {
        return Err(LibError::new(format!("{ROTATE_PERMISSION} is required")));
    }
    Ok(crate::service::recent_auth::require_recent_auth())
}

/// `rotate#Key`: rotate `purpose` (or `all`, every purpose the keyring holds) as `moqui operator rotate` does; with
/// `emergency` the previous signing versions verify nothing from now on, every session ends, and `externalList` names
/// the credentials to change at their providers. Needs the sealed KEY_ROTATE and a sign-in in the last five minutes
/// (`reasonCode` `reauthRequired` when not); one audit row for each purpose rotated, with no value.
fn rotate_key(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    if !crate::user::has_permission(ROTATE_PERMISSION).unwrap_or(false) {
        return Err(LibError::new(format!("{ROTATE_PERMISSION} is required")));
    }
    if !crate::service::recent_auth::require_recent_auth() {
        return Ok(BTreeMap::from([(
            "reasonCode".to_string(),
            Value::string("reauthRequired"),
        )]));
    }
    let purpose = param_text(parameters, "purpose");
    let purpose = purpose.trim();
    if purpose.is_empty() {
        return Err(LibError::new("Name the key to rotate"));
    }
    let emergency = matches!(parameters.get("emergency"), Some(Value::Bool(true)))
        || param_text(parameters, "emergency").trim() == "true";
    let Some(ring) = keyring::ring() else {
        return Err(LibError::new(
            "This server has no keyring (no seal): its keys come from the conf and are rotated there",
        ));
    };
    let results: Vec<Result<keyring::Rotated, String>> = if purpose == "all" {
        keyring::rotate_all(&ring.keeper, &ring.facade, emergency).map_err(|err| LibError::new(err.message()))?
    } else {
        vec![keyring::rotate(&ring.keeper, &ring.facade, purpose, emergency).map_err(|err| err.message().to_string())]
    };
    let mut rotated = Vec::new();
    let mut failed = Vec::new();
    for result in results {
        match result {
            Ok(done) => {
                audit_rotation(
                    facade,
                    &done.purpose,
                    &format!(
                        "rotated to {}{}",
                        done.key_id,
                        if emergency { " in an emergency" } else { "" }
                    ),
                );
                rotated.push(json!({"purpose": done.purpose, "keyId": done.key_id,
                    "previous": done.previous, "rewrapStarted": done.rewrap_started}));
            }
            Err(message) => {
                audit_rotation(
                    facade,
                    purpose,
                    &format!(
                        "rotation failed{}: {message}",
                        if emergency { " in an emergency" } else { "" }
                    ),
                );
                failed.push(message);
            }
        }
    }
    let mut out = json!({"rotatedList": rotated, "failedList": failed});
    if emergency {
        out["externalList"] = json!(conf_secrets(Secret::Kept));
    }
    if emergency && emergency_ends_sessions(purpose) {
        if let Some(factory) = ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory())) {
            match crate::user::session::end_every_session(&factory, &ring.facade) {
                Ok(ended) => {
                    out["sessionsEnded"] = json!(ended.sessions);
                    out["accountsEnded"] = json!(ended.accounts);
                    out["accountsNotEnded"] = json!(ended.accounts_not_ended);
                }
                Err(err) => {
                    tracing::error!(error = %err, "the sessions were not ended after an emergency rotation");
                    out["sessionsNotEnded"] = json!(true);
                }
            }
        }
    }
    Ok(into_out(&out))
}

/// A JSON object as a service's out-parameters.
fn into_out(out: &serde_json::Value) -> BTreeMap<String, Value> {
    out.as_object()
        .map(|entries| {
            entries
                .iter()
                .map(|(name, value)| (name.clone(), moqui_lib::json::from_json(value)))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
