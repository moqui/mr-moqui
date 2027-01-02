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

//! Reading a repository as git sees it, for the `get#Git*` services of `org.moqui.git.GitServices` and the commit
//! view: its branches and tags, a log, a commit with the files it changed and their diffs, a file at any revision.
//! The `git://` scheme reads the files of one branch; this reads any branch, tag or commit. Callers check
//! `AT_GIT_REPOSITORY` authorization; nothing here does.

use std::time::{Duration, Instant};

use gix::objs::Kind;
use gix::ObjectId;

use super::diff::{self, Changes, FileChange, FileDiff, WalkLimits};
use super::hosting::{MAX_COMPARE_COUNTED_FILES, MAX_COMPARE_FILES, MAX_COMPARE_TIME, MAX_DIFF_TIME};
use super::ops::{self, CommitDetails, TagDetails};
use super::revwalk::{self, Walk};
use super::GitProvider;
use moqui_core::context::{Error, ErrorKind};

/// A commit and the line diffs of the files it changed.
#[derive(Clone, Debug)]
pub(crate) struct CommitDiffs {
    pub commit: CommitDetails,
    pub files: Vec<(FileChange, FileDiff)>,
    /// It changed more files than are listed.
    pub cut: bool,
}

/// How much of a commit's changes is read, from now.
fn commit_limits() -> WalkLimits {
    WalkLimits::COMPARE.until(Instant::now() + MAX_COMPARE_TIME)
}

fn too_large() -> FileDiff {
    FileDiff {
        binary: false,
        too_large: true,
        diff: None,
    }
}

/// The most commits one log call answers.
pub(crate) const MAX_LOG: usize = 500;
/// How long a log looks for the commit its page goes on after.
const MAX_LOG_SKIP_TIME: Duration = Duration::from_secs(30);

/// What kind of ref a name is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefKind {
    Branch,
    Tag,
    Other,
}

impl RefKind {
    pub(crate) fn of(name: &str) -> Self {
        if name.starts_with("refs/heads/") {
            Self::Branch
        } else if name.starts_with("refs/tags/") {
            Self::Tag
        } else {
            Self::Other
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Branch => "branch",
            Self::Tag => "tag",
            Self::Other => "other",
        }
    }
}

/// A ref's name without `refs/heads/` or `refs/tags/`.
pub(crate) fn short_name(name: &str) -> &str {
    name.strip_prefix("refs/heads/")
        .or_else(|| name.strip_prefix("refs/tags/"))
        .unwrap_or(name)
}

/// One branch or tag.
#[derive(Clone, Debug)]
pub(crate) struct RefInfo {
    pub name: String,
    pub kind: RefKind,
    /// The object the ref points to: a commit, or an annotated tag.
    pub target: ObjectId,
    /// The commit it names, when it names one.
    pub commit: Option<CommitDetails>,
    /// The annotated tag it points to.
    pub tag: Option<TagDetails>,
}

/// A repository's refs and its default branch.
#[derive(Clone, Debug)]
pub(crate) struct RepositoryRefs {
    pub branch: String,
    pub head: Option<ObjectId>,
    pub refs: Vec<RefInfo>,
}

/// A file read at a revision, or only its size when it is over the size asked for.
#[derive(Clone, Debug)]
pub(crate) enum FileAt {
    Content(Vec<u8>),
    TooLarge(u64),
}

/// A page of a log.
#[derive(Clone, Debug)]
pub(crate) struct LogPage {
    pub commits: Vec<CommitDetails>,
    /// More commits follow the last one.
    pub more: bool,
}

impl GitProvider {
    /// The refs under `prefix` (`refs/` for all), each with the commit (and tag) it names.
    pub(crate) fn refs(&self, repository_id: &str, prefix: &str) -> Result<RepositoryRefs, Error> {
        let repo = self.repo(repository_id)?;
        let store = repo.store.as_ref();
        let mut refs = Vec::new();
        for (name, target) in store.list_refs(prefix)? {
            // only branches and tags: the heads of merge requests are get#MergeRequest's, and the other refs of a store
            // are its own (a mirror's fetch staged under refs/moqui-incoming/ before its gate passes it: SEC-GIT-12)
            if !(name.starts_with("refs/heads/") || name.starts_with("refs/tags/")) {
                continue;
            }
            let tag = match store.find(&target)? {
                Some((Kind::Tag, _)) => Some(ops::tag_details(store, &target)?),
                _ => None,
            };
            let commit = match revwalk::peel_to_commit(store, &target)? {
                Some(id) => Some(ops::commit_details(store, &id)?),
                None => None,
            };
            refs.push(RefInfo {
                kind: RefKind::of(&name),
                name,
                target,
                commit,
                tag,
            });
        }
        Ok(RepositoryRefs {
            head: store.read_ref(&ops::branch_ref(&repo.definition.branch))?,
            branch: repo.definition.branch.clone(),
            refs,
        })
    }

