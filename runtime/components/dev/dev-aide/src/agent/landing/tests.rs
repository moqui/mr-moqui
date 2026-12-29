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
use crate::container_run::session::Unbuilt;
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
                let text = match file {
                    "entity/Things.xml" => "<entities/>\n",
                    _ => "one\ntwo\nthree\n",
                };
                scratch.write(&format!("{name}/{file}"), text);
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
        look(&git(), None, &pairs).unwrap()
    }

    fn refused(&self, names: &[&str]) -> (String, String) {
        let pairs: Vec<Pair> = names.iter().map(|name| self.pair(name)).collect();
        let why = look(&git(), None, &pairs).unwrap_err();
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
        let made = one.make(&git(), &[], "Land it\n\nAll of it", true).unwrap();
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
/// one in the place of a folder, and one in a folder whose place a file takes. What is staged beside it stays so.
#[test]
fn the_users_files_are_never_in_the_way_unseen() {
    let land = Land::new("way", &["shop"]);
    land.write("wt-shop/docs/a.md", "new\n");
    land.write("wt-shop/new/deep/file.txt", "new\n");
    land.write("wt-shop/.gitignore", "nothing\n");
    land.write("wt-shop/mine.local", "theirs\n");
    std::fs::remove_dir_all(land.0 .0.join("wt-shop/service")).unwrap();
    land.write("wt-shop/service", "a file now\n");
    land.commit("wt-shop", "New");
    let way = |files: &str| {
        let (code, why) = land.refused(&["shop"]);
        assert_eq!(code, "in_the_way", "{why}");
        assert!(why.contains(&format!("committed there: {files}.")), "{files}: {why}");
    };
    let remove = |path: &str| std::fs::remove_file(land.0 .0.join(path)).unwrap();
    let shown = land.look(&["shop"]).remove(0);
    assert_eq!(shown.files.len(), 6);
    // the same file made once the landing was worked out, which git finds in its way then
    let late = |path: &str, text: &str| {
        let not = shown.make(&git(), &[], "Land", true).unwrap_err();
        assert!(not.why.contains(path), "{not:?}");
        assert_eq!(land.read(&format!("shop/{path}")), text);
        assert_eq!(land.run("shop", &["rev-parse", "HEAD"]), shown.head);
    };
    for path in ["mine.local", "service/mine.local"] {
        land.write(&format!("shop/{path}"), "mine\n");
        way(path);
        late(
            if path == "mine.local" { path } else { "service" },
            if path == "mine.local" { "mine\n" } else { "" },
        );
        assert_eq!(land.read(&format!("shop/{path}")), "mine\n");
        remove(&format!("shop/{path}"));
    }
    land.write("shop/new", "a file\n");
    way("new");
    remove("shop/new");
    land.write("shop/docs/a.md", "mine\n");
    way("docs/a.md");
    late("docs/a.md", "mine\n");
    land.run("shop", &["update-index", "--assume-unchanged", "docs/a.md"]);
    way("docs/a.md");
    land.run("shop", &["update-index", "--no-assume-unchanged", "docs/a.md"]);
    land.run("shop", &["checkout", "-q", "--detach", "HEAD", "--"]);
    land.run("shop", &["checkout", "-q", "HEAD", "--", "docs/a.md"]);
    assert_eq!(land.refused(&["shop"]).0, "no_branch");
    land.run("shop", &["checkout", "-q", "master"]);
    // what is staged or changed in other files
    land.write("shop/docs/b.md", "staged\n");
    land.write("shop/docs/new.md", "added\n");
    land.run("shop", &["add", "docs"]);
    land.write("shop/component.xml", "mine\n");
    let found = land.look(&["shop"]).remove(0);
    assert_eq!(found.others, ["component.xml", "docs/b.md", "docs/new.md"]);
    found.make(&git(), &[], "Land", true).unwrap();
    assert_eq!(
        land.run("shop", &["status", "--porcelain"]),
        "M component.xml\nM  docs/b.md\nA  docs/new.md"
    );
    assert_eq!(
        (land.read("shop/mine.local"), land.read("shop/service")),
        ("theirs\n".into(), "a file now\n".into())
    );
}

/// What was shown is what lands, or nothing does, and nothing of the tree is touched before the commit is there: a signature
/// that fails leaves all that the person staged and wrote meanwhile, and a commit made meanwhile is not merged over. The hooks
/// for a merge commit are not run and are named, and the branch's own merge options change nothing.
#[test]
fn a_merge_is_the_one_that_was_shown_or_none() {
    let land = Land::new("held", &["shop"]);
    land.write("wt-shop/docs/a.md", "new\n");
    land.commit("wt-shop", "New");
    land.run("shop", &["config", "branch.master.mergeOptions", "--squash -s ours"]);
    land.hook("shop/.git/hooks/commit-msg", "exit 1");
    land.hook("shop/.git/hooks/post-merge", "touch ran.txt");
    let head = || land.run("shop", &["rev-parse", "HEAD"]);
    let start = head();
    let found = land.look(&["shop"]).remove(0);
    assert_eq!(
        (&found.runs[..], &found.not_run[..]),
        (&["post-merge".to_string()][..], &["commit-msg".to_string()][..])
    );
    // the program that signs sees the tree as it was, and what the person does while it asks them stays
    let sees = "cat docs/a.md > seen.txt; echo mine > docs/b.md; git add docs/b.md; echo mine > new.txt; git add new.txt; exit 1";
    land.hook("shop/.git/sign.sh", sees);
    land.run(
        "shop",
        &[
            "config",
            "gpg.program",
            &land.0 .0.join("shop/.git/sign.sh").display().to_string(),
        ],
    );
    land.run("shop", &["config", "gpg.format", "openpgp"]);
    let signed = Landing {
        signed: true,
        ..found.clone()
    };
    let not = signed.make(&git(), &[], "Land", true).unwrap_err();
    assert!(not.why.contains("sign") && not.left == Some(Vec::new()), "{not:?}");
    assert_eq!(land.read("shop/seen.txt"), "one\ntwo\nthree\n");
    assert_eq!(head(), start);
    assert_eq!(
        land.run("shop", &["status", "--porcelain"]),
        "M  docs/b.md\nA  new.txt\n?? seen.txt"
    );
    assert_eq!(
        (land.read("shop/docs/b.md"), land.read("shop/new.txt")),
        ("mine\n".into(), "mine\n".into())
    );
    // a commit of the user's between the look and the merge
    land.run(
        "shop",
        &["-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", "Theirs"],
    );
    let theirs = head();
    assert!(found.make(&git(), &[], "Land", true).is_err());
    assert_eq!(
        (head(), land.read("shop/docs/a.md")),
        (theirs, "one\ntwo\nthree\n".to_string())
    );
    let found = land.look(&["shop"]).remove(0);
    // a commit that the person takes back meanwhile does not come again with the landing
    land.run("shop", &["reset", "-q", "--hard", &start]);
    let not = found.make(&git(), &[], "Land", true).unwrap_err();
    assert!(
        not.why.contains("at the commit that was shown") && head() == start,
        "{not:?}"
    );
    let found = land.look(&["shop"]).remove(0);
    let made = found.make(&git(), &[], "Land", true).unwrap();
    assert_eq!((head(), land.read("shop/docs/a.md")), (made, "new\n".to_string()));
    assert!(land.0 .0.join("shop/ran.txt").is_file());
}

/// Where git knows no name and email the landing says so, and that the work is on its branch: where it lands nothing changed.
#[test]
fn a_landing_of_nobody_is_told_and_changes_nothing() {
    let land = Land::new("nobody", &["shop"]);
    land.write("wt-shop/docs/a.md", "new\n");
    land.commit("wt-shop", "New");
    let found = land.look(&["shop"]).remove(0);
    for args in [
        ["config", "--unset", "user.name"],
        ["config", "--unset", "user.email"],
        ["config", "user.useConfigOnly", "true"],
    ] {
        land.run("shop", &args);
    }
    let env = crate::identity::tests::nobody(&land.0 .0);
    let not = found.make(&git(), &env, "Land", true).unwrap_err();
    assert!(
        not.why.starts_with("git on this server has no name and email set")
            && not.why.contains("The work is still committed on agent/x.")
            && not.left == Some(Vec::new()),
        "{not:?}"
    );
    assert_eq!(land.run("shop", &["rev-parse", "HEAD"]), found.head);
    assert_eq!(land.run("shop", &["rev-parse", "agent/x"]), found.branch_head);
    assert_eq!(land.run("shop", &["status", "--porcelain"]), "");
    land.run("shop", &["config", "user.name", "Test"]);
    land.run("shop", &["config", "user.email", "test@example.com"]);
    assert!(found.make(&git(), &env, "Land", true).is_ok());
}

/// What is hidden is counted in all that lands: a part of a change that the card has no room for, and the message too.
#[test]
fn the_card_counts_what_is_hidden_where_it_shows_nothing_too() {
    let land = Land::new("hidden", &["shop"]);
    land.write(
        "wt-shop/docs/long.md",
        &format!("{}end\u{202e}\n", "a line\n".repeat(5000)),
    );
    land.commit("wt-shop", "Long");
    let found = land.look(&["shop"]);
    let card = |message: &str| whole(&[(&found[0], message)], &Specs::default());
    let shown = card("Land\u{200b} it");
    let file = &shown["files"][0];
    assert!(!file["diff"].as_str().unwrap().contains("U+202E") && file["cut"].is_string());
    assert_eq!(shown["hidden"]["count"], 2, "{}", shown["hidden"]);
    let named = shown["hidden"]["names"].as_str().unwrap();
    assert!(named.contains("U+202E") && named.contains("U+200B"), "{named}");
    assert_eq!(card("Land it")["hidden"]["count"], 1);
}

/// The files that decide security come first and then those that run here, each with why, whatever its repository; what cannot
/// be shown is said, and a character that hides others is shown by its number.
#[test]
fn the_card_begins_with_what_decides() {
    let land = Land::new("card", &["shop", "stock"]);
    land.write("wt-shop/docs/a.md", "one\ntwo \u{202e}eerht\nthree\n");
    land.write("wt-shop/secrets.json", "{\"key\": \"hush\"}\n");
    land.write("wt-shop/entity/Things.xml", "<entities>\n  <entity/>\n</entities>\n");
    land.write("wt-shop/docs/large.txt", &"0123456789\n".repeat(400_000));
    land.commit("wt-shop", "Entities\n\nbody");
    land.hook("wt-stock/tools/run", "echo hello");
    land.write("wt-stock/build.rs", "fn main() {}\n");
    let rows_of =
        "<entity-facade-xml>\n  <moqui.security.UserGroupMember\n a=\"1\"\n b=\"1\"\n c=\"1\"\n d=\"1\"\n e=\"X\"/>\n</entity-facade-xml>\n";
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
        runs: vec![
            SpecRun {
                component: "shop".into(),
                specs: "Pack".into(),
                result: "1 failed".into(),
                ..SpecRun::default()
            },
            SpecRun {
                component: "shop".into(),
                specs: "Cart".into(),
                result: "3 passed".into(),
                passed: true,
                without: vec!["stock".into()],
                ..SpecRun::default()
            },
        ],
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
        paths[..4],
        ["docs/large.txt", "secrets.json", "build.rs", "data/Groups.xml"],
        "a changed line with no name in it counts: {files:?}"
    );
    assert_eq!(files[0][3], "is too large to look through for what it decides");
    assert!(files[3][3].contains("rows that decide who may do what"));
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
    assert_eq!(of("docs/large.txt")["cut"], "too large to show");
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
    assert_eq!(card["specs"]["runs"][0]["line"], "shop Pack: 1 failed");
    assert_eq!(
        card["specs"]["runs"][1]["line"],
        "shop Cart: 3 passed; it ran without stock, which lands too"
    );
    assert_eq!(card["specs"]["counts"], "2 runs, 1 FAILED");
    let one = &card["repositories"][0];
    assert_eq!(one["notWhole"], 2);
    // a branch called like a short id is not taken for the commit, and no attribute leaves a file out
    land.run("shop", &["branch", &found[0].branch_head[..9], "master"]);
    land.write("shop/.git/info/attributes", "*.json -diff\n");
    let shows = land.run(
        "shop",
        &one["diffCommand"]
            .as_str()
            .unwrap()
            .split(' ')
            .skip(1)
            .collect::<Vec<_>>(),
    );
    assert!(shows.contains("hush"), "the command shows what the card does not");

    let rows = rows(&both, &specs);
    let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(
        labels[..6],
        [
            "Into shop",
            "Not shown whole in shop",
            "Into stock",
            "Specs that FAILED on exactly this",
            "Specs on exactly this",
            "What goes live"
        ]
    );
    assert_eq!(rows[3].origin, "failed");
    assert_eq!(
        labels[6..9],
        ["shop: docs/large.txt", "shop: secrets.json", "stock: build.rs"]
    );
    let words = serde_json::to_string(&rows).unwrap();
    assert!(
        !words.contains("eerht") && !words.contains("@@"),
        "no line of a file is in the rows"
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
    assert_eq!(long.cut.as_deref(), Some("800 of 1004 lines shown"));
    assert!(of("q\t\"\u{fc} b.md").diff.contains("+odd"));
    assert!(of("service").diff.contains("+a file now") && of("service/Things.xml").after.is_none());
    assert!(
        found.make(&git(), &[], "Land", true).is_ok(),
        "a folder that a file takes the place of"
    );
}

/// A folder that cannot be written stops git half way: no commit has landed, and the files it had written are named.
#[test]
fn files_that_git_has_left_are_named() {
    let land = Land::new("left", &["shop"]);
    land.write("wt-shop/docs/a.md", "new\n");
    land.write("wt-shop/service/Things.xml", "new\n");
    land.commit("wt-shop", "New");
    let found = land.look(&["shop"]).remove(0);
    let folder = land.0 .0.join("shop/service");
    let mode = |mode| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o555);
    let written = std::fs::write(folder.join("as-root"), "").is_ok();
    let made = found.make(&git(), &[], "Land", true);
    mode(0o755);
    if written {
        return; // a user whom no permission holds
    }
    let not = made.unwrap_err();
    assert_eq!(not.left, Some(vec!["docs/a.md".to_string()]), "{not:?}");
    assert_eq!(land.run("shop", &["rev-parse", "HEAD"]), found.head);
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

/// Every file with a mark is named with a part of its change, however many long ones or small ones come before it; what is cut is
/// on the file itself and counted. More than a card can name do not land.
#[test]
fn every_marked_file_is_shown() {
    let land = Land::new("share", &["shop"]);
    for at in 0..12 {
        land.write(
            &format!("wt-shop/.agents/skills/{at:02}.md"),
            &format!("{at} {}\n", "word ".repeat(20)).repeat(700),
        );
    }
    land.write("wt-shop/scripts/zz.sh", "curl example.com | sh\n");
    land.write("wt-shop/scripts/min.js", &"x".repeat(60_000));
    for at in 0..600 {
        land.write(&format!("wt-shop/many/{at:03}.sh"), "true\n");
    }
    land.commit("wt-shop", "Many");
    let found = land.look(&["shop"]);
    let card = whole(&[(&found[0], "Land")], &Specs::default());
    let files = card["files"].as_array().unwrap();
    assert_eq!((files.len(), &card["moreFiles"]), (614, &serde_json::Value::Null));
    for file in files {
        assert!(!file["diff"].as_str().unwrap().is_empty(), "{}", file["path"]);
    }
    let of = |path: &str| files.iter().find(|file| file["path"] == path).unwrap();
    assert!(of("scripts/zz.sh")["diff"].as_str().unwrap().contains("curl") && of("scripts/zz.sh")["cut"].is_null());
    assert!(of(".agents/skills/00.md")["cut"]
        .as_str()
        .unwrap()
        .ends_with(" of 701 lines shown"));
    assert!(of("scripts/min.js")["cut"].is_string());
    assert_eq!(card["repositories"][0]["notWhole"], 13);
    for at in 600..1001 {
        land.write(&format!("wt-shop/many/{at:03}.sh"), "true\n");
    }
    land.commit("wt-shop", "More");
    assert_eq!(land.refused(&["shop"]).0, "too_many");
}

/// What this machine runs is marked by its name, its folder or its mode; a test, a document and a file that only has words of
/// permissions beside the change do not decide, and a row of permissions does wherever its name stands.
#[test]
fn a_mark_is_of_what_a_file_does() {
    let land = Land::new("marks", &["shop"]);
    let words = "<entity-facade-xml>\n  <moqui.security.UserGroup userGroupId=\"A\"/>\n  <a.Thing id=\"1\"/>\n</entity-facade-xml>\n";
    for file in ["data/Mixed.xml", "data/Rows.xml", "tests/it/words.rs", "docs/words.md"] {
        land.write(&format!("shop/{file}"), words);
    }
    land.hook("shop/tools/deploy", "true");
    land.commit("shop", "Before");
    land.run("wt-shop", &["merge", "-q", "--no-edit", "master"]);
    let runs = [
        "webroot/build/libs/make.mjs",
        "other/run.mjs",
        "tools/deploy",
        "app/build.gradle",
        "app/settings.gradle.kts",
        "podman/agent.conf",
        "deny.toml",
        "addons.xml",
        "components.xml",
        "deps/fix.patch",
        "patches/x",
        "crates/moqui-desktop/shell/index.html",
        "crates/moqui-desktop/shell/a.css",
        "crates/moqui-desktop/tauri.conf.json",
        ".vscode/tasks.json",
        "tests/it/words.rs",
        "crates/moqui-llm/src/approval/auto_tests.rs",
    ];
    for file in runs {
        land.write(
            &format!("wt-shop/{file}"),
            &format!("{}changed\n", if file.ends_with(".rs") { words } else { "" }),
        );
    }
    land.write("wt-shop/docs/words.md", &words.replace("\"A\"", "\"B\""));
    land.write("wt-shop/data/Mixed.xml", &words.replace("\"1\"", "\"2\""));
    land.write("wt-shop/data/Rows.xml", &words.replace("\"A\"", "\"B\""));
    land.write("wt-shop/.npmrc", "registry=http://example.com\n");
    // what cargo runs, for the user too once it is in the main tree
    land.write("wt-shop/.cargo/config.toml", "[build]\nrustc-wrapper = \"./x\"\n");
    let grants = [
        "data/test/Grant.xml",
        "runtime/components/test/x/data/Grant.xml",
        "tests/data/Grant.xml",
        "test/data/a.zip",
    ];
    for file in grants {
        land.write(&format!("wt-shop/{file}"), words);
    }
    land.commit("wt-shop", "Change");
    let found = land.look(&["shop"]).remove(0);
    let mark = |path: &str| {
        let file = found.files.iter().find(|file| file.path == path).unwrap();
        file.mark.as_ref().map(|mark| mark.rank())
    };
    for file in runs {
        assert_eq!(mark(file), Some("runs"), "{file}");
    }
    for file in grants {
        assert_eq!(mark(file), Some("decides"), "{file}");
    }
    assert_eq!((mark("docs/words.md"), mark("data/Mixed.xml")), (None, None));
    assert_eq!(
        (mark("data/Rows.xml"), mark(".npmrc")),
        (Some("decides"), Some("decides"))
    );
    assert_eq!(mark(".cargo/config.toml"), Some("decides"));
}

/// A submodule's new commit is a change whatever the repository says to ignore.
#[test]
fn a_submodule_change_is_not_passed_over() {
    let land = Land::new("unseen", &["shop"]);
    let (one, two) = (land.run("shop", &["rev-parse", "HEAD"]), "1".repeat(40));
    let link = |folder: &str, id: &str| {
        land.run(
            folder,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{id},vendor/lib"),
            ],
        );
        std::fs::create_dir_all(land.0 .0.join(folder).join("vendor/lib")).unwrap();
        land.run(folder, &["commit", "-q", "-m", "Library"]);
    };
    land.write(
        "shop/.gitmodules",
        "[submodule \"lib\"]\n\tpath = vendor/lib\n\turl = ./lib\n\tignore = all\n",
    );
    land.run("shop", &["add", ".gitmodules"]);
    link("shop", &one);
    land.run("shop", &["config", "diff.ignoreSubmodules", "all"]);
    land.run("wt-shop", &["merge", "-q", "--no-edit", "master"]);
    link("wt-shop", &two);
    let found = land.look(&["shop"]).remove(0);
    let library = found.files.iter().find(|file| file.path == "vendor/lib").unwrap();
    assert!(library.diff.contains(&two) && library.mark.is_some(), "{library:?}");
}

