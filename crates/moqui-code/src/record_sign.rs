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

//! Record signatures (plan 06 §8.1, 07 §6.1): Ed25519 signatures on room messages and spec entries.
//!
//! - The sign key lives in the vault role. This process holds only a [`RecordSigner`] handle that returns
//!   signatures. `AgentSigningKey` holds the public keys, the role and the domains each key may sign.
//! - [`sign`]: the active key of the role signs `moqui-record-sign` LF domain LF record ID LF envelope digest. A
//!   domain outside the key's list, a missing handle or a signature that does not verify refuses the write.
//! - [`check`]: on read, the stored key (active or retired, not revoked) must verify the signature. An unsigned
//!   record passes only while `signedRecordsRequired` is off.
//! - [`enroll`] retires the active key of the role and records the new one. Retired keys still verify history.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use crate::change::{append, ChangeSpec};
use crate::support::{in_tx, json_of, stamp, text_of};

pub(crate) const KEY: &str = "moqui.agent.code.AgentSigningKey";

/// The signer for room messages and spec entries. It holds only these two domains.
pub const ROOM_SPEC: &str = "AgskRoomSpec";
/// The independent audit anchor signer.
pub const ANCHOR: &str = "AgskAnchor";
/// The channel message domain.
pub const CHANNEL_DOMAIN: &str = "moqui.code.channel.v1";
/// The anchor manifest domain.
pub const ANCHOR_DOMAIN: &str = "moqui.code.anchor.v1";

/// The domains each role may sign. A key never gets a domain of another role.
#[must_use]
pub fn role_domains(role: &str) -> &'static [&'static str] {
    match role {
        ROOM_SPEC => &[CHANNEL_DOMAIN, crate::spec_ledger::DOMAIN],
        ANCHOR => &[ANCHOR_DOMAIN],
        _ => &[],
    }
}

/// A handle on a vault signing role. It returns signatures only.
pub trait RecordSigner: Send + Sync {
    /// Sign `statement`. An error means the role cannot sign now.
    ///
    /// # Errors
    ///
    /// The role refuses or cannot be reached.
    fn sign(&self, statement: &[u8]) -> Result<Vec<u8>, String>;
}

static HANDLES: LazyLock<RwLock<HashMap<String, Arc<dyn RecordSigner>>>> = LazyLock::new(RwLock::default);

fn handle(key_id: &str) -> Option<Arc<dyn RecordSigner>> {
    HANDLES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(key_id)
        .cloned()
}

/// The bytes a key signs for one record.
#[must_use]
pub fn statement(domain: &str, record_id: &str, digest: &str) -> Vec<u8> {
    format!("moqui-record-sign\n{domain}\n{record_id}\n{digest}").into_bytes()
}

/// Whether signed records are required here (`signedRecordsRequired`, default off).
#[must_use]
pub fn required(facade: &EntityFacade) -> bool {
    crate::settings::server_value(facade, "signedRecordsRequired") == serde_json::Value::Bool(true)
}

fn active_key(facade: &EntityFacade, role: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(KEY)?
        .eq("roleEnumId", Value::string(role))
        .eq("statusId", Value::string("active"))
        .disable_authz()
        .one()
}

/// The key ID of the active key of `role`, if any.
///
/// # Errors
///
/// A database error.
pub fn active_key_id(facade: &EntityFacade, role: &str) -> Result<Option<String>, Error> {
    Ok(active_key(facade, role)?.and_then(|row| text_of(&row, "keyId")))
}

/// Record a new key for `role` and its signer handle. The old active key becomes `retired` and still verifies the
/// records it signed. Returns the key ID.
///
/// # Errors
///
/// A database error, or a public key that is not 32 bytes.
pub fn enroll(
    facade: &EntityFacade,
    role: &str,
    public_key: &[u8],
    signer: Arc<dyn RecordSigner>,
    now: i64,
) -> Result<String, Error> {
    if public_key.len() != 32 || role_domains(role).is_empty() {
        return Err(Error::new("signing key: bad role or key".to_string()));
    }
    let key_id = format!("sk-{}", crate::automation::random_hex(8)?);
    in_tx(facade, KEY, || {
        for mut old in facade
            .find(KEY)?
            .eq("roleEnumId", Value::string(role))
            .eq("statusId", Value::string("active"))
            .for_update(true)
            .disable_authz()
            .list()?
            .into_values()
        {
            old.set("statusId", Value::string("retired"));
            old.set("retiredDate", stamp(now));
            old.update(facade)?;
        }
        let mut row = facade.make_value(KEY)?;
        row.set("keyId", Value::string(&key_id));
        row.set("roleEnumId", Value::string(role));
        row.set("domainsJson", Value::string(json!(role_domains(role)).to_string()));
        row.set("publicKey", Value::string(crate::link::b64(public_key)));
        row.set("statusId", Value::string("active"));
        row.set("createdDate", stamp(now));
        row.create(facade)
    })?;
    HANDLES
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key_id.clone(), signer);
    Ok(key_id)
}

