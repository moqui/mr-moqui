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
use super::tree::{self, Checkout, Entry, Made, Swap, TreeCopy};
use crate::git::Git;
use crate::workspace::Context;

/// Where a path of a run's tree is from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Origin {
    /// The top of its repository: the session's worktree, where it has one, or the main tree.
    pub top: PathBuf,
    /// The path in it, with `/`.
    pub relative: String,
    pub in_worktree: bool,
}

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

/// A spec file of a tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SpecText {
    /// Its path in its component: `test/Order.spec.js`.
    pub path: String,
    /// The SHA-256 of its text, as the server put it there.
    pub hash: String,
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
        let has = |path: &str| self.dir.join(path).is_file();
        let paths = self.files.iter().map(|file| file.path.as_str());
        paths.filter(|path| is_built(path, &has)).collect()
    }
}

/// How many of the files that a `moqui` is built from are not what the server's was built from, as far as that is seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Unbuilt {
    /// In the session's worktrees, what they change.
    pub changed: usize,
    /// In the main trees, what is later than the server's `moqui`.
    pub later: usize,
}

impl Unbuilt {
    /// What worktrees change, with nothing known of the main trees.
    pub(crate) fn in_worktrees(changed: &[Changed]) -> Self {
        Self {
            changed: changed.iter().map(|one| one.built().len()).sum(),
            later: 0,
        }
    }

