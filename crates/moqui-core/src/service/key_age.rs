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

//! The age of the server's keys and secrets against the policy (docs/security/Key-Policy.md "When each is replaced"):
//! `org.moqui.admin.OperationServices.check#KeyAges`, the readiness provider `admin.keyAges`, warns of each key of the
//! keyring and each secret the server keeps in its store that is past its age, and of an encryption key near the most values
//! one key may seal; `rotate#DueKeys`, a daily job, rotates the keyring's keys that are either, while `seal@rotate-due-keys` is on (off as shipped). A secret given by the conf files,
//! the environment or `seal.json` has no date the server knows, so nothing warns of it. Never a key or a value.

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{Value, ValueMap};

use super::keys::{audit_rotation, now_millis, policy_days, purpose_report, DAY_MILLIS, ROTATE_PERMISSION};
use crate::context::ErrorKind;
use crate::entity::EntityFacade;
use crate::seal::{keyring, secrets};

/// The readiness provider's key.
const PROVIDER: &str = "admin.keyAges";
/// The permission of the Keys screen, which shows the same ages.
const VIEW_PERMISSION: &str = "ADMIN_OPERATION_VIEW";
/// The notification of a run that rotated keys, or could not.
const TOPIC: &str = "KeyRotation";

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, check_key_ages)?;
    rust_service!(map, rotate_due_keys)?;
    Ok(())
}

/// For how many periods of the policy (`seal@key-rotation-days`) the secret `name` is used before it is warned of, as
/// Key-Policy.md says for its class; `None` for one that no age replaces.
#[must_use]
pub fn periods_of(name: &str) -> Option<i64> {
    // a certificate's key goes with its certificate, and a coming or previous half with the roll it is part of
    if name.starts_with(secrets::TLS_KEY_PREFIX) || name.ends_with("-next") || name.ends_with("-previous") {
        return None;
    }
    match name {
        // the pair's key is the one named; a pass that only opens; the first administrator's, used once; the key whose
        // replacement closes every device's chat store
        secrets::CLUSTER_CERT
        | secrets::CRYPT_PASS_OLD
        | "user-facade/login@initial-admin-secret"
        | "chat@store-key-secret" => None,
        // an identity the other side pins or learned, so a change asks something of it
        "ssh-server@host-key"
        | "acme@account-key"
        | "push/web@vapid-key"
        | "vault@lease-key"
        | "edge@link-key"
        | "edge/node@key"
        | "edge/front-node@key"
        | secrets::CLUSTER_KEY => Some(3),
        _ => Some(1),
    }
}

/// A key or secret past its age: its name, and the days since it was made or put.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Overdue {
    name: String,
    days: i64,
}

/// Those of `purposes` ([`purpose_report`]) and `kept` (a stored secret's name and when it was put, epoch milliseconds)
/// that are past their age at `now` under a policy of `policy` days (0: none is).
fn overdue(purposes: &[serde_json::Value], kept: &[(String, i64)], now: i64, policy: i64) -> Vec<Overdue> {
    if policy <= 0 {
        return Vec::new();
    }
    let mut out: Vec<Overdue> = purposes
        .iter()
        .filter(|purpose| purpose["overdue"] == true)
        .map(|purpose| Overdue {
            name: purpose["purpose"].as_str().unwrap_or_default().to_string(),
            days: purpose["ageDays"].as_i64().unwrap_or(0),
        })
        .collect();
    for (name, put) in kept {
        let days = (now - put).max(0) / DAY_MILLIS;
        if periods_of(name).is_some_and(|periods| days >= periods.saturating_mul(policy)) {
            out.push(Overdue {
                name: name.clone(),
                days,
            });
        }
    }
    out
}

/// Whether the key the purpose is written under has sealed so many values that it is to be replaced, whatever its age.
fn is_near_limit(purpose: &serde_json::Value) -> bool {
    purpose["activeNearLimit"] == true
}

/// The keyring's purposes with their ages, as the Keys screen has them.
fn purposes_of(ring: &keyring::Ring, now: i64, policy: i64) -> Result<Vec<serde_json::Value>, LibError> {
    let rows = keyring::inventory(&ring.keeper, &ring.facade).map_err(|err| LibError::new(err.message()))?;
    Ok(purpose_report(&rows, now, policy))
}