    /// The commit a revision names (see [`ops::resolve_revision`]), with tags peeled. A revision that is an object
    /// id, or the start of one, names a commit only when a ref the repository's readers read reaches it
    /// ([`super::reach`]): its store may hold the commits of other repositories of its fork network and the heads of
    /// hidden merge requests. The head ref of a hidden merge request names nothing either, nor a full ref name outside
    /// the branches, the tags and the merge request heads: the store's own refs (a mirror's fetch staged under
    /// `refs/moqui-incoming/` before its gate passes it) are no reader's (SEC-GIT-12).
    ///
    /// A revision with `~N`, `^` and `^N` suffixes ([`ops::parse_revision`]) names the commit they step to from the
    /// commit its base names this way: the parents of a commit a reader may read are reachable too.
    pub(crate) fn resolve_commit(&self, repository_id: &str, revision: &str) -> Result<Option<ObjectId>, Error> {
        match ops::parse_revision(revision.trim())? {
            ops::Revision::Plain(name) => self.resolve_named_commit(repository_id, name),
            ops::Revision::Malformed => Ok(None),
            ops::Revision::Expression { base, steps } => match self.resolve_named_commit(repository_id, base)? {
                Some(commit) => ops::walk_steps(self.repo(repository_id)?.store.as_ref(), commit, &steps),
                None => Ok(None),
            },
        }
    }

    /// The commit a revision with no suffix names ([`Self::resolve_commit`]).
    fn resolve_named_commit(&self, repository_id: &str, revision: &str) -> Result<Option<ObjectId>, Error> {
        let repo = self.repo(repository_id)?;
        let store = repo.store.as_ref();
        let by_name = if revision.is_empty() || revision == "HEAD" {
            store.read_ref(&ops::branch_ref(&repo.definition.branch))?
        } else if revision.starts_with("refs/") {
            if !(revision.starts_with("refs/heads/")
                || revision.starts_with("refs/tags/")
                || revision.starts_with(super::reach::MERGE_REQUEST_REFS))
            {
                return Ok(None);
            }
            match store.read_ref(revision)? {
                Some(_)
                    if revision.starts_with(super::reach::MERGE_REQUEST_REFS)
                        && !super::reach::hidden_included()
                        && self.hidden_heads(repository_id)?.contains(revision) =>
                {
                    return Ok(None)
                }
                found => found,
            }
        } else {
            let mut found = store.read_ref(&ops::branch_ref(revision))?;
            if found.is_none() {
                found = store.read_ref(&format!("refs/tags/{revision}"))?;
            }
            found
        };
        if let Some(id) = by_name {
            return revwalk::peel_to_commit(store, &id);
        }
        if revision.starts_with("refs/") {
            return Ok(None);
        }
        if revision.len() == 40 {
            return match ObjectId::from_hex(revision.as_bytes()) {
                Ok(id) => match revwalk::peel_to_commit(store, &id)? {
                    Some(commit) if self.readable_by_id(&repo, &commit)? => Ok(Some(commit)),
                    _ => Ok(None),
                },
                Err(_) => Ok(None),
            };
        }
        if !super::store::is_hex_prefix(revision) {
            return Ok(None);
        }
        // the start of an id: of a commit the refs reach, so the answer (also "more than one") tells nothing of
        // what else is in the store
        let found = self.reachable_prefix(&repo, revision, 2)?;
        match found.as_slice() {
            [id] => Ok(Some(*id)),
            [] if self.leftovers_readable(repository_id)? => {
                // where the commits the refs have left are still read, by who may read those
                match ops::resolve_revision(store, &repo.definition.branch, revision) {
                    Ok(Some(id)) => match revwalk::peel_to_commit(store, &id)? {
                        Some(commit) if self.readable_by_id(&repo, &commit)? => Ok(Some(commit)),
                        _ => Ok(None),
                    },
                    _ => Ok(None),
                }
            }
            [] => Ok(None),
            _ => Err(Error::of_kind(
                ErrorKind::BadRequest,
                format!("{revision} names more than one commit; give more digits"),
            )),
        }
    }

