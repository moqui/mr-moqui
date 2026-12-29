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

//! The failures counted for sign-in names whose password is never compared: a name with no account, and an account that
//! is closed or not allowed from the client's address. An account that is checked keeps its guesses waiting for one
//! another, no more at once than the failures it has left, and locks past them (`login.rs` `gate_password`). A name that
//! did neither would be known by it, however slow its one hash is. Kept in memory only and bounded: a name that is
//! dropped starts again, as an account does whose user signed in.

use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use super::canonical::canonical_username;
use super::policy;

/// Each half of the names kept, about 40 bytes a name. When the younger is full it becomes the older, whose names go.
const HALF: usize = 10_000;

/// The longest a refusal waits in place of the write of a failure ([`UnknownNames::count_time`]).
const LONGEST_COUNT: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(super) struct UnknownNames {
    /// Its key is this process's own, so nobody can choose names that share an entry.
    hasher: RandomState,
    kept: Mutex<Halves>,
    /// How long counting a failure of an account takes, in microseconds: an average of the last ones.
    count_micros: AtomicU64,
}

#[derive(Default)]
struct Halves {
    young: HashMap<u64, Failures>,
    old: HashMap<u64, Failures>,
}

/// What `UserAccount.successiveFailedLogins` and `disabledDateTime` are for an account.
#[derive(Clone, Copy, Default)]
struct Failures {
    count: i64,
    locked_at: Option<i64>,
}

impl Failures {
    fn locked(self, now: i64) -> bool {
        let window = policy::disable_minutes().saturating_mul(60_000);
        self.locked_at.is_some_and(|at| at.saturating_add(window) > now)
    }
}

impl UnknownNames {
    /// The entry of `name`: its canonical form's, so `Bob` and `bob` are one, as they are one account.
    pub(super) fn key(&self, name: &str) -> u64 {
        self.hasher.hash_one(canonical_username(name))
    }

    /// The guesses of the name that may be under way at once, as `gate_once` has it for an account; `None` in a lock
    /// window, where an account's are refused at once.
    pub(super) fn left(&self, key: u64, now: i64) -> Option<i64> {
        let failures = self.with(key, |failures| *failures);
        (!failures.locked(now)).then(|| policy::max_failures() + 1 - failures.count)
    }

    /// Count a failure of the name, as `write_failed_increment` does an account's.
    pub(super) fn count(&self, key: u64, now: i64) {
        self.with(key, |failures| {
            failures.count = failures.count.saturating_add(1);
            if failures.count > policy::max_failures() && !failures.locked(now) {
                failures.locked_at = Some(now);
            }
        });
    }

    fn with<T>(&self, key: u64, work: impl FnOnce(&mut Failures) -> T) -> T {
        let mut kept = moqui_lib::sync::lock(&self.kept);
        if !kept.young.contains_key(&key) {
            if kept.young.len() >= HALF {
                kept.old = std::mem::take(&mut kept.young);
            }
            let failures = kept.old.remove(&key).unwrap_or_else(|| first(key));
            kept.young.insert(key, failures);
        }
        work(kept.young.entry(key).or_default())
    }

    /// Note how long an account's failure took to count, for [`UnknownNames::count_time`].
    pub(super) fn note_count_time(&self, took: Duration) {
        let took = u64::try_from(took.min(LONGEST_COUNT).as_micros()).unwrap_or(0);
        let before = self.count_micros.load(Ordering::Relaxed);
        let average = if before == 0 { took } else { (before * 7 + took) / 8 };
        self.count_micros.store(average, Ordering::Relaxed);
    }

    /// How long a refused name waits in place of the write that counts an account's failure.
    pub(super) fn count_time(&self) -> Duration {
        Duration::from_micros(self.count_micros.load(Ordering::Relaxed))
    }
}

/// What a name starts with. Some accounts have failures from before, or a lock whose window ended, and let fewer guesses
/// through at once: so do some of the names, always the same ones while this process runs.
fn first(key: u64) -> Failures {
    let most = policy::max_failures().max(0) + 1;
    let drawn = i64::try_from(key >> 32).unwrap_or(0) % (3 * (most + 1));
    Failures {
        count: if drawn <= most { drawn } else { 0 },
        locked_at: None,
    }
}

#[cfg(test)]
#[path = "unknown_names_tests.rs"]
mod tests;
