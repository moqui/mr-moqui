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

//! The path index of a branch: each commit on its first-parent line with the files it changed (against its first
//! parent), and for each path (a file, or a directory with anything under it) the last commit that changed it. It is
//! built once per branch head and extended in place when the head moves forward, so a file list's modified dates and
//! users, a file's history (which follows an exact move: the same blob removed at one path and added at another in one
//! commit) and the log of commits under a directory read memory rather than walking the branch from its head on each
//! call. The index of another branch, or of a commit, holds only its own commits: from the first one that is on the
//! default branch's line it reads that branch's index. Indexes are kept per repository and branch, bounded in number and
//! in bytes ([`super::GitProvider`]).
//!
//! Building one takes a second or two for ten thousand commits, and minutes for a very large repository. So each caller
//! gives it only the time it can wait ([`SharedIndex::bring`]): the callers of one index share one build, which keeps
//! what it read when the time ends and goes on from there at the next call, and few builds run at once ([`Builds`]). An
//! index has limits ([`MAX_INDEX_COMMITS`], [`MAX_INDEX_BYTES`], [`MAX_BUILD_TIME`]); older history is then not in it.

use moqui_lib::sync::MutexGuard;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gix::objs::tree::EntryMode;
use gix::ObjectId;

use super::diff::{self, TreeWalk, WalkLimits};
use super::ops::{self, CommitInfo};
use super::store::GitStore;
use moqui_core::context::{Error, ResourceVersion};

/// How many commits an index holds; older history of a longer branch is not indexed (its files' last change is then
/// the oldest indexed commit, and their history stops there).
pub(crate) const MAX_INDEX_COMMITS: usize = 200_000;

/// About how many bytes an index is built with. A changed file takes about 250, so this is most of a million of them:
/// the whole history of most repositories, and the latest years of one as busy as the Linux kernel.
pub(crate) const MAX_INDEX_BYTES: usize = 200 * 1024 * 1024;

/// How long one index is built in all, the time of each caller added up.
const MAX_BUILD_TIME: Duration = Duration::from_secs(300);

/// An index is extended to this much over [`MAX_INDEX_COMMITS`] and [`MAX_INDEX_BYTES`] (a quarter) before it is built
/// again with the newest commits, so one at its limit is not built again at each push.
const fn with_room(limit: usize) -> usize {
    limit + limit / 4
}

/// How long a build runs without a turn of [`Builds`]: the few new commits of a push, or a small repository.
const FREE_BUILD: Duration = Duration::from_millis(100);

/// A file that a commit changed: its blob before (`None`: added) and after (`None`: removed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileChange {
    pub path: String,
    pub old: Option<ObjectId>,
    pub new: Option<ObjectId>,
}

/// A commit of the first-parent line and the files it changed.
#[derive(Debug)]
pub(crate) struct IndexedCommit {
    pub info: CommitInfo,
    pub changes: Vec<FileChange>,
}

impl IndexedCommit {
    /// As a version: the commit id, date, `Moqui-User-Id` and message (the note).
    pub(crate) fn version(&self, previous: Option<&IndexedCommit>) -> ResourceVersion {
        ResourceVersion {
            version_name: self.info.id.to_string(),
            previous_version_name: previous.map(|older| older.info.id.to_string()),
            version_date: ops::version_date(self.info.seconds),
            user_id: ops::user_of(&self.info.message),
            note: ops::note_of(&self.info.message),
        }
    }
}

/// One version of a file in its history: the commit and the file's blob there.
#[derive(Clone, Debug)]
pub(crate) struct FileVersion {
    pub commit: usize,
    pub blob: ObjectId,
}

/// The index of one branch at `head`.
#[derive(Debug, Default)]
pub(crate) struct BranchIndex {
    /// Oldest first, so extending the index keeps the positions `last` points to.
    commits: Vec<Arc<IndexedCommit>>,
    /// The position of each commit.
    positions: HashMap<ObjectId, usize>,
    /// Path (a file, or a directory: "" is the root) to the position of the last commit that changed it.
    last: HashMap<String, usize>,
    /// The branch has more commits than were indexed.
    pub truncated: bool,
    /// The commit of the default branch's line that the oldest commit here has for parent: older ones are in that
    /// branch's index.
    pub joins: Option<ObjectId>,
    /// A rough size, for the bound on the cache.
    pub bytes: usize,
}

