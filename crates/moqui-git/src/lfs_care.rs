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

//! What an operator does with the large files of a repository (`moqui operator git-lfs`, `check#GitLfsObjects` and
//! `move#GitLfsObjects`): read each against its oid, after a restore say, and move the content a repository on disk still
//! has in the database to its directory. Guide: docs/interfaces/Git-Hosting.md, "Large files".

use std::collections::BTreeSet;
use std::time::Instant;

use moqui_core::context::Error;
use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_core::resource::blob::{BlobStore, RunningHash};
use moqui_core::resource::disk::objects::{words, Condition as FileCondition};
use moqui_core::resource::source::{SourceReader, READ_WINDOW};
use moqui_lib::object::Value;

use super::gc::{GcOptions, Named};
use super::lfs_store::{NotStored, Recorded};
use super::server::lfs::GIT_LFS_OBJECT;
use super::{rows_guard, text, Definition, GitProvider, RepositoryKind, GIT_REPOSITORY};

/// The rows read at a time.
const PAGE: i64 = 200;

/// The most oids of each kind a check names.
const NAMED_AT_MOST: usize = 100;

/// Objects of one kind that a check found: how many, their bytes, and the first of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub count: u64,
    pub bytes: u64,
    pub oids: Vec<String>,
}

impl Found {
    fn add(&mut self, oid: &str, bytes: u64) {
        self.count += 1;
        self.bytes += bytes;
        if self.oids.len() < NAMED_AT_MOST {
            self.oids.push(oid.to_string());
        }
    }
}

/// What a check of a repository's LFS objects found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LfsCheck {
    pub repository_id: String,
    /// The objects with content that was read, or looked at with their size alone.
    pub checked: Found,
    /// Recorded, and the content is not there.
    pub missing: Found,
    /// The content has another size, or is not what the oid says.
    pub damaged: Found,
    /// A file in the repository names it, and the repository has no record of it: never uploaded, or lost with the
    /// database's rows. A push of all large files (`git lfs push --all`) brings it.
    pub not_recorded: Found,
    /// What nothing needs, as the next collection removes it.
    pub not_needed: Found,
    /// The objects of a repository on disk whose content is in the database.
    pub in_database: Found,
    /// Why the check ended before it was through, or a part of it was left out.
    pub stopped: Option<String>,
}

impl LfsCheck {
    /// No object is missing or damaged, and all were looked at.
    pub fn is_good(&self) -> bool {
        self.missing.count == 0 && self.damaged.count == 0 && self.stopped.is_none()
    }
}

/// What a move of a repository's LFS content to its directory did, or in a dry run would do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LfsMove {
    pub repository_id: String,
    pub moved: Found,
    /// What stays in the database, each named with why in the log.
    pub failed: Found,
    pub stopped: Option<String>,
}

/// What a run did for each repository, by its id: a failure is that repository's own.
pub type Outcomes<T> = Vec<(String, Result<T, Error>)>;

const OUT_OF_TIME: &str = "its time ran out: run it again for the rest";

/// The LFS rows of a repository after the oid `after`, a page of them.
fn rows_after(entity: &EntityFacade, repository_id: &str, after: &str) -> Result<Vec<EntityValue>, Error> {
    if !entity.table_ready(GIT_LFS_OBJECT) {
        return Ok(Vec::new());
    }
    let rows = entity
        .find(GIT_LFS_OBJECT)?
        .eq("repositoryId", Value::string(repository_id))
        .condition(Condition::greater("oid", Value::string(after)))
        .order_by("oid", false)
        .limit(PAGE)
        .list()?;
    Ok(rows.iter().cloned().collect())
}

impl GitProvider {
    /// The repositories to work on: the one named, or those of `kinds`.
    fn lfs_repositories(&self, repository_id: Option<&str>, kinds: &[&str]) -> Result<Vec<String>, Error> {
        if let Some(id) = repository_id {
            // one that is not there is an error
            return self.definition(id).map(|definition| vec![definition.id]);
        }
        let rows = self
            .entity()?
            .find(GIT_REPOSITORY)?
            .condition(Condition::is_in(
                "repositoryKind",
                kinds.iter().copied().map(Value::string).collect(),
            ))
            .select_field("repositoryId")
            .order_by("repositoryId", false)
            .list()?;
        Ok(rows.iter().filter_map(|row| text(row.get("repositoryId"))).collect())
    }

