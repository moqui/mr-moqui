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
//! Which chat bridges a node works now: a bridge's work (its adapter's start, its due deliveries) is one job, worked on
//! one of at most [`THREADS`] threads, so what one network, or one person's own server, takes its time with holds up
//! that bridge's sends and nobody else's. A bridge has one job at a time, so its messages keep their order; the bridges
//! of one person have at most [`OWNER_THREADS`] of the threads, those of all persons [`PERSONS_THREADS`], and those whose
//! last job had a call longer than [`SLOW`] at most [`SLOW_THREADS`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

/// The threads that work bridges at once on a node, started when there is work and gone when there is none.
pub(super) const THREADS: usize = 8;
const OWNER_THREADS: usize = 2;
const SLOW_THREADS: usize = 4;
/// The most threads the bridges of persons have together, so the deployment's own always find one.
const PERSONS_THREADS: usize = 6;
/// A start or a send longer than this makes its bridge a slow one.
const SLOW: Duration = Duration::from_secs(10);

/// A bridge with work to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Job {
    pub(super) bridge_id: String,
    /// The person whose bridge it is; empty for the deployment's.
    owner: String,
}

/// The bridges being worked and those that wait.
#[derive(Default)]
pub(super) struct Jobs {
    waiting: VecDeque<Job>,
    /// The bridges being worked, each with its owner.
    running: HashMap<String, String>,
    /// Those asked for again while they were worked.
    again: HashSet<String>,
    slow: HashSet<String>,
    threads: usize,
}

impl Jobs {
    /// Bridge `bridge_id` of `owner` has work: it waits for a thread, unless it does already; one being worked is worked
    /// once more after.
    pub(super) fn ask(&mut self, bridge_id: &str, owner: &str) {
        if self.running.contains_key(bridge_id) {
            self.again.insert(bridge_id.to_string());
        } else if !self.waiting.iter().any(|job| job.bridge_id == bridge_id) {
            self.waiting.push_back(Job {
                bridge_id: bridge_id.to_string(),
                owner: owner.to_string(),
            });
        }
    }

    /// The first bridge that may be worked now, which is being worked from here on ([`Jobs::done`]).
    fn next(&mut self) -> Option<Job> {
        if self.running.len() >= THREADS {
            return None;
        }
        let slow_running = self.running.keys().filter(|id| self.slow.contains(*id)).count();
        let persons = self.running.values().filter(|owner| !owner.is_empty()).count();
        let at = self.waiting.iter().position(|job| {
            // one that a round on its caller's thread took meanwhile ([`Jobs::begin`]) waits for its end
            if self.running.contains_key(&job.bridge_id) {
                return false;
            }
            let owners = self.running.values().filter(|owner| **owner == job.owner).count();
            (job.owner.is_empty() || (owners < OWNER_THREADS && persons < PERSONS_THREADS))
                && (slow_running < SLOW_THREADS || !self.slow.contains(&job.bridge_id))
        })?;
        let job = self.waiting.remove(at)?;
        self.running.insert(job.bridge_id.clone(), job.owner.clone());
        Some(job)
    }

    /// A job for a new thread, when there is one and a thread for it; the thread is counted from here on.
    pub(super) fn next_for_new_thread(&mut self) -> Option<Job> {
        if self.threads >= THREADS {
            return None;
        }
        let job = self.next()?;
        self.threads += 1;
        Some(job)
    }

    /// The next job of a thread; none when it ends, no longer counted.
    pub(super) fn next_for_thread(&mut self) -> Option<Job> {
        let job = self.next();
        if job.is_none() {
            self.threads = self.threads.saturating_sub(1);
        }
        job
    }

    /// The new thread for `job` ([`Jobs::next_for_new_thread`]) did not start: it is no longer counted, and the bridge
    /// waits again, before the others.
    pub(super) fn not_started(&mut self, job: Job) {
        self.threads = self.threads.saturating_sub(1);
        self.running.remove(&job.bridge_id);
        self.again.remove(&job.bridge_id);
        self.waiting.push_front(job);
    }

    /// Work bridge `bridge_id` of `owner` on the caller's own thread, unless it is being worked; [`Jobs::done`] after.
    pub(super) fn begin(&mut self, bridge_id: &str, owner: &str) -> bool {
        if self.running.contains_key(bridge_id) {
            return false;
        }
        self.running.insert(bridge_id.to_string(), owner.to_string());
        true
    }

    /// Bridge `bridge_id` was worked, its longest call `longest`; `more` when it has work left, which goes behind the
    /// others'.
    pub(super) fn done(&mut self, bridge_id: &str, longest: Duration, more: bool) {
        if longest > SLOW {
            self.slow.insert(bridge_id.to_string());
        } else {
            self.slow.remove(bridge_id);
        }
        let owner = self.running.remove(bridge_id).unwrap_or_default();
        if self.again.remove(bridge_id) || more {
            self.ask(bridge_id, &owner);
        }
    }

