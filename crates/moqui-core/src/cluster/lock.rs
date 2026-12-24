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

//! Scoped locks for independent leases and transaction-only serialization.
//! Lease changes commit on reserve connections. Only a capability from the current claim can renew or release it.

use std::time::Duration;

use moqui_db::sql::{self, Condition, FieldRef, LimitOffset};
use moqui_lib::object::Value;

use super::conditional::{update_where, Commit};
use crate::context::Error;
use crate::entity::direct;
use crate::entity::EntityFacade;
use crate::user::{stamp_value, value_millis};

pub const ENTITY: &str = "moqui.server.NamedLock";

/// The scope is a code-owned constant. No script supplies arbitrary scopes.
#[derive(Clone, Copy)]
pub struct Name<'a> {
    scope: &'static str,
    key: &'a str,
}

#[derive(Debug)]
pub struct Holder {
    pub owner: String,
    pub token: String,
    pub claimed: i64,
    pub expires: i64,
}

pub fn token() -> Result<String, Error> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|err| Error::new(format!("cannot allocate a lease token: {err}")))?;
    Ok(moqui_lib::codec::hex_encode(&bytes))
}

fn until(now: i64, ttl: Duration) -> Value {
    stamp_value(now.saturating_add(i64::try_from(ttl.as_millis()).unwrap_or(i64::MAX)))
}

impl<'a> Name<'a> {
    pub const fn new(scope: &'static str, key: &'a str) -> Self {
        Self { scope, key }
    }

    fn condition(self) -> Condition {
        Condition::and(vec![
            Condition::equals("lockScope", Value::string(self.scope)),
            Condition::equals("lockKey", Value::string(self.key)),
        ])
    }

    fn owned(self, token: &str) -> Condition {
        Condition::and(vec![
            self.condition(),
            Condition::equals("leaseToken", Value::string(token)),
        ])
    }

    /// Make the initial free row. Duplicate key conflicts are harmless. All other errors propagate.
    pub fn ensure(self, facade: &EntityFacade, now: i64) -> Result<(), Error> {
        let columns = ["lockScope", "lockKey", "lastUpdatedStamp"];
        let (insert, safe, tx) = facade.with_group(ENTITY, |def, dialect, _, tx| {
            let safe = sql::supports_insert_if_missing(dialect);
            let statement = if safe {
                sql::insert_if_missing(def, dialect, &columns)?
            } else {
                sql::insert(def, dialect, &columns)?
            };
            Ok((statement, safe, tx.clone()))
        })?;
        let _kept = direct::keep(ENTITY);
        let result = tx.with_reserve(|conn| {
            conn.execute(
                &insert,
                &[Value::string(self.scope), Value::string(self.key), stamp_value(now)],
            )
        });
        if let Err(err) = result {
            if safe || self.read(facade)?.is_none() {
                return Err(err.into());
            }
        }
        Ok(())
    }

    /// Try once. A new claim always has a new token, including when the owner is unchanged.
    pub fn claim(self, facade: &EntityFacade, owner: &str, ttl: Duration) -> Result<Option<Holder>, Error> {
        let now = super::db_now(facade);
        let token = token()?;
        if !self.claim_at(facade, owner, &token, now, ttl)? {
            return Ok(None);
        }
        Ok(Some(Holder {
            owner: owner.into(),
            token,
            claimed: now,
            expires: value_millis(&until(now, ttl)).unwrap_or(now),
        }))
    }

