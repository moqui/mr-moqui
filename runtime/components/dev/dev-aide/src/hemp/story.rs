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

//! The story editor's operations (plans/archive/Dev-HEMP.md H4, H17, H34, §5), each one submit on a story file: create
//! a story or a time flow, add an activity at the end or below a row, edit a row, a paragraph break, move a row up or
//! down, delete (a tombstone, H28) and restore, a time flow's periods, alternate flows, the detailed story of a
//! high-level activity (a loop refused), and the split of a run of activities into a new detailed story.
//!
//! Order is the order in the file: a move swaps a row with its neighbour and nothing is renumbered, in this story or
//! any other (Coarchy's arrows renumbered the organization's stories, §2.2). An activity moves with the alternate flows
//! that follow it. A deleted activity stays as its tombstone, so the links to it from other files stay and come back
//! with Restore (Coarchy's restore lost an activity's value links).

use std::collections::HashSet;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::story::breaks;
use moqui_devkit::hemp::Reference;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{Locator, Op, OutlineNode, Position};

use super::changes::{self, FileChange};
use super::clipboard;
use super::ids::new_id;
use super::place::text::{put, Spot, Unit};
use super::read::Catalog;
use super::{
    apply, at_path, attr, child, esc, find_id, given, ids_of, outline_of, qualified, require_file, says_already,
    set_of, story_path, written, Set,
};
use crate::tier::Tier;
use crate::workspace::{text, Context};

// hemp: dev-aide:outline/StoryEditor dev-aide:outline/StoryFind
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(create_story), create_story)?;
    registry.service_function(moqui_core::service_location!(update_story), update_story)?;
    registry.service_function(moqui_core::service_location!(delete_story), delete_story)?;
    registry.service_function(moqui_core::service_location!(add_activity), add_activity)?;
    registry.service_function(moqui_core::service_location!(update_activity), update_activity)?;
    registry.service_function(moqui_core::service_location!(add_break), add_break)?;
    registry.service_function(moqui_core::service_location!(move_row), move_row)?;
    registry.service_function(moqui_core::service_location!(delete_rows), delete_rows)?;
    registry.service_function(moqui_core::service_location!(restore_activity), restore_activity)?;
    registry.service_function(moqui_core::service_location!(set_detail), set_detail)?;
    registry.service_function(moqui_core::service_location!(add_period), add_period)?;
    registry.service_function(moqui_core::service_location!(remove_period), remove_period)?;
    registry.service_function(moqui_core::service_location!(add_alternate), add_alternate)?;
    registry.service_function(moqui_core::service_location!(split_activities), split_activities)
}

/// The built-in periods of a time flow, in the order they sort (H17).
pub(crate) const BUILT_IN_PERIODS: &[&str] = &["daily", "weekly", "monthly", "quarterly", "yearly"];

/// The fields of an activity an operation sets: `None` leaves one as it is, an empty text clears it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fields {
    pub actors: Option<String>,
    pub condition: Option<String>,
    pub action: Option<String>,
    pub phase: Option<String>,
}

impl Fields {
    /// The fields of the parameters `actors`, `condition`, `action` and `phase` that were given.
    pub(crate) fn of(parameters: &Parameters) -> Self {
        let field = |name: &str| given(parameters, name).then(|| text(parameters, name).trim().to_string());
        Self {
            actors: field("actors").map(|actors| actors.split_whitespace().collect::<Vec<_>>().join(" ")),
            condition: field("condition"),
            action: field("action"),
            phase: field("phase"),
        }
    }
}

/// A new activity's XML: its id and the fields that are not empty.
pub(crate) fn activity_xml(id: &str, fields: &Fields) -> String {
    let mut xml = format!("<activity id=\"{}\"", attr(id));
    for (name, value) in [("actors", &fields.actors), ("phase", &fields.phase)] {
        if let Some(value) = value.as_deref().filter(|value| !value.is_empty()) {
            xml.push_str(&format!(" {name}=\"{}\"", attr(value)));
        }
    }
    let condition = fields.condition.as_deref().filter(|value| !value.is_empty());
    let action = fields.action.as_deref().filter(|value| !value.is_empty());
    if condition.is_none() && action.is_none() {
        xml.push_str("/>");
        return xml;
    }
    xml.push('>');
    if let Some(condition) = condition {
        xml.push_str(&format!("<condition>{}</condition>", esc(condition)));
    }
    if let Some(action) = action {
        xml.push_str(&format!("<action>{}</action>", esc(action)));
    }
    xml.push_str("</activity>");
    xml
}

