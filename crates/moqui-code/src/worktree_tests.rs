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

use super::*;

fn repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agent-code-worktree-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, None, &["init", "-q", "-b", "main"]).unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    git(&dir, None, &["add", "-A"]).unwrap();
    git(&dir, None, &["commit", "-q", "-m", "one"]).unwrap();
    dir
}

#[test]
fn slug_and_branch() {
    assert_eq!(slug("My Project/x"), "my-project-x");
    assert_eq!(slug("agent/1a2b3c4d"), "agent-1a2b3c4d");
    assert_eq!(slug("///"), "x");
    let branch = default_branch("t-1");
    assert!(branch.starts_with("agent/") && branch.len() == 14, "{branch}");
    assert_eq!(branch, default_branch("t-1"));
    assert_ne!(branch, default_branch("t-2"));
}

#[test]
fn ensure_makes_and_finds_the_worktree() {
    let root = repo("ensure");
    assert!(valid_branch(&root, "agent/abc"));
    assert!(!valid_branch(&root, "bad..name"));
    assert!(!valid_branch(&root, "-x"));
    assert!(resolve(&root, "HEAD").is_ok());
    assert!(resolve(&root, "nope").is_err());
    let dir = root.with_extension("trees");
    let at = location(&dir, &root, "agent/abc");
    assert!(at.ends_with("agent-abc"));
    ensure(&root, &at, "agent/abc", "HEAD").unwrap();
    assert_eq!(std::fs::read_to_string(at.join("a.txt")).unwrap(), "a\n");
    assert!(is_repo(&at));
    // the second call finds it
    ensure(&root, &at, "agent/abc", "HEAD").unwrap();
    // a branch that exists is checked out in a new place
    git(&root, None, &["worktree", "remove", "--force", &at.to_string_lossy()]).unwrap();
    ensure(&root, &at, "agent/abc", "HEAD").unwrap();
    assert!(is_repo(&at));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&root);
}
