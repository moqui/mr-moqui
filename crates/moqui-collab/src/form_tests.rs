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

use serde_json::json;

use super::{allowed, Draft, Edit, Edited, Entry, Heard, MadeIn, NotEdited, Version, LONG, MAX_DRAFT, MAX_VALUE};

fn values(draft: &Draft) -> Vec<(String, serde_json::Value)> {
    draft
        .unsaved()
        .map(|(field, value, _)| (field.to_string(), value.clone()))
        .collect()
}

#[test]
fn a_save_takes_away_what_it_saved_and_nothing_typed_after() {
    let mut draft = Draft::new(0);
    let name = draft.set("name", json!("A"), "text").unwrap();
    let note = draft.set("note", json!("one"), "text").unwrap();
    draft.set("note", json!("two"), "text").unwrap();
    let saved = [
        ("name".to_string(), name),
        ("note".to_string(), note),
        ("other".to_string(), note),
    ];
    assert_eq!(draft.saved(&saved), ["name"]);
    assert_eq!(values(&draft), [("note".to_string(), json!("two"))]);
    assert_eq!(note.to_string().parse(), Ok(note));
    assert!("7".parse::<Version>().is_err() && "a-b".parse::<Version>().is_err());
}

/// Two members that hear of each other's changes in another order end with one draft, and a saved value does not come
/// back with a message that was late.
#[test]
fn members_agree_whatever_order_they_hear_in() {
    let (mut one, mut two) = (Draft::new(1), Draft::new(2));
    one.set("name", json!("from one"), "text").unwrap();
    two.set("name", json!("from two"), "text").unwrap();
    let (of_one, of_two): (Vec<_>, Vec<_>) = (copy(&one), copy(&two));
    for (field, entry) in of_two {
        one.take(&field, entry);
    }
    for (field, entry) in of_one.clone() {
        two.take(&field, entry);
    }
    assert_eq!(values(&one), values(&two));
    assert_eq!(values(&one), [("name".to_string(), json!("from two"))]);
    let version = one.entries().next().unwrap().1.version;
    one.saved(&[("name".to_string(), version)]);
    for (field, entry) in of_one {
        assert!(!one.take(&field, entry));
    }
    assert!(values(&one).is_empty());
    assert!(one.set("name", json!("again"), "text").unwrap() > version);
}

fn copy(draft: &Draft) -> Vec<(String, Entry)> {
    draft
        .entries()
        .map(|(field, entry)| (field.to_string(), entry.clone()))
        .collect()
}

#[test]
fn a_draft_holds_plain_values_and_not_too_much() {
    for value in [json!("text"), json!(["a", "b"]), json!(null), json!(true), json!(4.5)] {
        assert!(allowed(&value), "{value}");
    }
    for value in [
        json!({"a": 1}),
        json!([["a"]]),
        json!("x".repeat(MAX_VALUE + 1)),
        json!(vec!["x"; 2_000]),
    ] {
        assert!(!allowed(&value));
    }
    let mut draft = Draft::new(0);
    let long = "x".repeat(MAX_VALUE);
    let taken = (0..20)
        .filter(|at| draft.set(&format!("f{at}"), json!(long), "text").is_some())
        .count();
    assert_eq!(taken, MAX_DRAFT / MAX_VALUE);
    assert!(
        draft.set("f0", json!("short"), "text").is_some(),
        "in the place of a long one"
    );
}

fn change(at: usize, out: usize, put: &str) -> Vec<Edit> {
    let put = put.encode_utf16().collect();
    vec![Edit { at, out, put }]
}

fn text_of(draft: &Draft, field: &str) -> String {
    let found = draft.entries().find(|(name, _)| *name == field);
    found
        .and_then(|(_, entry)| entry.value.as_ref()?.as_str().map(ToString::to_string))
        .unwrap_or_default()
}

