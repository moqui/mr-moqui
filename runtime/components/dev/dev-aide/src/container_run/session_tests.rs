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

use super::{told, Session, Worktree};
use crate::container_run::tree::tests::{checkout, git, git_in, Scratch, ADDON};
use crate::container_run::tree::{Made, Swap, TreeCopy};

/// The session of `scratch`'s checkout with a worktree of each of `mains`, named `wt-<name>` there.
fn session(scratch: &Scratch, mains: &[&str]) -> Session {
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

fn commit(dir: &Path) {
    git_in(dir, &["add", "."]);
    git_in(dir, &["commit", "-q", "-m", "Change"]);
}

/// What a worktree changes is all that differs from where it left the main tree, in a commit of its own or in none, and not
/// what the main tree did since; the answer names the worktrees that are in the tree alone.
#[test]
fn what_a_worktree_changes_is_found_committed_or_not() {
    let scratch = Scratch::new("session-changed");
    let session = session(&scratch, &["stock", "other", "app"]);
    let changed = |component: Option<&str>| session.changed(&git(), &look(&session, component).1).unwrap();
    // `shop` needs `stock` and not `other`
    assert_eq!(
        told(&changed(Some("shop"))),
        "worktree of stock, no file changed; worktree of app, no file changed"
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
    assert_eq!(found[0].files, ["Cargo.toml", "service/stock.xml", "src/data.json"]);
    assert_eq!(found[0].built, ["Cargo.toml", "src/data.json"], "beside a Cargo file");
    assert_eq!(found[1].files, ["crates/a/README.md", "moq"]);
    assert_eq!(found[1].built, ["crates/a/README.md"]);
    assert_eq!(
        told(&found),
        "worktree of stock, 3 files changed; worktree of app, 2 files changed"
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
