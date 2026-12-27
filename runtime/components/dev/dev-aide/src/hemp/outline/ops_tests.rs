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

//! The operations on an outline's text (plans/archive/Dev-HEMP.md §7.2).

use super::super::test_support::{input, pack};
use super::*;
use crate::hemp::links::{add_link_text, LinkTarget};

#[test]
fn an_outline_takes_sections_elements_and_fields_in_the_schemas_order() {
    let text = pack();
    assert!(text.contains(r#"<screen-outline title="Pack""#), "{text}");
    assert!(
        text.contains(
            r#"
    <section id="s1aaa" title="Shipment">
        <element id="e1aaa" kind="form" label="Packed quantities">
            <field id="f1aaa" label="Quantity"><description>ShipmentItem.quantity</description></field>
            <field id="f2aaa" label="Package"/>
        </element>
        <element id="e2aaa" kind="button" label="Pack"><response>the Ship screen</response></element>
    </section>
"#
        ),
        "{text}"
    );
    let children = |text: &str, id: &str| -> Vec<String> {
        find_id(&outline_of(text).unwrap(), id)
            .unwrap()
            .children
            .iter()
            .map(|node| node.name.clone())
            .collect()
    };
    // what it shows and the interaction go before the response, and the links after them
    let text = update_element_text(
        &text,
        "e2aaa",
        &ElementInput {
            interaction: Some("clicked".into()),
            shows: Some("Pack".into()),
            ..ElementInput::default()
        },
    )
    .unwrap();
    let text = add_link_text(
        &text,
        "site",
        Some("e2aaa"),
        "target",
        &LinkTarget::Ref("outline/Ship".into()),
    )
    .unwrap();
    assert_eq!(
        children(&text, "e2aaa"),
        vec!["shows", "interaction", "response", "link"],
        "{text}"
    );
    assert!(
        text.contains("<shows>Pack</shows>") && text.contains("<interaction>clicked</interaction>"),
        "{text}"
    );
    // an emptied text goes; the kind and label are checked
    let text = update_element_text(
        &text,
        "e2aaa",
        &ElementInput {
            shows: Some(String::new()),
            ..ElementInput::default()
        },
    )
    .unwrap();
    assert!(!text.contains("<shows>"), "{text}");
    let bad_kind = update_element_text(
        &text,
        "e2aaa",
        &ElementInput {
            kind: Some("image".into()),
            ..ElementInput::default()
        },
    );
    assert!(bad_kind.unwrap_err().to_string().contains("image is no element kind"));
    assert!(add_element_text(&text, "s1aaa", None, "e3aaa", &input("label", " ", "", "")).is_err());
    assert!(add_element_text(&text, "s9zzz", None, "e3aaa", &input("label", "Title", "", "")).is_err());
    // an element below another of its section
    let text = add_element_text(&text, "s1aaa", Some("e1aaa"), "e3aaa", &input("label", "Title", "", "")).unwrap();
    let order: Vec<String> = outline_of(&text).unwrap().children[0]
        .children
        .iter()
        .filter_map(|node| node.attr("id").map(str::to_string))
        .collect();
    assert_eq!(order, vec!["e1aaa", "e3aaa", "e2aaa"]);
    // a section, retitled and described
    let text = update_section_text(&text, "s1aaa", Some("Packing"), Some("the open shipment")).unwrap();
    assert!(
        text.contains("<section id=\"s1aaa\" title=\"Packing\">\n        <description>the open shipment</description>"),
        "{text}"
    );
    let text = set_outline_text(&text, Some("Pack shipment"), Some("Where a packer packs")).unwrap();
    assert!(text.contains(r#"title="Pack shipment""#), "{text}");
    assert!(set_outline_text(&text, Some(""), None).is_err());
}

#[test]
fn what_an_element_says_already_stays_as_it_is_written() {
    let wrapped = r#"<screen-outline title="Pack">
    <section id="s1"><element id="e1" kind="form" label="Pack"><shows>the lines of
            the order</shows><response><![CDATA[a <b> row]]></response></element></section>
</screen-outline>
"#;
    let input = ElementInput {
        label: Some("Packed".into()),
        shows: Some("the lines of the order".into()),
        response: Some("a <b> row".into()),
        ..ElementInput::default()
    };
    let saved = update_element_text(wrapped, "e1", &input).unwrap();
    assert_eq!(saved, wrapped.replace("label=\"Pack\"", "label=\"Packed\""));
}

#[test]
fn an_item_moves_among_its_live_siblings_and_not_past_the_ends() {
    let text = pack();
    let text = add_element_text(&text, "s1aaa", None, "e3aaa", &input("label", "Note", "", "")).unwrap();
    // e2 deleted: e3 moved up passes over it
    let text = crate::hemp::items::tombstone_text(&text, "e2aaa").unwrap();
    let ids = |text: &str| -> Vec<String> {
        outline_of(text).unwrap().children[0]
            .children
            .iter()
            .filter_map(|node| node.attr("id").map(str::to_string))
            .collect()
    };
    let moved = move_item_text(&text, "e3aaa", true).unwrap();
    assert_eq!(ids(&moved), vec!["e3aaa", "e1aaa", "e2aaa"]);
    let back = move_item_text(&moved, "e3aaa", false).unwrap();
    assert_eq!(ids(&back), vec!["e1aaa", "e3aaa", "e2aaa"]);
    assert!(move_item_text(&moved, "e3aaa", true)
        .unwrap_err()
        .to_string()
        .contains("first element"));
    assert!(move_item_text(&text, "e3aaa", false)
        .unwrap_err()
        .to_string()
        .contains("last element"));
    assert!(move_item_text(&text, "e2aaa", true)
        .unwrap_err()
        .to_string()
        .contains("removed"));
    // fields among fields
    let fields = move_item_text(&text, "f2aaa", true).unwrap();
    assert!(
        fields.find("f2aaa").unwrap() < fields.find("f1aaa").unwrap(),
        "{fields}"
    );
}
