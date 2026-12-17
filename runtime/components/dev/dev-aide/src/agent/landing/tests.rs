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
use std::os::unix::fs::PermissionsExt;

use super::card::{rows, whole, SpecRun, Specs};
use super::{look, Landing, Pair, Tree};
use crate::container_run::tree::tests::{git, git_in, Scratch};
use crate::roots::RootComponent;

/// Repositories each with a worktree on `agent/x`, `<name>` and `wt-<name>` of a scratch folder.
struct Land(Scratch);

impl Land {
    fn new(test: &str, names: &[&str]) -> Self {
        let scratch = Scratch::new(&format!("land-{test}"));
        for name in names {
            for file in [
                "component.xml",
                "entity/Things.xml",
                "service/Things.xml",
                "docs/a.md",
                "docs/b.md",
            ] {
                scratch.write(&format!("{name}/{file}"), "one\ntwo\nthree\n");
            }
            scratch.write(&format!("{name}/.gitignore"), "*.local\n");
            let dir = scratch.0.join(name);
            git_in(&dir, &["init", "-q", "-b", "master"]);
            for (key, value) in [
                ("user.name", "Test"),
                ("user.email", "test@example.com"),
                ("commit.gpgsign", "false"),
            ] {
                git_in(&dir, &["config", key, value]);
            }
            let worktree = scratch.0.join(format!("wt-{name}")).display().to_string();
            git_in(&dir, &["add", "."]);
            git_in(&dir, &["commit", "-q", "-m", "Start"]);
            git_in(&dir, &["worktree", "add", "-q", "-b", "agent/x", &worktree]);
        }
        Self(scratch)
    }

    fn pair(&self, name: &str) -> Pair {
        let tree = |folder: &str| Tree {
            id: folder.to_string(),
            label: folder.to_string(),
            dir: self.0 .0.join(folder),
            components: vec![RootComponent {
                name: name.to_string(),
                path: String::new(),
                site: false,
            }],
        };
        Pair {
            from: tree(&format!("wt-{name}")),
            into: tree(name),
        }
    }

    fn write(&self, path: &str, text: &str) {
        self.0.write(path, text);
    }

    fn commit(&self, folder: &str, message: &str) {
        let dir = self.0 .0.join(folder);
        git_in(&dir, &["add", "-A"]);
        git_in(&dir, &["commit", "-q", "-m", message]);
    }

    fn run(&self, folder: &str, args: &[&str]) -> String {
        git_in(&self.0 .0.join(folder), args).trim().to_string()
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.0 .0.join(path)).unwrap_or_default()
    }

    fn look(&self, names: &[&str]) -> Vec<Landing> {
        let pairs: Vec<Pair> = names.iter().map(|name| self.pair(name)).collect();
        look(&git(), &pairs).unwrap()
    }

    fn refused(&self, names: &[&str]) -> (String, String) {
        let pairs: Vec<Pair> = names.iter().map(|name| self.pair(name)).collect();
        let why = look(&git(), &pairs).unwrap_err();
        (why.code, why.instruction)
    }

    fn hook(&self, path: &str, script: &str) {
        self.write(path, &format!("#!/bin/sh\n{script}\n"));
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.0 .0.join(path), mode).unwrap();
    }
}

/// Two repositories land, each with a merge commit of the very tree that was worked out, and what is not committed beside is
/// as it was and named.
#[test]
fn two_worktrees_land_with_the_trees_that_were_shown() {
    let land = Land::new("two", &["shop", "stock"]);
    land.write("wt-shop/docs/a.md", "one\n2\nthree\n");
    land.commit("wt-shop", "Second line");
    land.write("wt-stock/service/New.xml", "<services/>\n");
    land.commit("wt-stock", "A service");
    // the main tree went on, and has work of its own
    land.write("stock/docs/b.md", "main\n");
    land.commit("stock", "Main");
    land.write("stock/docs/a.md", "mine\n");
    land.write("stock/note.txt", "mine\n");
    let found = land.look(&["shop", "stock"]);
    assert!(
        found[0].as_tested && !found[1].as_tested,
        "stock has a commit that no spec of the worktree ran with"
    );
    assert_eq!(found[1].others, ["docs/a.md", "note.txt"]);
    assert_eq!(
        (found[1].commit_count, found[1].commits[0].subject.as_str()),
        (1, "A service")
    );
    for one in &found {
        let name = &one.pair.into.label;
        let made = one.make(&git(), &[], "Land it\n\nAll of it").unwrap();
        assert_eq!(
            land.run(name, &["log", "-1", "--format=%H %P %T %s"]),
            format!("{made} {} {} {} Land it", one.head, one.branch_head, one.tree)
        );
    }
    assert_eq!(land.read("shop/docs/a.md"), "one\n2\nthree\n");
    assert_eq!(land.read("stock/service/New.xml"), "<services/>\n");
    assert_eq!(
        (land.read("stock/docs/a.md"), land.read("stock/note.txt")),
        ("mine\n".into(), "mine\n".into())
    );
    // landed, there is nothing more
    assert!(land
        .look(&["shop", "stock"])
        .iter()
        .all(|one| !one.lands() && one.files.is_empty()));
}

