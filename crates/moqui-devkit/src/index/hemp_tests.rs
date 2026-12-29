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
use crate::index::extract::extract;

fn info<'a>(kind: ArtifactKind, location: &'a str) -> FileInfo<'a> {
    FileInfo {
        path: "/tmp/x",
        location,
        component: location
            .trim_start_matches("component://")
            .split('/')
            .next()
            .unwrap_or(""),
        kind,
    }
}

fn read(kind: ArtifactKind, location: &str, text: &str) -> FileIndex {
    extract(&info(kind, location), text).expect("reads")
}

fn ids(index: &FileIndex) -> Vec<&str> {
    index.artifacts.iter().map(|artifact| artifact.id.as_str()).collect()
}

/// Each reference as (from, to kind, to name, type).
fn refs_of(index: &FileIndex) -> Vec<(&str, &str, &str, &str)> {
    index
        .refs
        .iter()
        .map(|row| {
            (
                row.from.as_str(),
                row.to_kind.as_str(),
                row.to_name.as_str(),
                row.ref_type.as_str(),
            )
        })
        .collect()
}

fn row<'a>(index: &'a FileIndex, id: &str) -> &'a ArtifactRow {
    index
        .artifacts
        .iter()
        .find(|artifact| artifact.id == id)
        .unwrap_or_else(|| panic!("no {id} in {:?}", ids(index)))
}

const STORY: &str = r#"<process-story title="Fulfil Order">
    <activity id="a2xp" actors="Customer"><action>places an order</action></activity>
    <activity id="a7k2" actors="Packer mantle-usl:Shipper" detail="mantle-usl:story/PackShipment">
        <condition>When all items of the order are picked</condition>
        <action>packs the shipment</action>
    </activity>
    <alternate after="a7k2">
        <activity id="a8wn" actors="Packer" detail="story/Damage" was="story/Old#a8wn">
            <condition>If an item is damaged</condition><action>records the damaged quantity</action>
        </activity>
    </alternate>
    <break/>
    <activity id="a9m4" removed="true"/>
</process-story>"#;

#[test]
fn a_story_is_a_file_artifact_with_its_activities_and_their_actor_and_detail_links() {
    let index = read(
        ArtifactKind::Hemp,
        "component://my-site/hemp/story/FulfilOrder.xml",
        STORY,
    );
    assert_eq!(
        ids(&index),
        [
            "story:my-site:story/FulfilOrder",
            "activity:my-site:story/FulfilOrder#a2xp",
            "activity:my-site:story/FulfilOrder#a7k2",
            "activity:my-site:story/FulfilOrder#a8wn",
            "activity:my-site:story/FulfilOrder#a9m4",
        ]
    );
    let story = row(&index, "story:my-site:story/FulfilOrder");
    assert_eq!(
        (
            story.kind.as_str(),
            story.name.as_str(),
            story.short_name.as_str(),
            story.summary.as_str()
        ),
        ("story", "my-site:story/FulfilOrder", "FulfilOrder", "Fulfil Order")
    );
    let packs = row(&index, "activity:my-site:story/FulfilOrder#a7k2");
    assert_eq!(packs.name, "my-site:story/FulfilOrder#a7k2");
    assert_eq!(packs.short_name, "a7k2");
    assert_eq!(packs.parent.as_deref(), Some("story:my-site:story/FulfilOrder"));
    assert_eq!(
        packs.summary,
        "When all items of the order are picked, Packer and Shipper packs the shipment."
    );
    assert_eq!(
        row(&index, "activity:my-site:story/FulfilOrder#a2xp").summary,
        "Customer places an order."
    );
    let from = "activity:my-site:story/FulfilOrder#a7k2";
    let damaged = "activity:my-site:story/FulfilOrder#a8wn";
    assert_eq!(
        refs_of(&index),
        [
            (
                "activity:my-site:story/FulfilOrder#a2xp",
                "hemp",
                "my-site:actors#Customer",
                "hemp-actor"
            ),
            // an actor of another component by `component:Actor`
            (from, "hemp", "my-site:actors#Packer", "hemp-actor"),
            (from, "hemp", "mantle-usl:actors#Shipper", "hemp-actor"),
            (from, "hemp", "mantle-usl:story/PackShipment", "hemp-detail"),
            (damaged, "hemp", "my-site:actors#Packer", "hemp-actor"),
            // a detail in this component, qualified with it
            (damaged, "hemp", "my-site:story/Damage", "hemp-detail"),
        ]
    );
    // an alias, qualified; a tombstone, marked removed
    let alias = row(&index, damaged);
    let said = Said::new("Packer", "If an item is damaged", "records the damaged quantity");
    assert_eq!(alias.marks, format!("was my-site:story/Old#a8wn; says {}", said.pin()));
    assert_eq!(pin_of(alias), Some(said.pin().as_str()));
    assert_eq!(pin_of(story), None);
    assert_eq!(aliases_of(alias), ["my-site:story/Old#a8wn"]);
    let tombstone = row(&index, "activity:my-site:story/FulfilOrder#a9m4");
    assert!(is_removed(tombstone));
    assert!(!is_removed(alias));
    assert_eq!(tombstone.summary, "removed");
}

/// A file under `hemp/`, its text, the ids it defines and the references it makes.
type Case<'a> = (
    &'a str,
    &'a str,
    &'a [&'a str],
    &'a [(&'a str, &'a str, &'a str, &'a str)],
);