/// The text of a new story file.
pub(crate) fn new_story_text(title: &str, time_flow: bool, description: &str) -> String {
    let kind = if time_flow { " kind=\"time-flow\"" } else { "" };
    let description = if description.trim().is_empty() {
        String::new()
    } else {
        format!("    <description>{}</description>\n", esc(description.trim()))
    };
    // the root on one line: a continuation line's indent would be taken for the file's indent unit
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<process-story title=\"{}\"{kind} \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
         xsi:noNamespaceSchemaLocation=\"http://moqui.org/xsd/mr-hemp.xsd\">\n{description}</process-story>\n",
        attr(title.trim())
    )
}

/// The element of a row's key: an activity's id, a break's key ([`breaks`]: `@b2`, or `@a7k2.1` in an alternate flow), or
/// `@` and its element path (`@3`) for a period or a supporting document. A path never names an activity or a break: a
/// row key by position read before an edit elsewhere could otherwise name another row than the one shown.
pub(crate) fn row_node<'a>(outline: &'a OutlineNode, key: &str) -> Result<&'a OutlineNode, LibError> {
    let found = match key.strip_prefix('@') {
        Some(path) => {
            let of_break = breaks(outline).into_iter().find(|(other, _)| other == key);
            of_break.map(|(_, node)| node).or_else(|| {
                let path: Option<Vec<usize>> = path.split('.').map(|index| index.parse().ok()).collect();
                path.and_then(|path| at_path(outline, &path))
                    .filter(|node| matches!(node.name.as_str(), "period" | "supporting"))
            })
        }
        None => find_id(outline, key).filter(|node| node.name == "activity"),
    };
    found.ok_or_else(|| LibError::new(format!("there is no row {key} in the story")))
}

/// The parent of the element at `path`.
fn parent_of<'a>(outline: &'a OutlineNode, path: &[usize]) -> &'a OutlineNode {
    path.split_last()
        .and_then(|(_, parent)| at_path(outline, parent))
        .unwrap_or(outline)
}

/// The rows of `parent` in units, each the element indexes that move together: an activity with the alternate flows
/// after it that follow it, a break, a period; `None` for an element that does not move (a description, a supporting
/// document).
pub(super) fn units(parent: &OutlineNode) -> Vec<Option<Vec<usize>>> {
    let mut found: Vec<Option<Vec<usize>>> = Vec::new();
    for (index, node) in parent.children.iter().enumerate() {
        match node.name.as_str() {
            "alternate" => {
                let follows = match found.last_mut() {
                    Some(Some(unit)) => {
                        let head = &parent.children[unit[0]];
                        (head.name == "activity" && head.attr("id").is_some() && head.attr("id") == node.attr("after"))
                            .then_some(unit)
                    }
                    _ => None,
                };
                match follows {
                    Some(unit) => unit.push(index),
                    None => found.push(Some(vec![index])),
                }
            }
            "activity" | "break" | "period" => found.push(Some(vec![index])),
            _ => found.push(None),
        }
    }
    found
}

/// The last element of the unit the element at `path` heads (an activity's last alternate flow, else itself).
fn unit_end(outline: &OutlineNode, path: &[usize]) -> Vec<usize> {
    let parent = parent_of(outline, path);
    let index = path.last().copied().unwrap_or(0);
    units(parent)
        .into_iter()
        .flatten()
        .find(|unit| unit.contains(&index))
        .and_then(|unit| unit.last().copied())
        .map_or_else(
            || path.to_vec(),
            |last| {
                let mut end = path.to_vec();
                if let Some(slot) = end.last_mut() {
                    *slot = last;
                }
                end
            },
        )
}

/// Where new rows go: below the row `after` (after its alternate flows; a period's first row for a period), else at
/// the end of the story, or of the period `period` in a time flow.
fn insert_point(outline: &OutlineNode, after: &str, period: &str) -> Result<(Locator, Position), LibError> {
    if !after.is_empty() {
        let node = row_node(outline, after)?;
        if node.name == "period" {
            return Ok((Locator::Path(node.path.clone()), Position::First));
        }
        return Ok((Locator::Path(unit_end(outline, &node.path)), Position::After));
    }
    if !period.is_empty() {
        let node = outline
            .children
            .iter()
            .find(|node| node.name == "period" && node.attr("name") == Some(period))
            .ok_or_else(|| LibError::new(format!("the time flow has no period {period}")))?;
        return Ok((Locator::Path(node.path.clone()), Position::Last));
    }
    if outline.attr("kind") == Some("time-flow") {
        return Err(LibError::new("a time flow's activity is in a period: name the period"));
    }
    Ok((Locator::Path(Vec::new()), Position::Last))
}

/// `text` with `xml` (one or more elements) inserted below the row `after`, else at the end (of `period`).
pub(crate) fn insert_rows(text: &str, after: &str, period: &str, xml: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let (at, position) = insert_point(&outline, after, period)?;
    apply(
        text,
        &[Op::Insert {
            at,
            position,
            xml: xml.to_string(),
        }],
    )
}

