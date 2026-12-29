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

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{files_under, project_files};

/// A directory of the test's own, removed with it.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-walk-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(std::fs::canonicalize(dir).unwrap())
    }

    fn file(&self, path: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "<x/>").unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn names(root: &Path, files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .map(|file| file.strip_prefix(root).unwrap().display().to_string())
        .collect()
}

fn xml(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "xml")
}

/// The files of a tree in name order, a linked file of the tree among them, the skipped directories and a linked
/// directory not.
#[test]
fn a_walk_reads_the_files_of_its_own_tree_in_order() {
    let scratch = Scratch::new("tree");
    for file in ["b.xml", "a/two.xml", "a/one.xml", "a/note.txt", "target/built.xml"] {
        scratch.file(file);
    }
    symlink(scratch.0.join("a/one.xml"), scratch.0.join("linked.xml")).unwrap();
    symlink(scratch.0.join("a"), scratch.0.join("again")).unwrap();
    let found = files_under(&scratch.0, &|name| name != "target", &xml);
    assert_eq!(
        names(&scratch.0, &found),
        ["a/one.xml", "a/two.xml", "b.xml", "linked.xml"]
    );
    assert_eq!(files_under(&scratch.0.join("b.xml"), &|_| true, &xml).len(), 1);
    assert!(project_files(&[scratch.0.join("nothing")], &|_| true, &xml).is_err());
}

/// A component linked into its set is read by its name there, as the boot loads it, from the runtime, the set or a set
/// that is a link itself; one whose directory is in the same tree is read where it is.
#[test]
fn a_component_linked_in_its_set_is_read_as_the_boot_loads_it() {
    let scratch = Scratch::new("components");
    for file in [
        "checkouts/shop/component.xml",
        "checkouts/shop/service/Shop.xml",
        "runtime/components/base/core/component.xml",
        "runtime/components/addon/own/component.xml",
    ] {
        scratch.file(file);
    }
    let runtime = scratch.0.join("runtime");
    symlink(scratch.0.join("checkouts/shop"), runtime.join("components/addon/shop")).unwrap();
    symlink(
        runtime.join("components/base/core"),
        runtime.join("components/addon/core"),
    )
    .unwrap();
    symlink(scratch.0.join("checkouts"), runtime.join("components/test")).unwrap();
    let all = project_files(std::slice::from_ref(&runtime), &|_| true, &xml).unwrap();
    assert_eq!(
        names(&runtime, &all),
        [
            "components/addon/own/component.xml",
            "components/addon/shop/component.xml",
            "components/addon/shop/service/Shop.xml",
            "components/base/core/component.xml",
        ]
    );
    let addon = runtime.join("components/addon");
    let set = project_files(std::slice::from_ref(&addon), &|_| true, &xml).unwrap();
    assert_eq!(
        names(&addon, &set),
        [
            "core/component.xml",
            "own/component.xml",
            "shop/component.xml",
            "shop/service/Shop.xml",
        ]
    );
}
