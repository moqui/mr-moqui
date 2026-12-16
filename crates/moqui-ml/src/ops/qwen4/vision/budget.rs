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

//! A bound on the memory images are decoded in, for the whole process: each takes a permit of what it needs at most, and
//! waits for the others' when there is not that much left. Eight people's large photos at once wait their turn and do not
//! add up.

use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Bytes shared by those who hold a [`Permit`] of some.
pub(super) struct Budget {
    bytes: u64,
    taken: Mutex<u64>,
    freed: Condvar,
}

/// Some of a budget's bytes, given back when dropped.
pub(super) struct Permit<'a> {
    budget: &'a Budget,
    bytes: u64,
}

impl Budget {
    pub(super) const fn new(bytes: u64) -> Self {
        Budget {
            bytes,
            taken: Mutex::new(0),
            freed: Condvar::new(),
        }
    }

    /// `bytes` of it, waiting at most `wait` for them; `None` when there were not that many by then (or ever).
    pub(super) fn take(&self, bytes: u64, wait: Duration) -> Option<Permit<'_>> {
        let until = Instant::now() + wait;
        let mut taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        while bytes > self.bytes.saturating_sub(*taken) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || bytes > self.bytes {
                return None;
            }
            let woken = self.freed.wait_timeout(taken, left);
            taken = woken.unwrap_or_else(PoisonError::into_inner).0;
        }
        *taken += bytes;
        Some(Permit { budget: self, bytes })
    }
}

#[cfg(test)]
impl Permit<'_> {
    pub(super) fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *self.budget.taken.lock().unwrap_or_else(PoisonError::into_inner) -= self.bytes;
        // all of them: the one this is enough for may not be the one that waited longest
        self.budget.freed.notify_all();
    }
}

#[cfg(test)]
#[path = "budget_tests.rs"]
mod tests;