/// Revoke a key. Records it signed no longer verify. Returns whether it changed.
///
/// # Errors
///
/// A database error.
pub fn revoke(facade: &EntityFacade, key_id: &str, now: i64) -> Result<bool, Error> {
    let changed = in_tx(facade, KEY, || {
        let Some(mut row) = facade
            .find(KEY)?
            .eq("keyId", Value::string(key_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(false);
        };
        if text_of(&row, "statusId").as_deref() == Some("revoked") {
            return Ok(false);
        }
        row.set("statusId", Value::string("revoked"));
        row.set("retiredDate", stamp(now));
        row.update(facade)?;
        Ok(true)
    })?;
    HANDLES.write().unwrap_or_else(PoisonError::into_inner).remove(key_id);
    Ok(changed)
}

fn allows(row: &EntityValue, domain: &str) -> bool {
    json_of(row, "domainsJson")
        .as_array()
        .is_some_and(|d| d.iter().any(|x| x.as_str() == Some(domain)))
}

/// Sign one record with the active key of `role`. Returns `(keyId, base64 signature)`, or `None` when the role has no
/// key and signatures are not required.
///
/// # Errors
///
/// A database error, or the signer cannot sign: the write must not happen.
pub fn sign(
    facade: &EntityFacade,
    role: &str,
    domain: &str,
    record_id: &str,
    digest: &str,
) -> Result<Option<(String, String)>, Error> {
    let Some(row) = active_key(facade, role)? else {
        if required(facade) {
            return Err(Error::new(format!("signing refused: role {role} has no key")));
        }
        return Ok(None);
    };
    let key_id = text_of(&row, "keyId").unwrap_or_default();
    if !allows(&row, domain) {
        return Err(Error::new(format!(
            "signing refused: key {key_id} may not sign {domain}"
        )));
    }
    let Some(signer) = handle(&key_id) else {
        return Err(Error::new(format!("signing refused: no signer for key {key_id}")));
    };
    let message = statement(domain, record_id, digest);
    let signature = signer
        .sign(&message)
        .map_err(|e| Error::new(format!("signing refused: {e}")))?;
    let public = crate::link::key_of(&text_of(&row, "publicKey").unwrap_or_default());
    if !public.is_some_and(|k| crate::link::verify_with(&k, &message, &signature)) {
        return Err(Error::new(format!(
            "signing refused: key {key_id} returned a bad signature"
        )));
    }
    Ok(Some((key_id, crate::link::b64(&signature))))
}

/// Check the signature of one stored record.
///
/// # Errors
///
/// A database error.
pub fn check(
    facade: &EntityFacade,
    domain: &str,
    record_id: &str,
    digest: &str,
    key_id: Option<&str>,
    signature: Option<&str>,
) -> Result<bool, Error> {
    let (Some(key_id), Some(signature)) = (key_id, signature) else {
        return Ok(!required(facade));
    };
    let Some(row) = facade
        .find(KEY)?
        .eq("keyId", Value::string(key_id))
        .disable_authz()
        .one()?
    else {
        return Ok(false);
    };
    if text_of(&row, "statusId").as_deref() == Some("revoked") || !allows(&row, domain) {
        return Ok(false);
    }
    let Ok(sig) = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, signature) else {
        return Ok(false);
    };
    let public = crate::link::key_of(&text_of(&row, "publicKey").unwrap_or_default());
    Ok(public.is_some_and(|k| crate::link::verify_with(&k, &statement(domain, record_id, digest), &sig)))
}

/// Record a corrupt record as an audit change in its own transaction, so the caller's refusal does not roll it back.
///
/// # Errors
///
/// A database error.
pub fn corrupt(facade: &EntityFacade, domain: &str, record_id: &str) -> Result<(), Error> {
    facade
        .transactions_for(crate::change::CHANGE)?
        .run(TransactionAttribute::ForceNew, None, || {
            append(
                facade,
                &ChangeSpec {
                    change_type: "code.record.corrupt".into(),
                    conversation_id: None,
                    project_id: None,
                    user_id: None,
                    payload: json!({"domain": domain, "recordId": record_id}),
                },
            )
        })
        .map(|_| ())
}