#[test]
fn what_two_type_into_one_text_at_once_is_all_kept() {
    let mut draft = Draft::new(1);
    let from = Some("one two three");
    let first = draft.edit("note", change(0, 3, "ONE"), None, from).unwrap();
    assert!(first.began && !first.merged);
    // made in the text as the record had it, by one who has not seen the first
    let second = draft.edit("note", change(13, 0, "!"), None, from).unwrap();
    assert!(second.merged && !second.began);
    assert_eq!(text_of(&draft, "note"), "ONE two three!");
    // in the text after the first, while the second was on its way
    let base = Some(first.entry.version);
    let third = draft.edit("note", change(4, 3, "2"), base, None).unwrap();
    assert_eq!(text_of(&draft, "note"), "ONE 2 three!");
    let after = draft
        .edit("note", change(0, 0, "> "), Some(third.entry.version), None)
        .unwrap();
    assert!(!after.merged);

    // several changes of one are each put where they belong: the last in the text first
    let base = Some(after.entry.version);
    draft.edit("note", change(6, 1, "two"), base, None).unwrap();
    let several = [change(13, 1, "."), change(0, 2, "")].concat();
    draft.edit("note", several, base, None).unwrap();
    assert_eq!(text_of(&draft, "note"), "ONE two three.");

    // every way two changes of one text can lie to each other: what is put is kept, and each unit is taken out once
    for (at, out, put, kept) in [
        (0, 2, "x", "xcdYgh"),
        (2, 4, "x", "abxYgh"),
        (4, 2, "x", "abcdYxgh"),
        (1, 6, "x", "axYh"),
        (3, 4, "x", "abcxYh"),
        (4, 0, "x", "abcdxYgh"),
        (6, 0, "x", "abcdYxgh"),
        (5, 3, "x", "abcdYx"),
    ] {
        let mut draft = Draft::new(1);
        let from = Some("abcdefgh");
        draft.edit("note", change(4, 2, "Y"), None, from).unwrap();
        draft.edit("note", change(at, out, put), None, from).unwrap();
        assert_eq!(text_of(&draft, "note"), kept, "{at} {out}");
    }
}

/// Another saved over a text of the draft that was saved, and a change was made in what they saved: one made in the text
/// before is not put in this, where it would take out something else.
#[test]
fn a_version_of_the_text_before_is_none_of_a_text_that_began_anew() {
    let mut draft = Draft::new(1);
    let ours = draft
        .edit("note", change(0, 0, "two "), None, Some("three four"))
        .unwrap();
    draft.saved(&[("note".to_string(), ours.entry.version)]);
    let anew = draft
        .edit("note", change(5, 0, " one"), None, Some("three four"))
        .unwrap();
    assert!(anew.began);
    let before = draft.edit("note", change(0, 9, "zero"), Some(ours.entry.version), None);
    assert_eq!(before.unwrap_err(), NotEdited::Unknown);
    assert_eq!(text_of(&draft, "note"), "three one four");
    // with the text it was made in it is known
    let saved = draft
        .edit("note", change(0, 5, "3"), Some(anew.entry.version), None)
        .unwrap();
    draft.saved(&[("note".to_string(), saved.entry.version)]);
    draft
        .edit("note", change(0, 0, "2 "), None, Some("3 one four"))
        .unwrap();
    let last = draft
        .edit("note", change(2, 3, "1"), Some(saved.entry.version), None)
        .unwrap();
    assert_eq!(last.entry.value, Some(json!("2 3 1 four")));
}

#[test]
fn an_edit_of_a_text_that_is_not_known_or_not_within_it_is_not_made() {
    let mut draft = Draft::new(1);
    let stranger = Version {
        clock: 9,
        member: 9,
        step: 0,
    };
    let none = draft.edit("note", change(0, 0, "x"), Some(stranger), None);
    assert_eq!(none.unwrap_err(), NotEdited::Unknown);
    assert_eq!(draft.entries().count(), 0);
    draft.edit("note", change(0, 0, "x"), None, Some("a\u{1F600}")).unwrap();
    for (edit, base, from) in [
        (change(0, 0, "x"), Some(stranger), None),
        (change(0, 0, "x"), None, Some("another text")),
        (change(3, 9, ""), None, Some("a\u{1F600}")),
        // between the halves of one character
        (change(2, 0, "x"), None, Some("a\u{1F600}")),
        (change(usize::MAX, 2, ""), None, Some("a\u{1F600}")),
        // the first in the text first: the second is not where it says any more
        (
            [change(0, 0, "y"), change(1, 0, "z")].concat(),
            None,
            Some("a\u{1F600}"),
        ),
    ] {
        let made = draft.edit_of("note", edit, (base, from), MadeIn::Old);
        assert_eq!(made.unwrap_err(), NotEdited::Unknown);
    }
    let much = change(0, 0, &"x".repeat(MAX_VALUE));
    assert_eq!(
        draft.edit("note", much, None, Some("a\u{1F600}")).unwrap_err(),
        NotEdited::Refused
    );
    assert_eq!(text_of(&draft, "note"), "xa\u{1F600}");
}

