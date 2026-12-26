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

//! Which mirrors the fetch job fetches, and at what pace (`fetch#AllGitRepositories`, docs/interfaces/Git-Hosting.md, Mirror
//! sets). A mirror a person made is due once its `fetchIntervalMinutes` has passed since its last fetch, sooner after one
//! that failed. The repositories of a mirror set are due the same way, and at first with no interval too; one of them is
//! fetched at a time across all sets, `waitSeconds` after the one before ended, so hundreds of them are no burst on the
//! servers they come from. A pass of the job starts fetches for `git-server` `queue-pass-seconds` and leaves the rest due,
//! so what is left goes on in the next pass, after a restart too, and the mirrors people made come first in each.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::entity::EntityValue;
use moqui_lib::object::Value;

use crate::{
    lease, lock_set, long, millis, repository_states, rows_guard, text, untrusted_host_remote, GitProvider,
    GIT_MIRROR_SET, GIT_REPOSITORY, SKIPPED_HOST_REMOTES,
};

/// The wait between two fetches of a set that names none.
const DEFAULT_WAIT_SECONDS: i64 = 10;
/// The wait after a first failed fetch, doubled by each one more.
const FIRST_RETRY_MINUTES: i64 = 15;
/// The longest wait after failures of a repository with no interval: a set's that is fetched once.
const LAST_RETRY_MINUTES: i64 = 24 * 60;
/// How often a wait looks whether the server is stopping.
const WAIT_STEP: Duration = Duration::from_millis(250);
const GB: u64 = 1_000_000_000;

/// How many minutes after its last fetch a mirror is due: its interval, or less after failures. `None`: never.
fn minutes_to_next(interval: Option<i64>, fails: i64) -> Option<i64> {
    let interval = interval.filter(|minutes| *minutes > 0);
    if fails <= 0 {
        return interval;
    }
    let doubled = u32::try_from(fails - 1)
        .ok()
        .and_then(|times| 2_i64.checked_pow(times))
        .and_then(|times| times.checked_mul(FIRST_RETRY_MINUTES))
        .unwrap_or(i64::MAX);
    Some(doubled.min(interval.unwrap_or(LAST_RETRY_MINUTES)))
}

/// A mirror that may be due.
#[derive(Clone, Debug, Default)]
struct Candidate {
    id: String,
    /// The set that made it.
    set: Option<String>,
    interval: Option<i64>,
    last_fetch: Option<i64>,
    fails: i64,
}

impl Candidate {
    /// Whether it is due at `now` (milliseconds), its set having been asked to fetch all at `requested`.
    fn is_due(&self, now: i64, requested: Option<i64>) -> bool {
        let Some(last) = self.last_fetch else {
            // with no interval a person fetches a mirror of their own; a set's is fetched once at least
            return self.set.is_some() || minutes_to_next(self.interval, 0).is_some();
        };
        if self.set.is_some() && requested.is_some_and(|requested| requested > last) {
            return true;
        }
        let fails = if self.set.is_some() || self.interval.is_some_and(|minutes| minutes > 0) {
            self.fails
        } else {
            0
        };
        minutes_to_next(self.interval, fails).is_some_and(|minutes| last.saturating_add(minutes * 60_000) <= now)
    }
}

/// The order of a pass: the mirrors people made, then the sets' in turns, one of each set at a time, so a small set does
/// not wait for a large one. In each the ones never fetched come first, then those fetched longest ago.
fn in_order(mut due: Vec<Candidate>) -> Vec<Candidate> {
    due.sort_by(|a, b| (a.last_fetch, &a.id).cmp(&(b.last_fetch, &b.id)));
    let (of_sets, mut order): (Vec<Candidate>, Vec<Candidate>) =
        due.into_iter().partition(|candidate| candidate.set.is_some());
    let mut sets: BTreeMap<String, VecDeque<Candidate>> = BTreeMap::new();
    for candidate in of_sets {
        sets.entry(candidate.set.clone().unwrap_or_default())
            .or_default()
            .push_back(candidate);
    }
    while !sets.is_empty() {
        sets.retain(|_, queue| {
            order.extend(queue.pop_front());
            !queue.is_empty()
        });
    }
    order
}

/// What a set says of its fetches now.
struct Set {
    wait: Duration,
    paused: bool,
    min_free: u64,
    directory: Option<String>,
    requested: Option<i64>,
    held: Option<String>,
}

