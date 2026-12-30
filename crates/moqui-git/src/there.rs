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

//! Whether the directory of a repository on disk is there. A server can start without a disk (not mounted, a mount that
//! failed, a restore that is not through), and then sees an empty folder, or none, in the place of the repositories. An
//! empty repository made there would hide that, its refs would say that nothing is needed, and a collection would take
//! the rows, and later the blobs, of files that are safe on the disk that is not there. So:
//!
//! - **None is made anew that had something** ([`GitProvider::directory_is_there`]): what is recorded of a repository in
//!   the database says so, a head, stored bytes, a change of its refs, a large file, or that it is a fork. One with none of
//!   these is empty, and its directory is made when it is first opened.
//! - **None is collected that does not hold what is recorded** ([`GitProvider::whole`]): its head's commit is there, each
//!   ref can be read, and one with no ref and no object never had any.
//! - **Two that are not there are their folder** ([`GitProvider::roots_gone`]): when that many of the repositories under
//!   one root (`runtime/git`, or one of `git-server` `repository-roots`) are missing at once, the root is not there. None
//!   of it is collected, and none is made in it.
//!
//! - **A disk may go away while the server runs**, so an open repository is looked at each time it is asked for
//!   ([`GitProvider::repo`]), and what it says is not there is believed only while its directory is the one that was
//!   opened ([`GitStore::still_there`]).
//!
//! The operator is told with an alert in the log, and the nightly collection fails, which `ServiceJobError` tells.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gix::ObjectId;
use moqui_core::context::{Error, ErrorKind};
use moqui_core::entity::{Condition, EntityValue};
use moqui_lib::object::Value;

use super::fs::FsStore;
use super::server::lfs::GIT_LFS_OBJECT;
use super::store::GitStore;
use super::{
    events, log_once, long, repository_roots, rows_guard, text, Definition, GitProvider, Repo, RepositoryKind,
    GIT_REPOSITORY, GIT_REPOSITORY_STATE,
};

/// How many repositories of one root are missing when the root itself is taken to be.
const ROOT_IS_GONE: usize = 2;

/// Tell the operator, as the log's other alerts do.
pub(crate) fn alert(text: &str) {
    tracing::error!("Alert: {text}");
}

/// The key of [`log_once`] for a repository whose directory is not there.
fn told(repository_id: &str) -> String {
    format!("not there: {repository_id}")
}

/// Tell the operator anew of a repository that is not there: it was, since they were told last.
pub(crate) fn tell_again(repository_id: &str) {
    moqui_lib::sync::lock(&super::LOGGED).remove(&told(repository_id));
}

/// The error of a fork whose parent's objects are not there.
pub(crate) fn parent_not_there(id: &str) -> Error {
    not_there(id, "the objects of the repository it was forked from are missing")
}

fn is_made(path: &Path) -> bool {
    path.join("HEAD").is_file()
}

fn not_there(id: &str, what: &str) -> Error {
    Error::of_kind(
        ErrorKind::Unavailable,
        format!(
            "git repository {id} is not whole on the server's disk: {what}. The disk may not be mounted, or a restore not \
             be through: nothing of the repository is made anew or collected until it is there (see Git-Hosting, When a \
             disk is not there)"
        ),
    )
}

/// The recorded head of a repository, by its state.
fn known_head(state: Option<&EntityValue>) -> Option<ObjectId> {
    state
        .and_then(|state| text(state.get("headCommitId")))
        .and_then(|head| ObjectId::from_hex(head.trim().as_bytes()).ok())
}

impl GitProvider {
    fn state_of(&self, repository_id: &str) -> Result<Option<EntityValue>, Error> {
        let _rows = rows_guard();
        Ok(self
            .entity()?
            .find(GIT_REPOSITORY_STATE)?
            .eq("repositoryId", Value::string(repository_id))
            .one()?)
    }

    /// The head that the repository's row has.
    pub(crate) fn recorded_head(&self, repository_id: &str) -> Result<Option<ObjectId>, Error> {
        Ok(known_head(self.state_of(repository_id)?.as_ref()))
    }