fn localized(text: &str) -> String {
    crate::l10n::localize(text).unwrap_or_else(|_| text.to_string())
}

/// `check#KeyAges`, answering the readiness contract's checks and changing nothing: a warning `KEYS_OVERDUE` that names
/// each key and secret past its age and each key near the most values one may seal, else ready. Refuses (`PERMISSION_DENIED`) a caller with no `ADMIN_OPERATION_VIEW`.
fn check_key_ages(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let asked = crate::service::util::param_text(parameters, "providerKey");
    if asked != PROVIDER {
        return Err(LibError::new(format!("Unknown key age check {asked}")));
    }
    if !crate::user::has_permission(VIEW_PERMISSION).unwrap_or(false) {
        // a refusal of the caller (403), not a fault; Readiness.js reads its reason code
        return Err(crate::context::Error::of_kind(
            ErrorKind::Unauthorized,
            format!("PERMISSION_DENIED: {VIEW_PERMISSION} is required"),
        )
        .into());
    }
    let (now, policy) = (now_millis(), policy_days());
    let (late, message) = match keyring::ring() {
        None => (
            false,
            localized("This server has no seal, so the age of its keys is not known"),
        ),
        Some(ring) => {
            let kept = secrets::ages(&ring.keeper, &ring.facade).map_err(|err| LibError::new(err.message()))?;
            let purposes = purposes_of(&ring, now, policy)?;
            let past: Vec<String> = overdue(&purposes, &kept, now, policy)
                .iter()
                .map(|one| format!("{} ({})", one.name, one.days))
                .collect();
            let near: Vec<&str> = purposes
                .iter()
                .filter(|purpose| is_near_limit(purpose))
                .filter_map(|purpose| purpose["purpose"].as_str())
                .collect();
            let mut parts = Vec::new();
            if !past.is_empty() {
                parts.push(format!("{}: {}", localized("Past their age, in days"), past.join(", ")));
            }
            if !near.is_empty() {
                parts.push(format!(
                    "{}: {}",
                    localized("Near the most values one key may seal"),
                    near.join(", ")
                ));
            }
            let message = if !parts.is_empty() {
                parts.join(". ")
            } else if policy <= 0 {
                localized("No age is set (seal@key-rotation-days is 0)")
            } else {
                localized("No key or secret the server keeps is past its age")
            };
            (!parts.is_empty(), message)
        }
    };
    let mut check = ValueMap::default();
    check.insert("checkKey".to_string(), Value::string(PROVIDER));
    check.insert("title".to_string(), Value::string(localized("Age of keys and secrets")));
    check.insert(
        "state".to_string(),
        Value::string(if late { "warning" } else { "ready" }),
    );
    check.insert(
        "reasonCode".to_string(),
        if late {
            Value::string("KEYS_OVERDUE")
        } else {
            Value::Null
        },
    );
    check.insert("message".to_string(), Value::string(message));
    check.insert("subject".to_string(), Value::string(localized("Instance")));
    Ok(BTreeMap::from([(
        "checks".to_string(),
        Value::List(vec![Value::Map(check)]),
    )]))
}

/// The purposes to rotate now: past the policy or near the most values one key may seal, and not already waiting for the members of a cluster.
fn due(purposes: &[serde_json::Value]) -> Vec<String> {
    purposes
        .iter()
        .filter(|purpose| purpose["overdue"] == true || is_near_limit(purpose))
        .filter(|purpose| {
            !purpose["versionList"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|version| version["state"].as_str() == Some(keyring::PENDING))
        })
        .filter_map(|purpose| purpose["purpose"].as_str().map(str::to_string))
        .collect()
}

