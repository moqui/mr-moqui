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

//! Hosting a repository through Moqui, for the services of `org.moqui.git.GitServices` the code screens use: a
//! directory with each entry's last commit, comparing two revisions, writing refs (a branch, a tag, a delete) and
//! merging, each ref write under the repository's lock with the branch rules ([`super::rules`]) and the gitECA
//! events of source `write` (pre events in the write, post events from its `GitUpdate`, as for a push). Callers check
//! `AT_GIT_REPOSITORY` authorization; nothing here does.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gix::objs::{Kind, WriteTo};
use gix::ObjectId;

use super::browse::short_name;
use super::diff::{self, FileChange, FileDiff, WalkLimits};
use super::events::{self, RefUpdate, UpdateOrigin};
use super::merge::{self, Mergeability, Merged, Method, Overlay};
use super::ops::{self, Author, CommitDetails};
use super::revwalk;
use super::rules::{self, RefChangeKind};
use super::store::{GitStore, RefEdit, RefOutcome};
use super::{GitProvider, Repo, RepositoryKind};
use moqui_core::context::{Error, ErrorKind};

/// The most commits a comparison lists, the most files it diffs, and the most it counts the changed lines of.
pub(crate) const MAX_COMPARE_COMMITS: usize = 250;
pub(crate) const MAX_COMPARE_FILES: usize = 300;
pub(crate) const MAX_COMPARE_COUNTED_FILES: usize = 3000;
/// How long a comparison looks for the commits and files that differ: two histories longer than can be walked in it (a
/// million commits apart) are not compared, and past it the list of files is cut short.
pub(crate) const MAX_COMPARE_TIME: Duration = Duration::from_secs(30);
/// How long it then diffs the files' lines; the files left are listed without them.
pub(crate) const MAX_DIFF_TIME: Duration = Duration::from_secs(10);

/// One entry of a directory at a revision.
#[derive(Clone, Debug)]
pub(crate) struct TreeEntry {
    pub name: String,
    pub path: String,
    /// file, executable, link, dir or submodule.
    pub kind: &'static str,
    pub id: ObjectId,
    /// The file's size (its content's, for one kept in LFS); none for a directory.
    pub size: Option<u64>,
    /// The LFS object a pointer file names.
    pub lfs_oid: Option<String>,
    /// The last commit that changed it, on the first-parent line of the revision.
    pub last: Option<CommitDetails>,
}

/// A directory at a revision.
#[derive(Clone, Debug)]
pub(crate) struct TreeListing {
    pub commit: ObjectId,
    /// The branch the revision names, when it names one.
    pub branch: Option<String>,
    pub entries: Vec<TreeEntry>,
    /// The path names a file, not a directory: no entries.
    pub is_file: bool,
}

/// Two revisions compared, as GitHub's compare: the commits in head and not in base, and the changes from their merge
/// base to head.
#[derive(Clone, Debug)]
pub(crate) struct Comparison {
    pub base: ObjectId,
    pub head: ObjectId,
    pub merge_base: Option<ObjectId>,
    pub ahead: usize,
    pub behind: usize,
    /// Oldest first, at most [`MAX_COMPARE_COMMITS`].
    pub commits: Vec<CommitDetails>,
    /// Each changed file, with its diff for the first [`MAX_COMPARE_FILES`] and for the one asked for, and its line
    /// counts alone (each hunk's lines dropped) for the others up to [`MAX_COMPARE_COUNTED_FILES`].
    pub files: Vec<(FileChange, Option<FileDiff>)>,
    /// More files changed than are listed: past [`WalkLimits::COMPARE`] or [`MAX_COMPARE_TIME`].
    pub files_cut: bool,
    pub mergeability: Option<Mergeability>,
}

/// What of a comparison is asked for beside the commits: the changed files with their line counts (`files`), each one's
/// line diff too (`diffs`), the one file (`only`) diffed wherever it is in the list, and a trial merge of head into base
/// (`mergeable`).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Compare<'a> {
    pub files: bool,
    pub diffs: bool,
    pub only: Option<&'a str>,
    pub mergeable: bool,
}

