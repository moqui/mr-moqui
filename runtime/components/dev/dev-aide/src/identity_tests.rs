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

use super::*;
use crate::container_run::tree::tests::{git, git_in, Scratch};

/// The environment of a git that nobody gave a name or an email, whatever this machine's settings say. The repository's config
/// lets it make none up of the account and the host ([`Repository::new`]).
pub(crate) fn nobody(home: &Path) -> Vec<(&'static str, String)> {
    for name in [
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
        "EMAIL",
    ] {
        std::env::remove_var(name);
    }
    vec![
        ("HOME", home.display().to_string()),
        ("XDG_CONFIG_HOME", home.display().to_string()),
        ("GIT_CONFIG_GLOBAL", "/dev/null".to_string()),
        ("GIT_CONFIG_NOSYSTEM", "1".to_string()),
        ("GIT_TERMINAL_PROMPT", "0".to_string()),
    ]
}

/// A repository whose `main` and `side` have a commit each that the other has not.
struct Repository {
    _scratch: Scratch,
    dir: PathBuf,
    env: Vec<(&'static str, String)>,
}

impl Repository {
    fn new(test: &str) -> Self {
        let scratch = Scratch::new(&format!("identity-{test}"));
        let dir = scratch.0.join("app");
        scratch.write("app/a.txt", "a\n");
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.useConfigOnly", "true"],
            &["config", "commit.gpgsign", "false"],
            &["add", "."],
            &["commit", "-q", "-m", "Start"],
            &["switch", "-q", "-c", "side"],
        ] {
            git_in(&dir, args);
        }
        for (branch, file) in [("side", "b.txt"), ("main", "c.txt")] {
            git_in(&dir, &["switch", "-q", branch]);
            scratch.write(&format!("app/{file}"), "one\n");
            git_in(&dir, &["add", "."]);
            git_in(&dir, &["commit", "-q", "-m", file]);
        }
        let env = nobody(&scratch.0);
        Self {
            _scratch: scratch,
            dir,
            env,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        git().run(&self.dir, Mode::Write, args, &self.env, None).unwrap()
    }

    /// What is told of `args`.
    fn told(&self, args: &[&str]) -> Option<String> {
        let output = self.run(args);
        assert!(!output.success(), "git {args:?}");
        refusal(&git(), &self.dir, &self.env, &output, "It is there.", "try again")
    }