    /// Whether a ref of the repository was ever changed, by its update log.
    fn was_changed(&self, repository_id: &str) -> Result<bool, Error> {
        let _rows = rows_guard();
        Ok(!self
            .entity()?
            .find(events::GIT_UPDATE)?
            .eq("repositoryId", Value::string(repository_id))
            // `none` is one that changed nothing, such as a push that was refused
            .condition(Condition::not_equals("ecaStatus", Value::string("none")))
            .select_field("updateId")
            .limit(1)
            .list()?
            .is_empty())
    }

    /// Whether anything of the repository's content is recorded: it is not one that nothing was ever put in.
    fn had_something(&self, repository_id: &str, is_fork: bool) -> Result<bool, Error> {
        let state = self.state_of(repository_id)?;
        if is_fork
            || known_head(state.as_ref()).is_some()
            || state
                .and_then(|state| long(state.get("storedBytes")))
                .is_some_and(|bytes| bytes > 0)
            || self.was_changed(repository_id)?
        {
            return Ok(true);
        }
        let _rows = rows_guard();
        let entity = self.entity()?;
        Ok(entity.table_ready(GIT_LFS_OBJECT)
            && !entity
                .find(GIT_LFS_OBJECT)?
                .eq("repositoryId", Value::string(repository_id))
                .select_field("oid")
                .limit(1)
                .list()?
                .is_empty())
    }

    /// Whether the directory of the `local` repository `definition` is a repository; false for one that nothing was
    /// put in yet, whose directory may be made.
    ///
    /// # Errors
    ///
    /// It is not there, and had content: said to the operator once, and each time it is asked for to who asks.
    pub(crate) fn directory_is_there(&self, definition: &Definition) -> Result<bool, Error> {
        if is_made(&definition.path) {
            return Ok(true);
        }
        let id = definition.id.as_str();
        // on a cluster member with a disk of its own it is another member's
        self.may_make_on_disk(id)?;
        if self.had_something(id, definition.is_fork())? {
            log_once(&told(id), || {
                alert(&format!(
                    "git repository {id} had content, and {} is no repository: is the disk mounted? It is refused, and \
                     none is made in its place",
                    definition.path.display()
                ));
            });
            return Err(not_there(id, "its directory is missing or empty"));
        }
        self.root_is_there(definition)?;
        Ok(false)
    }

    /// Refuse to make a directory under a root that is not there.
    pub(crate) fn root_is_there(&self, definition: &Definition) -> Result<(), Error> {
        let Some(root) = self.root_of(&definition.path) else {
            return Ok(());
        };
        if self.roots_gone(Some(&root))?.is_empty() {
            return Ok(());
        }
        Err(not_there(
            &definition.id,
            "the folder it is to be made in lacks the repositories that were there",
        ))
    }

    /// The root a repository's directory is under: the innermost.
    pub(crate) fn root_of(&self, path: &Path) -> Option<PathBuf> {
        repository_roots(&self.inner.runtime_dir.join("git"))
            .into_iter()
            .filter(|root| path.starts_with(root))
            .max_by_key(|root| root.components().count())
    }

    /// Whether the refs of `repo` may say what is to be deleted elsewhere (at a mirror): `refs` are its branches and tags.
    ///
    /// # Errors
    ///
    /// One of its refs cannot be read, or it has none and its row has a head: something is wrong with it here.
    pub(crate) fn may_delete_elsewhere(&self, repo: &Repo, refs: &[(String, ObjectId)]) -> Result<(), Error> {
        repo.store.refs_are_readable()?;
        let id = repo.definition.id.as_str();
        if refs.is_empty() && self.recorded_head(id)?.is_some() {
            return Err(Error::of_kind(
                ErrorKind::Unavailable,
                format!(
                    "git repository {id} has no branch or tag now, and its record has a head: no ref is deleted at the \
                     mirror (see Git-Hosting, When a disk is not there)"
                ),
            ));
        }
        Ok(())
    }

