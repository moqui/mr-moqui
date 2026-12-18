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

//! Forwarded requests (plan 08 §7, 02 §3.4): scope by host kind, generation fencing, one start per request ID and
//! the balance rules for an automatic route.

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::keys::Verified;
use super::{generation_of, host_live, host_row, links_enabled, HostKind, Refusal, LINK, RECEIPT};
use crate::automation::sha256_hex;
use crate::support::{in_tx, json_of, json_text, stamp, text_of};

/// RPCs a link with `read` access may call.
pub const READ_RPCS: [&str; 3] = ["thread.list", "thread.read", "changes.subscribe"];
/// RPCs a link with `delegate` access may call (plan 24 §4, 33).
pub const DELEGATE_RPCS: [&str; 4] = [
    "delegate.create",
    "delegate.status",
    "delegate.cancel",
    "delegate.result",
];
/// RPCs a device host may call, for leases it holds.
pub const DEVICE_RPCS: [&str; 8] = [
    "device.list",
    "device.open",
    "device.input",
    "device.screenshot",
    "device.record",
    "device.install",
    "device.logs",
    "device.close",
];

/// Whether `rpc` is inside the enrolled scope. A target field alone grants nothing.
#[must_use]
pub fn in_scope(kind: HostKind, scopes: &[String], rpc: &str) -> bool {
    let has = |s: &str| scopes.iter().any(|x| x == s);
    match kind {
        HostKind::Link => {
            (has("read") || has("delegate")) && READ_RPCS.contains(&rpc)
                || has("delegate") && DELEGATE_RPCS.contains(&rpc)
        }
        HostKind::DeviceHost => has("device") && DEVICE_RPCS.contains(&rpc),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Admission {
    /// Run it, then call [`complete`].
    Fresh,
    /// The same request ran before: its stored result.
    Replayed(serde_json::Value),
    /// The same request is running.
    InFlight,
}

/// Admit a verified request: the link setting, the live host at the verified generation, the scope, then the
/// receipt for `request_id`. The same ID with another body is a conflict.
///
/// # Errors
///
/// A database error.
pub fn admit(
    facade: &EntityFacade,
    by: &Verified,
    rpc: &str,
    request_id: &str,
    body: &[u8],
    now: i64,
) -> Result<Result<Admission, Refusal>, Error> {
    if by.kind == HostKind::Link && !links_enabled(facade) {
        return Ok(Err(Refusal::Disabled));
    }
    if request_id.is_empty() || request_id.len() > 128 {
        return Ok(Err(Refusal::Invalid("requestId")));
    }
    in_tx(facade, RECEIPT, || {
        let Some(host) = host_row(facade, by.kind, &by.host_id, false)? else {
            return Ok(Err(Refusal::Revoked));
        };
        if !host_live(&host, by.kind) {
            return Ok(Err(Refusal::Revoked));
        }
        if generation_of(&host) != by.generation {
            return Ok(Err(Refusal::Stale));
        }
        if !in_scope(by.kind, &super::scopes_of(&host, "scopesJson"), rpc) {
            return Ok(Err(Refusal::Scope));
        }
        let hash = sha256_hex(format!("{rpc}\n{}", sha256_hex(body)).as_bytes());
        let existing = facade
            .find(RECEIPT)?
            .eq("hostKindEnumId", Value::string(by.kind.enum_id()))
            .eq("hostId", Value::string(&by.host_id))
            .eq("requestId", Value::string(request_id))
            .for_update(true)
            .disable_authz()
            .one()?;
        if let Some(row) = existing {
            if text_of(&row, "requestHash").as_deref() != Some(hash.as_str()) {
                return Ok(Err(Refusal::Conflict));
            }
            return Ok(Ok(if text_of(&row, "statusId").as_deref() == Some("completed") {
                Admission::Replayed(json_of(&row, "resultJson"))
            } else {
                Admission::InFlight
            }));
        }
        let mut row = facade.make_value(RECEIPT)?;
        row.set("hostKindEnumId", Value::string(by.kind.enum_id()));
        row.set("hostId", Value::string(&by.host_id));
        row.set("requestId", Value::string(request_id));
        row.set("rpc", Value::string(rpc));
        row.set("requestHash", Value::string(hash));
        row.set("statusId", Value::string("admitted"));
        row.set("createdDate", stamp(now));
        row.create(facade)?;
        Ok(Ok(Admission::Fresh))
    })
}

/// Store the result of an admitted request. Returns false when there is no admitted receipt.
///
/// # Errors
///
/// A database error.
pub fn complete(
    facade: &EntityFacade,
    by: &Verified,
    request_id: &str,
    result: &serde_json::Value,
) -> Result<bool, Error> {
    in_tx(facade, RECEIPT, || {
        let row = facade
            .find(RECEIPT)?
            .eq("hostKindEnumId", Value::string(by.kind.enum_id()))
            .eq("hostId", Value::string(&by.host_id))
            .eq("requestId", Value::string(request_id))
            .for_update(true)
            .disable_authz()
            .one()?;
        match row {
            Some(mut row) if text_of(&row, "statusId").as_deref() == Some("admitted") => {
                row.set("statusId", Value::string("completed"));
                row.set("resultJson", Value::string(json_text(result)));
                row.update(facade)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    })
}

/// Whether a stream opened at `generation` may stay open. A revocation or new enrollment closes it.
///
/// # Errors
///
/// A database error.
pub fn stream_live(facade: &EntityFacade, kind: HostKind, host_id: &str, generation: i64) -> Result<bool, Error> {
    Ok(host_row(facade, kind, host_id, false)?.is_some_and(|h| host_live(&h, kind) && generation_of(&h) == generation))
}

/// Check the environment ID an alternate address reports before sending credentials to it.
///
/// # Errors
///
/// A database error.
pub fn confirm_address(facade: &EntityFacade, link_id: &str, reported: &str) -> Result<Result<(), Refusal>, Error> {
    let link = facade
        .find(LINK)?
        .eq("linkId", Value::string(link_id))
        .disable_authz()
        .one()?;
    Ok(match link {
        None => Err(Refusal::NotFound),
        Some(l) if text_of(&l, "remoteEnvironmentId").as_deref() == Some(reported) => Ok(()),
        Some(_) => Err(Refusal::Mismatch),
    })
}

/// `balanceEnumId`: Normal, Prefer, Less often and Manual only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Balance {
    Normal,
    Prefer,
    LessOften,
    Manual,
}

impl Balance {
    #[must_use]
    pub fn of(enum_id: Option<&str>) -> Self {
        match enum_id {
            Some("prefer") => Self::Prefer,
            Some("less_often") => Self::LessOften,
            Some("manual") => Self::Manual,
            _ => Self::Normal,
        }
    }

    #[must_use]
    pub const fn weight(self) -> f64 {
        match self {
            Self::Normal => 1.0,
            Self::Prefer => 2.0,
            Self::LessOften => 0.5,
            Self::Manual => 0.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub link_id: String,
    pub reachable: bool,
    pub in_scope: bool,
    pub provider_match: bool,
    pub has_capacity: bool,
    pub balance: Balance,
}

/// Pick a route. An explicit target is used only if it is reachable, in scope and has capacity; it never falls back
/// to another link. Otherwise filter, then pick by weight with `roll` in `[0, 1)`.
#[must_use]
pub fn choose(candidates: &[Candidate], explicit: Option<&str>, roll: f64) -> Option<String> {
    if let Some(id) = explicit {
        return candidates
            .iter()
            .find(|c| c.link_id == id && c.reachable && c.in_scope && c.has_capacity)
            .map(|c| c.link_id.clone());
    }
    let eligible: Vec<&Candidate> = candidates
        .iter()
        .filter(|c| c.reachable && c.in_scope && c.provider_match && c.has_capacity && c.balance.weight() > 0.0)
        .collect();
    let total: f64 = eligible.iter().map(|c| c.balance.weight()).sum();
    let mut point = roll.clamp(0.0, 1.0) * total;
    for c in &eligible {
        point -= c.balance.weight();
        if point < 0.0 {
            return Some(c.link_id.clone());
        }
    }
    eligible.last().map(|c| c.link_id.clone())
}