#[test]
fn every_root_kind_reads_its_items_and_links() {
    let cases: &[Case] = &[
        (
            "business-case.xml",
            r#"<business-case title="Why"><narrative title="Origin">x</narrative>
                <objective id="o1aa"><text>Ship fast</text>
                    <objective id="o2bb"><text>Pack in a minute</text><link type="objective" ref="story/FulfilOrder#a7k2"/></objective>
                </objective></business-case>"#,
            &[
                "business-case:c:business-case",
                "objective:c:business-case#o1aa",
                "objective:c:business-case#o2bb",
            ],
            &[(
                "objective:c:business-case#o2bb",
                "hemp",
                "c:story/FulfilOrder#a7k2",
                "hemp-objective",
            )],
        ),
        (
            "actors.xml",
            r#"<actors><actor name="Business Analyst" was="Analyst"/><actor name="Packer" nature="person"/></actors>"#,
            &[
                "actors:c:actors",
                "actor:c:actors#BusinessAnalyst",
                "actor:c:actors#Packer",
            ],
            &[],
        ),
        (
            "requirements.xml",
            r#"<requirements><requirement id="r1aa"><text>Track damage</text><link type="requires" ref="story/F#a8wn"/></requirement>
                <idea id="i1aa"><text>Photos</text><link type="incorporates" ref="other:story/G#a1bb"/></idea></requirements>"#,
            &[
                "requirements:c:requirements",
                "requirement:c:requirements#r1aa",
                "idea:c:requirements#i1aa",
            ],
            &[
                (
                    "requirement:c:requirements#r1aa",
                    "hemp",
                    "c:story/F#a8wn",
                    "hemp-requires",
                ),
                (
                    "idea:c:requirements#i1aa",
                    "hemp",
                    "other:story/G#a1bb",
                    "hemp-incorporates",
                ),
            ],
        ),
        (
            "experience/Packer.xml",
            r#"<experience-story actor="Packer"><paragraph id="p1aa"><text>I pack.</text><link type="experience" ref="story/F#a7k2"/></paragraph></experience-story>"#,
            &["experience:c:experience/Packer", "paragraph:c:experience/Packer#p1aa"],
            &[(
                "paragraph:c:experience/Packer#p1aa",
                "hemp",
                "c:story/F#a7k2",
                "hemp-experience",
            )],
        ),
        (
            "analysis/F.xml",
            r#"<analysis story="story/F"><overlap id="n1aa" extent="partial"><text>Mostly</text>
                <link type="analysed" ref="story/F#a7k2"/><link type="existing" artifact="screen:component://up/screen/Up/Pack.xml"/></overlap>
                <gap id="n2bb"><text>Missing</text><link type="analysed" ref="story/F#a8wn"/></gap></analysis>"#,
            &[
                "analysis:c:analysis/F",
                "overlap:c:analysis/F#n1aa",
                "gap:c:analysis/F#n2bb",
            ],
            &[
                ("overlap:c:analysis/F#n1aa", "hemp", "c:story/F#a7k2", "hemp-analysed"),
                (
                    "overlap:c:analysis/F#n1aa",
                    "id",
                    "screen:component://up/screen/Up/Pack.xml",
                    "hemp-existing",
                ),
                ("gap:c:analysis/F#n2bb", "hemp", "c:story/F#a8wn", "hemp-analysed"),
            ],
        ),
        (
            "outline/Pack.xml",
            r#"<screen-outline title="Pack">
                <link type="implements" artifact="screen:component://c/screen/C/Pack.xml"/>
                <section id="s6vb" title="Shipment">
                    <element id="e3m9" kind="form" label="Packed quantities">
                        <link type="designs" ref="story/FulfilOrder#a7k2"/>
                        <link type="implements" artifact="form:component://c/screen/C/Pack.xml#PackForm"/>
                        <link type="target" ref="outline/Done"/>
                        <field id="f2rd" label="Quantity"><link type="maps" artifact="field:mantle.shipment.ShipmentItem.quantity"/></field>
                    </element>
                </section></screen-outline>"#,
            &[
                "outline:c:outline/Pack",
                "outline-section:c:outline/Pack#s6vb",
                "outline-element:c:outline/Pack#e3m9",
                "outline-field:c:outline/Pack#f2rd",
            ],
            &[
                (
                    "outline:c:outline/Pack",
                    "id",
                    "screen:component://c/screen/C/Pack.xml",
                    "hemp-implements",
                ),
                (
                    "outline-element:c:outline/Pack#e3m9",
                    "hemp",
                    "c:story/FulfilOrder#a7k2",
                    "hemp-designs",
                ),
                (
                    "outline-element:c:outline/Pack#e3m9",
                    "id",
                    "form:component://c/screen/C/Pack.xml#PackForm",
                    "hemp-implements",
                ),
                (
                    "outline-element:c:outline/Pack#e3m9",
                    "hemp",
                    "c:outline/Done",
                    "hemp-target",
                ),
                (
                    "outline-field:c:outline/Pack#f2rd",
                    "id",
                    "field:mantle.shipment.ShipmentItem.quantity",
                    "hemp-maps",
                ),
            ],
        ),
        (
            "data-statement/Shipment.xml",
            r#"<data-concept title="Shipment"><statement id="d1aa"><text>A shipment has items.</text>
                <link type="designs" ref="story/F#a7k2"/><link type="implements" artifact="entity:mantle.shipment.Shipment"/></statement></data-concept>"#,
            &[
                "data-concept:c:data-statement/Shipment",
                "data-statement:c:data-statement/Shipment#d1aa",
            ],
            &[
                (
                    "data-statement:c:data-statement/Shipment#d1aa",
                    "hemp",
                    "c:story/F#a7k2",
                    "hemp-designs",
                ),
                (
                    "data-statement:c:data-statement/Shipment#d1aa",
                    "id",
                    "entity:mantle.shipment.Shipment",
                    "hemp-implements",
                ),
            ],
        ),
        (
            "process/Reserve.xml",
            r#"<process-outline title="Reserve"><link type="designs" ref="story/F#a5hd"/>
                <link type="implements" artifact="service:c.ReserveServices.reserve#Inventory"/>
                <trigger>An order is placed</trigger><step id="t1aa"><text>Find stock</text><link type="code" file="src/reserve.rs"/></step></process-outline>"#,
            &[
                "process-outline:c:process/Reserve",
                "process-step:c:process/Reserve#t1aa",
            ],
            &[
                (
                    "process-outline:c:process/Reserve",
                    "hemp",
                    "c:story/F#a5hd",
                    "hemp-designs",
                ),
                (
                    "process-outline:c:process/Reserve",
                    "id",
                    "service:c.ReserveServices.reserve#Inventory",
                    "hemp-implements",
                ),
                (
                    "process-step:c:process/Reserve#t1aa",
                    "id",
                    "file:component://c/src/reserve.rs",
                    "hemp-code",
                ),
            ],
        ),
        (
            "interface/Carrier.xml",
            r#"<system-interface title="Carrier"><link type="implements" artifact="rest:/carrier"/><format>JSON</format>
                <field id="f1aa" label="Weight"><link type="maps" artifact="field:mantle.shipment.Shipment.weight"/></field></system-interface>"#,
            &[
                "interface:c:interface/Carrier",
                "interface-field:c:interface/Carrier#f1aa",
            ],
            &[
                (
                    "interface:c:interface/Carrier",
                    "id",
                    "rest:/carrier",
                    "hemp-implements",
                ),
                (
                    "interface-field:c:interface/Carrier#f1aa",
                    "id",
                    "field:mantle.shipment.Shipment.weight",
                    "hemp-maps",
                ),
            ],
        ),
        (
            "scenario/F.xml",
            r#"<test-scenario story="story/F"><link type="spec" artifact="script:component://c/test/F.spec.js"/>
                <step id="c5jx"><text>Pack it</text><link type="tests" ref="story/F#a7k2"/></step></test-scenario>"#,
            &["scenario:c:scenario/F", "scenario-step:c:scenario/F#c5jx"],
            &[
                (
                    "scenario:c:scenario/F",
                    "id",
                    "script:component://c/test/F.spec.js",
                    "hemp-spec",
                ),
                (
                    "scenario-step:c:scenario/F#c5jx",
                    "hemp",
                    "c:story/F#a7k2",
                    "hemp-tests",
                ),
            ],
        ),
        (
            "review/F.xml",
            r#"<implementation-review story="story/F"><round started="2026-12-01" commit="abc">
                <item id="v1aa" support="supported" accepted="true"><link type="reviews" ref="story/F#a7k2"/></item></round></implementation-review>"#,
            &["review:c:review/F", "review-item:c:review/F#v1aa"],
            &[("review-item:c:review/F#v1aa", "hemp", "c:story/F#a7k2", "hemp-reviews")],
        ),
    ];
    for (path, text, want_ids, want_refs) in cases {
        let location = format!("component://c/hemp/{path}");
        let index = read(ArtifactKind::Hemp, &location, text);
        assert_eq!(ids(&index), *want_ids, "{path}");
        assert_eq!(refs_of(&index), *want_refs, "{path}");
        assert!(
            index.refs.iter().all(|row| row.origin == "xml" && !row.resolved),
            "{path}"
        );
    }
    // an actor's earlier id is an alias in its own file
    let actors = read(
        ArtifactKind::Hemp,
        "component://c/hemp/actors.xml",
        r#"<actors><actor name="Business Analyst" was="Analyst"/></actors>"#,
    );
    assert_eq!(
        aliases_of(row(&actors, "actor:c:actors#BusinessAnalyst")),
        ["c:actors#Analyst"]
    );
}

