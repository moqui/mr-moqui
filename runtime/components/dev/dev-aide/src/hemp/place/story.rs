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

//! The places of a story's rows. A story's list has the primary flow (in a time flow, the periods, and each period's
//! flow under it), and under an activity its alternate flow. An activity moves with the alternate flow that follows
//! it, and an alternate flow follows an activity of the primary flow, so one never goes into another.
//!
//! **After a row, when the parent is not said** (the lanes, which show the rows in their order with no levels):
//!
//! - After an activity: after it and its alternate flow, in the flow it is in. But a row of that alternate flow
//!   becomes the first there: it is still in it.
//! - After a row of an alternate flow: a row that comes from that flow stays in it. Another joins it only between two
//!   of its rows; after its last row it goes on in the primary flow, after the activity and its alternate flow.
//! - After a row of the alternate flow that goes with the row moved: it stays where it is.
//! - After a break: after it, in the flow the break is in.
//! - After a period's heading: first in the period. After the last row of a period: last in it.
//! - After no row: first in the primary flow; in a time flow, first in the first period.
//! - A period goes after the period that the row before is in, or is.

use moqui_lib::error::Error as LibError;
use moqui_lib::xml_edit::{Locator, Op, OutlineNode};

use super::text::{put, Spot, Unit};
use super::{is_removed, split, spot_in, stays, Place};
use crate::hemp::story::{add_activity_text, row_node, units, Fields};
use crate::hemp::{apply, at_path, find_id, outline_of};

/// What a row goes in.
enum Container<'a> {
    /// The story itself, or a period.
    Flow(&'a OutlineNode),
    /// The alternate flow of an activity.
    Alternate(&'a OutlineNode),
}

/// The parent element of `node`.
fn parent_of<'a>(outline: &'a OutlineNode, node: &OutlineNode) -> &'a OutlineNode {
    at_path(outline, split(&node.path).0).unwrap_or(outline)
}

/// The alternate flows of the activity `activity`, beside it in its flow.
fn alternates_of<'a>(outline: &'a OutlineNode, activity: &OutlineNode) -> Vec<&'a OutlineNode> {
    let id = activity.attr("id").filter(|id| !id.is_empty());
    parent_of(outline, activity)
        .children
        .iter()
        .filter(|node| node.name == "alternate" && id.is_some() && node.attr("after") == id)
        .collect()
}

/// The activity whose alternate flow `node` is in, when it is in one that names an activity beside it.
fn branched_from<'a>(outline: &'a OutlineNode, node: &OutlineNode) -> Option<&'a OutlineNode> {
    let flow = parent_of(outline, node);
    if flow.name != "alternate" {
        return None;
    }
    let after = flow.attr("after")?;
    parent_of(outline, flow)
        .children
        .iter()
        .find(|node| node.name == "activity" && node.attr("id") == Some(after))
}

/// The unit that the child `index` of `flow` is in, as element indexes.
fn unit_at(flow: &OutlineNode, index: usize) -> Option<Vec<usize>> {
    units(flow).into_iter().flatten().find(|unit| unit.contains(&index))
}

// hemp: dev-aide:process/PlaceItem
/// `text`, a story, with the row `key` put at `place`: an activity with its alternate flow. The same text when it is
/// there already.
///
/// # Errors
///
/// Returns an error when the row is not there, is removed or does not move, or the place is none for it.
pub(crate) fn place_row_text(text: &str, key: &str, place: Place<'_>) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let moved = row_node(&outline, key)?;
    if is_removed(moved) {
        return Err(LibError::new(format!("activity {key} is removed: restore it first")));
    }
    if moved.name == "supporting" {
        return Err(LibError::new("a supporting document has no place in the order"));
    }
    if place.previous == key || place.parent == Some(key) {
        return Err(LibError::new("a row does not go after itself or under itself"));
    }
    let before = (!place.previous.is_empty())
        .then(|| row_node(&outline, place.previous))
        .transpose()?;
    let container = match place.parent {
        Some("") => Container::Flow(&outline),
        Some(parent) => {
            let node = row_node(&outline, parent)?;
            match node.name.as_str() {
                "period" => Container::Flow(node),
                "activity" => Container::Alternate(node),
                other => {
                    return Err(LibError::new(format!(
                    "nothing goes under a {other}: a row goes under a period, or under an activity as its alternate \
                         flow"
                )))
                }
            }
        }
        None => match beside(&outline, moved, before) {
            Some(container) => container,
            // below a row that goes with it: it is there
            None => return Ok(text.to_string()),
        },
    };
    match container {
        Container::Flow(flow) => in_flow(text, &outline, moved, flow, before),
        Container::Alternate(activity) => in_alternate(text, &outline, moved, activity, before),
    }
}