    /// For holders with their own token generator and bounded read of the database clock (Git).
    pub fn claim_at(
        self,
        facade: &EntityFacade,
        owner: &str,
        token: &str,
        now: i64,
        ttl: Duration,
    ) -> Result<bool, Error> {
        if owner.is_empty() || token.is_empty() || self.key.is_empty() {
            return Err(Error::new("A lease requires a key, owner and token"));
        }
        let free = Condition::or(vec![
            Condition::is_null("leaseToken"),
            Condition::less_equal("leaseExpireDate", stamp_value(now)),
        ]);
        let fields = [
            ("leaseOwner", Value::string(owner)),
            ("leaseToken", Value::string(token)),
            ("claimedDate", stamp_value(now)),
            ("leaseExpireDate", until(now, ttl)),
        ];
        let condition = Condition::and(vec![self.condition(), free]);
        let take = || update_where(facade, ENTITY, &fields, &condition, Commit::Own);
        if take()? > 0 {
            return Ok(true);
        }
        if self.read(facade)?.is_some() {
            return Ok(false);
        }
        self.ensure(facade, now)?;
        Ok(take()? > 0)
    }

    pub fn renew(self, facade: &EntityFacade, token: &str, ttl: Duration) -> Result<bool, Error> {
        self.renew_at(facade, token, super::db_now(facade), ttl, None)
    }

    pub fn renew_at(
        self,
        facade: &EntityFacade,
        token: &str,
        now: i64,
        ttl: Duration,
        limit: Option<Duration>,
    ) -> Result<bool, Error> {
        let condition = Condition::and(vec![
            self.owned(token),
            Condition::greater("leaseExpireDate", stamp_value(now)),
        ]);
        let commit = limit.map_or(Commit::Own, Commit::OwnWithin);
        Ok(update_where(
            facade,
            ENTITY,
            &[("leaseExpireDate", until(now, ttl))],
            &condition,
            commit,
        )? > 0)
    }

    pub fn check(self, facade: &EntityFacade, token: &str) -> Result<bool, Error> {
        let holder = self.holder(facade)?;
        Ok(holder.is_some_and(|h| {
            moqui_lib::codec::constant_time_eq(h.token.as_bytes(), token.as_bytes())
                && h.expires > super::db_now(facade)
        }))
    }

    pub fn release(self, facade: &EntityFacade, token: &str) -> Result<bool, Error> {
        let condition = self.owned(token);
        if DELETED_ON_RELEASE.contains(&self.scope) {
            let (stmt, tx) = facade.with_group(ENTITY, |def, dialect, _, tx| {
                Ok((sql::delete(def, dialect, Some(&condition))?, tx.clone()))
            })?;
            let _kept = direct::keep(ENTITY);
            return Ok(tx.with_reserve(|conn| conn.execute(&stmt.sql, &stmt.params))? > 0);
        }
        let fields = [
            ("leaseOwner", Value::Null),
            ("leaseToken", Value::Null),
            ("leaseExpireDate", Value::Null),
        ];
        Ok(update_where(facade, ENTITY, &fields, &condition, Commit::Own)? > 0)
    }

    fn read(self, facade: &EntityFacade) -> Result<Option<crate::driver::DbRow>, Error> {
        let fields = ["leaseOwner", "leaseToken", "claimedDate", "leaseExpireDate"].map(FieldRef::new);
        let (stmt, tx) = facade.with_group(ENTITY, |def, dialect, _, tx| {
            Ok((
                sql::select(
                    def,
                    dialect,
                    &fields,
                    Some(&self.condition()),
                    &[],
                    LimitOffset::default(),
                )?,
                tx.clone(),
            ))
        })?;
        Ok(tx.with_reserve(|conn| conn.query(&stmt.sql, &stmt.params))?.pop())
    }

    /// Whether the row is there, held or free: for a scope whose row is a mark ([`Name::ensure`] sets it).
    pub fn exists(self, facade: &EntityFacade) -> Result<bool, Error> {
        Ok(self.read(facade)?.is_some())
    }

    /// Delete the row whoever holds it: a mark's, never a lock's.
    pub fn remove(self, facade: &EntityFacade) -> Result<(), Error> {
        let (stmt, tx) = facade.with_group(ENTITY, |def, dialect, _, tx| {
            Ok((sql::delete(def, dialect, Some(&self.condition()))?, tx.clone()))
        })?;
        let _kept = direct::keep(ENTITY);
        tx.with_reserve(|conn| conn.execute(&stmt.sql, &stmt.params))?;
        Ok(())
    }

