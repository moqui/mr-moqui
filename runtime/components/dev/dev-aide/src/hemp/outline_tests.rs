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

//! The Screen Outlines' operations on an outline's text, Create screen's change set, Finish and Link element
//! (plans/Dev-HEMP.md §7.2, §3.3, §3.4).

use std::collections::HashMap;

use super::super::changes::{run, Disk, Written};
use super::*;

const SCREEN: &str = "screen:component://site/screen/Site/Pack.xml";
const LOCATION: &str = "component://site/screen/Site/Pack.xml";
const TAG: &str = "hemp:";

fn input(kind: &str, label: &str, shows: &str, response: &str) -> ElementInput {
    ElementInput {
        kind: Some(kind.into()),
        label: Some(label.into()),
        shows: Some(shows.into()),
        interaction: None,
        response: Some(response.into()),
    }
}

/// An outline of one section with a form element of two fields and a button whose response goes to Ship.
fn pack() -> String {
    let text = new_outline_text("Pack");
    let text = add_section_text(&text, "s1aaa", "Shipment", "", None).unwrap();
    let text = add_element_text(
        &text,
        "s1aaa",
        None,
        "e1aaa",
        &input("form", "Packed quantities", "", ""),
    )
    .unwrap();
    let text = add_field_text(&text, "e1aaa", None, "f1aaa", "Quantity", "ShipmentItem.quantity").unwrap();
    let text = add_field_text(&text, "e1aaa", None, "f2aaa", "Package", "").unwrap();
    add_element_text(
        &text,
        "s1aaa",
        None,
        "e2aaa",
        &input("button", "Pack", "", "the Ship screen"),
    )
    .unwrap()
}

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
fn an_item_moves_among_its_live_siblings_and_not_past_the_ends() {
    let text = pack();
    let text = add_element_text(&text, "s1aaa", None, "e3aaa", &input("label", "Note", "", "")).unwrap();
    // e2 deleted: e3 moved up passes over it
    let text = super::super::items::tombstone_text(&text, "e2aaa").unwrap();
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

/// An empty screen as the archetype's text.
const BASE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<screen default-menu-title="Pack">
    <widgets>
        <form-list name="PackedQuantitiesForm" list="[]"/>
    </widgets>
</screen>
"#;

#[test]
fn create_screen_makes_the_screen_with_its_tag_and_the_outline_its_prototype_link() {
    let outline_text = pack();
    let outline = outline_of(&outline_text).unwrap();
    let (screen, forms) = prototype_screen_text(BASE, &outline, "site:outline/Pack", LOCATION).unwrap();
    assert!(
        screen.contains(&format!("<!-- {TAG} site:outline/Pack -->\n<screen")),
        "{screen}"
    );
    // a box for the section, the form element a form (its name not the archetype's), the button a link
    assert!(screen.contains(r#"<box-header title="Shipment"/>"#), "{screen}");
    assert!(
        screen.contains(&format!(
            "<!-- {TAG} site:outline/Pack#e1aaa -->\n                <form-single name=\"PackedQuantitiesForm2\">"
        )),
        "{screen}"
    );
    assert!(
        screen.contains(r#"<default-field title="Quantity"><text-line/></default-field>"#),
        "{screen}"
    );
    assert!(screen.contains(r#"<link url="." text="Pack"/>"#), "{screen}");
    assert_eq!(
        forms,
        vec![("e1aaa".to_string(), format!("form:{LOCATION}#PackedQuantitiesForm2"))]
    );
    let new_outline = with_prototype_text(&outline_text, "site", SCREEN, None, &forms).unwrap();
    assert!(
        new_outline.contains(&format!(
            "<link type=\"prototype\" artifact=\"{SCREEN}\"/>\n    <section"
        )),
        "{new_outline}"
    );
    assert!(
        new_outline.contains(&format!(
            "<link type=\"implements\" artifact=\"form:{LOCATION}#PackedQuantitiesForm2\"/>"
        )),
        "{new_outline}"
    );
    let parsed = outline_of(&new_outline).unwrap();
    let link = screen_link(&parsed).unwrap();
    assert_eq!((link.kind, link.artifact.as_str()), ("prototype", SCREEN));
    assert_eq!(ScreenState::of(Some(&link), true), ScreenState::Prototype);
    assert_eq!(ScreenState::of(Some(&link), false), ScreenState::Missing);
    // a second prototype is refused by the text; one to a screen that is gone is replaced
    assert!(with_prototype_text(&new_outline, "site", SCREEN, None, &[]).is_err());
    let other = "screen:component://site/screen/Site/Pack2.xml";
    let replaced = with_prototype_text(&new_outline, "site", other, Some(&link), &[]).unwrap();
    assert!(
        replaced.contains(other) && !replaced.contains(&format!("artifact=\"{SCREEN}\"")),
        "{replaced}"
    );
}

#[test]
fn finish_makes_the_prototype_the_implementation() {
    let outline_text = with_prototype_text(&pack(), "site", SCREEN, None, &[]).unwrap();
    let finished = finish_text(&outline_text).unwrap();
    assert!(
        finished.contains(&format!("<link type=\"implements\" artifact=\"{SCREEN}\"/>")),
        "{finished}"
    );
    let link = screen_link(&outline_of(&finished).unwrap()).unwrap();
    assert_eq!(ScreenState::of(Some(&link), true), ScreenState::Finished);
    assert!(finish_text(&finished)
        .unwrap_err()
        .to_string()
        .contains("Create screen first"));
    assert!(finish_text(&pack()).is_err());
    assert_eq!(ScreenState::of(None, false), ScreenState::None);
}

/// A screen with a transition and two forms, the first tagged for another outline's element (the tag made from
/// [`TAG`], so that the index's scan of this file does not read it as this file's own).
fn pack_screen() -> String {
    format!(
        r#"<screen>
    <transition name="pack" method="post"><default-response url="."/></transition>
    <widgets>
        <!-- {TAG} site:outline/Other#e9zzz -->
        <form-single name="PackForm" transition="pack"/>
        <container><form-list name="Lines" list="[]"/></container>
    </widgets>
</screen>
"#
    )
}

#[test]
fn an_element_is_linked_to_a_form_or_transition_with_its_tag_and_unlinked() {
    let screen = pack_screen();
    let base = screen.as_str();
    let parts = screen_parts(base, LOCATION).unwrap();
    assert_eq!(
        parts.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        vec![
            format!("transition:{LOCATION}#pack:post").as_str(),
            format!("form:{LOCATION}#PackForm").as_str(),
            format!("form:{LOCATION}#Lines").as_str()
        ]
    );
    let form = format!("form:{LOCATION}#PackForm");
    // a tag naming another item keeps it
    let tagged = tag_part_text(base, LOCATION, &form, "site:outline/Pack#e1aaa", true).unwrap();
    assert!(
        tagged.contains(&format!(
            "<!-- {TAG} site:outline/Other#e9zzz site:outline/Pack#e1aaa -->"
        )),
        "{tagged}"
    );
    assert_eq!(
        tag_part_text(&tagged, LOCATION, &form, "site:outline/Pack#e1aaa", true).unwrap(),
        tagged
    );
    let untagged = tag_part_text(&tagged, LOCATION, &form, "site:outline/Pack#e1aaa", false).unwrap();
    assert_eq!(untagged, base);
    // a part with no tag gets one, and loses it with its last reference
    let transition = format!("transition:{LOCATION}#pack:post");
    let tagged = tag_part_text(base, LOCATION, &transition, "site:outline/Pack#e2aaa", true).unwrap();
    assert!(
        tagged.contains(&format!(
            "    <!-- {TAG} site:outline/Pack#e2aaa -->\n    <transition name=\"pack\""
        )),
        "{tagged}"
    );
    assert_eq!(
        tag_part_text(&tagged, LOCATION, &transition, "site:outline/Pack#e2aaa", false).unwrap(),
        base
    );
    let nested = format!("form:{LOCATION}#Lines");
    assert!(tag_part_text(base, LOCATION, &nested, "site:outline/Pack#e1aaa", true)
        .unwrap()
        .contains(&format!("<!-- {TAG} site:outline/Pack#e1aaa -->")));
    assert!(tag_part_text(
        base,
        LOCATION,
        &format!("form:{LOCATION}#Gone"),
        "site:outline/Pack",
        true
    )
    .is_err());
    // the outline's side: the optional implements link, which the registry allows only to a form or transition
    let linked = add_link_text(
        &pack(),
        "site",
        Some("e1aaa"),
        "implements",
        &LinkTarget::Artifact(form.clone()),
    )
    .unwrap();
    assert!(
        linked.contains(&format!("<link type=\"implements\" artifact=\"{form}\"/>")),
        "{linked}"
    );
    assert!(add_link_text(
        &pack(),
        "site",
        Some("e1aaa"),
        "implements",
        &LinkTarget::Artifact(SCREEN.into())
    )
    .is_err());
}

/// A disk in memory that fails the write of `fail`.
#[derive(Default)]
struct Memory {
    files: HashMap<String, Vec<u8>>,
    fail: Option<String>,
}

impl Disk for Memory {
    fn current(&self, _root_id: &str, relative: &str) -> Result<Option<Vec<u8>>, LibError> {
        Ok(self.files.get(relative).cloned())
    }

    fn write(&mut self, change: &FileChange, _problems: &mut Vec<Json>) -> Result<(Option<String>, bool), LibError> {
        if self.fail.as_deref() == Some(change.relative.as_str()) {
            return Err(LibError::new("the save was refused"));
        }
        let text = change.text.clone().unwrap_or_default();
        self.files.insert(change.relative.clone(), text.as_bytes().to_vec());
        Ok((Some(sha256(text.as_bytes())), false))
    }

    fn put_back(&mut self, file: &Written, _removal: bool) -> Result<(), LibError> {
        match &file.before {
            Some(bytes) => self.files.insert(file.relative.clone(), bytes.clone()),
            None => self.files.remove(&file.relative),
        };
        Ok(())
    }
}

#[test]
fn create_screen_is_one_change_set_rolled_back_when_a_write_fails() {
    let outline_text = pack();
    let outline = outline_of(&outline_text).unwrap();
    let (screen, forms) = prototype_screen_text(BASE, &outline, "site:outline/Pack", LOCATION).unwrap();
    let new_outline = with_prototype_text(&outline_text, "site", SCREEN, None, &forms).unwrap();
    let changes = || {
        vec![
            FileChange::create("r", "site/screen/Site/Pack.xml", screen.clone()),
            FileChange::update(
                "r",
                "site/hemp/outline/Pack.xml",
                &sha256(outline_text.as_bytes()),
                new_outline.clone(),
            ),
        ]
    };
    let disk_with = |fail: Option<&str>| Memory {
        files: HashMap::from([(
            "site/hemp/outline/Pack.xml".to_string(),
            outline_text.as_bytes().to_vec(),
        )]),
        fail: fail.map(str::to_string),
    };
    // the outline's save refused: the screen written before it is taken away again
    let mut disk = disk_with(Some("site/hemp/outline/Pack.xml"));
    let err = run(&mut disk, &changes()).unwrap_err().to_string();
    assert!(err.contains("nothing was written"), "{err}");
    assert!(!disk.files.contains_key("site/screen/Site/Pack.xml"));
    assert_eq!(disk.files["site/hemp/outline/Pack.xml"], outline_text.as_bytes());
    // the screen's write refused: the outline is never written
    let mut disk = disk_with(Some("site/screen/Site/Pack.xml"));
    assert!(run(&mut disk, &changes()).is_err());
    assert_eq!(disk.files["site/hemp/outline/Pack.xml"], outline_text.as_bytes());
    // a screen of that name there already: nothing is written
    let mut disk = disk_with(None);
    disk.files
        .insert("site/screen/Site/Pack.xml".into(), b"<screen/>".to_vec());
    assert!(run(&mut disk, &changes())
        .unwrap_err()
        .to_string()
        .contains("is there already"));
    assert_eq!(disk.files["site/hemp/outline/Pack.xml"], outline_text.as_bytes());
    // both written
    let mut disk = disk_with(None);
    assert_eq!(run(&mut disk, &changes()).unwrap().saved.len(), 2);
    assert_eq!(disk.files["site/screen/Site/Pack.xml"], screen.as_bytes());
    assert_eq!(disk.files["site/hemp/outline/Pack.xml"], new_outline.as_bytes());
}

#[test]
fn an_attached_image_is_named_for_its_outline_and_checked_by_its_bytes() {
    assert!(image_of("Pack", "Pack.png"));
    assert!(image_of("Pack", "Pack-2.SVG"));
    assert!(!image_of("Pack", "Pack-x.png"));
    assert!(!image_of("Pack", "Package.png"));
    assert!(!image_of("Pack", "Pack.xml"));
    assert_eq!(next_image_name(&[], "Pack", "png"), "Pack.png");
    assert_eq!(
        next_image_name(&["Pack.png".into(), "Pack-2.svg".into()], "Pack", "jpg"),
        "Pack-3.jpg"
    );
    assert_eq!(next_image_name(&["Pack-2.png".into()], "Pack", "png"), "Pack-3.png");
    assert_eq!(image_extension("a.PNG", b"\x89PNG\r\n\x1a\nrest").unwrap(), "png");
    assert_eq!(image_extension("a.jpeg", &[0xff, 0xd8, 0xff, 0xe0]).unwrap(), "jpg");
    assert_eq!(
        image_extension("a.svg", b"<?xml version=\"1.0\"?><svg/>").unwrap(),
        "svg"
    );
    assert!(image_extension("a.png", b"<svg/>").is_err());
    assert!(image_extension("a.html", b"<svg/>").is_err());
}

#[test]
fn the_screen_flow_is_mermaid_of_the_targets_with_an_outside_screen_named_with_its_component() {
    let nodes = vec![
        ("Pack".to_string(), "Pack \"open\"".to_string()),
        ("Ship".to_string(), "Ship".to_string()),
    ];
    let edge = |from: &str, element: &str, to: &str| FlowEdge {
        from: from.into(),
        element: element.into(),
        to: Reference::parse(to).unwrap(),
    };
    let edges = vec![
        edge("Pack", "Pack", "site:outline/Ship"),
        edge("Ship", "Track ${x}", "base:outline/Track"),
        edge("Ship", "", "site:outline/Gone"),
    ];
    assert_eq!(
        flow_mermaid("site", &nodes, &edges),
        "flowchart LR
    n_Pack[\"Pack #quot;open#quot;\"]
    n_Ship[\"Ship\"]
    n_Pack -->|\"Pack\"| n_Ship
    x_base_Track([\"base: Track\"])
    n_Ship -->|\"Track {x}\"| x_base_Track
    n_Gone[\"Gone (not there)\"]
    n_Ship --> n_Gone"
    );
    let summary = summarize(
        &outline_of(
            &add_link_text(
                &pack(),
                "site",
                Some("e2aaa"),
                "target",
                &LinkTarget::Ref("outline/Ship".into()),
            )
            .unwrap(),
        )
        .unwrap(),
        "site",
    );
    assert_eq!((summary.sections, summary.elements, summary.fields), (1, 2, 2));
    assert_eq!(summary.targets.len(), 1);
    assert_eq!(summary.targets[0].1.to_string(), "site:outline/Ship");
}

#[test]
fn an_outline_name_and_a_screen_place_are_checked() {
    assert_eq!(outline_path("outline/Pack.xml").unwrap(), "outline/Pack.xml");
    assert_eq!(outline_path("Pack").unwrap(), "outline/Pack.xml");
    assert!(outline_path("../Pack").is_err());
    assert_eq!(screen_place(SCREEN), Some(("site", "screen/Site/Pack.xml")));
    assert_eq!(screen_place("screen:component://site/../x.xml"), None);
    assert_eq!(screen_place("form:component://site/screen/x.xml#F"), None);
    assert_eq!(identifier("Packed quantities", false, "X"), "PackedQuantities");
    assert_eq!(identifier("2 dates", true, "field"), "field");
    assert_eq!(identifier("Due Date", true, "field"), "dueDate");
}
