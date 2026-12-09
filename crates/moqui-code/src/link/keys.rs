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

//! Host keys (plan 08 §7 "Host key store and rotation", 02 §3.4 steps 6–7): signed requests, nonces, rotation and
//! revocation. Each request reads the live key and host rows; no key bytes are cached.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{
    b64, generation_of, host_live, host_row, key_of, scopes_of, verify_with, HostKind, Refusal, ACTIVE, DEVICE_SESSION,
    KEY, KEY_VALID_MS, NEXT, NONCE, NONCE_TTL_MS, PROMOTE_MS, REVOKED, ROTATE_AT_MS, SKEW_MS,
};
use crate::automation::{random_hex, sha256_hex};
use crate::change::{append, ChangeSpec};
use crate::delegate::task::{finish, Cause, Handoff};
use crate::support::{in_tx, millis_of, stamp, text_of};

/// A request from an enrolled host.
#[derive(Debug, Clone)]
pub struct SignedRequest<'a> {
    pub kind: HostKind,
    pub host_id: &'a str,
    pub key_id: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    pub body: &'a [u8],
    pub timestamp_ms: i64,
    pub nonce: &'a str,
    pub signature: &'a [u8],
}

/// The bytes a host signs for a request.
#[must_use]
pub fn request_statement(req: &SignedRequest<'_>) -> Vec<u8> {
    format!(
        "moqui-host-request\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        req.kind.enum_id(),
        req.host_id,
        req.key_id,
        req.method,
        req.path,
        sha256_hex(req.body),
        req.timestamp_ms,
        req.nonce
    )
    .into_bytes()
}

/// A verified request: who sent it, and the host generation and scope at admission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub kind: HostKind,
    pub host_id: String,
    pub key_id: String,
    pub generation: i64,
    pub scopes: Vec<String>,
}

fn key_row(facade: &EntityFacade, key_id: &str, lock: bool) -> Result<Option<EntityValue>, Error> {
    facade
        .find(KEY)?
        .eq("hostKeyId", Value::string(key_id))
        .for_update(lock)
        .disable_authz()
        .one()
}

fn host_keys(facade: &EntityFacade, kind: HostKind, host_id: &str) -> Result<Vec<EntityValue>, Error> {
    Ok(facade
        .find(KEY)?
        .eq("hostKindEnumId", Value::string(kind.enum_id()))
        .eq("hostId", Value::string(host_id))
        .for_update(true)
        .disable_authz()
        .list()?
        .into_values())
}

fn key_revoked(facade: &EntityFacade, kind: HostKind, host_id: &str, key_id: &str) -> Result<(), Error> {
    append(
        facade,
        &ChangeSpec {
            change_type: "code.host.key.revoked".into(),
            conversation_id: None,
            project_id: None,
            user_id: None,
            payload: json!({"hostKind": kind.enum_id(), "hostId": host_id, "hostKeyId": key_id}),
        },
    )
    .map(|_| ())
}

/// Make `next_key_id` the active key and revoke the others, under the host's key locks.
fn promote(facade: &EntityFacade, kind: HostKind, host_id: &str, next_key_id: &str, now: i64) -> Result<(), Error> {
    for mut key in host_keys(facade, kind, host_id)? {
        let id = text_of(&key, "hostKeyId").unwrap_or_default();
        if id == next_key_id {
            key.set("statusId", Value::string(ACTIVE));
            key.set("promoteByDate", Value::Null);
            key.update(facade)?;
        } else if text_of(&key, "statusId").as_deref() != Some(REVOKED) {
            key.set("statusId", Value::string(REVOKED));
            key.set("revokedDate", stamp(now));
            key.update(facade)?;
            key_revoked(facade, kind, host_id, &id)?;
        }
    }
    Ok(())
}

/// Promote a next key whose 24 h deadline passed. Returns whether one was promoted.
///
/// # Errors
///
/// A database error.
pub fn promote_due(facade: &EntityFacade, kind: HostKind, host_id: &str, now: i64) -> Result<bool, Error> {
    in_tx(facade, KEY, || {
        let due = host_keys(facade, kind, host_id)?.into_iter().find(|k| {
            text_of(k, "statusId").as_deref() == Some(NEXT) && millis_of(k, "promoteByDate").is_some_and(|d| d <= now)
        });
        match due.and_then(|k| text_of(&k, "hostKeyId")) {
            Some(id) => promote(facade, kind, host_id, &id, now).map(|()| true),
            None => Ok(false),
        }
    })
}

