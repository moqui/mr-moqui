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

use super::base::{ChangedFile, InTree};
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

/// What a worktree changes: the files that differ from the commit where it left its main tree, committed on its branch or
/// not ([`super::base`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Changed {
    /// `worktree of mr-mantle`.
    pub label: String,
    /// The directory the files are relative to.
    pub dir: PathBuf,
    pub files: Vec<ChangedFile>,
}

impl Changed {
    /// Those of its files that a `moqui` is built from, by their paths in the repository.
    pub(crate) fn built(&self) -> Vec<&str> {
        let paths = self.files.iter().map(|file| file.path.as_str());
        paths.filter(|path| is_built(&self.dir, path)).collect()
    }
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
    /// When git did not say.
    pub(crate) fn changed(&self, made: &Made) -> Result<Vec<Changed>, String> {
        let one = |there: &InTree| {
            let is = |worktree: &&Worktree| there.dir.starts_with(&worktree.swap.worktree);
            let label = self
                .worktrees
                .iter()
                .find(is)
                .map_or("the worktree", |found| &found.label);
            Ok(Changed {
                label: label.to_string(),
                dir: there.dir.clone(),
                files: there
                    .changed
                    .clone()
                    .map_err(|err| format!("what {label} changes is not known: {err}"))?,
            })
        };
        made.worktrees.iter().map(one).collect()
    }
}

/// What a `moqui` has built into it from beside the crates, whatever is on the disk (`include_str!`): paths of the
/// framework's repository, a folder with a `/` at its end.
const BUILT_IN: &[&str] = &[
    "runtime/components/base/framework/template/",
    "runtime/components/base/framework/conf/MoquiDefaultConf.xml",
    "runtime/components/base/agent-code/service/org/moqui/code/settings-schema.json",
    "runtime/components/base/webroot/screen/webroot/js/WebrootAssistCover.js",
    "podman/chromium-seccomp.json",
];

/// Whether a `moqui` is built from the file `path` of `worktree`: a crate of the framework, a Cargo file, what is in the
/// `src` beside one, as a component's is, or one of [`BUILT_IN`].
fn is_built(worktree: &Path, path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.starts_with("crates/")
        || path.ends_with(".rs")
        || matches!(name, "Cargo.toml" | "Cargo.lock" | "rust-toolchain.toml")
        || BUILT_IN
            .iter()
            .any(|built| path == *built || (built.ends_with('/') && path.starts_with(built)))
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