/// What a head changes since its merge base with another revision ([`GitProvider::changed_since`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Changed {
    /// None when the two share no history: every file of the head is then changed.
    pub merge_base: Option<ObjectId>,
    pub paths: Vec<String>,
    /// More files differ than `paths` lists: the comparison stopped at one of its limits ([`WalkLimits::WHOLE`]).
    pub cut: bool,
}

/// What [`GitProvider::merge_refs`] asks of the paths a merge changes, and whether they are not all listed; why it is refused.
pub(crate) type CheckResult<'a> = dyn Fn(Vec<String>, bool) -> Result<(), String> + 'a;

/// A ref to write: point `name` at `new` (`None` deletes it) when it points at `expected` now.
#[derive(Clone, Debug)]
pub(crate) struct RefWrite {
    pub name: String,
    pub expected: Option<ObjectId>,
    pub new: Option<ObjectId>,
}

/// What a merge did.
#[derive(Clone, Debug)]
pub(crate) enum MergeOutcome {
    /// A trial merge: whether it would merge.
    Checked(Mergeability),
    Merged(Merged),
    /// Refused, and why (a conflict lists its paths).
    Refused {
        reason: String,
        conflicts: Vec<String>,
    },
}

/// What a merge merges.
#[derive(Clone, Copy, Debug)]
pub(crate) enum MergeSource<'a> {
    /// A revision as a caller names it: a branch, a tag, a full ref name or a commit id.
    Revision(&'a str),
    /// This commit, never a branch or tag whose name is its id: the head a merge request's approvals and checks
    /// were counted for.
    Commit(ObjectId),
}

/// How the branch rules apply to a ref write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefRules {
    /// As to a push: a protected ref refuses what its rules do not allow.
    Direct,
    /// A merge through a merge request: a fast-forward of the target passes.
    MergeRequest,
    /// The deletion of a source branch that its merge request just merged, at the head that merged: where the rules allow
    /// deletes, by whoever merges it, in its push group or not.
    MergedSource,
    /// Not checked: an application's own write, asked for with authorization disabled.
    Bypass,
}

/// Whether `name` is a branch's or a tag's full ref name that git takes (no `..`, no control characters, no
/// trailing `.lock`, and the rest of `git check-ref-format`).
pub(crate) fn valid_ref_name(name: &str) -> bool {
    use gix::bstr::ByteSlice;
    (name.starts_with("refs/heads/") || name.starts_with("refs/tags/"))
        && gix::validate::reference::name(name.as_bytes().as_bstr()).is_ok()
}

fn kind_of(mode: gix::objs::tree::EntryMode) -> &'static str {
    use gix::objs::tree::EntryKind;
    match mode.kind() {
        EntryKind::Tree => "dir",
        EntryKind::Blob => "file",
        EntryKind::BlobExecutable => "executable",
        EntryKind::Link => "link",
        EntryKind::Commit => "submodule",
    }
}

impl GitProvider {
    /// The branch a revision names, when it names one: empty or `HEAD` for the default branch, `refs/heads/<name>`, or
    /// a short name that is a branch. A revision expression (`main~1`, `refs/heads/main^2`) names a commit, not a branch.
    fn branch_of(repo: &Repo, revision: &str) -> Result<Option<String>, Error> {
        let revision = revision.trim();
        if revision.is_empty() || revision == "HEAD" {
            return Ok(Some(repo.definition.branch.clone()));
        }
        let full = if revision.starts_with("refs/") {
            revision.to_string()
        } else {
            ops::branch_ref(revision)
        };
        if !full.starts_with("refs/heads/") || !valid_ref_name(&full) {
            return Ok(None);
        }
        if let Some(branch) = revision.strip_prefix("refs/heads/") {
            return Ok(Some(branch.to_string()));
        }
        Ok(repo
            .store
            .read_ref(&ops::branch_ref(revision))?
            .map(|_| revision.to_string()))
    }

