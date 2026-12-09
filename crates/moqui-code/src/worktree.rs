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

//! Worktree work roots, the PoC subset (plans 11-PoC section 4.2, agent-code 02 section 1.1 and the
//! `worktreesDirectory` setting): a thread made with `workspaceStrategy {type: "worktree"}` works in its own
//! `git worktree` of the project root.
//!
//! | Rule | Why |
//! |---|---|
//! | The worktree is `<worktreesDirectory>/<project-slug>/<branch-slug>` | As T3; the agent-code 14 rule that every work root is under the worktrees directory |
//! | `worktreesDirectory` empty: `<runtime>/agent-code/worktrees` | The plan's `<agent-code@home>/worktrees`; the runtime directory is the home of this component |
//! | `thread.create` checks the branch and the base ref and writes the `AgentWorkRoot` row | A bad name fails the command, not the first turn |
//! | The first run makes the worktree ([`ensure`]); a later run finds it | The command stays fast; a message sent right after the create still works |
//! | The default branch is `agent/<8 hex>` | T3's `t3/<8 hex>` with this product's prefix |

use std::path::{Path, PathBuf};

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;

use crate::checkpoint::{git, is_repo};

/// The default branch prefix of a new worktree.
pub const BRANCH_PREFIX: &str = "agent";

/// The directory that holds the worktrees: the `worktreesDirectory` setting, else `<runtime>/agent-code/worktrees`.
#[must_use]
pub fn directory(facade: &EntityFacade) -> PathBuf {
    let setting = crate::settings::server_value(facade, "worktreesDirectory");
    match setting.as_str().map(str::trim).filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => runtime_dir().join("agent-code").join("worktrees"),
    }
}

fn runtime_dir() -> PathBuf {
    moqui_core::context::ExecutionContext::with_current(|ec| ec.factory().runtime_dir().to_path_buf())
        .unwrap_or_else(std::env::temp_dir)
}

/// A name as one lowercase path segment: letters, digits, `-` and `_`; at most 64 characters; never empty.
#[must_use]
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_matches('-').chars().take(64).collect();
    if out.is_empty() {
        "x".into()
    } else {
        out
    }
}

/// The default branch of the thread `thread_id`: `agent/` and 8 hex characters of a hash of the id.
#[must_use]
pub fn default_branch(thread_id: &str) -> String {
    // FNV-1a: stable across builds, unlike the std hasher
    let mut hash: u32 = 0x811c_9dc5;
    for byte in thread_id.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("{BRANCH_PREFIX}/{hash:08x}")
}

/// Whether `branch` is a valid branch name (`git check-ref-format --branch`).
#[must_use]
pub fn valid_branch(root: &Path, branch: &str) -> bool {
    !branch.starts_with('-') && git(root, None, &["check-ref-format", "--branch", branch]).is_ok()
}

/// The commit of `base_ref` in the repository at `root`.
///
/// # Errors
///
/// When `base_ref` names no commit.
pub fn resolve(root: &Path, base_ref: &str) -> Result<String, Error> {
    if base_ref.starts_with('-') {
        return Err(Error::new(format!("{base_ref} is not a ref")));
    }
    git(
        root,
        None,
        &["rev-parse", "--verify", "--quiet", &format!("{base_ref}^{{commit}}")],
    )
    .map_err(|_| Error::new(format!("{base_ref} names no commit in {}", root.display())))
}

/// The worktree location of `branch` of the project root `root`, under `dir`.
#[must_use]
pub fn location(dir: &Path, root: &Path, branch: &str) -> PathBuf {
    let project = root
        .file_name()
        .map_or_else(|| "project".into(), |name| name.to_string_lossy().to_string());
    dir.join(slug(&project)).join(slug(branch))
}

/// Make the worktree at `location` on `branch` from `base_ref`, unless it is there. A branch that exists is checked
/// out; a new one starts at `base_ref`.
///
/// # Errors
///
/// When `git worktree add` fails, or `location` is there but not a Git work tree.
pub fn ensure(root: &Path, location: &Path, branch: &str, base_ref: &str) -> Result<(), Error> {
    if location.exists() {
        if is_repo(location) {
            return Ok(());
        }
        return Err(Error::new(format!(
            "{} is there and is not a Git work tree",
            location.display()
        )));
    }
    if let Some(parent) = location.parent() {
        std::fs::create_dir_all(parent).map_err(|err| Error::new(format!("create {}: {err}", parent.display())))?;
    }
    let path = location.to_string_lossy().to_string();
    let exists = git(
        root,
        None,
        &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")],
    )
    .is_ok();
    if exists {
        git(root, None, &["worktree", "add", "--", &path, branch])?;
    } else {
        git(root, None, &["worktree", "add", "-b", branch, "--", &path, base_ref])?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "worktree_tests.rs"]
mod tests;
