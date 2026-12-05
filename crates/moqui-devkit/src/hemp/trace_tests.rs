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

//! The trace on hand-made rows of a small HEMP set and its screen, as the extractor writes them (plans/Dev-HEMP.md
//! §3.1, §3.3): an objective of activity a7k2 in story FulfilOrder, which story Summary's high-level activity details
//! (and which details Summary back, a loop); an outline element designing a7k2 and implemented by a form of the Pack
//! screen, which with its form and a form field carries tags; a scenario step testing a7k2 with the scenario's spec.

use super::*;
use crate::autodoc::source::MemorySource;
use crate::index::extract::{RefRow, ToKind};
use crate::index::MemoryIndex;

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
const SUMMARY: &str = "story:my-site:story/Summary";
const HIGH: &str = "activity:my-site:story/Summary#a1sm";
const CASE: &str = "business-case:my-site:business-case";
const OBJECTIVE: &str = "objective:my-site:business-case#o2bc";
const ACTORS: &str = "actors:my-site:actors";
const ACTOR: &str = "actor:my-site:actors#Packer";
const OTHER_STORY: &str = "story:my-site:story/Receive";
const OTHER: &str = "activity:my-site:story/Receive#a5rc";
const BOARD: &str = "board:my-site:board/Overview";
const SCENARIO: &str = "scenario:my-site:scenario/FulfilOrder";
const STEP: &str = "scenario-step:my-site:scenario/FulfilOrder#c5jx";
const SPEC: &str = "script:component://my-site/test/FulfilOrder.spec.js";

fn artifact(id: &str, kind: &str, parent: Option<&str>) -> ArtifactRow {
    let name = id.split_once(':').map_or(id, |(_, name)| name).to_string();
    ArtifactRow {
        id: id.to_string(),
        kind: kind.to_string(),
        short_name: name.rsplit(['/', '#', '@']).next().unwrap_or(&name).to_string(),
        name,
        component: "my-site".to_string(),
        path: format!("/c/my-site/{kind}.xml"),
        line: 1,
        column: 1,
        summary: String::new(),
        parent: parent.map(str::to_string),
        origin: String::new(),
        marks: String::new(),
    }
}

/// A link from `from` to `to`, resolved when `to` is an artifact of the set.
fn link(from: &str, ref_type: &str, to: &str, resolved: bool) -> (String, RefRow) {
    (
        format!("/c/my-site/{}.xml", from.split(':').next().unwrap_or_default()),
        RefRow {
            from: from.to_string(),
            to_kind: ToKind::Location,
            to_name: to.to_string(),
            to_scope: String::new(),
            ref_type: ref_type.to_string(),
            line: 3,
            column: 1,
            to_id: resolved.then(|| to.to_string()),
            resolved,
            operation: String::new(),
            origin: String::new(),
            origin_hash: String::new(),
        },
    )
}

fn index() -> MemoryIndex {
    let mut index = MemoryIndex::default();
    index.artifacts = vec![
        artifact(SCREEN, "screen", None),
        artifact(FORM, "form", Some(SCREEN)),
        artifact(FORM_FIELD, "form-field", Some(FORM)),
        artifact(OUTLINE, "outline", None),
        artifact(SECTION, "outline-section", Some(OUTLINE)),
        artifact(ELEMENT, "outline-element", Some(SECTION)),
        artifact(FIELD, "outline-field", Some(ELEMENT)),
        artifact(STORY, "story", None),
        artifact(ACTIVITY, "activity", Some(STORY)),
        artifact(SIBLING, "activity", Some(STORY)),
        artifact(LOOP, "activity", Some(STORY)),
        artifact(SUMMARY, "story", None),
        artifact(HIGH, "activity", Some(SUMMARY)),
        artifact(CASE, "business-case", None),
        artifact(OBJECTIVE, "objective", Some(CASE)),
        artifact(ACTORS, "actors", None),
        artifact(ACTOR, "actor", Some(ACTORS)),
        artifact(OTHER_STORY, "story", None),
        artifact(OTHER, "activity", Some(OTHER_STORY)),
        artifact(BOARD, "board", None),
        artifact(SCENARIO, "scenario", None),
        artifact(STEP, "scenario-step", Some(SCENARIO)),
        artifact(SPEC, "script", None),
    ];
    index.refs = vec![
        link(OUTLINE, "hemp-implements", SCREEN, true),
        link(ELEMENT, "hemp-designs", ACTIVITY, true),
        link(ELEMENT, "hemp-implements", FORM, true),
        link(
            ELEMENT,
            "hemp-designs",
            "activity:mantle-usl:story/PackShipment#a1b2",
            false,
        ),
        link(
            ELEMENT,
            "hemp-designs",
            "activity:my-site:story/FulfilOrder#zzzz",
            false,
        ),
        link(FIELD, "hemp-maps", "field:mantle.shipment.ShipmentItem.quantity", false),
        link(SCREEN, "hemp-tag", OUTLINE, true),
        link(FORM, "hemp-tag", ELEMENT, true),
        link(FORM_FIELD, "hemp-tag", FIELD, true),
        link(OBJECTIVE, "hemp-objective", ACTIVITY, true),
        link(HIGH, "hemp-detail", STORY, true),
        link(LOOP, "hemp-detail", SUMMARY, true),
        link(ACTIVITY, "hemp-actor", ACTOR, true),
        link(SIBLING, "hemp-actor", ACTOR, true),
        link(OTHER, "hemp-actor", ACTOR, true),
        link(BOARD, "hemp-drawn", ACTIVITY, true),
        link(STEP, "hemp-tests", ACTIVITY, true),
        link(SCENARIO, "hemp-spec", SPEC, true),
        // not a HEMP link: never followed
        link(FORM, "transition", SCREEN, true),
    ];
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
        target_component("activity:mantle-usl:story/PackShipment#a1b2").as_deref(),
        Some("mantle-usl")
    );
    assert_eq!(
        target_component("mantle-usl:story/PackShipment").as_deref(),
        Some("mantle-usl")
    );
    assert_eq!(
        target_component("form:component://my-site/screen/A.xml#F").as_deref(),
        Some("my-site")
    );
    assert_eq!(target_component("entity:mantle.order.OrderHeader"), None);
    assert_eq!(target_component("field:mantle.shipment.ShipmentItem.quantity"), None);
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
    assert_eq!(trace.broken[0].target, "activity:my-site:story/FulfilOrder#zzzz");
    assert_eq!(trace.counts["activity"], 3, "a7k2, the high-level one and the loop's");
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
