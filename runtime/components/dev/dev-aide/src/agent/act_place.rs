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

use std::path::{Path, PathBuf};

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
            !part.trim_end_matches(['.', ' ']).is_empty()
                && !crate::confine::is_hidden(part)
                && !std::fs::symlink_metadata(&at).is_ok_and(|meta| meta.file_type().is_symlink())
        })
}

/// Where a commit in `root` takes effect, and the programs of this machine it would run: one on the worktree's own branch stays
/// in the worktree, unless the repository has git run something with it, which may be the worktree's code. One that no
/// person approved is not signed, so no program signs it.
pub(crate) fn of_commit(context: &Context, root: &Root) -> (ActPlace, Vec<String>) {
    in_own_branch(context, root, &COMMIT)
}

fn in_own_branch(context: &Context, root: &Root, act: &Act) -> (ActPlace, Vec<String>) {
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
    by_what_runs(runs_with(&git, &root.path, act))
}

/// Where a merge in `root` takes effect, and the programs of this machine it would run, as [`of_commit`] says of a commit.
pub(super) fn of_merge(context: &Context, root: &Root) -> (ActPlace, Vec<String>) {
    in_own_branch(context, root, &MERGE)
}

/// Where making a worktree of `main` takes effect: nothing live changes, unless git runs a program of the repository's settings
/// as it fills the new tree.
pub(super) fn of_new_worktree(context: &Context, main: &Root) -> (ActPlace, Vec<String>) {
    by_what_runs(runs_with(&context.git(), &main.path, &CHECKOUT))
}

/// Where an act of several parts takes effect, and the programs any of them runs: the place of the part that is held least.
pub(super) fn of_all(parts: impl IntoIterator<Item = (ActPlace, Vec<String>)>) -> (ActPlace, Vec<String>) {
    let held = |place: ActPlace| match place {
        ActPlace::Live => 0,
        ActPlace::WorktreeHost => 1,
        ActPlace::Worktree => 2,
    };
    let (mut least, mut all) = (None, Vec::new());
    for (place, runs) in parts {
        least = Some(least.map_or(place, |least| if held(place) < held(least) { place } else { least }));
        all.extend(runs);
    }
    all.sort();
    all.dedup();
    (least.unwrap_or(ActPlace::Live), all)
}

pub(super) fn by_what_runs(runs: Result<Vec<String>, Error>) -> (ActPlace, Vec<String>) {
    let runs = runs.unwrap_or_else(|err| vec![format!("not known: {err}")]);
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

/// What git may run of a repository's settings with one of its commands.
pub(super) struct Act {
    pub(super) hooks: &'static [&'static str],
    /// The parts of a filter that it runs, as a pattern.
    filters: &'static str,
    /// It merges files, which a driver may do.
    merges: bool,
}

pub(super) const COMMIT: Act = Act {
    hooks: &[
        "pre-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
        "post-index-change",
        "reference-transaction",
        "pre-auto-gc",
    ],
    filters: "clean|process",
    merges: false,
};

/// A tree filled with the files of a commit.
pub(super) const CHECKOUT: Act = Act {
    hooks: &["post-checkout", "post-index-change", "reference-transaction"],
    filters: "smudge|process",
    merges: false,
};

/// A merge commit, and the files it brings.
pub(super) const MERGE: Act = Act {
    hooks: &[
        "pre-merge-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-merge",
        "post-index-change",
        "reference-transaction",
        "pre-auto-gc",
    ],
    filters: "clean|smudge|process",
    merges: true,
};

/// A commit that is there brought into a tree whose own it follows: no merge is made, and no commit.
pub(super) const FORWARD: Act = Act {
    hooks: &[
        "post-merge",
        "post-index-change",
        "reference-transaction",
        "pre-auto-gc",
    ],
    filters: "clean|smudge|process",
    merges: false,
};

/// The hooks that git runs for a merge commit it makes in a tree.
const COMMIT_HOOKS: [&str; 3] = ["pre-merge-commit", "prepare-commit-msg", "commit-msg"];

/// Those of [`COMMIT_HOOKS`] that the repository of `dir` has.
pub(super) fn commit_hooks(git: &Git, dir: &Path) -> Result<Vec<String>, Error> {
    let hooks = hooks_dir(git, dir)?;
    let found = COMMIT_HOOKS.iter().filter(|name| runs_as(&hooks, name));
    Ok(found.map(ToString::to_string).collect())
}

/// What git runs on this machine with `act` in `dir`, by its settings: its hooks, a monitor of the files, a filter but Git
/// LFS's, and a merge driver.
pub(super) fn runs_with(git: &Git, dir: &Path, act: &Act) -> Result<Vec<String>, Error> {
    let mut runs = Vec::new();
    let drivers = if act.merges { r"|merge\..*\.driver" } else { "" };
    let keys = format!(
        r"^(core\.fsmonitor|hook\..*\.command|filter\..*\.({}){drivers})$",
        act.filters
    );
    for (key, value) in settings(git, dir, &[], &keys)? {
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
    let hooks = hooks_dir(git, dir)?;
    let found = act.hooks.iter().filter(|name| runs_as(&hooks, name));
    runs.extend(found.map(ToString::to_string));
    Ok(runs)
}

/// The settings that git has in `dir` whose names fit the pattern `keys`, but those the read itself is given, which keep hooks
/// and monitors from it.
fn settings(git: &Git, dir: &Path, args: &[&str], keys: &str) -> Result<Vec<(String, String)>, Error> {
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
        if scope != "command" {
            let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
            found.push((key.to_string(), value.to_string()));
        }
    }
    Ok(found)
}

/// Where git looks for the hooks of `dir`, which may be a folder of the tree itself (`core.hooksPath`).
pub(super) fn hooks_dir(git: &Git, dir: &Path) -> Result<PathBuf, Error> {
    Ok(
        match settings(git, dir, &["--type=path"], r"^core\.hookspath$")?.pop() {
            Some((_, path)) if !path.is_empty() => dir.join(path),
            _ => {
                let common = git.read(dir, &["rev-parse", "--git-common-dir"])?;
                dir.join(common.trim_end_matches(['\n', '\r'])).join("hooks")
            }
        },
    )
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
