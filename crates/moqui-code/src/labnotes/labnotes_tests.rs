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

//! The O1 rows of plan 16 §8: OP-LAB-LEAK and OP-LAB-LOCAL, with the fixture recall check of §5.2.

use std::fs;
use std::path::{Path, PathBuf};

use super::*;

const SECRET: &str = "fixture-secret-0001-abcdef";

fn tree(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-labnotes-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn note(root: &Path, name: &str, body: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
}

fn dictionary() -> Dictionary {
    Dictionary::new(
        "dict-2026-12-09",
        &[
            &["outage", "incident", "downtime", "outages"],
            &["database", "postgres", "db"],
            &["memory", "oom", "out of memory"],
            &["latency", "slow", "slowness"],
            &["rollback", "revert", "roll back"],
        ],
    )
}

fn index(forbidden: Vec<PathBuf>) -> Index {
    Index::new(
        dictionary(),
        Matcher::new(&[SECRET.to_owned()]),
        Bounds::default(),
        forbidden,
    )
}

fn grant(ix: &Index, user: &str, roots: &[&str]) -> Grant {
    Grant {
        run_id: "run-1".to_owned(),
        user_id: user.to_owned(),
        roots: roots
            .iter()
            .filter_map(|r| ix.acl_generation(r).map(|g| ((*r).to_owned(), g)))
            .collect(),
    }
}

/// Canary strings: in bodies and metadata, never in names.
const CANARIES: [&str; 3] = ["CANARY-7f3a-body", "CANARY-91bc-title", "CANARY-0d22-meta"];

fn fixture(name: &str) -> (Index, PathBuf, PathBuf) {
    let base = tree(name);
    let a = base.join("ops-notes");
    let b = base.join("other-team");
    note(
        &a,
        "incidents/2026-11-db-outage.md",
        &format!(
            "---\ntitle: {}\nowner: {}\n---\nThe postgres primary went down. Downtime 14 minutes. {}\n",
            CANARIES[1], CANARIES[2], CANARIES[0]
        ),
    );
    note(
        &a,
        "incidents/2026-10-oom.md",
        "Workers ran out of memory during the import. OOM kills on node 3.\n",
    );
    note(
        &a,
        "experiments/latency-cache.md",
        "The cache cut p95 latency. Slow requests fell by half.\n",
    );
    note(
        &a,
        "design/rollback.md",
        "How to revert a bad release: roll back the image tag.\n",
    );
    note(
        &a,
        "design/unrelated.md",
        "Coffee machine schedule and the team lunch rota.\n",
    );
    note(
        &b,
        "incidents/2026-11-db-outage.md",
        "Another team's database incident write-up.\n",
    );
    note(&b, "private-plan.md", "Postgres outage plan for the other team.\n");
    let mut ix = index(vec![base.join("workspaces")]);
    ix.register("root-a", &a, &["alice", "bob"]).unwrap();
    ix.register("root-b", &b, &["carol"]).unwrap();
    ix.refresh("root-a").unwrap();
    ix.refresh("root-b").unwrap();
    (ix, a, b)
}

#[test]
fn op_lab_leak_results_carry_only_registered_names() {
    let (mut ix, _a, _b) = fixture("leak");
    let g = grant(&ix, "alice", &["root-a"]);
    let mut captured = String::new();
    for q in [
        "outage",
        "postgres downtime",
        CANARIES[0],
        CANARIES[1],
        "owner",
        "title",
        "memory",
        "coffee",
    ] {
        let names = ix.search(&g, q, 20, None).unwrap();
        captured.push_str(&result_json(&names));
    }
    for canary in CANARIES {
        assert!(!captured.contains(canary), "{canary} in {captured}");
        assert!(!format!("{:?}", ix.log()).contains(canary), "the log holds no query");
    }
    let value: serde_json::Value =
        serde_json::from_str(&result_json(&ix.search(&g, "outage", 20, None).unwrap())).unwrap();
    let items = value.as_array().unwrap();
    assert!(!items.is_empty());
    assert!(
        items
            .iter()
            .all(|v| v.as_str().is_some_and(|n| n.ends_with(".md") && !n.starts_with('/'))),
        "only root-relative name strings: {value}"
    );
    let log = ix.log().last().unwrap();
    assert_eq!(
        (log.run_id.as_str(), log.user_id.as_str(), log.count),
        ("run-1", "alice", items.len())
    );
}

#[test]
fn op_lab_local_acls_roots_and_synonyms_hold() {
    let (mut ix, a, b) = fixture("local");
    let alice = grant(&ix, "alice", &["root-a", "root-b"]);
    // synonyms and a phrase, no model
    assert_eq!(
        ix.search(&alice, "downtime", 20, None).unwrap()[0],
        "incidents/2026-11-db-outage.md"
    );
    assert_eq!(
        ix.search(&alice, "out of memory", 5, None).unwrap()[0],
        "incidents/2026-10-oom.md"
    );
    assert_eq!(ix.search(&alice, "revert", 5, None).unwrap()[0], "design/rollback.md");
    // root-b is in the grant, but alice is not a reader: zero results from it
    let names = ix.search(&alice, "postgres outage plan", 20, None).unwrap();
    assert!(!names.contains(&"private-plan.md".to_owned()), "{names:?}");
    assert_eq!(
        ix.search(&alice, "plan", 20, Some("root-b")).unwrap(),
        Vec::<String>::new()
    );
    // a root outside the grant is refused
    let bob = grant(&ix, "bob", &["root-a"]);
    assert_eq!(ix.search(&bob, "plan", 20, Some("root-b")), Err(SearchError::Invalid));
    // same name in two roots: each reader sees only its own
    let carol = grant(&ix, "carol", &["root-b"]);
    assert_eq!(
        ix.search(&carol, "database incident", 20, None).unwrap(),
        ["incidents/2026-11-db-outage.md", "private-plan.md"]
    );
    // input bounds
    assert_eq!(ix.search(&bob, "", 5, None), Err(SearchError::Invalid));
    assert_eq!(ix.search(&bob, &"x".repeat(501), 5, None), Err(SearchError::Invalid));
    assert_eq!(ix.search(&bob, "outage", 21, None), Err(SearchError::Invalid));
    assert_eq!(ix.search(&bob, "outage", 0, None), Err(SearchError::Invalid));
    // an ACL change after the grant: fixed error, no names
    ix.set_readers("root-a", &["alice"]).unwrap();
    assert_eq!(ix.search(&bob, "outage", 5, None), Err(SearchError::Revoked));
    let bob = grant(&ix, "bob", &["root-a"]);
    assert_eq!(ix.search(&bob, "outage", 5, None).unwrap(), Vec::<String>::new());
    // a revoked root gives nothing
    assert_eq!(ix.revoke("root-b"), 2);
    let carol = grant(&ix, "carol", &["root-b"]);
    assert!(carol.roots.is_empty());
    assert_eq!(ix.search(&carol, "database", 20, None).unwrap(), Vec::<String>::new());
    // a forbidden root is refused, also when it holds a forbidden mount
    let ws = a.parent().unwrap().join("workspaces/p1");
    fs::create_dir_all(&ws).unwrap();
    assert_eq!(ix.register("root-w", &ws, &["alice"]), Err(RootError::Forbidden));
    assert_eq!(
        ix.register("root-up", a.parent().unwrap(), &["alice"]),
        Err(RootError::Forbidden)
    );
    let _ = b;
}

#[test]
fn op_lab_refresh_refuses_links_and_bad_names_and_follows_hashes() {
    let base = tree("refresh");
    let root = base.join("notes");
    let outside = base.join("outside");
    note(&root, "a.md", "first outage note\n");
    note(&outside, "secret.md", "outage outside the root\n");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.join("secret.md"), root.join("link.md")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("linkdir")).unwrap();
    }
    note(&root, &format!("{SECRET}.md"), "a D77 name\n");
    let deep = vec!["d".repeat(200); 6].join("/");
    note(&root, &format!("{deep}/deep.md"), "a name over 1 KiB\n");
    note(&root, "bad\u{7}name.md", "control\n");
    note(&root, ".hidden/x.md", "hidden outage\n");
    note(&root, "not-a-note.txt", "outage\n");
    let mut ix = index(Vec::new());
    ix.register("r", &root, &["alice"]).unwrap();
    let first = ix.refresh("r").unwrap();
    assert_eq!(first.indexed, 1, "{first:?}");
    #[cfg(unix)]
    let min_skipped = 5;
    #[cfg(not(unix))]
    let min_skipped = 3;
    assert!(
        first.skipped >= min_skipped,
        "two links, the D77 name, the control name, the long name: {first:?}"
    );
    let g = grant(&ix, "alice", &["r"]);
    assert_eq!(
        ix.search(&g, "outage", 20, None).unwrap(),
        ["a.md"],
        "no link or hidden file is read"
    );

    let (hash, _, generation) = ix.identity("r", "a.md").unwrap();
    let again = ix.refresh("r").unwrap();
    assert_eq!(
        (again.indexed, again.unchanged),
        (0, 1),
        "unchanged files keep their hash"
    );
    note(&root, "a.md", "now about latency\n");
    let third = ix.refresh("r").unwrap();
    assert_eq!(third.indexed, 1);
    let (hash2, _, generation2) = ix.identity("r", "a.md").unwrap();
    assert!(hash2 != hash && generation2 > generation);
    assert_eq!(ix.search(&g, "slow", 20, None).unwrap(), ["a.md"]);
    fs::remove_file(root.join("a.md")).unwrap();
    assert_eq!(ix.refresh("r").unwrap().removed, 1, "a deleted file leaves the index");
    assert!(ix.identity("r", "a.md").is_none());

    let big = Index::new(
        dictionary(),
        Matcher::new(&[]),
        Bounds {
            max_note_bytes: 8,
            ..Bounds::default()
        },
        Vec::new(),
    );
    let mut big = big;
    note(&root, "big.md", "more than eight bytes\n");
    big.register("r", &root, &["alice"]).unwrap();
    assert!(big.identity("r", "big.md").is_none() && big.refresh("r").unwrap().skipped >= 1);
}

