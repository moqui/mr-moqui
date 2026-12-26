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

//! In a debug build (a developer's and the tests'), the order in which locks are taken: a thread that takes a lock while it
//! holds another says that the one comes after the other, and a thread that takes the two the other way round panics, where it
//! could wait for ever once both run at the same moment (OWASP ASVS v5.0.0-15.4.3). So a test that never meets the
//! deadlock still fails for it. A release build has none of this.
//!
//! A lock is told by the type it guards, so the places that take one need no name for it. That holds for a type of this
//! repository (`moqui_core::user::session::SessionTable`), or one with such a type in it; one like `()` or
//! `HashMap<String, usize>`, which guards many different things, is not looked at, and neither are two locks of one type, whose order goes by something else (an id).
//! Locks taken with `Mutex::lock` itself, the async ones and the database's are not seen.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::panic::Location;
use std::sync::{Mutex, PoisonError};

/// The type a lock guards.
type Name = &'static str;

thread_local! {
    /// The locks this thread holds, the last taken last.
    static HELD: RefCell<Vec<Name>> = const { RefCell::new(Vec::new()) };
}

/// Each pair of locks that was taken one while the other was held, (held, taken), and where the second was taken first.
static SEEN: Mutex<Option<HashMap<(Name, Name), &'static Location<'static>>>> = Mutex::new(None);

/// Whether the type `name` stands for one lock: a type of this repository's own is in it.
fn is_told(name: Name) -> bool {
    name.contains("moqui_")
}

/// Before this thread waits for the lock of a `T`.
///
/// # Panics
///
/// Another thread, or this one, took it before one of those held here.
#[track_caller]
pub(super) fn about_to_take<T: ?Sized>() {
    let taken = std::any::type_name::<T>();
    if !is_told(taken) {
        return;
    }
    let held = HELD.try_with(|held| held.borrow().clone()).unwrap_or_default();
    if held.is_empty() || held.contains(&taken) {
        return;
    }
    let here = Location::caller();
    let mut opposite = None;
    {
        let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        let seen = seen.get_or_insert_with(HashMap::new);
        for held in held {
            opposite = opposite.or_else(|| seen.get(&(taken, held)).map(|place| (held, *place)));
            seen.entry((held, taken)).or_insert(here);
        }
    }
    // a thread that is panicking already runs its drops: a second panic would end the process
    if let Some((held, place)) = opposite.filter(|_| !std::thread::panicking()) {
        panic!(
            "lock order: {taken} is taken at {here} while {held} is held, and {place} took {held} while {taken} was held; \
             two threads that do both at once wait for each other. Take them in one order, or let the first go"
        );
    }
}

fn hold(name: Name) {
    if is_told(name) {
        let _ = HELD.try_with(|held| held.borrow_mut().push(name));
    }
}

fn let_go(name: Name) {
    if is_told(name) {
        let _ = HELD.try_with(|held| {
            let mut held = held.borrow_mut();
            if let Some(at) = held.iter().rposition(|other| *other == name) {
                held.remove(at);
            }
        });
    }
}

/// Lets the lock go in [`HELD`]. A part of a guard and not its own `Drop`, so a guard can be taken apart.
struct Held(Name);

impl Drop for Held {
    fn drop(&mut self) {
        let_go(self.0);
    }
}

macro_rules! guard {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[must_use = "the lock is let go at once when its guard is not kept"]
        pub struct $name<'a, T: ?Sized> {
            guard: std::sync::$name<'a, T>,
            _held: Held,
        }

        impl<'a, T: ?Sized> $name<'a, T> {
            pub(super) fn new(guard: std::sync::$name<'a, T>) -> Self {
                let name = std::any::type_name::<T>();
                hold(name);
                Self { guard, _held: Held(name) }
            }
        }

        impl<T: ?Sized> Deref for $name<'_, T> {
            type Target = T;
            fn deref(&self) -> &T {
                &self.guard
            }
        }

        impl<T: ?Sized + std::fmt::Debug> std::fmt::Debug for $name<'_, T> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.guard.fmt(f)
            }
        }

        impl<T: ?Sized + std::fmt::Display> std::fmt::Display for $name<'_, T> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.guard.fmt(f)
            }
        }
    };
}

guard! {
    /// [`std::sync::MutexGuard`], which tells when it is dropped.
    MutexGuard
}
guard! {
    /// [`std::sync::RwLockReadGuard`], which tells when it is dropped.
    RwLockReadGuard
}
guard! {
    /// [`std::sync::RwLockWriteGuard`], which tells when it is dropped.
    RwLockWriteGuard
}

impl<'a, T: ?Sized> MutexGuard<'a, T> {
    /// The guard for a wait, in which the lock is not held.
    pub(super) fn into_std(self) -> std::sync::MutexGuard<'a, T> {
        self.guard
    }
}

impl<T: ?Sized> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.guard
    }
}

impl<T: ?Sized> DerefMut for RwLockWriteGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.guard
    }
}

#[cfg(test)]
#[path = "order_tests.rs"]
mod tests;
