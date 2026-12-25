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

//! Whose jobs hold a service worker. A media job waits for the media helper on the thread that runs it, so one user's
//! many files would hold every worker that other people's jobs need. A few of a user's jobs hold one each; the others are
//! entries that no thread waits on, and each of those few takes the next when its own is done.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, PoisonError};

/// The jobs of each user.
pub(super) struct Turns<J> {
    of: Mutex<BTreeMap<String, Jobs<J>>>,
}

struct Jobs<J> {
    /// Those that hold a thread.
    running: usize,
    waiting: VecDeque<J>,
}

/// A thread that runs a user's jobs. Dropped while a job panics, it gives its place back.
struct Place<'a, J> {
    turns: &'a Turns<J>,
    who: &'a str,
    held: bool,
}

impl<J> Drop for Place<'_, J> {
    fn drop(&mut self) {
        if self.held {
            self.turns.leave(self.who);
        }
    }
}

impl<J: PartialEq> Turns<J> {
    pub(super) const fn new() -> Self {
        Self {
            of: Mutex::new(BTreeMap::new()),
        }
    }

    /// Run `job` of `who` with `work`, and then those of theirs that wait, one after another, until none does or `stop`
    /// says so. The answer is `job`'s own. None when `most` of their jobs hold a thread already: it waits then, once
    /// however often it is asked for, and one of those runs it.
    pub(super) fn run<R>(
        &self,
        who: &str,
        most: usize,
        job: J,
        stop: impl Fn() -> bool,
        mut work: impl FnMut(J) -> R,
    ) -> Option<R> {
        {
            let mut of = self.of.lock().unwrap_or_else(PoisonError::into_inner);
            let jobs = of.entry(who.to_string()).or_insert_with(|| Jobs {
                running: 0,
                waiting: VecDeque::new(),
            });
            if jobs.running >= most.max(1) {
                if !jobs.waiting.contains(&job) {
                    jobs.waiting.push_back(job);
                }
                return None;
            }
            jobs.running += 1;
        }
        let mut place = Place {
            turns: self,
            who,
            held: true,
        };
        let answer = work(job);
        while let Some(next) = self.next(who, stop()) {
            work(next);
        }
        place.held = false;
        Some(answer)
    }

    /// The next of `who`'s that waits. With none the caller's place is given back in the same step, so a job asked for
    /// now runs at once or finds a thread that will take it.
    fn next(&self, who: &str, stopped: bool) -> Option<J> {
        let mut of = self.of.lock().unwrap_or_else(PoisonError::into_inner);
        let jobs = of.get_mut(who)?;
        if stopped && !jobs.waiting.is_empty() {
            tracing::warn!("The server stops: {} chat files get no media", jobs.waiting.len());
            jobs.waiting.clear();
        }
        let next = jobs.waiting.pop_front();
        if next.is_none() {
            jobs.running = jobs.running.saturating_sub(1);
            if jobs.running == 0 {
                of.remove(who);
            }
        }
        next
    }
}

impl<J> Turns<J> {
    fn leave(&self, who: &str) {
        let mut of = self.of.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(jobs) = of.get_mut(who) {
            jobs.running = jobs.running.saturating_sub(1);
        }
    }
}
