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

//! Fencing leases on shared state (plan 06 §8.2). A writer acquires a short lease on a resource, then names its
//! generation on every write. A write locks the lease row in its own transaction and checks the exact holder,
//! generation and expiry ([`check`]). A run kill advances every lease the run holds ([`revoke_holder`]), so a delayed
//! write of the killed run loses even when its process still runs.
//!
//! The caller derives the holder (`run:<id>` or `user:<id>`) from the authenticated caller, never from the request.
//! Time is the server's clock.

use moqui_core::entity::EntityFacade;
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::support::{in_tx, int_of, millis_of, stamp, text_of};

pub(crate) const LEASE: &str = "moqui.agent.code.AgentStateLease";

/// The lease time.
pub const LEASE_MS: i64 = 15_000;

/// A held lease: the token a writer names on each write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    pub resource_kind: String,
    pub resource_id: String,
    pub holder: String,
    pub generation: i64,
    pub expire_ms: i64,
}

/// Why a lease call or a fenced write is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaseRefusal {
    /// Another writer holds an active lease until `expire_ms`.
    Busy { expire_ms: i64 },
    /// The token does not match the row: another generation, holder, or an expired lease.
    Stale,
}

impl LeaseRefusal {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Busy { .. } => "LeaseBusy",
            Self::Stale => "StaleLease",
        }
    }
}

fn lock(facade: &EntityFacade, kind: &str, id: &str) -> Result<Option<moqui_core::entity::EntityValue>, Error> {
    facade
        .find(LEASE)?
        .eq("resourceKind", Value::string(kind))
        .eq("resourceId", Value::string(id))
        .for_update(true)
        .disable_authz()
        .one()
}

fn ensure_row(facade: &EntityFacade, kind: &str, id: &str) -> Result<(), Error> {
    if facade
        .find(LEASE)?
        .eq("resourceKind", Value::string(kind))
        .eq("resourceId", Value::string(id))
        .disable_authz()
        .one()?
        .is_some()
    {
        return Ok(());
    }
    let tx = facade.transactions_for(LEASE)?;
    let _ = tx.run(TransactionAttribute::ForceNew, None, || {
        let mut row = facade.make_value(LEASE)?;
        row.set("resourceKind", Value::string(kind));
        row.set("resourceId", Value::string(id));
        row.set("generation", Value::I64(0));
        row.create(facade)
    });
    Ok(())
}

/// Acquire the lease on a resource for `holder` at server time `now`. A free or expired lease moves to the next
/// generation. The current holder of an active lease gets its token again.
///
/// # Errors
///
/// A database error.
pub fn acquire(
    facade: &EntityFacade,
    kind: &str,
    id: &str,
    holder: &str,
    now: i64,
) -> Result<Result<Lease, LeaseRefusal>, Error> {
    ensure_row(facade, kind, id)?;
    in_tx(facade, LEASE, || {
        let mut row = match lock(facade, kind, id)? {
            Some(row) => row,
            None => {
                ensure_row(facade, kind, id)?;
                lock(facade, kind, id)?.ok_or_else(|| Error::new(format!("state lease {kind}/{id} was not created")))?
            }
        };
        let generation = int_of(&row, "generation").unwrap_or_default();
        let expire = millis_of(&row, "expireDate").unwrap_or_default();
        match text_of(&row, "holderId") {
            Some(current) if expire > now && current == holder => {
                return Ok(Ok(token(kind, id, holder, generation, expire)));
            }
            Some(_) if expire > now => return Ok(Err(LeaseRefusal::Busy { expire_ms: expire })),
            _ => {}
        }
        let next = generation + 1;
        row.set("holderId", Value::string(holder));
        row.set("generation", Value::I64(next));
        row.set("expireDate", stamp(now + LEASE_MS));
        row.update(facade)?;
        Ok(Ok(token(kind, id, holder, next, now + LEASE_MS)))
    })
}

fn token(kind: &str, id: &str, holder: &str, generation: i64, expire_ms: i64) -> Lease {
    Lease {
        resource_kind: kind.to_string(),
        resource_id: id.to_string(),
        holder: holder.to_string(),
        generation,
        expire_ms,
    }
}

/// Lock the lease row and check `lease` against it. Call it inside the write's transaction, before the write.
///
/// # Errors
///
/// A database error.
pub fn check(facade: &EntityFacade, lease: &Lease, now: i64) -> Result<Result<(), LeaseRefusal>, Error> {
    // joins the write's transaction; the row lock lasts until that transaction ends
    in_tx(facade, LEASE, || {
        let Some(row) = lock(facade, &lease.resource_kind, &lease.resource_id)? else {
            return Ok(Err(LeaseRefusal::Stale));
        };
        let live = text_of(&row, "holderId").as_deref() == Some(lease.holder.as_str())
            && int_of(&row, "generation") == Some(lease.generation)
            && millis_of(&row, "expireDate").is_some_and(|expire| expire > now);
        Ok(if live { Ok(()) } else { Err(LeaseRefusal::Stale) })
    })
}

/// Extend an active lease by [`LEASE_MS`] from `now`.
///
/// # Errors
///
/// A database error.
pub fn renew(facade: &EntityFacade, lease: &Lease, now: i64) -> Result<Result<Lease, LeaseRefusal>, Error> {
    in_tx(facade, LEASE, || {
        if let Err(refusal) = check(facade, lease, now)? {
            return Ok(Err(refusal));
        }
        let mut row = lock(facade, &lease.resource_kind, &lease.resource_id)?
            .ok_or_else(|| Error::new("the lease row is gone"))?;
        row.set("expireDate", stamp(now + LEASE_MS));
        row.update(facade)?;
        Ok(Ok(Lease {
            expire_ms: now + LEASE_MS,
            ..lease.clone()
        }))
    })
}

/// Release a held lease: clear the holder and advance the generation.
///
/// # Errors
///
/// A database error.
pub fn release(facade: &EntityFacade, lease: &Lease, now: i64) -> Result<Result<(), LeaseRefusal>, Error> {
    in_tx(facade, LEASE, || {
        if let Err(refusal) = check(facade, lease, now)? {
            return Ok(Err(refusal));
        }
        let mut row = lock(facade, &lease.resource_kind, &lease.resource_id)?
            .ok_or_else(|| Error::new("the lease row is gone"))?;
        free(&mut row, lease.generation);
        row.update(facade)?;
        Ok(Ok(()))
    })
}

fn free(row: &mut moqui_core::entity::EntityValue, generation: i64) {
    row.set("holderId", Value::Null);
    row.set("expireDate", Value::Null);
    row.set("generation", Value::I64(generation + 1));
}

/// The kill fence: clear and advance every lease `holder` holds, in the caller's kill transaction. Returns the count.
///
/// # Errors
///
/// A database error.
pub fn revoke_holder(facade: &EntityFacade, holder: &str) -> Result<usize, Error> {
    in_tx(facade, LEASE, || {
        let rows = facade
            .find(LEASE)?
            .eq("holderId", Value::string(holder))
            .order_by("resourceKind", false)
            .order_by("resourceId", false)
            .for_update(true)
            .disable_authz()
            .list()?;
        let mut count = 0;
        for mut row in rows.into_values() {
            let generation = int_of(&row, "generation").unwrap_or_default();
            free(&mut row, generation);
            row.update(facade)?;
            count += 1;
        }
        Ok(count)
    })
}

#[cfg(test)]
#[path = "state_lease_tests.rs"]
pub(crate) mod tests;