    fn state(&self) -> (String, String) {
        let head = git_in(&self.dir, &["rev-parse", "HEAD"]);
        (head, git_in(&self.dir, &["status", "--porcelain"]))
    }
}

/// A commit, one amended, a merge, a cherry-pick and a revert that git refuses: the same is told of each, the branch is where it
/// was, and what was staged or applied still is.
#[test]
fn a_commit_of_nobody_is_told_and_its_work_is_kept() {
    let repository = Repository::new("kept");
    let (head, _) = repository.state();
    let side = git_in(&repository.dir, &["rev-parse", "side"]);
    let expected = format!(
        "git on this server has no name and email set, which every commit needs. It is there. To set them, run git config \
         --global user.name \"Your Name\" and git config --global user.email \"you@example.com\" as the account this server \
         runs as (or both in {} without --global, for that repository alone), then try again.",
        repository.dir.display()
    );
    for (args, left) in [
        (&["merge", "--no-ff", "--no-edit", "side"][..], ""),
        (&["commit", "--amend", "-m", "Again"], ""),
        (&["cherry-pick", side.trim()], "A  b.txt\n"),
        (&["revert", "--no-edit", head.trim()], "D  c.txt\n"),
    ] {
        assert_eq!(repository.told(args).as_ref(), Some(&expected), "{args:?}");
        assert_eq!(repository.state(), (head.clone(), left.to_string()), "{args:?}");
        git_in(&repository.dir, &["reset", "-q", "--hard"]);
    }
    std::fs::write(repository.dir.join("a.txt"), "mine\n").unwrap();
    git_in(&repository.dir, &["add", "a.txt"]);
    assert_eq!(repository.told(&["commit", "-m", "Mine"]).as_ref(), Some(&expected));
    assert_eq!(repository.state(), (head, "M  a.txt\n".to_string()));

    // as the text says: set, and tried again
    git_in(&repository.dir, &["config", "user.name", "Ann Dev"]);
    git_in(&repository.dir, &["config", "user.email", "ann@example.com"]);
    assert!(repository.run(&["commit", "-q", "-m", "Mine"]).success());
    assert_eq!(
        git_in(&repository.dir, &["log", "-1", "--format=%an <%ae> %s"]),
        "Ann Dev <ann@example.com> Mine\n"
    );
}

/// Only what is not set is asked for, a committer that is missing beside a given author too (a shared dev server).
#[test]
fn what_is_missing_is_named() {
    let mut repository = Repository::new("missing");
    let commit = &["commit", "--allow-empty", "-m", "x"][..];
    git_in(&repository.dir, &["config", "user.name", "Ann Dev"]);
    let told = repository.told(commit).unwrap();
    assert!(
        told.contains("has no email set") && told.contains("user.email") && !told.contains("user.name"),
        "{told}"
    );
    git_in(&repository.dir, &["config", "--unset", "user.name"]);
    git_in(&repository.dir, &["config", "user.email", "ann@example.com"]);
    let told = repository.told(commit).unwrap();
    assert!(
        told.contains("has no name set") && told.contains("user.name") && !told.contains("user.email"),
        "{told}"
    );
    git_in(&repository.dir, &["config", "--unset", "user.email"]);
    repository.env.extend([
        ("GIT_AUTHOR_NAME", "Ann Dev".to_string()),
        ("GIT_AUTHOR_EMAIL", "ann@example.com".to_string()),
    ]);
    let told = repository.told(commit).unwrap();
    assert!(told.contains("has no name and email set"), "{told}");
}

/// Where git makes an identity up of the account and the host it commits, and where it cannot it says so at length, which is told
/// as the short refusal is.
#[test]
fn the_long_refusal_is_told_too() {
    let repository = Repository::new("long");
    git_in(&repository.dir, &["config", "user.useConfigOnly", "false"]);
    let output = repository.run(&["commit", "--allow-empty", "-m", "x"]);
    let told = refusal(&git(), &repository.dir, &repository.env, &output, "", "");
    assert_eq!(told.is_none(), output.success(), "{}", output.stderr);
}

/// Any other failure is not told as this one, though git has no name and email: a commit that is not there, and a hook that
/// refuses before git asks who commits (it asks for the author first, which a shared dev server gives).
#[test]
fn another_failure_is_as_git_tells_it() {
    use std::os::unix::fs::PermissionsExt;
    let mut repository = Repository::new("other");
    assert_eq!(repository.told(&["merge", "--no-edit", "nowhere"]), None);
    let author = [
        ("GIT_AUTHOR_NAME", "Ann Dev".to_string()),
        ("GIT_AUTHOR_EMAIL", "ann@example.com".to_string()),
    ];
    repository.env.extend(author);
    let hook = repository.dir.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\necho not today >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let commit = &["commit", "--allow-empty", "-m", "x"][..];
    assert_eq!(repository.told(commit), None);
    std::fs::remove_file(&hook).unwrap();
    assert!(repository.told(commit).is_some());
    git_in(&repository.dir, &["config", "user.name", "Ann Dev"]);
    git_in(&repository.dir, &["config", "user.email", "ann@example.com"]);
    assert_eq!(repository.told(&["commit", "-m", "Nothing"]), None);
}

/// An agent is told what to do about it beside what the user reads, and of another failure nothing more.
#[test]
fn an_agent_passes_it_on() {
    let why = format!("Not committed: git on this server has no email {NEEDED} It is there.");
    let error = for_agent(ToolError::new("git", why.clone()));
    assert_eq!((error.code.as_str(), &error.instruction), ("no_identity", &why));
    assert!(error.to_text().contains("pass the commands on"), "{}", error.to_text());
    assert_eq!(next(&why, "Look."), format!("Look. {AGENT}"));
    let other = ToolError::new("git", "git commit: nothing to commit");
    assert_eq!(for_agent(other.clone()), other);
    assert_eq!(next("git merge: no", "Look."), "Look.");
}
