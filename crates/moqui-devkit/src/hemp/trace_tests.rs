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

//! The trace on the rows the extractor reads from a small HEMP set and its screen and spec, resolved as the memory
//! index resolves them (plans/archive/Dev-HEMP.md §3.1, §3.3, §3.4): an objective of activity a7k2 in story
//! FulfilOrder, which story Summary's high-level activity details (and which details Summary back, a loop); an outline
//! element designing a7k2 (and a tombstone, an item by its earlier reference, an item of a component not loaded and one
//! that is not there) and implemented by a form of the Pack screen, which with its form and a form field carries tags;
//! a scenario step testing a7k2 with the scenario's spec.

use super::*;
use crate::autodoc::source::MemorySource;
use crate::index::extract::{extract, FileInfo};
use crate::index::MemoryIndex;
use crate::ArtifactKind;

const SCREEN: &str = "screen:component://my-site/screen/MySite/Pack.xml";
const FORM: &str = "form:component://my-site/screen/MySite/Pack.xml#PackForm";
const FORM_FIELD: &str = "form-field:component://my-site/screen/MySite/Pack.xml#PackForm@quantity";
const OUTLINE: &str = "outline:my-site:outline/Pack";
const SECTION: &str = "outline-section:my-site:outline/Pack#s6vb";
const ELEMENT: &str = "outline-element:my-site:outline/Pack#e3m9";
const FIELD: &str = "outline-field:my-site:outline/Pack#f2rd";
const STORY: &str = "story:my-site:story/FulfilOrder";
const ACTIVITY: &str = "activity:my-site:story/FulfilOrder#a7k2";
const SIBLING: &str = "activity:my-site:story/FulfilOrder#a4tc";
const LOOP: &str = "activity:my-site:story/FulfilOrder#a3lp";
const MOVED: &str = "activity:my-site:story/FulfilOrder#a6al";
const TOMBSTONE: &str = "activity:my-site:story/FulfilOrder#a9m4";
const SUMMARY: &str = "story:my-site:story/Summary";
const HIGH: &str = "activity:my-site:story/Summary#a1sm";
const CASE: &str = "business-case:my-site:business-case";
const OBJECTIVE: &str = "objective:my-site:business-case#o2bc";
const ACTOR: &str = "actor:my-site:actors#Packer";
const OTHER: &str = "activity:my-site:story/Receive#a5rc";
const BOARD: &str = "board:my-site:board/Overview";
const SCENARIO: &str = "scenario:my-site:scenario/FulfilOrder";
const STEP: &str = "scenario-step:my-site:scenario/FulfilOrder#c5jx";
const SPEC: &str = "script:component://my-site/test/FulfilOrder.spec.js";
const CODE: &str = "file:component://my-site/src/pack.rs";
const UNTAGGED: &str = "outline-field:my-site:outline/Pack#f3wt";
const PROCESS: &str = "process-outline:my-site:process/Reserve";
const PROCESS_STEP: &str = "process-step:my-site:process/Reserve#t1rs";
const RESERVE: &str = "file:component://my-site/src/reserve.rs";