/// Work in no commit keeps a landing from being made, a file that git was told not to look at too, and where one repository
/// cannot land, none does and each reason is told.
#[test]
fn work_that_is_not_committed_does_not_land() {
    let land = Land::new("dirty", &["shop", "stock"]);
    land.write("wt-shop/docs/a.md", "new\n");
    land.commit("wt-shop", "New");
    land.write("wt-shop/docs/c.md", "left\n");
    land.run("wt-stock", &["update-index", "--assume-unchanged", "docs/b.md"]);
    assert_eq!(land.refused(&["shop"]).0, "uncommitted");
    let (code, why) = land.refused(&["shop", "stock"]);
    assert!(
        code == "uncommitted" && why.contains("wt-shop has work that is not committed: docs/c.md."),
        "{why}"
    );
    assert!(!why.contains("wt-stock"), "a mark on a file that is as it was: {why}");
    land.write("wt-stock/docs/b.md", "hidden\n");
    let (_, why) = land.refused(&["shop", "stock"]);
    assert!(
        why.contains("docs/c.md") && why.contains("wt-stock has work that is not committed: docs/b.md."),
        "{why}"
    );
}

/// A conflict changes nothing, where it would land or in the worktree, and names the files.
#[test]
fn a_conflict_changes_nothing() {
    let land = Land::new("conflict", &["shop"]);
    land.write("wt-shop/docs/a.md", "one\nours\nthree\n");
    land.commit("wt-shop", "Ours");
    land.write("shop/docs/a.md", "one\ntheirs\nthree\n");
    land.commit("shop", "Theirs");
    let before = land.run("shop", &["rev-parse", "HEAD"]);
    let (code, why) = land.refused(&["shop"]);
    assert_eq!(code, "conflict");
    assert!(
        why.contains("agent/x conflicts with master of shop in docs/a.md."),
        "{why}"
    );
    assert_eq!(land.run("shop", &["rev-parse", "HEAD"]), before);
    for tree in ["shop", "wt-shop"] {
        assert_eq!(land.run(tree, &["status", "--porcelain"]), "", "{tree}");
    }
    // a merge that was begun there is not landed on
    let _ = std::process::Command::new("git")
        .args(["merge", "-q", "agent/x"])
        .current_dir(land.0 .0.join("shop"))
        .output();
    assert_eq!(land.refused(&["shop"]).0, "in_progress");
}

/// What is not committed where it lands is never written over: a changed file, one that git ignores or was told not to look at,
/// one in the place of a folder; and nothing lands with changes staged.
#[test]
fn the_users_files_are_never_in_the_way_unseen() {
    let land = Land::new("way", &["shop"]);
    land.write("wt-shop/docs/a.md", "new\n");
    land.write("wt-shop/new/deep/file.txt", "new\n");
    land.write("wt-shop/.gitignore", "nothing\n");
    land.write("wt-shop/mine.local", "theirs\n");
    land.commit("wt-shop", "New");
    let way = |files: &str| {
        let (code, why) = land.refused(&["shop"]);
        assert_eq!(code, "in_the_way", "{why}");
        assert!(why.contains(&format!("committed there: {files}.")), "{files}: {why}");
    };
    assert_eq!(land.look(&["shop"])[0].files.len(), 4);
    land.write("shop/mine.local", "mine\n");
    way("mine.local");
    std::fs::remove_file(land.0 .0.join("shop/mine.local")).unwrap();
    land.write("shop/new", "a file\n");
    way("new, new/deep/file.txt");
    std::fs::remove_file(land.0 .0.join("shop/new")).unwrap();
    land.write("shop/docs/a.md", "mine\n");
    way("docs/a.md");
    land.run("shop", &["update-index", "--assume-unchanged", "docs/a.md"]);
    way("docs/a.md");
    land.run("shop", &["update-index", "--no-assume-unchanged", "docs/a.md"]);
    land.run("shop", &["checkout", "-q", "--", "docs/a.md"]);
    land.write("shop/docs/b.md", "mine\n");
    assert_eq!(land.look(&["shop"])[0].others, ["docs/b.md"]);
    land.run("shop", &["add", "docs/b.md"]);
    let (code, why) = land.refused(&["shop"]);
    assert!(code == "staged" && why.contains("docs/b.md"), "{why}");
    land.run("shop", &["reset", "-q"]);
    land.run("shop", &["checkout", "-q", "--detach"]);
    assert_eq!(land.refused(&["shop"]).0, "no_branch");
}

