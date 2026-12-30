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

//! Pairing (plan 02 §3.4 steps 1–5, 08 §7): a user makes a code, the host redeems it with its key and a proof, and
//! the same user approves the shown fingerprint and scope. Only the hash of the code secret is stored.

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{
    b64, fingerprint, links_enabled, scopes_of, verify_with, HostKind, Refusal, ACTIVE, CODE, CODE_TTL_MS, ENROLLMENT,
    KEY, KEY_VALID_MS, MAX_ATTEMPTS,
};
use crate::automation::{random_hex, same, sha256_hex};
use crate::change::{append, ChangeSpec};
use crate::support::{in_tx, int_of, json_text, millis_of, stamp, text_of};

/// The scopes a pairing code may grant, by host kind (plan 02 §3.4).
pub const LINK_SCOPES: [&str; 2] = ["read", "delegate"];
pub const DEVICE_SCOPES: [&str; 1] = ["device"];

/// A new code. Show `code` once; it is `<pairingCodeId>.<secret>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    pub pairing_code_id: String,
    pub code: String,
    pub expire_ms: i64,
}

/// Make a code for `user`. `allowed` is the user's `kind.permission()`.
///
/// # Errors
///
/// A database error.
pub fn create_code(
    facade: &EntityFacade,
    user: &str,
    allowed: bool,
    kind: HostKind,
    scopes: &[&str],
    now: i64,
) -> Result<Result<Code, Refusal>, Error> {
    if !allowed {
        return Ok(Err(Refusal::Forbidden));
    }
    if kind == HostKind::Link && !links_enabled(facade) {
        return Ok(Err(Refusal::Disabled));
    }
    let known: &[&str] = match kind {
        HostKind::Link => &LINK_SCOPES,
        HostKind::DeviceHost => &DEVICE_SCOPES,
    };
    if scopes.is_empty() || scopes.iter().any(|s| !known.contains(s)) {
        return Ok(Err(Refusal::Invalid("scope")));
    }
    let id = format!("pc{}", random_hex(8)?);
    let secret = random_hex(16)?;
    let mut row = facade.make_value(CODE)?;
    row.set("clientPairingCodeId", Value::string(&id));
    row.set("codeHash", Value::string(sha256_hex(secret.as_bytes())));
    row.set("kindEnumId", Value::string(kind.code_kind()));
    row.set("userId", Value::string(user));
    row.set("scopeText", Value::string(json!(scopes).to_string()));
    row.set("createdDate", stamp(now));
    row.set("expireDate", stamp(now + CODE_TTL_MS));
    row.set("attempts", Value::I64(0));
    row.create(facade)?;
    Ok(Ok(Code {
        code: format!("{id}.{secret}"),
        pairing_code_id: id,
        expire_ms: now + CODE_TTL_MS,
    }))
}

/// What the host sends with the code.
#[derive(Debug, Clone)]
pub struct Offer<'a> {
    pub code: &'a str,
    pub kind: HostKind,
    pub label: &'a str,
    pub public_key: [u8; 32],
    /// The new key's signature over [`enroll_statement`]: proof that the host holds the key.
    pub proof: &'a [u8],
    pub scopes: Vec<String>,
    pub remote_environment_id: Option<&'a str>,
    pub urls: Vec<String>,
}

/// The bytes the host signs to enroll: bound to the code, the kind, the key, the label and the scope.
#[must_use]
pub fn enroll_statement(code: &str, kind: HostKind, public_key: &[u8], label: &str, scopes: &[String]) -> Vec<u8> {
    format!(
        "moqui-host-enroll\n{}\n{}\n{}\n{label}\n{}",
        sha256_hex(code.as_bytes()),
        kind.enum_id(),
        sha256_hex(public_key),
        json!(scopes)
    )
    .into_bytes()
}

