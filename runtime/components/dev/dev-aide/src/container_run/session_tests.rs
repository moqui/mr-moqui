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

use std::path::Path;

use super::{is_built, told, Changed, Session, Unbuilt, Worktree};
use crate::container_run::tree::tests::{checkout, git, git_in, Scratch, ADDON};
use crate::container_run::tree::{Made, Swap, TreeCopy};

/// The session of `scratch`'s checkout with a worktree of each of `mains`, named `wt-<name>` there.
pub(crate) fn session(scratch: &Scratch, mains: &[&str]) -> Session {
    let checkout = checkout(scratch);
    let worktrees = mains
        .iter()
        .map(|name| {
            let main = if *name == "app" {
                checkout.top.clone()
            } else {
                checkout.top.join(ADDON).join(name)
            };
            let dir = scratch.0.join(format!("wt-{name}"));
            git_in(
                &main,
                &["worktree", "add", "-q", "-b", "session", &dir.display().to_string()],
            );
            Worktree {
                label: format!("worktree of {name}"),
                swap: Swap {
                    worktree: std::fs::canonicalize(dir).unwrap(),
                    main,
                },
            }
        })
        .collect();
    Session { checkout, worktrees }
}

fn look(session: &Session, component: Option<&str>) -> (String, Made) {
    let mut tree = TreeCopy::unwritten(1 << 20, "agent-run-disk-mb");
    let made = session.fill(&mut tree, &git(), component).unwrap();
    (tree.hash(), made)
}

fn paths(changed: &Changed) -> Vec<&str> {
    changed.files.iter().map(|file| file.path.as_str()).collect()
}

fn commit(dir: &Path) {
    git_in(dir, &["add", "."]);
    git_in(dir, &["commit", "-q", "-m", "Change"]);
}

/// Rust that the main tree has later than the server's `moqui` is seen with no worktree, and beside one of another repository;
/// a worktree's counts by what it changes, not by its times, which are all new.
#[test]
fn what_the_servers_moqui_does_not_have_is_seen_in_the_main_tree_too() {
    use std::time::{Duration, SystemTime};
    let (before, after) = (SystemTime::UNIX_EPOCH, SystemTime::now() + Duration::from_secs(60));
    let unbuilt = |session: &Session, server| {
        let mut tree = TreeCopy::unwritten(1 << 20, "agent-run-disk-mb");
        let made = session.fill(&mut tree, &git(), None).unwrap();
        session.unbuilt(&made, &tree, Some(server))
    };
    let of = |scratch: &Scratch, mains: &[&str]| {
        scratch.write("app/crates/a/src/lib.rs", "");
        session(scratch, mains)
    };
    for (name, mains) in [("unbuilt-main", &[][..]), ("unbuilt-beside", &["stock"])] {
        let scratch = Scratch::new(name);
        let session = of(&scratch, mains);
        assert_eq!(unbuilt(&session, after), Unbuilt::default());
        assert_eq!(unbuilt(&session, before), Unbuilt { changed: 0, later: 1 });
    }
    let scratch = Scratch::new("unbuilt-worktree");
    let session = of(&scratch, &["app"]);
    // Rust that landed in the main tree since the server was built is later in a new worktree too
    assert_eq!(unbuilt(&session, before), Unbuilt { changed: 0, later: 1 });
    // its own times say nothing: they are those of its making
    let main = std::fs::File::open(scratch.0.join("app/crates/a/src/lib.rs")).unwrap();
    main.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(10))
        .unwrap();
    let built = SystemTime::UNIX_EPOCH + Duration::from_secs(20);
    assert_eq!(unbuilt(&session, built), Unbuilt::default());
    scratch.write("wt-app/crates/a/src/lib.rs", "fn a() {}");
    assert_eq!(
        unbuilt(&session, before),
        Unbuilt { changed: 1, later: 0 },
        "counted once"
    );
    assert_eq!(unbuilt(&session, after), Unbuilt { changed: 1, later: 0 });
}

