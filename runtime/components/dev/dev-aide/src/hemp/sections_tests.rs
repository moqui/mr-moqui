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

//! The items of a deployment plan and a graphic design, each put where the schema orders it (plans/archive/Dev-HEMP.md
//! H38).

use super::*;
use crate::hemp::deployment::{ENVIRONMENTS, MIGRATION, STEPS};
use crate::hemp::graphic::{self, RULES};
use crate::hemp::process::{move_item_text, new_text};

fn given(title: &str, texts: &[(&'static str, &str)]) -> Given {
    Given {
        title: Some(title.to_string()),
        actors: None,
        texts: texts
            .iter()
            .map(|(name, value)| (*name, (*value).to_string()))
            .collect(),
    }
}

fn names(text: &str) -> Vec<String> {
    let outline = outline_of(text).unwrap();
    let id = |node: &OutlineNode| node.attr("id").map_or_else(|| node.name.clone(), str::to_string);
    outline.children.iter().map(id).collect()
}

#[test]
fn each_item_goes_to_the_end_of_its_own_list() {
    let text = new_text(&crate::hemp::deployment::KIND, "Go live", "The first shop.", &[], &[]).unwrap();
    let step = Given {
        actors: Some("Packer  other:Carrier".into()),
        texts: vec![("text", "packs the first order".into())],
        ..Given::default()
    };
    let text = add_text(&STEPS, &text, "c1", &step, None).unwrap();
    let text = add_text(
        &MIGRATION,
        &text,
        "m1",
        &given("Open orders", &[("check", "a count")]),
        None,
    )
    .unwrap();
    let text = add_text(&ENVIRONMENTS, &text, "e1", &given("Production", &[]), None).unwrap();
    let text = add_text(&ENVIRONMENTS, &text, "e2", &given("Test", &[("text", "a copy")]), None).unwrap();
    let text = add_text(&MIGRATION, &text, "m2", &given("Stock", &[]), Some("m1")).unwrap();
    assert_eq!(names(&text), ["description", "e1", "e2", "m1", "m2", "c1"]);
    assert!(
        text.contains("<step id=\"c1\" actors=\"Packer other:Carrier\">"),
        "{text}"
    );
    // a text given later goes before the check the schema orders after it
    let text = update_text(&MIGRATION, &text, "m1", &given("Orders", &[("text", "loaded once")])).unwrap();
    let outline = outline_of(&text).unwrap();
    let item = find_id(&outline, "m1").unwrap();
    assert_eq!(item.attr("title"), Some("Orders"));
    assert_eq!(
        item.children.iter().map(|node| node.name.as_str()).collect::<Vec<_>>(),
        ["text", "check"]
    );
    let kind = Kind {
        item: "environment",
        ..crate::hemp::deployment::KIND
    };
    let moved = move_item_text(&kind, &text, "e2", "up").unwrap();
    assert_eq!(names(&moved), ["description", "e2", "e1", "m1", "m2", "c1"]);
    // an item of another list is not one of this
    assert!(update_text(&STEPS, &text, "m1", &Given::default()).is_err());
    assert!(add_text(&STEPS, &text, "c2", &step, Some("m1")).is_err());
    // what an item is known by is never empty
    assert!(add_text(&MIGRATION, &text, "m3", &given(" ", &[("text", "x")]), None).is_err());
    assert!(add_text(&STEPS, &text, "c2", &Given::default(), None).is_err());
}

#[test]
fn a_rules_reason_goes_between_its_text_and_its_links() {
    let text =
        "<graphic-design title=\"Look\">\n    <link type=\"styles\" ref=\"outline/Pack\"/>\n    <rule id=\"g1\" \
                title=\"Color\"><link type=\"code\" file=\"screen/a.css\"/></rule>\n</graphic-design>\n";
    let text = update_text(&RULES, text, "g1", &given("Color", &[("reason", "Seen from afar.")])).unwrap();
    let text = update_text(&RULES, &text, "g1", &given("Color", &[("text", "Late is red.")])).unwrap();
    let outline = outline_of(&text).unwrap();
    let rule = find_id(&outline, "g1").unwrap();
    assert_eq!(
        rule.children.iter().map(|node| node.name.as_str()).collect::<Vec<_>>(),
        ["text", "reason", "link"]
    );
    let text = add_text(&RULES, &text, "g2", &given("Type", &[]), None).unwrap();
    assert_eq!(names(&text), ["link", "g1", "g2"]);
    assert_eq!(graphic::KIND.order.last(), Some(&graphic::KIND.item));
}

/// A list, a dialog and the Trace name an item that has a title by it, as the index does; a step by its text.
#[test]
fn an_item_with_a_title_is_named_by_it() {
    let outline = outline_of(
        "<deployment-plan><environment id=\"e1\" title=\"Test\"><text>to try it</text></environment>\
         <migration id=\"m1\" title=\"Open orders\"><text>by a CSV file</text></migration>\
         <step id=\"c1\"><text>ships the last order</text></step></deployment-plan>",
    )
    .unwrap();
    let named: Vec<String> = outline.children.iter().map(crate::hemp::read::item_text).collect();
    assert_eq!(named, ["Test", "Open orders", "ships the last order"]);
}

/// A screen shows a text with single spaces and sends all of an item's texts back: one it did not change stays as the file
/// has it, wrapped or in CDATA, and one it did is written.
#[test]
fn a_text_that_says_the_same_stays_as_it_is_written() {
    let text = r#"<deployment-plan title="Go live">
    <description>The first
        shop.</description>
    <environment id="e1" title="Production"><text>where the shop's
        staff work</text><notes><![CDATA[reads & writes]]></notes></environment>
</deployment-plan>
"#;
    let same = [("text", "where the shop's staff work"), ("notes", "reads & writes")];
    assert_eq!(
        update_text(&ENVIRONMENTS, text, "e1", &given("Production", &same)).unwrap(),
        text
    );
    let described = crate::hemp::items::set_child_text(text, &[], "description", "The first shop.", true);
    assert_eq!(described.unwrap(), text);
    let changed = [("text", "where the shop's staff work"), ("notes", "reads only")];
    let changed = update_text(&ENVIRONMENTS, text, "e1", &given("Production", &changed)).unwrap();
    assert_eq!(changed, text.replace("reads & writes", "reads only"));
    // line breaks of the value's own are a change
    let broken = [("text", "where the shop's\nstaff work")];
    assert_ne!(
        update_text(&ENVIRONMENTS, text, "e1", &given("Production", &broken)).unwrap(),
        text
    );
}