#[test]
fn a_link_the_registry_does_not_allow_there_is_no_reference() {
    let index = read(
        ArtifactKind::Hemp,
        "component://c/hemp/outline/Pack.xml",
        r#"<screen-outline title="Pack"><section id="s1aa">
            <element id="e1aa"><link type="reviews" ref="story/F#a7k2"/><link type="implements" ref="story/F"/>
                <link type="bogus" ref="story/F"/><link type="designs" artifact="screen:component://c/screen/A.xml"/>
                <link type="designs" ref="::"/><link type="designs" ref="story/F#a7k2"/>
                <link type="code" file="../other/src/a.rs"/><link type="code" file="src/./a.rs"/></element>
            <element><link type="designs" ref="story/F#a1aa"/><field id="f1aa" label="Kept"/></element>
        </section></screen-outline>"#,
    );
    // a type not written from an element, a target of the wrong attribute, an unknown type and a bad reference are left
    // out; an element with no id has no row and no links, the field in it is kept
    assert_eq!(
        refs_of(&index),
        [(
            "outline-element:c:outline/Pack#e1aa",
            "hemp",
            "c:story/F#a7k2",
            "hemp-designs"
        )]
    );
    assert_eq!(
        row(&index, "outline-field:c:outline/Pack#f1aa").parent.as_deref(),
        Some("outline-section:c:outline/Pack#s1aa")
    );
}

#[test]
fn a_file_with_a_duplicate_id_is_refused_naming_the_ids() {
    let text = r#"<process-story title="F">
        <activity id="a1aa"><action>one</action></activity>
        <alternate after="a1aa"><activity id="a1aa"><action>two</action></activity></alternate>
        <activity id="a2bb"/><activity id="a2bb" removed="true"/><activity id="a3cc"/>
    </process-story>"#;
    let err = extract(&info(ArtifactKind::Hemp, "component://c/hemp/story/F.xml"), text).unwrap_err();
    assert!(err.contains("a1aa, a2bb") && !err.contains("a3cc"), "{err}");
    // an overlap and a gap share their letter, and so their ids
    let err = extract(
        &info(ArtifactKind::Hemp, "component://c/hemp/analysis/F.xml"),
        r#"<analysis story="story/F"><overlap id="n1aa"/><gap id="n1aa"/></analysis>"#,
    )
    .unwrap_err();
    assert!(err.contains("n1aa"), "{err}");
}

