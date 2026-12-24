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

use super::{allowed, Draft, Entry, Version, MAX_DRAFT, MAX_VALUE};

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
