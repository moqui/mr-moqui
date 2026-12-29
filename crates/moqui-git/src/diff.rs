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

//! What a commit changed: the files added, modified and deleted between two trees (a commit's and its first
//! parent's), within limits, and the line diff of one changed file through `resource::textdiff` (stats, unified text,
//! the escaped `moqui-diff` HTML table). A file is binary when either side has a NUL in its first 8000 bytes or is not
//! UTF-8, as git's own check; a side over [`MAX_DIFF_BYTES`] is not diffed.

use std::collections::BTreeMap;
use std::time::Instant;

use gix::bstr::ByteSlice;
use gix::objs::tree::EntryMode;
use gix::objs::Kind;
use gix::ObjectId;

use super::ops;
use super::store::GitStore;
use moqui_core::context::Error;
use moqui_core::resource::textdiff::{self, TextDiff};

/// The largest side of a file that is diffed line by line.
pub(crate) const MAX_DIFF_BYTES: usize = 1024 * 1024;

/// How a file changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

impl ChangeKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
        }
    }
}

/// One changed file (a blob, link or submodule entry; directories are walked into).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileChange {
    pub path: String,
    pub kind: ChangeKind,
    pub old: Option<(EntryMode, ObjectId)>,
    pub new: Option<(EntryMode, ObjectId)>,
    /// Every name in `path` is what git has. A name that is not UTF-8 is made one by the replacement character, which is then
    /// the path of no file, or of another.
    pub is_exact: bool,
}

/// The line diff of one changed file, or why there is none.
#[derive(Clone, Debug)]
pub(crate) struct FileDiff {
    pub binary: bool,
    /// A side is over [`MAX_DIFF_BYTES`].
    pub too_large: bool,
    pub diff: Option<TextDiff>,
}

type Entries = BTreeMap<Vec<u8>, (EntryMode, ObjectId)>;

fn entries(store: &dyn GitStore, tree: Option<&ObjectId>) -> Result<Entries, Error> {
    let Some(tree) = tree else {
        return Ok(Entries::new());
    };
    Ok(ops::read_tree(store, tree)?
        .entries
        .into_iter()
        .map(|entry| (entry.filename.to_vec(), (entry.mode, entry.oid)))
        .collect())
}

fn join(prefix: &str, name: &[u8]) -> String {
    let name = name.to_str_lossy();
    if prefix.is_empty() {
        name.into_owned()
    } else {
        format!("{prefix}/{name}")
    }
}

/// How much a comparison of two trees may read and list. Past any of them it is cut short ([`Changes::cut`]), not
/// refused: a tree can name one directory in many places, so a small push can hold more paths than any machine lists.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WalkLimits {
    /// The deepest directory; what is in a deeper one is left out.
    pub depth: usize,
    /// The most trees read, of both sides, one counted each time it is read.
    pub trees: usize,
    /// The most changed files listed.
    pub files: usize,
    /// The most bytes of the paths of changed files and directories.
    pub path_bytes: usize,
    /// When to stop, whatever was read by then.
    pub until: Option<Instant>,
}

impl WalkLimits {
    /// For a comparison or a commit that a page shows or a service answers. The whole of the Linux kernel (about 90,000
    /// files in 6,000 directories) or of LLVM (about 170,000 files) added in one commit is within them.
    pub(crate) const COMPARE: Self = Self {
        depth: super::archive::MAX_DEPTH,
        trees: 200_000,
        files: 200_000,
        path_bytes: 32 * 1024 * 1024,
        until: None,
    };

    /// For what acts on every changed file (a merge, a deploy, the path index), so that a repository of Chromium's size
    /// (over 400,000 files) imported in one commit is within them.
    pub(crate) const WHOLE: Self = Self {
        depth: super::archive::MAX_DEPTH,
        trees: 1_000_000,
        files: 500_000,
        path_bytes: 64 * 1024 * 1024,
        until: None,
    };

    /// These, and no longer than `until`.
    pub(crate) fn until(self, until: Instant) -> Self {
        Self {
            until: Some(until),
            ..self
        }
    }
}

/// The files that differ between two trees, by path.
#[derive(Clone, Debug, Default)]
pub(crate) struct Changes {
    pub files: Vec<FileChange>,
    /// More files differ: the comparison stopped at one of its [`WalkLimits`].
    pub cut: bool,
}

