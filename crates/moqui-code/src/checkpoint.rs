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

//! Git-ref checkpoints, the PoC subset (plans 11-PoC section 4.2): after each turn the work root's files are a
//! commit at `refs/moqui/checkpoints/<conversationId>/<runOrdinal>`; ordinal 0 is the root before the first turn.
//! A rollback writes a checkpoint's files back.
//!
//! | Rule | Why |
//! |---|---|
//! | A temporary index (`GIT_INDEX_FILE`) | The user's index and `HEAD` stay as they are |
//! | `git add -A` | Untracked files are captured; ignored files are not, and a restore leaves them alone |
//! | A restore deletes the files the checkpoint does not have, then checks out its files | The work root matches the checkpoint |
//! | A root that is not a Git work tree has no checkpoints | A rollback then reverts only the harness thread |

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};

use moqui_lib::error::Error;

/// A captured checkpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    pub commit: String,
    pub tree: String,
}

/// The change between two checkpoints.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stat {
    pub files: i64,
    pub additions: i64,
    pub deletions: i64,
}

/// The ref of checkpoint `ordinal` of thread `conversation_id`.
#[must_use]
pub fn ref_name(conversation_id: &str, ordinal: i64) -> String {
    format!("refs/moqui/checkpoints/{conversation_id}/{ordinal}")
}

/// The most `git` processes checkpoints run at once on this server (catalog row `execution/git-processes`). A
/// caller over the limit waits for a slot on a condition variable.
pub const MAX_GIT: usize = 8;

static GIT_OPEN: Mutex<usize> = Mutex::new(0);
static GIT_FREE: Condvar = Condvar::new();

struct GitSlot;

impl GitSlot {
    fn take() -> Self {
        let mut open = GIT_OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        while *open >= MAX_GIT {
            open = GIT_FREE.wait(open).unwrap_or_else(PoisonError::into_inner);
        }
        *open += 1;
        Self
    }
}

impl Drop for GitSlot {
    fn drop(&mut self) {
        let mut open = GIT_OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        *open = open.saturating_sub(1);
        GIT_FREE.notify_one();
    }
}

pub(crate) fn git(root: &Path, index: Option<&Path>, args: &[&str]) -> Result<String, Error> {
    let _slot = GitSlot::take();
    // limit: checkpoint.git (MAX_GIT)
    let mut command = Command::new("git");
    command
        .current_dir(root)
        .args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
        .args(args)
        .env("GIT_AUTHOR_NAME", "MR Moqui Agent Code")
        .env("GIT_AUTHOR_EMAIL", "agent-code@localhost")
        .env("GIT_COMMITTER_NAME", "MR Moqui Agent Code")
        .env("GIT_COMMITTER_EMAIL", "agent-code@localhost")
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let output = command
        .output()
        .map_err(|err| Error::new(format!("git {}: {err}", args.join(" "))))?;
    if !output.status.success() {
        return Err(Error::new(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim_end().to_string())
}

/// Whether `root` is the top of a Git work tree.
#[must_use]
pub fn is_repo(root: &Path) -> bool {
    let top = git(root, None, &["rev-parse", "--show-toplevel"]);
    match (top, root.canonicalize()) {
        (Ok(top), Ok(root)) => Path::new(&top).canonicalize().is_ok_and(|top| top == root),
        _ => false,
    }
}

/// A temporary index in the repository's Git directory; removed on drop.
struct TempIndex(PathBuf);

impl TempIndex {
    fn new(root: &Path) -> Result<Self, Error> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "moqui-checkpoint-{}-{}.index",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = git(root, None, &["rev-parse", "--git-path", &name])?;
        Ok(Self(root.join(path)))
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn head(root: &Path) -> Option<String> {
    git(root, None, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).ok()
}

/// The tree of the work root's files now, without a commit or a ref.
fn snapshot(root: &Path) -> Result<String, Error> {
    let index = TempIndex::new(root)?;
    if head(root).is_some() {
        git(root, Some(&index.0), &["read-tree", "HEAD"])?;
    }
    git(root, Some(&index.0), &["add", "-A", "--", "."])?;
    git(root, Some(&index.0), &["write-tree"])
}

/// Capture the work root's files as `refname`.
///
/// # Errors
///
/// A Git failure.
pub fn capture(root: &Path, refname: &str) -> Result<Captured, Error> {
    let tree = snapshot(root)?;
    let message = format!("moqui checkpoint {refname}");
    let mut args = vec!["commit-tree", tree.as_str(), "-m", message.as_str()];
    let parent = head(root);
    if let Some(parent) = &parent {
        args.extend(["-p", parent.as_str()]);
    }
    let commit = git(root, None, &args)?;
    git(root, None, &["update-ref", refname, &commit])?;
    Ok(Captured { commit, tree })
}

/// Whether `refname` exists.
#[must_use]
pub fn exists(root: &Path, refname: &str) -> bool {
    git(root, None, &["rev-parse", "--verify", "--quiet", refname]).is_ok()
}

/// Write the files of checkpoint `refname` back to the work root.
///
/// # Errors
///
/// A missing ref or a Git failure.
pub fn restore(root: &Path, refname: &str) -> Result<(), Error> {
    let target = git(root, None, &["rev-parse", "--verify", &format!("{refname}^{{tree}}")])?;
    let now = snapshot(root)?;
    let added = git(
        root,
        None,
        &[
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            "--diff-filter=A",
            &target,
            &now,
        ],
    )?;
    for path in added.split('\0').filter(|path| !path.is_empty()) {
        let file = root.join(path);
        if file.starts_with(root) {
            std::fs::remove_file(&file).map_err(|err| Error::new(format!("remove {path}: {err}")))?;
        }
    }
    let index = TempIndex::new(root)?;
    git(root, Some(&index.0), &["read-tree", &target])?;
    git(root, Some(&index.0), &["checkout-index", "-a", "-f"])?;
    Ok(())
}

/// The change from `from` to `to` (refs or commits).
///
/// # Errors
///
/// A Git failure.
pub fn stat(root: &Path, from: &str, to: &str) -> Result<Stat, Error> {
    let text = git(root, None, &["diff", "--numstat", "--no-renames", from, to])?;
    let mut stat = Stat::default();
    for line in text.lines().filter(|line| !line.is_empty()) {
        let mut fields = line.split('\t');
        let count = |field: Option<&str>| field.and_then(|f| f.parse::<i64>().ok()).unwrap_or(0);
        stat.additions += count(fields.next());
        stat.deletions += count(fields.next());
        stat.files += 1;
    }
    Ok(stat)
}

/// The unified diff from `from` to `to` (refs or commits), without renames or color.
///
/// # Errors
///
/// A Git failure.
pub fn diff(root: &Path, from: &str, to: &str) -> Result<String, Error> {
    git(
        root,
        None,
        &["diff", "--no-renames", "--no-color", "--no-ext-diff", from, to],
    )
}

#[cfg(test)]
#[path = "checkpoint_tests.rs"]
mod tests;