/// Redeem a code: a pending enrollment for the code's user to decide. A wrong secret counts an attempt; the fifth
/// wrong one spends the code.
///
/// # Errors
///
/// A database error.
pub fn redeem(facade: &EntityFacade, offer: &Offer<'_>, now: i64) -> Result<Result<String, Refusal>, Error> {
    let Some((code_id, secret)) = offer.code.split_once('.') else {
        return Ok(Err(Refusal::BadCode));
    };
    if offer.kind == HostKind::Link && !links_enabled(facade) {
        return Ok(Err(Refusal::Disabled));
    }
    in_tx(facade, CODE, || {
        let Some(mut code) = facade
            .find(CODE)?
            .eq("clientPairingCodeId", Value::string(code_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(Err(Refusal::BadCode));
        };
        if text_of(&code, "kindEnumId").as_deref() != Some(offer.kind.code_kind()) {
            return Ok(Err(Refusal::BadCode));
        }
        let attempts = int_of(&code, "attempts").unwrap_or_default();
        if millis_of(&code, "usedDate").is_some() || attempts >= MAX_ATTEMPTS {
            return Ok(Err(Refusal::Spent));
        }
        if millis_of(&code, "expireDate").is_none_or(|e| e <= now) {
            return Ok(Err(Refusal::Expired));
        }
        let stored = text_of(&code, "codeHash").unwrap_or_default();
        if !same(stored.as_bytes(), sha256_hex(secret.as_bytes()).as_bytes()) {
            code.set("attempts", Value::I64(attempts + 1));
            code.update(facade)?;
            return Ok(Err(Refusal::BadCode));
        }
        let granted = scopes_of(&code, "scopeText");
        if offer.scopes.is_empty() || offer.scopes.iter().any(|s| !granted.contains(s)) {
            return Ok(Err(Refusal::Scope));
        }
        let key = ed25519_dalek::VerifyingKey::from_bytes(&offer.public_key);
        let statement = enroll_statement(offer.code, offer.kind, &offer.public_key, offer.label, &offer.scopes);
        if !key.is_ok_and(|k| verify_with(&k, &statement, offer.proof)) {
            return Ok(Err(Refusal::BadProof));
        }
        let key_hash = sha256_hex(&offer.public_key);
        code.set("usedDate", stamp(now));
        code.set("usedByLoginKey", Value::string(&key_hash));
        code.update(facade)?;
        let id = format!("he{}", random_hex(8)?);
        let mut row = facade.make_value(ENROLLMENT)?;
        row.set("enrollmentId", Value::string(&id));
        row.set("pairingCodeId", Value::string(code_id));
        row.set("hostKindEnumId", Value::string(offer.kind.enum_id()));
        row.set("hostLabel", Value::string(offer.label));
        row.set("publicKey", Value::string(b64(&offer.public_key)));
        row.set("keyHash", Value::string(key_hash));
        row.set("requestedScopesJson", Value::string(json!(offer.scopes).to_string()));
        if let Some(env) = offer.remote_environment_id {
            row.set("remoteEnvironmentId", Value::string(env));
        }
        row.set("urlsJson", Value::string(json!(offer.urls).to_string()));
        row.set("statusId", Value::string("pending"));
        row.set(
            "requestedByUserId",
            Value::string(text_of(&code, "userId").unwrap_or_default()),
        );
        row.set("createdDate", stamp(now));
        row.create(facade)?;
        Ok(Ok(id))
    })
}

fn enrollment(facade: &EntityFacade, id: &str, lock: bool) -> Result<Option<moqui_core::entity::EntityValue>, Error> {
    facade
        .find(ENROLLMENT)?
        .eq("enrollmentId", Value::string(id))
        .for_update(lock)
        .disable_authz()
        .one()
}

/// The approval card: host name, key fingerprint and requested scope. Only the code's user sees it.
///
/// # Errors
///
/// A database error.
pub fn view(facade: &EntityFacade, user: &str, id: &str) -> Result<Result<serde_json::Value, Refusal>, Error> {
    let Some(row) = enrollment(facade, id, false)? else {
        return Ok(Err(Refusal::NotFound));
    };
    if text_of(&row, "requestedByUserId").as_deref() != Some(user) {
        return Ok(Err(Refusal::NotFound));
    }
    let key = super::key_of(&text_of(&row, "publicKey").unwrap_or_default());
    Ok(Ok(json!({
        "enrollmentId": id,
        "kind": text_of(&row, "hostKindEnumId"),
        "hostLabel": text_of(&row, "hostLabel"),
        "fingerprint": key.map(|k| fingerprint(k.as_bytes())),
        "scopes": scopes_of(&row, "requestedScopesJson"),
        "remoteEnvironmentId": text_of(&row, "remoteEnvironmentId"),
        "status": text_of(&row, "statusId"),
    })))
}

/// An approved enrollment: the new host row and its first key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enrolled {
    pub host_id: String,
    pub key_id: String,
}