/// `text` with a new activity of the id `id` and `fields` below the row `after`, else at the end (of `period`).
///
/// # Errors
///
/// Returns an error when the row or period is not there, or the id is taken.
pub(crate) fn add_activity_text(
    text: &str,
    id: &str,
    after: &str,
    period: &str,
    fields: &Fields,
) -> Result<String, LibError> {
    if ids_of(&outline_of(text)?).contains(id) {
        return Err(LibError::new(format!("the id {id} is taken in the story")));
    }
    insert_rows(text, after, period, &activity_xml(id, fields))
}

/// `text` with a paragraph break below the row `after`, else at the end (of `period`).
pub(crate) fn add_break_text(text: &str, after: &str, period: &str) -> Result<String, LibError> {
    insert_rows(text, after, period, "<break/>")
}

/// The live activity `id` of a story's outline.
fn live_activity<'a>(outline: &'a OutlineNode, id: &str) -> Result<&'a OutlineNode, LibError> {
    let node = find_id(outline, id)
        .filter(|node| node.name == "activity")
        .ok_or_else(|| LibError::new(format!("there is no activity {id} in the story")))?;
    if node.attr("removed") == Some("true") {
        return Err(LibError::new(format!("activity {id} is removed: restore it first")));
    }
    Ok(node)
}

/// `text` with the activity `id`'s fields set: an attribute set or removed, a condition or action set, added or
/// removed; what it says already is left as it is written. One operation, applied a step at a time.
pub(crate) fn update_activity_text(text: &str, id: &str, fields: &Fields) -> Result<String, LibError> {
    live_activity(&outline_of(text)?, id)?;
    let mut current = text.to_string();
    for (name, value) in [("actors", &fields.actors), ("phase", &fields.phase)] {
        let Some(value) = value else { continue };
        let outline = outline_of(&current)?;
        let node = live_activity(&outline, id)?;
        let op = if value.is_empty() {
            if node.attr(name).is_none() {
                continue;
            }
            Op::RemoveAttribute {
                at: Locator::Path(node.path.clone()),
                name: name.to_string(),
            }
        } else if node
            .attr(name)
            .is_some_and(|now| now.split_whitespace().eq(value.split_whitespace()))
        {
            continue;
        } else {
            Op::SetAttribute {
                at: Locator::Path(node.path.clone()),
                name: name.to_string(),
                value: value.clone(),
            }
        };
        current = apply(&current, &[op])?;
    }
    for (name, value) in [("condition", &fields.condition), ("action", &fields.action)] {
        let Some(value) = value else { continue };
        let outline = outline_of(&current)?;
        let node = live_activity(&outline, id)?;
        let op = match (child(node, name), value.is_empty()) {
            (Some(element), true) => Op::Remove {
                at: Locator::Path(element.path.clone()),
            },
            (None, true) => continue,
            (Some(_), false) if says_already(node, name, value) => continue,
            (Some(element), false) => Op::SetText {
                at: Locator::Path(element.path.clone()),
                text: value.clone(),
            },
            (None, false) => {
                let xml = format!("<{name}>{}</{name}>", esc(value));
                // a condition first, an action after its condition or first, its links after them
                match (name, child(node, "condition")) {
                    ("action", Some(condition)) => Op::Insert {
                        at: Locator::Path(condition.path.clone()),
                        position: Position::After,
                        xml,
                    },
                    _ => Op::Insert {
                        at: Locator::Path(node.path.clone()),
                        position: Position::First,
                        xml,
                    },
                }
            }
        };
        current = apply(&current, &[op])?;
    }
    Ok(current)
}

/// `text` with the row `key` (and its alternate flows) moved above the row before it (`up`) or below the row after it,
/// in its flow, period or alternate flow: nothing else is renumbered or touched.
///
/// # Errors
///
/// Returns an error when the row is first (or last) already.
pub(crate) fn move_row_text(text: &str, key: &str, up: bool) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = row_node(&outline, key)?;
    let parent_path = node.path[..node.path.len().saturating_sub(1)].to_vec();
    let parent = parent_of(&outline, &node.path);
    let index = node.path.last().copied().unwrap_or(0);
    let all = units(parent);
    let at = all
        .iter()
        .position(|unit| unit.as_ref().is_some_and(|unit| unit.contains(&index)))
        .ok_or_else(|| LibError::new(format!("row {key} does not move")))?;
    let neighbour = if up { at.checked_sub(1) } else { Some(at + 1) };
    let (run, before) = match neighbour.and_then(|other| all.get(other)) {
        Some(Some(other)) if up => (all[at].clone().unwrap_or_default(), other[0]),
        Some(Some(other)) => (other.clone(), index),
        _ => {
            return Err(LibError::new(format!(
                "row {key} is {} already",
                if up { "first" } else { "last" }
            )))
        }
    };
    // the lower of the two units goes before the upper
    let mut to = parent_path.clone();
    to.push(before);
    put(
        text,
        &Unit {
            parent: parent_path,
            run,
        },
        &Spot::Before(to),
    )
}

