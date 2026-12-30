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

//! The LFS objects of a `local` repository that nothing needs any more, as a `db` repository's are let go with its rows
//! (`super::sweep_lfs`): those that no pointer names in what is kept, and that no writer asked for in the last
//! `git-server` `gc-prune-days`. A run holds the repository's collection lease and goes:
//!
//! 1. The candidates: the objects recorded before the cutoff, and the files with no record written before it (an upload
//!    that was refused or cut short after its file had its name). With none it ends.
//! 2. What is kept: what the refs reach (branches, tags, the heads of merge requests; a missing object there stops the
//!    run), and what the collection of the git objects keeps beside it: the changes in progress and of the reflog
//!    window, the forks' refs, the objects written lately, packs with a `.keep`. The pointers in it name the objects that
//!    stay.
//! 3. The others go, some at a time, each time in the repository's turn, so no push, write or upload is halfway. The
//!    refs are read again there, and what a ref that moved reaches is kept too. A file asked for since (an upload, or a
//!    batch that was told the object is there: [`ObjectFiles::freshen`]) stays. The record is deleted, for good, before
//!    the file: what stops in between leaves a file with no record, which the next run takes.
//!
//! What an upload is writing has another name, and goes only when it was left alone for a day ([`UPLOAD_AGE`]): another
//! server on the same disk may be at it.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use gix::objs::Kind;
use gix::ObjectId;
use moqui_core::context::Error;
use moqui_core::entity::EntityFacade;
use moqui_core::resource::disk::objects::{words, ObjectFiles};
use moqui_lib::object::Value;

use super::super::fs::FsStore;
use super::super::lfs_store::Recorded;
use super::super::server::lfs::{pointer, GIT_LFS_OBJECT, MAX_POINTER};
use super::super::store::GitStore;
use super::super::{millis, text, Definition, GitProvider};
use super::{local, now_millis, GcOptions, GcReport};

/// How long the file of an upload is left alone after its last byte.
const UPLOAD_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// The objects removed in one turn: the repository's writers wait for no more than these.
const IN_ONE_TURN: usize = 100;

/// What is kept of a repository's git objects, and the LFS objects its pointers name.
pub(crate) struct Named {
    store: FsStore,
    /// The refs that were read, by what they point to.
    tips: HashSet<ObjectId>,
    reached: HashSet<ObjectId>,
    pub(crate) oids: HashSet<String>,
}

impl Named {
    /// Of the `local` or `remote` repository `definition`, as its refs are now.
    pub(crate) fn of(
        provider: &GitProvider,
        entity: &EntityFacade,
        definition: &Definition,
        options: &GcOptions,
    ) -> Result<Self, Error> {
        let id = definition.id.as_str();
        let store = FsStore::open(&definition.path)?;
        let cutoff = now_millis() - options.prune_millis;
        let (packs, loose) = local::list_files(&definition.path.join("objects"))?;
        let roots = provider.gc_roots(entity, id, &store, options)?;
        let mut reached = HashSet::new();
        local::reach(&store, id, &roots.refs, true, &mut reached)?;
        local::reach(&store, id, &roots.others, false, &mut reached)?;
        for (member, roots) in &provider.network_roots(id, definition.network.as_deref(), options)? {
            local::reach(member.store.as_ref(), id, &roots.refs, false, &mut reached)?;
            local::reach(member.store.as_ref(), id, &roots.others, false, &mut reached)?;
        }
        let mut recent: Vec<ObjectId> = loose
            .iter()
            .filter(|file| file.millis >= cutoff)
            .map(|file| file.id)
            .collect();
        for pack in packs.iter().filter(|pack| pack.keep || pack.millis >= cutoff) {
            recent.extend(local::pack_objects(pack)?.into_iter().map(|(object, _)| object));
        }
        local::reach(&store, id, &recent, false, &mut reached)?;
        let mut named = Self {
            store,
            tips: roots.refs.into_iter().collect(),
            reached: HashSet::new(),
            oids: HashSet::new(),
        };
        named.add(reached)?;
        Ok(named)
    }

    /// Keep `reached` too, with what its pointers name.
    fn add(&mut self, reached: HashSet<ObjectId>) -> Result<(), Error> {
        for object in &reached {
            if self.reached.contains(object) || self.store.object_size(object)?.is_none_or(|size| size > MAX_POINTER) {
                continue;
            }
            if let Some((Kind::Blob, data)) = self.store.find(object)? {
                self.oids.extend(pointer(&data).map(|(oid, _)| oid));
            }
        }
        self.reached.extend(reached);
        Ok(())
    }

    /// Read the refs again, in the repository's turn: what one that moved reaches is kept too.
    fn again(&mut self, repository_id: &str) -> Result<(), Error> {
        let moved: Vec<ObjectId> = self
            .store
            .list_refs("refs/")?
            .into_iter()
            .map(|(_, tip)| tip)
            .filter(|tip| !self.tips.contains(tip))
            .collect();
        if moved.is_empty() {
            return Ok(());
        }
        let mut reached = self.reached.clone();
        local::reach(&self.store, repository_id, &moved, false, &mut reached)?;
        reached.retain(|object| !self.reached.contains(object));
        self.add(reached)?;
        self.tips.extend(moved);
        Ok(())
    }
}