const FILES: &[(ArtifactKind, &str, &str)] = &[
    (
        ArtifactKind::Hemp,
        "hemp/story/FulfilOrder.xml",
        r#"<process-story title="Fulfil Order">
    <activity id="a7k2" actors="Packer"><action>packs the shipment</action></activity>
    <activity id="a4tc" actors="Packer"><action>labels it</action></activity>
    <activity id="a3lp" detail="story/Summary"><action>goes back to the summary</action></activity>
    <activity id="a6al" was="story/Old#a6al"><action>weighs it</action></activity>
    <activity id="a9m4" removed="true"/>
</process-story>"#,
    ),
    (
        ArtifactKind::Hemp,
        "hemp/story/Summary.xml",
        r#"<process-story title="Summary">
    <activity id="a1sm" detail="story/FulfilOrder"><action>fulfils the order</action></activity>
</process-story>"#,
    ),
    (
        ArtifactKind::Hemp,
        "hemp/story/Receive.xml",
        r#"<process-story title="Receive"><activity id="a5rc" actors="Packer"><action>receives</action></activity></process-story>"#,
    ),
    (
        ArtifactKind::Hemp,
        "hemp/actors.xml",
        r#"<actors><actor name="Packer"/></actors>"#,
    ),
    (
        ArtifactKind::Hemp,
        "hemp/business-case.xml",
        r#"<business-case title="Why"><objective id="o2bc"><text>Pack fast</text>
    <link type="objective" ref="story/FulfilOrder#a7k2"/></objective></business-case>"#,
    ),
    (
        ArtifactKind::Hemp,
        "hemp/outline/Pack.xml",
        r#"<screen-outline title="Pack">
    <link type="implements" artifact="screen:component://my-site/screen/MySite/Pack.xml"/>
    <section id="s6vb" title="Shipment">
        <element id="e3m9" kind="form" label="Packed quantities">
            <link type="designs" ref="story/FulfilOrder#a7k2"/>
            <link type="designs" ref="mantle-usl:story/PackShipment#a1b2"/>
            <link type="designs" ref="story/FulfilOrder#a0zz"/>
            <link type="designs" ref="story/FulfilOrder#a9m4"/>
            <link type="designs" ref="story/Old#a6al" pin="0ld0ld00"/>
            <link type="implements" artifact="form:component://my-site/screen/MySite/Pack.xml#PackForm"/>
            <link type="code" file="src/pack.rs"/>
            <field id="f2rd" label="Quantity"><link type="maps" artifact="field:mantle.shipment.ShipmentItem.quantity"/></field>
            <field id="f3wt" label="Weight"/>
        </element>
    </section>
</screen-outline>"#,
    ),
    (
        ArtifactKind::Hemp,
        "hemp/scenario/FulfilOrder.xml",
        r#"<test-scenario story="story/FulfilOrder"><link type="spec" artifact="script:component://my-site/test/FulfilOrder.spec.js"/>
    <step id="c5jx"><text>Pack it</text><link type="tests" ref="story/FulfilOrder#a7k2"/></step></test-scenario>"#,
    ),
    (
        ArtifactKind::Board,
        "hemp/board/Overview.excalidraw",
        r#"{"elements":[{"id":"one","type":"rectangle","link":"hemp:my-site:story/FulfilOrder#a7k2"}]}"#,
    ),
    (
        ArtifactKind::Screen,
        "screen/MySite/Pack.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- hemp: my-site:outline/Pack -->
<screen>
    <transition name="pack"><default-response url="."/></transition>
    <widgets>
        <!-- hemp: my-site:outline/Pack#e3m9 -->
        <form-single name="PackForm" transition="pack">
            <!-- hemp: my-site:outline/Pack#f2rd -->
            <field name="quantity"><default-field><text-line/></default-field></field>
        </form-single>
    </widgets>
</screen>"#,
    ),
    (
        ArtifactKind::Hemp,
        "hemp/process/Reserve.xml",
        r#"<process-outline title="Reserve"><link type="designs" ref="story/FulfilOrder#a4tc"/>
    <step id="t1rs"><text>Reserve the stock</text></step></process-outline>"#,
    ),
    (
        ArtifactKind::Rust,
        "src/reserve.rs",
        "// hemp: my-site:process/Reserve#t1rs\nfn reserve() {}\n",
    ),
    (
        ArtifactKind::Script,
        "test/FulfilOrder.spec.js",
        "feature(\"packs\", { when() { return 1 }, then(found) { found == 1 } })\n",
    ),
];

/// The index the extractor and the resolver make of [`FILES`]; `src/pack.rs` is there, with no tag.
pub(crate) fn index() -> MemoryIndex {
    let mut index = MemoryIndex::default();
    for (kind, file, text) in FILES {
        let location = format!("component://my-site/{file}");
        let path = format!("/c/my-site/{file}");
        let info = FileInfo {
            path: &path,
            location: &location,
            component: "my-site",
            kind: *kind,
        };
        let read = extract(&info, text).unwrap_or_else(|err| panic!("{file}: {err}"));
        index.take_rows(path.clone(), read);
    }
    index.resolve_all(&|location: &str| location.ends_with("my-site/src/pack.rs"));
    index
}

fn ids(trace: &Trace) -> Vec<&str> {
    trace.nodes.iter().map(|node| node.id.as_str()).collect()
}

fn has_edge(trace: &Trace, from: &str, ref_type: &str, to: &str) -> bool {
    trace
        .edges
        .iter()
        .any(|edge| edge.from == from && edge.to == to && edge.ref_type == ref_type)
}