/// The ops that make the activity `node` a tombstone (§3.2): `removed="true"`, its content kept and hidden, so Restore
/// is undoing it.
fn tombstone_op(node: &OutlineNode) -> Op {
    Op::SetAttribute {
        at: Locator::Path(node.path.clone()),
        name: "removed".into(),
        value: "true".into(),
    }
}

/// `text` with the rows `keys` deleted: an activity left as its tombstone (its id and content kept, marked removed), a
/// break removed.
///
/// # Errors
///
/// Returns an error when a row is not there or is no activity or break.
pub(crate) fn delete_rows_text(text: &str, keys: &[String]) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let mut tombstones = Vec::new();
    let mut removals = Vec::new();
    for key in keys {
        let node = row_node(&outline, key)?;
        match node.name.as_str() {
            "activity" if node.attr("removed") == Some("true") => {}
            "activity" => tombstones.push(tombstone_op(node)),
            "break" => removals.push(node.path.clone()),
            other => return Err(LibError::new(format!("a {other} row is not deleted from here"))),
        }
    }
    // a tombstone keeps the paths; the removals go last, the latest first
    removals.sort();
    removals.dedup();
    let mut ops = tombstones;
    ops.extend(removals.into_iter().rev().map(|path| Op::Remove {
        at: Locator::Path(path),
    }));
    apply(text, &ops)
}

/// `text` with the tombstone of `id` restored: its `removed` dropped, its content as it was kept.
///
/// # Errors
///
/// Returns an error when `id` is no tombstone.
pub(crate) fn restore_text(text: &str, id: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = find_id(&outline, id)
        .filter(|node| node.name == "activity")
        .ok_or_else(|| LibError::new(format!("there is no activity {id} in the story")))?;
    if node.attr("removed") != Some("true") {
        return Err(LibError::new(format!("activity {id} is not removed")));
    }
    apply(
        text,
        &[Op::RemoveAttribute {
            at: Locator::Path(node.path.clone()),
            name: "removed".into(),
        }],
    )
}

/// `text` with the activity `id`'s detailed story set to `detail` as written, or removed for an empty one.
pub(crate) fn set_detail_text(text: &str, id: &str, detail: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = live_activity(&outline, id)?;
    let at = Locator::Path(node.path.clone());
    if detail.trim().is_empty() {
        if node.attr("detail").is_none() {
            return Ok(text.to_string());
        }
        return apply(
            text,
            &[Op::RemoveAttribute {
                at,
                name: "detail".into(),
            }],
        );
    }
    apply(
        text,
        &[Op::SetAttribute {
            at,
            name: "detail".into(),
            value: detail.trim().to_string(),
        }],
    )
}

/// The rank a period sorts by (H17): a built-in's place, `None` for a named one.
fn rank(name: &str) -> Option<usize> {
    BUILT_IN_PERIODS.iter().position(|built_in| *built_in == name)
}

/// `text`, a time flow, with the period `name`: a built-in where it sorts among the built-ins there, a named one after
/// the period `after` (else at the end).
///
/// # Errors
///
/// Returns an error when the story is no time flow or has the period already.
pub(crate) fn add_period_text(text: &str, name: &str, after: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    if outline.attr("kind") != Some("time-flow") {
        return Err(LibError::new("only a time flow has periods"));
    }
    let name = name.trim();
    if name.is_empty() {
        return Err(LibError::new("name the period"));
    }
    let periods: Vec<&OutlineNode> = outline.children.iter().filter(|node| node.name == "period").collect();
    if periods.iter().any(|period| period.attr("name") == Some(name)) {
        return Err(LibError::new(format!("the time flow has the period {name} already")));
    }
    let xml = format!("<period name=\"{}\"/>", attr(name));
    let placed = |node: &OutlineNode, position| Op::Insert {
        at: Locator::Path(node.path.clone()),
        position,
        xml: xml.clone(),
    };
    let op = match rank(name) {
        Some(own) => {
            let later = periods
                .iter()
                .find(|period| period.attr("name").and_then(rank).is_some_and(|other| other > own));
            let earlier = periods
                .iter()
                .rev()
                .find(|period| period.attr("name").and_then(rank).is_some_and(|other| other < own));
            match (later, earlier) {
                (Some(later), _) => placed(later, Position::Before),
                (None, Some(earlier)) => placed(earlier, Position::After),
                (None, None) => match periods.last() {
                    Some(last) => placed(last, Position::After),
                    None => placed(&outline, Position::Last),
                },
            }
        }
        None if !after.is_empty() => {
            let node = periods
                .iter()
                .find(|period| period.attr("name") == Some(after))
                .ok_or_else(|| LibError::new(format!("the time flow has no period {after}")))?;
            placed(node, Position::After)
        }
        None => match periods.last() {
            Some(last) => placed(last, Position::After),
            None => placed(&outline, Position::Last),
        },
    };
    apply(text, &[op])
}

