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

use super::{
    allowed, Draft, Edit, Edited, Entry, Heard, Item, Line, Named, NotEdited, Version, LONG, MAX_DRAFT, MAX_LINE,
    MAX_VALUE,
};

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

/// The text of a page of `tab`: what it is made of, with `p` for one that was sent to be saved and `k` for one the user kept, and
/// what the record has.
fn line(tab: &str, items: &[(Named, &str, &str)], shows: Option<&str>) -> Line {
    let item = |(name, text, flags): &(Named, &str, &str)| Item {
        name: *name,
        text: (*text).to_string(),
        posted: flags.contains('p'),
        keeps: flags.contains('k'),
    };
    Line {
        tab: tab.to_string(),
        items: items.iter().map(item).collect(),
        shows: shows.map(str::to_string),
        saved: false,
        stands: false,
    }
}

/// The same with the last that was sent to be saved known to be saved.
fn saved(mut line: Line) -> Line {
    (line.saved, line.stands) = (true, true);
    line
}

/// What a page typed in the text it read in the record.
fn typed(tab: &str, no: u64, record: &str, text: &str) -> Line {
    line(
        tab,
        &[(Named::Read, record, ""), (Named::Own(no), text, "")],
        Some(record),
    )
}

fn text_of(draft: &Draft) -> String {
    draft.text("note").unwrap_or_default()
}

const STRANGER: Version = Version {
    clock: 9,
    member: 9,
    step: 0,
};

#[test]
fn what_two_type_into_one_text_at_once_is_all_kept() {
    let mut draft = Draft::new(1);
    let from = "one two three";
    let first = draft.line("note", &typed("a", 1, from, "ONE two three")).unwrap();
    assert!(first.began.is_some() && !first.merged);
    // made in the text as the record had it, by one who has not seen the first
    let second = draft.line("note", &typed("b", 1, from, "one two three!")).unwrap();
    assert!(second.merged && second.began.is_none());
    assert_eq!(text_of(&draft), "ONE two three!");
    // in the text after the first, while the second was on its way
    let base = first.entry.version;
    let third = draft.edit("note", change(4, 3, "2"), base, ("a", 2)).unwrap();
    assert_eq!(text_of(&draft), "ONE 2 three!");
    let base = third.entry.version;
    let after = draft.edit("note", change(0, 0, "> "), base, ("a", 3)).unwrap();
    assert!(!after.merged);

    // several changes of one are each put where they belong: the last in the text first
    let base = after.entry.version;
    draft.edit("note", change(6, 1, "two"), base, ("b", 2)).unwrap();
    let several = [change(13, 1, "."), change(0, 2, "")].concat();
    draft.edit("note", several, base, ("a", 4)).unwrap();
    assert_eq!(text_of(&draft), "ONE two three.");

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
        let known = draft.line("note", &typed("a", 1, "abcdefgh", "abcdefgh")).unwrap();
        let base = known.entry.version;
        draft.edit("note", change(4, 2, "Y"), base, ("a", 2)).unwrap();
        draft.edit("note", change(at, out, put), base, ("b", 1)).unwrap();
        assert_eq!(text_of(&draft), kept, "{at} {out}");
    }
}

