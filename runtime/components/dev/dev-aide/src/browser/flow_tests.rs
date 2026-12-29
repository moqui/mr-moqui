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

use moqui_devkit::index::ArtifactRow;
use serde_json::json;

use super::*;

const STORY: &str = "story:site:story/Fulfil";
const ACTIVITY: &str = "activity:site:story/Fulfil#a1aaa";
const EXPERIENCE: &str = "experience:site:experience/Packer";
const PARAGRAPH: &str = "paragraph:site:experience/Packer#p1aaa";
const ACTORS: &str = "actors:site:actors";
const ACTOR: &str = "actor:site:actors#Packer";
const OUTLINE: &str = "outline:site:outline/Pack";
const SECTION: &str = "outline-section:site:outline/Pack#s1aaa";
const ELEMENT: &str = "outline-element:site:outline/Pack#e1aaa";
const SCREEN: &str = "screen:component://site/screen/Site/Pack.xml";
const FORM: &str = "form:component://site/screen/Site/Pack.xml#PackForm";
const BOARD: &str = "board:site:board/Review";
const GONE: &str = "form:component://site/screen/Site/Pack.xml#Gone";
const SUMMARY: &str = "story:site:story/Summary";
const HIGH: &str = "activity:site:story/Summary#a2aaa";
const CASE: &str = "business-case:site:business-case";
const OBJECTIVE: &str = "objective:site:business-case#o1aaa";
const FIELD: &str = "outline-field:site:outline/Pack#f1aaa";
const OTHER_ELEMENT: &str = "outline-element:site:outline/Pack#e2aaa";

/// A HEMP set as the index has it: a story's activity, the experience paragraph it came from and its actor, the
/// high-level activity of a summary story that the story details and the objective that activity serves; the outline
/// element that designs it, with a field, in a section of the outline whose prototype is a screen, beside another
/// element; a board that draws the activity; and the element's link to a form that is gone.
struct Index {
    rows: Vec<ArtifactRow>,
    links: Vec<(&'static str, &'static str, Option<&'static str>, &'static str)>,
}

fn row(id: &str, summary: &str, parent: Option<&str>) -> ArtifactRow {
    let kind = id.split(':').next().unwrap_or_default().to_string();
    let name = id.split_once(':').map_or(id, |(_, rest)| rest).to_string();
    ArtifactRow {
        id: id.to_string(),
        short_name: name.rsplit(['#', '/']).next().unwrap_or_default().to_string(),
        kind,
        name,
        component: "site".into(),
        path: String::new(),
        line: 1,
        column: 0,
        summary: summary.to_string(),
        parent: parent.map(str::to_string),
        origin: String::new(),
        marks: String::new(),
    }
}

fn set() -> Index {
    Index {
        rows: vec![
            row(STORY, "Fulfil an order", None),
            row(ACTIVITY, "packs the order's items", Some(STORY)),
            row(EXPERIENCE, "", None),
            row(PARAGRAPH, "I pack what is picked", Some(EXPERIENCE)),
            row(ACTORS, "", None),
            row(ACTOR, "Packer", Some(ACTORS)),
            row(OUTLINE, "Pack Screen", None),
            row(SECTION, "Main", Some(OUTLINE)),
            row(ELEMENT, "Items", Some(SECTION)),
            row(SCREEN, "", None),
            row(FORM, "", Some(SCREEN)),
            row(BOARD, "", None),
            row(SUMMARY, "Run the shop", None),
            row(HIGH, "fulfils orders", Some(SUMMARY)),
            row(CASE, "", None),
            row(OBJECTIVE, "Ship on the day", Some(CASE)),
            row(FIELD, "Quantity", Some(ELEMENT)),
            row(OTHER_ELEMENT, "Totals", Some(SECTION)),
        ],
        links: vec![
            (ACTIVITY, "hemp-actor", Some(ACTOR), ACTOR),
            (PARAGRAPH, "hemp-experience", Some(ACTIVITY), ACTIVITY),
            (ELEMENT, "hemp-designs", Some(ACTIVITY), ACTIVITY),
            (OUTLINE, "hemp-prototype", Some(SCREEN), SCREEN),
            (SCREEN, "hemp-tag", Some(OUTLINE), OUTLINE),
            (BOARD, "hemp-drawn", Some(ACTIVITY), ACTIVITY),
            (ELEMENT, "hemp-implements", None, GONE),
            (HIGH, "hemp-detail", Some(STORY), STORY),
            (OBJECTIVE, "hemp-objective", Some(HIGH), HIGH),
        ],
    }
}