/// A merge that is not the one shown is taken back, with the user's own changes as they were: one that a hook refuses, one that
/// gives another tree, and one on a commit made meanwhile. The branch's own merge options change nothing.
#[test]
fn a_merge_is_the_one_that_was_shown_or_none() {
    let land = Land::new("held", &["shop"]);
    land.write("wt-shop/docs/a.md", "new\n");
    land.commit("wt-shop", "New");
    land.write("shop/docs/b.md", "mine\n");
    land.run("shop", &["config", "branch.master.mergeOptions", "--squash -s ours"]);
    let head = || land.run("shop", &["rev-parse", "HEAD"]);
    let start = head();
    let not_made = |one: &Landing, says: &str, at: &str| {
        let not = one.make(&git(), &[], "Land").unwrap_err();
        assert!(not.why.contains(says) && !not.left, "{not:?}");
        assert_eq!(head(), at, "{says}");
        assert_eq!(land.run("shop", &["status", "--porcelain"]), "M docs/b.md", "{says}");
        assert_eq!(land.read("shop/docs/b.md"), "mine\n");
    };
    land.hook("shop/.git/hooks/commit-msg", "echo not so; exit 1");
    let found = land.look(&["shop"]).remove(0);
    assert_eq!(found.runs, ["commit-msg"]);
    not_made(&found, "not so", &start);
    std::fs::remove_file(land.0 .0.join("shop/.git/hooks/commit-msg")).unwrap();
    let another = Landing {
        tree: land.run("shop", &["rev-parse", "HEAD^{tree}"]),
        ..found.clone()
    };
    not_made(&another, "other files than were shown", &start);
    // a commit of the user's between the look and the merge
    land.write("shop/docs/c.md", "theirs\n");
    land.run("shop", &["add", "docs/c.md"]);
    land.run("shop", &["commit", "-q", "-m", "Theirs"]);
    let theirs = head();
    not_made(&found, "a commit made meanwhile", &theirs);
    let found = land.look(&["shop"]).remove(0);
    let made = found.make(&git(), &[], "Land").unwrap();
    assert_eq!((head(), land.read("shop/docs/a.md")), (made, "new\n".to_string()));
}