    /// Check the LFS objects of a repository, or of every one: each is there with its size and, with `read`, is what its
    /// oid says. One repository that cannot be checked is an error in its place, and the others still are.
    pub fn check_lfs(
        &self,
        repository_id: Option<&str>,
        read: bool,
        deadline: Instant,
    ) -> Result<Outcomes<LfsCheck>, Error> {
        let _rows = rows_guard();
        let ids = self.lfs_repositories(repository_id, &["db", "local"])?;
        Ok(ids
            .into_iter()
            .map(|id| {
                let checked = self.check_lfs_of(&id, read, deadline);
                (id, checked)
            })
            .collect())
    }

    fn check_lfs_of(&self, repository_id: &str, read: bool, deadline: Instant) -> Result<LfsCheck, Error> {
        let entity = self.entity()?;
        let definition = self.definition(repository_id)?;
        let files = Self::lfs_files(&definition);
        let mut check = LfsCheck {
            repository_id: repository_id.to_string(),
            ..LfsCheck::default()
        };
        let mut recorded_oids = BTreeSet::new();
        let mut after = String::new();
        loop {
            let page = rows_after(&entity, repository_id, &after)?;
            for row in &page {
                let oid = text(row.get("oid")).unwrap_or_default();
                let recorded = Recorded::of(row);
                after.clone_from(&oid);
                recorded_oids.insert(oid.clone());
                if check.stopped.is_some() {
                    continue;
                }
                if Instant::now() >= deadline {
                    check.stopped = Some(OUT_OF_TIME.to_string());
                    continue;
                }
                if !recorded.on_disk && definition.kind != RepositoryKind::Db {
                    check.in_database.add(&oid, recorded.size);
                }
                let condition = if recorded.on_disk {
                    if read {
                        files.check(&oid, recorded.size)
                    } else {
                        files.stat(&oid).map(|file| match file {
                            None => FileCondition::Missing,
                            Some(file) if file.size == recorded.size => FileCondition::Good,
                            Some(_) => FileCondition::Damaged,
                        })
                    }
                    .map_err(|err| Error::new(format!("the large file {oid}: {}", words(&err))))?
                } else {
                    blob_condition(&BlobStore::new(entity.clone()), &oid, recorded.size, read)?
                };
                match condition {
                    FileCondition::Good => {}
                    FileCondition::Missing => check.missing.add(&oid, recorded.size),
                    FileCondition::Damaged => check.damaged.add(&oid, recorded.size),
                }
                if condition != FileCondition::Missing {
                    check.checked.add(&oid, recorded.size);
                }
            }
            if page.is_empty() {
                break;
            }
        }
        let options = GcOptions::from_conf(true, deadline.saturating_duration_since(Instant::now()));
        // a repository that lacks a git object is not collected: that is said, with what was found of the large files
        let looked = self.gc_one(&entity, repository_id, &options).and_then(|report| {
            check.not_needed.count = report.lfs_deleted;
            check.not_needed.bytes = report.lfs_deleted_bytes;
            if definition.kind != RepositoryKind::Db && definition.path.join("HEAD").is_file() {
                let mut oids: Vec<String> = Named::of(self, &entity, &definition, &options)?
                    .oids
                    .into_iter()
                    .collect();
                oids.sort();
                for oid in oids.iter().filter(|oid| !recorded_oids.contains(*oid)) {
                    check.not_recorded.add(oid, 0);
                }
            }
            Ok(())
        });
        if let Err(err) = looked {
            check
                .stopped
                .get_or_insert_with(|| format!("what is needed was not read: {}", err.message()));
        }
        Ok(check)
    }

    /// Move the content of LFS objects that repositories on disk still have in the database to their directories: of
    /// `repository_id`, or of every `local` one. Each object is a step of its own, so a run that is broken off leaves
    /// nothing half moved, and the next one goes on: the file is written under a name nobody looks for, checked by its
    /// hash and size, forced onto the disk, read back from there, and given its name; then the row says that it is
    /// there. The blob stays until `gc#ContentBlobs` finds that nothing refers to it, days later. A disk without room
    /// ends the run of its repository only.
    pub fn move_lfs(
        &self,
        repository_id: Option<&str>,
        dry_run: bool,
        deadline: Instant,
    ) -> Result<Outcomes<LfsMove>, Error> {
        let _rows = rows_guard();
        // `local` alone: a mirror's fetches bring no large files
        let ids = self.lfs_repositories(repository_id, &["local"])?;
        if !dry_run {
            self.free_lfs_rows()?;
        }
        Ok(ids
            .into_iter()
            .map(|id| {
                let moved = self.move_lfs_of(&id, dry_run, deadline);
                (id, moved)
            })
            .collect())
    }