    /// The roots that lack several of their repositories at once, with the ids of those: of all of them, or `only` one.
    /// Mirrors do not count: one that is not there is fetched again.
    pub(crate) fn roots_gone(&self, only: Option<&Path>) -> Result<BTreeMap<PathBuf, Vec<String>>, Error> {
        let mut gone: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
        if !self.shared_storage() && self.clustered() {
            return Ok(gone);
        }
        let rows = {
            let _rows = rows_guard();
            self.entity()?
                .find(GIT_REPOSITORY)?
                .eq("repositoryKind", Value::string("local"))
                .order_by("repositoryId", false)
                .list()?
        };
        for row in rows.iter() {
            let id = text(row.get("repositoryId")).unwrap_or_default();
            // one whose place is refused is in no root
            let Ok(path) = self.path_of(&id, text(row.get("localPath"))) else {
                continue;
            };
            let Some(root) = self.root_of(&path) else { continue };
            if only.is_some_and(|only| only != root) || is_made(&path) {
                continue;
            }
            let is_fork = text(row.get("forkNetworkId")).is_some_and(|network| network != id);
            if self.had_something(&id, is_fork)? {
                let missing = gone.entry(root).or_default();
                missing.push(id);
                if only.is_some() && missing.len() >= ROOT_IS_GONE {
                    break;
                }
            }
        }
        gone.retain(|_, missing| missing.len() >= ROOT_IS_GONE);
        Ok(gone)
    }

    /// Whether the `local` repository `definition` holds what is recorded of it, so that its refs say what is needed;
    /// false for one that has no directory and never had content.
    ///
    /// # Errors
    ///
    /// It does not, or it cannot be read: nothing of it may be collected then.
    pub(crate) fn whole(&self, definition: &Definition) -> Result<bool, Error> {
        if definition.kind != RepositoryKind::Local {
            return Ok(true);
        }
        if !self.directory_is_there(definition)? {
            return Ok(false);
        }
        let id = definition.id.as_str();
        let store = FsStore::open(&definition.path)?;
        let refs = store.readable_refs()?;
        let head = self.recorded_head(id)?;
        if let Some(head) = &head {
            if store.object_size(head)?.is_none() {
                return Err(not_there(
                    id,
                    &format!(
                        "the commit {head} of its head is missing. Where git itself changed the history in the directory \
                         and pruned, nothing is lost: a push or a write through Moqui records the head it has now"
                    ),
                ));
            }
        }
        if refs > 0 {
            return Ok(true);
        }
        if head.is_some() {
            return Err(not_there(id, "it has no refs, and had a head"));
        }
        let objects = definition.path.join("objects");
        // a fork reads its parent's objects by this file: one without it is no fork that was made here
        if definition.is_fork() && !objects.join("info").join("alternates").is_file() {
            return Err(not_there(id, "it is a fork, and does not name its parent's objects"));
        }
        if !super::gc::has_objects(&objects)? {
            let stored = self.state_of(id)?.and_then(|state| long(state.get("storedBytes")));
            if stored.is_some_and(|bytes| bytes > 0) || self.was_changed(id)? {
                return Err(not_there(id, "it is empty, and had content"));
            }
        }
        Ok(true)
    }

    /// What a collection of all repositories, or of one, must pass over: the roots that are not there, each told to the
    /// operator.
    pub(crate) fn roots_not_collected(&self) -> Result<Vec<PathBuf>, Error> {
        let gone = self.roots_gone(None)?;
        for (root, missing) in &gone {
            let mut named = missing
                .iter()
                .take(5)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            if missing.len() > 5 {
                named.push_str(", ...");
            }
            alert(&format!(
                "{} git repositories that had content are missing under {} ({named}): is the disk mounted? Nothing under it \
                 is collected, no large file of it is moved, and no repository is made in it",
                missing.len(),
                root.display()
            ));
        }
        Ok(gone.into_keys().collect())
    }

    /// The error of a repository under a root that is not there.
    pub(crate) fn under_a_root_gone(&self, definition: &Definition, gone: &[PathBuf]) -> Result<(), Error> {
        if definition.kind == RepositoryKind::Db {
            return Ok(());
        }
        match self.root_of(&definition.path) {
            Some(root) if gone.contains(&root) => Err(not_there(
                &definition.id,
                "several repositories of the folder it is in are missing",
            )),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "there_tests.rs"]
mod tests;