#[test]
fn an_edit_of_a_text_that_is_not_known_or_not_within_it_is_not_made() {
    let mut draft = Draft::new(1);
    let none = draft.edit("note", change(0, 0, "x"), STRANGER, ("a", 1));
    assert_eq!(none.unwrap_err(), NotEdited::Again);
    assert_eq!(draft.entries().count(), 0);
    let first = draft.line("note", &typed("a", 1, "a\u{1F600}", "xa\u{1F600}")).unwrap();
    let known = first.entry.version;
    for (edit, base) in [
        (change(0, 0, "x"), STRANGER),
        (change(3, 9, ""), known),
        // between the halves of one character
        (change(3, 0, "x"), known),
        (change(usize::MAX, 2, ""), known),
        // the first in the text first: the second is not where it says any more
        ([change(0, 0, "y"), change(1, 0, "z")].concat(), known),
    ] {
        assert_eq!(draft.edit("note", edit, base, ("a", 2)).unwrap_err(), NotEdited::Again);
    }
    let much = "x".repeat(MAX_VALUE);
    let edited = draft.edit("note", change(0, 0, &much), known, ("a", 2));
    assert_eq!(edited.unwrap_err(), NotEdited::Refused);
    let whole = draft.line("note", &typed("a", 2, &much, &format!("{much}y")));
    assert_eq!(whole.unwrap_err(), NotEdited::Refused);
    let many = [(Named::Read, "a", ""); 20];
    let many = draft.line("note", &line("a", &many, None));
    assert_eq!(many.unwrap_err(), NotEdited::Refused);
    assert_eq!(text_of(&draft), "xa\u{1F600}");
    // nor is a line of more texts than any page keeps
    let many: Vec<_> = (0..=MAX_LINE as u64).map(|no| (Named::Own(no), "one", "")).collect();
    let many = line("a", &many, None);
    assert!(matches!(draft.line("note", &many), Err(NotEdited::Refused)));
}

/// The record has all of a text once a page says so: the others are told, and one that another saves then begins the text
/// anew, in which no version of the one before is known.
#[test]
fn a_text_is_saved_when_the_record_has_all_of_it() {
    let mut draft = Draft::new(1);
    let ours = [(Named::Read, "three four", ""), (Named::Own(1), "two three four", "p")];
    let made = draft.line("note", &line("a", &ours, None)).unwrap();
    assert!(!made.saved);
    assert_eq!(values(&draft), [("note".to_string(), json!("two three four"))]);
    let told = draft.line("note", &saved(line("a", &ours, None))).unwrap();
    assert!(told.saved && !told.changed);
    assert!(values(&draft).is_empty());
    let again = draft.line("note", &saved(line("a", &ours, None))).unwrap();
    assert!(!again.saved, "they were told");
    let anew = draft
        .line("note", &typed("b", 1, "three four", "three one four"))
        .unwrap();
    assert_eq!(anew.began.as_deref(), Some("three four"));
    let before = draft.edit("note", change(0, 9, "zero"), told.entry.version, ("a", 2));
    assert_eq!(before.unwrap_err(), NotEdited::Again);
    assert_eq!(text_of(&draft), "three one four");
}

/// What a page saved before it came is in the record and not in the text of those here: it is put there, once, and is not
/// taken for theirs. So is what a page typed in that, whose name alone the room knows.
#[test]
fn a_saved_text_that_was_never_taken_in_is_merged_and_not_marked_as_the_record() {
    let mut draft = Draft::new(1);
    draft.line("note", &typed("a", 1, "one", "one two")).unwrap();
    // the page of the user who saved shows what they saved, and names nothing before it
    let own = line("b", &[(Named::Read, "zero one", "p")], Some("zero one"));
    let made = draft.line("note", &own).unwrap();
    assert_eq!((made.text.as_str(), made.saved), ("zero one two", false));
    assert_eq!(draft.line("note", &own).unwrap().text, "zero one two");

    let mut draft = Draft::new(1);
    draft.line("note", &typed("a", 1, "one", "one two")).unwrap();
    // typed in what was read before the room heard of that, and saved, while nobody could say what the record has
    let made = [(Named::Read, "zero one", ""), (Named::Own(1), "zero one ten", "p")];
    let first = draft.line("note", &line("b", &made, None)).unwrap();
    assert_eq!(first.text.split(' ').filter(|word| *word == "ten").count(), 1);
    let read = draft
        .line(
            "note",
            &line("c", &[(Named::Read, "zero one ten", "")], Some("zero one ten")),
        )
        .unwrap();
    let mut words: Vec<&str> = read.text.split(' ').collect();
    words.sort_unstable();
    assert_eq!(words, ["one", "ten", "two", "zero"]);
}