/// An object that may go.
struct Candidate {
    size: u64,
    /// It has a row: `None` for a file alone.
    recorded: Option<Recorded>,
}

/// What was recorded before `cutoff`, and the files with no record written before it, by oid.
fn candidates(
    entity: &EntityFacade,
    definition: &Definition,
    files: &ObjectFiles,
    cutoff: i64,
) -> Result<BTreeMap<String, Candidate>, Error> {
    let mut found = BTreeMap::new();
    let mut recorded = HashSet::new();
    if entity.table_ready(GIT_LFS_OBJECT) {
        let rows = entity
            .find(GIT_LFS_OBJECT)?
            .eq("repositoryId", Value::string(&definition.id))
            .list()?;
        for row in rows.iter() {
            let oid = text(row.get("oid")).unwrap_or_default();
            if millis(row.get("uploadedDate")).is_none_or(|uploaded| uploaded < cutoff) {
                let row = Recorded::of(row);
                found.insert(
                    oid.clone(),
                    Candidate {
                        size: row.size,
                        recorded: Some(row),
                    },
                );
            }
            recorded.insert(oid);
        }
    }
    files
        .each(&mut |file| {
            if file.modified < cutoff && !recorded.contains(&file.id) {
                found.insert(
                    file.id,
                    Candidate {
                        size: file.size,
                        recorded: None,
                    },
                );
            }
            true
        })
        .map_err(|err| Error::new(format!("the large files could not be listed: {}", words(&err))))?;
    Ok(found)
}

/// One run over the large files of the `local` repository `definition`.
pub(super) fn collect(
    provider: &GitProvider,
    entity: &EntityFacade,
    definition: &Definition,
    options: &GcOptions,
    report: &mut GcReport,
) -> Result<(), Error> {
    let id = definition.id.as_str();
    if !definition.path.join("HEAD").is_file() {
        return Ok(());
    }
    let cutoff = now_millis() - options.prune_millis;
    let files = GitProvider::lfs_files(definition);
    if !options.dry_run {
        match files.sweep(UPLOAD_AGE) {
            Ok(0) => {}
            Ok(gone) => tracing::info!(repository = %id, "removed {gone} large files whose upload never ended"),
            Err(err) => tracing::error!(repository = %id, "unfinished large files were not removed: {err}"),
        }
    }
    let mut candidates = candidates(entity, definition, &files, cutoff)?;
    if candidates.is_empty() {
        return Ok(());
    }
    let mut named = Named::of(provider, entity, definition, options)?;
    candidates.retain(|oid, _| !named.oids.contains(oid));
    let candidates: Vec<(String, Candidate)> = candidates.into_iter().collect();
    for some in candidates.chunks(IN_ONE_TURN) {
        if options.dry_run {
            for (oid, candidate) in some {
                if goes(&files, oid, candidate, cutoff)? {
                    report.lfs_deleted += 1;
                    report.lfs_deleted_bytes += candidate.size;
                }
            }
            continue;
        }
        // an archived repository is collected too, so this is not the turn of a writer (lfs_turn)
        let shared = provider.shared_turn(id, definition.kind)?;
        let lock = provider.lock_of(id);
        let _turn = moqui_lib::sync::lock(&lock);
        named.again(id)?;
        for (oid, candidate) in some {
            if named.oids.contains(oid) {
                continue;
            }
            // nothing is removed by a member that lost the lease to another
            crate::lease::check(shared.as_ref())?;
            match let_go(entity, definition, &files, oid, candidate, cutoff) {
                Ok(true) => {
                    report.lfs_deleted += 1;
                    report.lfs_deleted_bytes += candidate.size;
                }
                Ok(false) => {}
                Err(err) => {
                    tracing::error!(repository = %id, "the large file {oid} was not removed: {}", err.message())
                }
            }
        }
    }
    Ok(())
}

/// Whether a candidate that nothing names goes: its file, when it has one, was not asked for since the cutoff.
fn goes(files: &ObjectFiles, oid: &str, candidate: &Candidate, cutoff: i64) -> Result<bool, Error> {
    let file = files
        .stat(oid)
        .map_err(|err| Error::new(format!("the large file {oid}: {}", words(&err))))?;
    Ok(match (file, candidate.recorded) {
        (Some(file), _) => file.modified < cutoff,
        // recorded in the database, or a file that is gone already: the record goes
        (None, recorded) => recorded.is_some(),
    })
}

/// Remove the record and then the file, in the repository's turn, when both are still as old as they were.
fn let_go(
    entity: &EntityFacade,
    definition: &Definition,
    files: &ObjectFiles,
    oid: &str,
    candidate: &Candidate,
    cutoff: i64,
) -> Result<bool, Error> {
    if !goes(files, oid, candidate, cutoff)? {
        return Ok(false);
    }
    let old = GitProvider::lfs_own_tx(entity, || {
        let row = entity
            .find(GIT_LFS_OBJECT)?
            .eq("repositoryId", Value::string(&definition.id))
            .eq("oid", Value::string(oid))
            .one()?;
        let Some(row) = row else {
            return Ok(true);
        };
        if millis(row.get("uploadedDate")).is_some_and(|uploaded| uploaded >= cutoff) {
            return Ok(false);
        }
        row.delete(entity)?;
        Ok(true)
    })?;
    if old {
        files.remove(oid).map_err(|err| Error::new(words(&err)))?;
    }
    Ok(old)
}
