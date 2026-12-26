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

use std::collections::HashMap;

use super::*;
use moqui_lib::xml_edit::outline;

const OUTLINE: &str = r#"<screen-outline title="Pack">
    <!-- packing -->
    <section id="s1aa"><element id="e3m9">
        <link type="designs" ref="story/Fulfil#a7k2"  pin="11111111"/>
        <link type="designs" ref="other:story/Ship#a1b2"/>
        <link type="target" ref="outline/Ship"/>
        <field id="f2rd"><link type="maps" artifact="field:a.B.c"/></field>
    </element>
    <element><link type="designs" ref="story/Fulfil#a7k2"/></element>
    <element id="e0ld" removed="true"><link type="designs" ref="story/Fulfil#a7k2"/></element></section>
</screen-outline>
"#;

fn reference(text: &str) -> Reference {
    Reference::parse(text).unwrap()
}

/// What `settle` makes of the change: each pin it writes, by its link's line.
fn settled(before: Option<&str>, after: &str, moves: &[(&str, &str)], now: &[(&str, &str)]) -> Vec<(usize, String)> {
    let now: HashMap<Reference, &str> = now.iter().map(|(to, pin)| (reference(to), *pin)).collect();
    // the story Fulfil was Whole
    let present = |to: &Reference| {
        let mut to = to.clone();
        if to.path == "story/Whole" {
            to.path = "story/Fulfil".into();
        }
        to
    };
    let of = |text: &str| links_of(&outline(text).unwrap(), "my-site");
    let gone = taken(before.map(of).unwrap_or_default(), &of(after), &|was, now| {
        present(was) == present(now)
    });
    let known = Known {
        moved: &|from| {
            moves
                .iter()
                .find(|(old, _)| reference(old) == *from)
                .map_or_else(|| from.clone(), |(_, new)| reference(new))
        },
        present: &present,
        // the pin gone0000 is of a link of another file
        had: &|to, pin| {
            let was = |link: &PinLink| link.pin.as_deref() == Some(pin) && present(&link.target) == present(to);
            pin == "gone0000" || gone.iter().any(was)
        },
        now: &|to| now.get(to).map(ToString::to_string),
        renewed: &|_, pin| (pin == "11111111").then(|| "22222222".to_string()),
    };
    let before = before.map(|text| Before {
        component: "my-site",
        text,
    });
    let pins = settle(before, after, "my-site", &known).unwrap();
    let links = links_of(&outline(after).unwrap(), "my-site");
    pins.into_iter()
        .map(|(path, pin)| (links.iter().find(|link| link.path == path).unwrap().line, pin))
        .collect()
}