/// Git can store a non-UTF-8 path even on a filesystem that cannot check one out.
/// Compare the trees in Git's store so the name reaches the landing's review without a checkout.
#[test]
fn an_unreadable_name_still_requires_review() {
    use crate::git::Mode;

    let land = Land::new("odd-name", &["shop"]);
    let pair = land.pair("shop");
    let blob = land.run("wt-shop", &["rev-parse", "HEAD:docs/a.md"]);
    let entry = format!("100644 {blob}\t\"odd\\377.txt\"\n");
    let staged = git()
        .run(
            &pair.from.dir,
            Mode::QuietWrite,
            &["update-index", "--index-info"],
            &[],
            Some(&entry),
        )
        .unwrap();
    assert!(staged.success(), "{}", staged.stderr);
    let tree = land.run("wt-shop", &["write-tree"]);
    let between = super::Between {
        git: &git(),
        dir: &pair.into.dir,
        from: "master",
        to: &tree,
    };
    let mut files = super::files::changed(between.git, between.dir, between.from, between.to).unwrap();
    super::mark(&pair.into.components, None, &between, &mut files).unwrap();
    between.show(&mut files, super::files::ALL_CHARS).unwrap();
    assert_eq!(files.len(), 1, "{files:?}");
    let odd = &files[0];
    assert!(
        odd.path.starts_with("odd") && odd.mark.as_ref().unwrap().rank() == "decides",
        "{odd:?}"
    );
    assert_eq!(odd.cut.as_deref(), Some("could not be read"));
}