/// What the files that differ between two trees are to the index: a submodule entry names a commit of another repository,
/// so it has no file here, and a change of a mode alone is none.
fn file_changes(changes: diff::Changes) -> Vec<FileChange> {
    let blob = |entry: Option<(EntryMode, ObjectId)>| entry.filter(|(mode, _)| !mode.is_commit()).map(|(_, id)| id);
    changes
        .files
        .into_iter()
        .map(|change| FileChange {
            path: change.path,
            old: blob(change.old),
            new: blob(change.new),
        })
        .filter(|change| change.old != change.new)
        .collect()
}

/// `path` and each directory it is in, up to the root ("").
fn with_directories(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(path), |path| {
        (!path.is_empty()).then(|| path.rsplit_once('/').map_or("", |(parent, _)| parent))
    })
}

fn commit_bytes(commit: &IndexedCommit) -> usize {
    224 + commit.info.message.len()
        + commit
            .changes
            .iter()
            .map(|change| 64 + change.path.len())
            .sum::<usize>()
}

/// Where a [`Build`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BuildEnd {
    /// At a commit the index that is extended, or the default branch's, has.
    Joined(ObjectId),
    /// At a limit, before the root.
    Limit,
    /// At the root commit.
    Root,
}

/// The commit a [`Build`] reads now.
#[derive(Debug)]
struct Reading {
    commit: CommitInfo,
    parent: Option<CommitInfo>,
    walk: TreeWalk,
}

/// The walk of a first-parent line from `head`, newest first, that makes an index or extends one. It stops when its time
/// ends and goes on from there when it is run again.
#[derive(Debug)]
struct Build {
    head: ObjectId,
    found: Vec<IndexedCommit>,
    /// Each changed path and directory to the position in `found` of its newest commit.
    seen: HashMap<String, usize>,
    reading: Option<Reading>,
    bytes: usize,
    spent: Duration,
    end: Option<BuildEnd>,
}

impl Build {
    fn new(head: ObjectId) -> Self {
        Self {
            head,
            found: Vec::new(),
            seen: HashMap::new(),
            reading: None,
            bytes: 0,
            spent: Duration::ZERO,
            end: None,
        }
    }

    /// Read commits until the end, or `until`; whether it has ended. `joins` says whether a commit (given with how many
    /// commits and bytes are read so far) is one to stop before.
    fn run(
        &mut self,
        store: &dyn GitStore,
        joins: &dyn Fn(&ObjectId, usize, usize) -> bool,
        until: Instant,
    ) -> Result<bool, Error> {
        let started = Instant::now();
        while self.end.is_none() {
            let now = Instant::now();
            if self.spent + (now - started) >= MAX_BUILD_TIME && !self.found.is_empty() {
                self.end = Some(BuildEnd::Limit);
            } else if now >= until {
                break;
            } else {
                self.step(store, joins, until)?;
            }
        }
        self.spent += started.elapsed();
        Ok(self.end.is_some())
    }

    /// Read one commit, or as much of it as there is time for.
    fn step(
        &mut self,
        store: &dyn GitStore,
        joins: &dyn Fn(&ObjectId, usize, usize) -> bool,
        until: Instant,
    ) -> Result<(), Error> {
        let mut reading = match self.reading.take() {
            Some(reading) => reading,
            None => {
                let commit = ops::read_commit(store, &self.head)?;
                match self.open(store, commit, joins)? {
                    Some(reading) => reading,
                    None => return Ok(()),
                }
            }
        };
        reading.walk.limits.until = Some(until);
        if !reading.walk.run(store)? {
            self.reading = Some(reading);
            return Ok(());
        }
        let full = reading.walk.full;
        let commit = IndexedCommit {
            info: reading.commit,
            changes: file_changes(reading.walk.finish()),
        };
        self.bytes += commit_bytes(&commit);
        let position = self.found.len();
        for change in &commit.changes {
            for path in with_directories(&change.path) {
                if self.seen.contains_key(path) {
                    // its directories are there too
                    break;
                }
                self.bytes += 48 + path.len();
                self.seen.insert(path.to_string(), position);
            }
        }
        self.found.push(commit);
        match reading.parent {
            None if full => self.end = Some(BuildEnd::Limit),
            None => self.end = Some(BuildEnd::Root),
            Some(_) if full || self.found.len() >= MAX_INDEX_COMMITS || self.bytes >= MAX_INDEX_BYTES => {
                self.end = Some(BuildEnd::Limit);
            }
            Some(parent) => self.reading = self.open(store, parent, joins)?,
        }
        Ok(())
    }

