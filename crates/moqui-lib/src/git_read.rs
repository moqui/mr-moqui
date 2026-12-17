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

//! A read-only `git` command kept from running anything a repository's config names: `status`, `show`, `diff`,
//! `ls-files`, `log`, `blame` and the like, which the dev tools run in repositories they did not make (an upstream
//! component, an agent's worktree, whose files nobody may have looked at). What runs is named by the config and chosen by the
//! tree's own `.gitattributes`, and often is a file of the tree itself:
//!
//! - A partial clone's missing object is fetched lazily from its promisor remote, whose URL the config gives
//!   (`ext::sh -c ...` runs a command). A read never fetches, so no transport is allowed it.
//! - `core.fsmonitor`, hooks and a signature's check (`log.showSignature`) are off.
//! - A filter (`filter.<name>.clean`, `.process`, `.smudge`), which `status`, `diff` and `blame` run on a file of the working
//!   tree, is emptied, but for Git LFS's own commands when `git-lfs` is a program outside the tree ([`is_lfs`]). So a file that
//!   such a filter changes is compared as it lies on the disk: `status` names one that was touched as modified though the
//!   filter would make it the committed text, and `diff` shows that difference.
//! - A merge driver (`merge.<name>.driver`), which `merge-tree` runs, refuses: the file is a conflict.
//! - An external diff and a textconv are off by the subcommand's options, and a submodule's working tree, which has a config of
//!   its own, is not looked into: `status` names one whose commit differs, not one with changed files.
//!
//! [`isolate`] drops the inherited repository variables too (`GIT_DIR` of a hook the process was started from). Not for fetch,
//! pull, push or clone, which reach a remote on purpose.

use std::collections::BTreeMap;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The transports git knows, each refused by name too, as a repository's `protocol.<name>.allow` outranks
/// `protocol.allow`.
const PROTOCOLS: [&str; 7] = ["ext", "fd", "file", "git", "ssh", "http", "https"];

/// The variables that would point git at another repository than the one it runs in.
const REPOSITORY_VARIABLES: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
];

/// The variables that hold what [`unrun`] sets a key to: a key may have a `=` in it, which `-c` would split it at.
const NOTHING: &str = "MOQUI_GIT_NOTHING";
const REFUSES: &str = "MOQUI_GIT_REFUSES";

/// The `-c` arguments of every read, to go before its subcommand: no fsmonitor, no hooks, no signature's check, no transport.
#[must_use]
pub fn read_config() -> Vec<String> {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut args = vec![
        "-c".to_string(),
        "core.fsmonitor=false".to_string(),
        "-c".to_string(),
        format!("core.hooksPath={null}"),
        "-c".to_string(),
        "log.showSignature=false".to_string(),
        "-c".to_string(),
        "status.submoduleSummary=false".to_string(),
        "-c".to_string(),
        "protocol.allow=never".to_string(),
    ];
    for protocol in PROTOCOLS {
        args.push("-c".to_string());
        args.push(format!("protocol.{protocol}.allow=never"));
    }
    args
}

/// Give `command`, a `git` that has at most `-c` options yet, the read `args` (its subcommand first) in `dir`, its current
/// directory: [`read_config`], what `dir`'s config names left unrun, and no lazy fetch (`GIT_NO_LAZY_FETCH`, git 2.44; the
/// refused transports hold for an older git). The inherited repository variables stay, for a read that runs as a git hook
/// (`moqui check` in a pre-commit, whose `GIT_INDEX_FILE` is the commit's). Variables the caller sets after it still apply.
///
/// # Errors
///
/// When the config cannot be read: the command is not run then.
pub fn harden(command: &mut Command, dir: &Path, args: &[&str]) -> Result<()> {
    command.args(read_config()).env("GIT_NO_LAZY_FETCH", "1");
    for (key, value) in unrun(command, dir)? {
        command.arg(format!("--config-env={key}={value}"));
    }
    command.env(NOTHING, "").env(REFUSES, "false");
    let (subcommand, rest) = args.split_first().map_or(("", args), |(first, rest)| (*first, rest));
    command.arg(subcommand).args(options(subcommand)).args(rest);
    command.current_dir(dir);
    Ok(())
}

/// [`harden`], and the inherited repository variables dropped: a read of the repository of `dir`, whatever repository
/// started this process.
///
/// # Errors
///
/// As [`harden`].
pub fn isolate(command: &mut Command, dir: &Path, args: &[&str]) -> Result<()> {
    for name in REPOSITORY_VARIABLES {
        command.env_remove(name);
    }
    harden(command, dir, args)
}

