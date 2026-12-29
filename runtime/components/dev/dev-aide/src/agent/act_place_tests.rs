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

use std::os::unix::fs::{symlink, PermissionsExt};

use moqui_llm::approval::ActPlace;

use super::{of_all, on_branch, runs_with, stays, CHECKOUT, COMMIT};
use crate::container_run::tree::tests::{git, git_in, Scratch};

/// A file is in the worktree only when its own folders lead to it: no link, also one that leads nowhere yet or to another
/// place in it, and nothing of `.git` by any name.
#[test]
fn only_what_the_worktree_itself_holds_stays_in_it() {
    let scratch = Scratch::new("place-files");
    scratch.write("tree/a/b.txt", "b");
    scratch.write("outside/c.txt", "c");
    let tree = scratch.0.join("tree");
    symlink(scratch.0.join("outside"), tree.join("out")).unwrap();
    symlink(scratch.0.join("none"), tree.join("nowhere")).unwrap();
    symlink("a/b.txt", tree.join("same")).unwrap();
    for file in ["a/b.txt", "a/new.txt", "new/folder/x.txt", "build.rs", "a/.gitignore"] {
        assert!(stays(&tree, file), "{file}");
    }
    for file in [
        "",
        "out/c.txt",
        "out/new.txt",
        "nowhere",
        "nowhere/x.txt",
        "same",
        "../outside/c.txt",
        ".git",
        ".git/hooks/pre-commit",
        "a/.GIT/config",
        ".git./config",
        "GIT~1/config",
    ] {
        assert!(!stays(&tree, file), "{file}");
    }
}

/// A worktree is on its own branch while its HEAD is the one it was made on and no other tree has that: not the main tree's,
/// another worktree's, or none.
#[test]
fn a_worktrees_own_branch_is_the_one_it_was_made_on() {
    let scratch = Scratch::new("place-branch");
    scratch.write("main/a.txt", "a");
    let main = scratch.0.join("main");
    git_in(&main, &["init", "-q", "-b", "master"]);
    git_in(&main, &["add", "."]);
    git_in(&main, &["commit", "-q", "-m", "Start"]);
    for name in ["one", "two"] {
        let dir = scratch.0.join(name).display().to_string();
        git_in(&main, &["worktree", "add", "-q", "-b", &format!("agent/{name}"), &dir]);
    }
    let one = scratch.0.join("one");
    let head = |to: &str| git_in(&one, &["symbolic-ref", "HEAD", &format!("refs/heads/{to}")]);
    assert!(on_branch(&git(), &one, "agent/one"));
    assert!(!on_branch(&git(), &one, ""), "not known");
    for other in ["master", "agent/two", "new"] {
        head(other);
        assert!(!on_branch(&git(), &one, "agent/one"), "{other}");
    }
    // the main tree's, also when it is the one the worktree was made on
    head("master");
    assert!(!on_branch(&git(), &one, "master"));
    head("agent/one");
    git_in(&one, &["checkout", "-q", "--detach"]);
    assert!(!on_branch(&git(), &one, "agent/one"));
}

/// What git would run with a commit: a hook where it looks for them, which may be a folder of the tree itself, a monitor and
/// a filter. Not a hook that git does not run, or one of a push.
#[test]
fn what_a_commit_runs_on_this_machine_is_found() {
    let scratch = Scratch::new("place-hooks");
    scratch.write("main/a.txt", "a");
    let main = scratch.0.join("main");
    git_in(&main, &["init", "-q"]);
    git_in(&main, &["add", "."]);
    git_in(&main, &["commit", "-q", "-m", "Start"]);
    let one = scratch.0.join("one");
    git_in(
        &main,
        &["worktree", "add", "-q", "-b", "one", &one.display().to_string()],
    );
    let runs = || runs_with(&git(), &one, &COMMIT).unwrap();
    let hook = |file: &str, mode: u32| {
        scratch.write(file, "#!/bin/sh\n");
        std::fs::set_permissions(scratch.0.join(file), std::fs::Permissions::from_mode(mode)).unwrap();
    };
    assert_eq!(runs(), Vec::<String>::new());
    hook("main/.git/hooks/pre-commit", 0o644);
    hook("main/.git/hooks/pre-push", 0o755);
    git_in(&main, &["config", "core.fsmonitor", "true"]);
    assert_eq!(runs(), Vec::<String>::new());
    hook("main/.git/hooks/pre-commit", 0o755);
    assert_eq!(runs(), ["pre-commit"]);
    // a folder of the tree: the session's own file would run
    git_in(&main, &["config", "core.hooksPath", ".githooks"]);
    assert_eq!(runs(), Vec::<String>::new());
    hook("one/.githooks/commit-msg", 0o755);
    assert_eq!(runs(), ["commit-msg"]);
    git_in(&main, &["config", "filter.tidy.clean", "scripts/tidy.sh"]);
    git_in(&main, &["config", "core.fsmonitor", "scripts/watch.sh"]);
    let mut all = runs();
    all.sort();
    assert_eq!(all, ["commit-msg", "core.fsmonitor", "filter.tidy.clean"]);
    // making a worktree runs others
    git_in(&main, &["config", "--unset", "core.hooksPath"]);
    git_in(&main, &["config", "--unset", "core.fsmonitor"]);
    let made = || runs_with(&git(), &main, &CHECKOUT).unwrap();
    assert_eq!(made(), Vec::<String>::new());
    git_in(&main, &["config", "filter.tidy.smudge", "scripts/tidy.sh"]);
    hook("main/.git/hooks/post-checkout", 0o755);
    assert_eq!(made(), ["filter.tidy.smudge", "post-checkout"]);
}

/// An act of several repositories is where the one held least is, with the programs of all of them.
#[test]
fn an_act_of_several_parts_has_the_least_held_place() {
    let hook = |name: &str| (ActPlace::WorktreeHost, vec![name.to_string()]);
    let stays = || (ActPlace::Worktree, Vec::new());
    assert_eq!(of_all([stays(), stays()]), stays());
    assert_eq!(
        of_all([stays(), hook("post-merge"), hook("commit-msg"), hook("post-merge")]),
        (
            ActPlace::WorktreeHost,
            vec!["commit-msg".to_string(), "post-merge".to_string()]
        )
    );
    assert_eq!(
        of_all([hook("a"), (ActPlace::Live, Vec::new()), stays()]).0,
        ActPlace::Live
    );
    assert_eq!(of_all([]).0, ActPlace::Live);
}
