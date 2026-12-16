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

//! The tree of an agent's session: the checkout this server runs from with the session's worktrees in place of their main
//! trees ([`Session`]), and what a worktree has that its main tree does not ([`Changed`]).

use std::path::{Path, PathBuf};

use super::tree::{self, Checkout, Made, Swap, TreeCopy};
use crate::git::Git;
use crate::workspace::Context;

/// What a session's run works on.
pub(crate) struct Session {
    checkout: Checkout,
    worktrees: Vec<Worktree>,
}

struct Worktree {
    /// `worktree of mr-mantle`.
    label: String,
    swap: Swap,
}

/// What a worktree changes: the files that differ from where it left its main tree, committed on its branch or not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Changed {
    /// `worktree of mr-mantle`.
    pub label: String,
    /// Relative to the worktree, with `/`, in order.
    pub files: Vec<String>,
    /// Those of them that a `moqui` is built from.
    pub built: Vec<String>,
}

impl Session {
    /// The checkout of `context`, with the worktrees its session has (`redirect`).
    ///
    /// # Errors
    ///
    /// When the server does not run from a checkout, or a worktree of the session is not found: the main tree's files are
    /// never run in its place.
    pub(crate) fn of(context: &Context) -> Result<Self, String> {
        let root = |id: &str| context.root(id).map_err(|err| err.to_string());
        Ok(Self {
            checkout: Checkout::of(context.factory.framework_component_dir(), &context.factory.components())?,
            worktrees: context
                .redirect
                .iter()
                .map(|(main, worktree)| {
                    let main = root(main)?;
                    Ok(Worktree {
                        label: format!("worktree of {}", main.label),
                        swap: Swap {
                            main: main.path.clone(),
                            worktree: root(worktree)?.path.clone(),
                        },
                    })
                })
                .collect::<Result<_, String>>()?,
        })
    }

    fn swaps(&self) -> Vec<Swap> {
        self.worktrees.iter().map(|worktree| worktree.swap.clone()).collect()
    }

    /// [`tree::fill`] for a run for `component`.
    ///
    /// # Errors
    ///
    /// As it says.
    pub(crate) fn fill(&self, copy: &mut TreeCopy, git: &Git, component: Option<&str>) -> Result<Made, String> {
        tree::fill(copy, git, &self.checkout, component, &self.swaps())
    }

    /// The directory of a loaded component as the session has it: in its worktree, or its main tree.
    pub(crate) fn component_dir(&self, name: &str) -> Option<PathBuf> {
        let component = self.checkout.loaded.iter().find(|component| component.name == name)?;
        Some(tree::swapped(&component.dir, &self.swaps()))
    }

    /// Whether `component` runs as its main tree has it though the session has a worktree: it is in a repository of its own
    /// that the session has none of, as an add-on is beside a worktree of the framework.
    pub(crate) fn is_main_copy(&self, component: &str) -> bool {
        let found = self.checkout.loaded.iter().find(|loaded| loaded.name == component);
        !self.worktrees.is_empty()
            && found.is_some_and(|found| self.component_dir(component).as_ref() == Some(&found.dir))
    }

    /// What each of the worktrees in a tree `made` changes; one that changes nothing is named too.
    ///
    /// # Errors
    ///
    /// When git does not say.
    pub(crate) fn changed(&self, git: &Git, made: &Made) -> Result<Vec<Changed>, String> {
        let there = |worktree: &&Worktree| {
            let is = |(dir, _): &(PathBuf, String)| dir.starts_with(&worktree.swap.worktree);
            made.worktrees.iter().any(is)
        };
        self.worktrees
            .iter()
            .filter(there)
            .map(|worktree| {
                let files = changed_files(git, &worktree.swap)
                    .map_err(|err| format!("what {} changes is not known: {err}", worktree.label))?;
                Ok(Changed {
                    label: worktree.label.clone(),
                    built: files
                        .iter()
                        .filter(|path| is_built(&worktree.swap.worktree, path))
                        .cloned()
                        .collect(),
                    files,
                })
            })
            .collect()
    }
}

/// The files of a worktree that are not as in the commit where it left its main tree: changed since, in a commit of its
/// own or in none, new, or gone.
fn changed_files(git: &Git, swap: &Swap) -> Result<Vec<String>, moqui_lib::error::Error> {
    let head = git.read(&swap.main, &["rev-parse", "HEAD"])?;
    let base = git.read(&swap.worktree, &["merge-base", "HEAD", head.trim()])?;
    let known = git.read(
        &swap.worktree,
        &["diff", "--name-only", "--no-renames", "-z", base.trim(), "--"],
    )?;
    let new = git.read(&swap.worktree, &["ls-files", "-z", "--others", "--exclude-standard"])?;
    let mut files: Vec<String> = known
        .split('\0')
        .chain(new.split('\0'))
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

/// Whether a `moqui` is built from the file `path` of `worktree`: a crate of the framework, a Cargo file, or what is in the
/// `src` beside one, as a component's is.
fn is_built(worktree: &Path, path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.starts_with("crates/")
        || path.ends_with(".rs")
        || matches!(name, "Cargo.toml" | "Cargo.lock" | "rust-toolchain.toml")
        || Path::new(path)
            .ancestors()
            .filter(|dir| dir.ends_with("src"))
            .filter_map(Path::parent)
            .any(|beside| worktree.join(beside).join("Cargo.toml").is_file())
}

/// Where a run's tree is from, in a few words: `worktree of mr-mantle, 3 files changed`.
pub(crate) fn told(changed: &[Changed]) -> String {
    if changed.is_empty() {
        return "the main tree".to_string();
    }
    let one = |changed: &Changed| match changed.files.len() {
        0 => format!("{}, no file changed", changed.label),
        1 => format!("{}, 1 file changed", changed.label),
        many => format!("{}, {many} files changed", changed.label),
    };
    changed.iter().map(one).collect::<Vec<_>>().join("; ")
}

#[cfg(all(test, unix))]
#[path = "session_tests.rs"]
mod tests;