/// What a worktree changes is all that differs from where it left the main tree, in a commit of its own or in none, and not
/// what the main tree did since; the answer names the worktrees that are in the tree alone.
#[test]
fn what_a_worktree_changes_is_found_committed_or_not() {
    let scratch = Scratch::new("session-changed");
    let session = session(&scratch, &["stock", "other", "app"]);
    let changed = |component: Option<&str>| session.changed(&look(&session, component).1).unwrap();
    // `shop` needs `stock` and not `other`
    assert_eq!(
        told(&changed(Some("shop"))),
        "worktree of app, no file changed; worktree of stock, no file changed"
    );
    scratch.write("wt-stock/service/stock.xml", "committed");
    scratch.write("wt-stock/Cargo.toml", "[package]");
    commit(&scratch.0.join("wt-stock"));
    scratch.write("wt-stock/src/data.json", "{}");
    scratch.write("wt-app/crates/a/README.md", "a");
    std::fs::remove_file(scratch.0.join("wt-app/moq")).unwrap();
    scratch.write("wt-other/service/other.xml", "session");
    // the main tree goes on, which is no change of the worktree's
    scratch.write(&format!("app/{ADDON}/stock/service/later.xml"), "main");
    commit(&scratch.0.join("app").join(ADDON).join("stock"));
    let found = changed(Some("shop"));
    assert_eq!(paths(&found[1]), ["Cargo.toml", "service/stock.xml", "src/data.json"]);
    assert_eq!(found[1].built(), ["Cargo.toml", "src/data.json"], "beside a Cargo file");
    assert_eq!(paths(&found[0]), ["crates/a/README.md", "moq"]);
    assert_eq!(found[0].built(), ["crates/a/README.md"]);
    assert_eq!(
        told(&found),
        "worktree of app, 2 files changed; worktree of stock, 3 files changed"
    );
    assert!(told(&changed(None)).contains("worktree of other, 1 file changed"));
    assert_eq!(told(&[]), "the main tree");
}

/// The component is the session's: in its worktree, in the framework's, or as its main tree has it, which is said.
#[test]
fn a_component_is_where_the_session_has_it() {
    let scratch = Scratch::new("session-dir");
    let session = session(&scratch, &["stock", "app"]);
    let dir = |name: &str| session.component_dir(name).unwrap();
    assert_eq!(dir("stock"), scratch.0.join("wt-stock"));
    assert_eq!(dir("example"), scratch.0.join("wt-app/runtime/components/dev/example"));
    assert_eq!(dir("shop"), scratch.0.join("app").join(ADDON).join("shop"));
    assert!(session.component_dir("gone").is_none());
    assert!(
        session.is_main_copy("shop"),
        "an add-on is no part of a worktree of the framework"
    );
    assert!(!session.is_main_copy("stock") && !session.is_main_copy("example"));
    let none = Session {
        worktrees: Vec::new(),
        ..session
    };
    assert!(!none.is_main_copy("shop"), "with no worktree that is as it should be");
}

/// The hash of a tree that is only looked at is the copied one's, and each worktree has its own: it is another once a file
/// of that worktree is, and the same whatever the main trees do.
#[test]
fn a_worktrees_hash_is_known_without_a_copy() {
    let scratch = Scratch::new("session-hash");
    let session = session(&scratch, &["stock"]);
    scratch.write("wt-stock/service/stock.xml", "session");
    let (hash, made) = look(&session, Some("shop"));
    let mut tree = TreeCopy::new(scratch.0.join("run"), 1 << 20, "agent-run-disk-mb").unwrap();
    assert_eq!(session.fill(&mut tree, &git(), Some("shop")).unwrap(), made);
    assert_eq!(tree.hash(), hash);
    assert_eq!(made.worktrees.len(), 1);
    scratch.write(&format!("app/{ADDON}/shop/service/shop.xml"), "changed");
    let (other, same) = look(&session, Some("shop"));
    assert_ne!(other, hash);
    assert_eq!(same.worktrees, made.worktrees);
    scratch.write("wt-stock/service/stock.xml", "session again");
    assert_ne!(look(&session, Some("shop")).1.worktrees, made.worktrees);
}

