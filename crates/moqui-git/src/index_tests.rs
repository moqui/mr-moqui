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

use gix::objs::tree::EntryKind;
use gix::objs::Kind;

use super::super::ops::{commit, Author, Edit};
use super::super::store::MemoryStore;
use super::*;

fn path(text: &str) -> Vec<String> {
    text.split('/').map(str::to_string).collect()
}

fn author(user: &str) -> Author {
    Author {
        name: user.to_string(),
        email: format!("{user}@example.com"),
        user_id: Some(user.to_string()),
        seconds: None,
    }
}

/// One commit of `edits`: `(path, Some(text))` writes, `(path, None)` removes, by `user` with `message`.
fn change(store: &MemoryStore, user: &str, message: &str, edits: &[(&str, Option<&str>)]) -> ObjectId {
    let edits: Vec<Edit> = edits
        .iter()
        .map(|(at, text)| match text {
            Some(text) => Edit::Put(
                path(at),
                EntryKind::Blob,
                store.write(Kind::Blob, text.as_bytes()).unwrap(),
            ),
            None => Edit::Remove(path(at)),
        })
        .collect();
    commit(store, "main", &author(user), |_| {
        Ok(Some((edits.clone(), message.to_string())))
    })
    .unwrap()
    .unwrap()
}

/// A move: the entry at `from` put at `to` and `from` removed, in one commit.
fn rename(store: &MemoryStore, user: &str, from: &str, to: &str) -> ObjectId {
    let head = ops::head(store, "main").unwrap().unwrap();
    let (mode, id) = ops::resolve(store, &head.tree, &path(from)).unwrap().unwrap();
    commit(store, "main", &author(user), |_| {
        Ok(Some((
            vec![Edit::Remove(path(from)), Edit::Put(path(to), mode.kind(), id)],
            format!("Move {from} to {to}"),
        )))
    })
    .unwrap()
    .unwrap()
}

/// Bring `index` to `head`, with time for it.
fn bring(index: &SharedIndex, store: &MemoryStore, head: &ObjectId, base: Option<&SharedIndex>) {
    let until = Instant::now() + Duration::from_secs(60);
    assert!(index.bring(store, head, base, &Builds::new(1), until).unwrap());
}

fn indexed(store: &MemoryStore, head: &ObjectId) -> SharedIndex {
    let index = SharedIndex::default();
    bring(&index, store, head, None);
    index
}

fn commits(index: &SharedIndex) -> usize {
    moqui_lib::sync::lock(&index.state).index.commits.len()
}

/// The last commit that changed `path` as of the commit `head`.
fn last(index: &SharedIndex, head: &ObjectId, path: &str) -> Option<ObjectId> {
    index
        .read(head, |index, at| index.last_changes(at, &[path.to_string()]))?
        .pop()?
        .map(|commit| commit.info.id)
}

#[test]
fn last_changes_are_per_path_with_their_commit_user_and_note() {
    let store = MemoryStore::default();
    let first = change(
        &store,
        "alice",
        "Add notes",
        &[("notes/a.md", Some("a1")), ("top.txt", Some("t"))],
    );
    let second = change(&store, "bob", "Bob's b", &[("notes/b.md", Some("b1"))]);
    let head = ops::head(&store, "main").unwrap().unwrap();
    let index = indexed(&store, &head.id);
    let last = |at: &str| last(&index, &head.id, at);
    assert_eq!(last("notes/a.md"), Some(first));
    assert_eq!(last("top.txt"), Some(first));
    assert_eq!(last("notes/b.md"), Some(second));
    assert_eq!(
        last("notes"),
        Some(second),
        "a folder's last change is the newest under it"
    );
    assert_eq!(last(""), Some(second));
    assert_eq!(last("missing.txt"), None);
    let version = index
        .read(&head.id, |index, at| {
            let found = index.last_changes(at, &["notes/b.md".to_string()]);
            found[0].as_ref().unwrap().version(None)
        })
        .unwrap();
    assert_eq!(version.user_id.as_deref(), Some("bob"));
    assert_eq!(version.note.as_deref(), Some("Bob's b"));
}