impl Index {
    fn find(&self, id: &str) -> Option<ArtifactRow> {
        self.rows.iter().find(|row| row.id == id).cloned()
    }

    fn entry(&self, link: &(&str, &str, Option<&str>, &str), direction: Direction) -> RefEntry {
        let (from, ref_type, to, named) = *link;
        let other = match direction {
            Direction::In => self.find(from),
            Direction::Out => to.and_then(|to| self.find(to)),
        };
        ref_entry(from, ref_type, to, named, other)
    }
}

fn ref_entry(from: &str, ref_type: &str, to: Option<&str>, named: &str, other: Option<ArtifactRow>) -> RefEntry {
    RefEntry {
        path: String::new(),
        line: 1,
        column: 0,
        ref_type: ref_type.to_string(),
        from: from.to_string(),
        to_kind: "id".into(),
        to_name: named.to_string(),
        to_id: to.map(str::to_string),
        resolved: to.is_some(),
        other,
        calls: 0,
        observed_only: false,
        operation: String::new(),
        origin: String::new(),
        origin_hash: String::new(),
        pin: None,
    }
}

impl DocIndex for Index {
    fn describe(&self, id: &str) -> Result<Option<ArtifactRow>, LibError> {
        Ok(self.find(id))
    }
    fn artifacts(&self, kinds: &[&str]) -> Result<Vec<ArtifactRow>, LibError> {
        Ok(self
            .rows
            .iter()
            .filter(|row| kinds.contains(&row.kind.as_str()))
            .cloned()
            .collect())
    }
    fn children(&self, id: &str) -> Result<Vec<ArtifactRow>, LibError> {
        Ok(self
            .rows
            .iter()
            .filter(|row| row.parent.as_deref() == Some(id))
            .cloned()
            .collect())
    }
    fn refs(&self, id: &str, direction: Direction) -> Result<Vec<RefEntry>, LibError> {
        Ok(self
            .links
            .iter()
            .filter(|(from, _, to, _)| match direction {
                Direction::Out => *from == id,
                Direction::In => *to == Some(id),
            })
            .map(|link| self.entry(link, direction))
            .collect())
    }
    fn loaded(&self, name: &str) -> bool {
        name == "site"
    }
    fn stamp(&self) -> String {
        String::new()
    }
}

/// The ids of one group's rows with how each is joined, as the browser's sections would join them.
fn joined(refs: &[Json]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for entry in refs {
        let id = entry["toId"]
            .as_str()
            .unwrap_or(entry["toName"].as_str().unwrap_or(""))
            .to_string();
        let how = entry["refType"].as_str().unwrap_or("").to_string();
        match out.iter_mut().find(|(known, _)| *known == id) {
            Some((_, ways)) => {
                ways.push_str(", ");
                ways.push_str(&how);
            }
            None => out.push((id, how)),
        }
    }
    out.sort();
    out
}

fn show(row: &ArtifactRow) -> Json {
    json!({"id": row.id, "kind": row.kind, "shortName": row.short_name, "name": row.name, "component": row.component,
        "summary": row.summary})
}

fn pair(id: &str, how: &str) -> (String, String) {
    (id.to_string(), how.to_string())
}

