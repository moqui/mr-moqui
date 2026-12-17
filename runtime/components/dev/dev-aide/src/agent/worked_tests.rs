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

use super::{answer, given, told, Tree, WHOLE_CHARS};
use crate::container_run::tree::tests::{git, git_in, Scratch};
use crate::container_run::tree::{look, Swap};

/// The work of a worktree `wt` beside its main tree `main`: one file changed and committed, one changed and not, one new, one
/// named as a secret's.
fn work(scratch: &Scratch, long: usize) -> Vec<Tree> {
    scratch.write("main/a.txt", "one\ntwo\n");
    scratch.write("main/dir/b.txt", "b\n");
    let main = scratch.0.join("main");
    git_in(&main, &["init", "-q", "-b", "master"]);
    git_in(&main, &["add", "."]);
    git_in(&main, &["commit", "-q", "-m", "Start"]);
    let worktree = scratch.0.join("wt");
    git_in(
        &main,
        &["worktree", "add", "-q", "-b", "x", &worktree.display().to_string()],
    );
    scratch.write("wt/a.txt", "one\n2\n");
    git_in(&worktree, &["commit", "-q", "-a", "-m", "Change"]);
    scratch.write("wt/dir/b.txt", &format!("b\n{}", "x\n".repeat(long)));
    scratch.write("wt/new.txt", "new\n");
    scratch.write("wt/secrets.json", "SECRET");
    git_in(&worktree, &["add", "-f", "secrets.json"]);
    let swap = Swap {
        main: main.canonicalize().unwrap(),
        worktree: worktree.canonicalize().unwrap(),
    };
    let seen = look(&git(), std::slice::from_ref(&swap), &swap.worktree, 1 << 20).unwrap();
    vec![Tree {
        root: "app".into(),
        label: "worktree of app".into(),
        dir: seen.dir,
        files: seen.changed.unwrap(),
    }]
}

/// The change is all that differs from where the worktree left its main tree, committed or not, and has no text of a secret's
/// file. One path's is asked for alone.
#[test]
fn the_work_of_a_worktree_is_its_whole_change() {
    let scratch = Scratch::new("worked");
    let trees = work(&scratch, 1);
    let (text, all) = told(&trees, &git(), 10_000, true);
    assert!(all);
    assert!(
        text.starts_with("worktree of app, root app: 4 files changed\n  a.txt: changed, +1 -1\n"),
        "{text}"
    );
    for said in [
        "--- app:a.txt\n",
        "-two\n+2",
        "new.txt: new, +1 -0",
        "dir/b.txt: changed, +1 -0",
    ] {
        assert!(text.contains(said), "{said}: {text}");
    }
    assert!(
        text.contains("secrets.json: new; not shown") && !text.contains("SECRET"),
        "{text}"
    );
    let one = answer(trees, &git(), "dir");
    assert!(one.contains("dir/b.txt") && !one.contains("a.txt: changed"), "{one}");
    assert_eq!(answer(Vec::new(), &git(), ""), "Nothing differs there.");
}

/// A change that is too long for a task is there by its files, with how to read each, and not cut in its midst.
#[test]
fn a_long_change_is_given_by_its_files() {
    let scratch = Scratch::new("worked-long");
    let trees = work(&scratch, WHOLE_CHARS / 2 + 10);
    let text = given(&trees, &git(), true);
    assert!(text.contains("action diff, root, path, against main"), "{text}");
    assert!(
        text.contains("a.txt: changed, +1 -1") && !text.contains("-two"),
        "{text}"
    );
    let short = given(&work(&Scratch::new("worked-short"), 3), &git(), false);
    assert!(
        short.contains("-two") && short.contains("the user may have changes of their own"),
        "{short}"
    );
}