/// A text of the page is taken for the record's own only when it was saved: what a user types again that an older record had is
/// theirs.
#[test]
fn a_word_typed_again_that_an_older_record_had_stays() {
    let mut draft = Draft::new(1);
    let shows = |record: &str| line("b", &[(Named::Read, record, "")], Some(record));
    draft.line("note", &typed("a", 1, "one two", "one two x")).unwrap();
    // others saved without the word, and then with it, and without it again
    for record in ["one", "one two", "one"] {
        draft.line("note", &shows(record)).unwrap();
    }
    assert_eq!(text_of(&draft).trim(), "one x");
    let again = [(Named::Own(1), "one x", ""), (Named::Own(2), "one two x", "")];
    draft.line("note", &line("a", &again, None)).unwrap();
    assert_eq!(text_of(&draft).trim(), "one two x");

    // also when all of it is as that record was, and is sent to be saved
    let mut draft = Draft::new(1);
    draft.line("note", &typed("a", 1, "one two", "one")).unwrap();
    let again = [(Named::Own(1), "one", ""), (Named::Own(2), "one two", "p")];
    draft.line("note", &line("a", &again, None)).unwrap();
    assert_eq!(text_of(&draft), "one two");
}

/// Who does not fill in the form with those here saves without some words, and then with them again: they are in the text, though it
/// had them before.
#[test]
fn words_that_somebody_saves_again_come_back() {
    let mut draft = Draft::new(1);
    let (all, less) = ("Check the pump and the valve", "Check the pump");
    draft
        .line("note", &typed("a", 1, all, &format!("{all} today")))
        .unwrap();
    let mut reads = |record: &str| {
        let own = [(Named::Own(1), "Check the pump and the valve today", "")];
        draft.line("note", &line("a", &own, Some(record))).unwrap().text
    };
    assert_eq!(reads(less), "Check the pump today");
    let back = reads(all);
    assert!(back.contains("and the valve") && back.contains("today"), "{back}");
    assert_eq!(reads(all), back);

    // also when it is what one of those here saved before
    let mut draft = Draft::new(1);
    let (all_today, less_today) = (format!("{all} today"), format!("{less} today"));
    let own = [(Named::Read, all, ""), (Named::Own(1), &all_today, "p")];
    draft.line("note", &line("a", &own, None)).unwrap();
    let told = Line {
        saved: true,
        ..line("a", &own, Some(&less_today))
    };
    assert_eq!(draft.line("note", &told).unwrap().text, less_today);
    let read = line("b", &[(Named::Read, &all_today, "")], Some(&all_today));
    let read = draft.line("note", &read).unwrap();
    assert_eq!((read.text, read.entry.value), (all_today, None));
}

/// What a page saved may be read in the record by another before the room hears of it from the page: what was taken out of the
/// text since does not come back with that.
#[test]
fn a_saved_text_that_another_read_first_brings_nothing_back() {
    let mut draft = Draft::new(1);
    draft.line("note", &typed("a", 1, "one", "one x")).unwrap();
    let read = line("c", &[(Named::Read, "one two", "")], Some("one two"));
    let read = draft.line("note", &read).unwrap();
    assert_eq!(read.text, "one x two");
    draft
        .edit("note", change(5, 4, ""), read.entry.version, ("c", 1))
        .unwrap();
    let late = [(Named::Read, "one", ""), (Named::Own(1), "one two", "p")];
    draft.line("note", &line("b", &late, None)).unwrap();
    assert_eq!(text_of(&draft), "one x");

    // what a user typed and did not save is theirs, though somebody saved the same
    let typed = [(Named::Read, "one", ""), (Named::Own(1), "one two", "")];
    draft.line("note", &line("d", &typed, None)).unwrap();
    assert!(text_of(&draft).contains("two"));
}

