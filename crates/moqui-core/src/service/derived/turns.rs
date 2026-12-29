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

//! Whose turn it is to make pictures. A page of 60 photos asks for all of them at once, and each request holds a worker of
//! the server while it waits; so:
//!
//! - **One place of the image module stays free.** Pictures are made at one place fewer than
//!   `resource-facade@image-max-concurrent` (one of its two), and other work on images goes on beside them.
//! - **A picture is made once.** Who asks for one that is being made waits for that work.
//! - **At most [`MOST_WAITING`] requests wait**, for the work of another, for a place or for the media helper. One more is
//!   busy at once, and so is one that waited its time. The page keeps the placeholder and asks again.
//! - **People go before jobs.** What a job makes ahead ([`Who::Job`]) waits for as long as a request does, and counts
//!   among none.

use std::sync::{Condvar, Mutex};
use std::time::Instant;

use moqui_lib::sync::{lock, wait_timeout, MutexGuard};

/// The requests that may wait at a time: with those at work, fewer than half of a server's 16 request workers.
pub(super) const MOST_WAITING: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Who {
    /// Somebody waits for the answer.
    Person,
    Job,
}

/// There was no turn in time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Busy;

struct State {
    /// The keys being made: a list, as they are few.
    making: Vec<String>,
    /// The places taken.
    working: usize,
    /// The requests that wait, and those of them that wait for a place.
    waiting: usize,
    for_place: usize,
}

pub(super) struct Turns {
    state: Mutex<State>,
    changed: Condvar,
}

/// A key that its holder makes; others may once this is dropped.
pub(super) struct Making<'a> {
    turns: &'a Turns,
    key: String,
}

impl Drop for Making<'_> {
    fn drop(&mut self) {
        lock(&self.turns.state).making.retain(|key| *key != self.key);
        self.turns.changed.notify_all();
    }
}

/// A place to make pictures at.
pub(super) struct Place<'a>(&'a Turns);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        lock(&self.0.state).working -= 1;
        self.0.changed.notify_all();
    }
}

impl Turns {
    pub(super) const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                making: Vec::new(),
                working: 0,
                waiting: 0,
                for_place: 0,
            }),
            changed: Condvar::new(),
        }
    }

    /// Begin to make what `key` names. None when another made it while this one waited: look again.
    pub(super) fn begin(&self, key: &str, who: Who, until: Instant) -> Result<Option<Making<'_>>, Busy> {
        let mut state = lock(&self.state);
        if state.making.iter().any(|made| made == key) {
            return self
                .wait(state, who, until, |state| !state.making.iter().any(|made| made == key))
                .map(|_| None);
        }
        state.making.push(key.to_string());
        Ok(Some(Making {
            turns: self,
            key: key.to_string(),
        }))
    }

    /// One of the `most` places.
    pub(super) fn place(&self, who: Who, most: usize, until: Instant) -> Result<Place<'_>, Busy> {
        let most = most.max(1);
        let mut state = lock(&self.state);
        let free = |state: &State| state.working < most && (who == Who::Person || state.for_place == 0);
        if !free(&state) {
            let person = usize::from(who == Who::Person);
            state.for_place += person;
            state = match self.wait(state, who, until, free) {
                Ok(state) => state,
                Err(busy) => {
                    lock(&self.state).for_place -= person;
                    self.changed.notify_all();
                    return Err(busy);
                }
            };
            state.for_place -= person;
        }
        state.working += 1;
        Ok(Place(self))
    }

    /// `work` of another program that this request waits for.
    pub(super) fn outside<T>(&self, who: Who, work: impl FnOnce() -> T) -> Result<T, Busy> {
        struct Waiting<'a>(&'a Turns);
        impl Drop for Waiting<'_> {
            fn drop(&mut self) {
                lock(&self.0.state).waiting -= 1;
            }
        }
        if who == Who::Job {
            return Ok(work());
        }
        {
            let mut state = lock(&self.state);
            if state.waiting >= MOST_WAITING {
                return Err(Busy);
            }
            state.waiting += 1;
        }
        let _waiting = Waiting(self);
        Ok(work())
    }

    /// Wait until `ready`, as one of those that may.
    fn wait<'a>(
        &'a self,
        mut state: MutexGuard<'a, State>,
        who: Who,
        until: Instant,
        ready: impl Fn(&State) -> bool,
    ) -> Result<MutexGuard<'a, State>, Busy> {
        let counted = usize::from(who == Who::Person);
        if state.waiting + counted > MOST_WAITING {
            return Err(Busy);
        }
        state.waiting += counted;
        while !ready(&state) {
            let Some(left) = until
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())
            else {
                state.waiting -= counted;
                return Err(Busy);
            };
            state = wait_timeout(&self.changed, state, left).0;
        }
        state.waiting -= counted;
        Ok(state)
    }

    /// The requests that wait now.
    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        lock(&self.state).waiting
    }
}