/// The filters of `dir`'s config that a read by `git` empties ([`harden`]): a path whose `filter` attribute names one is read
/// as it lies on the disk, so whether it differs from what is committed is not known.
///
/// # Errors
///
/// When the config cannot be read.
pub fn emptied_filters(git: &str, dir: &Path) -> Result<Vec<String>> {
    let keys = unrun(&Command::new(git), dir)?;
    let name = |key: &str| Some(key.strip_prefix("filter.")?.strip_suffix(".clean")?.to_string());
    Ok(keys.iter().filter_map(|(key, _)| name(key)).collect())
}

/// The options that keep `subcommand` from running an external diff or a textconv, and from a submodule's working tree.
fn options(subcommand: &str) -> &'static [&'static str] {
    match subcommand {
        "diff" | "diff-files" | "diff-index" => &[
            "--no-ext-diff",
            "--no-textconv",
            "--submodule=short",
            "--ignore-submodules=dirty",
        ],
        "log" | "show" | "diff-tree" => &["--no-ext-diff", "--no-textconv", "--submodule=short"],
        "blame" | "annotate" => &["--no-textconv"],
        "status" => &["--ignore-submodules=dirty"],
        _ => &[],
    }
}

/// The keys of `dir`'s config that name a program a read may run, each with the variable that holds what it is set to: each
/// filter but Git LFS's, and each merge driver.
fn unrun(command: &Command, dir: &Path) -> Result<Vec<(String, &'static str)>> {
    let mut config = Command::new(command.get_program());
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => config.env(name, value),
            None => config.env_remove(name),
        };
    }
    let named = r"^(filter\..*\.(clean|smudge|process)|merge\..*\.driver|lfs\.extension\..*)$";
    let out = config
        .args(["config", "-z", "--get-regexp", named])
        .current_dir(dir)
        // by bytes: a name that is no UTF-8 fits no pattern in another locale
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()?;
    // 1 is that none is set
    if !matches!(out.status.code(), Some(0 | 1)) {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(Error::other(format!("git config: {}", why.trim())));
    }
    let text = std::str::from_utf8(&out.stdout).map_err(|_| {
        Error::other("git config names a filter, a merge driver or its program by what is no UTF-8 text")
    })?;
    let mut filters: BTreeMap<&str, bool> = BTreeMap::new();
    let mut keys = Vec::new();
    // an extension of Git LFS is a program of the config's too
    let extended = text.split('\0').any(|entry| entry.starts_with("lfs.extension."));
    for entry in text.split('\0').filter(|entry| !entry.is_empty()) {
        let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
        if key.starts_with("merge.") {
            keys.push((key.to_string(), REFUSES));
        } else if let Some((filter, _)) = key.rsplit_once('.').filter(|_| key.starts_with("filter.")) {
            let own = !extended && is_lfs(key, value, dir);
            *filters.entry(filter).or_insert(true) &= own;
        }
    }
    for (filter, _) in filters.into_iter().filter(|(_, own)| !own) {
        for what in ["clean", "smudge", "process"] {
            keys.push((format!("{filter}.{what}"), NOTHING));
        }
        keys.push((format!("{filter}.required"), REFUSES));
    }
    Ok(keys)
}

/// Whether the config's `key` with `value` is a filter of Git LFS as `git lfs install` writes it, and git finds `git-lfs`
/// outside the tree that `dir` is in: a folder of `PATH` may be one of the tree, or relative to it.
#[must_use]
pub fn is_lfs(key: &str, value: &str, dir: &Path) -> bool {
    let written = matches!(
        (key, value),
        ("filter.lfs.clean", "git-lfs clean -- %f")
            | (
                "filter.lfs.smudge",
                "git-lfs smudge -- %f" | "git-lfs smudge --skip -- %f"
            )
            | (
                "filter.lfs.process",
                "git-lfs filter-process" | "git-lfs filter-process --skip"
            )
    );
    written && std::env::var_os("PATH").is_some_and(|path| outside(std::env::split_paths(&path), dir))
}

/// Whether the first `git-lfs` of the folders `path` is outside the tree of `dir`, with no relative folder before it.
fn outside(path: impl Iterator<Item = PathBuf>, dir: &Path) -> bool {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let dir = real(dir);
    let top = dir.ancestors().find(|at| at.join(".git").exists()).unwrap_or(&dir);
    for folder in path {
        if !folder.is_absolute() {
            return false;
        }
        let program = folder.join(if cfg!(windows) { "git-lfs.exe" } else { "git-lfs" });
        if program.is_file() {
            return !real(&folder).starts_with(top) && !real(&program).starts_with(top);
        }
    }
    false
}

#[cfg(test)]
#[path = "git_read_tests.rs"]
mod tests;
