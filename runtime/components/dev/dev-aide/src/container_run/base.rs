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

//! What a session's worktree changes: each file of the copy that a run gets against the commit where the worktree left its
//! main tree, by what is in it. Git's index is never asked: a file marked there as unchanged (`assume-unchanged`,
//! `skip-worktree`), or that an attribute or a setting of the repository has git see as another text, would be run with
//! nobody told.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use moqui_lib::error::Error;
use sha2::{Digest, Sha256};

use super::tree::{secret_name, Swap};
use crate::git::{Git, Mode};

/// The most bytes of a changed file, and of all those of a worktree, that are kept to show what changed.
const FILE_BYTES: usize = 64 * 1024;
const ALL_BYTES: usize = 1024 * 1024;
/// The most characters and lines of what one file changes that are shown.
const DIFF_CHARS: usize = 3_000;
const DIFF_LINES: usize = 40;

/// What a file of a tree is, as git's trees say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    File,
    Executable,
    Link,
}

/// A file that a worktree changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    /// Relative to the worktree, with `/`.
    pub path: String,
    /// The mode and the blob it was; `None` for one that is new.
    before: Option<(String, String)>,
    /// What it is now; `None` for one that is gone.
    kind: Option<Kind>,
    /// What is in it, when that is not too large to keep for showing it.
    after: Option<Vec<u8>>,
}

/// A worktree in a run's tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InTree {
    /// Its directory, or that of the component of it that is in the tree.
    pub dir: PathBuf,
    /// The hash of its files there.
    pub hash: String,
    /// What it changes, in order of its paths, or why that is not known.
    pub changed: Result<Vec<ChangedFile>, String>,
}

/// The files of the commit a worktree left its main tree at, while those of a copy are held against them.
pub(super) struct Base {
    /// The mode and blob of each file of the commit that the copy was not seen to have.
    left: BTreeMap<String, (String, String)>,
    changed: Vec<ChangedFile>,
    kept: usize,
}

impl Base {
    /// The commit of `dir`, a directory of `swap`'s worktree: the last one that its branch and the main tree's share.
    pub(super) fn of(git: &Git, dir: &Path, swap: &Swap) -> Result<Self, Error> {
        // no object that stands in for another, which would change what a commit has
        let env = [("GIT_NO_REPLACE_OBJECTS", "1".to_string())];
        let read = |at: &Path, args: &[&str]| -> Result<String, Error> {
            Ok(git.run(at, Mode::Read, args, &env, None)?.checked(args[0])?.stdout)
        };
        let head = read(&swap.main, &["rev-parse", "HEAD"])?;
        let base = read(dir, &["merge-base", "HEAD", head.trim()])?;
        // relative to `dir`, and of it alone
        let tree = read(dir, &["ls-tree", "-r", "-z", base.trim()])?;
        let left = tree
            .split('\0')
            .filter_map(|line| {
                let (what, path) = line.split_once('\t')?;
                let mut what = what.split(' ');
                let (mode, _, id) = (what.next()?, what.next()?, what.next()?);
                Some((path.to_string(), (mode.to_string(), id.to_string())))
            })
            .collect();
        Ok(Self {
            left,
            changed: Vec::new(),
            kept: 0,
        })
    }

    /// The copy has `bytes` at `path`.
    pub(super) fn met(&mut self, path: &str, kind: Kind, bytes: &[u8]) {
        let before = self.left.remove(path);
        if before
            .as_ref()
            .is_some_and(|(mode, id)| same_kind(mode, kind) && same_bytes(id, kind, bytes))
        {
            return;
        }
        let keep = bytes.len() <= FILE_BYTES && self.kept + bytes.len() <= ALL_BYTES;
        if keep {
            self.kept += bytes.len();
        }
        self.changed.push(ChangedFile {
            path: path.to_string(),
            before,
            kind: Some(kind),
            after: keep.then(|| bytes.to_vec()),
        });
    }

    /// Every file that differs, those the copy does not have among them.
    pub(super) fn changed(mut self) -> Vec<ChangedFile> {
        let gone = self.left.into_iter().filter(|(_, (mode, _))| mode != SUBMODULE);
        self.changed.extend(gone.map(|(path, before)| ChangedFile {
            path,
            before: Some(before),
            kind: None,
            after: None,
        }));
        self.changed.sort_by(|one, other| one.path.cmp(&other.path));
        self.changed
    }
}

/// The mode of a submodule, whose directory is in no copy.
const SUBMODULE: &str = "160000";
const LINK: &str = "120000";

fn same_kind(mode: &str, kind: Kind) -> bool {
    match mode {
        LINK => kind == Kind::Link,
        // a system with no such permission says nothing of it
        "100755" => kind == Kind::Executable || (cfg!(not(unix)) && kind == Kind::File),
        _ => kind == Kind::File,
    }
}