#[test]
fn an_activitys_sides_are_by_flow_with_its_boards_apart() {
    let index = set();
    let activity = index.find(ACTIVITY).unwrap();
    let groups = groups(&index, &activity, &show, None).unwrap();
    assert!(groups.hemp);
    // what it came from: its story, the experience paragraph and its actor (a link written under the paragraph, read
    // backward, and one written under the activity, side by side); further, the high-level activity above its story
    // and that activity's objective, but not the summary story they are in
    assert_eq!(
        joined(&groups.requirements),
        [
            pair(HIGH, "detail"),
            pair(ACTOR, "actor"),
            pair(OBJECTIVE, "objective"),
            pair(PARAGRAPH, "experience"),
            pair(STORY, "parent"),
        ]
    );
    // what it led to: the element that designs it with its section and outline, the outline's screen through them, and
    // the element's link to a form that is gone, marked broken; not the element's field, reached only as its part
    assert_eq!(
        joined(&groups.implementation),
        [
            pair(GONE, "implements"),
            pair(ELEMENT, "designs"),
            pair(SECTION, "parent"),
            pair(OUTLINE, "parent"),
            // the outline's prototype, which also has the outline's tag
            pair(SCREEN, "prototype, tag"),
        ]
    );
    let gone = groups
        .implementation
        .iter()
        .find(|entry| entry["toName"] == GONE)
        .unwrap();
    assert_eq!(
        (gone["resolved"].as_bool(), gone["state"].as_str()),
        (Some(false), Some("broken"))
    );
    assert_eq!(gone["toKind"], "form");
    assert_eq!(joined(&groups.drawn), [pair(BOARD, "drawn")]);
    assert!(groups.designed_by.is_empty());
    assert!(!groups.truncated_requirements && !groups.truncated_implementation);
    // a row expanded along a side asks for that side only, from one trace
    let one = super::groups(&index, &activity, &show, Some(Toward::Implementation)).unwrap();
    assert_eq!(joined(&one.implementation), joined(&groups.implementation));
    assert!(one.requirements.is_empty() && one.drawn.is_empty());
    // an item's row names it by its id and its summary
    let element = groups
        .implementation
        .iter()
        .find(|entry| entry["toId"] == ELEMENT)
        .unwrap();
    assert_eq!(element["other"]["shortName"], "e1aaa Items");
}

#[test]
fn an_elements_outline_is_what_it_is_in_and_its_screen_what_it_led_to() {
    let index = set();
    let groups = groups(&index, &index.find(ELEMENT).unwrap(), &show, None).unwrap();
    // the activity it designs, and further what that activity came from: the experience paragraph, the high-level
    // activity above and its objective, as far as the implementation side reaches the screen
    assert_eq!(
        joined(&groups.requirements),
        [
            pair(ACTIVITY, "designs"),
            pair(HIGH, "detail"),
            pair(OBJECTIVE, "objective"),
            pair(SECTION, "parent"),
            pair(OUTLINE, "parent"),
            pair(PARAGRAPH, "experience"),
        ]
    );
    assert_eq!(
        joined(&groups.implementation),
        [pair(GONE, "implements"), pair(SCREEN, "prototype, tag")]
    );
}

#[test]
fn a_screen_keeps_its_sides_by_direction_and_lists_the_designs_naming_it() {
    let index = set();
    let groups = groups(&index, &index.find(SCREEN).unwrap(), &show, None).unwrap();
    assert!(!groups.hemp);
    assert!(groups.requirements.is_empty() && groups.implementation.is_empty());
    // the outline names it twice: its prototype link, and the tag in the screen
    assert_eq!(joined(&groups.designed_by), [pair(OUTLINE, "prototype, tag")]);
    assert!(groups.drawn.is_empty());
}

#[test]
fn the_links_the_trace_never_walks_go_by_what_they_are() {
    let entry =
        |from: &str, ref_type: &str, to: &str, direction| (direction, ref_entry(from, ref_type, Some(to), to, None));
    let other_outline = "outline:site:outline/Other";
    let other_element = "outline-element:site:outline/Other#e2aaa";
    // an actor's activities lead on; a Screen Flow target forward, the elements going to an outline back
    let found = unwalked(
        ACTOR,
        &[
            entry(ACTIVITY, "hemp-actor", ACTOR, Direction::In),
            entry(BOARD, "hemp-drawn", ACTOR, Direction::In),
            entry(ACTOR, "hemp-designs", ACTIVITY, Direction::Out),
        ],
    );
    assert_eq!(
        found,
        [
            Neighbour {
                side: Side::Implementation,
                id: ACTIVITY.into(),
                how: vec!["actor".into()],
                changed: false,
            },
            Neighbour {
                side: Side::Drawn,
                id: BOARD.into(),
                how: vec!["drawn".into()],
                changed: false,
            },
        ]
    );
    let flow = unwalked(OUTLINE, &[entry(other_element, "hemp-target", OUTLINE, Direction::In)]);
    assert_eq!(flow[0].side, Side::Requirements);
    let forward = unwalked(ELEMENT, &[entry(ELEMENT, "hemp-target", other_outline, Direction::Out)]);
    assert_eq!(forward[0].side, Side::Implementation);
}

