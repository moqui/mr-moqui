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

//! Transaction-scoped NamedLock rows shared by the grant writer and framework services.

use super::{EntityFacade, Error, Value};

const LOCK: &str = "moqui.server.NamedLock";

impl EntityFacade {
    /// Lock one scope and key until the caller's transaction ends. A lease and a transaction row
    /// lock use separate scopes. Callers choose a fixed scope and supply a business key.
    pub fn lock_named_row(&self, scope: &'static str, key: &str) -> Result<(), Error> {
        let tx = self.transactions_for(LOCK)?;
        if !tx.in_transaction() {
            return Err(Error::new("Named row locking requires an active transaction"));
        }
        crate::entity::fence::check_lock(scope)?;
        // A simulation owns a private overlay: it takes no lock on the live database, except of a scope whose rows the
        // sim leaves on production (the quota lock of a provider call, whose reservation is written there), and the
        // NamedLock table is never written in the overlay, so the find below reads the real row.
        if self.sim_active() && !crate::entity::cache::SIM_PRODUCTION_LOCK_SCOPES.contains(&scope) {
            return Ok(());
        }
        // Materialize even a missing row on this connection now. A deferred or pipeline insert cannot
        // serialize the check that follows it, and a duplicate-key error would abort a PG transaction.
        self.check_table_runtime(LOCK);
        let sql = self.with_entity(LOCK, |entity, dialect, _| {
            moqui_db::sql::insert_if_missing(entity, dialect, &["lockScope", "lockKey", "lastUpdatedStamp"])
        })?;
        let scope = Value::string(scope);
        let key = Value::string(key);
        super::execute_own_tx(&tx, &sql, &[scope.clone(), key.clone(), self.write_stamp(LOCK)])?;
        self.find(LOCK)?
            .eq("lockScope", scope)
            .eq("lockKey", key)
            .for_update(true)
            .use_cache(false)
            .disable_authz()
            .one()?
            .ok_or_else(|| Error::new("Cannot lock NamedLock row"))?;
        Ok(())
    }
}