    /// The entries of the directory at `path` in `revision`, each with its last commit when `with_last`: from the path
    /// index of the branch the revision names, or of the commit itself (without them while that index is still being
    /// built, for a history too long to read in the moment a page waits). `None` when the revision or the path names
    /// nothing.
    pub(crate) fn tree(
        &self,
        repository_id: &str,
        revision: &str,
        path: &[String],
        with_last: bool,
    ) -> Result<Option<TreeListing>, Error> {
        let repo = self.repo(repository_id)?;
        let store = repo.store.as_ref();
        let Some(commit_id) = self.resolve_commit(repository_id, revision)? else {
            return Ok(None);
        };
        let commit = ops::read_commit(store, &commit_id)?;
        let Some((mode, tree_id)) = ops::resolve(store, &commit.tree, path)? else {
            return Ok(None);
        };
        let branch = Self::branch_of(&repo, revision)?;
        if !mode.is_tree() {
            return Ok(Some(TreeListing {
                commit: commit_id,
                branch,
                entries: Vec::new(),
                is_file: true,
            }));
        }
        let tree = ops::read_tree(store, &tree_id)?;
        let prefix = path.join("/");
        let joined = |name: &str| {
            if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix}/{name}")
            }
        };
        let names: Vec<String> = tree
            .entries
            .iter()
            .map(|entry| joined(&String::from_utf8_lossy(&entry.filename)))
            .collect();
        // the last commit of each entry, from a path index of the branch, or of this commit; none when it is not ready
        let lasts = if with_last {
            self.last_changes(&repo, branch.as_deref(), &commit_id, &names, super::INDEX_WAIT_LIST)?
        } else {
            vec![None; names.len()]
        };
        let mut details: HashMap<ObjectId, CommitDetails> = HashMap::new();
        let mut entries = Vec::with_capacity(tree.entries.len());
        for ((entry, path), last) in tree.entries.iter().zip(names).zip(lasts) {
            let kind = kind_of(entry.mode);
            let mut size = None;
            let mut lfs_oid = None;
            if matches!(kind, "file" | "executable" | "link") {
                size = store.object_size(&entry.oid)?;
                if let Some(content) = self.lfs_content(&repo, &entry.oid)? {
                    lfs_oid = Some(content.id);
                    size = Some(content.size);
                }
            }
            let last = match last {
                Some(last) => {
                    let id = last.info.id;
                    if let std::collections::hash_map::Entry::Vacant(slot) = details.entry(id) {
                        slot.insert(ops::commit_details(store, &id)?);
                    }
                    details.get(&id).cloned()
                }
                None => None,
            };
            entries.push(TreeEntry {
                name: String::from_utf8_lossy(&entry.filename).into_owned(),
                path,
                kind,
                id: entry.oid,
                size,
                lfs_oid,
                last,
            });
        }
        // directories first, then by name, as repository browsers list them
        entries.sort_by(|a, b| (a.kind != "dir", &a.name).cmp(&(b.kind != "dir", &b.name)));
        Ok(Some(TreeListing {
            commit: commit_id,
            branch,
            entries,
            is_file: false,
        }))
    }

    /// The name of the repository's default branch.
    pub(crate) fn default_branch(&self, repository_id: &str) -> Result<String, Error> {
        Ok(self.repo(repository_id)?.definition.branch.clone())
    }

    /// The merge base of `head` (a revision of `head_repository` when given, as in [`Self::compare`]) with `base`, and
    /// the paths of the files that differ from it to `head`, without their diffs: what a merge would bring. `None`
    /// when either names no commit; no merge base when they share no history (every file of `head` then). A caller that acts
    /// on every path looks at [`Changed::cut`] first.
    pub(crate) fn changed_since(
        &self,
        repository_id: &str,
        base: &str,
        head: &str,
        head_repository: Option<&str>,
    ) -> Result<Option<Changed>, Error> {
        let repo = self.repo(repository_id)?;
        let other = match head_repository.filter(|other| *other != repository_id) {
            Some(other) => Some(self.repo(other)?),
            None => None,
        };
        let union;
        let store: &dyn GitStore = match &other {
            Some(other) => {
                union = super::store::Union {
                    first: repo.store.as_ref(),
                    second: other.store.as_ref(),
                };
                &union
            }
            None => repo.store.as_ref(),
        };
        let (Some(base_id), Some(head_id)) = (
            self.resolve_commit(repository_id, base)?,
            self.resolve_commit(head_repository.unwrap_or(repository_id), head)?,
        ) else {
            return Ok(None);
        };
        let merge_base = merge::merge_base(store, &base_id, &head_id)?;
        let from_tree = match &merge_base {
            Some(id) => Some(ops::read_commit(store, id)?.tree),
            None => None,
        };
        let to_tree = ops::read_commit(store, &head_id)?.tree;
        let changes = diff::tree_changes(store, from_tree.as_ref(), Some(&to_tree), &WalkLimits::WHOLE)?;
        Ok(Some(Changed {
            merge_base,
            cut: changes.cut,
            paths: changes.files.into_iter().map(|change| change.path).collect(),
        }))
    }

    /// Compare `head` against `base` (both revisions), as much as `what` asks for. `None` when either names no commit.
    /// `head` is a revision of `head_repository` when one is given (another repository of the fork network, which the
    /// caller may view): the two are then read as one store.
    pub(crate) fn compare(
        &self,
        repository_id: &str,
        base: &str,
        head: &str,
        head_repository: Option<&str>,
        what: Compare<'_>,
    ) -> Result<Option<Comparison>, Error> {
        let only = what.only;
        let repo = self.repo(repository_id)?;
        let other = match head_repository.filter(|other| *other != repository_id) {
            Some(other) => Some(self.repo(other)?),
            None => None,
        };
        let union;
        let store: &dyn GitStore = match &other {
            Some(other) => {
                union = super::store::Union {
                    first: repo.store.as_ref(),
                    second: other.store.as_ref(),
                };
                &union
            }
            None => repo.store.as_ref(),
        };
        let (Some(base_id), Some(head_id)) = (
            self.resolve_commit(repository_id, base)?,
            self.resolve_commit(head_repository.unwrap_or(repository_id), head)?,
        ) else {
            return Ok(None);
        };
        // one walk each way, which the merge base is found from too
        let until = Instant::now() + MAX_COMPARE_TIME;
        let ahead_commits = revwalk::new_commits_until(store, &[head_id], &[base_id], until)?;
        let behind = revwalk::new_commits_until(store, &[base_id], &[head_id], until)?.len();
        let ahead = ahead_commits.len();
        let merge_base = if ahead == 0 {
            Some(head_id)
        } else if behind == 0 {
            Some(base_id)
        } else {
            merge::merge_base_below(store, &ahead_commits)?
        };
        let mut commits = Vec::new();
        for commit in ahead_commits.iter().rev().take(MAX_COMPARE_COMMITS) {
            commits.push(ops::commit_details(store, &commit.id)?);
        }
        let changes = if what.files {
            let from_tree = match &merge_base {
                Some(id) => Some(ops::read_commit(store, id)?.tree),
                None => None,
            };
            let to_tree = ops::read_commit(store, &head_id)?.tree;
            diff::tree_changes(
                store,
                from_tree.as_ref(),
                Some(&to_tree),
                &WalkLimits::COMPARE.until(until),
            )?
        } else {
            diff::Changes::default()
        };
        let files_cut = changes.cut;
        let mut files = Vec::with_capacity(changes.files.len());
        // the lines are diffed for a while; the files after that are listed without counts, but for the one asked for
        let until = Instant::now() + MAX_DIFF_TIME;
        for (position, change) in changes.files.into_iter().enumerate() {
            let asked = only.is_some_and(|path| path == change.path);
            let file = if !asked && Instant::now() >= until {
                None
            } else if position < MAX_COMPARE_FILES || asked {
                Some(diff::file_diff(store, &change)?)
            } else if position < MAX_COMPARE_COUNTED_FILES {
                // counted, not shown: the lines go once the stats are made
                let mut file = diff::file_diff(store, &change)?;
                if let Some(text) = &mut file.diff {
                    for hunk in &mut text.hunks {
                        hunk.lines.clear();
                    }
                }
                Some(file)
            } else {
                None
            };
            files.push((change, file));
        }
        if !what.diffs {
            // the stats stay; the diff text goes
            for (_, file) in &mut files {
                if let Some(file) = file {
                    if let Some(text) = &mut file.diff {
                        for hunk in &mut text.hunks {
                            hunk.lines.clear();
                        }
                    }
                }
            }
        }
        let mergeability = if what.mergeable {
            Some(merge::check(store, &head_id, &base_id)?)
        } else {
            None
        };
        Ok(Some(Comparison {
            base: base_id,
            head: head_id,
            merge_base,
            ahead,
            behind,
            commits,
            files,
            files_cut,
            mergeability,
        }))
    }

    /// Write refs as one change under the repository's lock: the branch rules as `rules` says, the pre events of
    /// source `write` (an error refuses the change; `merge` is what they say of a merge), the change recorded as a
    /// `GitUpdate` with its post events scheduled. The objects of `overlay` are written to the store once the change
    /// may be made; the rules read them over the store until then. Each ref's outcome, in order: refused with
    /// why. An archived or mirror repository refuses every ref, and a ref made or moved must be a branch or tag with
    /// a name git takes: every ref a service writes comes through here.
    pub(crate) fn write_refs(
        &self,
        repository_id: &str,
        writes: &[RefWrite],
        rules: RefRules,
        overlay: Option<&Overlay<'_>>,
        merge: Option<events::MergeOrigin>,
    ) -> Result<Vec<Result<(), String>>, Error> {
        let repo = self.repo(repository_id)?;
        if repo.definition.kind == RepositoryKind::Remote {
            return Ok(vec![
                Err(format!("repository {repository_id} is a read-only mirror"));
                writes.len()
            ]);
        }
        if repo.definition.archived {
            return Ok(vec![
                Err(format!("repository {repository_id} is archived"));
                writes.len()
            ]);
        }
        let store = repo.store.as_ref();
        let entity = self.entity()?;
        // the lease before this process's lock, so no writer holds the lock while it waits on another member
        let shared = self.shared_turn(repository_id, repo.definition.kind)?;
        let lock = self.lock_of(repository_id);
        let _turn = moqui_lib::sync::lock(&lock);
        // the row as it is now: archived or deleted since the repository was opened, no ref is written
        self.still_writable(repository_id)?;
        // the change's own objects are read over the store until the change may be made, as a push's wait in
        // quarantine: a refused merge or commit stores nothing
        let view: &dyn GitStore = match overlay {
            Some(overlay) => overlay,
            None => store,
        };
        let refs_before = store.list_refs("refs/")?;
        let mut results: Vec<Result<(), String>> = Vec::with_capacity(writes.len());
        let mut refs = Vec::with_capacity(writes.len());
        for write in writes {
            let current = refs_before
                .iter()
                .find(|(name, _)| *name == write.name)
                .map(|(_, id)| *id);
            let change_type = events::change_type(view, write.expected, write.new);
            refs.push(RefUpdate {
                name: write.name.clone(),
                old: write.expected,
                new: write.new,
                change_type: change_type.to_string(),
            });
            if current != write.expected {
                results.push(Err("stale info: the ref moved since it was read".to_string()));
                continue;
            }
            if write.new.is_none() && write.name == ops::branch_ref(&repo.definition.branch) {
                results.push(Err("the default branch cannot be deleted".to_string()));
                continue;
            }
            // a delete too: a merge request's head, or any other ref of the store, is not a write through Moqui
            if !valid_ref_name(&write.name) {
                results.push(Err(format!(
                    "GitBadRefName: {} is not a valid branch or tag name",
                    short_name(&write.name)
                )));
                continue;
            }
            let found = rules::rules_for(&entity, repository_id, &write.name)?;
            let change = RefChangeKind::parse(change_type);
            let checked = match rules {
                RefRules::Bypass => Ok(()),
                RefRules::MergeRequest if change == RefChangeKind::Update => Ok(()),
                RefRules::MergedSource if change == RefChangeKind::Delete => rules::check_delete(&found, &write.name),
                _ => rules::check_direct(&found, &write.name, change, &rules::current_user_in),
            };
            results.push(checked);
        }
        let origin = UpdateOrigin {
            source: "write",
            transport: "internal",
            user_id: moqui_core::user::current_user_id()
                .ok()
                .flatten()
                .filter(|id| !id.is_empty()),
            merge,
            ..Default::default()
        };
        let candidates: Vec<usize> = (0..results.len()).filter(|index| results[*index].is_ok()).collect();
        if !candidates.is_empty() {
            let decided = events::pre_receive(
                view,
                repository_id,
                &repo.definition.branch,
                &origin,
                &refs_before,
                &refs,
                &candidates,
            );
            for message in &decided.messages {
                moqui_core::context::ExecutionContext::with_current(|ec| ec.message().add_message(message.clone()));
            }
            if let Some(reason) = &decided.refused {
                for index in &candidates {
                    results[*index] = Err(format!("declined: {reason}"));
                }
            }
            for (index, reason) in &decided.refused_refs {
                results[*index] = Err(format!("declined: {reason}"));
            }
        }
        // one change: every ref or none
        if results.iter().any(Result::is_err) {
            for result in &mut results {
                if result.is_ok() {
                    *result = Err("not made: another ref of the change was refused".to_string());
                }
            }
        }
        let recorded: Vec<(RefUpdate, String)> = refs
            .iter()
            .zip(&results)
            .map(|(reference, result)| {
                (
                    reference.clone(),
                    match result {
                        Ok(()) => "pending".to_string(),
                        Err(reason) => reason.clone(),
                    },
                )
            })
            .collect();
        if results.iter().all(Result::is_err) {
            // refused before anything moved: one row for the push log, nothing to run after it
            self.record_refused(repository_id, &origin, &refs_before, &recorded);
            return Ok(results);
        }
        // still this member's to write, now (fencing: lease.rs)
        crate::lease::check(shared.as_ref())?;
        if let Some(overlay) = overlay {
            overlay.flush()?;
        }
        let update_id = self.begin_update(repository_id, &origin, &refs_before, &recorded);
        if results.iter().all(Result::is_ok) {
            let edits: Vec<RefEdit> = writes
                .iter()
                .map(|write| RefEdit {
                    name: write.name.clone(),
                    expected: write.expected,
                    new: write.new,
                })
                .collect();
            match store.update_refs(&edits, true) {
                Ok(outcomes) => {
                    for (result, outcome) in results.iter_mut().zip(outcomes) {
                        match outcome {
                            RefOutcome::Updated => {}
                            RefOutcome::Stale => *result = Err("stale info: the ref moved; try again".into()),
                            RefOutcome::Aborted => *result = Err("not made: another ref moved".into()),
                        }
                    }
                }
                Err(err) => {
                    tracing::error!(repository = repository_id, "refs not updated: {err}");
                    for result in &mut results {
                        *result = Err(format!("failed to update ref: {}", err.message()));
                    }
                }
            }
        }
        if results.iter().any(Result::is_ok) {
            let branch_ref = ops::branch_ref(&repo.definition.branch);
            match writes.iter().find(|write| write.name == branch_ref) {
                Some(write) => self.remember_head(repository_id, write.new),
                None => self.remember_update(repository_id),
            }
            if repo.definition.kind != RepositoryKind::Db {
                self.refresh(repository_id);
            }
        }
        if let Some(update_id) = update_id {
            let outcomes: Vec<(String, String)> = writes
                .iter()
                .zip(&results)
                .map(|(write, result)| {
                    (
                        write.name.clone(),
                        match result {
                            Ok(()) => "ok".to_string(),
                            Err(reason) => reason.clone(),
                        },
                    )
                })
                .collect();
            self.finish_update(repository_id, &update_id, &outcomes);
        }
        Ok(results)
    }

    /// An annotated tag object for `target`, by the current user: its id.
    pub(crate) fn write_tag(
        &self,
        repository_id: &str,
        name: &str,
        target: ObjectId,
        message: &str,
    ) -> Result<ObjectId, Error> {
        let repo = self.repo(repository_id)?;
        let store = repo.store.as_ref();
        let target_kind = store
            .find(&target)?
            .map(|(kind, _)| kind)
            .ok_or_else(|| Error::new(format!("git object {target} is missing")))?;
        let tagger = self.author();
        let mut message = message.trim_end().to_string();
        message.push('\n');
        let tag = gix::objs::Tag {
            target,
            target_kind,
            name: name.into(),
            tagger: Some(gix::actor::Signature {
                name: tagger.name.as_str().into(),
                email: tagger.email.as_str().into(),
                time: gix::date::Time::now_local_or_utc(),
            }),
            message: message.into(),
            signature: None,
        };
        let mut buf = Vec::with_capacity(256);
        tag.write_to(&mut buf)
            .map_err(|err| Error::new(format!("encoding a git tag: {err}")))?;
        store.write(Kind::Tag, &buf)
    }

    /// The commit a revision names in a repository, with the full ref name of the branch or tag it names.
    pub(crate) fn ref_of(&self, repository_id: &str, name: &str) -> Result<Option<(String, ObjectId)>, Error> {
        let repo = self.repo(repository_id)?;
        let store = repo.store.as_ref();
        let names = if name.starts_with("refs/") {
            vec![name.to_string()]
        } else {
            vec![ops::branch_ref(name), format!("refs/tags/{name}")]
        };
        for candidate in names {
            if let Some(id) = store.read_ref(&candidate)? {
                return Ok(Some((candidate, id)));
            }
        }
        Ok(None)
    }

    /// Merge `source` into the branch `target`, by `method`. With `check_only` a trial merge that changes nothing.
    /// `source_label` is what the source is called in a merge commit's message when it is not a branch's name (a
    /// commit by its id, the head ref of a merge request from a fork). The merge's commits are by the current user (a
    /// squash's author `squash_author` when given); the target moves through [`Self::write_refs`], so the branch
    /// rules run and the gitECA pre events see the commits the merge brings (a squash's or a rebase's as it made
    /// them), with the merge request `merge_request_id` when it is one's merge, which is checked as one by the
    /// branch rules. `check_result` is asked before anything is written, with the paths the merge changes on the target and
    /// whether the comparison was cut ([`Changed::cut`]): its refusal is the merge's.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn merge_refs(
        &self,
        repository_id: &str,
        source: MergeSource<'_>,
        target: &str,
        method: Method,
        message: Option<&str>,
        squash_author: Option<Author>,
        check_only: bool,
        merge_request_id: Option<&str>,
        source_label: Option<&str>,
        check_result: Option<&CheckResult<'_>>,
    ) -> Result<MergeOutcome, Error> {
        let repo = self.repo(repository_id)?;
        let store = repo.store.as_ref();
        let target_ref = if target.starts_with("refs/") {
            target.to_string()
        } else {
            ops::branch_ref(target)
        };
        if !target_ref.starts_with("refs/heads/") {
            return Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("{target} is not a branch"),
            ));
        }
        let Some(target_id) = store.read_ref(&target_ref)? else {
            return Err(Error::of_kind(
                ErrorKind::NotFound,
                format!("no branch {} in repository {repository_id}", short_name(&target_ref)),
            ));
        };
        let (source_id, source_text) = match source {
            MergeSource::Revision(revision) => (self.resolve_commit(repository_id, revision)?, revision.to_string()),
            // the commit itself, whatever a branch or tag of that name points at
            MergeSource::Commit(id) => (revwalk::peel_to_commit(store, &id)?, id.to_string()),
        };
        let Some(source_id) = source_id else {
            return Err(Error::of_kind(
                ErrorKind::NotFound,
                format!("{source_text} names no commit in repository {repository_id}"),
            ));
        };
        if check_only {
            return Ok(MergeOutcome::Checked(merge::check(store, &source_id, &target_id)?));
        }
        let committer = self.author();
        let overlay = Overlay::new(store);
        let source_name = source_label.unwrap_or_else(|| short_name(&source_text)).to_string();
        let target_name = short_name(&target_ref).to_string();
        let request = merge::MergeRequest {
            method,
            source: source_id,
            target: target_id,
            source_name: &source_name,
            target_name: &target_name,
            message,
            committer: &committer,
            squash_author: squash_author.as_ref(),
        };
        let merged = match merge::merge(&overlay, &request)? {
            Ok(merged) => merged,
            Err(refused) => {
                let conflicts = match &refused {
                    merge::Refused::Conflicts { paths, .. } => paths.clone(),
                    _ => Vec::new(),
                };
                return Ok(MergeOutcome::Refused {
                    reason: refused.message(&source_name, &target_name),
                    conflicts,
                });
            }
        };
        if let Some(check) = check_result {
            let before = ops::read_commit(&overlay, &target_id)?.tree;
            let after = ops::read_commit(&overlay, &merged.head)?.tree;
            let changes = diff::tree_changes(&overlay, Some(&before), Some(&after), &WalkLimits::WHOLE)?;
            let paths = changes.files.into_iter().map(|change| change.path).collect();
            if let Err(reason) = check(paths, changes.cut) {
                return Ok(MergeOutcome::Refused {
                    reason,
                    conflicts: Vec::new(),
                });
            }
        }
        let written = self.write_refs(
            repository_id,
            &[RefWrite {
                name: target_ref,
                expected: Some(target_id),
                new: Some(merged.head),
            }],
            if merge_request_id.is_some() {
                RefRules::MergeRequest
            } else {
                RefRules::Direct
            },
            Some(&overlay),
            Some(events::MergeOrigin {
                merge_request_id: merge_request_id.map(str::to_string),
                method: method.enum_id(),
                source: source_id,
            }),
        )?;
        match written.into_iter().next() {
            Some(Ok(())) => Ok(MergeOutcome::Merged(merged)),
            Some(Err(reason)) => Ok(MergeOutcome::Refused {
                reason,
                conflicts: Vec::new(),
            }),
            None => Err(Error::new("no ref written")),
        }
    }

    /// A write through `git://` moved a branch that has branch rules: it passes (the user had the update right where
    /// the write was reached) and is logged.
    pub(super) fn log_protected_write(&self, repo: &Repo, commit: ObjectId) {
        let Ok(entity) = self.entity() else { return };
        let name = ops::branch_ref(&repo.definition.branch);
        match rules::rules_for(&entity, &repo.definition.id, &name) {
            Ok(found) if !found.is_empty() => tracing::info!(
                repository = %repo.definition.id,
                branch = %repo.definition.branch,
                commit = %commit,
                user = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default(),
                "a write through Moqui moved a protected branch"
            ),
            Ok(_) => {}
            Err(err) => tracing::warn!(repository = %repo.definition.id, "branch rules not read: {err}"),
        }
    }

    /// Make `branch` the default branch: the row, and HEAD of a repository on disk.
    pub(crate) fn change_default_branch(&self, repository_id: &str, branch: &str) {
        self.set_default_branch(repository_id, branch);
    }

    /// Forget a repository's row and its open store, after its row changed (archived, a new default branch).
    pub(crate) fn row_changed(&self, repository_id: &str) {
        self.refresh(repository_id);
    }
}
