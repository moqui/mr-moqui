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

//! A walk of a `git://` tree in pages (`moqui_core::resource::walk`): the whole tree of a commit, or the files that
//! differ from an earlier commit's. The first page takes the branch's head and its cursors name it, `<commit>:<path>`, so
//! all the pages are of one commit however the branch moves meanwhile.

use gix::hash::ObjectId;
use gix::objs::tree::EntryMode;

use moqui_core::context::{Error, ErrorKind, ResourceChangeInfo};
use moqui_core::resource::walk::{
    below, walk_order, walk_tree, FolderRead, WalkPage, WalkProblem, WalkRequest, WalkSource, WalkedFile,
};

use super::diff::{tree_changes, WalkLimits};
use super::{change_info, ops, revwalk, GitProvider, Repo, INDEX_WAIT_CHANGE};

/// A file that is one: no link and no submodule.
fn is_blob(mode: EntryMode) -> bool {
    !mode.is_tree() && !mode.is_link() && !mode.is_commit()
}

/// The commit a cursor is of, and its place in the tree.
fn cursor(after: &str) -> Result<(ObjectId, &str), Error> {
    after
        .split_once(':')
        .and_then(|(commit, place)| Some((ObjectId::from_hex(commit.as_bytes()).ok()?, place)))
        .ok_or_else(|| Error::of_kind(ErrorKind::BadRequest, format!("no walk goes on after {after:?}")))
}

/// A directory of one commit to walk.
struct CommitTree<'a> {
    provider: &'a GitProvider,
    repo: &'a Repo,
    commit: ObjectId,
    /// The commit is the branch's head.
    at_head: bool,
    tree: ObjectId,
    /// The path of the directory in the repository.
    root: &'a [String],
}

impl CommitTree<'_> {
    fn entries(&self, folder: &str) -> Result<Option<Vec<gix::objs::tree::Entry>>, Error> {
        let parts: Vec<String> = folder
            .split('/')
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect();
        let store = self.repo.store.as_ref();
        match ops::resolve(store, &self.tree, &parts)? {
            Some((mode, id)) if mode.is_tree() => Ok(Some(ops::read_tree(store, &id)?.entries)),
            _ => Ok(None),
        }
    }

    /// The files at `paths`, each with its object, as a page gives them.
    fn files(&self, found: Vec<(String, ObjectId)>, problems: &mut Vec<WalkProblem>) -> Result<Vec<WalkedFile>, Error> {
        let root = self.root.join("/");
        let paths: Vec<String> = found.iter().map(|(path, _)| below(&root, path)).collect();
        let branch = self.at_head.then_some(self.repo.definition.branch.as_str());
        let changes = self
            .provider
            .last_changes(self.repo, branch, &self.commit, &paths, INDEX_WAIT_CHANGE)?;
        let mut files = Vec::with_capacity(found.len());
        for ((path, blob), change) in found.into_iter().zip(changes) {
            match self.provider.blob_address(self.repo, &blob) {
                Ok(address) => {
                    let change = change.map(|commit| commit.version(None));
                    let ResourceChangeInfo { date, version_name, .. } = change_info(true, None, change);
                    files.push(WalkedFile {
                        path,
                        size: Some(address.size),
                        date,
                        version_name,
                        tag: Some(address.tag),
                        is_deleted: false,
                    });
                }
                Err(err) => problems.push(WalkProblem {
                    path,
                    is_folder: false,
                    reason: err.message().to_string(),
                }),
            }
        }
        Ok(files)
    }

    /// The files that differ from those of the tree `old` (`None`: the directory was not there), in the order of a walk.
    fn changes(
        &self,
        old: Option<&ObjectId>,
        new: Option<&ObjectId>,
        request: &WalkRequest,
        place: &str,
    ) -> Result<Option<WalkPage>, Error> {
        let changes = tree_changes(self.repo.store.as_ref(), old, new, &WalkLimits::WHOLE)?;
        if changes.cut {
            return Ok(None);
        }
        let mut changed = changes.files;
        changed.retain(|file| {
            let hidden = file.path.split('/').any(|name| name.starts_with('.'));
            !hidden && (place.is_empty() || walk_order(&file.path, place).is_gt())
        });
        // of two that have the same path in words, the one that is a file's comes first, as a cursor goes on after both
        changed.sort_by(|left, right| walk_order(&left.path, &right.path).then(right.is_exact.cmp(&left.is_exact)));
        let limit = request.page_size();
        let mut page = WalkPage::default();
        if changed.len() > limit {
            changed.truncate(limit);
            page.after = changed.last().map(|file| file.path.clone());
        }
        let mut found = Vec::new();
        for file in changed {
            let blob = |side: Option<(EntryMode, ObjectId)>| side.filter(|(mode, _)| is_blob(*mode));
            let after = blob(file.new);
            if after.is_none() && blob(file.old).is_none() {
                continue;
            }
            if !file.is_exact || file.path.contains('#') {
                // one that is gone was never given
                if after.is_none() {
                    continue;
                }
                page.problems.push(WalkProblem {
                    path: file.path,
                    is_folder: false,
                    reason: "a name with # in it, or that is not UTF-8, is not read, as no location can say it"
                        .to_string(),
                });
            } else if let Some((_, id)) = after {
                found.push((file.path, id));
            } else {
                page.files.push(WalkedFile {
                    path: file.path,
                    is_deleted: true,
                    ..WalkedFile::default()
                });
            }
        }
        let files = self.files(found, &mut page.problems)?;
        page.files.extend(files);
        page.files.sort_by(|left, right| walk_order(&left.path, &right.path));
        Ok(Some(page))
    }
}

