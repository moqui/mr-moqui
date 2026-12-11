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

//! K6a memory cases: revision and replacement, index byte limits, linter rules, and the index projection.

use std::collections::BTreeSet;

use super::{
    delete, fit_index, lint, parse, read_id, read_slug, render_index, save, MemoryRefusal, Save, HEADING, INDEX_MAX,
};
use crate::state_lease::tests::facade;

const T: i64 = 1_800_000_000_000;

fn acls(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

fn doc(slug: &str, summary: &str) -> String {
    format!("---\nslug: {slug}\ntitle: The {slug}\nsummary: {summary}\n---\nBody of {slug}.\n")
}

fn create(facade: &moqui_core::entity::EntityFacade, slug: &str, acl: &BTreeSet<String>, at: i64) -> super::Saved {
    let text = doc(slug, &format!("about {slug}"));
    save(
        facade,
        &Save {
            scope_kind: "root",
            scope_id: "W",
            doc_id: None,
            expected: 0,
            text: &text,
            user_id: "U1",
            source_acl_ids: acl,
        },
        at,
    )
    .unwrap()
    .unwrap()
}

#[test]
fn the_parser_checks_each_rule() {
    assert!(parse(&doc("a-1", "s")).is_ok());
    let cases = [
        ("---\nslug: a\ntitle: t\nsummary: s\n---\nx", "final-lf"),
        ("---\r\nslug: a\ntitle: t\nsummary: s\n---\nx\n", "crlf"),
        ("slug: a\n", "frontmatter"),
        ("---\nslug: A\ntitle: t\nsummary: s\n---\n", "slug"),
        (
            "---\nslug: a\nslug: b\ntitle: t\nsummary: s\n---\n",
            "frontmatter-repeat",
        ),
        ("---\nslug: a\ntitle: t\n---\n", "frontmatter-missing"),
        (
            "---\nslug: a\ntitle: t\nsummary: s\nowner: me\n---\n",
            "frontmatter-key",
        ),
    ];
    for (text, rule) in cases {
        assert_eq!(parse(text), Err(MemoryRefusal::Malformed(rule)), "{text:?}");
    }
    let long_title = format!("---\nslug: a\ntitle: {}\nsummary: s\n---\n", "t".repeat(81));
    assert_eq!(parse(&long_title), Err(MemoryRefusal::Malformed("title")));
    let long_slug = format!("---\nslug: {}\ntitle: t\nsummary: s\n---\n", "a".repeat(65));
    assert_eq!(parse(&long_slug), Err(MemoryRefusal::Malformed("slug")));
    assert_eq!(
        parse(&format!("{}{}", doc("a", "s"), "x".repeat(32 * 1024))),
        Err(MemoryRefusal::TooLarge)
    );
}

#[test]
fn each_lint_rule_has_a_failing_fixture_fenced_or_not() {
    let fixtures = [
        ("-----BEGIN RSA PRIVATE KEY-----\nabc\n", "private-key"),
        ("key AKIAABCDEFGHIJKLMNOP here", "aws-access-key"),
        ("```\nghp_abcdefghijklmnopqrstuvwxyz0123456789\n```", "github-token"),
        ("xoxb-1234567890-abc", "slack-token"),
        ("sk-abcdefghijklmnopqrstuvwx", "api-key"),
    ];
    for (text, rule) in fixtures {
        assert_eq!(lint(text), vec![rule], "{text:?}");
    }
    assert!(lint("AKIA is a prefix; sk- too; ghp_short").is_empty());
    let facade = facade();
    let text = format!("{}AKIAABCDEFGHIJKLMNOP\n", doc("leak", "s"));
    let acl = acls(&["acl-root"]);
    let refused = save(
        &facade,
        &Save {
            scope_kind: "root",
            scope_id: "W",
            doc_id: None,
            expected: 0,
            text: &text,
            user_id: "U1",
            source_acl_ids: &acl,
        },
        T,
    )
    .unwrap();
    assert_eq!(refused, Err(MemoryRefusal::Lint(vec!["aws-access-key"])));
    // the refused text is not stored
    assert_eq!(read_slug(&facade, "root", "W", "leak", &acl).unwrap(), None);
}

#[test]
fn two_writes_of_one_revision_give_one_success_and_slugs_stay_unique() {
    let facade = facade();
    let acl = acls(&["acl-root"]);
    let first = create(&facade, "style", &acl, T);
    assert_eq!((first.revision, first.index_revision), (1, 1));
    let edit = |text: &str, expected: i64| {
        save(
            &facade,
            &Save {
                scope_kind: "root",
                scope_id: "W",
                doc_id: Some(&first.doc_id),
                expected,
                text,
                user_id: "U1",
                source_acl_ids: &acl,
            },
            T + 1,
        )
        .unwrap()
    };
    let won = edit(&doc("style", "tabs"), 1).unwrap();
    assert_eq!(won.revision, 2);
    assert_eq!(
        edit(&doc("style", "spaces"), 1),
        Err(MemoryRefusal::Conflict { revision: 2 })
    );
    // a rename to a taken slug fails; a rename to a free one moves the slug
    create(&facade, "naming", &acl, T + 2);
    assert_eq!(edit(&doc("naming", "x"), 2), Err(MemoryRefusal::SlugTaken));
    edit(&doc("style-guide", "tabs"), 2).unwrap();
    assert_eq!(read_slug(&facade, "root", "W", "style", &acl).unwrap(), None);
    assert_eq!(
        read_slug(&facade, "root", "W", "style-guide", &acl).unwrap().unwrap()["revision"],
        3
    );
    // a delete at a stale revision fails; then a delete frees the slug
    assert_eq!(
        delete(&facade, "root", "W", &first.doc_id, 2, T + 3).unwrap(),
        Err(MemoryRefusal::Conflict { revision: 3 })
    );
    delete(&facade, "root", "W", &first.doc_id, 3, T + 3).unwrap().unwrap();
    create(&facade, "style-guide", &acl, T + 4);
    // another scope does not see this scope's documents
    assert_eq!(read_slug(&facade, "root", "OTHER", "naming", &acl).unwrap(), None);
}

#[test]
fn a_denied_slug_looks_absent_and_the_index_shows_only_its_id() {
    let facade = facade();
    let open = acls(&["acl-root"]);
    let private = acls(&["acl-root", "acl-u2"]);
    create(&facade, "shared", &open, T);
    let hidden = create(&facade, "secret-plan", &private, T + 1);
    assert_eq!(read_slug(&facade, "root", "W", "secret-plan", &open).unwrap(), None);
    assert_eq!(read_slug(&facade, "root", "W", "no-such", &open).unwrap(), None);
    let denied = read_id(&facade, "root", "W", &hidden.doc_id, &open).unwrap().unwrap();
    assert_eq!(denied["restricted"], true);
    assert!(denied.get("title").is_none());
    let index = render_index(&facade, "root", "W", &open, INDEX_MAX).unwrap();
    assert_eq!(
        index,
        format!("{HEADING}- [[shared]] — about shared\n- restricted {}\n", hidden.doc_id)
    );
    assert!(!index.contains("secret"));
    let full = render_index(&facade, "root", "W", &private, INDEX_MAX).unwrap();
    assert!(
        full.starts_with(&format!("{HEADING}- [[secret-plan]]")),
        "newest first: {full}"
    );
}

#[test]
fn the_index_keeps_whole_lines_within_the_byte_limit() {
    // multi-byte summaries at the exact boundary and one byte over
    let lines: Vec<String> = (0..200)
        .map(|n| format!("- [[d{n:03}]] — ünïcödé summary {n:03}\n"))
        .collect();
    for budget in [INDEX_MAX, 1000, 999, 100, HEADING.len(), 3] {
        let out = fit_index(&lines, budget);
        assert!(out.len() <= budget, "{budget}: {}", out.len());
        assert!(out.is_empty() || out.starts_with(HEADING));
        for line in out.lines().skip(2) {
            assert!(
                lines.contains(&format!("{line}\n")) || line.contains("more not shown"),
                "{line:?}"
            );
        }
    }
    let exact: String = lines[..3].concat();
    assert_eq!(
        fit_index(&lines[..3], HEADING.len() + exact.len()),
        format!("{HEADING}{exact}")
    );
    let out = fit_index(&lines[..3], HEADING.len() + exact.len() - 1);
    assert!(out.ends_with("more not shown; list the scope to see them.\n"));
}
