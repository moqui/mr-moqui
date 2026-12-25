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

//! A document changed to another text: what it reads as after, and what of it stays as it was.

use yrs::updates::decoder::Decode;
use yrs::{Doc, ReadTxn, Transact, Update};

use super::super::{children, render, seed, FRAGMENT};
use super::*;

const PAGE: &str = "# Plan\n\nWe **ship** in *May*, see [the list](https://example.com/a).\n\n- one\n- two\n  - nested\n- three\n\n\
    1. first\n2. second\n\n> A quote\n>\n> of two parts\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n\n```rust\nfn main() {}\n```\n\n\
    ---\n\nThe end\\\nof it.\n";

fn page(text: &str) -> Doc {
    let doc = Doc::new();
    seed(&doc, text);
    doc
}

/// The ids of the document's top elements, by which one that stayed is told from one made anew.
fn blocks(doc: &Doc) -> Vec<String> {
    let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
    let txn = doc.transact();
    let id = |node: &XmlOut| match node {
        XmlOut::Element(node) => format!("{:?}", AsRef::<yrs::branch::Branch>::as_ref(node).id()),
        _ => String::new(),
    };
    children(&txn, &fragment).iter().map(id).collect()
}

#[test]
fn a_document_becomes_another_text_and_only_what_differs_is_another() {
    let from = render(&page(PAGE)).unwrap();
    assert_eq!(from, PAGE);
    for (was, now, made) in [
        ("*May*", "*June*", 0),
        ("- two\n", "- two and a half\n", 0),
        ("  - nested\n", "  - nested\n  - deeper\n", 0),
        ("- three\n", "", 0),
        ("| 3 | 4 |\n", "| 3 | **four** |\n| 5 | 6 |\n", 0),
        ("fn main() {}", "fn main() {\n    run();\n}", 0),
        ("# Plan", "## The plan", 0),
        ("1. first", "3. first", 0),
        ("The end\\\nof it.", "The end of it.", 0),
        ("> A quote\n>\n> of two parts\n\n", "", 0),
        ("---\n", "A new paragraph.\n\n---\n", 1),
        ("**ship** in *May*", "~~ship~~ in May", 0),
        (
            "[the list](https://example.com/a)",
            "[the list](https://example.com/b)",
            0,
        ),
    ] {
        let doc = page(PAGE);
        let before = blocks(&doc);
        assert_eq!(PAGE.matches(was).count(), 1, "{was}");
        let text = render(&page(&PAGE.replace(was, now))).unwrap();
        rewrite(&doc, &text);
        assert_eq!(render(&doc).unwrap(), text, "{was} to {now}");
        let after = blocks(&doc);
        let new = after.iter().filter(|id| !before.contains(id)).count();
        assert_eq!(new, made, "{was} to {now}");
    }
}

#[test]
fn what_someone_types_at_the_same_time_stays() {
    let doc = page(PAGE);
    let typing = Doc::new();
    let state = doc.transact().encode_state_as_update_v1(&yrs::StateVector::default());
    typing
        .transact_mut()
        .apply_update(Update::decode_v1(&state).unwrap())
        .unwrap();
    // a person changes the third item of the list and the start of the paragraph an agent changes the end of
    let before = typing.transact().state_vector();
    rewrite(
        &typing,
        &PAGE
            .replace("- three", "- three and more")
            .replace("We **ship**", "Then we **ship**"),
    );
    let typed = typing.transact().encode_state_as_update_v1(&before);
    rewrite(
        &doc,
        &PAGE.replace("- one", "- One").replace("the list", "the whole list"),
    );
    doc.transact_mut()
        .apply_update(Update::decode_v1(&typed).unwrap())
        .unwrap();
    let text = render(&doc).unwrap();
    let both = PAGE
        .replace("- three", "- three and more")
        .replace("We **ship**", "Then we **ship**")
        .replace("- one", "- One")
        .replace("the list", "the whole list");
    assert_eq!(text, both);
}

#[test]
fn an_empty_paragraph_and_marks_markdown_has_no_word_for_stay() {
    let doc = page("One.\n\nTwo.\n");
    let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
    {
        let mut txn = doc.transact_mut();
        fragment.insert(&mut txn, 1, XmlElementPrelim::empty("paragraph"));
        let XmlOut::Element(first) = fragment.get(&txn, 0).unwrap() else {
            panic!("a paragraph")
        };
        first.insert_attribute(&mut txn, "textAlign", "right");
    }
    rewrite(&doc, "One more.\n\nTwo.\n\nThree.\n");
    let txn = doc.transact();
    let nodes = children(&txn, &fragment);
    assert_eq!(nodes.len(), 4);
    let XmlOut::Element(first) = &nodes[0] else {
        panic!("a paragraph")
    };
    assert_eq!(text_attribute(&txn, first, "textAlign").as_deref(), Some("right"));
    drop(txn);
    assert_eq!(normal(&render(&doc).unwrap()), "One more.\n\nTwo.\n\nThree.\n");
}