/// Rotates each purpose of `ring` that is [`due`] at `now` under a policy of `policy` days: those rotated, and those that
/// failed. A rotation that stopped once its version was written, which is then of today and not due, is finished first
/// ([`keyring::finish`]).
fn rotate_past(
    ring: &keyring::Ring,
    facade: &EntityFacade,
    now: i64,
    policy: i64,
) -> Result<(Vec<String>, Vec<String>), LibError> {
    let (mut rotated, mut failed) = (Vec::new(), Vec::new());
    let purposes = purposes_of(ring, now, policy)?;
    for purpose in purposes.iter().filter_map(|purpose| purpose["purpose"].as_str()) {
        match keyring::finish(&ring.keeper, &ring.facade, purpose) {
            Ok(None) => {}
            Ok(Some(_)) => audit_rotation(facade, purpose, "a rotation that had stopped was finished"),
            Err(err) => {
                tracing::error!(error = %err, "the keyring's {purpose} key was not looked at for a rotation that stopped");
                failed.push(purpose.to_string());
            }
        }
    }
    for purpose in due(&purposes) {
        match keyring::rotate(&ring.keeper, &ring.facade, &purpose, false) {
            Ok(done) => {
                let how = if done.pending {
                    ", pending until every member has it"
                } else {
                    ""
                };
                audit_rotation(facade, &purpose, &format!("rotated to {} at its age{how}", done.key_id));
                rotated.push(purpose);
            }
            Err(err) => {
                tracing::error!(error = %err, "the keyring's {purpose} key, past its age, was not rotated");
                audit_rotation(
                    facade,
                    &purpose,
                    &format!("rotation at its age failed: {}", err.message()),
                );
                failed.push(purpose);
            }
        }
    }
    Ok((rotated, failed))
}

/// `rotate#DueKeys`, the daily job: while `seal@rotate-due-keys` is on, each key of the keyring past
/// `seal@key-rotation-days`, or near the most values one may seal, is rotated as `rotate#Key` rotates it, never in an emergency. The job runs on one member of a
/// cluster; there the new version waits until every live member has loaded it (`keyring::rotate`), and a purpose
/// that waits is left alone. One that fails is logged, told and tried again the next day; the others go on. Each is an
/// audit row and a security event, and the administrators are told. A signed-in caller needs KEY_ROTATE.
fn rotate_due_keys(
    _parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let signed_in = crate::user::current_user_id()?.is_some_and(|user| !user.is_empty());
    if signed_in && !crate::user::has_permission(ROTATE_PERMISSION).unwrap_or(false) {
        return Err(LibError::new(format!("{ROTATE_PERMISSION} is required")));
    }
    let on = crate::context::conf_env::setting("seal@rotate-due-keys").trim() == "true";
    let (rotated, failed) = match keyring::ring().filter(|_| on) {
        Some(ring) => rotate_past(&ring, facade, now_millis(), policy_days())?,
        None => (Vec::new(), Vec::new()),
    };
    if !rotated.is_empty() || !failed.is_empty() {
        tell(&rotated, &failed);
    }
    let list = |names: Vec<String>| Value::List(names.into_iter().map(Value::string).collect());
    Ok(BTreeMap::from([
        ("rotatedList".to_string(), list(rotated)),
        ("failedList".to_string(), list(failed)),
    ]))
}

/// Tells the administrators which keys were rotated and which could not be; a failure to tell is logged.
fn tell(rotated: &[String], failed: &[String]) {
    let mut parts = Vec::new();
    if !rotated.is_empty() {
        parts.push(format!("Keys rotated, being due: {}", rotated.join(", ")));
    }
    if !failed.is_empty() {
        parts.push(format!(
            "Keys that are due not rotated, see the log: {}",
            failed.join(", ")
        ));
    }
    let mut message = ValueMap::default();
    message.insert("rotated".to_string(), Value::string(rotated.join(", ")));
    message.insert("failed".to_string(), Value::string(failed.join(", ")));
    let sent = crate::notify::NotificationMessage::new()
        .topic(TOPIC)
        .user_group_id("ADMIN")
        .notification_type(if failed.is_empty() { "info" } else { "warning" })
        .message_map(message)
        .title(parts.join(". "))
        .send();
    if let Err(err) = sent {
        tracing::error!(error = %err, "the administrators were not told of the key rotation");
    }
}

#[cfg(test)]
#[path = "key_age_tests.rs"]
mod tests;