#[test]
fn an_activitys_long_sentence_is_cut_to_the_summary_column() {
    let action = "x".repeat(300);
    let text = format!(
        r#"<process-story title="F"><activity id="a1aa" actors="Packer"><action>{action}</action></activity></process-story>"#
    );
    let index = read(ArtifactKind::Hemp, "component://c/hemp/story/F.xml", &text);
    let summary = &row(&index, "activity:c:story/F#a1aa").summary;
    assert_eq!(summary.chars().count(), SUMMARY_LENGTH);
    assert!(summary.starts_with("Packer xxx") && summary.ends_with('…'), "{summary}");
}

#[test]
fn a_board_links_its_elements_and_leaves_the_deleted_ones_out() {
    let text = r#"{
  "type": "excalidraw",
  "elements": [
    {
      "id": "one",
      "type": "rectangle",
      "link": "hemp:my-site:story/FulfilOrder#a7k2"
    },
    {
      "id": "gone",
      "type": "rectangle",
      "isDeleted": true,
      "link": "hemp:my-site:story/FulfilOrder#a2xp"
    },
    {
      "id": "two",
      "type": "text",
      "link": "artifact:entity:mantle.order.OrderHeader"
    },
    { "id": "plain", "type": "text", "link": null },
    { "id": "web", "type": "text", "link": "https://example.com" },
    { "id": "bare", "type": "text", "link": "hemp:story/FulfilOrder" }
  ]
}"#;
    let index = read(
        ArtifactKind::Board,
        "component://my-site/hemp/board/Session.excalidraw",
        text,
    );
    assert_eq!(ids(&index), ["board:my-site:board/Session"]);
    let board = "board:my-site:board/Session";
    assert_eq!(
        refs_of(&index),
        [
            (board, "hemp", "my-site:story/FulfilOrder#a7k2", "hemp-drawn"),
            (board, "id", "entity:mantle.order.OrderHeader", "hemp-drawn"),
        ]
    );
    let lines: Vec<u32> = index.refs.iter().map(|row| row.line).collect();
    assert_eq!(lines, [7, 18]);

    // a layout sketch is a board named for its path in outline/
    let sketch = read(
        ArtifactKind::Board,
        "component://my-site/hemp/outline/Pack.excalidraw",
        r#"{"elements":[]}"#,
    );
    assert_eq!(ids(&sketch), ["board:my-site:outline/Pack"]);
    // a board that does not read is an error
    assert!(extract(
        &info(ArtifactKind::Board, "component://my-site/hemp/board/Bad.excalidraw"),
        "{"
    )
    .is_err());
}

#[test]
fn a_tag_in_an_xml_file_is_a_reference_from_the_element_it_is_before() {
    let location = "component://my-site/screen/MySite/Pack.xml";
    let text = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- hemp: my-site:outline/Pack -->
<screen>
    <transition name="packShipment"><default-response url="."/></transition>
    <widgets>
        <!-- an ordinary comment -->
        <!-- hemp: my-site:outline/Pack#e3m9, my-site:outline/Pack#e4aa -->
        <form-single name="PackForm" transition="packShipment">
            <!-- hemp: my-site:outline/Pack#f2rd story/NoComponent -->
            <field name="quantity"><default-field><text-line/></default-field></field>
        </form-single>
    </widgets>
</screen>"#;
    let index = crate::index::extract::extract(&info(ArtifactKind::Screen, location), text).unwrap();
    let tags: Vec<(&str, &str, &str, &str)> = refs_of(&index)
        .into_iter()
        .filter(|(_, _, _, ref_type)| *ref_type == TAG_REF_TYPE)
        .collect();
    let form = "form:component://my-site/screen/MySite/Pack.xml#PackForm";
    assert_eq!(
        tags,
        [
            // before the root: the screen
            (
                "screen:component://my-site/screen/MySite/Pack.xml",
                "hemp",
                "my-site:outline/Pack",
                "hemp-tag"
            ),
            (form, "hemp", "my-site:outline/Pack#e3m9", "hemp-tag"),
            (form, "hemp", "my-site:outline/Pack#e4aa", "hemp-tag"),
            // a form field is an artifact of its own; a reference with no component is no tag's
            (
                "form-field:component://my-site/screen/MySite/Pack.xml#PackForm@quantity",
                "hemp",
                "my-site:outline/Pack#f2rd",
                "hemp-tag"
            ),
        ]
    );
    let lines: Vec<u32> = index
        .refs
        .iter()
        .filter(|row| row.ref_type == TAG_REF_TYPE)
        .map(|row| row.line)
        .collect();
    assert_eq!(lines, [3, 8, 8, 10]);

    // a tag inside an element, before a child on the same line: the child's, by its column
    let one_line = crate::index::extract::extract(
        &info(ArtifactKind::Screen, "component://c/screen/One.xml"),
        r#"<screen><widgets><!-- hemp: c:outline/One#e1aa --><form-single name="F"/></widgets></screen>"#,
    )
    .unwrap();
    assert_eq!(
        refs_of(&one_line),
        [(
            "form:component://c/screen/One.xml#F",
            "hemp",
            "c:outline/One#e1aa",
            "hemp-tag"
        )]
    );
    // a comment on the line the previous element ends on is that element's, not the next one's tag
    let after = crate::index::extract::extract(
        &info(ArtifactKind::Screen, "component://c/screen/After.xml"),
        "<screen><widgets><form-single name=\"A\"/><!-- hemp: c:outline/One#e1aa -->\n<form-single name=\"B\"/></widgets></screen>",
    )
    .unwrap();
    assert!(refs_of(&after).is_empty(), "{:?}", refs_of(&after));

    // a service file's root makes no artifact: a tag before a service is the service's
    let services = crate::index::extract::extract(
        &info(ArtifactKind::Service, "component://my-site/service/my/PackServices.xml"),
        r#"<services>
    <!-- hemp: my-site:process/Pack -->
    <service verb="pack" noun="Shipment"/>
</services>"#,
    )
    .unwrap();
    assert_eq!(
        refs_of(&services),
        [(
            "service:my.PackServices.pack#Shipment",
            "hemp",
            "my-site:process/Pack",
            "hemp-tag"
        )]
    );
}