impl Set {
    fn of(row: &EntityValue) -> Self {
        let positive = |name: &str| long(row.get(name)).and_then(|number| u64::try_from(number).ok());
        Self {
            wait: Duration::from_secs(positive("waitSeconds").unwrap_or(DEFAULT_WAIT_SECONDS.unsigned_abs())),
            paused: text(row.get("paused")).as_deref() == Some("Y"),
            min_free: positive("minFreeGb").unwrap_or(0).saturating_mul(GB),
            directory: text(row.get("directory")),
            requested: millis(row.get("fetchRequestedDate")),
            held: text(row.get("heldReason")),
        }
    }

    /// Why no fetch of the set may start with `free` bytes left on its disk.
    fn hold(&self, free: Option<u64>) -> Option<String> {
        let free = free.filter(|free| *free < self.min_free)?;
        Some(format!(
            "the disk of its clones has {:.1} GB free, and the set keeps {} GB",
            free as f64 / GB as f64,
            self.min_free / GB
        ))
    }
}

/// How a pass goes on: until when it starts fetches, and how it waits (false when the server stops meanwhile).
pub(crate) struct Pace<'a> {
    pub until: Option<Instant>,
    pub wait: &'a mut dyn FnMut(Duration) -> bool,
}

/// Wait `time`; false when the server began to stop.
fn wait_or_stop(time: Duration) -> bool {
    let until = Instant::now() + time;
    let stopping = || {
        ExecutionContext::with_current(|ec| Arc::clone(ec.factory())).is_some_and(|factory| factory.is_shutting_down())
    };
    loop {
        if stopping() {
            return false;
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(WAIT_STEP));
    }
}

impl GitProvider {
    /// Fetch the `remote` repositories that are due, at the pace of the module's text. A failing repository is recorded on
    /// its state and logged, and the others are still fetched. (fetched, failed) ids.
    pub fn fetch_due(&self) -> Result<(Vec<String>, Vec<String>), Error> {
        self.fetch_due_at(&mut Pace {
            // a tenth less: the job runs as often as a pass may take, and a run that comes due in a pass is left out, so
            // one that ends right after it would leave the queue idle for as long again
            until: crate::queue_pass_seconds()
                .map(|seconds| Instant::now() + Duration::from_secs(seconds - seconds / 10)),
            wait: &mut wait_or_stop,
        })
    }

    pub(crate) fn fetch_due_at(&self, pace: &mut Pace<'_>) -> Result<(Vec<String>, Vec<String>), Error> {
        let entity = self.entity()?;
        // one member of a cluster fetches at a time; another's pass that finds it held leaves this one to it
        let Some(_pass) = lease::try_take(&entity, "fetch-due", lease::TTL)? else {
            tracing::debug!("the git mirror fetches are being made by another cluster member");
            return Ok((Vec::new(), Vec::new()));
        };
        let rows: HashMap<String, EntityValue> = {
            let _rows = rows_guard();
            entity
                .find(GIT_REPOSITORY)?
                .eq("repositoryKind", Value::string("remote"))
                .list()?
                .iter()
                .filter_map(|row| Some((text(row.get("repositoryId"))?, row.clone())))
                .collect()
        };
        // when each was last fetched is its state's
        let ids: Vec<String> = rows.keys().cloned().collect();
        let states = repository_states(&entity, &ids)?;
        let sets = self.mirror_sets()?;
        let now = jiff::Timestamp::now().as_millisecond();
        let due = rows
            .iter()
            // a set's repository that is archived is left out of it: the set would make a deleted one again
            .filter(|(_, row)| text(row.get("mirrorSetId")).is_none() || text(row.get("archivedDate")).is_none())
            .map(|(id, row)| {
                let state = states.get(id);
                Candidate {
                    id: id.clone(),
                    // of a set whose row is gone it is a mirror like any other
                    set: text(row.get("mirrorSetId")).filter(|set| sets.contains_key(set)),
                    interval: long(row.get("fetchIntervalMinutes")),
                    last_fetch: state.and_then(|state| millis(state.get("lastFetchDate"))),
                    fails: state.and_then(|state| long(state.get("fetchFailCount"))).unwrap_or(0),
                }
            })
            .filter(|candidate| {
                let set = candidate.set.as_ref().and_then(|set| sets.get(set));
                !set.is_some_and(|set| set.paused) && candidate.is_due(now, set.and_then(|set| set.requested))
            })
            .collect();
        let (mut fetched, mut failed) = (Vec::new(), Vec::new());
        // the sets that start no more in this pass
        let mut held: std::collections::HashSet<String> = std::collections::HashSet::new();
        for candidate in in_order(due) {
            if pace.until.is_some_and(|until| Instant::now() >= until) {
                tracing::info!("the git mirror fetches ran their time (git-server queue-pass-seconds); the rest wait");
                break;
            }
            let Candidate { id, set, .. } = candidate;
            if set.as_ref().is_some_and(|set| held.contains(set)) {
                continue;
            }
            let Some(row) = rows.get(&id) else { continue };
            if let Some(url) = untrusted_host_remote(row) {
                // once a repository and URL in the process, not each pass
                if lock_set(&SKIPPED_HOST_REMOTES).insert((id.clone(), url.clone())) {
                    tracing::error!(
                        repository = %id,
                        "git fetch skipped: its remoteUrl {} is not https and was not stored by a holder of \
                         GIT_REPOSITORY_ADMIN or the system (trustedRemoteUrl, Git.eecas.xml); such a holder saves it \
                         again",
                        moqui_core::outbound::redacted(&url)
                    );
                }
                failed.push(id);
                continue;
            }
            if lock_set(&self.inner.fetching).contains(&id) {
                tracing::debug!(repository = %id, "a fetch of it that a person started is running");
                continue;
            }
            if let Some(set) = &set {
                match self.set_turn(set, pace)? {
                    Turn::Fetch => {}
                    Turn::Hold => {
                        held.insert(set.clone());
                        continue;
                    }
                    Turn::End => break,
                }
            }
            let outcome = self.fetch(&id);
            if set.is_some() {
                *moqui_lib::sync::lock(&self.inner.last_set_fetch) = Some(Instant::now());
            }
            match outcome {
                Ok(_) => fetched.push(id),
                Err(err) => {
                    tracing::error!(repository = %id, "git fetch failed: {err}");
                    failed.push(id);
                }
            }
        }
        Ok((fetched, failed))
    }