/// The human decision. Only the code's user, with the kind's permission, decides; a decision is final.
///
/// # Errors
///
/// A database error.
pub fn decide(
    facade: &EntityFacade,
    user: &str,
    allowed: bool,
    id: &str,
    approve: bool,
    now: i64,
) -> Result<Result<Option<Enrolled>, Refusal>, Error> {
    if !allowed {
        return Ok(Err(Refusal::Forbidden));
    }
    in_tx(facade, ENROLLMENT, || {
        let Some(mut row) = enrollment(facade, id, true)? else {
            return Ok(Err(Refusal::NotFound));
        };
        if text_of(&row, "requestedByUserId").as_deref() != Some(user) {
            return Ok(Err(Refusal::Forbidden));
        }
        if text_of(&row, "statusId").as_deref() != Some("pending") {
            return Ok(Err(Refusal::Decided));
        }
        let kind = text_of(&row, "hostKindEnumId")
            .as_deref()
            .and_then(HostKind::of)
            .ok_or_else(|| Error::new(format!("enrollment {id} has no host kind")))?;
        row.set("decidedByUserId", Value::string(user));
        row.set("decidedDate", stamp(now));
        if !approve {
            row.set("statusId", Value::string("denied"));
            row.update(facade)?;
            return Ok(Ok(None));
        }
        let scopes = scopes_of(&row, "requestedScopesJson");
        let host_id = format!("{}{}", if kind == HostKind::Link { "lk" } else { "dh" }, random_hex(8)?);
        let mut host = facade.make_value(kind.entity())?;
        host.set(kind.id_field(), Value::string(&host_id));
        host.set("label", Value::string(text_of(&row, "hostLabel").unwrap_or_default()));
        host.set("scopesJson", Value::string(json_text(&json!(scopes))));
        host.set("generation", Value::I64(1));
        host.set("enabled", Value::string("Y"));
        match kind {
            HostKind::Link => {
                if let Some(env) = text_of(&row, "remoteEnvironmentId") {
                    host.set("remoteEnvironmentId", Value::string(env));
                }
                host.set("urlsJson", Value::string(text_of(&row, "urlsJson").unwrap_or_default()));
                host.set("directionEnumId", Value::string("inbound"));
                let access = if scopes.iter().any(|s| s == "delegate") {
                    "delegate"
                } else {
                    "read"
                };
                host.set("accessEnumId", Value::string(access));
                host.set("linkedByUserId", Value::string(user));
                host.set("linkedDate", stamp(now));
                host.set("statusEnumId", Value::string("reachable"));
            }
            HostKind::DeviceHost => {
                host.set("kindEnumId", Value::string("enrolled"));
                host.set("statusId", Value::string("active"));
            }
        }
        host.create(facade)?;
        let key_id = format!("hk{}", random_hex(8)?);
        let mut key = facade.make_value(KEY)?;
        key.set("hostKeyId", Value::string(&key_id));
        key.set("hostKindEnumId", Value::string(kind.enum_id()));
        key.set("hostId", Value::string(&host_id));
        key.set(
            "publicKey",
            Value::string(text_of(&row, "publicKey").unwrap_or_default()),
        );
        key.set("keyHash", Value::string(text_of(&row, "keyHash").unwrap_or_default()));
        key.set("statusId", Value::string(ACTIVE));
        key.set("validFromDate", stamp(now));
        key.set("validThruDate", stamp(now + KEY_VALID_MS));
        key.set("enrolledByUserId", Value::string(user));
        key.set("approvedByUserId", Value::string(user));
        key.create(facade)?;
        row.set("statusId", Value::string("approved"));
        row.set("hostId", Value::string(&host_id));
        row.update(facade)?;
        append(
            facade,
            &ChangeSpec {
                change_type: "link.updated".into(),
                conversation_id: None,
                project_id: None,
                user_id: Some(user.into()),
                payload: json!({"hostKind": kind.enum_id(), "hostId": host_id, "status": "enrolled"}),
            },
        )?;
        Ok(Ok(Some(Enrolled { host_id, key_id })))
    })
}