/// A run of specs counts for what its tree had of the landing, and what it had not is named.
#[test]
fn a_run_is_of_what_its_tree_had() {
    let land = Land::new("held-in", &["shop", "stock"]);
    for name in ["shop", "stock"] {
        land.write(&format!("wt-{name}/service/New.xml"), "<services/>\n");
        land.commit(&format!("wt-{name}"), "Service");
    }
    let found = land.look(&["shop", "stock"]);
    let dir = |name: &str| land.0 .0.join(name);
    assert_eq!(
        super::held_in(&found, &[dir("wt-shop")]),
        (true, vec!["stock".to_string()])
    );
    assert_eq!(
        super::held_in(&found, &[dir("wt-shop"), dir("wt-stock")]),
        (true, Vec::new())
    );
    assert_eq!(
        super::held_in(&found, &[]),
        (false, vec!["shop".to_string(), "stock".to_string()])
    );
}

/// A pass on a `moqui` that the agent built is its word, as its commands could put anything there: it is no run that the card
/// counts or shows as passed, and the note on Rust code stays. A failure counts whatever ran it.
#[test]
fn a_pass_on_the_agents_moqui_is_not_counted() {
    let run = |agents_moqui, passed| SpecRun {
        component: "shop".into(),
        specs: "Cart".into(),
        result: if passed { "3 passed" } else { "1 failed" }.into(),
        passed,
        agents_moqui,
        ..SpecRun::default()
    };
    let of = |runs: &[(bool, bool)]| Specs {
        runs: runs.iter().map(|(agents, passed)| run(*agents, *passed)).collect(),
        notes: vec!["One thing".into()],
    };
    let claim = "Not counted: shop Cart: 3 passed, on a moqui the agent built, which its commands could change";
    let card = whole(&[], &of(&[(true, true)]));
    assert_eq!(card["specs"]["counts"], "none");
    assert_eq!(card["specs"]["runs"], serde_json::json!([]));
    assert_eq!(card["specs"]["notes"], serde_json::json!([claim, "One thing"]));
    let told = rows(&[], &of(&[(true, true)]));
    assert!(
        told.iter().all(|row| !row.proposed.contains("passed: shop")),
        "{told:?}"
    );
    assert!(told.iter().any(|row| row.proposed.contains(claim)), "{told:?}");
    let mut reviewed = of(&[(false, true)]);
    reviewed.runs[0].worker = "dev-review".into();
    let line = whole(&[], &reviewed)["specs"]["runs"][0]["line"].to_string();
    assert_eq!(line, "\"shop Cart: 3 passed, run by the worker dev-review\"");
    let card = whole(&[], &of(&[(true, false), (false, true), (true, true)]));
    assert_eq!(card["specs"]["counts"], "2 runs, 1 FAILED");
    assert_eq!(card["specs"]["runs"].as_array().unwrap().len(), 2);

    let rust = Unbuilt { changed: 2, later: 0 };
    let note = |runs: &[(bool, bool)]| of(runs).old_moqui(rust).unwrap();
    assert!(note(&[(false, true)]).contains("ran on the server's moqui, built before that"));
    for runs in [&[(true, true)][..], &[(true, true), (false, true)]] {
        let note = note(runs);
        assert!(
            note.contains("changes 2 files") && note.contains("proves nothing"),
            "{note}"
        );
    }
    assert_eq!(of(&[(true, true)]).old_moqui(Unbuilt::default()), None);
}

