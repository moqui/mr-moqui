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

//! Where an act of a session's tools takes effect ([`ActPlace`]), for the modes' rules (docs/ai/Assist.md, Auto-approve): an
//! edit or a commit that stays in the session's own worktree is not live. Each is looked at here, on the disk and in git, and
//! nothing the model says is taken for it; what is not seen to stay is live.

use std::path::Path;

use moqui_lib::error::Error;
use moqui_llm::approval::ActPlace;

use crate::git::{Git, Mode};
use crate::roots::Root;
use crate::workspace::Context;

/// Whether `root` is a worktree of the session of `context`, where the server makes them.
fn is_own(context: &Context, root: &Root) -> bool {
    context.redirect.iter().any(|(_, worktree)| *worktree == root.id)
        && crate::worktree::in_worktrees(context.factory.runtime_dir(), &root.path)
}

/// Where a write or a deletion of `files` takes effect, each by its root and its path in it.
pub(crate) fn of_files<'a>(context: &Context, files: impl IntoIterator<Item = (&'a Root, &'a str)>) -> ActPlace {
    let mut files = files.into_iter().peekable();
    let some = files.peek().is_some();
    if some && files.all(|(root, relative)| is_own(context, root) && stays(&root.path, relative)) {
        ActPlace::Worktree
    } else {
        ActPlace::Live
    }
}

/// Whether the file `relative` is in `dir` itself: reached by its folders alone, with no link on the way nor in its place, and
/// no part of `.git` by any of the names a file system takes for it.
pub(super) fn stays(dir: &Path, relative: &str) -> bool {
    let mut at = dir.to_path_buf();
    !relative.is_empty()
        && relative.split('/').all(|part| {
            at.push(part);
            let name = part.trim_end_matches(['.', ' ']).to_ascii_lowercase();
            !matches!(name.as_str(), "" | ".git" | "git~1")
                && !std::fs::symlink_metadata(&at).is_ok_and(|meta| meta.file_type().is_symlink())
        })
}

/// Where a commit in `root` takes effect, and the programs of this machine it would run: one on the worktree's own branch stays
/// in the worktree, unless the repository has git run something with it, which may be the worktree's code. One that no
/// person approved is not signed, so no program signs it.
pub(crate) fn of_commit(context: &Context, root: &Root) -> (ActPlace, Vec<String>) {
    if !is_own(context, root) {
        return (ActPlace::Live, Vec::new());
    }
    let row = crate::roots::root_row(&context.facade, &root.path);
    let text = |field: &str| row.as_ref()?.get(field).map(moqui_lib::object::to_plain_string);
    // a branch that was there before it may be anyone's, the repository's own too
    let made_with = text("worktreeBranch").filter(|_| text("worktreeBranchMade").as_deref() == Some("Y"));
    let git = context.git();
    if !made_with.is_some_and(|branch| on_branch(&git, &root.path, &branch)) {
        return (ActPlace::Live, Vec::new());
    }
    let runs = runs_with_commit(&git, &root.path).unwrap_or_else(|err| vec![format!("not known: {err}")]);
    if runs.is_empty() {
        (ActPlace::Worktree, runs)
    } else {
        (ActPlace::WorktreeHost, runs)
    }
}

/// Whether the worktree `dir` is on `branch`, and no other tree of its repository is.
fn on_branch(git: &Git, dir: &Path, branch: &str) -> bool {
    let name = format!("refs/heads/{branch}");
    let head = git.read(dir, &["symbolic-ref", "-q", "HEAD"]).unwrap_or_default();
    let trees = git.read(dir, &["worktree", "list", "--porcelain"]).unwrap_or_default();
    let on = trees.lines().filter(|line| line.strip_prefix("branch ") == Some(&name));
    !branch.is_empty() && head.trim() == name && on.count() == 1
}

/// The hooks that a commit runs.
const HOOKS: [&str; 7] = [
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "post-index-change",
    "reference-transaction",
    "pre-auto-gc",
];

/// What git runs on this machine with a commit in `dir`, by its settings: its hooks, a monitor of the files, and a filter
/// that stages them, but Git LFS's. The folder of the hooks may be one of the tree itself (`core.hooksPath`).
fn runs_with_commit(git: &Git, dir: &Path) -> Result<Vec<String>, Error> {
    let set = |args: &[&str], keys: &str| -> Result<Vec<(String, String)>, Error> {
        let all = [&["config", "--show-scope", "-z"][..], args, &["--get-regexp", keys]].concat();
        let out = git.run(dir, Mode::Read, &all, &[], None)?;
        // 1 is that none is set
        if !matches!(out.code, Some(0 | 1)) {
            return Err(out
                .checked("config")
                .map_or_else(|err| err, |_| Error::new("git config")));
        }
        let mut parts = out.stdout.split('\0');
        let mut found = Vec::new();
        while let (Some(scope), Some(entry)) = (parts.next(), parts.next()) {
            // the read's own arguments, which keep hooks and monitors from it
            if scope != "command" {
                let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
                found.push((key.to_string(), value.to_string()));
            }
        }
        Ok(found)
    };
    let mut runs = Vec::new();
    for (key, value) in set(
        &[],
        r"^(core\.fsmonitor|hook\..*\.command|filter\..*\.(clean|process))$",
    )? {
        let plain = match key.as_str() {
            "core.fsmonitor" => matches!(
                value.to_ascii_lowercase().as_str(),
                "" | "true" | "false" | "yes" | "no" | "on" | "off" | "1" | "0"
            ),
            _ => key.starts_with("filter.") && (value.is_empty() || moqui_lib::git_read::is_lfs(&key, &value, dir)),
        };
        if !plain {
            runs.push(key);
        }
    }
    let hooks = match set(&["--type=path"], r"^core\.hookspath$")?.pop() {
        Some((_, path)) if !path.is_empty() => dir.join(path),
        _ => {
            let common = git.read(dir, &["rev-parse", "--git-common-dir"])?;
            dir.join(common.trim_end_matches(['\n', '\r'])).join("hooks")
        }
    };
    runs.extend(
        HOOKS
            .iter()
            .filter(|name| runs_as(&hooks, name))
            .map(ToString::to_string),
    );
    Ok(runs)
}

/// Whether git would run the hook `name` of the folder `hooks`.
fn runs_as(hooks: &Path, name: &str) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(hooks.join(name)).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let with = |end: &str| hooks.join(format!("{name}{end}"));
        with("").is_file() || with(".exe").is_file()
    }
}

#[cfg(all(test, unix))]
#[path = "act_place_tests.rs"]
mod tests;
