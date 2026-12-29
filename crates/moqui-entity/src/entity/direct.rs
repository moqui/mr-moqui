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

//! Statements on the database itself while a sim is open on the thread.
//!
//! A sim holds its writes in its own copy because every entity write goes by the write gate
//! ([`super::cache::gate_write`]). Code that writes with a statement of its own, on a transaction's connection or a
//! reserve one, goes by no gate, and its row would be real. So the connection such code gets in a sim only reads: the
//! transaction manager hands it out wrapped ([`ReadsOnly`]), and a statement that may write is refused, by the fence
//! where there is one ([`super::fence::Effect::Sql`]), so a preview names what it could not simulate. The overlay's own
//! manager ([`TransactionManager::set_overlay`](crate::transaction::TransactionManager)) is not wrapped, nor the
//! statements of the entity layer, which the gate let through.
//!
//! What a sim leaves on the database by design is written there under [`keep`]: its bookkeeping
//! ([`super::cache::SIM_PRODUCTION_ENTITIES`]) and the leases of `moqui.server.NamedLock`, which keep two workers off one
//! piece of work and hold nobody's data.

use std::cell::Cell;
use std::marker::PhantomData;
use std::time::Duration;

use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::{cache, fence};
use crate::driver::{DbCancel, DbConnection, DbRow};

thread_local! {
    /// [`Kept`] scopes open on this thread.
    static KEPT: Cell<u32> = const { Cell::new(0) };
}

/// While it is held, statements on this thread write to the database in a sim too.
#[must_use = "the statements are refused in a sim once the guard drops"]
pub struct Kept(PhantomData<*const ()>);

impl Drop for Kept {
    fn drop(&mut self) {
        KEPT.with(|kept| kept.set(kept.get().saturating_sub(1)));
    }
}

/// For the statements of code that writes rows of `full_name` itself: `Some` when a sim leaves that entity on the
/// database, and the statements run while it is held; `None` for every other, whose statements a sim refuses.
pub fn keep(full_name: &str) -> Option<Kept> {
    let kept = full_name == "moqui.server.NamedLock" || cache::SIM_PRODUCTION_ENTITIES.contains(&full_name);
    kept.then(|| {
        KEPT.with(|kept| kept.set(kept.get() + 1));
        Kept(PhantomData)
    })
}

/// Whether a connection handed out on this thread only reads.
pub(crate) fn reads_only() -> bool {
    cache::sim_flag() && KEPT.with(Cell::get) == 0
}

/// Refuse a statement that may write. A setting of the transaction alone (`SET LOCAL`) writes nothing.
///
/// # Errors
///
/// Returns the refusal, the fence's where the thread is fenced.
pub(crate) fn check(sql: &str) -> Result<(), Error> {
    if fence::only_reads(sql) || is_local_setting(sql) {
        return Ok(());
    }
    let shown = fence::shown_sql(sql);
    fence::check_effect(fence::Effect::Sql, &shown)?;
    Err(Error::new(format!(
        "A statement on the database itself does not run in a sim, which writes only to its own copy: {shown}"
    )))
}

fn is_local_setting(sql: &str) -> bool {
    let mut words = sql.split_ascii_whitespace();
    words.next().is_some_and(|word| word.eq_ignore_ascii_case("set"))
        && words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("local") || word.eq_ignore_ascii_case("transaction"))
        && !sql.contains(';')
}

/// A connection of the database that runs what only reads ([`check`]).
pub(crate) struct ReadsOnly<'a>(pub(crate) &'a mut dyn DbConnection);

impl DbConnection for ReadsOnly<'_> {
    fn execute(&mut self, sql: &str, params: &[Value]) -> Result<u64, Error> {
        check(sql)?;
        self.0.execute(sql, params)
    }

    fn finish_deferred(&mut self) -> Result<(), Error> {
        self.0.finish_deferred()
    }

    fn query(&mut self, sql: &str, params: &[Value]) -> Result<Vec<DbRow>, Error> {
        check(sql)?;
        self.0.query(sql, params)
    }

    fn query_once(&mut self, sql: &str, params: &[Value]) -> Result<Vec<DbRow>, Error> {
        check(sql)?;
        self.0.query_once(sql, params)
    }

    fn open_stream(&mut self, sql: &str, params: &[Value]) -> Result<(), Error> {
        check(sql)?;
        self.0.open_stream(sql, params)
    }

    fn next_row(&mut self) -> Result<Option<DbRow>, Error> {
        self.0.next_row()
    }

    fn close_stream(&mut self) -> Result<(), Error> {
        self.0.close_stream()
    }

    fn stream_open(&self) -> bool {
        self.0.stream_open()
    }

    fn is_closed(&self) -> bool {
        self.0.is_closed()
    }

    fn begin(&mut self) -> Result<(), Error> {
        self.0.begin()
    }

    fn commit(&mut self) -> Result<(), Error> {
        self.0.commit()
    }

    fn rollback(&mut self) -> Result<(), Error> {
        self.0.rollback()
    }

    fn savepoint(&mut self, name: &str) -> Result<(), Error> {
        self.0.savepoint(name)
    }

    fn savepoint_behind(&mut self, name: &str) -> Result<(), Error> {
        self.0.savepoint_behind(name)
    }

    fn rollback_to_savepoint(&mut self, name: &str) -> Result<(), Error> {
        self.0.rollback_to_savepoint(name)
    }

    fn release_savepoint(&mut self, name: &str) -> Result<(), Error> {
        self.0.release_savepoint(name)
    }

    fn canceller(&self) -> Box<dyn DbCancel> {
        self.0.canceller()
    }

    fn backend_id(&self) -> Option<i64> {
        self.0.backend_id()
    }

    fn set_transaction_read_only(&mut self) -> Result<(), Error> {
        self.0.set_transaction_read_only()
    }

    fn set_application_name(&mut self, name: &str) -> Result<(), Error> {
        self.0.set_application_name(name)
    }

    fn returns_rows(&mut self, sql: &str) -> Result<Option<bool>, Error> {
        self.0.returns_rows(sql)
    }

    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> Result<(), Error> {
        self.0.set_read_timeout(timeout)
    }

    fn set_statement_timeout(&mut self, remaining: Option<Duration>) -> Result<(), Error> {
        self.0.set_statement_timeout(remaining)
    }
}