#[test]
fn links_point_up_or_down_by_the_registry() {
    for up in [
        "hemp-tag",
        "hemp-designs",
        "hemp-tests",
        "hemp-analysed",
        "hemp-reviews",
    ] {
        assert_eq!(points_up(up), Some(true), "{up}");
    }
    for down in [
        "hemp-implements",
        "hemp-prototype",
        "hemp-code",
        "hemp-spec",
        "hemp-existing",
        "hemp-maps",
        "hemp-detail",
        "hemp-objective",
        "hemp-requires",
        "hemp-incorporates",
        "hemp-experience",
    ] {
        assert_eq!(points_up(down), Some(false), "{down}");
    }
    for never in ["hemp-actor", "hemp-drawn", "hemp-target", "entity-find", "extend"] {
        assert_eq!(points_up(never), None, "{never}");
    }
    assert_eq!(
        target_component("hemp", "mantle-usl:story/PackShipment#a1b2").as_deref(),
        Some("mantle-usl")
    );
    assert_eq!(
        target_component("id", "form:component://my-site/screen/A.xml#F").as_deref(),
        Some("my-site")
    );
    assert_eq!(
        target_component("id", "file:component://my-site/src/pack.rs").as_deref(),
        Some("my-site")
    );
    assert_eq!(target_component("id", "entity:mantle.order.OrderHeader"), None);
    assert_eq!(
        target_component("id", "field:mantle.shipment.ShipmentItem.quantity"),
        None
    );
}

/// From the screen: its parts' tags and the links that name them give the designs, their activity, its story, the
/// high-level activity above it (through the detail loop, each once) and its objective; never the actor, the board,
/// the scenario or a sibling activity.
#[test]
fn from_code_to_its_requirements() {
    let index = index();
    let source = MemorySource::new(&index);
    let trace = trace(&source, SCREEN, Toward::Requirements, DEFAULT_LIMIT)
        .unwrap()
        .unwrap();
    let found = ids(&trace);
    for expected in [
        SCREEN, OUTLINE, FORM, ELEMENT, FORM_FIELD, FIELD, ACTIVITY, STORY, OBJECTIVE, HIGH, SUMMARY,
    ] {
        assert!(found.contains(&expected), "{expected} in {found:#?}");
    }
    for never in [ACTOR, BOARD, SCENARIO, STEP, SPEC, SIBLING, OTHER, CASE] {
        assert!(!found.contains(&never), "{never} in {found:#?}");
    }
    let unique: HashSet<&str> = found.iter().copied().collect();
    assert_eq!(unique.len(), found.len(), "each artifact once");
    assert!(has_edge(&trace, SCREEN, "hemp-tag", OUTLINE));
    assert!(has_edge(&trace, OUTLINE, "hemp-implements", SCREEN));
    assert!(has_edge(&trace, ELEMENT, "hemp-implements", FORM));
    assert!(has_edge(&trace, ELEMENT, "hemp-designs", ACTIVITY));
    assert!(has_edge(&trace, ACTIVITY, PARENT, STORY));
    assert!(has_edge(&trace, HIGH, "hemp-detail", STORY));
    assert!(has_edge(&trace, OBJECTIVE, "hemp-objective", ACTIVITY));
    // a grandchild of the screen, shown by the parts above it
    assert!(has_edge(&trace, FORM_FIELD, "hemp-tag", FIELD));
    assert!(has_edge(&trace, FORM_FIELD, PARENT, FORM));
    assert!(has_edge(&trace, FORM, PARENT, SCREEN));
    assert!(!trace.edges.iter().any(|edge| edge.ref_type == "transition"));
    let depth = |id: &str| trace.nodes.iter().find(|node| node.id == id).unwrap().depth;
    assert_eq!(depth(SCREEN), 0);
    assert_eq!(depth(FORM), 0);
    assert_eq!(depth(ELEMENT), 1);
    assert_eq!(depth(ACTIVITY), 2);
    // the link into a component that is not loaded is not verifiable; the one into this component is broken
    assert_eq!(trace.unverifiable.len(), 1, "{:?}", trace.unverifiable);
    assert_eq!(trace.unverifiable[0].component.as_deref(), Some("mantle-usl"));
    assert_eq!(trace.broken.len(), 1, "{:?}", trace.broken);
    assert_eq!(trace.broken[0].target, "my-site:story/FulfilOrder#a0zz");
    // the tombstone is shown, marked, and not walked; the link through an earlier reference says so
    let node = |id: &str| trace.nodes.iter().find(|node| node.id == id).unwrap();
    assert!(node(TOMBSTONE).removed);
    assert!(!node(ACTIVITY).removed);
    assert!(!has_edge(&trace, TOMBSTONE, PARENT, STORY), "a tombstone is not walked");
    let moved = trace
        .edges
        .iter()
        .find(|edge| edge.to == MOVED && edge.ref_type == "hemp-designs")
        .unwrap();
    assert_eq!(moved.was.as_deref(), Some("my-site:story/Old#a6al"));
    // what the activity says is not what the link's pin has; the link with no pin is not known to have changed
    assert!(moved.changed);
    let direct = trace
        .edges
        .iter()
        .find(|edge| edge.to == ACTIVITY && edge.ref_type == "hemp-designs")
        .unwrap();
    assert_eq!((direct.was.as_deref(), direct.changed), (None, false));
    assert_eq!(
        trace.counts["activity"], 5,
        "a7k2, the tombstone, the moved one, the high-level one and the loop's"
    );
    assert!(!trace.truncated);
}