/// A directory still to compare.
#[derive(Debug)]
struct Pending {
    path: String,
    old: Option<ObjectId>,
    new: Option<ObjectId>,
    depth: usize,
    is_exact: bool,
}

/// The one walk of two trees, which every comparison and the path index go through: it reads only the directories that
/// differ, within its limits, and one stopped by time can go on where it was.
#[derive(Debug)]
pub(crate) struct TreeWalk {
    pub limits: WalkLimits,
    pending: Vec<Pending>,
    changes: Changes,
    /// The trees read and the bytes of the paths found so far.
    pub trees: usize,
    pub path_bytes: usize,
    /// It stopped at a count, so what comes after is not listed (one cut only by depth lists the rest).
    pub full: bool,
}

impl TreeWalk {
    /// From tree `old` (`None`: an empty tree, as for a root commit) to tree `new`.
    pub(crate) fn new(old: Option<&ObjectId>, new: Option<&ObjectId>, limits: WalkLimits) -> Self {
        let root = Pending {
            path: String::new(),
            old: old.copied(),
            new: new.copied(),
            depth: 0,
            is_exact: true,
        };
        Self {
            limits,
            pending: if old == new { Vec::new() } else { vec![root] },
            changes: Changes::default(),
            trees: 0,
            path_bytes: 0,
            full: false,
        }
    }

    /// Walk to the end or to a limit; false when the time ended first, and another call goes on from there.
    pub(crate) fn run(&mut self, store: &dyn GitStore) -> Result<bool, Error> {
        while !self.full && !self.pending.is_empty() {
            if self.limits.until.is_some_and(|until| Instant::now() >= until) {
                return Ok(false);
            }
            let Some(at) = self.pending.pop() else { break };
            self.trees += usize::from(at.old.is_some()) + usize::from(at.new.is_some());
            if self.trees > self.limits.trees {
                self.full = true;
                break;
            }
            self.directory(store, &at)?;
        }
        Ok(true)
    }

    /// The entries of one directory that differ: its files listed, its directories queued.
    fn directory(&mut self, store: &dyn GitStore, at: &Pending) -> Result<(), Error> {
        let (old, new) = (entries(store, at.old.as_ref())?, entries(store, at.new.as_ref())?);
        let mut names: Vec<&Vec<u8>> = old.keys().chain(new.keys()).collect();
        names.sort();
        names.dedup();
        let first_below = self.pending.len();
        for name in names {
            let (before, after) = (old.get(name).copied(), new.get(name).copied());
            if before == after {
                continue;
            }
            let path = join(&at.path, name);
            let is_exact = at.is_exact && std::str::from_utf8(name).is_ok();
            self.path_bytes += path.len();
            if self.path_bytes > self.limits.path_bytes {
                self.full = true;
                break;
            }
            let tree =
                |entry: Option<(EntryMode, ObjectId)>| entry.filter(|(mode, _)| mode.is_tree()).map(|(_, id)| id);
            let (tree_before, tree_after) = (tree(before), tree(after));
            if tree_before != tree_after {
                if at.depth >= self.limits.depth {
                    self.changes.cut = true;
                } else {
                    self.pending.push(Pending {
                        path: path.clone(),
                        old: tree_before,
                        new: tree_after,
                        depth: at.depth + 1,
                        is_exact,
                    });
                }
            }
            let old = before.filter(|(mode, _)| !mode.is_tree());
            let new = after.filter(|(mode, _)| !mode.is_tree());
            let Some(kind) = kind_of(old.is_some(), new.is_some()) else {
                continue;
            };
            if self.changes.files.len() >= self.limits.files {
                self.full = true;
                break;
            }
            self.changes.files.push(FileChange {
                path,
                kind,
                old,
                new,
                is_exact,
            });
        }
        // the first by name next, so a comparison cut short has the first directories
        self.pending[first_below..].reverse();
        Ok(())
    }

    /// What was found, by path.
    pub(crate) fn finish(mut self) -> Changes {
        self.changes.cut |= self.full || !self.pending.is_empty();
        self.changes.files.sort_by(|a, b| a.path.cmp(&b.path));
        self.changes
    }
}

