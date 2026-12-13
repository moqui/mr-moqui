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

/// A `.git` is a repository's only as git finds one: a directory with a `HEAD`, or a worktree's `gitdir:` file. An
/// empty `.git` above a component (a stray `/tmp/.git`) is passed over, so the component's root stays its own.
#[test]
fn only_a_real_repository_is_a_git_top() {
    let base = std::env::temp_dir().join(format!("dev-aide-roots-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let component = base.join("runtime/components/addon/site");
    std::fs::create_dir_all(&component).unwrap();
    std::fs::create_dir_all(base.join(".git")).unwrap();
    // what is above the scratch directory (a checkout the temp directory is in) decides, not its empty .git
    assert_eq!(git_top(&component), git_top(base.parent().unwrap()));
    assert!(!is_repository(&base));

    std::fs::create_dir_all(component.join(".git")).unwrap();
    std::fs::write(component.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    assert_eq!(git_top(&component.join("service")), Some(component.clone()));

    let worktree = base.join("worktree");
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(worktree.join(".git"), "gitdir: /elsewhere/.git/worktrees/w\n").unwrap();
    assert!(is_repository(&worktree));
    std::fs::write(worktree.join(".git"), "not a pointer").unwrap();
    assert!(!is_repository(&worktree));
    let _ = std::fs::remove_dir_all(&base);
}