#[test]
fn an_index_advances_in_place_and_rebuilds_when_the_branch_is_replaced() {
    let store = MemoryStore::default();
    let first = change(&store, "alice", "one", &[("a.txt", Some("1"))]);
    let index = indexed(&store, &first);
    let before = index.bytes();
    let next = change(&store, "bob", "two", &[("a.txt", Some("2"))]);
    bring(&index, &store, &next, None);
    assert_eq!(commits(&index), 2);
    assert!(index.bytes() > before);
    assert_eq!(last(&index, &next, "a.txt"), Some(next));
    // the older commit is still answered for as it was
    bring(&index, &store, &first, None);
    assert_eq!(last(&index, &first, "a.txt"), Some(first));
    assert_eq!(commits(&index), 2);
    // a head whose line does not hold the old head (a replaced branch) is indexed anew
    let other = MemoryStore::default();
    let replaced = change(&other, "carol", "elsewhere", &[("z.txt", Some("z"))]);
    let tree = ops::read_commit(&other, &replaced).unwrap().tree;
    let blob = ops::resolve(&other, &tree, &path("z.txt")).unwrap().unwrap().1;
    for (id, kind) in [(&blob, Kind::Blob), (&tree, Kind::Tree), (&replaced, Kind::Commit)] {
        store.write(kind, &ops::object(&other, id, kind).unwrap()).unwrap();
    }
    bring(&index, &store, &replaced, None);
    assert_eq!(commits(&index), 1);
    assert_eq!(last(&index, &replaced, "a.txt"), None);
    assert_eq!(last(&index, &replaced, "z.txt"), Some(replaced));
}

/// A branch's index has its own commits, and joins the default branch's at the commit it left it.
#[test]
fn the_index_of_another_branch_holds_only_its_own_commits() {
    let store = MemoryStore::default();
    let first = change(&store, "alice", "one", &[("a.txt", Some("1")), ("b.txt", Some("1"))]);
    let second = change(&store, "alice", "two", &[("b.txt", Some("2"))]);
    let side = change(&store, "bob", "side", &[("side/c.txt", Some("c"))]);
    let main = indexed(&store, &second);
    let index = SharedIndex::default();
    bring(&index, &store, &side, Some(&main));
    assert_eq!(commits(&index), 1);
    assert_eq!(index.read(&side, |index, _| index.joins), Some(Some(second)));
    assert_eq!(last(&index, &side, "side"), Some(side));
    assert_eq!(last(&index, &side, "a.txt"), None, "the default branch's index has it");
    assert_eq!(last(&main, &second, "a.txt"), Some(first));
}

/// With no time to build it an index is not ready; the next call, with time, has it.
#[test]
fn an_index_not_ready_in_time_is_ready_later() {
    let store = MemoryStore::default();
    let head = change(&store, "alice", "one", &[("a.txt", Some("1"))]);
    let index = SharedIndex::default();
    let builds = Builds::new(1);
    assert!(!index.bring(&store, &head, None, &builds, Instant::now()).unwrap());
    assert_eq!(last(&index, &head, "a.txt"), None);
    bring(&index, &store, &head, None);
    assert_eq!(last(&index, &head, "a.txt"), Some(head));
}

/// Builds take turns, and a turn is free again when its holder is done.
#[test]
fn builds_take_turns() {
    let builds = Builds::new(1);
    let turn = builds.turn(Instant::now());
    assert!(turn.is_some());
    assert!(builds.turn(Instant::now()).is_none());
    drop(turn);
    assert!(builds.turn(Instant::now()).is_some());
}