/// Verify a request: time, key binding and status, host status, signature, then the nonce. The first valid request
/// signed by a next key promotes it.
///
/// # Errors
///
/// A database error.
pub fn verify(facade: &EntityFacade, req: &SignedRequest<'_>, now: i64) -> Result<Result<Verified, Refusal>, Error> {
    if (req.timestamp_ms - now).abs() > SKEW_MS {
        return Ok(Err(Refusal::Skew));
    }
    if req.nonce.is_empty() || req.nonce.len() > 128 {
        return Ok(Err(Refusal::Invalid("nonce")));
    }
    in_tx(facade, KEY, || {
        promote_due(facade, req.kind, req.host_id, now)?;
        let Some(key) = key_row(facade, req.key_id, false)? else {
            return Ok(Err(Refusal::UnknownKey));
        };
        if text_of(&key, "hostKindEnumId").as_deref() != Some(req.kind.enum_id())
            || text_of(&key, "hostId").as_deref() != Some(req.host_id)
        {
            return Ok(Err(Refusal::UnknownKey));
        }
        let status = text_of(&key, "statusId").unwrap_or_default();
        if status == REVOKED {
            return Ok(Err(Refusal::Revoked));
        }
        if millis_of(&key, "validFromDate").is_some_and(|f| f > now)
            || millis_of(&key, "validThruDate").is_none_or(|t| t <= now)
        {
            return Ok(Err(Refusal::KeyExpired));
        }
        let Some(host) = host_row(facade, req.kind, req.host_id, false)?.filter(|h| host_live(h, req.kind)) else {
            return Ok(Err(Refusal::Revoked));
        };
        let public = key_of(&text_of(&key, "publicKey").unwrap_or_default());
        if !public.is_some_and(|k| verify_with(&k, &request_statement(req), req.signature)) {
            return Ok(Err(Refusal::BadSignature));
        }
        // nonces live 10 minutes; the skew bound keeps an older request out
        for old in facade
            .find(NONCE)?
            .eq("hostKeyId", Value::string(req.key_id))
            .condition(moqui_db::sql::Condition::less("seenDate", stamp(now - NONCE_TTL_MS)))
            .disable_authz()
            .list()?
            .into_values()
        {
            old.delete(facade)?;
        }
        let seen = facade
            .find(NONCE)?
            .eq("hostKeyId", Value::string(req.key_id))
            .eq("nonce", Value::string(req.nonce))
            .disable_authz()
            .one()?;
        if seen.is_some() {
            return Ok(Err(Refusal::Replay));
        }
        let mut nonce = facade.make_value(NONCE)?;
        nonce.set("hostKeyId", Value::string(req.key_id));
        nonce.set("nonce", Value::string(req.nonce));
        nonce.set("seenDate", stamp(now));
        nonce.create(facade)?;
        if status == NEXT {
            promote(facade, req.kind, req.host_id, req.key_id, now)?;
        }
        Ok(Ok(Verified {
            kind: req.kind,
            host_id: req.host_id.into(),
            key_id: req.key_id.into(),
            generation: generation_of(&host),
            scopes: scopes_of(&host, "scopesJson"),
        }))
    })
}

/// The bytes the new key signs in a rotation: proof that the host holds it.
#[must_use]
pub fn rotate_statement(kind: HostKind, host_id: &str, old_key_id: &str, new_public_key: &[u8]) -> Vec<u8> {
    format!(
        "moqui-host-rotate\n{}\n{host_id}\n{old_key_id}\n{}",
        kind.enum_id(),
        sha256_hex(new_public_key)
    )
    .into_bytes()
}

/// Record a next key. `by` is a request the active key signed (its body carries the new key); `proof` is the new
/// key's signature over [`rotate_statement`]. One next key per host.
///
/// # Errors
///
/// A database error.
pub fn rotate(
    facade: &EntityFacade,
    by: &Verified,
    new_public_key: [u8; 32],
    proof: &[u8],
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    let Ok(new_key) = ed25519_dalek::VerifyingKey::from_bytes(&new_public_key) else {
        return Ok(Err(Refusal::BadProof));
    };
    if !verify_with(
        &new_key,
        &rotate_statement(by.kind, &by.host_id, &by.key_id, &new_public_key),
        proof,
    ) {
        return Ok(Err(Refusal::BadProof));
    }
    in_tx(facade, KEY, || {
        let keys = host_keys(facade, by.kind, &by.host_id)?;
        let signer = keys
            .iter()
            .find(|k| text_of(k, "hostKeyId").as_deref() == Some(by.key_id.as_str()));
        if signer.and_then(|k| text_of(k, "statusId")).as_deref() != Some(ACTIVE) {
            return Ok(Err(Refusal::Revoked));
        }
        if keys.iter().any(|k| text_of(k, "statusId").as_deref() == Some(NEXT)) {
            return Ok(Err(Refusal::Conflict));
        }
        let id = format!("hk{}", random_hex(8)?);
        let mut row = facade.make_value(KEY)?;
        row.set("hostKeyId", Value::string(&id));
        row.set("hostKindEnumId", Value::string(by.kind.enum_id()));
        row.set("hostId", Value::string(&by.host_id));
        row.set("publicKey", Value::string(b64(&new_public_key)));
        row.set("keyHash", Value::string(sha256_hex(&new_public_key)));
        row.set("statusId", Value::string(NEXT));
        row.set("validFromDate", stamp(now));
        row.set("validThruDate", stamp(now + KEY_VALID_MS));
        row.set("promoteByDate", stamp(now + PROMOTE_MS));
        if let Some(signer) = signer {
            for field in ["enrolledByUserId", "approvedByUserId"] {
                if let Some(user) = text_of(signer, field) {
                    row.set(field, Value::string(user));
                }
            }
        }
        row.create(facade)?;
        Ok(Ok(id))
    })
}