/// What one member of a cluster has taken in the others know: a page that goes on at another brings nothing back that was taken
/// out there, neither of its own text nor of one that was read in the record.
#[test]
fn what_was_taken_in_is_known_to_all_members() {
    let (mut one, mut two) = (Draft::new(1), Draft::new(2));
    let made = one.line("note", &typed("a", 1, "one", "one two")).unwrap();
    let base = tell(&mut two, &made);
    let out = two.edit("note", change(3, 4, ""), base, ("b", 1)).unwrap();
    let own = [(Named::Read, "one", ""), (Named::Own(1), "one two", "")];
    assert!(!two.line("note", &line("a", &own, None)).unwrap().changed);
    tell(&mut one, &out);
    let more = [(Named::Own(1), "one two", ""), (Named::Own(2), "one two x", "")];
    tell(&mut two, &one.line("note", &line("a", &more, None)).unwrap());

    let read = line("c", &[(Named::Read, "zero one", "")], Some("zero one"));
    let base = tell(&mut two, &one.line("note", &read).unwrap());
    assert_eq!(text_of(&two), "zero one x");
    two.edit("note", change(0, 5, ""), base, ("b", 2)).unwrap();
    let late = [(Named::Read, "one", ""), (Named::Own(1), "zero one", "p")];
    two.line("note", &line("d", &late, None)).unwrap();
    assert_eq!(text_of(&two), "one x");
}

/// What the user kept over the record comes back into the text, once: the line that says so may come twice, after which the
/// others took it out.
#[test]
fn what_was_kept_comes_back_once() {
    let mut draft = Draft::new(1);
    draft
        .line("note", &typed("a", 1, "one two three", "one three"))
        .unwrap();
    let kept = [
        (Named::Read, "one two three", ""),
        (Named::Own(1), "one two three four", "k"),
    ];
    let kept = line("b", &kept, Some("one three"));
    draft.line("note", &kept).unwrap();
    assert_eq!(text_of(&draft), "one two three four");
    let without = [
        (Named::Own(1), "one two three four", ""),
        (Named::Own(2), "one three four", ""),
    ];
    draft.line("note", &line("c", &without, None)).unwrap();
    assert_eq!(text_of(&draft), "one three four");
    draft.line("note", &kept).unwrap();
    assert_eq!(text_of(&draft), "one three four");
}

/// What a user put in a text that nobody here read goes in alone; once it is saved all of that text comes in, with what they put
/// there once, whether the page still says what it read before or not.
#[test]
fn a_text_saved_in_one_that_is_not_known_comes_in_whole_and_once() {
    for says in [true, false] {
        let mut draft = Draft::new(1);
        draft.line("note", &typed("a", 1, "", "zero")).unwrap();
        let mut items = vec![(Named::Read, "one two", ""), (Named::Own(1), "one three two", "p")];
        draft.line("note", &line("b", &items, None)).unwrap();
        assert!(!text_of(&draft).contains("two"), "{}", text_of(&draft));
        if !says {
            items.remove(0);
        }
        let all = line("b", &items, Some("one three two"));
        let text = draft.line("note", &saved(all)).unwrap().text;
        let mut words: Vec<&str> = text.split_whitespace().collect();
        words.sort_unstable();
        assert_eq!(words, ["one", "three", "two", "zero"], "{text}, says: {says}");
    }
}

/// Also when the page changed the draft's text between its save and the word of that.
#[test]
fn a_text_saved_in_one_that_is_not_known_comes_in_after_a_change_too() {
    let mut draft = Draft::new(1);
    draft.line("note", &typed("a", 1, "", "zero")).unwrap();
    let made = [(Named::Read, "one two", ""), (Named::Own(1), "one three two", "p")];
    let made = draft.line("note", &line("b", &made, None)).unwrap();
    let version = made.entry.version;
    let end = made.text.encode_utf16().count();
    draft.edit("note", change(end, 0, " four"), version, ("b", 2)).unwrap();
    let now = format!("{} four", made.text);
    let all = [
        (Named::Own(1), "one three two", "p"),
        (Named::Draft(version), made.text.as_str(), ""),
        (Named::Own(2), now.as_str(), ""),
    ];
    let text = draft
        .line("note", &saved(line("b", &all, Some("one three two"))))
        .unwrap()
        .text;
    let mut words: Vec<&str> = text.split_whitespace().collect();
    words.sort_unstable();
    assert_eq!(words, ["four", "one", "three", "two", "zero"], "{text}");
}

