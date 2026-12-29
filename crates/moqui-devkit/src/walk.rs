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

//! The walk of a project's directories that the artifact index, `moqui check` and the lints share, so one rule says which
//! links it goes through. What is read is the tree's own: a link to a directory is not followed, so a loop cannot hold the
//! walk up, and one to a file only when that is in the tree too.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use moqui_lib::error::Error;

/// The name of the directory that holds the component sets.
const COMPONENTS: &str = "components";

/// The files under `root` that `takes` accepts, each directory's in name order; `enters` says by its name whether a
/// directory below `root` is gone into. A `root` that is a file is that file. A directory that cannot be read has none.
#[must_use]
pub fn files_under(root: &Path, enters: &dyn Fn(&str) -> bool, takes: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    walk(std::slice::from_ref(&root.to_path_buf()), enters, takes, false).unwrap_or_default()
}

/// [`files_under`] for each of `roots`, which may hold components, a set of them or the whole runtime. A component whose
/// directory is a link in its set (`components/addon/<name>`), and those of a set that is one, are gone into as the boot
/// loads them: once, by a directory with a `component.xml`, whose own tree is then the one its links must stay in.
///
/// # Errors
///
/// Returns an error when one of the roots cannot be read.
pub fn project_files(
    roots: &[PathBuf],
    enters: &dyn Fn(&str) -> bool,
    takes: &dyn Fn(&Path) -> bool,
) -> Result<Vec<PathBuf>, Error> {
    walk(roots, enters, takes, true)
}

fn walk(
    roots: &[PathBuf],
    enters: &dyn Fn(&str) -> bool,
    takes: &dyn Fn(&Path) -> bool,
    linked: bool,
) -> Result<Vec<PathBuf>, Error> {
    let unread = |root: &Path, err: std::io::Error| Error::new(format!("{}: {err}", root.display()));
    let mut real = Vec::new();
    for root in roots {
        real.push(std::fs::canonicalize(root).map_err(|err| unread(root, err))?);
    }
    let mut walk = Walk {
        enters,
        takes,
        linked,
        roots: real.clone(),
        followed: BTreeSet::new(),
        found: Vec::new(),
    };
    for (root, real) in roots.iter().zip(&real) {
        if real.is_file() {
            if takes(root) {
                walk.found.push(root.clone());
            }
            continue;
        }
        std::fs::read_dir(root).map_err(|err| unread(root, err))?;
        walk.directory(real, real, root);
    }
    Ok(walk.found)
}

struct Walk<'a> {
    enters: &'a dyn Fn(&str) -> bool,
    takes: &'a dyn Fn(&Path) -> bool,
    /// Whether linked components are gone into.
    linked: bool,
    /// The real paths of the roots.
    roots: Vec<PathBuf>,
    /// The real paths of the linked components gone into.
    followed: BTreeSet<PathBuf>,
    found: Vec<PathBuf>,
}

impl Walk<'_> {
    /// The directory `shown`, whose real path is `at`, of the tree at the real path `tree`.
    fn directory(&mut self, tree: &Path, at: &Path, shown: &Path) {
        for (name, kind) in entries(shown) {
            let path = shown.join(&name);
            let text = name.to_string_lossy();
            if kind.is_dir() {
                if (self.enters)(&text) {
                    self.directory(tree, &at.join(&name), &path);
                }
            } else if kind.is_symlink() {
                self.link(tree, at, shown, &path, &text);
            } else if kind.is_file() && (self.takes)(&path) {
                self.found.push(path);
            }
        }
    }

    fn link(&mut self, tree: &Path, at: &Path, shown: &Path, path: &Path, name: &str) {
        let Ok(target) = std::fs::canonicalize(path) else {
            return;
        };
        if !target.is_dir() {
            if target.starts_with(tree) && target.is_file() && (self.takes)(path) {
                self.found.push(path.to_path_buf());
            }
            return;
        }
        if !self.linked || !(self.enters)(name) {
            return;
        }
        let holds_sets = |dir: &Path| dir.file_name().is_some_and(|name| name == COMPONENTS);
        if holds_sets(at) || holds_sets(shown) {
            for (name, _) in entries(path) {
                if (self.enters)(&name.to_string_lossy()) {
                    self.component(&path.join(&name));
                }
            }
        } else if at.parent().is_some_and(holds_sets) || shown.parent().is_some_and(holds_sets) {
            self.component(path);
        }
    }

    /// The component at `path`, unless it is read where it is: under one of the roots, or by another link.
    fn component(&mut self, path: &Path) {
        let Ok(real) = std::fs::canonicalize(path) else {
            return;
        };
        if real.join("component.xml").is_file()
            && !self.roots.iter().any(|root| real.starts_with(root))
            && self.followed.insert(real.clone())
        {
            self.directory(&real, &real, path);
        }
    }
}

/// The names in `dir` and what each is, a link as a link, in name order.
fn entries(dir: &Path) -> Vec<(std::ffi::OsString, std::fs::FileType)> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Some((entry.file_name(), entry.file_type().ok()?)))
        .collect();
    found.sort_by(|one, other| one.0.cmp(&other.0));
    found
}

#[cfg(all(test, unix))]
#[path = "walk_tests.rs"]
mod tests;
