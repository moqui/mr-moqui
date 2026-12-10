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

//! When a helper is taken as hung: each protocol's own rule, which its [`super::Layer::hung`] answers from. The mesh
//! counts commands in a row with no answer ([`NoAnswerCount`], plans/archive/Chat-Mesh.md §4.9); the media helper,
//! whose jobs run for minutes, watches for its progress events ([`ProgressWatch`], plans/archive/Media.md §2.2 "Processes").

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A rule that takes a helper as hung.
pub trait HangPolicy: Send + Sync {
    /// Why the helper is taken as hung, once it is: the run ends, and the helper is killed and started again.
    fn hung(&self) -> Option<String>;
    /// A new process: nothing held against it.
    fn reset(&self);
}

#[derive(Default)]
struct Count {
    in_a_row: u32,
    hung: bool,
}

/// Hung after `limit` commands in a row with no answer in their time. Taken as hung, it stays so until [`reset`]
/// (a late answer does not take it back: the run is ending).
///
/// [`reset`]: HangPolicy::reset
pub struct NoAnswerCount {
    limit: u32,
    count: Mutex<Count>,
}

impl NoAnswerCount {
    pub fn new(limit: u32) -> NoAnswerCount {
        NoAnswerCount {
            limit: limit.max(1),
            count: Mutex::new(Count::default()),
        }
    }

    /// A command had no answer in its time: true when this one made the helper hung, so the caller wakes the watch
    /// ([`super::Link::nudge`]).
    pub fn no_answer(&self) -> bool {
        let mut count = lock(&self.count);
        count.in_a_row += 1;
        if count.in_a_row >= self.limit && !count.hung {
            count.hung = true;
            return true;
        }
        false
    }

    /// Any line answering a command, late or not: the helper is alive, and the count starts over.
    pub fn answered(&self) {
        lock(&self.count).in_a_row = 0;
    }

    /// The commands in a row with no answer.
    pub fn in_a_row(&self) -> u32 {
        lock(&self.count).in_a_row
    }

    pub fn limit(&self) -> u32 {
        self.limit
    }
}

impl HangPolicy for NoAnswerCount {
    fn hung(&self) -> Option<String> {
        lock(&self.count).hung.then(|| {
            format!(
                "the helper stopped answering ({} commands in a row had no answer in their time)",
                self.limit
            )
        })
    }

    fn reset(&self) {
        *lock(&self.count) = Count::default();
    }
}

/// Hung when a job runs and no event of it came for `quiet`: a helper's job sends progress as it goes, so one that
/// says nothing is stuck (an FFmpeg demuxer looping on a hostile file) however long its job may take in all. With no
/// job running it is never hung.
///
/// It is keyed by the job's id, so a line of another job (a late `cancelled` of the last one) neither feeds nor ends
/// the running one's watch. Call [`ProgressWatch::job_started`] before writing the job's request: its answer may come
/// before the write returns. A start after that job's end is passed over, so an idle helper is never armed.
pub struct ProgressWatch {
    quiet: Duration,
    state: Mutex<Watched>,
}

#[derive(Default)]
struct Watched {
    /// The running job and when it was last heard from; none while no job runs.
    running: Option<(u64, Instant)>,
    /// The last job that ended: a start of it that comes late is passed over.
    ended: Option<u64>,
}

impl ProgressWatch {
    pub fn new(quiet: Duration) -> ProgressWatch {
        ProgressWatch {
            quiet,
            state: Mutex::new(Watched::default()),
        }
    }

    /// Job `job` was given to the helper: heard from now. Call it before the request is written.
    pub fn job_started(&self, job: u64) {
        let mut state = lock(&self.state);
        if state.ended != Some(job) {
            state.running = Some((job, Instant::now()));
        }
    }

    /// An event of job `job` (its progress): heard from now, when it is the running one.
    pub fn heard(&self, job: u64) {
        if let Some((running, heard)) = lock(&self.state).running.as_mut() {
            if *running == job {
                *heard = Instant::now();
            }
        }
    }

    /// Job `job` ended (answered, failed or cancelled): none runs, when it was the running one.
    pub fn job_ended(&self, job: u64) {
        let mut state = lock(&self.state);
        state.ended = Some(job);
        if state.running.is_some_and(|(running, _)| running == job) {
            state.running = None;
        }
    }

    /// The running job.
    pub fn running(&self) -> Option<u64> {
        lock(&self.state).running.map(|(job, _)| job)
    }

    pub fn quiet(&self) -> Duration {
        self.quiet
    }
}

impl HangPolicy for ProgressWatch {
    fn hung(&self) -> Option<String> {
        let (_, heard) = lock(&self.state).running?;
        (heard.elapsed() >= self.quiet).then(|| {
            let quiet = if self.quiet.subsec_millis() == 0 && self.quiet.as_secs() > 0 {
                format!("{} seconds", self.quiet.as_secs())
            } else {
                format!("{} ms", self.quiet.as_millis())
            };
            format!("the helper stopped making progress (no event for {quiet} while a job ran)")
        })
    }

    fn reset(&self) {
        *lock(&self.state) = Watched::default();
    }
}
