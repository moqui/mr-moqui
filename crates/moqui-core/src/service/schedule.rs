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

//! The scheduler thread and the parsed Quartz cron expressions it reads ([`moqui_lib::cron`]). The thread only
//! sleeps and starts passes; a pass is in `jobs`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_lib::cron::Cron;
use moqui_lib::sync::{lock, wait_timeout};

use super::pool::Shared;
use crate::context::Error;

/// How often the thread looks at the stop flag. A pass runs every `check_interval`.
const SLICE: Duration = Duration::from_millis(250);

/// The least time between a pass and a catch-up pass that follows it ([`catches_up`]).
const CATCH_UP_GAP: Duration = Duration::from_secs(1);

/// Java's wait before the first job pass, "to make sure all is loaded and we're past an initial activity burst".
const INITIAL_DELAY: Duration = Duration::from_secs(120);

pub(crate) fn scheduler_loop(shared: Arc<Shared>) {
    let mut clock = Clock::new(Instant::now(), shared.job_runner, shared.check_interval);
    // the last pass left due jobs it had no slot for: another runs once a job worker is free, not an interval later,
    // and at most every CATCH_UP_GAP while jobs keep waiting for one
    let mut catch_up = false;
    let mut last_pass = Instant::now();
    loop {
        {
            let state = lock(&shared.state);
            if state.stop {
                return;
            }
            let (state, _) = wait_timeout(&shared.wake, state, SLICE);
            if state.stop {
                return;
            }
        }
        let now = Instant::now();
        let (due, hooks) = clock.due(now);
        let jobs = due || (catch_up && now.duration_since(last_pass) >= CATCH_UP_GAP && shared.job_slots() > 0);
        if !jobs && !hooks {
            continue;
        }
        let _cleanup = super::pool::WorkCleanup::new(shared.factory());
        let report = pass(&shared, jobs, hooks);
        if jobs {
            catch_up = catches_up(&report);
            last_pass = Instant::now();
        }
    }
}

/// The scheduler thread and explicit ticks use the same admission order. Recovery uses the regular
/// clock even when cron is disabled. A catch-up pass for overdue jobs never multiplies the sweeps.
pub(super) fn pass(shared: &Shared, jobs: bool, hooks: bool) -> super::jobs::PassReport {
    let first = hooks && lock(&shared.recovery).deferred;
    if first {
        super::workflow_recovery::submit(shared);
    }
    let report = if jobs {
        super::jobs::run_scheduled(shared)
    } else {
        super::jobs::PassReport::default()
    };
    if hooks {
        if !first {
            super::workflow_recovery::submit(shared);
        }
        super::pool::run_tick_hook(shared);
    }
    report
}

/// Whether a pass left jobs for another as soon as a job worker is free: it had no slot left for some of the jobs it
/// found (each such pass starts as many as it had slots for, so the passes that follow end). Only a pass at the interval
/// would otherwise look at them again, by when the first jobs in its order are due again and take the slots (a job due
/// every minute, later in the order, would wait while more than the job workers' count of such jobs are before it).
fn catches_up(report: &super::jobs::PassReport) -> bool {
    report.jobs_not_checked > 0
}

/// When the scheduler runs a job pass and the tick hooks. Job passes are Java's `scheduleAtFixedRate(jobRunner, 120,
/// rate)`: the first after [`INITIAL_DELAY`], then every interval, and none without a job runner. The tick hooks (session
/// flushing and other maintenance; the cluster heartbeat has a thread of its own) are this port's own, so they run every
/// interval from the start.
struct Clock {
    next_jobs: Option<Instant>,
    last_hooks: Instant,
    interval: Duration,
}

impl Clock {
    fn new(start: Instant, job_runner: bool, interval: Duration) -> Self {
        Self {
            next_jobs: job_runner.then(|| start + INITIAL_DELAY),
            last_hooks: start,
            interval,
        }
    }

    /// Whether a job pass and the hooks are due at `now`; each that is is counted as run.
    fn due(&mut self, now: Instant) -> (bool, bool) {
        let jobs = self.next_jobs.is_some_and(|at| now >= at);
        if jobs {
            self.next_jobs = Some(now + self.interval);
        }
        let hooks = now.duration_since(self.last_hooks) >= self.interval;
        if hooks {
            self.last_hooks = now;
        }
        (jobs, hooks)
    }
}

/// Parsed patterns, as Java's `ScheduledJobRunner.cronByExpression`, so a pass does not parse each job's pattern again.
static CRONS: OnceLock<Mutex<HashMap<String, Arc<Cron>>>> = OnceLock::new();

/// More distinct patterns than this clears the map, which only bounds memory if patterns are generated.
const CRON_CACHE_MAX: usize = 1000;

/// [`parse_cron`], parsed once for each pattern. A pattern that does not parse is not kept.
pub(crate) fn cached_cron(pattern: &str) -> Result<Arc<Cron>, Error> {
    let crons = CRONS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(cron) = lock(crons).get(pattern) {
        return Ok(Arc::clone(cron));
    }
    let cron = Arc::new(parse_cron(pattern)?);
    let mut crons = lock(crons);
    if crons.len() >= CRON_CACHE_MAX {
        crons.clear();
    }
    crons.insert(pattern.to_string(), Arc::clone(&cron));
    Ok(cron)
}

/// A Quartz expression: six or seven fields, seconds first, Sunday day 1, with `?`, `L`, `W` and `#`
/// ([`moqui_lib::cron`]).
pub(crate) fn parse_cron(pattern: &str) -> Result<Cron, Error> {
    Cron::parse(pattern).map_err(|err| Error::new(format!("cron pattern: {err}")))
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
