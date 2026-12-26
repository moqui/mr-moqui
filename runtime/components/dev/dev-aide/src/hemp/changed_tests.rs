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
use super::*;
use crate::overview::{Activity, Item, Outline, Story};

fn shown(parts: &[Part]) -> String {
    parts
        .iter()
        .map(|part| {
            if part.changed {
                format!("[{}]", part.text)
            } else {
                part.text.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn the_words_that_differ_are_marked_in_both_sentences() {
    let (was, now) = words(
        "When all items are picked, Packer packs the shipment.",
        "When all items are checked, Packer packs and labels the shipment.",
    );
    assert_eq!(shown(&was), "When all items are [picked,] Packer packs the shipment.");
    assert_eq!(
        shown(&now),
        "When all items are [checked,] Packer packs [and labels] the shipment."
    );
    let (was, now) = words("", "Packer packs.");
    assert_eq!((shown(&was).as_str(), shown(&now).as_str()), ("", "[Packer packs.]"));
}

#[test]
fn the_links_changed_since_are_counted_by_activity_and_by_item() {
    let activity = |id: &str, pin: &str| Activity {
        reference: format!("my-site:story/Fulfil#{id}"),
        pin: pin.into(),
        ..Activity::default()
    };
    let link = |id: &str, pin: &str| (format!("my-site:story/Fulfil#{id}"), pin.to_string());
    let sets = [HempSet {
        component: "my-site".into(),
        stories: vec![Story {
            reference: "my-site:story/Fulfil".into(),
            activities: vec![activity("a1aaa", "11111111"), activity("a2aaa", "22222222")],
            ..Story::default()
        }],
        outlines: vec![Outline {
            // one changed, one as it was, and one to an activity that is not there: that is broken, not changed
            pins: vec![
                link("a1aaa", "00000000"),
                link("a2aaa", "22222222"),
                link("a3aaa", "00000000"),
            ],
            ..Outline::default()
        }],
        statements: vec![Item {
            pins: vec![link("a1aaa", "00000000")],
            ..Item::default()
        }],
        ..HempSet::default()
    }];
    let pins = Pins::new(&sets);
    assert_eq!(pins.to("my-site:story/Fulfil#a1aaa"), 2);
    assert_eq!(pins.to("my-site:story/Fulfil#a2aaa"), 0);
    assert_eq!(pins.changed(&sets[0].outlines[0].pins), 1);
}

#[test]
fn still_fits_confirms_the_links_named_and_no_other() {
    let text = "<screen-outline title=\"Pack\"><section id=\"s1aaa\"><element id=\"e1aaa\">\
        <link type=\"designs\" ref=\"story/Fulfil#a1aaa\" pin=\"00000000\"/><link type=\"designs\" ref=\"story/Fulfil#a2aaa\" pin=\"00000000\"/></element>\
        <element id=\"e2aaa\"><link type=\"designs\" ref=\"story/Fulfil#a1aaa\" pin=\"00000000\"/></element></section></screen-outline>";
    let named = |from: &str, to: &str| {
        let confirmed = Confirmed {
            from: from.into(),
            kind: "designs".into(),
            to: to.into(),
            seen: "11111111".into(),
        };
        (
            Reference::parse(from).unwrap(),
            confirmed,
            Reference::parse(to).unwrap(),
        )
    };
    let links = [
        named("my-site:outline/Pack#e1aaa", "my-site:story/Fulfil#a1aaa"),
        // one gone since is left
        named("my-site:outline/Pack#e2aaa", "my-site:story/Fulfil#a9aaa"),
    ];
    let present = |to: &Reference| to.clone();
    let pins = confirmed_pins(text, "my-site", &links, &present).unwrap();
    let new = pinned::write(text, &pins).unwrap();
    assert_eq!(new, text.replacen("pin=\"00000000\"", "pin=\"11111111\"", 1));
    // confirmed already: nothing to write
    assert!(confirmed_pins(&new, "my-site", &links, &present).unwrap().is_empty());
}
