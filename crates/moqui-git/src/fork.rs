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

//! Forks and the heads of merge requests (docs/interfaces/Git-Hosting.md, Forks and Merge requests; plans/Dogfood.md
//! F4, F5). A fork is a repository of the same kind as its parent, in the parent's fork network
//! (`GitRepository.forkNetworkId`, the root's id), with refs of its own:
//!
//! - a `db` fork has no object rows of its own: the network's objects are the rows of the root's id
//!   ([`crate::db::DbStore::in_network`]), so rows written before a repository had forks stay as they are, and a
//!   fork's new objects are marked with it (`addedRepositoryId`) for its usage;
//! - a `local` fork reads its parent's objects through `objects/info/alternates` and keeps its new ones in its own
//!   directory, so a merge request from it copies them to its target.
//!
//! What a repository's readers read by id is decided by its refs ([`crate::reach`]), never by what its store holds.

use std::collections::HashSet;

use gix::ObjectId;

use super::diff::WalkLimits;
use super::lfs_store::{Incoming, Recorded};
use super::store::{RefEdit, RefOutcome};
use super::{fs, rows_guard, text, Definition, GitProvider, RepositoryKind, GIT_REPOSITORY};
use moqui_core::context::Error;
use moqui_core::entity::{Condition, EntityValue};
use moqui_core::resource::blob::BlobStore;
use moqui_core::resource::disk::objects::words;
use moqui_lib::object::Value;

use crate::server::lfs::GIT_LFS_OBJECT;

/// `GitObject.addedRepositoryId` of the rows a fork that was deleted added: counted in no repository's usage.
pub(crate) const DELETED_FORK: &str = "_DELETED_FORK_";

/// `to` as a path relative to the directory `from` (both absolute, with links followed).
fn relative_path(from: &std::path::Path, to: &std::path::Path) -> std::path::PathBuf {
    let (from, to): (Vec<_>, Vec<_>) = (from.components().collect(), to.components().collect());
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut relative = std::path::PathBuf::new();
    for _ in common..from.len() {
        relative.push("..");
    }
    for part in &to[common..] {
        relative.push(part);
    }
    relative
}

/// The refs a fork starts with: its parent's branches and tags as they are now.
const FORKED: [&str; 2] = ["refs/heads/", "refs/tags/"];

impl GitProvider {
    /// The repositories of the fork network `network`, its root among them, by id.
    pub(crate) fn network_members(&self, network: &str) -> Result<Vec<String>, Error> {
        let _rows = rows_guard();
        let rows = self
            .entity()?
            .find(GIT_REPOSITORY)?
            .eq("forkNetworkId", Value::string(network))
            .select_field("repositoryId")
            .list()?;
        Ok(rows.iter().filter_map(|row| text(row.get("repositoryId"))).collect())
    }

    /// The repositories forked from `repository_id`, and those of the network it is the root of.
    pub(crate) fn forks_of(&self, repository_id: &str) -> Result<Vec<String>, Error> {
        let _rows = rows_guard();
        let rows = self
            .entity()?
            .find(GIT_REPOSITORY)?
            .condition(Condition::or(vec![
                Condition::equals("forkOfRepositoryId", Value::string(repository_id)),
                Condition::equals("forkNetworkId", Value::string(repository_id)),
            ]))
            .select_field("repositoryId")
            .list()?;
        Ok(rows
            .iter()
            .filter_map(|row| text(row.get("repositoryId")))
            .filter(|id| id != repository_id)
            .collect())
    }