/// Of a line that was sent before, in part, what is new begins after the last text that is known.
#[test]
fn a_line_goes_on_from_the_last_of_it_that_is_known() {
    let mut draft = Draft::new(1);
    let all = [
        (Named::Read, "one", ""),
        (Named::Own(1), "one two", ""),
        (Named::Own(2), "one two three", ""),
        (Named::Own(3), "two three four", ""),
    ];
    draft.line("note", &line("a", &all[..3], Some("one"))).unwrap();
    // another took out what the first two of them put
    let base = draft.entries().next().unwrap().1.version;
    draft.edit("note", change(3, 10, ""), base, ("b", 1)).unwrap();
    assert_eq!(text_of(&draft), "one");
    let made = draft.line("note", &line("a", &all, Some("one"))).unwrap();
    assert_eq!(made.text, "four");
    let made = draft.line("note", &line("a", &all, Some("one"))).unwrap();
    assert!(!made.changed, "all of it is known");
}

/// The versions of an earlier draft say nothing in this one: their texts count as those of a page that comes new.
#[test]
fn a_version_of_another_draft_is_not_known() {
    let mut draft = Draft::new(1);
    draft.line("note", &typed("a", 1, "one", "one two")).unwrap();
    let theirs = [
        (Named::Read, "one", ""),
        (Named::Before(7, STRANGER), "one three", ""),
        (Named::Own(5), "one three four", ""),
    ];
    let theirs = line("b", &theirs, None);
    assert_eq!(draft.line("note", &theirs).unwrap().text, "one two three four");
    assert!(!draft.line("note", &theirs).unwrap().changed);
    // another page has the same of that draft
    let more = [
        (Named::Read, "one", ""),
        (Named::Before(7, STRANGER), "one three", ""),
        (Named::Own(5), "one three five", ""),
    ];
    let made = draft.line("note", &line("c", &more, None)).unwrap();
    assert_eq!(made.text.matches("three").count(), 1, "{}", made.text);
    assert!(made.text.contains("five"));
}

/// A page with a text of another member, whose draft did not come here yet: no other text begins beside that before it was asked for.
#[test]
fn a_text_of_another_member_is_asked_for_before_one_begins_here() {
    let (mut one, mut two) = (Draft::new(1), Draft::new(2));
    let made = one.line("note", &typed("a", 1, "one", "one two")).unwrap();
    let moved = [
        (Named::Draft(made.entry.version), "one two", ""),
        (Named::Own(2), "one two three", ""),
    ];
    let moved = line("a", &moved, None);
    assert_eq!(two.line("note", &moved).unwrap_err(), NotEdited::Elsewhere);
    tell(&mut two, &made);
    assert_eq!(two.line("note", &moved).unwrap().text, "one two three");

    // no such draft came
    let mut two = Draft::new(2);
    two.line("note", &moved).unwrap_err();
    assert_eq!(two.line("note", &moved).unwrap().text, "one two three");
    assert_eq!(one.line("note", &moved).unwrap().text, "one two three", "its own");
}

fn hear(to: &mut Draft, edited: &Edited) -> Heard {
    let began = (edited.seed, edited.began.as_deref());
    to.hear_edit("note", edited.entry.version, began, &edited.update, &edited.news)
}

fn tell(to: &mut Draft, edited: &Edited) -> Version {
    match hear(to, edited) {
        Heard::Taken(entry) => entry.version,
        other => panic!("{other:?}"),
    }
}