/// Whether the blob `id` holds `bytes`. A text whose line ends alone differ is the same: `.gitattributes` has git write some
/// files with CRLF (`*.cmd`), and Windows most.
fn same_bytes(id: &str, kind: Kind, bytes: &[u8]) -> bool {
    blob_id(id.len(), bytes) == id
        || (kind != Kind::Link && bytes.windows(2).any(|pair| pair == b"\r\n") && {
            let mut plain = Vec::with_capacity(bytes.len());
            for (at, byte) in bytes.iter().enumerate() {
                if *byte != b'\r' || bytes.get(at + 1) != Some(&b'\n') {
                    plain.push(*byte);
                }
            }
            blob_id(id.len(), &plain) == id
        })
}

/// The id git gives a blob of `bytes`, of `length` digits: SHA-1, or SHA-256 in a repository made so.
fn blob_id(length: usize, bytes: &[u8]) -> String {
    let head = format!("blob {}\0", bytes.len());
    let hex = |digest: &[u8]| digest.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    if length == 64 {
        hex(&Sha256::new().chain_update(head).chain_update(bytes).finalize())
    } else {
        hex(&sha1::Sha1::new().chain_update(head).chain_update(bytes).finalize())
    }
}

impl ChangedFile {
    /// Its text as it is now, when it is one and was kept.
    pub(crate) fn text(&self) -> Option<&str> {
        std::str::from_utf8(self.after.as_deref()?).ok()
    }

    /// A new text file, for a test.
    #[cfg(test)]
    pub(crate) fn new(path: &str) -> Self {
        Self {
            path: path.to_string(),
            before: None,
            kind: Some(Kind::File),
            after: Some(b"a line\n".to_vec()),
        }
    }

    /// What was there and what becomes of it, for a person: the change as a diff's lines, cut.
    pub(crate) fn told(&self, git: &Git, dir: &Path) -> (&'static str, String) {
        let was = if self.before.is_some() {
            "the main tree's"
        } else {
            "none"
        };
        let (word, diff) = self.diff(git, dir);
        if diff.is_empty() || self.kind.is_none() {
            return (was, word);
        }
        let lines: Vec<&str> = diff.lines().collect();
        let shown = moqui_llm::tools::format::cut(&lines[..lines.len().min(DIFF_LINES)].join("\n"), DIFF_CHARS);
        let more = match lines.len().saturating_sub(DIFF_LINES) {
            0 => String::new(),
            more => format!("\n… {more} more lines"),
        };
        (was, format!("{word}\n{shown}{more}"))
    }

    /// What becomes of it in a few words, with why its change is not shown where it is not, and the change as a diff's lines,
    /// empty then. The text of a file named as a secret's is not in it, as an approval keeps what its card shows.
    pub(crate) fn diff(&self, git: &Git, dir: &Path) -> (String, String) {
        let word = self.kind.map_or_else(|| "deleted".to_string(), |kind| self.word(kind));
        let only = |why: &str| (format!("{word}; {why}"), String::new());
        if secret_name(&self.path) {
            return only("not shown: its name is usually a secret's");
        }
        // of one that is gone, what it was
        let after = match (&self.after, self.kind) {
            (Some(after), _) => after.as_slice(),
            (None, None) => &[],
            (None, Some(_)) => return only("too large to show"),
        };
        let before = match self
            .before
            .as_ref()
            .map(|(_, id)| git.read_capped(dir, &["cat-file", "blob", id], FILE_BYTES))
        {
            None => String::new(),
            Some(Ok((out, false))) if out.success() => out.stdout,
            Some(_) => return only("too large to show"),
        };
        let Some(after) = std::str::from_utf8(after).ok().filter(|text| !text.contains('\0')) else {
            return only("not a text");
        };
        if before.contains('\0') {
            return only("not a text");
        }
        if self.kind == Some(Kind::Link) {
            return (format!("{word} {after}"), String::new());
        }
        let diff = moqui_core::resource::textdiff::unified(&before, after, "a", "b");
        // after the two lines that name the file
        (word, diff.lines().skip(2).collect::<Vec<_>>().join("\n"))
    }

    /// What becomes of it in a few words, with what it is when that is no plain file or another thing than before.
    fn word(&self, kind: Kind) -> String {
        let Some((mode, _)) = &self.before else {
            return match kind {
                Kind::File => "new",
                Kind::Executable => "new, executable",
                Kind::Link => "new link to",
            }
            .to_string();
        };
        match kind {
            Kind::Link if same_kind(mode, kind) => "changed link to",
            Kind::Link => "changed to a link to",
            _ if mode == LINK => "changed, a link before",
            Kind::Executable if !same_kind(mode, kind) => "changed, now executable",
            Kind::File if !same_kind(mode, kind) => "changed, no longer executable",
            _ => "changed",
        }
        .to_string()
    }
}