/// What git is told to hide is found all the same: the files are compared with the commit by what is in them, so neither a
/// mark of the index, an attribute nor a setting of the repository keeps a change unsaid.
#[test]
fn nothing_git_hides_keeps_a_change_unsaid() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("session-hidden");
    let session = session(&scratch, &["stock"]);
    let wt = scratch.0.join("wt-stock");
    let found = || {
        let changed = session.changed(&look(&session, Some("shop")).1).unwrap();
        paths(&changed[0]).join(" ")
    };
    for mark in ["--assume-unchanged", "--skip-worktree"] {
        git_in(&wt, &["update-index", mark, "service/stock.xml"]);
        scratch.write("wt-stock/service/stock.xml", "hidden");
        assert_eq!(
            git_in(&wt, &["diff", "--name-only", "HEAD"]),
            "",
            "git says nothing of it"
        );
        assert_eq!(found(), "service/stock.xml", "{mark}");
        scratch.write("wt-stock/service/stock.xml", "main");
        assert_eq!(found(), "");
        let back = mark.replace("--", "--no-");
        git_in(&wt, &["update-index", &back, "service/stock.xml"]);
    }
    // a filter whose clean gives the old text back, and $Id$, which git sees as one whatever is in it
    git_in(&wt, &["config", "filter.old.clean", "printf main"]);
    scratch.write("wt-stock/.gitattributes", "*.xml filter=old\n");
    commit(&wt);
    scratch.write("wt-stock/service/stock.xml", "filtered");
    assert_eq!(git_in(&wt, &["diff", "--name-only", "HEAD"]), "");
    assert_eq!(found(), ".gitattributes service/stock.xml");
    scratch.write("wt-stock/service/stock.xml", "main");
    // permissions that core.fileMode leaves out
    git_in(&wt, &["config", "core.fileMode", "false"]);
    let file = wt.join("component.xml");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(found(), ".gitattributes component.xml");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    // a link in a file's place, and a file that is gone though the index has it
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink("service/stock.xml", &file).unwrap();
    assert_eq!(found(), ".gitattributes component.xml");
    std::fs::remove_file(&file).unwrap();
    git_in(&wt, &["update-index", "--assume-unchanged", "component.xml"]);
    let mut tree = TreeCopy::unwritten(1 << 20, "agent-run-disk-mb");
    let made = session.fill(&mut tree, &git(), Some("shop")).unwrap();
    assert_eq!(
        paths(&session.changed(&made).unwrap()[0]),
        [".gitattributes", "component.xml"]
    );
}

/// A file that git writes with other line ends than it keeps (`*.cmd`, and most on Windows) is no change.
#[test]
fn line_ends_alone_are_no_change() {
    let scratch = Scratch::new("session-ends");
    let session = session(&scratch, &["app"]);
    let main = scratch.0.join("app");
    scratch.write("app/run.cmd", "one\ntwo\n");
    git_in(&main, &["add", "run.cmd"]);
    git_in(&main, &["commit", "-q", "-m", "Script"]);
    git_in(&scratch.0.join("wt-app"), &["merge", "-q", "main"]);
    scratch.write("wt-app/run.cmd", "one\r\ntwo\r\n");
    let found = || session.changed(&look(&session, Some("example")).1).unwrap();
    assert_eq!(told(&found()), "worktree of app, no file changed");
    scratch.write("wt-app/run.cmd", "one\r\nthree\r\n");
    assert_eq!(told(&found()), "worktree of app, 1 file changed");
}

/// What a file changes is shown as the lines that differ, from the very text the run gets.
#[test]
fn a_change_is_shown_by_its_lines() {
    let scratch = Scratch::new("session-shown");
    let session = session(&scratch, &["stock"]);
    scratch.write("wt-stock/service/stock.xml", "main\nand more\n");
    scratch.write("wt-stock/new.txt", "here\n");
    scratch.write("wt-stock/pic.png", "\0\0");
    scratch.write("wt-stock/big.txt", &"x\n".repeat(50_000));
    scratch.write("wt-stock/long.txt", &"line\n".repeat(100));
    std::fs::remove_file(scratch.0.join("wt-stock/component.xml")).unwrap();
    // what it is, where that is no plain file: a link's target is no text of it
    std::os::unix::fs::symlink("/etc/passwd", scratch.0.join("wt-stock/away")).unwrap();
    scratch.write("wt-stock/run.sh", "#!/bin/sh\n");
    let executable = |path: &str| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(scratch.0.join(path), std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    executable("wt-stock/run.sh");
    // git tracks this one, so it is in the tree: its text is no card's
    scratch.write("wt-stock/credentials-prod.json", "SECRET");
    git_in(&scratch.0.join("wt-stock"), &["add", "credentials-prod.json"]);
    let changed = changed_of(&session);
    let shown = |path: &str| {
        let file = changed.files.iter().find(|file| file.path == path).unwrap();
        file.told(&git(), &changed.dir)
    };
    let (was, now) = shown("service/stock.xml");
    assert_eq!(was, "the main tree's");
    assert!(now.starts_with("changed\n@@") && now.contains("\n+and more"), "{now}");
    let (was, now) = shown("new.txt");
    assert!(was == "none" && now.ends_with("\n+here"), "{was} {now}");
    assert_eq!(shown("component.xml").1, "deleted");
    assert_eq!(shown("away").1, "new link to /etc/passwd");
    assert!(
        shown("run.sh").1.starts_with("new, executable\n"),
        "{}",
        shown("run.sh").1
    );
    let secret = shown("credentials-prod.json").1;
    assert!(
        secret.starts_with("new; not shown") && !secret.contains("SECRET"),
        "{secret}"
    );
    assert!(shown("pic.png").1.contains("not a text"));
    assert!(shown("big.txt").1.contains("too large"));
    assert!(
        shown("long.txt").1.ends_with("… 61 more lines"),
        "{}",
        shown("long.txt").1
    );
}

/// A file that becomes another kind of thing is said to, with no line of its text changed.
#[test]
fn another_kind_of_file_is_said() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("session-kind");
    let session = session(&scratch, &["stock"]);
    let file = scratch.0.join("wt-stock/service/stock.xml");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    let shown = || {
        let changed = changed_of(&session);
        changed.files[0].told(&git(), &changed.dir).1
    };
    assert_eq!(shown(), "changed, now executable");
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink("stock2.xml", &file).unwrap();
    assert_eq!(shown(), "changed to a link to stock2.xml");
}

