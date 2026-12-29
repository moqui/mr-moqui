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

//! What a book may be and how many are read at a time: the conf's `media/books`, read at each call.

use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::sync::{lock, wait_timeout};

use super::Fault;
use crate::context::conf_env;

/// The longest that a call waits for a place.
const WAIT: Duration = Duration::from_secs(10);
/// The calls that may wait at a time: a page with many pictures asks for a few at once and for the others after them.
const MOST_WAITING: usize = 6;

/// The limits of a call that begins now, as the conf has them.
#[derive(Clone, Copy, Debug)]
pub(super) struct Limits {
    /// The file.
    pub(super) bytes: u64,
    /// The files in it.
    pub(super) members: usize,
    /// A member that is parsed (markup, a style sheet, a list of the package), unpacked.
    pub(super) text_bytes: u64,
    /// A picture or a font, unpacked.
    pub(super) file_bytes: u64,
    /// How many times its size a member of over a megabyte may unpack to.
    pub(super) ratio: u64,
    /// What one call of the search unpacks.
    pub(super) search_bytes: u64,
    /// When the call has to end.
    pub(super) until: Instant,
}

fn setting(name: &str, default: u64) -> u64 {
    conf_env::setting(&format!("media/books@{name}"))
        .trim()
        .parse()
        .ok()
        .filter(|number| *number > 0)
        .unwrap_or(default)
}

impl Limits {
    pub(super) fn now() -> Self {
        Self {
            bytes: setting("max-bytes", 2 << 30),
            members: usize::try_from(setting("max-members", 20_000)).unwrap_or(usize::MAX),
            text_bytes: setting("max-text-bytes", 16 << 20),
            file_bytes: setting("max-file-bytes", 64 << 20),
            ratio: setting("max-ratio", 200),
            search_bytes: setting("max-search-bytes", 64 << 20),
            until: Instant::now() + Duration::from_secs(setting("timeout-seconds", 30).min(300)),
        }
    }

    /// The time that the call has left.
    ///
    /// # Errors
    ///
    /// [`Fault::TooMuch`]: none.
    pub(super) fn left(&self) -> Result<Duration, Fault> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            Err(Fault::TooMuch)
        } else {
            Ok(left)
        }
    }
}

struct State {
    /// The user of each call at work.
    working: Vec<String>,
    /// The user of each call that waits.
    waiting: Vec<String>,
}

/// The places at which books are read.
pub(super) struct Places {
    state: Mutex<State>,
    changed: Condvar,
}

/// A place taken, free again when it is dropped.
pub(super) struct Place<'a> {
    places: &'a Places,
    user: String,
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        remove_one(&mut lock(&self.places.state).working, &self.user);
        self.places.changed.notify_all();
    }
}

fn remove_one(users: &mut Vec<String>, user: &str) {
    if let Some(at) = users.iter().position(|one| one == user) {
        users.swap_remove(at);
    }
}

fn count_of(users: &[String], user: &str) -> usize {
    users.iter().filter(|one| *one == user).count()
}

impl Places {
    const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                working: Vec::new(),
                waiting: Vec::new(),
            }),
            changed: Condvar::new(),
        }
    }

    /// A place for `user`: at most `total` in all and `per_user` of each, waited for until `until`. Of those that may wait at
    /// most half are of one user.
    fn take(&self, user: &str, total: usize, per_user: usize, until: Instant) -> Result<Place<'_>, Fault> {
        let mut state = lock(&self.state);
        let free = |state: &State| state.working.len() < total && count_of(&state.working, user) < per_user;
        if !free(&state) {
            if state.waiting.len() >= MOST_WAITING || count_of(&state.waiting, user) >= MOST_WAITING / 2 {
                return Err(Fault::Busy);
            }
            state.waiting.push(user.to_string());
            while !free(&state) {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    remove_one(&mut state.waiting, user);
                    return Err(Fault::Busy);
                }
                state = wait_timeout(&self.changed, state, left).0;
            }
            remove_one(&mut state.waiting, user);
        }
        state.working.push(user.to_string());
        Ok(Place {
            places: self,
            user: user.to_string(),
        })
    }
}

/// A place for the user of this thread.
pub(super) fn place() -> Result<Place<'static>, Fault> {
    static PLACES: Places = Places::new();
    let user = crate::user::current_user_id().ok().flatten().unwrap_or_default();
    let number = |name: &str, default: u64| usize::try_from(setting(name, default)).unwrap_or(usize::MAX);
    PLACES.take(
        &user,
        number("max-concurrent", 4),
        number("max-per-user", 2),
        Instant::now() + WAIT,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_user_has_some_of_the_places_and_others_the_rest() {
        let places = Places::new();
        let now = Instant::now();
        let first = places.take("BOB", 3, 2, now).unwrap();
        let _second = places.take("BOB", 3, 2, now).unwrap();
        assert!(matches!(places.take("BOB", 3, 2, now), Err(Fault::Busy)));
        let _carol = places.take("CAROL", 3, 2, now).unwrap();
        assert!(matches!(places.take("SAM", 3, 2, now), Err(Fault::Busy)));
        drop(first);
        assert!(places.take("SAM", 3, 2, now).is_ok());
        // one that waits has the place when it is free
        let _again = places.take("BOB", 3, 2, now).unwrap();
        std::thread::scope(|scope| {
            let waits = scope.spawn(|| {
                places
                    .take("SAM", 3, 2, Instant::now() + Duration::from_secs(20))
                    .is_ok()
            });
            while lock(&places.state).waiting.is_empty() {
                std::thread::yield_now();
            }
            drop(_carol);
            assert!(waits.join().unwrap());
        });
        assert!(lock(&places.state).waiting.is_empty());
    }
}