#[test]
fn a_tag_in_rust_or_a_qvue_makes_a_file_artifact_with_its_references_by_line() {
    let rust = read(
        ArtifactKind::Rust,
        "component://my-site/src/reserve.rs",
        "use x;\n\n// hemp: my-site:process/ReserveInventory\npub fn reserve() {}\n/// hemp: my-site:process/ReserveInventory#t1aa\nfn step() {}\nlet s = \"// hemp: not a line of its own\";\n",
    );
    assert_eq!(ids(&rust), ["file:component://my-site/src/reserve.rs"]);
    let file = row(&rust, "file:component://my-site/src/reserve.rs");
    assert_eq!((file.kind.as_str(), file.short_name.as_str()), ("file", "reserve.rs"));
    let found: Vec<(&str, u32, &str)> = rust
        .refs
        .iter()
        .map(|row| (row.to_name.as_str(), row.line, row.origin.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("my-site:process/ReserveInventory", 3, "rust"),
            ("my-site:process/ReserveInventory#t1aa", 5, "rust")
        ]
    );

    let qvue = read(
        ArtifactKind::ScreenText,
        "component://my-site/screen/MySite/Pack.qvue",
        "<template>\n  <!-- hemp: my-site:outline/Pack#e3m9 -->\n  <div/>\n</template>\n<script>\n// hemp: my-site:outline/Pack\n</script>\n",
    );
    assert_eq!(
        refs_of(&qvue),
        [
            (
                "file:component://my-site/screen/MySite/Pack.qvue",
                "hemp",
                "my-site:outline/Pack#e3m9",
                "hemp-tag"
            ),
            (
                "file:component://my-site/screen/MySite/Pack.qvue",
                "hemp",
                "my-site:outline/Pack",
                "hemp-tag"
            ),
        ]
    );
    // a file with no tag gives nothing; Rust outside src/ and a Cargo.toml are not read
    assert!(
        read(ArtifactKind::Rust, "component://my-site/src/lib.rs", "fn main() {}\n")
            .artifacts
            .is_empty()
    );
    assert!(is_tag_scanned(ArtifactKind::Rust, "component://my-site/src/a/b.rs"));
    assert!(!is_tag_scanned(ArtifactKind::Rust, "component://my-site/build.rs"));
    assert!(!is_tag_scanned(ArtifactKind::Rust, "component://my-site/Cargo.toml"));
    assert!(is_tag_scanned(
        ArtifactKind::Client,
        "component://webroot/screen/webroot/js/WebrootVue.js"
    ));
    // a module of a component's page, as the parts of a page that loads them by itself are
    let module = read(
        ArtifactKind::ScreenText,
        "component://my-site/screen/sitestatic/js/pack.mjs",
        "// hemp: my-site:outline/Pack\nexport const pack = () => {}\n",
    );
    assert_eq!(
        refs_of(&module),
        [(
            "file:component://my-site/screen/sitestatic/js/pack.mjs",
            "hemp",
            "my-site:outline/Pack",
            "hemp-tag"
        )]
    );
    // generated bundles and webroot's test scripts are not
    for generated in [
        "component://webroot/screen/webroot/js/a.min.mjs",
        "component://webroot/screen/webroot/js/WebrootVue.qvt.js",
        "component://webroot/screen/webroot/js/WebrootVue.qvt.render.js",
        "component://webroot/screen/webroot/js/a.min.js",
        "component://webroot/test/client/Webroot.spec.js",
    ] {
        assert!(!is_tag_scanned(ArtifactKind::Client, generated), "{generated}");
    }
    assert!(!is_tag_scanned(
        ArtifactKind::ScreenText,
        "component://c/screen/static/a.render.js"
    ));
    assert!(!is_tag_scanned(
        ArtifactKind::Client,
        "component://webroot/screen/webroot/css/a.min.css"
    ));
    // a spec, which the index reads as a script, has its tags too
    let spec = read(
        ArtifactKind::Script,
        "component://my-site/test/Pack.spec.js",
        "spec('Pack', () => {\n  // hemp: my-site:scenario/FulfilOrder#c5jx\n  feature('packs', () => {});\n});\n",
    );
    assert!(refs_of(&spec).contains(&(
        "script:component://my-site/test/Pack.spec.js",
        "hemp",
        "my-site:scenario/FulfilOrder#c5jx",
        "hemp-tag"
    )));
}