    /// The commits reachable from `revision`, newest first, that changed `path` (all commits for the empty path),
    /// after the commit `after` (a full id or a prefix), at most `limit`. An error when `after` is not met within
    /// [`MAX_LOG_SKIP_TIME`].
    pub(crate) fn log(
        &self,
        repository_id: &str,
        revision: &str,
        path: &[String],
        after: Option<&str>,
        limit: usize,
    ) -> Result<LogPage, Error> {
        let repo = self.repo(repository_id)?;
        let store = repo.store.as_ref();
        let limit = limit.clamp(1, MAX_LOG);
        let Some(start) = self.resolve_commit(repository_id, revision)? else {
            return Ok(LogPage {
                commits: Vec::new(),
                more: false,
            });
        };
        let mut walk = Walk::new(store);
        walk.push(start, false)?;
        let mut skipping = after.map(str::trim).filter(|after| !after.is_empty());
        let skip_until = Instant::now() + MAX_LOG_SKIP_TIME;
        let mut commits = Vec::new();
        // each commit compared at the path reads its tree and its parent's: a page compares at most
        // `git-server` `log-max-commits` (10,000), and ends there; it says more follow when it found any, so the next
        // page goes on after the last
        let mut compares_left = Some(crate::number_setting("log-max-commits", 10_000))
            .filter(|most| *most > 0)
            .unwrap_or(10_000);
        while let Some(commit) = walk.next()? {
            if let Some(after) = skipping {
                if commit.id.to_string().starts_with(after) {
                    skipping = None;
                } else if Instant::now() >= skip_until {
                    return Err(Error::of_kind(
                        ErrorKind::BadRequest,
                        format!(
                            "the commit {after} to go on after was not found in the history within {} seconds",
                            MAX_LOG_SKIP_TIME.as_secs()
                        ),
                    ));
                }
                continue;
            }
            if !path.is_empty() {
                if compares_left == 0 {
                    let more = !commits.is_empty();
                    return Ok(LogPage { commits, more });
                }
                compares_left -= 1;
                if !changed_path(store, &commit, path)? {
                    continue;
                }
            }
            if commits.len() == limit {
                return Ok(LogPage { commits, more: true });
            }
            commits.push(ops::commit_details(store, &commit.id)?);
        }
        Ok(LogPage { commits, more: false })
    }

    /// A commit and the files it changed against its first parent.
    pub(crate) fn commit_changes(
        &self,
        repository_id: &str,
        revision: &str,
    ) -> Result<Option<(CommitDetails, Changes)>, Error> {
        let repo = self.repo(repository_id)?;
        let store = repo.store.as_ref();
        let Some(id) = self.resolve_commit(repository_id, revision)? else {
            return Ok(None);
        };
        let details = ops::commit_details(store, &id)?;
        let changes = diff::commit_changes(store, &ops::read_commit(store, &id)?, &commit_limits())?;
        Ok(Some((details, changes)))
    }

    /// The line diffs of the files a commit changed, or of the one at `path` (found by its path, the others not read).
    pub(crate) fn commit_diffs(
        &self,
        repository_id: &str,
        revision: &str,
        path: Option<&str>,
    ) -> Result<Option<CommitDiffs>, Error> {
        let repo = self.repo(repository_id)?;
        let store = repo.store.as_ref();
        let Some(id) = self.resolve_commit(repository_id, revision)? else {
            return Ok(None);
        };
        let commit = ops::read_commit(store, &id)?;
        let changes = match path {
            Some(path) => Changes {
                files: diff::path_change(store, diff::parent_tree(store, &commit)?.as_ref(), &commit.tree, path)?
                    .into_iter()
                    .collect(),
                cut: false,
            },
            None => diff::commit_changes(store, &commit, &commit_limits())?,
        };
        let mut files = Vec::with_capacity(changes.files.len());
        // as a comparison: the first files are diffed (`git-server` `commit-max-diff-files`, 300), the next ones up to
        // MAX_COMPARE_COUNTED_FILES counted (their hunks without lines), the rest, and those left when MAX_DIFF_TIME has
        // passed, only listed (as too large to show)
        let most = commit_max_diff_files();
        let until = Instant::now() + MAX_DIFF_TIME;
        for change in changes.files {
            let file = if path.is_none() && Instant::now() >= until {
                too_large()
            } else if files.len() < most {
                diff::file_diff(store, &change)?
            } else if files.len() < MAX_COMPARE_COUNTED_FILES.max(most) {
                let mut file = diff::file_diff(store, &change)?;
                if let Some(text) = &mut file.diff {
                    for hunk in &mut text.hunks {
                        hunk.lines.clear();
                    }
                }
                file
            } else {
                too_large()
            };
            files.push((change, file));
        }
        Ok(Some(CommitDiffs {
            commit: ops::commit_details(store, &id)?,
            files,
            cut: changes.cut,
        }))
    }