    /// The sets in use, by id, as their rows are now.
    fn mirror_sets(&self) -> Result<HashMap<String, Set>, Error> {
        let _rows = rows_guard();
        let entity = self.entity()?;
        if !entity.table_ready(GIT_MIRROR_SET) {
            return Ok(HashMap::new());
        }
        Ok(entity
            .find(GIT_MIRROR_SET)?
            .list()?
            .iter()
            .filter_map(|row| Some((text(row.get("mirrorSetId"))?, Set::of(row))))
            .collect())
    }

    /// The turn of the next repository of the set `id`: wait for it, and read the set again, which a person may have
    /// paused or changed while the pass ran.
    fn set_turn(&self, id: &str, pace: &mut Pace<'_>) -> Result<Turn, Error> {
        let Some(set) = self.mirror_sets()?.remove(id).filter(|set| !set.paused) else {
            return Ok(Turn::Hold);
        };
        let place = set.directory.as_deref().map(Path::new).map(Path::to_path_buf);
        let place = place.unwrap_or_else(|| self.inner.runtime_dir.join("git"));
        let hold = set.hold(moqui_core::context::resources::available_bytes(&place));
        if hold != set.held {
            if let Some(why) = &hold {
                tracing::warn!(
                    mirror_set = id,
                    "the repositories of the mirror set are not fetched: {why}"
                );
            }
            self.remember_hold(id, hold.as_deref());
        }
        if hold.is_some() {
            return Ok(Turn::Hold);
        }
        let last = *moqui_lib::sync::lock(&self.inner.last_set_fetch);
        let left = last.map_or(Duration::ZERO, |last| set.wait.saturating_sub(last.elapsed()));
        // a wait past the end of the pass is the next pass's
        if pace.until.is_some_and(|until| Instant::now() + left >= until) {
            return Ok(Turn::End);
        }
        Ok(if left.is_zero() || (pace.wait)(left) {
            Turn::Fetch
        } else {
            Turn::End
        })
    }

    /// Why the job starts no fetch of a set, on its row, for the screens. A failure is logged.
    fn remember_hold(&self, id: &str, why: Option<&str>) {
        let _rows = rows_guard();
        let written = (|| -> Result<(), Error> {
            let entity = self.entity()?;
            let mut row = EntityValue::make(&entity, GIT_MIRROR_SET)?;
            row.set("mirrorSetId", Value::string(id));
            row.set("heldReason", why.map_or(Value::Null, Value::string));
            row.update(&entity)?;
            Ok(())
        })();
        if let Err(err) = written {
            tracing::error!(mirror_set = id, "cannot record why the mirror set is held: {err}");
        }
    }
}

/// What a pass does with the next repository of a set.
enum Turn {
    Fetch,
    /// Nothing of this set.
    Hold,
    /// Nothing more in this pass.
    End,
}

#[cfg(test)]
#[path = "fetch_due_tests.rs"]
mod tests;