#[test]
fn a_style_sheet_and_a_page_have_their_tags_read_but_not_a_pages_code_samples() {
    let css = read(
        ArtifactKind::ScreenText,
        "component://my-site/screen/MySite/site.css",
        "/* hemp: my-site:graphic-design/Look#g1aa */\n.a { color: red; } /* hemp: my-site:outline/No */\n",
    );
    let sheet = "file:component://my-site/screen/MySite/site.css";
    assert_eq!(
        refs_of(&css),
        [(sheet, "hemp", "my-site:graphic-design/Look#g1aa", "hemp-tag")]
    );
    let page = read(
        ArtifactKind::Doc,
        "component://my-site/docs/screen/Packing.md",
        "# Packing\n```inline code``` is no fence\n<!-- hemp: my-site:story/FulfilOrder my-site:outline/Pack -->\n\nA tag \
         is:\n\n```\n<!-- hemp: \
         my-site:outline/Sample -->\n```\n\n    <!-- hemp: my-site:outline/Indented -->\n",
    );
    let id = "file:component://my-site/docs/screen/Packing.md";
    assert_eq!(
        refs_of(&page),
        [
            (id, "hemp", "my-site:story/FulfilOrder", "hemp-tag"),
            (id, "hemp", "my-site:outline/Pack", "hemp-tag")
        ]
    );
    assert_eq!((page.refs[0].line, page.refs[0].origin.as_str()), (3, "markdown"));
    for (path, is_page) in [
        ("docs/Packing.md", true),
        ("docs/screen/sales/Orders.md", true),
        ("docs/plan/Next.md", false),
        ("docs/plans/archive/Old.md", false),
        ("docs/images/pack.png", false),
        ("docs/.md", false),
        ("docs/../README.md", false),
        ("README.md", false),
    ] {
        assert_eq!(is_doc_page(path), is_page, "{path}");
    }
    let other = "component://other/docs/A.md";
    assert_eq!(
        page_location("my-site", "docs/A.md").as_deref(),
        Some("component://my-site/docs/A.md")
    );
    assert_eq!(page_location("my-site", other).as_deref(), Some(other));
    assert_eq!(page_location("my-site", "component://other/src/a.rs"), None);
    assert_eq!(written_page("my-site", "component://my-site/docs/A.md"), "docs/A.md");
    assert_eq!(written_page("my-site", other), other);
}

#[test]
fn a_graphic_design_and_a_deployment_plan_have_their_items_and_links() {
    let design = read(
        ArtifactKind::Hemp,
        "component://my-site/hemp/graphic-design/Look.xml",
        r#"<graphic-design title="Look"><link type="styles" ref="outline/Pack"/>
    <rule id="g1aa" title="Status colors"><text>Late is red.</text><reason>Seen from afar.</reason>
        <link type="code" file="screen/MySite/site.css"/></rule></graphic-design>"#,
    );
    let look = "graphic-design:my-site:graphic-design/Look";
    let rule = "style-rule:my-site:graphic-design/Look#g1aa";
    assert_eq!(ids(&design), [look, rule]);
    assert_eq!(row(&design, rule).summary, "Status colors");
    assert_eq!(
        refs_of(&design),
        [
            (look, "hemp", "my-site:outline/Pack", "hemp-styles"),
            (
                rule,
                "id",
                "file:component://my-site/screen/MySite/site.css",
                "hemp-code"
            )
        ]
    );
    let plan = read(
        ArtifactKind::Hemp,
        "component://my-site/hemp/deployment/GoLive.xml",
        r#"<deployment-plan title="Go live">
    <environment id="e1aa" title="Production"><text>the shop's work</text></environment>
    <migration id="m1aa" title="Open orders"><text>loaded once</text>
        <link type="maps" artifact="entity:my.Order"/><link type="implements" artifact="data:component://my-site/data/O.xml"/></migration>
    <step id="c1aa" actors="Packer other:Carrier"><text>packs the first order</text>
        <link type="serves" ref="story/FulfilOrder#a7k2" pin="1a2b3c4d"/></step>
</deployment-plan>"#,
    );
    let (item, step) = (
        "migration-item:my-site:deployment/GoLive#m1aa",
        "cutover-step:my-site:deployment/GoLive#c1aa",
    );
    assert_eq!(
        ids(&plan),
        [
            "deployment-plan:my-site:deployment/GoLive",
            "environment:my-site:deployment/GoLive#e1aa",
            item,
            step
        ]
    );
    assert_eq!(
        refs_of(&plan),
        [
            (item, "id", "entity:my.Order", "hemp-maps"),
            (item, "id", "data:component://my-site/data/O.xml", "hemp-implements"),
            (step, "hemp", "my-site:actors#Packer", "hemp-actor"),
            (step, "hemp", "other:actors#Carrier", "hemp-actor"),
            (step, "hemp", "my-site:story/FulfilOrder#a7k2", "hemp-serves")
        ]
    );
    assert_eq!(plan.refs[4].pin.as_deref(), Some("1a2b3c4d"));
}

#[test]
fn links_and_tags_resolve_exactly_in_the_memory_index() {
    let story = read(
        ArtifactKind::Hemp,
        "component://my-site/hemp/story/FulfilOrder.xml",
        STORY,
    );
    let outline = read(
        ArtifactKind::Hemp,
        "component://my-site/hemp/outline/Pack.xml",
        r#"<screen-outline title="Pack"><section id="s1aa"><element id="e3m9">
            <link type="designs" ref="story/FulfilOrder#a7k2"/>
            <link type="designs" ref="story/Old#a8wn"/>
            <link type="designs" ref="story/FulfilOrder#a9m4"/>
            <link type="designs" ref="story/FulfilOrder#a7k"/>
            <link type="designs" ref="other:story/FulfilOrder#a7k2"/>
        </element></section></screen-outline>"#,
    );
    let sketch = read(
        ArtifactKind::Board,
        "component://my-site/hemp/outline/Pack.excalidraw",
        r#"{"elements":[{"link":"hemp:my-site:outline/Pack#e3m9"},{"link":"hemp:my-site:outline/Pack"}]}"#,
    );
    let screen = read(
        ArtifactKind::Screen,
        "component://my-site/screen/MySite/Pack.xml",
        "<!-- hemp: my-site:outline/Pack -->\n<screen/>",
    );
    let mut index = crate::index::MemoryIndex::default();
    for file in [story, outline, sketch, screen] {
        index.take_rows("/tmp/x".to_string(), file);
    }
    index.resolve_all(&|_| false);
    let to = |from: &str| -> Vec<Option<&str>> {
        index
            .refs
            .iter()
            .filter(|(_, row)| row.from == from)
            .map(|(_, row)| row.to_id.as_deref())
            .collect()
    };
    assert_eq!(
        to("outline-element:my-site:outline/Pack#e3m9"),
        [
            Some("activity:my-site:story/FulfilOrder#a7k2"),
            // through the alias
            Some("activity:my-site:story/FulfilOrder#a8wn"),
            // the tombstone
            Some("activity:my-site:story/FulfilOrder#a9m4"),
            // never the nearest match, nor another component's
            None,
            None,
        ]
    );
    // a layout sketch's reference is its outline's
    assert_eq!(
        to("board:my-site:outline/Pack"),
        [
            Some("outline-element:my-site:outline/Pack#e3m9"),
            Some("outline:my-site:outline/Pack")
        ]
    );
    assert_eq!(
        to("screen:component://my-site/screen/MySite/Pack.xml"),
        [Some("outline:my-site:outline/Pack")]
    );
}