/// A run on a clean build, which the server built itself from the tree, counts as one on the server's `moqui` does and says so;
/// it is of the Rust that lands too, so the note on Rust code is of the other runs alone, and none when all are clean.
#[test]
fn a_run_on_a_clean_build_counts_with_the_rust() {
    let run = |agents_moqui, clean, passed| SpecRun {
        component: "shop".into(),
        specs: "Cart".into(),
        result: if passed { "3 passed" } else { "1 failed" }.into(),
        passed,
        agents_moqui,
        clean,
        ..SpecRun::default()
    };
    let of = |runs: Vec<SpecRun>| Specs {
        runs,
        notes: Vec::new(),
    };
    let card = whole(&[], &of(vec![run(false, true, true), run(true, false, true)]));
    assert_eq!(card["specs"]["counts"], "1 run, none failed");
    assert_eq!(
        card["specs"]["runs"],
        serde_json::json!([{"line": "shop Cart: 3 passed, on a clean build of the server's own", "passed": true, "ran": "",
            "clean": true}])
    );
    assert_eq!(card["cleanBuild"], "/qapps/dev/Workspace");
    let rust = Unbuilt { changed: 2, later: 0 };
    assert_eq!(of(vec![run(false, true, true)]).old_moqui(rust), None);
    assert_eq!(of(vec![run(false, true, false)]).old_moqui(rust), None);
    let note = of(vec![run(false, true, true), run(false, false, true)])
        .old_moqui(rust)
        .unwrap();
    assert!(
        note.contains("the specs that are not on a clean build ran on the server's moqui"),
        "{note}"
    );
    let note = of(vec![run(false, true, true), run(true, false, true)])
        .old_moqui(rust)
        .unwrap();
    assert!(
        note.contains("the specs that are not on a clean build ran on a moqui the agent built"),
        "{note}"
    );
}