/// `text` without the period `name`, refused while it holds an activity that is not removed.
pub(crate) fn remove_period_text(text: &str, name: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = outline
        .children
        .iter()
        .find(|node| node.name == "period" && node.attr("name") == Some(name))
        .ok_or_else(|| LibError::new(format!("the time flow has no period {name}")))?;
    let mut stack = vec![node];
    while let Some(at) = stack.pop() {
        for item in &at.children {
            if item.name == "activity" && item.attr("removed") != Some("true") {
                return Err(LibError::new(format!(
                    "the period {name} has activities: move or delete them first"
                )));
            }
            stack.push(item);
        }
    }
    apply(
        text,
        &[Op::Remove {
            at: Locator::Path(node.path.clone()),
        }],
    )
}

/// `text` with a new activity `id` of `fields` in the alternate flow after the activity `after`: at the end of the
/// alternate flow there, or in a new one right after the activity.
///
/// # Errors
///
/// Returns an error when `after` is no live activity of a primary flow or a period.
pub(crate) fn add_alternate_text(text: &str, after: &str, id: &str, fields: &Fields) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    if ids_of(&outline).contains(id) {
        return Err(LibError::new(format!("the id {id} is taken in the story")));
    }
    let node = live_activity(&outline, after)?;
    let parent = parent_of(&outline, &node.path);
    if parent.name == "alternate" {
        return Err(LibError::new(
            "an alternate flow follows an activity of the primary flow, not of another alternate flow",
        ));
    }
    let activity = activity_xml(id, fields);
    let existing = parent
        .children
        .iter()
        .rfind(|sibling| sibling.name == "alternate" && sibling.attr("after") == Some(after));
    let op = match existing {
        Some(alternate) => Op::Insert {
            at: Locator::Path(alternate.path.clone()),
            position: Position::Last,
            xml: activity,
        },
        None => Op::Insert {
            at: Locator::Path(unit_end(&outline, &node.path)),
            position: Position::After,
            xml: format!("<alternate after=\"{}\">{activity}</alternate>", attr(after)),
        },
    };
    apply(text, &[op])
}

/// The detail links of the stories in reach, from `start`, that lead back to `story` (both file references with their
/// component): the way as `A → B → A`, or `None`. Every story is walked once (a visited set: a loop of other stories
/// that does not pass `story` ends the walk there).
pub(crate) fn detail_loop(
    details_of: &dyn Fn(&Reference) -> Vec<Reference>,
    story: &Reference,
    start: &Reference,
) -> Option<String> {
    let mut visited: HashSet<Reference> = HashSet::new();
    let mut way: Vec<Reference> = vec![story.clone()];
    fn walk(
        details_of: &dyn Fn(&Reference) -> Vec<Reference>,
        story: &Reference,
        at: &Reference,
        visited: &mut HashSet<Reference>,
        way: &mut Vec<Reference>,
    ) -> bool {
        way.push(at.clone());
        if at == story {
            return true;
        }
        if visited.insert(at.clone()) {
            for next in details_of(at) {
                if walk(details_of, story, &next, visited, way) {
                    return true;
                }
            }
        }
        way.pop();
        false
    }
    walk(details_of, story, start, &mut visited, &mut way)
        .then(|| way.iter().map(ToString::to_string).collect::<Vec<_>>().join(" → "))
}