/// The kind of change from a file there before or not to one there after or not; `None` when there is neither.
fn kind_of(before: bool, after: bool) -> Option<ChangeKind> {
    match (before, after) {
        (false, false) => None,
        (false, true) => Some(ChangeKind::Added),
        (true, false) => Some(ChangeKind::Deleted),
        (true, true) => Some(ChangeKind::Modified),
    }
}

/// The files that differ from tree `old` (`None`: an empty tree, as for a root commit) to tree `new`, within `limits`.
pub(crate) fn tree_changes(
    store: &dyn GitStore,
    old: Option<&ObjectId>,
    new: Option<&ObjectId>,
    limits: &WalkLimits,
) -> Result<Changes, Error> {
    let mut walk = TreeWalk::new(old, new, *limits);
    walk.run(store)?;
    Ok(walk.finish())
}

/// The change of the one file at `path` from tree `old` to tree `new`, found by its path alone; `None` when it is the
/// same in both, or is no file in either.
pub(crate) fn path_change(
    store: &dyn GitStore,
    old: Option<&ObjectId>,
    new: &ObjectId,
    path: &str,
) -> Result<Option<FileChange>, Error> {
    let segments: Vec<String> = path.split('/').map(str::to_string).collect();
    let file = |tree: &ObjectId| -> Result<Option<(EntryMode, ObjectId)>, Error> {
        Ok(ops::resolve(store, tree, &segments)?.filter(|(mode, _)| !mode.is_tree()))
    };
    let old = match old {
        Some(tree) => file(tree)?,
        None => None,
    };
    let new = file(new)?;
    if old == new {
        return Ok(None);
    }
    Ok(kind_of(old.is_some(), new.is_some()).map(|kind| FileChange {
        path: path.to_string(),
        kind,
        old,
        new,
        is_exact: true,
    }))
}

/// The tree of a commit's first parent; `None` for a root commit.
pub(crate) fn parent_tree(store: &dyn GitStore, commit: &ops::CommitInfo) -> Result<Option<ObjectId>, Error> {
    match commit.parents.first() {
        Some(parent) => Ok(Some(ops::read_commit(store, parent)?.tree)),
        None => Ok(None),
    }
}

/// The files commit `commit` changed against its first parent (all of its files for a root commit).
pub(crate) fn commit_changes(
    store: &dyn GitStore,
    commit: &ops::CommitInfo,
    limits: &WalkLimits,
) -> Result<Changes, Error> {
    tree_changes(store, parent_tree(store, commit)?.as_ref(), Some(&commit.tree), limits)
}

/// The text of one side of a change, or why it is not diffed.
enum Side {
    Text(String),
    Binary,
    TooLarge,
}

fn side(store: &dyn GitStore, entry: Option<(EntryMode, ObjectId)>) -> Result<Side, Error> {
    let Some((mode, id)) = entry else {
        return Ok(Side::Text(String::new()));
    };
    if mode.is_commit() {
        // a submodule entry: show the commit it names, as git does
        return Ok(Side::Text(format!("Subproject commit {id}\n")));
    }
    if store.object_size(&id)?.is_some_and(|size| size > MAX_DIFF_BYTES as u64) {
        return Ok(Side::TooLarge);
    }
    let data = ops::object(store, &id, Kind::Blob)?;
    if data.iter().take(8000).any(|byte| *byte == 0) {
        return Ok(Side::Binary);
    }
    match String::from_utf8(data) {
        Ok(text) => Ok(Side::Text(text)),
        Err(_) => Ok(Side::Binary),
    }
}

/// The line diff of one change, with `a/<path>` and `b/<path>` as its names.
pub(crate) fn file_diff(store: &dyn GitStore, change: &FileChange) -> Result<FileDiff, Error> {
    let (old, new) = (side(store, change.old)?, side(store, change.new)?);
    Ok(match (old, new) {
        (Side::Text(old), Side::Text(new)) => FileDiff {
            binary: false,
            too_large: false,
            diff: Some(textdiff::diff(
                &old,
                &new,
                &format!("a/{}", change.path),
                &format!("b/{}", change.path),
            )),
        },
        (Side::TooLarge, _) | (_, Side::TooLarge) => FileDiff {
            binary: false,
            too_large: true,
            diff: None,
        },
        _ => FileDiff {
            binary: true,
            too_large: false,
            diff: None,
        },
    })
}

#[cfg(test)]
mod tests {
    use gix::objs::tree::EntryKind;

