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

//! Whose jobs hold a service worker. A media job waits for the media helper on the thread that runs it, so many files at
//! once would hold every worker that other work needs. A few of a user's jobs hold one each, and a part of the workers
//! those of all users together; the others wait here, on no thread. One that ends gives the next to the service workers,
//! at the end of their queue: what else waits there comes in between, and a job that fails ends its own file alone.
//!
//! One that is given has its place from then on ([`Ticket`]), and gives it back when it is over, whatever became of it: a
//! job that is refused or stored for later holds up none of the others.

use std::collections::{BTreeMap, VecDeque};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The most jobs that hold a thread at a time: of one user, and of all.
#[derive(Clone, Copy)]
pub(super) struct Most {
    pub each: usize,
    pub all: usize,
}

/// A job as it is asked for: the server it is on, the user it is for, and what tells it from another.
pub(super) struct Asked<K> {
    pub server: usize,
    pub who: String,
    pub key: K,
}

/// A job that was given to the service workers, to be handed back to [`Turns::over`] when it ran or will not.
#[derive(Clone, Copy, Debug)]
pub(super) struct Ticket {
    server: usize,
    number: u64,
}

/// The jobs of each server of the process.
pub(super) struct Turns<K, J> {
    servers: Mutex<BTreeMap<usize, Jobs<K, J>>>,
}

struct Jobs<K, J> {
    /// How many of each user's hold a thread.
    running: BTreeMap<String, usize>,
    /// Those that were given and did not begin yet, each with its place.
    given: Vec<Given<K>>,
    numbers: u64,
    /// A thread gives what waits now.
    giving: bool,
    /// The bounds the last job was asked for with.
    most: Most,
    waiting: VecDeque<Waiting<K, J>>,
}

struct Given<K> {
    number: u64,
    who: String,
    key: K,
}

struct Waiting<K, J> {
    who: String,
    key: K,
    job: J,
}

impl<K: PartialEq, J> Jobs<K, J> {
    fn new(most: Most) -> Self {
        Self {
            running: BTreeMap::new(),
            given: Vec::new(),
            numbers: 0,
            giving: false,
            most,
            waiting: VecDeque::new(),
        }
    }

    fn places_of(&self, who: &str) -> usize {
        let given = self.given.iter().filter(|given| given.who == who).count();
        self.running.get(who).copied().unwrap_or(0) + given
    }

    fn has_room(&self, who: &str) -> bool {
        let all = self.running.values().sum::<usize>() + self.given.len();
        self.places_of(who) < self.most.each.max(1) && all < self.most.all.max(1)
    }

    fn begins(&mut self, who: &str) {
        *self.running.entry(who.to_string()).or_default() += 1;
    }

    /// Whether the job runs now, or waits already; None when neither.
    fn begin(&mut self, who: &str, key: &K) -> Option<bool> {
        let place = self
            .given
            .iter()
            .position(|given| given.who == who && given.key == *key);
        if let Some(at) = place {
            self.given.swap_remove(at);
        } else if !self.has_room(who) {
            let there = self
                .waiting
                .iter()
                .any(|waiting| waiting.who == who && waiting.key == *key);
            return there.then_some(false);
        }
        self.begins(who);
        Some(true)
    }

    /// The job to give next, taken out, and its number: of the users with room the one with the fewest places, and of those
    /// the job that waits longest.
    fn next(&mut self) -> Option<(u64, J)> {
        let waiting = self.waiting.iter().enumerate();
        let (at, _) = waiting
            .filter(|(_, waiting)| self.has_room(&waiting.who))
            .min_by_key(|(at, waiting)| (self.places_of(&waiting.who), *at))?;
        let Waiting { who, key, job } = self.waiting.remove(at)?;
        self.numbers += 1;
        let number = self.numbers;
        self.given.push(Given { number, who, key });
        Some((number, job))
    }
}

impl<K: PartialEq, J> Turns<K, J> {
    pub(super) const fn new() -> Self {
        Self {
            servers: Mutex::new(BTreeMap::new()),
        }
    }

