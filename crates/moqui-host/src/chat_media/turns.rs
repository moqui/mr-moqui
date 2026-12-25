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

/// The jobs of each server of the process.
pub(super) struct Turns<K, J> {
    servers: Mutex<BTreeMap<usize, Jobs<K, J>>>,
}

struct Jobs<K, J> {
    /// How many of each user's hold a thread.
    running: BTreeMap<String, usize>,
    /// The bounds the last job was asked for with.
    most: Most,
    waiting: VecDeque<Waiting<K, J>>,
}

struct Waiting<K, J> {
    who: String,
    key: K,
    job: J,
}

impl<K, J> Jobs<K, J> {
    fn running_of(&self, who: &str) -> usize {
        self.running.get(who).copied().unwrap_or(0)
    }

    fn all_running(&self) -> usize {
        self.running.values().sum()
    }

    fn has_room(&self, who: &str, most: Most) -> bool {
        self.running_of(who) < most.each.max(1) && self.all_running() < most.all.max(1)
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

    /// Runs `work` where the user and the server have room for it, and then gives the next that waits to `hand_on`, which
    /// says whether it took it; one it did not take is dropped and the one after it given. A panic of `work` goes on once
    /// that is done. With no room it is None: what `hold` makes of the job waits, once however often it is asked for, or
    /// is not to wait (`hold` made nothing), and then runs here after all.
    pub(super) fn run<R>(
        &self,
        asked: Asked<K>,
        most: Most,
        hold: impl FnOnce() -> Option<J>,
        work: impl FnOnce() -> R,
        hand_on: impl Fn(J) -> bool,
    ) -> Option<R> {
        let Asked { server, who, key } = asked;
        if !self.begin(server, &who, key, most, hold) {
            return None;
        }
        let done = catch_unwind(AssertUnwindSafe(work));
        self.end(server, &who);
        while let Some(next) = self.next(server, most) {
            if hand_on(next) {
                break;
            }
        }
        Some(done.unwrap_or_else(|panic| resume_unwind(panic)))
    }

    /// Whether the job runs now; else it waits.
    fn begin(&self, server: usize, who: &str, key: K, most: Most, hold: impl FnOnce() -> Option<J>) -> bool {
        let try_now = |servers: &mut BTreeMap<usize, Jobs<K, J>>| {
            let jobs = servers.entry(server).or_insert_with(|| Jobs {
                running: BTreeMap::new(),
                most,
                waiting: VecDeque::new(),
            });
            jobs.most = most;
            if jobs.has_room(who, most) {
                *jobs.running.entry(who.to_string()).or_default() += 1;
                return Some(true);
            }
            let there = jobs
                .waiting
                .iter()
                .any(|waiting| waiting.who == who && waiting.key == key);
            there.then_some(false)
        };
        if let Some(now) = try_now(&mut self.servers()) {
            return now;
        }
        // made with no lock held, so it is looked at again
        let job = hold();
        let mut servers = self.servers();
        if let Some(now) = try_now(&mut servers) {
            return now;
        }
        let Some(jobs) = servers.get_mut(&server) else {
            return false;
        };
        match job {
            Some(job) => jobs.waiting.push_back(Waiting {
                who: who.to_string(),
                key,
                job,
            }),
            None => {
                *jobs.running.entry(who.to_string()).or_default() += 1;
                return true;
            }
        }
        false
    }

    fn end(&self, server: usize, who: &str) {
        if let Some(jobs) = self.servers().get_mut(&server) {
            let left = jobs.running_of(who).saturating_sub(1);
            if left == 0 {
                jobs.running.remove(who);
            } else {
                jobs.running.insert(who.to_string(), left);
            }
        }
    }

    /// The job to run next, taken out: of the users with room the one with the fewest running, and of those the one that
    /// waits longest. It asks for its room again when it runs.
    fn next(&self, server: usize, most: Most) -> Option<J> {
        let mut servers = self.servers();
        let jobs = servers.get_mut(&server)?;
        let first = jobs
            .waiting
            .iter()
            .enumerate()
            .filter(|(_, waiting)| jobs.has_room(&waiting.who, most))
            .min_by_key(|(at, waiting)| (jobs.running_of(&waiting.who), *at))
            .map(|(at, _)| at);
        let next = first.and_then(|at| jobs.waiting.remove(at));
        if jobs.running.is_empty() && jobs.waiting.is_empty() {
            servers.remove(&server);
        }
        next.map(|waiting| waiting.job)
    }

    /// Gives what waits on `server` where no job runs whose end would: the one given last did not come to run (its user
    /// may not any more, or it is stored for later). As many as may run at once; each asks for its room when it runs.
    pub(super) fn give_again(&self, server: usize, hand_on: impl Fn(J) -> bool) {
        let idle = |jobs: &&Jobs<K, J>| jobs.running.is_empty();
        let Some(most) = self.servers().get(&server).filter(idle).map(|jobs| jobs.most) else {
            return;
        };
        for _ in 0..most.all.max(1) {
            let Some(next) = self.next(server, most) else { return };
            hand_on(next);
        }
    }

    /// Forgets what waits on `server`, which stops: how many there were.
    pub(super) fn forget(&self, server: usize) -> usize {
        let mut servers = self.servers();
        servers
            .get_mut(&server)
            .map_or(0, |jobs| std::mem::take(&mut jobs.waiting).len())
    }
}