/// The files that decide security come first and then those that run here, each with why, whatever its repository; what cannot
/// be shown is said, and a character that hides others is shown by its number.
#[test]
fn the_card_begins_with_what_decides() {
    let land = Land::new("card", &["shop", "stock"]);
    land.write("wt-shop/docs/a.md", "one\ntwo \u{202e}eerht\nthree\n");
    land.write("wt-shop/secrets.json", "{\"key\": \"hush\"}\n");
    land.write("wt-shop/entity/Things.xml", "one\ntwo\nthree\nfour\n");
    land.write("wt-shop/docs/large.md", &"0123456789\n".repeat(400_000));
    land.commit("wt-shop", "Entities\n\nbody");
    land.hook("wt-stock/tools/run", "echo hello");
    land.write("wt-stock/build.rs", "fn main() {}\n");
    let rows_of =
        "<entity-facade-xml>\n  <moqui.security.UserGroupMember\n a=\"1\"\n b=\"1\"\n c=\"1\"\n d=\"1\"\n e=\"X\"/>\n";
    land.write("stock/data/Groups.xml", rows_of);
    land.commit("stock", "Data");
    land.run("wt-stock", &["merge", "-q", "--no-edit", "master"]);
    land.write("wt-stock/data/Groups.xml", &rows_of.replace("X", "Y"));
    land.write("wt-stock/docs/b.md", "");
    std::os::unix::fs::symlink("/etc/passwd", land.0 .0.join("wt-stock/docs/link")).unwrap();
    land.commit("wt-stock", "Tools");
    let found = land.look(&["shop", "stock"]);
    let both: Vec<(&Landing, &str)> = found.iter().map(|one| (one, "Land it")).collect();
    let specs = Specs {
        runs: vec![SpecRun {
            component: "shop".into(),
            specs: "Cart".into(),
            result: "3 passed".into(),
            passed: true,
            ..SpecRun::default()
        }],
        notes: vec!["One thing to know".into()],
    };
    let card = whole(&both, &specs);
    let files: Vec<[&str; 4]> = card["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| ["path", "mark", "change", "why"].map(|key| file[key].as_str().unwrap_or_default()))
        .collect();
    let paths: Vec<&str> = files.iter().map(|file| file[0]).collect();
    assert_eq!(
        files[0],
        [
            "docs/large.md",
            "decides",
            "new",
            "is too large to look through for what it decides"
        ]
    );
    assert_eq!(
        paths[1..3],
        ["build.rs", "data/Groups.xml"],
        "a changed line with no name in it counts: {files:?}"
    );
    assert!(files[2][3].contains("rows that decide who may do what"));
    let entity = files.iter().position(|file| file[0] == "entity/Things.xml").unwrap();
    assert_eq!(files[entity][1], "runs");
    assert!(paths.iter().position(|path| *path == "docs/a.md").unwrap() > entity);
    let of = |path: &str| {
        card["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["path"] == path)
            .unwrap()
    };
    assert_eq!(of("tools/run")["change"], "new, an executable file");
    assert_eq!(
        (of("docs/link")["change"].as_str(), of("docs/link")["mark"].as_str()),
        (Some("new, a link"), Some("runs"))
    );
    assert!(of("secrets.json")["cut"].as_str().unwrap().contains("a secret's") && !card.to_string().contains("hush"));
    assert_eq!(of("docs/large.md")["cut"], "too large to show");
    let diff = of("docs/a.md")["diff"].as_str().unwrap();
    assert!(
        diff.contains("+two <U+202E>eerht\n") && of("docs/a.md")["lines"] == "+1 −1",
        "{diff}"
    );
    assert!(
        card["live"][0]
            .as_str()
            .unwrap()
            .starts_with("1 entity file: the database"),
        "{}",
        card["live"]
    );
    assert_eq!(card["specs"]["runs"][0]["line"], "shop Cart: 3 passed");

    let rows = rows(&both, &specs);
    let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(
        labels[..4],
        ["Into shop", "Into stock", "Specs on exactly this", "What goes live"]
    );
    assert_eq!(
        labels[4..7],
        ["shop: docs/large.md", "stock: build.rs", "stock: data/Groups.xml"]
    );
    assert!(
        labels.last().unwrap().starts_with("Commits in stock"),
        "the agent's words are last"
    );
}

/// A long change is cut, with what is left out said.
#[test]
fn a_long_change_says_what_is_cut() {
    let land = Land::new("long", &["shop"]);
    land.write("wt-shop/docs/a.md", &"a line\n".repeat(1000));
    land.write("wt-shop/q\t\"\u{fc} b.md", "odd\n");
    std::fs::remove_dir_all(land.0 .0.join("wt-shop/service")).unwrap();
    land.write("wt-shop/service", "a file now\n");
    land.commit("wt-shop", "Long");
    let found = land.look(&["shop"]).remove(0);
    let of = |path: &str| found.files.iter().find(|file| file.path == path).unwrap();
    let long = of("docs/a.md");
    assert_eq!(long.lines, Some((1000, 3)));
    assert_eq!(long.diff.lines().count(), 800);
    assert_eq!(long.cut.as_deref(), Some("204 more lines of its change are not shown"));
    assert!(of("q\t\"\u{fc} b.md").diff.contains("+odd"));
    assert!(of("service").diff.contains("+a file now") && of("service/Things.xml").after.is_none());
    assert!(
        found.make(&git(), &[], "Land").is_ok(),
        "a folder that a file takes the place of"
    );
}

/// The hooks of a folder in the tree run as the landing brings them, so they are named before it.
#[test]
fn a_hook_that_the_landing_brings_is_named() {
    let land = Land::new("hooks", &["shop"]);
    land.run("shop", &["config", "core.hooksPath", "tools/git"]);
    land.hook("wt-shop/tools/git/post-merge", "true");
    land.hook("wt-shop/tools/git/pre-push", "true");
    land.write("wt-shop/tools/git/commit-msg", "not executable\n");
    land.commit("wt-shop", "Hooks");
    assert_eq!(land.look(&["shop"])[0].runs, ["post-merge, as this landing has it"]);
}