/// From the objective: its activity, the designs and the scenario step of it, what they and the files they are in are
/// built as, and the tags naming them; never back up to the story above or across to a sibling or the actor.
#[test]
fn from_a_requirement_to_its_code() {
    let index = index();
    let source = MemorySource::new(&index);
    let trace = trace(&source, OBJECTIVE, Toward::Implementation, DEFAULT_LIMIT)
        .unwrap()
        .unwrap();
    let found = ids(&trace);
    for expected in [
        OBJECTIVE, ACTIVITY, ELEMENT, FORM, SECTION, OUTLINE, SCREEN, STEP, SCENARIO, SPEC,
    ] {
        assert!(found.contains(&expected), "{expected} in {found:#?}");
    }
    for never in [STORY, SUMMARY, HIGH, SIBLING, ACTOR, BOARD, OTHER] {
        assert!(!found.contains(&never), "{never} in {found:#?}");
    }
    assert!(has_edge(&trace, OBJECTIVE, "hemp-objective", ACTIVITY));
    assert!(has_edge(&trace, ELEMENT, "hemp-designs", ACTIVITY));
    assert!(has_edge(&trace, ELEMENT, "hemp-implements", FORM));
    assert!(has_edge(&trace, FORM, "hemp-tag", ELEMENT));
    assert!(has_edge(&trace, ELEMENT, PARENT, SECTION));
    assert!(has_edge(&trace, OUTLINE, "hemp-implements", SCREEN));
    assert!(has_edge(&trace, STEP, "hemp-tests", ACTIVITY));
    assert!(has_edge(&trace, SCENARIO, "hemp-spec", SPEC));
    // the element's field, and the tag naming it
    assert!(has_edge(&trace, FIELD, PARENT, ELEMENT));
    assert!(has_edge(&trace, FORM_FIELD, "hemp-tag", FIELD));
    // the element's field maps an entity field of a component the name does not tell
    assert_eq!(trace.unverifiable.len(), 1, "{:?}", trace.unverifiable);
    assert_eq!(trace.unverifiable[0].from, FIELD);
    assert!(trace.broken.is_empty());
    // its code file is there with no tag: listed, not broken
    assert_eq!(trace.files.len(), 1, "{:?}", trace.files);
    assert_eq!(trace.files[0].target, CODE);
    assert_eq!(trace.files[0].from, ELEMENT);
}

/// The detail loop (Summary details FulfilOrder, whose a3lp details Summary) ends; a story's activities are walked,
/// with the detailed story's.
#[test]
fn a_detail_loop_is_walked_once() {
    let index = index();
    let source = MemorySource::new(&index);
    let trace = trace(&source, SUMMARY, Toward::Implementation, DEFAULT_LIMIT)
        .unwrap()
        .unwrap();
    let found = ids(&trace);
    for expected in [SUMMARY, HIGH, STORY, ACTIVITY, SIBLING, LOOP, SCREEN, SPEC] {
        assert!(found.contains(&expected), "{expected} in {found:#?}");
    }
    let unique: HashSet<&str> = found.iter().copied().collect();
    assert_eq!(unique.len(), found.len());
    assert!(has_edge(&trace, HIGH, "hemp-detail", STORY));
    assert!(has_edge(&trace, LOOP, "hemp-detail", SUMMARY));
    assert!(!found.contains(&ACTOR));
}

#[test]
fn a_trace_stops_at_its_limit_and_starts_only_from_an_id() {
    let index = index();
    let source = MemorySource::new(&index);
    let trace = trace(&source, SCREEN, Toward::Requirements, 4).unwrap().unwrap();
    assert!(trace.truncated);
    assert_eq!(trace.nodes.len(), 4);
    assert!(super::trace(
        &source,
        "activity:my-site:story/FulfilOrder#nope",
        Toward::Requirements,
        10
    )
    .unwrap()
    .is_none());
    // a HEMP reference names its artifact exactly; a name that is not one names nothing
    let by_reference = super::trace(&source, "my-site:story/Summary", Toward::Implementation, 10)
        .unwrap()
        .unwrap();
    assert_eq!(by_reference.start, SUMMARY);
    assert!(super::trace(&source, "Summary", Toward::Implementation, 10)
        .unwrap()
        .is_none());
    // an actor is a hub: a trace from one goes nowhere
    let from_actor = super::trace(&source, ACTOR, Toward::Implementation, 10)
        .unwrap()
        .unwrap();
    assert_eq!(ids(&from_actor), [ACTOR]);
    // code toward implementation is where a trace ends
    let from_code = super::trace(&source, SCREEN, Toward::Implementation, 10)
        .unwrap()
        .unwrap();
    assert_eq!(ids(&from_code), [SCREEN]);
    let json = serde_json::to_value(&trace).unwrap();
    assert_eq!(json["toward"], "requirements");
    assert_eq!(json["truncated"], true);
    assert!(json["edges"][0]["refType"].is_string());
}