#[test]
fn the_trace_both_ways_is_one_list_by_step() {
    let index = set();
    let up = trace::trace(&index, ACTIVITY, Toward::Requirements, 50)
        .unwrap()
        .unwrap();
    let mut down = trace::trace(&index, ACTIVITY, Toward::Implementation, 50)
        .unwrap()
        .unwrap();
    // the element was made from what the activity said before: the mark is the element's, not what was built from it
    for edge in down
        .edges
        .iter_mut()
        .filter(|edge| edge.from == ELEMENT && edge.to == ACTIVITY)
    {
        edge.changed = true;
    }
    let rows = trace_rows(Some(&up), Some(&down), &show);
    let marked: Vec<&str> = rows
        .iter()
        .filter(|row| row["changed"] == true)
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert_eq!(marked, [ELEMENT]);
    assert!(walked(ACTIVITY, &down)
        .iter()
        .all(|neighbour| neighbour.changed == (neighbour.id == ELEMENT)));
    let steps: Vec<(i64, &str)> = rows
        .iter()
        .map(|row| (row["step"].as_i64().unwrap(), row["id"].as_str().unwrap()))
        .collect();
    assert_eq!(steps.first().map(|step| step.0), Some(-3));
    assert!(steps.contains(&(-1, STORY)));
    assert!(steps.contains(&(-1, PARAGRAPH)));
    // the Trace list keeps what the sides leave out: the element's field, reached only as its part; never the outline's
    // other elements, which the trace does not walk
    assert!(steps.contains(&(1, FIELD)));
    assert!(!steps.iter().any(|step| step.1 == OTHER_ELEMENT));
    assert!(steps.contains(&(0, ACTIVITY)));
    assert!(steps.contains(&(1, ELEMENT)));
    assert_eq!(steps.last(), Some(&(2, SCREEN)));
    assert!(steps.windows(2).all(|pair| pair[0].0 <= pair[1].0));
    let screen = rows.last().unwrap();
    assert_eq!(screen["stepText"], "implementation · 2");
    assert_eq!(screen["how"], "prototype, tag");
    let links = trace_links(Some(&up), Some(&down), &|path: &str| path.to_string());
    assert_eq!(links.len(), 1);
    assert_eq!(
        (
            links[0]["state"].as_str(),
            links[0]["target"].as_str(),
            links[0]["toward"].as_str()
        ),
        (Some("broken"), Some(GONE), Some("implementation"))
    );
}

#[test]
fn a_row_names_an_item_by_its_id_and_summary_and_anything_else_by_its_short_name() {
    assert_eq!(
        label("activity", "a1aaa", "packs the order's items"),
        "a1aaa packs the order's items"
    );
    assert_eq!(label("actor", "Packer", "Packer"), "Packer");
    assert_eq!(label("screen", "Pack", "The pack screen"), "Pack");
    let long = "word ".repeat(30);
    assert!(label("activity", "a1aaa", &long).ends_with('…'));
    let node: TraceNode = serde_json::from_value(json!({"id": "service:site.Pack.do#Pack", "kind": "service",
        "name": "site.Pack.do#Pack", "component": "site", "path": "", "line": 3, "depth": 2}))
    .unwrap();
    assert_eq!(row_of(&node).short_name, "do#Pack");
    let screen: TraceNode = serde_json::from_value(json!({"id": SCREEN, "kind": "screen",
        "name": "component://site/screen/Site/Pack.xml", "component": "site", "path": "", "line": 1, "depth": 1}))
    .unwrap();
    assert_eq!(row_of(&screen).short_name, "Pack");
    // a tagged file is named by its file, not its extension
    let file: TraceNode = serde_json::from_value(json!({"id": "file:component://site/src/pack.rs", "kind": "file",
        "name": "component://site/src/pack.rs", "component": "site", "path": "", "line": 1, "depth": 2}))
    .unwrap();
    assert_eq!(row_of(&file).short_name, "pack.rs");
    assert_eq!(dangling_kind("hemp-designs", "site:story/Fulfil#a9zzz"), "activity");
    assert_eq!(dangling_kind("hemp-implements", GONE), "form");
    assert_eq!(dangling_kind("hemp-code", "src/pack.rs"), "file");
}