    /// Start on `commit`, or end before it when it is one to join.
    fn open(
        &mut self,
        store: &dyn GitStore,
        commit: CommitInfo,
        joins: &dyn Fn(&ObjectId, usize, usize) -> bool,
    ) -> Result<Option<Reading>, Error> {
        if joins(&commit.id, self.found.len(), self.bytes) {
            self.end = Some(BuildEnd::Joined(commit.id));
            return Ok(None);
        }
        let parent = match commit.parents.first() {
            Some(id) => Some(ops::read_commit(store, id)?),
            None => None,
        };
        // no commit alone takes the index past its size: a path is kept for the file, and for it and each directory in
        // the map of last changes
        let left = MAX_INDEX_BYTES.saturating_sub(self.bytes);
        let limits = WalkLimits {
            files: WalkLimits::WHOLE.files.min(left / 400).max(1),
            path_bytes: WalkLimits::WHOLE.path_bytes.min(left / 4).max(4096),
            ..WalkLimits::WHOLE
        };
        let walk = TreeWalk::new(parent.as_ref().map(|parent| &parent.tree), Some(&commit.tree), limits);
        Ok(Some(Reading { commit, parent, walk }))
    }
}

/// How many indexes are built at once.
#[derive(Debug)]
pub(crate) struct Builds {
    most: usize,
    running: Mutex<usize>,
    ended: Condvar,
}

impl Builds {
    pub(crate) fn new(most: usize) -> Self {
        Self {
            most,
            running: Mutex::new(0),
            ended: Condvar::new(),
        }
    }

    /// A turn to build, held until it is dropped; `None` when none was free by `until`.
    fn turn(&self, until: Instant) -> Option<BuildTurn<'_>> {
        let mut running = moqui_lib::sync::lock(&self.running);
        while *running >= self.most {
            let left = until
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())?;
            running = moqui_lib::sync::wait_timeout(&self.ended, running, left).0;
        }
        *running += 1;
        Some(BuildTurn(self))
    }
}

struct BuildTurn<'a>(&'a Builds);

impl Drop for BuildTurn<'_> {
    fn drop(&mut self) {
        *moqui_lib::sync::lock(&self.0.running) -= 1;
        self.0.ended.notify_one();
    }
}

/// The index of one branch or commit, as those who read it share it.
#[derive(Debug, Default)]
pub(crate) struct SharedIndex {
    state: Mutex<IndexState>,
    /// The caller that was building stopped.
    idle: Condvar,
}

#[derive(Debug, Default)]
struct IndexState {
    index: BranchIndex,
    /// A build not finished, kept for the next caller.
    build: Option<Build>,
    /// A caller is building now, with the build taken out of here.
    building: bool,
}

/// The one caller that builds; when it stops, for whatever reason, the next one can.
struct Building<'a> {
    shared: &'a SharedIndex,
    build: Option<Build>,
}

impl Drop for Building<'_> {
    fn drop(&mut self) {
        let mut state = moqui_lib::sync::lock(&self.shared.state);
        state.building = false;
        state.build = self.build.take();
        drop(state);
        self.shared.idle.notify_all();
    }
}