    use super::super::ops::{commit, head, Author, Edit};
    use super::super::store::MemoryStore;
    use super::*;

    fn path(text: &str) -> Vec<String> {
        text.split('/').map(str::to_string).collect()
    }

    fn change(store: &MemoryStore, edits: Vec<Edit>) -> ops::CommitInfo {
        let author = Author {
            name: "Test".into(),
            email: "test@example.com".into(),
            user_id: None,
            seconds: None,
        };
        commit(store, "main", &author, |_| Ok(Some((edits.clone(), "change".into()))))
            .unwrap()
            .unwrap();
        head(store, "main").unwrap().unwrap()
    }

    fn put(store: &MemoryStore, at: &str, data: &[u8]) -> Edit {
        Edit::Put(path(at), EntryKind::Blob, store.write(Kind::Blob, data).unwrap())
    }

    #[test]
    fn changes_walk_into_directories_and_diff_text() {
        let store = MemoryStore::default();
        let root = change(
            &store,
            vec![put(&store, "a.txt", b"one\ntwo\n"), put(&store, "dir/b.txt", b"b\n")],
        );
        let found: Vec<(String, ChangeKind)> = commit_changes(&store, &root, &WalkLimits::COMPARE)
            .unwrap()
            .files
            .into_iter()
            .map(|change| (change.path, change.kind))
            .collect();
        assert_eq!(
            found,
            [
                ("a.txt".to_string(), ChangeKind::Added),
                ("dir/b.txt".to_string(), ChangeKind::Added)
            ]
        );
        let next = change(
            &store,
            vec![
                put(&store, "a.txt", b"one\n2\n"),
                Edit::Remove(path("dir/b.txt")),
                put(&store, "dir", b"now a file\n"),
                put(&store, "bin.dat", b"\0\x01\x02"),
            ],
        );
        let changes = commit_changes(&store, &next, &WalkLimits::COMPARE).unwrap();
        assert!(!changes.cut);
        let changes = changes.files;
        let found: Vec<(&str, ChangeKind)> = changes
            .iter()
            .map(|change| (change.path.as_str(), change.kind))
            .collect();
        assert_eq!(
            found,
            [
                ("a.txt", ChangeKind::Modified),
                ("bin.dat", ChangeKind::Added),
                ("dir", ChangeKind::Added),
                ("dir/b.txt", ChangeKind::Deleted)
            ]
        );
        let text = file_diff(&store, &changes[0]).unwrap();
        let diff = text.diff.expect("a text diff");
        assert_eq!((diff.stats.insertions, diff.stats.deletions), (1, 1));
        assert!(diff.unified().contains("--- a/a.txt"), "{}", diff.unified());
        assert!(file_diff(&store, &changes[1]).unwrap().binary);
    }
    /// A comparison stops at its limits, and says so: the files it lists are the first by path.
    #[test]
    fn a_comparison_past_a_limit_is_cut_short() {
        let store = MemoryStore::default();
        let root = change(
            &store,
            vec![
                put(&store, "a.txt", b"a\n"),
                put(&store, "b/one.txt", b"b\n"),
                put(&store, "c/d/two.txt", b"c\n"),
            ],
        );
        let listed = |limits: WalkLimits| {
            let changes = commit_changes(&store, &root, &limits).unwrap();
            let paths: Vec<String> = changes.files.into_iter().map(|change| change.path).collect();
            (paths, changes.cut)
        };
        let paths = |given: &[&str]| given.iter().map(|path| path.to_string()).collect::<Vec<_>>();
        let whole = WalkLimits::COMPARE;
        // four trees, three files, two directories down
        let exact = WalkLimits {
            depth: 2,
            trees: 4,
            files: 3,
            ..whole
        };
        assert_eq!(listed(exact), (paths(&["a.txt", "b/one.txt", "c/d/two.txt"]), false));
        assert_eq!(
            listed(WalkLimits { files: 2, ..whole }),
            (paths(&["a.txt", "b/one.txt"]), true)
        );
        assert_eq!(
            listed(WalkLimits { depth: 1, ..whole }),
            (paths(&["a.txt", "b/one.txt"]), true)
        );
        assert_eq!(listed(WalkLimits { trees: 1, ..whole }), (paths(&["a.txt"]), true));
        assert_eq!(listed(whole.until(Instant::now())), (Vec::new(), true));
    }
}