    /// The bytes of the file at `path` in the commit `revision` names.
    pub(crate) fn blob_at(
        &self,
        repository_id: &str,
        revision: &str,
        path: &[String],
    ) -> Result<Option<Vec<u8>>, Error> {
        match self.file_at(repository_id, revision, path, u64::MAX)? {
            Some(FileAt::Content(bytes)) => Ok(Some(bytes)),
            Some(FileAt::TooLarge(_)) | None => Ok(None),
        }
    }

    /// The file at `path` in the commit `revision` names: its bytes when it is at most `most` bytes (an LFS file's
    /// content counted), else its size only.
    pub(crate) fn file_at(
        &self,
        repository_id: &str,
        revision: &str,
        path: &[String],
        most: u64,
    ) -> Result<Option<FileAt>, Error> {
        let repo = self.repo(repository_id)?;
        let Some(id) = self.resolve_commit(repository_id, revision)? else {
            return Ok(None);
        };
        let commit = ops::read_commit(repo.store.as_ref(), &id)?;
        match ops::resolve(repo.store.as_ref(), &commit.tree, path)? {
            Some((mode, blob)) if !mode.is_tree() => {
                let size = self.file_size(&repo, &blob)?;
                if size > most {
                    return Ok(Some(FileAt::TooLarge(size)));
                }
                self.file_content(&repo, &blob)
                    .map(|bytes| Some(FileAt::Content(bytes)))
            }
            _ => Ok(None),
        }
    }
}

impl GitProvider {
    /// Commit files on a repository's default branch in one commit with `message`, as the current user: `puts` are
    /// paths and their new bytes, `removes` paths to delete (a directory goes with its last file). The new commit, or
    /// `None` when nothing changed.
    pub(crate) fn commit_files(
        &self,
        repository_id: &str,
        message: &str,
        puts: &[(Vec<String>, Vec<u8>)],
        removes: &[Vec<String>],
    ) -> Result<Option<ObjectId>, Error> {
        let repo = self.repo(repository_id)?;
        Self::writable(&repo, &format!("git://{repository_id}/"))?;
        let mut edits = Vec::new();
        for (path, bytes) in puts {
            if path.is_empty()
                || path
                    .iter()
                    .any(|segment| segment == "." || segment == ".." || segment == ".git")
            {
                return Err(Error::of_kind(
                    ErrorKind::BadRequest,
                    format!("bad path {}", path.join("/")),
                ));
            }
            let blob = self.store_file(&repo, path, super::lfs_files::FileContent::Bytes(bytes))?;
            edits.push(super::ops::Edit::Put(
                path.clone(),
                gix::objs::tree::EntryKind::Blob,
                blob,
            ));
        }
        edits.extend(removes.iter().cloned().map(super::ops::Edit::Remove));
        if edits.is_empty() {
            return Ok(None);
        }
        let message = message.trim().to_string();
        self.commit(&repo, |_| Ok(Some((edits.clone(), message.clone()))))
    }
}

/// Whether `commit` changed what is at `path` against its first parent (a root commit changed it when it has it).
fn changed_path(store: &dyn super::store::GitStore, commit: &ops::CommitInfo, path: &[String]) -> Result<bool, Error> {
    let here = ops::resolve(store, &commit.tree, path)?.map(|(_, id)| id);
    let before = match commit.parents.first() {
        Some(parent) => ops::resolve(store, &ops::read_commit(store, parent)?.tree, path)?.map(|(_, id)| id),
        None => None,
    };
    Ok(here != before)
}

/// The most files a commit's diff gives the lines of (`git-server` `commit-max-diff-files`, 300).
pub(crate) fn commit_max_diff_files() -> usize {
    Some(crate::number_setting("commit-max-diff-files", MAX_COMPARE_FILES))
        .filter(|most| *most > 0)
        .unwrap_or(MAX_COMPARE_FILES)
}