impl WalkSource for CommitTree<'_> {
    fn read_folder(&mut self, read: &mut FolderRead<'_>) -> Result<bool, Error> {
        let Some(entries) = self.entries(read.path())? else {
            return Ok(false);
        };
        for entry in entries
            .iter()
            .filter(|entry| entry.mode.is_tree() || is_blob(entry.mode))
        {
            let is_file = !entry.mode.is_tree();
            match std::str::from_utf8(&entry.filename) {
                Ok(name) => read.name(name, is_file),
                Err(_) => read.unsayable(
                    &String::from_utf8_lossy(&entry.filename),
                    is_file,
                    "a name that is not UTF-8 is not read",
                ),
            }
        }
        Ok(true)
    }

    fn describe(
        &mut self,
        folder: &str,
        names: &[String],
        problems: &mut Vec<WalkProblem>,
    ) -> Result<Vec<WalkedFile>, Error> {
        let entries = self.entries(folder)?.unwrap_or_default();
        let blobs: std::collections::HashMap<&[u8], ObjectId> = entries
            .iter()
            .filter(|entry| is_blob(entry.mode))
            .map(|entry| (entry.filename.as_ref(), entry.oid))
            .collect();
        let found = names
            .iter()
            .filter_map(|name| Some((below(folder, name), *blobs.get(name.as_bytes())?)))
            .collect();
        self.files(found, problems)
    }
}

impl GitProvider {
    /// A page of the files under a location (`ResourceFacade::walk_changes`).
    pub(super) fn walk_page(&self, location: &str, request: &WalkRequest) -> Result<WalkPage, Error> {
        let (repo, root) = self.located(location)?;
        let store = repo.store.as_ref();
        let Some(head) = Self::head(&repo)? else {
            // an empty branch still has its root directory
            return if root.is_empty() && request.after.is_none() {
                Ok(WalkPage {
                    is_whole_tree: request.since_version.is_none(),
                    whole_tree_needed: request.since_version.is_some(),
                    ..WalkPage::default()
                })
            } else {
                Err(not_there(location))
            };
        };
        let (commit, place) = match &request.after {
            None => (head.clone(), ""),
            Some(after) => {
                let (id, place) = cursor(after)?;
                // by its id only when a ref of this repository reaches it: the store may be a fork network's
                if id == head.id {
                    (head.clone(), place)
                } else if self.reachable(&repo, &id)? {
                    (ops::read_commit(store, &id)?, place)
                } else {
                    return Ok(WalkPage::whole_tree_needed(Some(head.id.to_string())));
                }
            }
        };
        let version_name = Some(commit.id.to_string());
        let folder = |commit: &ops::CommitInfo| -> Result<Option<ObjectId>, Error> {
            let found = ops::resolve(store, &commit.tree, &root)?;
            Ok(found.filter(|(mode, _)| mode.is_tree()).map(|(_, id)| id))
        };
        let new = folder(&commit)?;
        let mut tree = CommitTree {
            provider: self,
            repo: &repo,
            at_head: commit.id == head.id,
            commit: commit.id,
            tree: new.unwrap_or(commit.tree),
            root: &root,
        };
        let mut page = match request.since_version.as_deref().map(str::trim) {
            None => {
                if new.is_none() {
                    return Err(not_there(location));
                }
                let whole = WalkRequest {
                    after: (!place.is_empty()).then(|| place.to_string()),
                    ..request.clone()
                };
                walk_tree(&mut tree, &whole)?
            }
            Some(since) => {
                let since = ObjectId::from_hex(since.as_bytes()).ok();
                let since = match since {
                    Some(id) if self.reachable(&repo, &id)? && revwalk::is_ancestor(store, &id, &commit.id)? => id,
                    _ => return Ok(WalkPage::whole_tree_needed(version_name)),
                };
                let old = folder(&ops::read_commit(store, &since)?)?;
                match tree.changes(old.as_ref(), new.as_ref(), request, place)? {
                    Some(page) => page,
                    None => return Ok(WalkPage::whole_tree_needed(version_name)),
                }
            }
        };
        page.after = page.after.map(|place| format!("{}:{place}", commit.id));
        page.version_name = version_name;
        Ok(page)
    }
}

fn not_there(location: &str) -> Error {
    Error::of_kind(ErrorKind::NotFound, format!("not a directory: {location}"))
}