#[test]
fn op_lab_fixture_recall_at_20_is_at_least_90_percent() {
    let (mut ix, _a, _b) = fixture("recall");
    let g = grant(&ix, "alice", &["root-a", "root-b"]);
    // query, expected names, forbidden names (held-out paraphrases)
    let cases: &[(&str, &[&str], &[&str])] = &[
        ("db downtime", &["incidents/2026-11-db-outage.md"], &["private-plan.md"]),
        (
            "incidents with postgres",
            &["incidents/2026-11-db-outage.md"],
            &["private-plan.md"],
        ),
        ("oom kills", &["incidents/2026-10-oom.md"], &[]),
        ("slowness and caching", &["experiments/latency-cache.md"], &[]),
        ("roll back a release", &["design/rollback.md"], &[]),
        ("lunch rota", &["design/unrelated.md"], &["incidents/2026-10-oom.md"]),
        ("outages", &["incidents/2026-11-db-outage.md"], &[]),
        ("memory", &["incidents/2026-10-oom.md"], &["design/rollback.md"]),
        ("latency", &["experiments/latency-cache.md"], &[]),
        ("revert the image", &["design/rollback.md"], &[]),
    ];
    let mut hit = 0;
    let mut want = 0;
    for (query, expected, forbidden) in cases {
        let names = ix.search(&g, query, 20, None).unwrap();
        want += expected.len();
        hit += expected.iter().filter(|e| names.iter().any(|n| n == *e)).count();
        for f in *forbidden {
            assert!(!names.iter().any(|n| n == f), "{query}: {f} in {names:?}");
        }
    }
    assert!(hit * 10 >= want * 9, "recall {hit}/{want}");
}
