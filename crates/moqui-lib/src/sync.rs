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

//! Lock guards and condition-variable waits that ignore poisoning, a process-wide install slot, and the abort check of a
//! blocking operation.
//!
//! A panic while a lock is held leaves the data as the panicking thread left it. Every lock here
//! guards state that stays usable after such a panic (maps, queues, counters), so the guard is taken
//! anyway rather than spreading the panic to every later caller.

use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock, TryLockError, WaitTimeoutResult};
use std::time::Duration;

#[cfg(debug_assertions)]
mod order;

/// The guards [`lock`], [`read`] and [`write`] give: the standard library's, and in a debug build ones that also tell
/// [`order`] when they are dropped. A signature names these, not `std::sync`'s.
#[cfg(debug_assertions)]
pub use order::{MutexGuard, RwLockReadGuard, RwLockWriteGuard};
#[cfg(not(debug_assertions))]
pub use std::sync::{MutexGuard, RwLockReadGuard, RwLockWriteGuard};

/// What a function here gives for the standard library's guard: the guard itself, but in a debug build.
#[cfg(not(debug_assertions))]
macro_rules! guarded {
    ($kind:ident, $guard:expr) => {
        $guard
    };
}
#[cfg(debug_assertions)]
macro_rules! guarded {
    ($kind:ident, $guard:expr) => {
        $kind::new($guard)
    };
}

/// Lock `mutex`, taking the guard of a poisoned lock too.
#[cfg_attr(debug_assertions, track_caller)]
pub fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    #[cfg(debug_assertions)]
    order::about_to_take::<T>();
    guarded!(MutexGuard, mutex.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Lock `mutex` when no one holds it, taking the guard of a poisoned lock too; none while another holds it.
pub fn try_lock<T: ?Sized>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    // it waits for nothing, so it may be taken in any order
    match mutex.try_lock() {
        Ok(guard) => Some(guarded!(MutexGuard, guard)),
        Err(TryLockError::Poisoned(poisoned)) => Some(guarded!(MutexGuard, poisoned.into_inner())),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// Read-lock `lock`, taking the guard of a poisoned lock too.
#[cfg_attr(debug_assertions, track_caller)]
pub fn read<T: ?Sized>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    #[cfg(debug_assertions)]
    order::about_to_take::<T>();
    guarded!(RwLockReadGuard, lock.read().unwrap_or_else(PoisonError::into_inner))
}

/// Write-lock `lock`, taking the guard of a poisoned lock too.
#[cfg_attr(debug_assertions, track_caller)]
pub fn write<T: ?Sized>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    #[cfg(debug_assertions)]
    order::about_to_take::<T>();
    guarded!(RwLockWriteGuard, lock.write().unwrap_or_else(PoisonError::into_inner))
}

/// Wait on `condvar`, taking the guard back from a poisoned lock too.
pub fn wait<'a, T>(condvar: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    #[cfg(debug_assertions)]
    let guard = guard.into_std();
    guarded!(MutexGuard, condvar.wait(guard).unwrap_or_else(PoisonError::into_inner))
}

/// Wait on `condvar` for at most `timeout`, taking the guard back from a poisoned lock too.
pub fn wait_timeout<'a, T>(
    condvar: &Condvar,
    guard: MutexGuard<'a, T>,
    timeout: Duration,
) -> (MutexGuard<'a, T>, WaitTimeoutResult) {
    #[cfg(debug_assertions)]
    let guard = guard.into_std();
    let (guard, waited) = condvar
        .wait_timeout(guard, timeout)
        .unwrap_or_else(PoisonError::into_inner);
    (guarded!(MutexGuard, guard), waited)
}

/// Wait on `condvar` while `waiting` answers true, for at most `timeout`, taking the guard back from a poisoned lock too.
pub fn wait_timeout_while<'a, T>(
    condvar: &Condvar,
    guard: MutexGuard<'a, T>,
    timeout: Duration,
    waiting: impl FnMut(&mut T) -> bool,
) -> (MutexGuard<'a, T>, WaitTimeoutResult) {
    #[cfg(debug_assertions)]
    let guard = guard.into_std();
    let (guard, waited) = condvar
        .wait_timeout_while(guard, timeout, waiting)
        .unwrap_or_else(PoisonError::into_inner);
    (guarded!(MutexGuard, guard), waited)
}

/// One installed implementation of `T` for the process, such as the client a host crate installs
/// for a core facade. Empty until [`InstallSlot::install`].
pub struct InstallSlot<T: ?Sized> {
    slot: RwLock<Option<Arc<T>>>,
}

impl<T: ?Sized> InstallSlot<T> {
    /// An empty slot, usable in a `static`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slot: RwLock::new(None),
        }
    }

    /// Use `value` from now on, replacing any installed before.
    pub fn install(&self, value: Arc<T>) {
        *write(&self.slot) = Some(value);
    }

    /// Remove the installed value.
    pub fn clear(&self) {
        *write(&self.slot) = None;
    }

    /// The installed value, if any.
    pub fn get(&self) -> Option<Arc<T>> {
        read(&self.slot).clone()
    }
}

impl<T: ?Sized> Default for InstallSlot<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether a blocking operation should stop: a check the operation makes between its waits (the abortable HTTP open,
/// `http::RestClient::open_abortable`, every 100 ms). Clones share the check.
#[derive(Clone)]
pub struct Abort(Arc<dyn Fn() -> bool + Send + Sync>);

impl Abort {
    /// An abort that stops when `check` answers true.
    pub fn new(check: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(check))
    }

    /// An abort that stops once `flag` is set.
    #[must_use]
    pub fn flag(flag: Arc<std::sync::atomic::AtomicBool>) -> Self {
        Self::new(move || flag.load(std::sync::atomic::Ordering::SeqCst))
    }

    /// Whether the operation should stop now.
    #[must_use]
    pub fn is_aborted(&self) -> bool {
        (self.0)()
    }
}

impl std::fmt::Debug for Abort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Abort").field(&self.is_aborted()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poisoned_lock_still_yields_its_guard() {
        let mutex = Arc::new(Mutex::new(1));
        let rw = Arc::new(RwLock::new(2));
        let (m, r) = (Arc::clone(&mutex), Arc::clone(&rw));
        let _ = std::thread::spawn(move || {
            let _held = m.lock().unwrap();
            let _written = r.write().unwrap();
            panic!("poison both");
        })
        .join();
        assert!(mutex.is_poisoned() && rw.is_poisoned());
        *lock(&mutex) += 1;
        *write(&rw) += 1;
        assert_eq!((*lock(&mutex), *read(&rw)), (2, 3));
        let condvar = Condvar::new();
        let (guard, waited) = wait_timeout(&condvar, lock(&mutex), Duration::from_millis(1));
        assert!(waited.timed_out());
        assert_eq!(*guard, 2);
    }

    #[test]
    fn install_slot_installs_replaces_and_clears() {
        trait Named: Send + Sync {
            fn name(&self) -> &'static str;
        }
        struct A;
        struct B;
        impl Named for A {
            fn name(&self) -> &'static str {
                "a"
            }
        }
        impl Named for B {
            fn name(&self) -> &'static str {
                "b"
            }
        }
        static SLOT: InstallSlot<dyn Named> = InstallSlot::new();
        assert!(SLOT.get().is_none());
        SLOT.install(Arc::new(A));
        assert_eq!(SLOT.get().map(|named| named.name()), Some("a"));
        SLOT.install(Arc::new(B));
        assert_eq!(SLOT.get().map(|named| named.name()), Some("b"));
        SLOT.clear();
        assert!(SLOT.get().is_none());
    }
}