/// Whether the host should start a scheduled rotation: day 75 of the key.
///
/// # Errors
///
/// A database error.
pub fn rotation_due(facade: &EntityFacade, key_id: &str, now: i64) -> Result<bool, Error> {
    Ok(key_row(facade, key_id, false)?
        .and_then(|k| millis_of(&k, "validFromDate"))
        .is_some_and(|from| from + ROTATE_AT_MS <= now))
}

/// What a revocation ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Revoked {
    pub keys: usize,
    pub tasks: usize,
    pub sessions: usize,
}

/// Revoke a host in one transaction: its keys, its generation (open streams and admissions fail), its delegated tasks
/// (`LinkRevoked`) and its device sessions. `allowed` is the user's `kind.permission()`.
///
/// # Errors
///
/// A database error.
pub fn revoke(
    facade: &EntityFacade,
    allowed: bool,
    kind: HostKind,
    host_id: &str,
    now: i64,
) -> Result<Result<Revoked, Refusal>, Error> {
    if !allowed {
        return Ok(Err(Refusal::Forbidden));
    }
    in_tx(facade, KEY, || {
        let Some(mut host) = host_row(facade, kind, host_id, true)? else {
            return Ok(Err(Refusal::NotFound));
        };
        let mut done = Revoked::default();
        for mut key in host_keys(facade, kind, host_id)? {
            if text_of(&key, "statusId").as_deref() != Some(REVOKED) {
                key.set("statusId", Value::string(REVOKED));
                key.set("revokedDate", stamp(now));
                key.update(facade)?;
                key_revoked(facade, kind, host_id, &text_of(&key, "hostKeyId").unwrap_or_default())?;
                done.keys += 1;
            }
        }
        host.set("generation", Value::I64(generation_of(&host) + 1));
        host.set("enabled", Value::string("N"));
        match kind {
            HostKind::Link => host.set("statusEnumId", Value::string("revoked")),
            HostKind::DeviceHost => host.set("statusId", Value::string("revoked")),
        }
        host.update(facade)?;
        match kind {
            HostKind::Link => {
                let open = facade
                    .find(crate::delegate::TASK)?
                    .eq("linkId", Value::string(host_id))
                    .condition(moqui_db::sql::Condition::is_null("endedDate"))
                    .disable_authz()
                    .list()?
                    .into_values();
                for task in open {
                    let id = text_of(&task, "taskId").unwrap_or_default();
                    let handoff = Handoff {
                        failure_class: Some("error".into()),
                        ..Handoff::default()
                    };
                    if finish(facade, &id, Cause::Failed, &handoff, now)? == Some(Cause::Failed) {
                        let mut row = facade
                            .find(crate::delegate::TASK)?
                            .eq("taskId", Value::string(&id))
                            .disable_authz()
                            .one()?
                            .ok_or_else(|| Error::new(format!("task {id} went away")))?;
                        row.set("resultSummary", Value::string("LinkRevoked"));
                        row.update(facade)?;
                        done.tasks += 1;
                    }
                }
                append(
                    facade,
                    &ChangeSpec {
                        change_type: "code.link.revoked".into(),
                        conversation_id: None,
                        project_id: None,
                        user_id: None,
                        payload: json!({"linkId": host_id}),
                    },
                )?;
            }
            HostKind::DeviceHost => {
                let open = facade
                    .find(DEVICE_SESSION)?
                    .eq("deviceHostId", Value::string(host_id))
                    .condition(moqui_db::sql::Condition::is_null("closedDate"))
                    .disable_authz()
                    .list()?
                    .into_values();
                for mut session in open {
                    session.set("statusId", Value::string("closed"));
                    session.set("closedDate", stamp(now));
                    session.update(facade)?;
                    done.sessions += 1;
                }
            }
        }
        Ok(Ok(done))
    })
}