#[test]
fn the_links_that_take_a_pin_are_those_the_index_reads_of_a_type_that_has_one() {
    let links = links_of(&outline(OUTLINE).unwrap(), "my-site");
    let found: Vec<(Option<&str>, String, Option<&str>, bool)> = links
        .iter()
        .map(|link| {
            (
                link.item.as_deref(),
                link.target.to_string(),
                link.pin.as_deref(),
                link.record,
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (
                Some("e3m9"),
                "my-site:story/Fulfil#a7k2".to_string(),
                Some("11111111"),
                false
            ),
            (Some("e3m9"), "other:story/Ship#a1b2".to_string(), None, false),
            (Some("e0ld"), "my-site:story/Fulfil#a7k2".to_string(), None, true),
        ]
    );
    // a process outline's are the file's own
    let process = r#"<process-outline><link type="designs" ref="story/Fulfil#a7k2"/><step id="t1aa"><link type="code" file="a.rs"/></step></process-outline>"#;
    let links = links_of(&outline(process).unwrap(), "my-site");
    assert_eq!((links.len(), links[0].item.as_deref()), (1, None));
    // a review's earlier rounds are records of what was reviewed then: they get no pin
    let round = |id: &str| {
        format!("<round><item id=\"{id}\"><link type=\"reviews\" ref=\"story/Fulfil#a7k2\"/></item></round>")
    };
    let review = format!(
        "<implementation-review story=\"story/Fulfil\">{}{}</implementation-review>",
        round("v1aa"),
        round("v2aa")
    );
    let links = links_of(&outline(&review).unwrap(), "my-site");
    assert_eq!(
        links
            .iter()
            .map(|link| (link.item.as_deref(), link.record))
            .collect::<Vec<_>>(),
        [(Some("v1aa"), true), (Some("v2aa"), false)]
    );
    let now = [("my-site:story/Fulfil#a7k2", "aaaaaaaa")];
    assert_eq!(settled(None, &review, &[], &now), [(1, "aaaaaaaa".to_string())]);
}

#[test]
fn writing_a_pin_changes_its_attribute_alone() {
    let links = links_of(&outline(OUTLINE).unwrap(), "my-site");
    let new = write(
        OUTLINE,
        &[
            (links[0].path.clone(), "aaaaaaaa".into()),
            (links[1].path.clone(), "bbbbbbbb".into()),
        ],
    )
    .unwrap();
    assert_eq!(
        new,
        OUTLINE
            .replace(r#"pin="11111111""#, r#"pin="aaaaaaaa""#)
            .replace(r#"#a1b2"/>"#, r#"#a1b2" pin="bbbbbbbb"/>"#)
    );
}

#[test]
fn a_link_added_gets_a_pin_and_one_that_was_there_keeps_what_it_had() {
    let element = |links: &str| format!("<screen-outline><element id=\"e3m9\">\n{links}\n</element></screen-outline>");
    let now = [
        ("my-site:story/Fulfil#a7k2", "aaaaaaaa"),
        ("my-site:story/Fulfil#a8wn", "bbbbbbbb"),
    ];
    let kept = r#"<link type="designs" ref="story/Fulfil#a7k2"/>"#;
    let added = r#"<link type="designs" ref="story/Fulfil#a8wn"/>"#;
    // the link without a pin is not confirmed by a save of another part of its file
    let after = element(&format!("{kept}\n{added}"));
    assert_eq!(
        settled(Some(&element(kept)), &after, &[], &now),
        [(3, "bbbbbbbb".to_string())]
    );
    // of a new file every link is new; an activity not there gives none
    assert_eq!(
        settled(
            None,
            &element(&format!("{kept}\n<link type=\"designs\" ref=\"other:story/X#a1aa\"/>")),
            &[],
            &now
        ),
        [(2, "aaaaaaaa".to_string())]
    );
    // an item written anew keeps its links' pins, matched or not
    let pinned = r#"<link type="designs" ref="story/Fulfil#a7k2" pin="33333333"/>"#;
    assert_eq!(
        settled(Some(&element(pinned)), &element(kept), &[], &now),
        [(2, "33333333".to_string())]
    );
}

#[test]
fn a_link_added_with_a_pin_gets_its_own_unless_it_is_an_earlier_link_with_a_new_id() {
    let element = |id: &str, link: &str| {
        format!("<screen-outline><element id=\"{id}\">\n<link type=\"designs\" {link}/>\n</element></screen-outline>")
    };
    let old = r#"ref="story/Fulfil#a7k2" pin="33333333""#;
    let now = [
        ("my-site:story/Fulfil#a7k2", "aaaaaaaa"),
        ("my-site:story/Fulfil#a8wn", "bbbbbbbb"),
    ];
    let change = |after: &str| settled(Some(&element("e3m9", old)), after, &[], &now);
    // the line with another activity has the pin of what that one says, and none when it is not there
    let other = |id: &str| element("e3m9", &old.replace("a7k2", id));
    assert_eq!(change(&other("a8wn")), [(2, "bbbbbbbb".to_string())]);
    assert_eq!(change(&other("a9xx")), [(2, String::new())]);
    let none = write(&other("a9xx"), &[(vec![0, 0], String::new())]).unwrap();
    assert_eq!(none, element("e3m9", "ref=\"story/Fulfil#a9xx\""));
    // the same link of an item with a new id, or by the activity's present reference, stays changed since
    assert_eq!(change(&element("e4aa", old)), []);
    let was = element("e3m9", &old.replace("Fulfil", "Whole"));
    assert_eq!(settled(Some(&was), &element("e3m9", old), &[], &now), []);
    // so does one taken from another file; any other link of a new file gets its own pin
    let new = |pin: &str| settled(None, &element("e3m9", &old.replace("33333333", pin)), &[], &now);
    assert_eq!(new("gone0000"), []);
    assert_eq!(new("33333333"), [(2, "aaaaaaaa".to_string())]);
}

#[test]
fn a_link_is_taken_out_when_its_item_has_it_no_more_or_is_only_a_record() {
    let file = |items: &str| {
        links_of(
            &outline(&format!("<screen-outline>{items}</screen-outline>")).unwrap(),
            "my-site",
        )
    };
    let item = |id: &str, more: &str| {
        format!(
            "<element id=\"{id}\"{more}><link type=\"designs\" ref=\"story/Fulfil#a7k2\" pin=\"33333333\"/></element>"
        )
    };
    let removed = r#" removed="true""#;
    let count = |before: &str, after: &str| taken(file(before), &file(after), &|was, now| was == now).len();
    let live = item("e3m9", "");
    // it stays beside a copy, and it goes with its item, to another id or to a tombstone
    assert_eq!(count(&live, &format!("{live}{}", item("e4aa", ""))), 0);
    assert_eq!(count(&live, &item("e4aa", "")), 1);
    assert_eq!(count(&live, &item("e3m9", removed)), 1);
    assert_eq!(count(&live, ""), 1);
    // a tombstone stays one, or is restored
    assert_eq!(count(&item("e3m9", removed), &item("e3m9", removed)), 0);
    assert_eq!(count(&item("e3m9", removed), &live), 0);
}

#[test]
fn a_moved_activitys_link_is_the_same_link_and_a_rename_renews_only_the_pins_that_matched() {
    let element = |link: &str| {
        format!("<screen-outline><element id=\"e3m9\"><link type=\"designs\" {link}/></element></screen-outline>")
    };
    let moves = [("my-site:story/Fulfil#a7k2", "my-site:story/Ship#a7k2")];
    let now = [("my-site:story/Ship#a7k2", "22222222")];
    let change = |pin: &str| {
        settled(
            Some(&element(&format!("ref=\"story/Fulfil#a7k2\"{pin}"))),
            &element(&format!("ref=\"story/Ship#a7k2\"{pin}")),
            &moves,
            &now,
        )
    };
    assert_eq!(change(""), []);
    assert_eq!(change(" pin=\"11111111\""), [(1, "22222222".to_string())]);
    assert_eq!(change(" pin=\"33333333\""), []);
}