/// The members of a cluster that each take edits of one text come to the same, and a save on one is a save on all.
#[test]
fn members_that_take_edits_of_one_text_at_once_come_to_the_same_text() {
    let from = Some("one two");
    let (mut one, mut two) = (Draft::new(1), Draft::new(2));
    let tell = |to: &mut Draft, edited: &Edited| {
        let from = from.filter(|_| edited.began);
        match to.hear_edit("note", edited.entry.version, edited.seed, from, &edited.update) {
            Heard::Taken(entry) => entry.version,
            other => panic!("{other:?}"),
        }
    };
    let of_one = one.edit("note", change(0, 3, "ONE"), None, from).unwrap();
    let of_two = two.edit("note", change(7, 0, " three"), None, from).unwrap();
    let later = two
        .edit("note", change(3, 1, "-"), Some(of_two.entry.version), None)
        .unwrap();
    let at_two = tell(&mut two, &of_one);
    assert!(
        at_two > later.entry.version,
        "a version of its own, for the edits made in it"
    );
    tell(&mut one, &of_two);
    let at_one = tell(&mut one, &later);
    assert_eq!(text_of(&one, "note"), "ONE-two three");
    assert_eq!(text_of(&two, "note"), text_of(&one, "note"));
    let more = two.edit("note", change(0, 0, "> "), Some(at_two), None).unwrap();
    assert!(!more.merged);
    tell(&mut one, &more);
    assert_eq!(text_of(&one, "note"), "> ONE-two three");

    // one that joins the room later has the whole document
    let mut three = Draft::new(3);
    assert!(matches!(
        three.hear_edit("note", more.entry.version, more.seed, None, &more.update),
        Heard::Ask
    ));
    let (seed, state) = one.document("note").unwrap();
    let entry = one.entries().next().unwrap().1.clone();
    let taken = three.take_document("note", &entry, seed, &state).unwrap();
    assert_eq!(
        (text_of(&three, "note"), taken.kind.as_str()),
        (text_of(&one, "note"), LONG)
    );
    assert!(
        three.take_document("note", &entry, seed, &state).is_none(),
        "nothing new"
    );

    let saved = [("note".to_string(), entry.version)];
    assert_eq!(one.saved(&saved), ["note"]);
    let there = [("note".to_string(), entry.version.elsewhere())];
    assert_eq!(two.saved(&there), ["note"]);
    assert_eq!(at_one.to_string().parse(), Ok(at_one));
    // typing goes on in the text that was saved
    let base = Some(two.entries().next().unwrap().1.version);
    two.edit("note", change(0, 2, ""), base, None).unwrap();
    assert_eq!(values(&two), [("note".to_string(), json!("ONE-two three"))]);
}

/// An edit that did not reach another member is noticed at the next one, and the whole text brings it; and a record whose
/// text was saved as another begins anew.
#[test]
fn a_lost_edit_is_asked_for_and_a_text_saved_as_another_begins_anew() {
    let from = Some("one");
    let (mut one, mut two) = (Draft::new(1), Draft::new(2));
    let first = one.edit("note", change(3, 0, " two"), None, from).unwrap();
    let hear = |two: &mut Draft, edited: &Edited, from: Option<&str>| {
        two.hear_edit("note", edited.entry.version, edited.seed, from, &edited.update)
    };
    assert!(matches!(hear(&mut two, &first, from), Heard::Taken(_)));
    let lost = one
        .edit("note", change(7, 0, " three"), Some(first.entry.version), None)
        .unwrap();
    let next = one
        .edit("note", change(13, 0, " four"), Some(lost.entry.version), None)
        .unwrap();
    assert!(matches!(hear(&mut two, &next, None), Heard::Ask));
    assert_eq!(text_of(&two, "note"), "one two");
    let (seed, state) = one.document("note").unwrap();
    let entry = one.entries().next().unwrap().1.clone();
    two.take_document("note", &entry, seed, &state).unwrap();
    assert_eq!(text_of(&two, "note"), "one two three four");

    // the service that saved it wrote it another way, and a page made since begins with that
    let version = [("note".to_string(), entry.version)];
    one.saved(&version);
    two.saved(&[("note".to_string(), entry.version.elsewhere())]);
    let since = Some("One, two, three, four.");
    let anew = one.edit("note", change(0, 3, "1"), None, since).unwrap();
    assert!(anew.began && !anew.merged);
    assert!(matches!(hear(&mut two, &anew, since), Heard::Taken(_)));
    for draft in [&one, &two] {
        assert_eq!(text_of(draft, "note"), "1, two, three, four.");
    }
    // while something unsaved is in it, it is the text of all
    let stranger = one.edit_of("note", change(0, 0, "x"), (None, Some("another")), MadeIn::Old);
    assert_eq!(stranger.unwrap_err(), NotEdited::Unknown);
}