    fn servers(&self) -> MutexGuard<'_, BTreeMap<usize, Jobs<K, J>>> {
        self.servers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `work` where the user and the server have room for it, and then gives what waits ([`Self::give`]). A panic of
    /// `work` goes on once that is done. With no room it is None: what `hold` makes of the job waits, once however often it
    /// is asked for. A job that is not to wait (`hold` made nothing) runs here after all; one that cannot (its error, which
    /// `hold` told) does neither.
    pub(super) fn run<R>(
        &self,
        asked: Asked<K>,
        most: Most,
        hold: impl FnOnce() -> Result<Option<J>, ()>,
        work: impl FnOnce() -> R,
        hand_on: impl Fn(Ticket, J),
    ) -> Option<R> {
        let Asked { server, who, key } = asked;
        if !self.begin(server, &who, key, most, hold) {
            return None;
        }
        let done = catch_unwind(AssertUnwindSafe(work));
        self.end(server, &who);
        self.give(server, hand_on);
        Some(done.unwrap_or_else(|panic| resume_unwind(panic)))
    }

    /// Whether the job runs now; else it waits, or is not made.
    fn begin(
        &self,
        server: usize,
        who: &str,
        key: K,
        most: Most,
        hold: impl FnOnce() -> Result<Option<J>, ()>,
    ) -> bool {
        let known = {
            let mut servers = self.servers();
            let jobs = servers.entry(server).or_insert_with(|| Jobs::new(most));
            jobs.most = most;
            jobs.begin(who, &key)
        };
        if let Some(now) = known {
            return now;
        }
        // made with no lock held, so it is looked at again
        let held = hold();
        let mut servers = self.servers();
        let jobs = servers.entry(server).or_insert_with(|| Jobs::new(most));
        if let Some(now) = jobs.begin(who, &key) {
            return now;
        }
        match held {
            Ok(Some(job)) => {
                let who = who.to_string();
                jobs.waiting.push_back(Waiting { who, key, job });
                false
            }
            Ok(None) => {
                jobs.begins(who);
                true
            }
            Err(()) => false,
        }
    }

    fn end(&self, server: usize, who: &str) {
        if let Some(jobs) = self.servers().get_mut(&server) {
            let left = jobs.running.get(who).map_or(0, |running| running.saturating_sub(1));
            if left == 0 {
                jobs.running.remove(who);
            } else {
                jobs.running.insert(who.to_string(), left);
            }
        }
    }

    /// Gives as many of the jobs that wait on `server` as there is room for to `hand_on`, each with its ticket.
    pub(super) fn give(&self, server: usize, hand_on: impl Fn(Ticket, J)) {
        let mut left = {
            let mut servers = self.servers();
            // the one that gives now sees the room there is for more, also where what it gave is over at once
            let Some(jobs) = servers.get_mut(&server).filter(|jobs| !jobs.giving) else {
                return;
            };
            jobs.giving = true;
            jobs.most.all.max(1)
        };
        loop {
            let (number, job) = {
                let mut servers = self.servers();
                let Some(jobs) = servers.get_mut(&server) else { return };
                let next = if left == 0 { None } else { jobs.next() };
                let Some(next) = next else {
                    jobs.giving = false;
                    if jobs.running.is_empty() && jobs.given.is_empty() && jobs.waiting.is_empty() {
                        servers.remove(&server);
                    }
                    return;
                };
                next
            };
            left -= 1;
            // one that fails is over by that, and the next is given
            let _ = catch_unwind(AssertUnwindSafe(|| hand_on(Ticket { server, number }, job)));
        }
    }

    /// The job of `ticket` ran, or it will not now: its place is free, and what waits is given. One that was `refused`
    /// before it began takes the others of its user that wait with it: how many, and whose.
    pub(super) fn over(&self, ticket: Ticket, refused: bool, hand_on: impl Fn(Ticket, J)) -> Option<(String, usize)> {
        let forgotten = {
            let mut servers = self.servers();
            servers.get_mut(&ticket.server).and_then(|jobs| {
                let at = jobs.given.iter().position(|given| given.number == ticket.number)?;
                let Given { who, .. } = jobs.given.swap_remove(at);
                // those of no user are of different callers
                if !refused || who.is_empty() {
                    return None;
                }
                let before = jobs.waiting.len();
                jobs.waiting.retain(|waiting| waiting.who != who);
                Some((who, before - jobs.waiting.len())).filter(|(_, count)| *count > 0)
            })
        };
        self.give(ticket.server, hand_on);
        forgotten
    }

    /// Forgets what waits on `server`, which stops: how many there were.
    pub(super) fn forget(&self, server: usize) -> usize {
        let mut servers = self.servers();
        servers
            .get_mut(&server)
            .map_or(0, |jobs| std::mem::take(&mut jobs.waiting).len())
    }
}