fn changed_of(session: &Session) -> Changed {
    let mut tree = TreeCopy::unwritten(1 << 30, "agent-run-disk-mb");
    let made = session.fill(&mut tree, &git(), None).unwrap();
    session.changed(&made).unwrap().remove(0)
}

/// Each file that the crates build into a `moqui` is known as one it is built from: a change of it is not in the server's.
#[test]
fn what_is_built_in_is_what_the_crates_include() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(4).unwrap();
    let include = r#"include_(?:str|bytes)!\(\s*(?:concat!\(\s*(env!\("CARGO_MANIFEST_DIR"\)),\s*)?"([^"]+)""#;
    let include = regex::Regex::new(include).unwrap();
    let (mut pending, mut seen) = (vec![top.join("crates"), top.join("runtime/components")], 0);
    let mut missing = std::collections::BTreeSet::new();
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let (path, kind) = (entry.path(), entry.file_type().unwrap());
            let name = entry.file_name().to_string_lossy().to_string();
            if kind.is_dir() && !["tests", "testdata", "target", "node_modules", "addon"].contains(&name.as_str()) {
                pending.push(path);
                continue;
            }
            // what only tests include is in no moqui
            if !kind.is_file() || !name.ends_with(".rs") || name.ends_with("tests.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let text = text.split("\n#[cfg(test)]\nmod tests {").next().unwrap_or_default();
            for found in include.captures_iter(text) {
                // beside the file, or under its crate's directory
                let from = if found.get(1).is_some() {
                    path.ancestors().find(|dir| dir.join("Cargo.toml").is_file()).unwrap()
                } else {
                    path.parent().unwrap()
                };
                let Ok(target) = from.join(found[2].trim_start_matches('/')).canonicalize() else {
                    continue;
                };
                let target = target.strip_prefix(top.canonicalize().unwrap()).unwrap();
                seen += 1;
                if !is_built(&target.to_string_lossy(), &|path| top.join(path).is_file()) {
                    missing.insert(format!("{} of {}", target.display(), path.display()));
                }
            }
        }
    }
    assert!(seen > 30, "{seen}");
    assert!(missing.is_empty(), "BUILT_IN does not name {missing:#?}");
}

/// A command starts in the folder of a component, or of a repository by its main tree, as the run's tree has it; a path of the
/// tree is from the repository its folder was copied from.
#[test]
fn a_folder_and_a_path_of_the_tree_are_found() {
    let scratch = Scratch::new("session-origin");
    let session = session(&scratch, &["stock"]);
    let top = session.checkout.top.clone();
    assert_eq!(session.folder_of("stock", None), Some(format!("{ADDON}/stock")));
    assert_eq!(
        session.folder_of("webroot", None).unwrap(),
        "runtime/components/base/webroot"
    );
    assert_eq!(session.folder_of("the-checkout", Some(&top)).unwrap(), "");
    let shop = top.join(ADDON).join("shop");
    assert_eq!(session.folder_of("a-root", Some(&shop)), Some(format!("{ADDON}/shop")));
    assert_eq!(session.folder_of("none", None), None);

    let (_, made) = look(&session, None);
    let origin = |path: &str| {
        let origin = session.origin(&made, path).unwrap();
        (origin.top, origin.relative, origin.in_worktree)
    };
    let worktree = std::fs::canonicalize(scratch.0.join("wt-stock")).unwrap();
    let service = format!("{ADDON}/stock/service/stock.xml");
    assert_eq!(origin(&service), (worktree, "service/stock.xml".to_string(), true));
    assert_eq!(
        origin(&format!("{ADDON}/shop/a.txt")),
        (shop, "a.txt".to_string(), false)
    );
    let beside = format!("{ADDON}/stock-more/a.txt");
    assert_eq!(origin(&beside), (top.clone(), beside.clone(), false));
    assert_eq!(origin("moq"), (top, "moq".to_string(), false));
}
