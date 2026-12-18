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

//! The broker vault lease contract (plan 05 §4 "Broker lease contract"): ask, approve, use and revoke.
//!
//! - [`ask`]: the route fixes tenant, cell, item, field, origin, operation set and approval mode. The lease binds all
//!   of them, the broker instance, its ephemeral public key and the run binding in one digest. A retry with the same
//!   broker instance and request ID returns the same lease; a changed binding is refused. Expiry is at most 15 min
//!   and never after the grant or the run.
//! - [`approve`]: a user approval covers only the exact digest it signs.
//! - [`use_lease`]: the same broker, the same operation, the live revision, before expiry. The use is recorded before
//!   the wrapped key goes out.
//! - [`revoke_lease`] and [`revoke_route`]: mark revoked and advance the route's revocation sequence in one
//!   transaction. A revoked route stays disabled until a new revision is ready.
//! - [`check_dispatch`]: before each dispatch the broker shows the revocation sequence it holds. A gap or a revoked,
//!   expired or stale lease refuses.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sigv4::sha256_hex;

use crate::support::{in_tx, int_of, millis_of, stamp, text_of};

pub(crate) const ROUTE: &str = "moqui.agent.code.AgentBrokerRoute";
pub(crate) const LEASE: &str = "moqui.agent.code.AgentBrokerLease";

/// The longest lease: 15 min.
pub const MAX_LEASE_MS: i64 = 15 * 60 * 1000;

/// The run binding of a user-approved lease.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunBinding {
    pub user_id: String,
    pub run_id: String,
    pub generation: i64,
}

/// One `ask#BrokerVaultLease`.
#[derive(Debug, Clone)]
pub struct Ask {
    /// From the verified vault-scoped broker leaf, not from the body.
    pub broker_instance: String,
    pub request_id: String,
    pub route_id: String,
    pub operation_id: String,
    pub expected_revision: i64,
    pub ephemeral_key: String,
    pub run: Option<RunBinding>,
    /// The earliest of the grant and run expiry, when known.
    pub not_after: Option<i64>,
}