/// A person is about to write between two lists: both, and the empty line, stay while another part is changed.
#[test]
fn two_lists_with_an_empty_paragraph_between_them_stay_two() {
    for (first, second) in [("- a\n", "- b\n"), ("1. a\n", "1. b\n")] {
        let doc = page(&format!("One.\n\n{first}\nx\n\n{second}\nTwo.\n"));
        let fragment = doc.get_or_insert_xml_fragment(FRAGMENT);
        {
            let mut txn = doc.transact_mut();
            let XmlOut::Element(between) = fragment.get(&txn, 2).unwrap() else {
                panic!("a paragraph")
            };
            let count = between.len(&txn);
            between.remove_range(&mut txn, 0, count);
        }
        let before = blocks(&doc);
        let text = normal(&render(&doc).unwrap());
        rewrite(&doc, &text.replace("Two.", "Two, changed."));
        assert_eq!(blocks(&doc), before, "{first}");
        assert!(render(&doc).unwrap().ends_with("Two, changed.\n"));
    }
}

/// Many texts one after the other, each made of the one before by a few changes at places of a fixed sequence.
#[test]
fn a_document_follows_a_long_run_of_texts() {
    let lines = [
        "Some words here.",
        "- an item",
        "- another **bold** item",
        "  - below it",
        "## A heading",
        "1. a step",
        "> quoted",
        "`code` and [a link](/x)",
        "| a | b |",
        "| --- | --- |",
        "| x | y |",
        "",
        "",
        "---",
        "```",
        "Ends\\",
    ];
    let mut turn: u64 = 7;
    let mut next = |below: usize| {
        turn = turn
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from((turn >> 33) % below as u64).unwrap()
    };
    let mut text: Vec<&str> = PAGE.lines().collect();
    let doc = page(PAGE);
    for round in 0..400 {
        for _ in 0..=next(3) {
            let at = next(text.len() + 1);
            match next(3) {
                0 if text.len() > 4 => {
                    text.remove(at.min(text.len() - 1));
                }
                _ => text.insert(at, lines[next(lines.len())]),
            }
        }
        if text.len() > 60 {
            text.truncate(20);
        }
        let wanted = normal(&text.join("\n"));
        rewrite(&doc, &wanted);
        let now = normal(&render(&doc).unwrap());
        assert_eq!(now, normal(&wanted), "round {round}: {text:?}");
    }
}

#[test]
fn two_changes_of_a_text_are_made_one_and_what_both_changed_is_told() {
    let base = "# A\n\none\n\ntwo\n\n- x\n- y\n- z\n";
    let ours = "# A\n\none changed\n\ntwo\n\n- x\n- y\n- z\n- mine\n";
    let clean = |merged: Merged| {
        assert_eq!(merged.refused, Vec::<String>::new());
        merged.text
    };
    assert_eq!(
        clean(merge(
            base,
            ours,
            "# A\n\none\n\ntwo\n\nnew\n\n- x\n- why\n- z\n- theirs\n"
        )),
        "# A\n\none changed\n\ntwo\n\nnew\n\n- x\n- why\n- z\n- mine\n- theirs\n"
    );
    assert_eq!(clean(merge(base, base, ours)), ours);
    assert_eq!(clean(merge(base, ours, base)), ours);
    assert_eq!(clean(merge(base, ours, ours)), ours, "the same change of both");
    let merged = merge(base, ours, "# A\n\none otherwise\n\ntwo\n\n- x\n- z\n");
    assert_eq!(merged.text, "# A\n\none changed\n\ntwo\n\n- x\n- z\n- mine\n");
    assert_eq!(merged.refused, ["one changed"]);
    assert_eq!(clean(merge("", "ours\n", "")), "ours\n");
    // a part of theirs taken out that ours changed within
    let merged = merge(base, ours, "# A\n\n- x\n- y\n- z\n");
    assert!(
        merged.text.contains("one changed") && merged.refused.len() == 1,
        "{merged:?}"
    );
}

/// Where nobody can be asked, what both changed is there twice, and nothing of either is lost.
#[test]
fn two_changes_of_the_same_lines_are_both_there() {
    let base = "# A\n\none\n\n- x\n- y\n\n| a |\n| --- |\n| 1 |\n";
    let ours = base.replace("one", "one, ours").replace("| 1 |", "| 2 |");
    let theirs = base
        .replace("one", "one, theirs")
        .replace("| 1 |", "| 3 |")
        .replace("- y", "- z");
    let both = "# A\n\none, ours\n\none, theirs\n\n- x\n- z\n\n| a |\n| --- |\n| 2 |\n| 3 |\n";
    assert_eq!(merge_both(Some(base), &ours, &theirs), both);
    assert_eq!(merge_both(Some(base), &ours, &ours), ours);
    assert_eq!(merge_both(Some(base), base, &theirs), theirs);
    // what one took out and the other changed stays
    let less = base.replace("one\n\n", "");
    assert!(merge_both(Some(base), &less, &theirs).contains("one, theirs"));
    assert!(merge_both(Some(base), &ours, &less).contains("one, ours"));
    // of an unknown former text, all of either
    let all = merge_both(None, "a\n\nb\n\nc\n", "a\n\nc\n\nd\n");
    assert!(
        ["a", "b", "c", "d"]
            .iter()
            .all(|line| all.lines().filter(|one| one == line).count() == 1),
        "{all}"
    );
}
