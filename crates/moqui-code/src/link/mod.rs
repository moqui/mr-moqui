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

//! Pairing, host keys, peer links, forwarding and enrolled SSH launch (plan 08 §7, 02 §3.4; the K6d gate, P6s).
//!
//! | Part | Rule |
//! |---|---|
//! | Pairing | A 10-minute, single-use code bound to the user who made it. The host sends its Ed25519 key and a proof |
//! | Approval | The code's user decides, with `AgentCodeAdmin` (links) or `AgentCodeHost` (device hosts) |
//! | Requests | Each is signed over method, path, body hash, time and nonce. Skew over 60 s and a seen nonce fail |
//! | Rotation | The active key signs the new one. The next key is promoted on its first request or after 24 h |
//! | Revocation | One transaction: keys, host generation, delegated tasks (`LinkRevoked`) and device sessions |
//! | Forwarding | The RPC must be in the enrolled scope. A request ID starts once; a retry gets the receipt |
//! | SSH launch | Only a pinned host key. Batch mode, strict host checking, no agent or X11 forwarding |

use base64::Engine as _;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::support::text_of;

pub mod forward;
pub mod keys;
pub mod pairing;
pub mod ssh;

pub(crate) const KEY: &str = "moqui.agent.code.AgentHostKey";
pub(crate) const ENROLLMENT: &str = "moqui.agent.code.AgentHostEnrollment";
pub(crate) const NONCE: &str = "moqui.agent.code.AgentHostNonce";
pub(crate) const RECEIPT: &str = "moqui.agent.code.AgentForwardReceipt";
pub(crate) const LINK: &str = "moqui.agent.code.AgentEnvironmentLink";
pub(crate) const DEVICE_HOST: &str = "moqui.agent.code.AgentDeviceHost";
pub(crate) const DEVICE_SESSION: &str = "moqui.agent.code.AgentDeviceSession";
pub(crate) const CODE: &str = "moqui.security.ClientPairingCode";
pub(crate) const SSH_HOST: &str = "moqui.agent.code.AgentSshHost";

pub const CODE_TTL_MS: i64 = 10 * 60_000;
pub const MAX_ATTEMPTS: i64 = 5;
pub const KEY_VALID_MS: i64 = 90 * DAY_MS;
pub const ROTATE_AT_MS: i64 = 75 * DAY_MS;
pub const PROMOTE_MS: i64 = DAY_MS;
pub const SKEW_MS: i64 = 60_000;
pub const NONCE_TTL_MS: i64 = 10 * 60_000;
const DAY_MS: i64 = 24 * 3_600_000;

pub const ACTIVE: &str = "AghkActive";
pub const NEXT: &str = "AghkNext";
pub const REVOKED: &str = "AghkRevoked";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKind {
    Link,
    DeviceHost,
}

impl HostKind {
    #[must_use]
    pub const fn enum_id(self) -> &'static str {
        match self {
            Self::Link => "AghkLink",
            Self::DeviceHost => "AghkDeviceHost",
        }
    }

    #[must_use]
    pub fn of(enum_id: &str) -> Option<Self> {
        [Self::Link, Self::DeviceHost]
            .into_iter()
            .find(|k| k.enum_id() == enum_id)
    }

    pub(crate) const fn code_kind(self) -> &'static str {
        match self {
            Self::Link => "CpcLink",
            Self::DeviceHost => "CpcDevice",
        }
    }

    pub(crate) const fn entity(self) -> &'static str {
        match self {
            Self::Link => LINK,
            Self::DeviceHost => DEVICE_HOST,
        }
    }

    pub(crate) const fn id_field(self) -> &'static str {
        match self {
            Self::Link => "linkId",
            Self::DeviceHost => "deviceHostId",
        }
    }

    /// The permission that pairs and approves this kind (plan 02 §3.4 step 2).
    #[must_use]
    pub const fn permission(self) -> &'static str {
        match self {
            Self::Link => crate::ADMIN_PERMISSION,
            Self::DeviceHost => crate::HOST_PERMISSION,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotFound,
    Forbidden,
    BadCode,
    Expired,
    Spent,
    BadProof,
    Decided,
    Disabled,
    Skew,
    UnknownKey,
    Revoked,
    KeyExpired,
    BadSignature,
    Replay,
    Scope,
    Stale,
    Conflict,
    Mismatch,
    NotPinned,
    Invalid(&'static str),
}

impl Refusal {
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::Forbidden => "forbidden",
            Self::BadCode => "bad_code",
            Self::Expired => "expired",
            Self::Spent => "spent",
            Self::BadProof => "bad_proof",
            Self::Decided => "decided",
            Self::Disabled => "disabled",
            Self::Skew => "clock_skew",
            Self::UnknownKey => "unknown_key",
            Self::Revoked => "revoked",
            Self::KeyExpired => "key_expired",
            Self::BadSignature => "bad_signature",
            Self::Replay => "replay",
            Self::Scope => "out_of_scope",
            Self::Stale => "stale_generation",
            Self::Conflict => "conflict",
            Self::Mismatch => "environment_mismatch",
            Self::NotPinned => "not_pinned",
            Self::Invalid(_) => "invalid",
        }
    }
}

/// Whether linked environments are on here (`linkedEnvironmentsEnabled`, default off).
#[must_use]
pub fn links_enabled(facade: &EntityFacade) -> bool {
    crate::settings::server_value(facade, "linkedEnvironmentsEnabled") == serde_json::Value::Bool(true)
}

pub(crate) fn host_row(
    facade: &EntityFacade,
    kind: HostKind,
    host_id: &str,
    lock: bool,
) -> Result<Option<EntityValue>, Error> {
    facade
        .find(kind.entity())?
        .eq(kind.id_field(), Value::string(host_id))
        .for_update(lock)
        .disable_authz()
        .one()
}

/// An enabled host that is not revoked.
pub(crate) fn host_live(row: &EntityValue, kind: HostKind) -> bool {
    let status = match kind {
        HostKind::Link => text_of(row, "statusEnumId"),
        HostKind::DeviceHost => text_of(row, "statusId"),
    };
    text_of(row, "enabled").as_deref() != Some("N") && !matches!(status.as_deref(), Some("revoked" | "expired"))
}

pub(crate) fn generation_of(row: &EntityValue) -> i64 {
    crate::support::int_of(row, "generation").unwrap_or_default()
}

pub(crate) fn scopes_of(row: &EntityValue, field: &str) -> Vec<String> {
    match crate::support::json_of(row, field) {
        serde_json::Value::Array(items) => items.into_iter().filter_map(|s| s.as_str().map(String::from)).collect(),
        _ => Vec::new(),
    }
}

/// The key fingerprint shown in the approval: `SHA256:` and the unpadded base64 of the key hash, as OpenSSH shows it.
#[must_use]
pub fn fingerprint(public_key: &[u8]) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(public_key);
    format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)
    )
}

pub(crate) fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub(crate) fn key_of(text: &str) -> Option<ed25519_dalek::VerifyingKey> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(text).ok()?;
    let array: [u8; 32] = bytes.try_into().ok()?;
    ed25519_dalek::VerifyingKey::from_bytes(&array).ok()
}

pub(crate) fn verify_with(key: &ed25519_dalek::VerifyingKey, message: &[u8], signature: &[u8]) -> bool {
    ed25519_dalek::Signature::from_slice(signature).is_ok_and(|sig| key.verify_strict(message, &sig).is_ok())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