impl SharedIndex {
    /// Bring the index to have `head`, by `until`: at once when it does, else by waiting for the caller that builds it, or
    /// building it: the new commits when an indexed one is on the line of `head`, else a new index (the branch was
    /// replaced, as a fetch of a rewritten remote does). `base` is the default branch's index, for one of another branch
    /// or of a commit. False when there was not time; what was read is kept for the next call.
    pub(crate) fn bring(
        &self,
        store: &dyn GitStore,
        head: &ObjectId,
        base: Option<&SharedIndex>,
        builds: &Builds,
        until: Instant,
    ) -> Result<bool, Error> {
        loop {
            let mut state = moqui_lib::sync::lock(&self.state);
            if !state.joined(base) {
                state.index = BranchIndex::default();
            }
            if state.index.position(head).is_some() {
                return Ok(true);
            }
            if state.building {
                let Some(left) = until
                    .checked_duration_since(Instant::now())
                    .filter(|left| !left.is_zero())
                else {
                    return Ok(false);
                };
                drop(moqui_lib::sync::wait_timeout(&self.idle, state, left));
                continue;
            }
            // a build that is not finished is finished first, also when the branch has moved since: it is then extended
            let mut build = state.build.take().unwrap_or_else(|| Build::new(*head));
            let newest = state.index.commits.last().map(|commit| commit.info.id);
            let (commits, bytes) = (state.index.commits.len(), state.index.bytes);
            state.building = true;
            drop(state);
            let mut building = Building {
                shared: self,
                build: None,
            };
            // its own head always, so that the index then has it
            let built = build.head;
            let joins = |id: &ObjectId, found: usize, size: usize| {
                (newest.as_ref() == Some(id)
                    && commits + found <= with_room(MAX_INDEX_COMMITS)
                    && bytes + size <= with_room(MAX_INDEX_BYTES))
                    || (*id != built && base.is_some_and(|base| base.position(id).is_some()))
            };
            let mut ended = build.run(store, &joins, until.min(Instant::now() + FREE_BUILD))?;
            if !ended {
                if let Some(_turn) = builds.turn(until) {
                    ended = build.run(store, &joins, until)?;
                }
            }
            if !ended {
                building.build = Some(build);
                return Ok(false);
            }
            moqui_lib::sync::lock(&self.state).index.take(build);
        }
    }

    fn position(&self, id: &ObjectId) -> Option<usize> {
        moqui_lib::sync::lock(&self.state).index.position(id)
    }

    /// Run `query` on the index and the position of `head` in it; `None` when it does not have it.
    pub(crate) fn read<T>(&self, head: &ObjectId, query: impl FnOnce(&BranchIndex, usize) -> T) -> Option<T> {
        let state = moqui_lib::sync::lock(&self.state);
        let at = state.index.position(head)?;
        Some(query(&state.index, at))
    }

    /// About how many bytes it holds, a build not finished included.
    pub(crate) fn bytes(&self) -> usize {
        let state: MutexGuard<'_, IndexState> = moqui_lib::sync::lock(&self.state);
        state.index.bytes + state.build.as_ref().map_or(0, |build| build.bytes)
    }
}

impl IndexState {
    /// The commit the index joins, if it joins one, is still in `base`, which can have been built anew.
    fn joined(&self, base: Option<&SharedIndex>) -> bool {
        self.index
            .joins
            .is_none_or(|joins| base.is_some_and(|base| base.position(&joins).is_some()))
    }
}

impl BranchIndex {
    /// Take the commits of a finished build: after the ones here when it joined them, else in place of them.
    fn take(&mut self, build: Build) {
        let extends = match (build.end, self.commits.last()) {
            (Some(BuildEnd::Joined(id)), Some(newest)) => newest.info.id == id,
            _ => false,
        };
        if !extends {
            *self = Self {
                truncated: build.end == Some(BuildEnd::Limit),
                joins: match build.end {
                    Some(BuildEnd::Joined(id)) => Some(id),
                    _ => None,
                },
                ..Self::default()
            };
        }
        let newest = self.commits.len() + build.found.len();
        self.bytes += build.bytes;
        for (path, position) in build.seen {
            self.last.insert(path, newest - 1 - position);
        }
        for commit in build.found.into_iter().rev() {
            self.positions.insert(commit.info.id, self.commits.len());
            self.commits.push(Arc::new(commit));
        }
    }