/// A file's artifacts start one trace together, each at depth 0, and the trace reads back from its JSON; with no way
/// given, a HEMP item or file goes toward implementation and code toward requirements.
#[test]
fn a_trace_starts_from_several_artifacts_and_reads_back() {
    let index = index();
    let source = MemorySource::new(&index);
    let both = trace_from(
        &source,
        &[SCENARIO, OBJECTIVE, "nothing:here"],
        Toward::Implementation,
        DEFAULT_LIMIT,
    )
    .unwrap()
    .unwrap();
    assert_eq!(both.start, SCENARIO);
    assert_eq!(both.starts, [SCENARIO, OBJECTIVE]);
    let depth = |id: &str| both.nodes.iter().find(|node| node.id == id).unwrap().depth;
    assert_eq!((depth(SCENARIO), depth(OBJECTIVE)), (0, 0));
    assert!(ids(&both).contains(&SPEC) && ids(&both).contains(&SCREEN));
    let json = serde_json::to_string(&both).unwrap();
    let back: Trace = serde_json::from_str(&json).unwrap();
    assert_eq!(back.nodes.len(), both.nodes.len());
    assert_eq!(back.edges, both.edges);
    let single = trace(&source, SCREEN, Toward::Requirements, DEFAULT_LIMIT)
        .unwrap()
        .unwrap();
    assert!(single.starts.is_empty());
    assert!(trace_from(&source, &["nothing:here"], Toward::Requirements, 10)
        .unwrap()
        .is_none());
    for (kind, toward) in [
        ("activity", Toward::Implementation),
        ("story", Toward::Implementation),
        ("outline-element", Toward::Implementation),
        ("objective", Toward::Implementation),
        ("screen", Toward::Requirements),
        ("form", Toward::Requirements),
        ("file", Toward::Requirements),
        ("service", Toward::Requirements),
    ] {
        assert_eq!(Toward::from_kind(kind), toward, "{kind}");
    }
}

/// Toward requirements below the start, a design's parts are walked for their links but shown only when a followed link
/// leaves from one: the tagged outline shows its designing element, not its untagged field; from the outline itself
/// every part is shown. A tag on an item reaches the activity its file designs, through the items it is in.
#[test]
fn a_reached_design_shows_only_the_parts_that_lead_on_and_an_item_reaches_its_files_links() {
    let index = index();
    let source = MemorySource::new(&index);
    let from_screen = trace(&source, SCREEN, Toward::Requirements, DEFAULT_LIMIT)
        .unwrap()
        .unwrap();
    let found = ids(&from_screen);
    assert!(found.contains(&ELEMENT) && found.contains(&ACTIVITY), "{found:#?}");
    assert!(
        !found.contains(&UNTAGGED),
        "an untagged field with no followed link: {found:#?}"
    );
    let from_outline = trace(&source, OUTLINE, Toward::Requirements, DEFAULT_LIMIT)
        .unwrap()
        .unwrap();
    assert!(
        ids(&from_outline).contains(&UNTAGGED),
        "the start's own parts are shown"
    );
    let from_code = trace(&source, RESERVE, Toward::Requirements, DEFAULT_LIMIT)
        .unwrap()
        .unwrap();
    let found = ids(&from_code);
    for expected in [RESERVE, PROCESS_STEP, PROCESS, SIBLING, STORY] {
        assert!(found.contains(&expected), "{expected} in {found:#?}");
    }
    assert!(has_edge(&from_code, RESERVE, "hemp-tag", PROCESS_STEP));
    assert!(has_edge(&from_code, PROCESS_STEP, PARENT, PROCESS));
    assert!(has_edge(&from_code, PROCESS, "hemp-designs", SIBLING));
    assert!(
        !found.contains(&ACTIVITY),
        "never a sibling of the designed activity: {found:#?}"
    );
}