/// What the row `moved` goes in when it goes below the row `before` as the rows show, by the rules of this module;
/// `None` when that row goes with it.
fn beside<'a>(outline: &'a OutlineNode, moved: &OutlineNode, before: Option<&'a OutlineNode>) -> Option<Container<'a>> {
    let time_flow = outline.attr("kind") == Some("time-flow");
    let first_period = || outline.children.iter().find(|node| node.name == "period");
    let Some(before) = before else {
        let at_top = moved.name == "period" || split(&moved.path).0.is_empty();
        return Some(Container::Flow(match first_period() {
            Some(period) if time_flow && !at_top => period,
            _ => outline,
        }));
    };
    if moved.name == "period" {
        return Some(Container::Flow(outline));
    }
    if before.name == "period" {
        return Some(Container::Flow(before));
    }
    let own = branched_from(outline, moved);
    if let Some(activity) = branched_from(outline, before) {
        if activity.path == moved.path {
            return None;
        }
        let shown: Vec<&OutlineNode> = alternates_of(outline, activity)
            .into_iter()
            .flat_map(|flow| flow.children.iter())
            .filter(|node| !is_removed(node))
            .collect();
        let last = shown.last().is_some_and(|last| last.path == before.path);
        if own.is_some_and(|own| own.path == activity.path) || (!last && !is_removed(activity)) {
            return Some(Container::Alternate(activity));
        }
        return Some(Container::Flow(parent_of(outline, activity)));
    }
    if own.is_some_and(|own| own.path == before.path) {
        return Some(Container::Alternate(before));
    }
    let flow = parent_of(outline, before);
    // an alternate flow that follows no activity beside it is left as a flow of its own
    Some(Container::Flow(if flow.name == "alternate" {
        parent_of(outline, flow)
    } else {
        flow
    }))
}

/// The row `moved` in `flow`, the story or a period, after the unit that `before` is in there, else first.
fn in_flow(
    text: &str,
    outline: &OutlineNode,
    moved: &OutlineNode,
    flow: &OutlineNode,
    before: Option<&OutlineNode>,
) -> Result<String, LibError> {
    let (parent, index) = split(&moved.path);
    let here = parent == flow.path;
    if !here {
        if moved.name == "period" {
            return Err(LibError::new(
                "a period goes among the periods of the time flow, not under a row",
            ));
        }
        if flow.path.is_empty() && outline.attr("kind") == Some("time-flow") {
            return Err(LibError::new("a time flow's activity is in a period: put it under one"));
        }
    }
    let previous = match before {
        // the flow's own heading
        Some(before) if before.path == flow.path => None,
        Some(before) if before.path.starts_with(&flow.path) => {
            let at = before.path[flow.path.len()];
            let unit = unit_at(flow, at).unwrap_or_else(|| vec![at]);
            if here && unit.contains(&index) {
                // below a row that goes with it
                return Ok(text.to_string());
            }
            unit.last().copied()
        }
        Some(_) => {
            return Err(LibError::new(format!(
                "the row before is not in {}",
                flow.attr("name").map_or_else(
                    || "the story's own flow".to_string(),
                    |name| format!("the period {name}")
                )
            )))
        }
        None => None,
    };
    let rows: Vec<usize> = flow
        .children
        .iter()
        .enumerate()
        .filter(|(_, node)| !matches!(node.name.as_str(), "description" | "link"))
        .map(|(index, _)| index)
        .collect();
    let mut run = unit_at(parent_of(outline, moved), index).unwrap_or_else(|| vec![index]);
    if here {
        if stays(flow, &rows, previous, index) {
            return Ok(text.to_string());
        }
    } else {
        // an alternate flow of it that stands apart in the flow it leaves goes along: it could not follow it there
        for flow in alternates_of(outline, moved) {
            let at = split(&flow.path).1;
            if !run.contains(&at) {
                run.push(at);
            }
        }
        run.sort_unstable();
    }
    put(
        text,
        &Unit {
            parent: parent.to_vec(),
            run,
        },
        &spot_in(flow, &rows, previous),
    )
}