/// A tombstone keeps its item's content, hidden (§3.2: Restore is undoing it): the index reads it as the item removed,
/// with none of its actors, detail or links as references, so it counts for nothing (an analysed link of a removed gap
/// analyses nothing), and the check does not read its sentence.
#[test]
fn a_tombstone_with_its_content_has_no_references_and_is_not_checked() {
    let story = read(
        ArtifactKind::Hemp,
        "component://my-site/hemp/story/Fulfil.xml",
        r#"<process-story title="Fulfil">
            <activity id="a1aa" actors="Packer" removed="true" detail="story/Pack"><action>submits the order</action></activity>
            <activity id="a2bb" actors="Packer"><action>packs</action></activity>
        </process-story>"#,
    );
    let tombstone = row(&story, "activity:my-site:story/Fulfil#a1aa");
    assert!(is_removed(tombstone));
    assert_eq!(tombstone.summary, REMOVED_MARK);
    assert!(refs_of(&story)
        .iter()
        .all(|(from, ..)| *from != "activity:my-site:story/Fulfil#a1aa"));
    assert_eq!(refs_of(&story).len(), 1, "only the live activity's actor");
    let analysis = read(
        ArtifactKind::Hemp,
        "component://my-site/hemp/analysis/Fulfil.xml",
        r#"<analysis story="story/Fulfil">
            <gap id="n1aa" removed="true"><text>None.</text><link type="analysed" ref="story/Fulfil#a2bb"/></gap>
        </analysis>"#,
    );
    assert!(analysis.refs.iter().all(|row| row.ref_type != "hemp-analysed"));
    // the check reads no sentence of a tombstone: its "submits" and its actor go unremarked
    let problems = crate::hemp::check::file_problems(
        "/tmp/x",
        "component://my-site/hemp/story/Fulfil.xml",
        "my-site",
        r#"<process-story title="Fulfil">
            <activity id="a1aa" actors="System" removed="true"><action>submits the order</action></activity>
        </process-story>"#,
    );
    assert!(problems.is_empty(), "{problems:?}");
}

/// A renamed file's root keeps where it was (its `was`, §3.2): the file and each of its items resolve by the old
/// reference, the items with their ids, in this component or from another.
#[test]
fn a_renamed_files_alias_resolves_the_file_and_its_items() {
    let story = read(
        ArtifactKind::Hemp,
        "component://my-site/hemp/story/Fulfil.xml",
        r#"<process-story title="Fulfil" was="story/FulfilOrder other:story/Older">
            <activity id="a7k2" actors="Packer"><action>packs</action></activity>
        </process-story>"#,
    );
    assert_eq!(
        aliases_of(row(&story, "story:my-site:story/Fulfil")),
        ["my-site:story/FulfilOrder", "other:story/Older"]
    );
    assert_eq!(
        aliases_of(row(&story, "activity:my-site:story/Fulfil#a7k2")),
        ["my-site:story/FulfilOrder#a7k2", "other:story/Older#a7k2"]
    );
    let outline = read(
        ArtifactKind::Hemp,
        "component://my-site/hemp/outline/Pack.xml",
        r#"<screen-outline title="Pack"><section id="s1aa"><element id="e3m9">
            <link type="designs" ref="story/FulfilOrder#a7k2"/>
            <link type="target" ref="other:outline/Gone"/>
        </element></section></screen-outline>"#,
    );
    let board = read(
        ArtifactKind::Board,
        "component://my-site/hemp/board/Talk.excalidraw",
        r#"{"elements":[{"link":"hemp:my-site:story/FulfilOrder"}]}"#,
    );
    let mut index = crate::index::MemoryIndex::default();
    for file in [story, outline, board] {
        index.take_rows("/tmp/x".to_string(), file);
    }
    index.resolve_all(&|_| false);
    let to = |from: &str| -> Vec<Option<&str>> {
        index
            .refs
            .iter()
            .filter(|(_, row)| row.from == from)
            .map(|(_, row)| row.to_id.as_deref())
            .collect()
    };
    assert_eq!(
        to("outline-element:my-site:outline/Pack#e3m9"),
        [Some("activity:my-site:story/Fulfil#a7k2"), None]
    );
    assert_eq!(to("board:my-site:board/Talk"), [Some("story:my-site:story/Fulfil")]);
}

/// An element's tag is its leading tag comments as the lossless layer's set-tag and remove-tag read them: a tag a blank
/// line above is no element's, two tag comments directly before an element are both its.
#[test]
fn an_xml_tag_is_the_leading_tag_comments_the_editor_writes() {
    let text = "<screen>\n    <!-- hemp: c:outline/Far -->\n\n    <form-single name=\"A\"/>\n    <!-- hemp: c:outline/One#e1aa -->\n    <!-- a note -->\n    <!-- hemp: c:outline/One#e2bb -->\n    <form-single name=\"B\"/>\n</screen>";
    let tags = xml_tags(text);
    assert_eq!(tags.len(), 1, "{tags:?}");
    let (at, refs) = tags.into_iter().next().unwrap();
    assert_eq!(at.0, 8);
    let refs: Vec<String> = refs.iter().map(ToString::to_string).collect();
    assert_eq!(refs, ["c:outline/One#e1aa", "c:outline/One#e2bb"]);
}

