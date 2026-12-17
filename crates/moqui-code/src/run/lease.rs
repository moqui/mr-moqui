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

//! Fenced leases for harness runs (plan 28 §2, POC-REPORT H2).
//!
//! Harness runs in `moqui-code` keep their own supervisor instead of running on `moqui-llm`'s engine, while sharing
//! `AgentRun.leaseOwner`, `leaseExpireDate` and `leaseGeneration`. Every fresh claim or expired-lease takeover moves
//! `leaseGeneration` forward under the run row lock, which fences late runner batches ([`super::batch::commit`]) and
//! stale workers.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::{is_terminal, ACTIVE, RUN};
use crate::support::{in_tx, int_of, millis_of, stamp, text_of};

/// Default harness run lease duration (plan 28 §2: 60 s lease, 15 s renewal).
pub const DEFAULT_LEASE_MS: i64 = 60_000;
/// Renewal cadence for an active harness run lease (15 s).
pub const RENEW_MS: i64 = 15_000;

/// The lease owner identity of this node: the configured cluster node id, or `"local"` when unset.
#[must_use]
pub fn local_owner() -> String {
    let id = super::recovery::node();
    if id.is_empty() {
        "local".to_string()
    } else {
        id.to_string()
    }
}

pub(super) fn lock_run(facade: &EntityFacade, run_id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(RUN)?
        .eq("agentRunId", Value::string(run_id))
        .for_update(true)
        .disable_authz()
        .one()
}

/// Claim a harness run lease for `owner` at `now`, returning the active `leaseGeneration`.
///
/// - Returns `Ok(None)` when the run is missing, terminal, bound to a durable job (`durableJobRunId`), or held by
///   another owner whose lease has not expired (`leaseExpireDate > now`).
/// - Renewing an unexpired lease held by the same `owner` keeps the current `leaseGeneration`.
/// - Any fresh claim or takeover after expiry (`leaseExpireDate <= now`, including by the same owner) advances
///   `leaseGeneration` by 1 so any stale worker holding the prior generation is permanently fenced.
///
/// # Errors
///
/// A database error.
pub fn claim(facade: &EntityFacade, run_id: &str, owner: &str, lease_ms: i64, now: i64) -> Result<Option<i64>, Error> {
    if owner.trim().is_empty() || lease_ms <= 0 {
        return Ok(None);
    }
    in_tx(facade, RUN, || {
        let Some(mut row) = lock_run(facade, run_id)? else {
            return Ok(None);
        };
        if is_terminal(&text_of(&row, "statusId").unwrap_or_default()) {
            return Ok(None);
        }
        if text_of(&row, "durableJobRunId").is_some() {
            return Ok(None);
        }
        let holder = text_of(&row, "leaseOwner");
        let expires = millis_of(&row, "leaseExpireDate");
        let expired = expires.is_none_or(|exp| exp <= now);
        let live_same_owner = holder.as_deref() == Some(owner) && !expired;
        if !live_same_owner && holder.is_some() && !expired {
            return Ok(None);
        }
        let next_gen = int_of(&row, "leaseGeneration").unwrap_or(0) + i64::from(!live_same_owner);
        row.set("leaseOwner", Value::string(owner));
        row.set("leaseExpireDate", stamp(now + lease_ms));
        row.set("leaseGeneration", Value::I64(next_gen));
        row.update(facade)?;
        Ok(Some(next_gen))
    })
}

/// Renew an active lease held by `owner` at the exact `generation`. Returns `false` if the run ended, the lease
/// expired, or another worker took over.
///
/// # Errors
///
/// A database error.
pub fn renew(
    facade: &EntityFacade,
    run_id: &str,
    owner: &str,
    generation: i64,
    lease_ms: i64,
    now: i64,
) -> Result<bool, Error> {
    if lease_ms <= 0 {
        return Ok(false);
    }
    in_tx(facade, RUN, || {
        let Some(mut row) = lock_run(facade, run_id)? else {
            return Ok(false);
        };
        if is_terminal(&text_of(&row, "statusId").unwrap_or_default()) {
            return Ok(false);
        }
        if text_of(&row, "leaseOwner").as_deref() != Some(owner) {
            return Ok(false);
        }
        if int_of(&row, "leaseGeneration") != Some(generation) {
            return Ok(false);
        }
        if millis_of(&row, "leaseExpireDate").is_none_or(|exp| exp <= now) {
            return Ok(false);
        }
        row.set("leaseExpireDate", stamp(now + lease_ms));
        row.update(facade)?;
        Ok(true)
    })
}

/// Whether `owner` still holds the live lease on `run_id` at `generation` at `now`.
///
/// # Errors
///
/// A database error.
pub fn held(facade: &EntityFacade, run_id: &str, owner: &str, generation: i64, now: i64) -> Result<bool, Error> {
    let Some(row) = facade
        .find(RUN)?
        .eq("agentRunId", Value::string(run_id))
        .disable_authz()
        .one()?
    else {
        return Ok(false);
    };
    Ok(owns(&row, owner, generation, now))
}

pub(super) fn owns(row: &EntityValue, owner: &str, generation: i64, now: i64) -> bool {
    text_of(row, "leaseOwner").as_deref() == Some(owner)
        && int_of(row, "leaseGeneration") == Some(generation)
        && millis_of(row, "leaseExpireDate").is_some_and(|exp| exp > now)
        && text_of(row, "durableJobRunId").is_none()
        && !is_terminal(&text_of(row, "statusId").unwrap_or_default())
}

/// Release a lease held by `owner` at `generation`. Keeps `leaseGeneration` monotonic (never resets it).
/// Returns `true` when this call released the lease.
///
/// # Errors
///
/// A database error.
pub fn release(facade: &EntityFacade, run_id: &str, owner: &str, generation: i64) -> Result<bool, Error> {
    in_tx(facade, RUN, || {
        let Some(mut row) = lock_run(facade, run_id)? else {
            return Ok(false);
        };
        if text_of(&row, "leaseOwner").as_deref() != Some(owner) || int_of(&row, "leaseGeneration") != Some(generation)
        {
            return Ok(false);
        }
        row.set("leaseOwner", Value::Null);
        row.set("leaseExpireDate", Value::Null);
        row.update(facade)?;
        Ok(true)
    })
}

/// Active harness runs whose lease has expired at `now` (`leaseExpireDate <= now`).
///
/// # Errors
///
/// A database error.
pub fn expired_runs(facade: &EntityFacade, now: i64) -> Result<Vec<EntityValue>, Error> {
    let rows = facade
        .find(RUN)?
        .condition(Condition::is_in(
            "statusId",
            ACTIVE.iter().map(|s| Value::string(*s)).collect(),
        ))
        .condition(Condition::is_not_null("harnessThreadId"))
        .condition(Condition::is_null("durableJobRunId"))
        .condition(Condition::is_not_null("leaseExpireDate"))
        .disable_authz()
        .list()?;
    Ok(rows
        .iter()
        .filter(|row| millis_of(row, "leaseExpireDate").is_some_and(|exp| exp <= now))
        .cloned()
        .collect())
}

#[cfg(test)]
#[path = "lease_tests.rs"]
mod tests;