    fn move_lfs_of(&self, repository_id: &str, dry_run: bool, deadline: Instant) -> Result<LfsMove, Error> {
        let entity = self.entity()?;
        let definition = self.definition(repository_id)?;
        let mut report = LfsMove {
            repository_id: repository_id.to_string(),
            ..LfsMove::default()
        };
        if !self.lfs_to_disk(&definition) {
            report.stopped = Some(if definition.kind == RepositoryKind::Db {
                "the repository is in the database, and so are its large files".to_string()
            } else {
                "large files are kept in the database here (git-server lfs-local-storage, or a foreign key the database \
                 still has: see the log)"
                    .to_string()
            });
            return Ok(report);
        }
        let mut after = String::new();
        loop {
            let page = rows_after(&entity, repository_id, &after)?;
            if page.is_empty() {
                return Ok(report);
            }
            for row in &page {
                let oid = text(row.get("oid")).unwrap_or_default();
                after.clone_from(&oid);
                let recorded = Recorded::of(row);
                if recorded.on_disk {
                    continue;
                }
                if Instant::now() >= deadline {
                    report.stopped = Some(OUT_OF_TIME.to_string());
                    return Ok(report);
                }
                if dry_run {
                    report.moved.add(&oid, recorded.size);
                    continue;
                }
                match self.move_one(&entity, &definition, &oid, recorded.size) {
                    Ok(true) => report.moved.add(&oid, recorded.size),
                    // let go of meanwhile
                    Ok(false) => {}
                    Err(err) => {
                        tracing::error!(
                            repository = %repository_id,
                            "the large file {oid} was not moved to the disk: {}",
                            err.error.message()
                        );
                        report.failed.add(&oid, recorded.size);
                        if err.status == 507 {
                            report.stopped = Some("the disk has no room for the rest".to_string());
                            return Ok(report);
                        }
                    }
                }
            }
        }
    }

    /// Move one object; false when the repository has it no more, or it is on the disk already.
    fn move_one(
        &self,
        entity: &EntityFacade,
        definition: &Definition,
        oid: &str,
        size: u64,
    ) -> Result<bool, NotStored> {
        let fault = |err: Error| NotStored {
            status: 500,
            error: err,
        };
        let blobs = BlobStore::new(entity.clone());
        let info = blobs
            .stat(oid)
            .map_err(|err| fault(err.into()))?
            .ok_or_else(|| fault(Error::new("its content is missing in the database")))?;
        let arrived = self.lfs_to_file(definition, &mut SourceReader::new(blobs.source(&info)), Some(oid), size)?;
        // what the disk gives back, not only what was written to it
        let read = arrived.source().map_err(|err| fault(Error::new(words(&err))))?;
        let mut hash = RunningHash::default();
        let mut at = 0;
        while at < read.len() {
            let window = read.read_at(at, READ_WINDOW).map_err(|err| fault(err.into()))?;
            hash.update(&window);
            at += window.len() as u64;
        }
        if hash.id() != oid {
            return Err(fault(Error::new(
                "what was written to the disk reads back as something else",
            )));
        }
        drop(read);
        self.lfs_turn_of_care(definition, || {
            let row = self.lfs_row(&definition.id, oid).map_err(fault)?;
            let Some(mut row) = row.filter(|row| !Recorded::of(row).on_disk) else {
                return Ok(false);
            };
            arrived.place().map_err(|err| fault(Error::new(words(&err))))?;
            Self::lfs_own_tx(entity, || Self::lfs_now_on_disk(&mut row, entity)).map_err(fault)?;
            // the days it has left count from now, for who reads it at this moment
            if let Err(err) = blobs.freshen(oid) {
                tracing::warn!("the content blob {oid} was not freshened: {}", err.message());
            }
            Ok(true)
        })
    }
}

/// How the content blob of an object is.
fn blob_condition(blobs: &BlobStore, oid: &str, size: u64, read: bool) -> Result<FileCondition, Error> {
    let Some(info) = blobs.stat(oid)? else {
        return Ok(FileCondition::Missing);
    };
    if info.size != size {
        return Ok(FileCondition::Damaged);
    }
    if !read {
        return Ok(FileCondition::Good);
    }
    let source = blobs.source(&info);
    let mut hash = RunningHash::default();
    let mut at = 0;
    while at < size {
        // a chunk that is not there is damage, not the end of the check
        let window = match source.read_at(at, READ_WINDOW) {
            Ok(window) if !window.is_empty() => window,
            _ => return Ok(FileCondition::Damaged),
        };
        hash.update(&window);
        at += window.len() as u64;
    }
    Ok(if hash.id() == oid {
        FileCondition::Good
    } else {
        FileCondition::Damaged
    })
}