    /// Includes an expired holder for diagnosis. Never use this alone to authorize a write.
    pub fn holder(self, facade: &EntityFacade) -> Result<Option<Holder>, Error> {
        Ok(self.read(facade)?.and_then(|row| {
            Some(Holder {
                owner: row.get("leaseOwner")?.as_str()?.into(),
                token: row.get("leaseToken")?.as_str()?.into(),
                claimed: value_millis(row.get("claimedDate")?)?,
                expires: value_millis(row.get("leaseExpireDate")?)?,
            })
        }))
    }

    pub fn lock_in_transaction(self, facade: &EntityFacade) -> Result<(), Error> {
        facade.lock_named_row(self.scope, self.key).map_err(Into::into)
    }
}

/// The scopes whose rows a release deletes, as each key is used once (an order, a scope run, a zip), and that
/// [`cleanup`] removes when they lapsed without a release. One list, so a scope is never released by delete without
/// being cleaned up, or released by clearing and kept forever.
const DELETED_ON_RELEASE: [&str; 3] = ["AcmeOrder", "MonitorScope", "ShareZip"];

/// The maintenance job uses conditional deletes so a renewed or replaced lock is never removed by key alone.
pub fn cleanup(facade: &EntityFacade) {
    let before = super::db_now(facade).saturating_sub(86_400_000);
    for scope in DELETED_ON_RELEASE {
        let condition = Condition::and(vec![
            Condition::equals("lockScope", Value::string(scope)),
            Condition::less("leaseExpireDate", stamp_value(before)),
        ]);
        let result = facade.with_group(ENTITY, |def, dialect, _, tx| {
            let stmt = sql::delete(def, dialect, Some(&condition))?;
            tx.with_reserve(|conn| conn.execute(&stmt.sql, &stmt.params))
        });
        if let Err(err) = result {
            tracing::error!(%err,scope,"expired lease cleanup failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_claims_fence_old_tokens_on_reentry_and_expiry() {
        let facade = crate::testing::open();
        let name = Name::new("GitLease", "same");
        let other = Name::new("ServiceSemaphore", "same");
        let ttl = Duration::from_secs(10);
        let first = name.claim(&facade, "a", ttl).unwrap().unwrap();
        assert!(name.check(&facade, &first.token).unwrap());
        assert!(name.claim(&facade, "b", ttl).unwrap().is_none());
        let independent = other.claim(&facade, "b", ttl).unwrap().unwrap();
        assert!(name.renew(&facade, &first.token, ttl).unwrap());
        let next = first.claimed + 60_000;
        assert!(!name.renew_at(&facade, &first.token, next, ttl, None).unwrap());
        assert!(name.claim_at(&facade, "a", "second", next, ttl).unwrap());
        assert!(!name.release(&facade, &first.token).unwrap());
        assert!(!name.check(&facade, &first.token).unwrap());
        assert_eq!(name.holder(&facade).unwrap().unwrap().token, "second");
        assert!(name.release(&facade, "second").unwrap());
        assert!(other.check(&facade, &independent.token).unwrap());
        assert!(name.lock_in_transaction(&facade).is_err());
    }

    #[test]
    fn cleanup_leaves_other_scopes_and_the_current_holder_alone() {
        let facade = crate::testing::open();
        let old = super::super::db_now(&facade) - 172_800_000;
        let ttl = Duration::from_secs(10);
        let short = Name::new("ShareZip", "key");
        let long = Name::new("GitLease", "key");
        for name in [short, long] {
            assert!(name.claim_at(&facade, "a", "old", old, ttl).unwrap());
        }
        let live = Name::new("MonitorScope", "key");
        let current = live.claim(&facade, "b", ttl).unwrap().unwrap();
        cleanup(&facade);
        assert!(short.holder(&facade).unwrap().is_none());
        assert!(long.holder(&facade).unwrap().is_some());
        assert!(live.check(&facade, &current.token).unwrap());
    }
}
