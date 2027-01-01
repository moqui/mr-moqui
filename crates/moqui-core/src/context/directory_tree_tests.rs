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

use std::path::PathBuf;

use super::{tree_of, Limits, Past};
use crate::resource::source::ByteSource as _;

const WIDE: Limits = Limits {
    entries: 100,
    depth: 5,
    bytes: 1000,
};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-directory-tree-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("tree/b/deep/er")).unwrap();
    std::fs::create_dir_all(dir.join("tree/none")).unwrap();
    std::fs::create_dir_all(dir.join("tree/.git")).unwrap();
    for (path, text) in [
        ("a 100%.txt", "a"),
        ("b/c#.txt", "cc"),
        ("b/deep/er/d.txt", "ddd"),
        (".env", "KEY"),
    ] {
        std::fs::write(dir.join("tree").join(path), text).unwrap();
    }
    std::fs::write(dir.join("outside.txt"), "outside").unwrap();
    dir
}

#[test]
fn a_tree_has_its_files_and_empty_folders_and_hidden_ones_only_when_asked() {
    let dir = scratch("files");
    let tree = tree_of(&dir.join("tree"), false, WIDE).unwrap();
    let files: Vec<_> = tree
        .files
        .iter()
        .map(|(path, file)| (path.as_str(), file.len()))
        .collect();
    assert_eq!(files, [("a 100%.txt", 1), ("b/c#.txt", 2), ("b/deep/er/d.txt", 3)]);
    assert_eq!(tree.empty_folders, ["none"]);
    assert_eq!(
        tree.left_out,
        [
            (".env".to_string(), "a hidden name"),
            (".git".to_string(), "a hidden name")
        ]
    );
    assert_eq!((tree.left_out_count, tree.bytes), (2, 6));
    let all = tree_of(&dir.join("tree"), true, WIDE).unwrap();
    assert_eq!(
        (all.files.len(), all.empty_folders.len(), all.left_out_count),
        (4, 2, 0)
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_tree_past_a_limit_is_not_read() {
    let dir = scratch("limits");
    for (limits, past) in [
        (Limits { entries: 4, ..WIDE }, Past::Entries),
        (Limits { depth: 2, ..WIDE }, Past::Depth),
        (Limits { bytes: 5, ..WIDE }, Past::Bytes),
    ] {
        assert_eq!(tree_of(&dir.join("tree"), false, limits).err(), Some(past));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn a_link_is_not_followed() {
    let dir = scratch("links");
    std::os::unix::fs::symlink(dir.join("outside.txt"), dir.join("tree/file")).unwrap();
    std::os::unix::fs::symlink(&dir, dir.join("tree/folder")).unwrap();
    let tree = tree_of(&dir.join("tree"), false, WIDE).unwrap();
    assert_eq!(tree.files.len(), 3);
    let links: Vec<_> = tree
        .left_out
        .iter()
        .filter(|(_, reason)| reason.contains("link"))
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(links, ["file", "folder"]);
    std::fs::remove_dir_all(&dir).unwrap();
}