/// Those who ask for one index at once share it.
#[test]
fn one_index_is_shared_by_those_who_ask_at_once() {
    let store = MemoryStore::default();
    for text in ["1", "2", "3"] {
        change(&store, "alice", text, &[("a.txt", Some(text))]);
    }
    let head = ops::head(&store, "main").unwrap().unwrap().id;
    let index = SharedIndex::default();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                bring(&index, &store, &head, None);
                assert_eq!(last(&index, &head, "a.txt"), Some(head));
            });
        }
    });
    assert_eq!(commits(&index), 3);
}

#[test]
fn history_follows_an_exact_move_and_a_directory_move() {
    let store = MemoryStore::default();
    let v1 = change(&store, "alice", "v1", &[("docs/plan.md", Some("one\n"))]);
    let v2 = change(&store, "bob", "v2", &[("docs/plan.md", Some("two\n"))]);
    let moved = rename(&store, "alice", "docs/plan.md", "archive/plan-2026.md");
    let v3 = change(&store, "carol", "v3", &[("archive/plan-2026.md", Some("three\n"))]);
    let folder = rename(&store, "bob", "archive", "old");
    let head = ops::head(&store, "main").unwrap().unwrap();
    let index = indexed(&store, &head.id);
    let versions = index
        .read(&head.id, |index, at| index.versions(at, "old/plan-2026.md"))
        .unwrap();
    let names: Vec<String> = versions
        .iter()
        .map(|(version, _)| version.version_name.clone())
        .collect();
    assert_eq!(
        names,
        [folder, v3, moved, v2, v1].map(|id| id.to_string()),
        "the moves are versions, and the history goes on at the old paths"
    );
    assert_eq!(versions[4].0.previous_version_name, None);
    assert_eq!(
        versions[0].0.previous_version_name.as_deref(),
        Some(v3.to_string().as_str())
    );
    let oldest = ops::object(&store, &versions[4].1.blob, Kind::Blob).unwrap();
    assert_eq!(oldest, b"one\n");
    // a file removed and added again keeps its older versions; the removal is not one
    change(&store, "alice", "gone", &[("x.txt", Some("x1"))]);
    change(&store, "alice", "rm", &[("x.txt", None)]);
    change(&store, "alice", "back", &[("x.txt", Some("x2"))]);
    let head = ops::head(&store, "main").unwrap().unwrap();
    let index = indexed(&store, &head.id);
    let notes: Vec<Option<String>> = index
        .read(&head.id, |index, at| index.versions(at, "x.txt"))
        .unwrap()
        .into_iter()
        .map(|(version, _)| version.note)
        .collect();
    assert_eq!(notes, [Some("back".to_string()), Some("gone".to_string())]);
}

#[test]
fn the_log_under_a_folder_lists_the_commits_and_paths_there() {
    let store = MemoryStore::default();
    change(
        &store,
        "alice",
        "a",
        &[("team/a.md", Some("a")), ("other.txt", Some("o"))],
    );
    change(&store, "bob", "b", &[("other.txt", Some("o2"))]);
    change(
        &store,
        "carol",
        "c",
        &[("team/sub/c.md", Some("c")), ("team/a.md", Some("a2"))],
    );
    let head = ops::head(&store, "main").unwrap().unwrap();
    let index = indexed(&store, &head.id);
    let log = |path: &str, limit: usize| index.read(&head.id, |index, at| index.log(at, path, limit)).unwrap();
    let summary: Vec<(Option<String>, Vec<String>)> = log("team", 10)
        .into_iter()
        .map(|(version, paths)| (version.note, paths))
        .collect();
    assert_eq!(
        summary,
        [
            (Some("c".to_string()), vec!["a.md".to_string(), "sub/c.md".to_string()]),
            (Some("a".to_string()), vec!["a.md".to_string()]),
        ]
    );
    assert_eq!(log("", 1).len(), 1, "the limit applies");
    assert_eq!(
        log("team/a.md", 10)[0].1,
        [String::new()],
        "a file's own change has the empty path"
    );
}
