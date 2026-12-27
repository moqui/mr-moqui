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

//! Process Outlines and System Interfaces on texts (plans/archive/Dev-HEMP.md §7.4).

use super::*;
use crate::hemp::links::{add_link_text, LinkTarget};

#[test]
fn a_process_outline_keeps_the_schema_order() {
    let text = new_text(
        &PROCESS,
        "Reserve Inventory",
        "",
        &[("trigger", "An order is placed")],
        &["story/Fulfil#a1aaa".to_string()],
    )
    .unwrap();
    assert!(
        text.contains(
            r#"<process-outline title="Reserve Inventory" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-hemp.xsd">
    <link type="designs" ref="story/Fulfil#a1aaa"/>
    <trigger>An order is placed</trigger>
</process-outline>"#
        ),
        "{text}"
    );
    // a description goes first, the links stay before the trigger, the steps after it
    let text = set_head_text(&PROCESS, &text, "description", "Reserves what an order needs.").unwrap();
    let text = add_item_text(&PROCESS, &text, "t1aaa", "for each item: reserve it", "", None).unwrap();
    let text = add_link_text(
        &text,
        "site",
        None,
        "designs",
        &LinkTarget::Ref("story/Fulfil#a2bbb".into()),
    )
    .unwrap();
    let order: Vec<String> = outline_of(&text)
        .unwrap()
        .children
        .iter()
        .map(|node| node.name.clone())
        .collect();
    assert_eq!(order, ["description", "link", "link", "trigger", "step"]);
    let text = set_head_text(&PROCESS, &text, "trigger", "").unwrap();
    assert!(!text.contains("<trigger>"), "{text}");
    assert!(set_head_text(&PROCESS, &text, "format", "JSON").is_err());
    assert!(new_text(&PROCESS, " ", "", &[], &[]).is_err());
}

#[test]
fn steps_are_added_edited_and_moved() {
    let text = new_text(&PROCESS, "Reserve", "", &[], &[]).unwrap();
    let text = add_item_text(&PROCESS, &text, "t1aaa", "find the items", "", None).unwrap();
    let text = add_item_text(&PROCESS, &text, "t2bbb", "reserve each", "", None).unwrap();
    let text = add_item_text(&PROCESS, &text, "t3ccc", "check stock", "", Some("t1aaa")).unwrap();
    let ids = |text: &str| -> Vec<String> {
        outline_of(text)
            .unwrap()
            .children
            .iter()
            .filter_map(|node| node.attr("id").map(str::to_string))
            .collect()
    };
    assert_eq!(ids(&text), ["t1aaa", "t3ccc", "t2bbb"]);
    let moved = move_item_text(&PROCESS, &text, "t2bbb", "up").unwrap();
    assert_eq!(ids(&moved), ["t1aaa", "t2bbb", "t3ccc"]);
    assert_eq!(move_item_text(&PROCESS, &moved, "t1aaa", "up").unwrap(), moved);
    let edited = update_item_text(&PROCESS, &moved, "t3ccc", Some("check stock & reserve"), None).unwrap();
    assert!(edited.contains("<text>check stock &amp; reserve</text>"), "{edited}");
    assert!(update_item_text(&PROCESS, &edited, "t3ccc", Some(" "), None).is_err());
    assert!(add_item_text(&PROCESS, &edited, "t4ddd", "", "", None).is_err());
    assert!(move_item_text(&PROCESS, &edited, "t3ccc", "sideways").is_err());
}

#[test]
fn an_interface_has_its_format_transport_and_fields() {
    let text = new_text(
        &INTERFACE,
        "Ship Notice",
        "The carrier's advance ship notice.",
        &[("transport", "SFTP file, every hour"), ("format", "EDI X12 856")],
        &[],
    )
    .unwrap();
    let order: Vec<String> = outline_of(&text)
        .unwrap()
        .children
        .iter()
        .map(|node| node.name.clone())
        .collect();
    assert_eq!(order, ["description", "format", "transport"]);
    let text = add_item_text(
        &INTERFACE,
        &text,
        "f1aaa",
        "The carrier's tracking number",
        "Tracking",
        None,
    )
    .unwrap();
    assert!(
        text.contains(
            r#"<field id="f1aaa" label="Tracking"><description>The carrier's tracking number</description></field>"#
        ),
        "{text}"
    );
    let text = add_link_text(
        &text,
        "site",
        Some("f1aaa"),
        "maps",
        &LinkTarget::Artifact("field:mantle.shipment.ShipmentPackage.trackingCode".into()),
    )
    .unwrap();
    let text = update_item_text(&INTERFACE, &text, "f1aaa", None, Some("Tracking number")).unwrap();
    assert!(
        text.contains(r#"<field id="f1aaa" label="Tracking number"><description>The carrier's tracking number</description> <link type="maps" artifact="field:mantle.shipment.ShipmentPackage.trackingCode"/></field>"#),
        "{text}"
    );
    assert!(add_item_text(&INTERFACE, &text, "f2bbb", "", " ", None).is_err());
    assert!(update_item_text(&INTERFACE, &text, "f1aaa", None, Some("")).is_err());
}
