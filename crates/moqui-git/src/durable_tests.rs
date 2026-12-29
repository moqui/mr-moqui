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

//! What is forced onto the disk and in which order, as [`Watch`] sees it; the whole ways (a push, a fetch, a write, gc, a
//! fork) are in `server/disk_tests.rs`.

use super::*;

/// What was asked of the disk, or done that must come before or after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    /// The bytes of a file are forced.
    File,
    /// The names in a directory are forced.
    Names,
    /// Everything of the file system is forced, which only Linux has.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    All,
    /// Refs were moved, and are not forced yet.
    Refs,
    /// A file is about to be deleted by gc.
    Removed,
}

type Seen = Vec<(What, PathBuf)>;

static WATCHED: Mutex<Vec<(PathBuf, Seen)>> = Mutex::new(Vec::new());

pub(crate) fn note(what: What, path: &Path) {
    for (root, seen) in moqui_lib::sync::lock(&WATCHED).iter_mut() {
        if path.starts_with(&*root) {
            seen.push((what, path.to_path_buf()));
        }
    }
}

/// Notes what happens under a directory, from any thread, until it is dropped.
pub(crate) struct Watch(PathBuf);

impl Watch {
    pub(crate) fn of(root: &Path) -> Self {
        moqui_lib::sync::lock(&WATCHED).push((root.to_path_buf(), Vec::new()));
        Self(root.to_path_buf())
    }

    /// What was seen since the last call.
    pub(crate) fn seen(&self) -> Seen {
        moqui_lib::sync::lock(&WATCHED)
            .iter_mut()
            .find(|(root, _)| *root == self.0)
            .map(|(_, seen)| std::mem::take(seen))
            .unwrap_or_default()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        moqui_lib::sync::lock(&WATCHED).retain(|(root, _)| *root != self.0);
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-git-durable-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_file_is_forced_before_its_name_and_a_missing_one_is_none() {
    let root = scratch("order");
    let deep = root.join("refs").join("heads").join("a");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("b"), "x").unwrap();
    let watch = Watch::of(&root);
    files(&root, &[deep.join("b"), root.join("gone").join("c")]).unwrap();
    let names = |dir: &Path| (What::Names, dir.to_path_buf());
    assert_eq!(
        watch.seen(),
        [
            (What::File, deep.join("b")),
            (What::File, root.join("gone").join("c")),
            names(&deep),
            names(&root.join("refs").join("heads")),
            names(&root.join("refs")),
            names(&root.join("gone")),
            names(&root),
        ]
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn many_files_are_forced_at_once() {
    let root = scratch("many");
    let paths: Vec<PathBuf> = (0..=MANY).map(|number| root.join(number.to_string())).collect();
    for path in &paths {
        std::fs::write(path, "x").unwrap();
    }
    let watch = Watch::of(&root);
    files(&root, &paths).unwrap();
    assert_eq!(watch.seen(), [(What::All, root.clone())]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_file_is_replaced_whole() {
    let root = scratch("replace");
    let path = root.join("HEAD");
    std::fs::write(&path, "ref: refs/heads/a-long-name\n").unwrap();
    let watch = Watch::of(&root);
    replace(&path, b"ref: refs/heads/b\n").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "ref: refs/heads/b\n");
    assert_eq!(
        watch.seen(),
        [(What::File, root.join("HEAD.moqui-new")), (What::Names, root.clone())]
    );
    assert_eq!(
        std::fs::read_dir(&root).unwrap().count(),
        1,
        "nothing is left beside it"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// Objects written with no ref to follow them do not wait without end, and are forced once.
#[test]
fn objects_that_wait_are_forced_once() {
    let root = scratch("waiting");
    let id = |number: usize| {
        let mut bytes = [0u8; 20];
        bytes[..8].copy_from_slice(&number.to_be_bytes());
        ObjectId::from_bytes_or_panic(&bytes)
    };
    let watch = Watch::of(&root);
    written(&root, id(1)).unwrap();
    assert!(watch.seen().is_empty());
    objects(&root).unwrap();
    let hex = id(1).to_string();
    assert_eq!(
        watch.seen()[0],
        (What::File, root.join("objects").join(&hex[..2]).join(&hex[2..]))
    );
    objects(&root).unwrap();
    assert!(watch.seen().is_empty());
    for number in 0..=MOST_WAITING {
        written(&root, id(number)).unwrap();
    }
    assert!(!watch.seen().is_empty(), "more than wait");
    objects(&root).unwrap();
    assert!(watch.seen().is_empty());
    std::fs::remove_dir_all(&root).unwrap();
}