    pub(crate) fn any(self) -> bool {
        self.changed + self.later > 0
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

    /// The tree that a run for `component` is given, with nothing copied: its hash, which a kept run says it tested, and what it
    /// is made of.
    ///
    /// # Errors
    ///
    /// When the tree cannot be made out.
    pub(crate) fn look_for(&self, git: &Git, component: &str, max_bytes: u64) -> Result<(String, Made), String> {
        let (tree, made) = self.look(git, component, max_bytes)?;
        Ok((self.spec_hash(&tree, component), made))
    }

    /// The hash of [`Self::look_for`], for a page that shows whether the tree is another now: a file that is as it was when a
    /// page last read it is not read again.
    ///
    /// # Errors
    ///
    /// When the tree cannot be made out.
    pub(crate) fn hash_shown(&self, git: &Git, component: &str, max_bytes: u64) -> Result<String, String> {
        let mut tree = TreeCopy::unwritten(max_bytes, "agent-run-disk-mb").recalling();
        self.fill(&mut tree, git, Some(component))?;
        Ok(self.spec_hash(&tree, component))
    }

    /// The tree that a run for `component` is given, with nothing copied: what is where, and what it is made of.
    ///
    /// # Errors
    ///
    /// When the tree cannot be made out.
    pub(crate) fn look(&self, git: &Git, component: &str, max_bytes: u64) -> Result<(TreeCopy, Made), String> {
        let mut tree = TreeCopy::unwritten(max_bytes, "agent-run-disk-mb");
        let made = self.fill(&mut tree, git, Some(component))?;
        Ok((tree, made))
    }

    /// [`moqui_hash`] of the whole tree as it is now, with nothing copied.
    ///
    /// # Errors
    ///
    /// When the tree cannot be made out.
    pub(crate) fn moqui_hash(&self, git: &Git, max_bytes: u64) -> Result<String, String> {
        let mut tree = TreeCopy::unwritten(max_bytes, "agent-run-disk-mb");
        self.fill(&mut tree, git, None)?;
        Ok(moqui_hash(&tree))
    }

    /// What the `moqui` of the server, built at `server`, does not have of the tree `made` as it was filled: before its files
    /// are given other times. Those that a worktree does not change are as old as the main tree's, as its own times are those
    /// of its making: what has landed since the server was built is later, in a new worktree too.
    pub(crate) fn unbuilt(&self, made: &Made, tree: &TreeCopy, server: Option<std::time::SystemTime>) -> Unbuilt {
        let changed = self.changed(made).unwrap_or_default();
        let is_changed = |origin: &Origin| {
            let mut here = changed.iter().filter(|one| one.dir == origin.top);
            here.any(|one| one.files.iter().any(|file| file.path == origin.relative))
        };
        let time_of = |path: &str, modified: Option<std::time::SystemTime>| {
            let Some(origin) = self.origin(made, path).filter(|origin| origin.in_worktree) else {
                return modified;
            };
            let swaps = self.worktrees.iter().map(|worktree| &worktree.swap);
            let main = swaps
                .filter(|swap| swap.worktree == origin.top)
                .map(|swap| &swap.main)
                .next()?;
            if is_changed(&origin) {
                return None;
            }
            std::fs::metadata(main.join(&origin.relative)).ok()?.modified().ok()
        };
        let later = server.map_or(0, |server| {
            let built = tree.files_where(|path| is_built(path, &|other| tree.has(other)));
            let times = built.into_iter().filter_map(|(path, modified)| time_of(path, modified));
            times.filter(|time| *time > server).count()
        });
        Unbuilt {
            later,
            ..Unbuilt::in_worktrees(&changed)
        }
    }

    /// The session's worktree of the main tree `main`, when it has one.
    pub(crate) fn worktree_of(&self, main: &Path) -> Option<&Path> {
        let found = self.worktrees.iter().find(|worktree| worktree.swap.main == main);
        found.map(|worktree| worktree.swap.worktree.as_path())
    }

    /// The top of the main tree that the folder `folder` of a run's tree is of: the innermost component's repository it is in,
    /// or the framework's.
    pub(crate) fn repository_of(&self, folder: &str) -> PathBuf {
        let held = self.checkout.loaded.iter().filter_map(|component| {
            let place = self.checkout.place(component);
            let inside = folder.strip_prefix(&place)?;
            (inside.is_empty() || inside.starts_with('/')).then_some((place.len(), component))
        });
        held.max_by_key(|(length, _)| *length)
            .and_then(|(_, component)| crate::roots::git_top(&component.dir))
            .unwrap_or_else(|| self.checkout.top.clone())
    }

    /// Whether the session has a worktree of any root.
    pub(crate) fn has_worktrees(&self) -> bool {
        !self.worktrees.is_empty()
    }

    /// The folder in a tree of the loaded component `name`, or of the repository `top` (a main tree's): "" for the framework's.
    pub(crate) fn folder_of(&self, name: &str, top: Option<&Path>) -> Option<String> {
        self.checkout.place_of(name).or_else(|| {
            let top = top?;
            if let Ok(inside) = top.strip_prefix(&self.checkout.top) {
                return Some(inside.to_string_lossy().replace('\\', "/"));
            }
            let mut loaded = self.checkout.loaded.iter();
            loaded
                .find(|component| component.dir.starts_with(top))
                .map(|component| self.checkout.place(component))
        })
    }

    /// Where `path` of a tree `made` is from: the component's repository it is in, the innermost, else the framework's. `None`
    /// for one in a component that no repository holds.
    pub(crate) fn origin(&self, made: &Made, path: &str) -> Option<Origin> {
        let components = self
            .checkout
            .loaded
            .iter()
            .filter(|one| made.components.contains(&one.name));
        let held = components
            .filter_map(|component| {
                let place = self.checkout.place(component);
                let rest = path.strip_prefix(&place)?.strip_prefix('/')?;
                Some((place.len(), component, rest))
            })
            .max_by_key(|(length, _, _)| *length);
        let (top, relative) = match held {
            Some((_, component, rest)) => {
                let dir = tree::swapped(&component.dir, &self.swaps());
                let top = crate::roots::git_top(&dir)?;
                let inside = dir.strip_prefix(&top).ok()?.to_string_lossy().replace('\\', "/");
                let relative = if inside.is_empty() {
                    rest.to_string()
                } else {
                    format!("{inside}/{rest}")
                };
                (top, relative)
            }
            None => (tree::swapped(&self.checkout.top, &self.swaps()), path.to_string()),
        };
        Some(Origin {
            in_worktree: self.worktrees.iter().any(|worktree| worktree.swap.worktree == top),
            top,
            relative,
        })
    }

    /// What each of the session's worktrees changes, with no tree made: at most `max_bytes` of files are looked through.
    ///
    /// # Errors
    ///
    /// When git did not say, or there is more.
    pub(crate) fn worktree_changes(&self, git: &Git, max_bytes: u64) -> Result<Vec<Changed>, String> {
        let mut made = Made::default();
        for worktree in &self.worktrees {
            made.worktrees
                .push(tree::look(git, &self.swaps(), &worktree.swap.worktree, max_bytes)?);
        }
        self.changed(&made)
    }

    /// The hash of the tree `tree` as a run of the specs of `component` was given it ([`super::tree::TreeCopy::spec_hash`]).
    pub(crate) fn spec_hash(&self, tree: &super::tree::TreeCopy, component: &str) -> String {
        tree.spec_hash(&self.checkout.place_of(component).unwrap_or_default())
    }

    /// The spec files of `component` in the tree `tree`.
    pub(crate) fn specs_in(&self, tree: &TreeCopy, component: &str) -> Vec<SpecText> {
        let Some(place) = self.checkout.place_of(component) else {
            return Vec::new();
        };
        let in_component = |path: &str| {
            let path = path.strip_prefix(&place)?.strip_prefix('/')?;
            (path.starts_with("test/") && path.ends_with(".spec.js")).then(|| path.to_string())
        };
        let each = tree.entries().iter().filter_map(|(path, entry)| match entry {
            Entry::File { sha256, .. } => Some(SpecText {
                path: in_component(path)?,
                hash: sha256.iter().map(|byte| format!("{byte:02x}")).collect(),
            }),
            Entry::Link(_) => None,
        });
        each.collect()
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
    "runtime/components/base/agent-code/data/AgentCodeLimitData.xml",
    "runtime/components/base/agent-code/service/org/moqui/code/settings-schema.json",
    "runtime/components/base/webroot/screen/webroot/js/WebrootAssistCover.js",
    "podman/chromium-seccomp.json",
];

/// Whether a `moqui` is built from the file `path` of a tree, which `has` says the files of: a crate of the framework, a Cargo
/// file, what is in the `src` beside one, as a component's is, or one of [`BUILT_IN`].
pub(super) fn is_built(path: &str, has: &dyn Fn(&str) -> bool) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.starts_with("crates/")
        || path.ends_with(".rs")
        || path == ".cargo/config.toml"
        || matches!(name, "Cargo.toml" | "Cargo.lock" | "rust-toolchain.toml")
        || BUILT_IN
            .iter()
            .any(|built| path == *built || (built.ends_with('/') && path.starts_with(built)))
        || Path::new(path)
            .ancestors()
            .filter(|dir| dir.ends_with("src"))
            .filter_map(Path::parent)
            .any(|beside| has(&beside.join("Cargo.toml").to_string_lossy().replace('\\', "/")))
}

/// What tells the `moqui` of a whole tree from another tree's: the hash of the files it is built from. A run of another
/// component's specs has the same one, whatever its scripts and screens are.
pub(crate) fn moqui_hash(tree: &TreeCopy) -> String {
    tree.hash_where(|path| is_built(path, &|other| tree.has(other)))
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
pub(crate) mod tests;