    /// No bridge waits for a thread.
    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Nothing is being worked.
    pub(super) fn is_idle(&self) -> bool {
        self.running.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::{Jobs, OWNER_THREADS, PERSONS_THREADS, SLOW, SLOW_THREADS, THREADS};

    /// The bridges a new thread each would work now.
    fn started(jobs: &mut Jobs) -> Vec<String> {
        std::iter::from_fn(|| jobs.next_for_new_thread().map(|job| job.bridge_id)).collect()
    }

    /// A bridge is worked once at a time: asked for meanwhile, it is worked again after, behind the others.
    #[test]
    fn a_bridge_is_worked_once_at_a_time_and_again_when_asked_meanwhile() {
        let mut jobs = Jobs::default();
        jobs.ask("one", "");
        jobs.ask("one", "");
        assert_eq!(started(&mut jobs), ["one"]);
        jobs.ask("one", "");
        jobs.ask("two", "");
        assert!(!jobs.begin("one", ""));
        jobs.done("one", SLOW / 2, false);
        assert_eq!(jobs.next_for_thread().map(|job| job.bridge_id).as_deref(), Some("two"));
        assert_eq!(started(&mut jobs), ["one"]);
        jobs.done("one", SLOW / 2, false);
        assert!(!jobs.is_idle());
        jobs.done("two", SLOW / 2, false);
        assert!(jobs.is_idle());
    }

    /// A waiting bridge that a round on its caller's thread took is worked once more after it, and counts as its owner's.
    #[test]
    fn a_bridge_worked_by_a_round_waits_for_its_end() {
        let mut jobs = Jobs::default();
        jobs.ask("one", "ann");
        jobs.ask("two", "ann");
        jobs.ask("three", "ann");
        assert!(jobs.begin("one", "ann"));
        assert_eq!(started(&mut jobs), ["two"]);
        jobs.done("one", SLOW / 2, false);
        assert_eq!(started(&mut jobs), ["one"]);
        jobs.done("two", SLOW / 2, false);
        assert_eq!(started(&mut jobs), ["three"]);
    }

    /// A bridge whose thread did not start waits again, first in line, and every bridge is worked once there is a thread.
    #[test]
    fn a_bridge_with_no_thread_waits_first_in_line() {
        let mut jobs = Jobs::default();
        for id in ["one", "two", "three"] {
            jobs.ask(id, "");
        }
        let job = jobs.next_for_new_thread().unwrap();
        jobs.not_started(job);
        assert!(jobs.is_idle());
        assert_eq!(started(&mut jobs), ["one", "two", "three"]);
        for id in ["one", "two", "three"] {
            jobs.done(id, SLOW / 2, false);
            assert_eq!(jobs.next_for_thread(), None);
        }
        // every thread is counted off: as many start again as there may be
        for n in 0..=THREADS {
            jobs.ask(&format!("more{n}"), "");
        }
        assert_eq!(started(&mut jobs).len(), THREADS);
    }

    /// The bridges of persons leave threads for the deployment's own.
    #[test]
    fn persons_bridges_leave_threads_for_the_deployments() {
        let mut jobs = Jobs::default();
        for n in 0..THREADS {
            jobs.ask(&format!("own{n}"), &format!("person{n}"));
        }
        jobs.ask("texts", "");
        let now = started(&mut jobs);
        assert_eq!(now.len(), PERSONS_THREADS + 1);
        assert_eq!(now.last().map(String::as_str), Some("texts"));
    }

    /// One person's bridges, and the slow ones, leave threads for the others'.
    #[test]
    fn one_persons_bridges_and_slow_ones_leave_room_for_the_others() {
        let mut jobs = Jobs::default();
        for n in 0..4 {
            jobs.ask(&format!("ann{n}"), "ann");
        }
        jobs.ask("bob", "bob");
        assert_eq!(started(&mut jobs), ["ann0", "ann1", "bob"]);
        assert_eq!(OWNER_THREADS, 2);

        let mut jobs = Jobs::default();
        for n in 0..THREADS {
            jobs.ask(&format!("slow{n}"), "");
        }
        assert_eq!(started(&mut jobs).len(), THREADS);
        for n in 0..THREADS {
            jobs.done(&format!("slow{n}"), SLOW * 2, true);
        }
        let mut now = Vec::new();
        while let Some(job) = jobs.next() {
            now.push(job.bridge_id);
        }
        assert_eq!(now.len(), SLOW_THREADS);
        jobs.ask("quick", "");
        assert_eq!(jobs.next().map(|job| job.bridge_id).as_deref(), Some("quick"));
    }
}