/// The detailed stories the live activities of a story name, as the catalog reads its file.
pub(crate) fn details_in(catalog: &Catalog<'_>, story: &Reference) -> Vec<Reference> {
    let component = story.component.clone().unwrap_or_default();
    catalog
        .rows(&component, &format!("{}.xml", story.path))
        .into_iter()
        .filter(|row| row.kind == "activity" && !row.removed)
        .filter_map(|row| Reference::parse(&row.detail_reference).map(|r| r.file()))
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// The services.

/// The story of the parameters: its set, its path under `hemp/` and its file as read.
pub(super) fn story_of(context: &Context, parameters: &Parameters) -> Result<(Set, String, super::Loaded), LibError> {
    let set = set_of(context, parameters)?;
    let path = story_path(&text(parameters, "story"))?;
    let loaded = require_file(context, &set, &path)?;
    super::check_hash(
        parameters,
        "hash",
        &loaded,
        &format!("{}:{}", set.component, super::file_ref(&path)),
    )?;
    if outline_of(&loaded.text)?.name != "process-story" {
        return Err(LibError::new(format!("{path} is no process story")));
    }
    Ok((set, path, loaded))
}

/// Save the story's new text, one file: the change set's answer.
fn save(
    context: &Context,
    set: &Set,
    path: &str,
    loaded: &super::Loaded,
    text: String,
) -> Result<Parameters, LibError> {
    changes::commit(
        context,
        vec![FileChange::update(
            &set.root_id,
            &set.relative(path),
            &loaded.hash,
            text,
        )],
    )
}

/// The refusal of deleting the file `what` while `naming` (the live links that name it or its items, from other files)
/// or `tags` (the implementation files whose tags name them) is not empty, naming where they are.
pub(crate) fn refuse_named(what: &str, naming: &[serde_json::Value], tags: &[String]) -> Result<(), LibError> {
    if naming.is_empty() && tags.is_empty() {
        return Ok(());
    }
    let mut from: Vec<String> = naming
        .iter()
        .filter_map(|link| {
            link["from"]
                .as_str()
                .map(|from| from.split('#').next().unwrap_or(from).to_string())
        })
        .collect();
    from.extend(tags.iter().cloned());
    from.sort();
    from.dedup();
    let shown: Vec<String> = from.iter().take(5).cloned().collect();
    let more = if from.len() > shown.len() {
        format!(" and {} more", from.len() - shown.len())
    } else {
        String::new()
    };
    let count = naming.len() + tags.len();
    Err(LibError::new(format!(
        "{what} is not deleted: {count} {} it or what is in it, from {}{more}. Take those links out, or move what \
         they name to another file, first",
        if count == 1 { "link names" } else { "links name" },
        shown.join(", ")
    )))
}

/// The files named for the story `name` of `set` (`analysis/<Name>.xml`, `scenario/<Name>.xml`,
/// `review/<Name>.xml`, whose `story` names it): they belong to it and go with it.
fn files_of_story(context: &Context, set: &Set, name: &str) -> Result<Vec<(String, super::Loaded)>, LibError> {
    let mut found = Vec::new();
    for dir in ["analysis", "scenario", "review"] {
        let path = format!("{dir}/{name}.xml");
        if let Some(loaded) = super::read_file(context, set, &path)? {
            let names_it = outline_of(&loaded.text).is_ok_and(|outline| {
                outline
                    .attr("story")
                    .and_then(|story| qualified(story, &set.component))
                    .is_some_and(|story| story.path == format!("story/{name}"))
            });
            if names_it {
                found.push((path, loaded));
            }
        }
    }
    Ok(found)
}

/// The index ids of the files `gone` (each reference with its text) and of every item in them: what a tag may name.
pub(crate) fn gone_ids(gone: &[(Reference, String)]) -> Result<Vec<String>, LibError> {
    let mut ids = Vec::new();
    for (file, text) in gone {
        let outline = outline_of(text)?;
        let component = file.component.clone().unwrap_or_default();
        if let Some(kind) = super::links::kind_in(&outline, None) {
            ids.push(file.index_id(kind, &component));
        }
        let mut items: Vec<String> = ids_of(&outline).into_iter().collect();
        items.sort();
        for id in items {
            if let Some(kind) = super::links::kind_in(&outline, Some(&id)) {
                let item = Reference {
                    id: Some(id),
                    ..file.clone()
                };
                ids.push(item.index_id(kind, &component));
            }
        }
    }
    Ok(ids)
}

/// `delete#HempStory`: a whole story removed with the files named for it (its analysis, scenario and review), in one
/// change set; refused while a live link of another file (another story's `detail`, a design's `designs`, a board) or
/// an implementation file's tag names it or one of its activities, naming where. The file is in git: its history keeps
/// it.
fn delete_story(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let file = Reference {
        component: Some(set.component.clone()),
        path: super::file_ref(&path).to_string(),
        id: None,
    };
    let name = file.name().to_string();
    let own = files_of_story(&context, &set, &name)?;
    let catalog = Catalog::new(&context, &set);
    // what goes: the story and the files named for it; a link from any other file to one of them refuses the delete
    let mut gone: Vec<(Reference, String)> = vec![(file.clone(), loaded.text.clone())];
    for (other, other_loaded) in &own {
        gone.push((
            Reference {
                component: Some(set.component.clone()),
                path: super::file_ref(other).to_string(),
                id: None,
            },
            other_loaded.text.clone(),
        ));
    }
    let files: Vec<Reference> = gone.iter().map(|(reference, _)| reference.clone()).collect();
    let skip = |component: &str, other: &str| {
        component == set.component && (other == path || own.iter().any(|(own, _)| own == other))
    };
    let naming = super::read::incoming_links(
        &context,
        &catalog,
        &|reference| files.contains(&reference.file()),
        &skip,
    )?;
    let tags = super::read::tags_naming(&context, &set, &gone_ids(&gone)?);
    refuse_named(&format!("{file}"), &naming, &tags)?;
    let mut changes = vec![FileChange::remove(
        &set.root_id,
        &set.relative(&path),
        &loaded.hash,
        None,
    )];
    for (other, other_loaded) in &own {
        changes.push(FileChange::remove(
            &set.root_id,
            &set.relative(other),
            &other_loaded.hash,
            None,
        ));
    }
    changes::commit(&context, changes)
}

/// `create#HempStory`: a new story file `story/<name>.xml` (the name from the title when none is given, §3.2), of the
/// kind `story` or `time-flow`; the answer's `reference` and `story` name it.
fn create_story(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let set = set_of(&context, parameters)?;
    let title = text(parameters, "title");
    if title.trim().is_empty() {
        return Err(LibError::new("a story has a title"));
    }
    let name = match text(parameters, "name") {
        name if name.trim().is_empty() => super::name_of_title(&title),
        name => name.trim().to_string(),
    };
    let path = story_path(&name)?;
    if super::read_file(&context, &set, &path)?.is_some() {
        return Err(LibError::new(format!(
            "{}:{} is there already",
            set.component,
            super::file_ref(&path)
        )));
    }
    let kind = text(parameters, "kind");
    if !matches!(kind.as_str(), "" | "story" | "time-flow") {
        return Err(LibError::new("a story's kind is story or time-flow"));
    }
    let body = new_story_text(&title, kind == "time-flow", &text(parameters, "description"));
    let mut out = changes::commit(
        &context,
        vec![FileChange::create(&set.root_id, &set.relative(&path), body)],
    )?;
    out.insert(
        "reference".into(),
        Value::string(format!("{}:{}", set.component, super::file_ref(&path))),
    );
    out.insert("story".into(), Value::string(&name));
    Ok(out)
}

/// `update#HempStory`: a story's title or description; its name, its identity, stays (§3.2).
fn update_story(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let mut current = loaded.text.clone();
    if given(parameters, "title") {
        let title = text(parameters, "title");
        if title.trim().is_empty() {
            return Err(LibError::new("a story has a title"));
        }
        current = apply(
            &current,
            &[Op::SetAttribute {
                at: Locator::Path(Vec::new()),
                name: "title".into(),
                value: title.trim().to_string(),
            }],
        )?;
    }
    if given(parameters, "description") {
        current = super::items::set_child_text(&current, &[], "description", &text(parameters, "description"), true)?;
    }
    save(&context, &set, &path, &loaded, current)
}

/// `add#HempActivity`: a new activity with a new id (§3.2) below the row `after`, else at the end of the story (or of
/// the time flow's `period`), or where the lanes put a step below the row `previousSiblingId`
/// ([`super::place::story::add_row_text`]); the answer's `id` names it.
fn add_activity(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let id = new_id(
        'a',
        &super::taken_ids(&context, &set, &path, &outline_of(&loaded.text)?),
    )?;
    let fields = Fields::of(parameters);
    let new = if given(parameters, "previousSiblingId") {
        super::place::story::add_row_text(&loaded.text, &id, text(parameters, "previousSiblingId").trim(), &fields)?
    } else {
        add_activity_text(
            &loaded.text,
            &id,
            &text(parameters, "after"),
            &text(parameters, "period"),
            &fields,
        )?
    };
    let mut out = save(&context, &set, &path, &loaded, new)?;
    out.insert("id".into(), Value::string(id));
    Ok(out)
}

/// `update#HempActivity`: the row's own edit (§5): the activity's actors, condition, action and phase that were given,
/// an empty one cleared.
fn update_activity(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let new = update_activity_text(&loaded.text, &text(parameters, "activityId"), &Fields::of(parameters))?;
    save(&context, &set, &path, &loaded, new)
}

/// `add#HempBreak`: a paragraph break below the row `after`, else at the end (of `period`).
fn add_break(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let new = add_break_text(&loaded.text, &text(parameters, "after"), &text(parameters, "period"))?;
    save(&context, &set, &path, &loaded, new)
}

/// `move#HempRow`: the row `key` one place `up` or `down` (`direction`) in its flow, with its alternate flows.
fn move_row(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let up = match text(parameters, "direction").as_str() {
        "up" => true,
        "down" => false,
        _ => return Err(LibError::new("a row moves up or down")),
    };
    let new = move_row_text(&loaded.text, &text(parameters, "key"), up)?;
    changes::commit(
        &context,
        vec![FileChange::moved_in(
            &set.root_id,
            &set.relative(&path),
            &loaded.hash,
            new,
        )],
    )
}

/// `delete#HempRows`: the rows `keys` deleted, each activity left as its tombstone (§3.2, H28: marked removed, its
/// content kept) and each break removed.
fn delete_rows(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let keys = super::list(parameters, "keys");
    if keys.is_empty() {
        return Err(LibError::new("select the rows to delete"));
    }
    let new = delete_rows_text(&loaded.text, &keys)?;
    save(&context, &set, &path, &loaded, new)
}

/// `restore#HempActivity`: a tombstone made an activity again (H34): its `removed` dropped, its content as it was; the
/// links to it from other files never left. A restore that would make a loop of detailed stories is refused by the save.
fn restore_activity(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let new = restore_text(&loaded.text, &text(parameters, "activityId"))?;
    save(&context, &set, &path, &loaded, new)
}

/// `set#HempActivityDetail`: the detailed story of a high-level activity (§5, H4): any story may be picked, in any
/// component; one not there is refused (one in a component not loaded is allowed), and so is one that would make a loop
/// of detailed stories, named. An empty `detail` clears it.
fn set_detail(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let id = text(parameters, "activityId");
    let detail = text(parameters, "detail");
    let mut stored = String::new();
    if !detail.trim().is_empty() {
        let mut target = qualified(&detail, &set.component)
            .ok_or_else(|| LibError::new(format!("{detail} is not a story reference")))?;
        if target.id.is_some() || target.dir().is_none() {
            // a bare name is a story of this component
            if target.id.is_none() && !target.path.contains('/') {
                target.path = format!("story/{}", target.path);
            } else {
                return Err(LibError::new(format!("{detail} names no story")));
            }
        }
        if target.dir() != Some("story") {
            return Err(LibError::new(format!("{detail} names no story")));
        }
        super::links::target_exists(&context, &set, &target)?;
        let story = Reference {
            component: Some(set.component.clone()),
            path: super::file_ref(&path).to_string(),
            id: None,
        };
        let catalog = Catalog::new(&context, &set);
        if let Some(way) = detail_loop(&|at| details_in(&catalog, at), &story, &target) {
            return Err(LibError::new(format!(
                "{story} is not saved: the detailed stories would loop: {way}"
            )));
        }
        stored = written(&target, &set.component);
    }
    let new = set_detail_text(&loaded.text, &id, &stored)?;
    save(&context, &set, &path, &loaded, new)
}

/// `add#HempPeriod`: a period of a time flow (H17): a built-in (daily, weekly, monthly, quarterly, yearly) where it
/// sorts, a named one after `after` or at the end.
fn add_period(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let new = add_period_text(&loaded.text, &text(parameters, "name"), &text(parameters, "after"))?;
    save(&context, &set, &path, &loaded, new)
}

/// `remove#HempPeriod`: a period of a time flow, refused while it holds an activity.
fn remove_period(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let new = remove_period_text(&loaded.text, &text(parameters, "name"))?;
    save(&context, &set, &path, &loaded, new)
}

/// `add#HempAlternate`: an activity of the alternate flow after the activity `after` (§1: alternate flows stay next to
/// the primary flow), its flow made when it has none; the answer's `id` names it.
fn add_alternate(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let id = new_id(
        'a',
        &super::taken_ids(&context, &set, &path, &outline_of(&loaded.text)?),
    )?;
    let new = add_alternate_text(&loaded.text, &text(parameters, "after"), &id, &Fields::of(parameters))?;
    let mut out = save(&context, &set, &path, &loaded, new)?;
    out.insert("id".into(), Value::string(id));
    Ok(out)
}

/// `split#HempActivities`: a run of activities made a detailed story (§5): they move, with their ids, links and
/// alternate flows, to a new story `story/<name>.xml` of `title` (each recording where it was), and a high-level
/// activity takes their place with `detail` naming it, its actors theirs and its action `action` (the title when none
/// is given). Every link and tag to a moved activity is rewritten, in one change set; the answer's `reference` names
/// the new story and `id` the high-level activity.
fn split_activities(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = story_of(&context, parameters)?;
    let title = text(parameters, "title");
    if title.trim().is_empty() {
        return Err(LibError::new("the detailed story has a title"));
    }
    let name = match text(parameters, "name") {
        name if name.trim().is_empty() => super::name_of_title(&title),
        name => name.trim().to_string(),
    };
    let new_path = story_path(&name)?;
    if super::read_file(&context, &set, &new_path)?.is_some() {
        return Err(LibError::new(format!(
            "{}:{} is there already",
            set.component,
            super::file_ref(&new_path)
        )));
    }
    let ids = super::list(parameters, "activityIds");
    let fields = Fields::of(parameters);
    let reserved = super::taken_ids(&context, &set, &path, &outline_of(&loaded.text)?);
    let split = clipboard::split_text(
        &loaded.text,
        &set.component,
        &path,
        &new_path,
        &ids,
        &title,
        &fields,
        &reserved,
    )?;
    let changes = vec![
        FileChange::update(&set.root_id, &set.relative(&path), &loaded.hash, split.source),
        FileChange::create(&set.root_id, &set.relative(&new_path), split.detailed),
    ];
    let mut out = changes::commit_moved(&context, &set, changes, &split.remap, &split.index_ids)?;
    out.insert(
        "reference".into(),
        Value::string(format!("{}:{}", set.component, super::file_ref(&new_path))),
    );
    out.insert("story".into(), Value::string(&name));
    out.insert("id".into(), Value::string(split.high_level));
    Ok(out)
}

#[cfg(test)]
#[path = "story_tests.rs"]
mod tests;