    fn position(&self, id: &ObjectId) -> Option<usize> {
        self.positions.get(id).copied()
    }

    fn at(&self, position: usize) -> &IndexedCommit {
        &self.commits[position]
    }

    /// For each of `paths` (a file, or anything under a directory; "" is the whole branch) the last commit at or before
    /// the position `from` that changed it; `None` when no commit here did. A path older than the indexed commits of a
    /// truncated index answers the oldest one.
    pub(crate) fn last_changes(&self, from: usize, paths: &[String]) -> Vec<Option<Arc<IndexedCommit>>> {
        let mut found: Vec<Option<Arc<IndexedCommit>>> = vec![None; paths.len()];
        // those changed again after `from`, for a commit that is not the newest here: looked for backward from it
        let mut earlier: HashMap<&str, usize> = HashMap::new();
        for (slot, path) in paths.iter().enumerate() {
            match self.last.get(path) {
                Some(position) if *position <= from => found[slot] = Some(Arc::clone(&self.commits[*position])),
                Some(_) => {
                    earlier.insert(path, slot);
                }
                None => {}
            }
        }
        for commit in self.commits[..=from].iter().rev() {
            if earlier.is_empty() {
                break;
            }
            for change in &commit.changes {
                for path in with_directories(&change.path) {
                    if let Some(slot) = earlier.remove(path) {
                        found[slot] = Some(Arc::clone(commit));
                    }
                }
            }
        }
        if self.truncated {
            for slot in found.iter_mut().filter(|slot| slot.is_none()) {
                *slot = self.commits.first().cloned();
            }
        }
        found
    }

    /// The versions of the file at `path` from the position `from`, newest first: each commit whose copy of the file
    /// differs from its parent's (a commit that removes it is not one). The history follows a move back to the path the
    /// file had before: a commit that adds the file with the blob another path of the same commit removed.
    pub(crate) fn history(&self, from: usize, path: &str) -> Vec<FileVersion> {
        let mut tracking = path.to_string();
        let mut found = Vec::new();
        for position in (0..=from).rev() {
            let commit = self.at(position);
            let Some(change) = commit.changes.iter().find(|change| change.path == tracking) else {
                continue;
            };
            let Some(blob) = change.new else {
                continue;
            };
            found.push(FileVersion { commit: position, blob });
            if change.old.is_none() {
                if let Some(source) = commit
                    .changes
                    .iter()
                    .find(|other| other.new.is_none() && other.old == Some(blob) && other.path != tracking)
                {
                    tracking = source.path.clone();
                }
            }
        }
        found
    }

    /// [`Self::history`] as versions, each one's previous version the next older.
    pub(crate) fn versions(&self, from: usize, path: &str) -> Vec<(ResourceVersion, FileVersion)> {
        let history = self.history(from, path);
        history
            .iter()
            .enumerate()
            .map(|(index, version)| {
                let previous = history.get(index + 1).map(|older| self.at(older.commit));
                (self.at(version.commit).version(previous), version.clone())
            })
            .collect()
    }

    /// The commits from the position `from` that changed anything at or under `path`, newest first, at most `limit`,
    /// each with the paths it changed there (relative to `path`; empty for the file itself).
    pub(crate) fn log(&self, from: usize, path: &str, limit: usize) -> Vec<(ResourceVersion, Vec<String>)> {
        let prefix = if path.is_empty() {
            String::new()
        } else {
            format!("{path}/")
        };
        let mut found = Vec::new();
        for position in (0..=from).rev() {
            if found.len() >= limit {
                break;
            }
            let commit = self.at(position);
            let paths: Vec<String> = commit
                .changes
                .iter()
                .filter_map(|change| {
                    if path.is_empty() {
                        Some(change.path.clone())
                    } else if change.path == path {
                        Some(String::new())
                    } else {
                        change.path.strip_prefix(&prefix).map(str::to_string)
                    }
                })
                .collect();
            if paths.is_empty() {
                continue;
            }
            let previous = position.checked_sub(1).map(|older| self.at(older));
            found.push((commit.version(previous), paths));
        }
        found
    }
}

#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;