/// The row `moved` in the alternate flow of `activity`, after `before` there, else first.
fn in_alternate(
    text: &str,
    outline: &OutlineNode,
    moved: &OutlineNode,
    activity: &OutlineNode,
    before: Option<&OutlineNode>,
) -> Result<String, LibError> {
    if moved.name == "period" {
        return Err(LibError::new(
            "a period goes among the periods of the time flow, not under a row",
        ));
    }
    let own = branched_from(outline, moved).is_some_and(|own| own.path == activity.path);
    if is_removed(activity) && !own {
        return Err(LibError::new(format!(
            "activity {} is removed: restore it first",
            activity.attr("id").unwrap_or_default()
        )));
    }
    if parent_of(outline, activity).name == "alternate" {
        return Err(LibError::new(
            "an alternate flow follows an activity of the primary flow, not of another alternate flow",
        ));
    }
    if !alternates_of(outline, moved).is_empty() {
        return Err(LibError::new(
            "an activity with an alternate flow stays in the primary flow: an alternate flow has none of its own",
        ));
    }
    let flows = alternates_of(outline, activity);
    let (parent, index) = split(&moved.path);
    let unit = Unit {
        parent: parent.to_vec(),
        run: vec![index],
    };
    let previous = match before {
        Some(before) if before.path == activity.path => None,
        Some(before) => Some(
            flows
                .iter()
                .find(|flow| flow.path == split(&before.path).0)
                .map(|flow| (*flow, split(&before.path).1))
                .ok_or_else(|| LibError::new("the row before is not in the alternate flow of that activity"))?,
        ),
        None => None,
    };
    let Some(flow) = previous.map(|(flow, _)| flow).or_else(|| flows.first().copied()) else {
        if moved.name != "activity" {
            return Err(LibError::new("an alternate flow starts with an activity"));
        }
        return put(text, &unit, &Spot::Alternate(activity.path.clone()));
    };
    let previous = previous.map(|(_, index)| index);
    let rows: Vec<usize> = (0..flow.children.len()).collect();
    if parent == flow.path && stays(flow, &rows, previous, index) {
        return Ok(text.to_string());
    }
    put(text, &unit, &spot_in(flow, &rows, previous))
}

/// `text`, a story, with a new activity of the id `id` and `fields` below the row `previous` by the rules of this
/// module, first for none.
///
/// # Errors
///
/// Returns an error when the row is not there, the id is taken, or a time flow has no period to put it in.
pub(crate) fn add_row_text(text: &str, id: &str, previous: &str, fields: &Fields) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let period = outline.children.iter().rev().find(|node| node.name == "period");
    let period = period.and_then(|node| node.attr("name")).unwrap_or_default();
    let added = add_activity_text(text, id, "", period, fields)?;
    let place = Place { parent: None, previous };
    place_row_text(&added, id, place)
}

/// `text`, a story of `component`, with `actor` the first actor of the activity `id`: it takes the place of the first
/// there, the others stay, and it is named once. An empty `actor` takes the only actor out.
///
/// # Errors
///
/// Returns an error when the activity is not there or is removed, `actor` is no actor's id, or for an empty one the
/// activity has others.
pub(crate) fn first_actor_text(text: &str, id: &str, component: &str, actor: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = find_id(&outline, id)
        .filter(|node| node.name == "activity" && !is_removed(node))
        .ok_or_else(|| LibError::new(format!("there is no activity {id} in the story")))?;
    let own = |token: &str| {
        token
            .strip_prefix(component)
            .and_then(|rest| rest.strip_prefix(':'))
            .unwrap_or(token)
            .to_string()
    };
    let actors: Vec<&str> = node.attr("actors").unwrap_or_default().split_whitespace().collect();
    if actors.first().is_some_and(|first| own(first) == own(actor)) || (actors.is_empty() && actor.is_empty()) {
        return Ok(text.to_string());
    }
    let at = Locator::Path(node.path.clone());
    let op = if actor.is_empty() {
        if actors.len() > 1 {
            return Err(LibError::new(
                "the activity has more than one actor: take them out in its row to have it with none",
            ));
        }
        Op::RemoveAttribute {
            at,
            name: "actors".into(),
        }
    } else {
        if actor.split_whitespace().count() != 1 {
            return Err(LibError::new(format!("{actor} is no actor's id")));
        }
        let others = actors.iter().skip(1).filter(|other| own(other) != own(actor));
        let value: Vec<String> = std::iter::once(own(actor))
            .chain(others.map(|other| (*other).to_string()))
            .collect();
        Op::SetAttribute {
            at,
            name: "actors".into(),
            value: value.join(" "),
        }
    };
    apply(text, &[op])
}

#[cfg(test)]
#[path = "story_tests.rs"]
mod tests;