/// The members of a cluster that each take edits of one text come to the same, and what the record has on one it has on all.
#[test]
fn members_that_take_edits_of_one_text_at_once_come_to_the_same_text() {
    let (mut one, mut two) = (Draft::new(1), Draft::new(2));
    let of_one = one.line("note", &typed("a", 1, "one two", "ONE two")).unwrap();
    let of_two = two.line("note", &typed("b", 1, "one two", "one two three")).unwrap();
    let base = of_two.entry.version;
    let later = two.edit("note", change(3, 1, "-"), base, ("b", 2)).unwrap();
    let at_two = tell(&mut two, &of_one);
    assert!(
        at_two > later.entry.version,
        "a version of its own, for the edits made in it"
    );
    tell(&mut one, &of_two);
    let at_one = tell(&mut one, &later);
    assert_eq!(text_of(&one), "ONE-two three");
    assert_eq!(text_of(&two), text_of(&one));
    let more = two.edit("note", change(0, 0, "> "), at_two, ("b", 3)).unwrap();
    assert!(!more.merged);
    tell(&mut one, &more);
    assert_eq!(text_of(&one), "> ONE-two three");

    // one that joins the room later has the whole document
    let mut three = Draft::new(3);
    assert!(matches!(hear(&mut three, &more), Heard::Ask));
    let (seed, state, known) = one.document("note").unwrap();
    let entry = one.entries().next().unwrap().1.clone();
    let mut takes = || three.take_document("note", &entry, (seed, &state, &known));
    assert_eq!(takes().unwrap().kind, LONG);
    assert!(takes().is_none(), "nothing new");
    assert_eq!(text_of(&three), text_of(&one));

    // a page that goes from one member to the other has its words in the text once
    let lines = [
        (Named::Read, "one two", ""),
        (Named::Own(1), "ONE two", ""),
        (Named::Own(2), "ONE two four", "p"),
    ];
    let moved = two.line("note", &line("a", &lines, None)).unwrap();
    assert_eq!(moved.text.matches("ONE").count(), 1);
    tell(&mut one, &moved);
    let again = one.line("note", &line("a", &lines, None)).unwrap();
    assert!(!again.changed, "{}", again.text);

    // one saved outside is in the text once, though pages at both read it
    let outside = |tab: &str| line(tab, &[(Named::Read, "zero one two", "")], Some("zero one two"));
    let read = one.line("note", &outside("c")).unwrap();
    tell(&mut two, &read);
    let read = two.line("note", &outside("d")).unwrap();
    assert!(!read.changed);
    assert_eq!(text_of(&two).matches("zero").count(), 1);

    // the record has the text of all: that is so on both
    let all = text_of(&two);
    let version = two.entries().next().unwrap().1.version;
    let saves = [(Named::Draft(version), all.as_str(), "p")];
    let told = two.line("note", &saved(line("b", &saves, None))).unwrap();
    assert!(told.saved);
    assert_eq!(one.saved_elsewhere("note", told.entry.version), None);
    tell(&mut one, &told);
    assert!(values(&one).is_empty() && values(&two).is_empty());
    assert!(one.saved_elsewhere("note", told.entry.version).is_some());
    assert_eq!(at_one.to_string().parse(), Ok(at_one));
}

/// An edit that did not reach another member is noticed at the next one, and the whole text brings it; and a record whose
/// text was saved as another begins anew.
#[test]
fn a_lost_edit_is_asked_for_and_a_text_saved_as_another_begins_anew() {
    let (mut one, mut two) = (Draft::new(1), Draft::new(2));
    let first = one.line("note", &typed("a", 1, "one", "one two")).unwrap();
    assert!(matches!(hear(&mut two, &first), Heard::Taken(_)));
    let base = first.entry.version;
    let lost = one.edit("note", change(7, 0, " three"), base, ("a", 2)).unwrap();
    let base = lost.entry.version;
    let next = one.edit("note", change(13, 0, " four"), base, ("a", 3)).unwrap();
    assert!(matches!(hear(&mut two, &next), Heard::Ask));
    assert_eq!(text_of(&two), "one two");
    let (seed, state, known) = one.document("note").unwrap();
    let entry = one.entries().next().unwrap().1.clone();
    two.take_document("note", &entry, (seed, &state, &known)).unwrap();
    assert_eq!(text_of(&two), "one two three four");

    // it is saved, and saved again by one who does not fill it in: a page made since begins with that
    let version = one.entries().next().unwrap().1.version;
    let saves = [(Named::Draft(version), "one two three four", "p")];
    let told = one.line("note", &saved(line("a", &saves, None))).unwrap();
    tell(&mut two, &told);
    let since = "One, two, three, four.";
    let anew = one.line("note", &typed("b", 1, since, "1, two, three, four.")).unwrap();
    assert!(anew.began.is_some() && !anew.merged);
    tell(&mut two, &anew);
    for draft in [&one, &two] {
        assert_eq!(text_of(draft), "1, two, three, four.");
    }
}