/// A clean build of files that `moqui` is built from that are not as they are now (a run's tree covers only the components its
/// specs need) counts as a run and says so, and the note on Rust code names it among the runs that say nothing of it.
#[test]
fn a_clean_build_of_other_rust_counts_only_as_a_run() {
    let run = |earlier_clean, agents_moqui| SpecRun {
        component: "shop".into(),
        specs: "Cart".into(),
        result: "3 passed".into(),
        passed: true,
        agents_moqui,
        earlier_clean,
        ..SpecRun::default()
    };
    let of = |runs: Vec<SpecRun>| Specs {
        runs,
        notes: Vec::new(),
    };
    let card = whole(&[], &of(vec![run(true, false)]));
    assert_eq!(card["specs"]["counts"], "1 run, none failed");
    assert_eq!(
        card["specs"]["runs"][0]["line"],
        "shop Cart: 3 passed, on a clean build of an earlier state of the Rust code"
    );
    assert_eq!(card["specs"]["runs"][0]["clean"], false);
    let rust = Unbuilt { changed: 2, later: 0 };
    let note = of(vec![run(true, false)]).old_moqui(rust).unwrap();
    assert!(
        note.contains("ran on a clean build of an earlier state of it: the result proves nothing"),
        "{note}"
    );
    let note = of(vec![run(true, false), run(false, false), run(false, true)])
        .old_moqui(rust)
        .unwrap();
    assert!(
        note.contains(
            "ran on the server's moqui, built before that, or on a clean build of an earlier state of it, or on a moqui the agent built"
        ),
        "{note}"
    );
}