/// A lease as the broker sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    pub lease_id: String,
    pub status: String,
    pub expires: i64,
    pub digest: String,
    pub revision: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskRefusal {
    NoRoute,
    Disabled,
    Operation,
    StaleRevision,
    /// A user route needs a run binding.
    NoRunBinding,
    /// The request ID was used with another binding.
    BindingChanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaseRefusal {
    NoLease,
    WrongBroker,
    Operation,
    Digest,
    NotApproved,
    Revoked,
    Expired,
    StaleRevision,
    /// The broker's revocation sequence is behind the route. Take the snapshot and updates first.
    Gap,
    /// The latest restore gate is closed (plan 23 §7.4 rule 12).
    RestoreClosed,
    /// An active kill switch blocks outbound dispatch (plan 16 §1.3).
    KillSwitch(crate::ops::Denied),
}

fn lease_of(row: &EntityValue) -> Lease {
    Lease {
        lease_id: text_of(row, "leaseId").unwrap_or_default(),
        status: text_of(row, "statusId").unwrap_or_default(),
        expires: millis_of(row, "expireDate").unwrap_or(0),
        digest: text_of(row, "bindingDigest").unwrap_or_default(),
        revision: int_of(row, "revision").unwrap_or(0),
    }
}

fn route(facade: &EntityFacade, id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(ROUTE)?
        .eq("routeId", Value::string(id))
        .for_update(true)
        .disable_authz()
        .one()
}

fn lease(facade: &EntityFacade, id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(LEASE)?
        .eq("leaseId", Value::string(id))
        .for_update(true)
        .disable_authz()
        .one()
}

/// Length-prefixed parts, so no two bindings share a digest.
fn digest(parts: &[&str]) -> String {
    let mut text = String::from("BrokerVaultLease:");
    for p in parts {
        text.push_str(&p.len().to_string());
        text.push(':');
        text.push_str(p);
    }
    sha256_hex(text.as_bytes())
}

fn binding(route: &EntityValue, ask: &Ask, revision: i64) -> String {
    let field = |f: &str| text_of(route, f).unwrap_or_default();
    let (user, run, generation) = ask
        .run
        .as_ref()
        .map_or((String::new(), String::new(), String::new()), |r| {
            (r.user_id.clone(), r.run_id.clone(), r.generation.to_string())
        });
    digest(&[
        &ask.route_id,
        &field("tenantId"),
        &field("cellId"),
        &field("brokerRole"),
        &field("itemId"),
        &field("fieldName"),
        &field("origin"),
        &ask.operation_id,
        &revision.to_string(),
        &ask.broker_instance,
        &ask.ephemeral_key,
        &user,
        &run,
        &generation,
    ])
}

/// Ask for a lease. Machine routes are approved by their independently approved machine grant; user routes wait.
pub fn ask(facade: &EntityFacade, ask: &Ask, now: i64) -> Result<Result<Lease, AskRefusal>, Error> {
    in_tx(facade, LEASE, || {
        let Some(r) = route(facade, &ask.route_id)? else {
            return Ok(Err(AskRefusal::NoRoute));
        };
        let revision = int_of(&r, "revision").unwrap_or(0);
        let previous = facade
            .find(LEASE)?
            .eq("brokerInstanceId", Value::string(&ask.broker_instance))
            .eq("requestId", Value::string(&ask.request_id))
            .disable_authz()
            .one()?;
        if let Some(p) = previous {
            let same = text_of(&p, "bindingDigest") == Some(binding(&r, ask, int_of(&p, "revision").unwrap_or(0)));
            return Ok(if same {
                Ok(lease_of(&p))
            } else {
                Err(AskRefusal::BindingChanged)
            });
        }
        if text_of(&r, "enabled").as_deref() != Some("Y") {
            return Ok(Err(AskRefusal::Disabled));
        }
        let ops = text_of(&r, "operationsText").unwrap_or_default();
        if !ops.lines().any(|o| o.trim() == ask.operation_id) {
            return Ok(Err(AskRefusal::Operation));
        }
        if revision != ask.expected_revision {
            return Ok(Err(AskRefusal::StaleRevision));
        }
        let machine = text_of(&r, "approvalEnumId").as_deref() == Some("machine");
        if !machine && ask.run.is_none() {
            return Ok(Err(AskRefusal::NoRunBinding));
        }
        let expires = ask.not_after.map_or(now + MAX_LEASE_MS, |n| n.min(now + MAX_LEASE_MS));
        let mut row = facade.make_value(LEASE)?;
        row.set_sequenced_id_primary(facade)?;
        row.set("brokerInstanceId", Value::string(&ask.broker_instance));
        row.set("requestId", Value::string(&ask.request_id));
        row.set("routeId", Value::string(&ask.route_id));
        row.set("operationId", Value::string(&ask.operation_id));
        row.set("revision", Value::I64(revision));
        row.set("bindingDigest", Value::string(binding(&r, ask, revision)));
        row.set("ephemeralKey", Value::string(&ask.ephemeral_key));
        if let Some(run) = &ask.run {
            row.set("userId", Value::string(&run.user_id));
            row.set("runId", Value::string(&run.run_id));
            row.set("runGeneration", Value::I64(run.generation));
        }
        row.set("statusId", Value::string(if machine { "approved" } else { "asked" }));
        if machine {
            row.set("approverId", Value::string("machine-grant"));
        }
        row.set("expireDate", stamp(expires));
        row.set("useCount", Value::I64(0));
        row.set("createdDate", stamp(now));
        row.create(facade)?;
        Ok(Ok(lease_of(&row)))
    })
}

/// A user approves the exact signed lease digest.
pub fn approve(
    facade: &EntityFacade,
    lease_id: &str,
    approver: &str,
    signed_digest: &str,
    now: i64,
) -> Result<Result<Lease, LeaseRefusal>, Error> {
    in_tx(facade, LEASE, || {
        let Some(mut row) = lease(facade, lease_id)? else {
            return Ok(Err(LeaseRefusal::NoLease));
        };
        let l = lease_of(&row);
        if l.status == "revoked" {
            return Ok(Err(LeaseRefusal::Revoked));
        }
        if l.expires <= now {
            return Ok(Err(LeaseRefusal::Expired));
        }
        if !moqui_lib::codec::constant_time_eq(l.digest.as_bytes(), signed_digest.as_bytes()) {
            return Ok(Err(LeaseRefusal::Digest));
        }
        if l.status != "asked" {
            return Ok(Ok(l));
        }
        row.set("statusId", Value::string("approved"));
        row.set("approverId", Value::string(approver));
        row.update(facade)?;
        Ok(Ok(lease_of(&row)))
    })
}

fn run_project(facade: &EntityFacade, run_id: Option<&str>) -> Result<String, Error> {
    let Some(run_id) = run_id.filter(|id| !id.is_empty()) else {
        return Ok(String::new());
    };
    let Some(run) = facade
        .find(crate::run::RUN)?
        .eq("agentRunId", Value::string(run_id))
        .disable_authz()
        .one()?
    else {
        return Ok(String::new());
    };
    let Some(conv_id) = text_of(&run, "conversationId") else {
        return Ok(String::new());
    };
    let Some(conv) = facade
        .find(crate::shell::CONVERSATION)?
        .eq("conversationId", Value::string(&conv_id))
        .disable_authz()
        .one()?
    else {
        return Ok(String::new());
    };
    Ok(text_of(&conv, "projectId").unwrap_or_default())
}

fn live(
    facade: &EntityFacade,
    row: &EntityValue,
    broker: &str,
    operation: &str,
    now: i64,
) -> Result<Result<i64, LeaseRefusal>, Error> {
    if !crate::backup::effects_open(facade)? {
        return Ok(Err(LeaseRefusal::RestoreClosed));
    }
    let l = lease_of(row);
    if text_of(row, "brokerInstanceId").as_deref() != Some(broker) {
        return Ok(Err(LeaseRefusal::WrongBroker));
    }
    if text_of(row, "operationId").as_deref() != Some(operation) {
        return Ok(Err(LeaseRefusal::Operation));
    }
    match l.status.as_str() {
        "revoked" => return Ok(Err(LeaseRefusal::Revoked)),
        "asked" => return Ok(Err(LeaseRefusal::NotApproved)),
        _ => {}
    }
    if l.expires <= now {
        return Ok(Err(LeaseRefusal::Expired));
    }
    let Some(r) = route(facade, &text_of(row, "routeId").unwrap_or_default())? else {
        return Ok(Err(LeaseRefusal::Revoked));
    };
    if text_of(&r, "enabled").as_deref() != Some("Y") {
        return Ok(Err(LeaseRefusal::Revoked));
    }
    if int_of(&r, "revision").unwrap_or(0) != l.revision {
        return Ok(Err(LeaseRefusal::StaleRevision));
    }
    let project = run_project(facade, text_of(row, "runId").as_deref())?;
    let target = crate::ops::Target {
        cell: text_of(&r, "cellId").unwrap_or_default(),
        project,
        ..Default::default()
    };
    if let Err(denied) = crate::ops::admit(facade, crate::ops::Effect::Outbound, &target, &l.lease_id, now)? {
        return Ok(Err(LeaseRefusal::KillSwitch(denied)));
    }
    Ok(Ok(int_of(&r, "revocationSeq").unwrap_or(0)))
}

/// Use a lease. Records the use before the wrapped key and ciphertext go out. Returns the route revocation sequence.
pub fn use_lease(
    facade: &EntityFacade,
    lease_id: &str,
    broker: &str,
    operation: &str,
    now: i64,
) -> Result<Result<i64, LeaseRefusal>, Error> {
    in_tx(facade, LEASE, || {
        let Some(mut row) = lease(facade, lease_id)? else {
            return Ok(Err(LeaseRefusal::NoLease));
        };
        let seq = match live(facade, &row, broker, operation, now)? {
            Ok(seq) => seq,
            Err(refusal) => return Ok(Err(refusal)),
        };
        row.set("statusId", Value::string("used"));
        row.set("useCount", Value::I64(int_of(&row, "useCount").unwrap_or(0) + 1));
        row.set("lastUseDate", stamp(now));
        row.update(facade)?;
        Ok(Ok(seq))
    })
}

/// Before each dispatch: the lease is live and the broker holds the current revocation sequence.
pub fn check_dispatch(
    facade: &EntityFacade,
    lease_id: &str,
    broker: &str,
    operation: &str,
    held_seq: i64,
    now: i64,
) -> Result<Result<(), LeaseRefusal>, Error> {
    in_tx(facade, LEASE, || {
        let Some(row) = lease(facade, lease_id)? else {
            return Ok(Err(LeaseRefusal::NoLease));
        };
        Ok(match live(facade, &row, broker, operation, now)? {
            Ok(seq) if seq == held_seq => Ok(()),
            Ok(_) => Err(LeaseRefusal::Gap),
            Err(refusal) => Err(refusal),
        })
    })
}

fn advance(facade: &EntityFacade, r: &mut EntityValue) -> Result<i64, Error> {
    let seq = int_of(r, "revocationSeq").unwrap_or(0) + 1;
    r.set("revocationSeq", Value::I64(seq));
    r.update(facade)?;
    Ok(seq)
}

/// Revoke one lease. Returns the new route revocation sequence, or `None` when the lease is missing.
pub fn revoke_lease(facade: &EntityFacade, lease_id: &str) -> Result<Option<i64>, Error> {
    in_tx(facade, LEASE, || {
        let Some(mut row) = lease(facade, lease_id)? else {
            return Ok(None);
        };
        row.set("statusId", Value::string("revoked"));
        row.update(facade)?;
        let Some(mut r) = route(facade, &text_of(&row, "routeId").unwrap_or_default())? else {
            return Ok(None);
        };
        Ok(Some(advance(facade, &mut r)?))
    })
}

/// Revoke a route revision: every lease on it is revoked and the route is disabled until a new revision is ready.
/// Returns the new revocation sequence.
pub fn revoke_route(facade: &EntityFacade, route_id: &str) -> Result<Option<i64>, Error> {
    in_tx(facade, ROUTE, || {
        let Some(mut r) = route(facade, route_id)? else {
            return Ok(None);
        };
        let rows: Vec<EntityValue> = facade
            .find(LEASE)?
            .eq("routeId", Value::string(route_id))
            .for_update(true)
            .disable_authz()
            .list()?
            .iter()
            .cloned()
            .collect();
        for mut row in rows {
            if text_of(&row, "statusId").as_deref() != Some("revoked") {
                row.set("statusId", Value::string("revoked"));
                row.update(facade)?;
            }
        }
        r.set("enabled", Value::string("N"));
        Ok(Some(advance(facade, &mut r)?))
    })
}

/// A new credential revision is ready: enable the route on it.
pub fn activate_revision(facade: &EntityFacade, route_id: &str, revision: i64) -> Result<bool, Error> {
    in_tx(facade, ROUTE, || {
        let Some(mut r) = route(facade, route_id)? else {
            return Ok(false);
        };
        if revision <= int_of(&r, "revision").unwrap_or(0) {
            return Ok(false);
        }
        r.set("revision", Value::I64(revision));
        r.set("enabled", Value::string("Y"));
        r.update(facade)?;
        Ok(true)
    })
}