fn broken(cause: &str, line: u32) -> BrokenLink {
    BrokenLink {
        path: "/c/x/hemp/outline/Pack.xml".to_string(),
        line,
        column: 1,
        ref_type: "hemp-designs".to_string(),
        from: "outline:x:outline/Pack".to_string(),
        to_name: "x:story/F#a1aa".to_string(),
        target: "activity:x:story/F#a1aa".to_string(),
        cause: cause.to_string(),
        moved_to: Vec::new(),
    }
}

/// The broken links kept for their save: each once, a later keep beside the earlier, the oldest files' gone past the
/// cap, and taken once by the file that caused them.
#[test]
fn broken_links_are_kept_by_their_cause_up_to_the_cap_and_taken_once() {
    let mut kept = BrokenLinks::default();
    kept.keep_capped(&[broken("/a", 1), broken("/a", 1)], 2);
    kept.keep_capped(&[broken("/a", 2), broken("/b", 1)], 2);
    kept.keep_capped(&[broken("/c", 1)], 2);
    // /a was the oldest file: gone past the cap of two
    assert!(kept.take(&["/a".into()]).is_empty());
    assert_eq!(
        kept.take(&["/b".into(), "/c".into()]),
        [broken("/b", 1), broken("/c", 1)]
    );
    assert!(kept.take(&["/b".into()]).is_empty());
    kept.keep_capped(&[broken("/d", 1)], 2);
    kept.keep_capped(&[broken("/d", 2)], 2);
    assert_eq!(kept.take(&["/d".into()]), [broken("/d", 1), broken("/d", 2)]);
}

/// What a `code` link's `file` may name (§3.4): a path in the component, or a crate's Rust file under its `src/`.
#[test]
fn a_code_links_file_is_in_the_component_or_in_a_crate() {
    assert_eq!(
        code_location("c", "/src/a.rs").as_deref(),
        Some("component://c/src/a.rs")
    );
    let smtp = "crate://moqui-host/src/smtp.rs";
    assert_eq!(code_location("c", smtp).as_deref(), Some(smtp));
    for refused in [
        "",
        "src/../a.rs",
        "component://d/src/a.rs",
        "crate://moqui-host",
        "crate:///src/a.rs",
        "crate://moqui-host/Cargo.toml",
        "crate://moqui-host/tests/a.rs",
        "crate://moqui-host/src/../../a.rs",
    ] {
        assert_eq!(code_location("c", refused), None, "{refused}");
    }
}

/// The index reads the tagged Rust of the framework's crates, and no test beside the code: its tags are fixtures.
#[test]
fn the_tagged_files_of_the_crates_are_read_and_their_tests_are_not() {
    let dir = std::env::temp_dir().join(format!("moqui-index-crates-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let tag = "// hemp: my-site:interface/Mail\n";
    for (path, text) in [
        ("moqui-x/src/smtp.rs", tag),
        ("moqui-x/src/deep/er.rs", tag),
        ("moqui-x/src/plain.rs", "fn a() {}\n"),
        ("moqui-x/src/smtp_tests.rs", tag),
        ("moqui-x/src/tests.rs", tag),
        ("moqui-x/src/testdata/a.rs", tag),
        ("moqui-x/tests/it.rs", tag),
        ("moqui-x/target/src/a.rs", tag),
    ] {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let files = crate::index::tagged_crate_files(&dir);
    let found: Vec<&str> = files.iter().map(|file| file.location.as_str()).collect();
    let info = FileInfo {
        path: "smtp.rs",
        location: "crate://moqui-x/src/smtp.rs",
        component: "framework",
        kind: ArtifactKind::Rust,
    };
    let read = scanned_file(&info, tag);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(found, ["crate://moqui-x/src/deep/er.rs", "crate://moqui-x/src/smtp.rs"]);
    assert_eq!(read.artifacts[0].id, "file:crate://moqui-x/src/smtp.rs");
    assert_eq!(read.refs[0].to_name, "my-site:interface/Mail");
}

/// A script added is what a `code` link to its file, resolved to none before, goes to.
#[test]
fn a_script_is_named_as_a_file_by_a_code_link() {
    let read = read(ArtifactKind::Script, "component://c/service/a.js", "const a = 1\n");
    let names = crate::index::resolve::Resolver::names_of(&read.artifacts);
    assert!(
        names.contains(&"file:component://c/service/a.js".to_string()),
        "{names:?}"
    );
}

/// The crates are those of the checkout the framework component is in, a worktree's its own; a package has none.
#[test]
fn the_crates_are_those_beside_the_framework_component() {
    let dir = std::env::temp_dir().join(format!("moqui-index-beside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for checkout in ["main", "worktree", "package"] {
        std::fs::create_dir_all(dir.join(checkout).join("runtime/components/base/framework")).unwrap();
    }
    for checkout in ["main", "worktree"] {
        std::fs::create_dir_all(dir.join(checkout).join("crates")).unwrap();
        std::fs::write(dir.join(checkout).join("Cargo.toml"), "").unwrap();
    }
    let real = std::fs::canonicalize(&dir).unwrap();
    let found =
        |checkout: &str| crate::index::crates_beside(&dir.join(checkout).join("runtime/components/base/framework"));
    let (main, worktree, package) = (found("main"), found("worktree"), found("package"));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(main, Some(real.join("main/crates")));
    assert_eq!(worktree, Some(real.join("worktree/crates")));
    assert_eq!(package, None);
}