    /// Make `repository_id` a fork of `source_id`: a repository of the same kind in the source's fork network (the
    /// source becomes a network's root when it is in none), with the source's branches and tags as its own refs, its
    /// default branch, and its LFS objects ([`GitProvider::copy_lfs_rows`]). A `local` fork's directory is
    /// `local_path` (as `GitRepository.localPath`), else `runtime/git/<repositoryId>`. How many refs it has.
    ///
    /// # Errors
    ///
    /// A source that is a `remote` mirror, and an id that is already a repository's.
    pub(crate) fn fork(
        &self,
        source_id: &str,
        repository_id: &str,
        description: Option<&str>,
        local_path: Option<&str>,
    ) -> Result<usize, Error> {
        // where a fork's directory goes is a name under runtime/git or a listed root, checked before anything is made
        if let Some(path) = local_path {
            self.path_of(repository_id, Some(path.to_string()))?;
        }
        let source = self.repo(source_id)?;
        if source.definition.kind == RepositoryKind::Remote {
            return Err(Error::new(format!(
                "git repository {source_id} is a mirror of another repository, and is not forked"
            )));
        }
        let entity = self.entity()?;
        let network = source.definition.objects_id().to_string();
        // with the source's writers and its delete: a source that is going (delete#GitRepository marks it archived
        // first, and then looks for forks under this lock) or archived is not forked
        // and with a delete on another cluster member: the source's lease, kept until this transaction ends, so a
        // delete that takes it next finds the fork's row (shared.rs, docs/interfaces/Git-Hosting.md); taken before
        // this process's lock, which a writer of the source then never holds while it waits for the lease
        let lease = self.repository_lease(source_id)?;
        let lock = self.lock_of(source_id);
        let _turn = moqui_lib::sync::lock(&lock);
        let transactions = entity.transactions_for(GIT_REPOSITORY)?;
        let _lease = if transactions.in_transaction() {
            lease.until_transaction_end(&transactions)?;
            None
        } else {
            Some(lease)
        };
        if source.definition.kind == RepositoryKind::Local {
            self.may_make_on_disk(repository_id)?;
        }
        if self.definition(source_id)?.archived {
            return Err(Error::new(format!(
                "GitArchived: git repository {source_id} is archived or being deleted, and is not forked"
            )));
        }
        {
            let _rows = rows_guard();
            if entity
                .find(GIT_REPOSITORY)?
                .eq("repositoryId", Value::string(repository_id))
                .one()?
                .is_some()
            {
                return Err(Error::new(format!(
                    "GitRepositoryExists: git repository {repository_id} is there already"
                )));
            }
            if source.definition.network.is_none() {
                // the source's objects are the network's from now on: for a db one, the rows it has
                let mut row = EntityValue::make(&entity, GIT_REPOSITORY)?;
                row.set("repositoryId", Value::string(source_id));
                row.set("forkNetworkId", Value::string(source_id));
                row.update(&entity)?;
                self.refresh(source_id);
            }
            let mut row = EntityValue::make(&entity, GIT_REPOSITORY)?;
            row.set("repositoryId", Value::string(repository_id));
            row.set(
                "repositoryKind",
                Value::string(match source.definition.kind {
                    RepositoryKind::Db => "db",
                    _ => "local",
                }),
            );
            row.set("branch", Value::string(&source.definition.branch));
            if let (RepositoryKind::Local, Some(path)) = (source.definition.kind, local_path) {
                row.set("localPath", Value::string(path));
            }
            row.set("description", description.map_or(Value::Null, Value::string));
            row.set("forkOfRepositoryId", Value::string(source_id));
            row.set("forkNetworkId", Value::string(&network));
            row.create(&entity)?;
        }
        self.refresh(repository_id);
        let mut refs = Vec::new();
        for prefix in FORKED {
            refs.extend(source.store.list_refs(prefix)?);
        }
        let fork = self.definition(repository_id)?;
        if fork.kind == RepositoryKind::Local {
            if fork.path.join("HEAD").exists() {
                return Err(Error::new(format!(
                    "the directory {} of the new repository is a repository already",
                    fork.path.display()
                )));
            }
            self.root_is_there(&fork)?;
            fs::FsStore::init(&fork.path, &fork.branch)?;
            // the parent's objects, read where they are; the fork's new ones go in its own directory
            let objects = std::fs::canonicalize(source.definition.path.join("objects")).map_err(|err| {
                Error::new(format!(
                    "the objects of git repository {source_id} at {}: {err}",
                    source.definition.path.display()
                ))
            })?;
            let alternates = fork.path.join("objects").join("info").join("alternates");
            if let Some(parent) = alternates.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|err| Error::new(format!("cannot create {}: {err}", parent.display())))?;
            }
            // relative to the fork's own objects directory, as git reads it, so the two move together
            let own = std::fs::canonicalize(fork.path.join("objects"))
                .map_err(|err| Error::new(format!("the objects of the new git repository {repository_id}: {err}")))?;
            crate::durable::replace(
                &alternates,
                format!("{}\n", relative_path(&own, &objects).display()).as_bytes(),
            )?;
        }
        let opened = self.open(fork)?;
        let edits: Vec<RefEdit> = refs
            .iter()
            .map(|(name, id)| RefEdit {
                name: name.clone(),
                expected: None,
                new: Some(*id),
            })
            .collect();
        if !edits.is_empty() {
            let outcomes = opened.store.update_refs(&edits, true)?;
            if outcomes.iter().any(|outcome| *outcome != RefOutcome::Updated) {
                return Err(Error::new(format!(
                    "the refs of the new git repository {repository_id} were not written"
                )));
            }
        }
        let head = opened
            .store
            .read_ref(&super::ops::branch_ref(&opened.definition.branch))?;
        self.remember_head(repository_id, head);
        self.copy_lfs_rows(&source.definition, &opened.definition)?;
        self.refresh(repository_id);
        Ok(refs.len())
    }

    /// Give the new repository `to` the LFS objects of `from`. Content in the database is stored once, so its row is all;
    /// a file is given a second name in the directory of `to`, or copied where the two are on different disks, so that
    /// neither repository's collection or delete takes the other's.
    fn copy_lfs_rows(&self, from: &Definition, to: &Definition) -> Result<(), Error> {
        let _rows = rows_guard();
        let entity = self.entity()?;
        if !entity.table_ready(GIT_LFS_OBJECT) {
            return Ok(());
        }
        let rows = entity
            .find(GIT_LFS_OBJECT)?
            .eq("repositoryId", Value::string(&from.id))
            .list()?;
        let (theirs, ours) = (Self::lfs_files(from), Self::lfs_files(to));
        for row in rows.iter() {
            // one that is not given is logged and the others still are: its file reads as its pointer
            let copied = (|| -> Result<(), Error> {
                let recorded = Recorded::of(row);
                let oid = text(row.get("oid")).unwrap_or_default();
                let mut on_disk = recorded.on_disk;
                if on_disk
                    && !ours
                        .take_from(&theirs, &oid, recorded.size)
                        .map_err(|err| Error::new(words(&err)))?
                {
                    // the database's copy while it has one
                    if self.lfs_blob(&oid, recorded.size)?.is_none() {
                        return Err(Error::new("its content is missing on the server's disk"));
                    }
                    BlobStore::new(entity.clone()).freshen(&oid)?;
                    on_disk = false;
                }
                let mut copy = EntityValue::make(&entity, GIT_LFS_OBJECT)?;
                for field in ["oid", "objectSize", "storageKind", "uploadedByUserId", "uploadedDate"] {
                    copy.set(field, row.get(field).cloned().unwrap_or(Value::Null));
                }
                if !on_disk {
                    copy.set("storageKind", Value::Null);
                }
                copy.set("repositoryId", Value::string(&to.id));
                copy.create(&entity)?;
                Ok(())
            })();
            if let Err(err) = copied {
                tracing::error!(
                    repository = %to.id,
                    "the LFS object {} of {} was not given to its fork: {err}",
                    text(row.get("oid")).unwrap_or_default(),
                    from.id
                );
            }
        }
        Ok(())
    }

    /// Make the LFS objects that the commit `head` adds over the branches of repository `to` objects of `to` too,
    /// when repository `from` has them: the pointers among the files `head` changes from its merge base with
    /// `base`, at most 5,000 files. Each goes through the upload check an upload of it would
    /// (`lfs-upload-check-service`), so a quota holds; a refusal is the error. How many were linked.
    pub(crate) fn share_lfs(
        &self,
        from: &str,
        to: &str,
        base: Option<ObjectId>,
        head: ObjectId,
    ) -> Result<usize, Error> {
        use super::server::lfs::{pointer, MAX_POINTER};
        if from == to {
            return Ok(0);
        }
        let entity = self.entity()?;
        let has_any = {
            let _rows = rows_guard();
            entity.table_ready(GIT_LFS_OBJECT)
                && entity
                    .find(GIT_LFS_OBJECT)?
                    .eq("repositoryId", Value::string(from))
                    .limit(1)
                    .list()?
                    .iter()
                    .next()
                    .is_some()
        };
        if !has_any {
            return Ok(0);
        }
        let source = self.definition(from)?;
        let target = self.repo(to)?;
        let store = target.store.as_ref();
        let from_tree = match base {
            Some(base) => match super::merge::merge_base(store, &base, &head)? {
                Some(common) => Some(super::ops::read_commit(store, &common)?.tree),
                None => None,
            },
            None => None,
        };
        let to_tree = super::ops::read_commit(store, &head)?.tree;
        let changes = super::diff::tree_changes(store, from_tree.as_ref(), Some(&to_tree), &WalkLimits::COMPARE)?;
        let mut linked = 0;
        for change in changes.files.iter().take(5000) {
            let Some((mode, blob)) = change.new else { continue };
            if mode.is_tree() || store.object_size(&blob)?.is_none_or(|size| size > MAX_POINTER) {
                continue;
            }
            let Some((_, data)) = store.find(&blob)? else { continue };
            let Some((oid, _)) = pointer(&data) else { continue };
            let Some(recorded) = self.lfs_recorded(from, &oid)? else {
                continue;
            };
            let readable = recorded.on_disk
                && Self::lfs_files(&source)
                    .stat(&oid)
                    .is_ok_and(|file| file.is_some_and(|file| file.size == recorded.size));
            let incoming = if readable {
                Incoming::Of(Self::lfs_files(&source), oid, recorded.size)
            } else {
                // in the database already, for a repository on disk too: its row is all, and a move takes it later
                match self.lfs_blob(&oid, recorded.size)? {
                    Some(info) => Incoming::Database(info),
                    // the others still come: this one reads as its pointer until who has it pushes it again
                    None => {
                        tracing::error!(repository = %to, "the content of the large file {oid} of {from} is missing on \
                            the server, and was not brought with a merge request");
                        continue;
                    }
                }
            };
            let (oid, size) = (incoming.id().to_string(), incoming.size());
            match self.link_lfs(&target.definition, incoming) {
                Ok(true) => linked += 1,
                Ok(false) => {}
                // the disk could not give or take it: the others still come; a refusal, or no room, is the answer
                Err(err) if err.status == 500 => {
                    tracing::error!(repository = %to, "the large file {oid} of {from} ({size} bytes) was not brought with a \
                        merge request: {}", err.error.message());
                }
                Err(err) => return Err(err.into()),
            }
        }
        Ok(linked)
    }

    /// Bring the commit `head` of repository `from` and what it reaches to repository `to`, when `to` does not have
    /// it: nothing for two `db` repositories of one network, a copy as a push makes it between directories. How
    /// many objects were copied.
    pub(crate) fn share_objects(&self, from: &str, to: &str, head: ObjectId) -> Result<usize, Error> {
        if from == to {
            return Ok(0);
        }
        let (source, target) = (self.repo(from)?, self.repo(to)?);
        if target.store.object_size(&head)?.is_some() {
            return Ok(0);
        }
        // what both have: the target's branches the source can read (a fork reads its parent's objects as they were)
        let tips: Vec<ObjectId> = target
            .store
            .list_refs("refs/heads/")?
            .into_iter()
            .map(|(_, id)| id)
            .collect();
        let known: HashSet<ObjectId> = source.store.contains_many(&tips)?;
        let haves: Vec<ObjectId> = tips.into_iter().filter(|id| known.contains(id)).collect();
        let lock = self.lock_of(to);
        let copied = {
            let shared = self.shared_turn(to, target.definition.kind)?;
            let _turn = moqui_lib::sync::lock(&lock);
            self.still_writable(to)?;
            crate::lease::check(shared.as_ref())?;
            super::server::copy_objects(
                source.store.as_ref(),
                target.store.as_ref(),
                head,
                &haves,
                &self.scratch("merge-request", to),
            )?
        };
        if target.definition.kind != RepositoryKind::Db {
            // gix sizes its pack slots when it opens: the new pack is read by a fresh open
            self.refresh(to);
        }
        Ok(copied)
    }

    /// Point `refs/merge-requests/<num>/head` of a repository at `head`, whatever it pointed at: the ref is the
    /// merge request's alone, moved by its services and by no push, so it makes no `GitUpdate` and runs no rule.
    pub(crate) fn set_merge_request_head(&self, repository_id: &str, num: i64, head: ObjectId) -> Result<(), Error> {
        let repo = self.repo(repository_id)?;
        let name = super::reach::merge_request_ref(num);
        // the lease before this process's lock, so no writer holds the lock while it waits on another member
        let shared = self.shared_turn(repository_id, repo.definition.kind)?;
        let lock = self.lock_of(repository_id);
        let _turn = moqui_lib::sync::lock(&lock);
        self.still_writable(repository_id)?;
        for _ in 0..4 {
            let current = repo.store.read_ref(&name)?;
            if current == Some(head) {
                return Ok(());
            }
            crate::lease::check(shared.as_ref())?;
            let outcomes = repo.store.update_refs(
                &[RefEdit {
                    name: name.clone(),
                    expected: current,
                    new: Some(head),
                }],
                true,
            )?;
            if outcomes.first() == Some(&RefOutcome::Updated) {
                return Ok(());
            }
        }
        Err(Error::new(format!(
            "{name} of {repository_id} kept moving; it was not set"
        )))
    }

    /// The object rows a deleted fork added are nobody's ([`DELETED_FORK`]) until a collection lets go of those no
    /// ref reaches: not the root's, whose owner did not store them, and not those of a repository made later with
    /// the fork's id.
    pub(crate) fn disown_objects(&self, network: &str, repository_id: &str) -> Result<(), Error> {
        let _rows = rows_guard();
        let entity = self.entity()?;
        if !entity.table_ready(super::db::GIT_OBJECT) {
            return Ok(());
        }
        entity
            .find(super::db::GIT_OBJECT)?
            .eq("repositoryId", Value::string(network))
            .eq("addedRepositoryId", Value::string(repository_id))
            .update_all([("addedRepositoryId".to_string(), Value::string(DELETED_FORK))])?;
        Ok(())
    }

    /// What a collection of repository `repository_id` must also keep: for each other repository of its fork
    /// network, that repository and the ids its refs point to, with those of its changes in progress and of the
    /// reflog window, as [`GitProvider::gc_roots`] reads them. They share its objects (a `db` network's rows, a
    /// `local` parent's directory through alternates), and what a member reaches is walked through that member's
    /// own store: a fork's commits are in its own directory, and reach into its parent's. Empty for a repository in
    /// no network.
    pub(crate) fn network_roots(
        &self,
        repository_id: &str,
        network: Option<&str>,
        options: &super::gc::GcOptions,
    ) -> Result<Vec<(std::sync::Arc<super::Repo>, super::gc::Roots)>, Error> {
        let mut roots = Vec::new();
        let Some(network) = network else {
            return Ok(roots);
        };
        let entity = self.entity()?;
        for member in self.network_members(network)? {
            if member == repository_id {
                continue;
            }
            // a member that does not open, or is not whole, stops the run: its refs are not known, and what they reach
            // must stay
            let opened = self.definition(&member).and_then(|definition| {
                if self.whole(&definition)? {
                    self.repo(&member).map(Some)
                } else {
                    Ok(None)
                }
            });
            let repo = opened.map_err(|err| {
                Error::new(format!(
                    "git repository {member} of the fork network {network} cannot be opened, so the network is not \
                     collected: {}",
                    err.message()
                ))
            })?;
            let Some(repo) = repo else { continue };
            let found = self.gc_roots(&entity, &member, repo.store.as_ref(), options)?;
            roots.push((repo, found));
        }
        Ok(roots)
    }
}

#[cfg(test)]
#[path = "fork_tests.rs"]
mod tests;
