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

use std::fs;
use std::path::{Path, PathBuf};

use super::*;

fn repo(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("moqui-checkpoint-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    git(&root, None, &["init", "-q", "-b", "main"]).unwrap();
    root
}

fn write(root: &Path, path: &str, text: &str) {
    fs::write(root.join(path), text).unwrap();
}

fn read(root: &Path, path: &str) -> Option<String> {
    fs::read_to_string(root.join(path)).ok()
}

#[test]
fn a_restore_brings_the_files_back_and_keeps_the_index() {
    let root = repo("restore");
    write(&root, ".gitignore", "build/\n");
    write(&root, "a.txt", "one\n");
    git(&root, None, &["add", "-A"]).unwrap();
    git(&root, None, &["commit", "-q", "-m", "base"]).unwrap();
    fs::create_dir_all(root.join("build")).unwrap();
    write(&root, "build/out", "ignored\n");
    assert!(is_repo(&root));

    let zero = ref_name("T1", 0);
    capture(&root, &zero).unwrap();
    write(&root, "a.txt", "two\n");
    write(&root, "b.txt", "new\n");
    let one = ref_name("T1", 1);
    let captured = capture(&root, &one).unwrap();
    assert!(exists(&root, &one));
    assert_eq!(captured.tree.len(), 40);
    assert_eq!(
        stat(&root, &zero, &one).unwrap(),
        Stat {
            files: 2,
            additions: 2,
            deletions: 1
        }
    );
    write(&root, "a.txt", "three\n");
    write(&root, "c.txt", "later\n");

    restore(&root, &one).unwrap();
    assert_eq!(read(&root, "a.txt").as_deref(), Some("two\n"));
    assert_eq!(read(&root, "b.txt").as_deref(), Some("new\n"));
    assert_eq!(read(&root, "c.txt"), None);

    restore(&root, &zero).unwrap();
    assert_eq!(read(&root, "a.txt").as_deref(), Some("one\n"));
    assert_eq!(read(&root, "b.txt"), None);
    // ignored files, the index and HEAD are the user's
    assert_eq!(read(&root, "build/out").as_deref(), Some("ignored\n"));
    assert_eq!(git(&root, None, &["diff", "--cached", "--name-only"]).unwrap(), "");
    assert_eq!(git(&root, None, &["status", "--porcelain"]).unwrap(), "");
}

#[test]
fn a_repository_without_commits_and_a_plain_directory() {
    let root = repo("empty");
    write(&root, "a.txt", "one\n");
    let zero = ref_name("T2", 0);
    capture(&root, &zero).unwrap();
    write(&root, "b.txt", "two\n");
    restore(&root, &zero).unwrap();
    assert_eq!(read(&root, "b.txt"), None);
    assert_eq!(read(&root, "a.txt").as_deref(), Some("one\n"));

    let plain = std::env::temp_dir().join(format!("moqui-checkpoint-plain-{}", std::process::id()));
    fs::create_dir_all(&plain).unwrap();
    assert!(!is_repo(&plain));
    assert!(!is_repo(&root.join("missing")));
}
