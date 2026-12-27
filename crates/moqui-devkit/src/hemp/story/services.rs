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

//! `org.moqui.hemp.StoryServices`: the process stories of the loaded components for an application
//! (plans/archive/Dev-HEMP.md H40), on any instance: mr-boss Insights makes a flow map from one. Read only, and never
//! remote. A story says who does what in the business the components were built for, which is not for every signed-in
//! user: both services ask for the permission [`STORY_VIEW`], which an application grants to those it shows stories to,
//! whatever called them and with authorization on or off. What they read is [`super::components`]' to say.

use std::collections::BTreeMap;

use moqui_core::context::{ErrorKind, ExecutionContext};
use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_core::rust_service;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{self, Value};
use moqui_lib::xml_edit::{self, OutlineNode};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::components::LoadedSets;
use super::{child_text, leads, story_name, story_rows, Lead, Row, Stories, StoryFiles};
use crate::hemp::Reference;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, find_stories)?;
    rust_service!(map, get_story)
}

/// The permission to read the process stories of the loaded components. The framework's seed grants it to `ADMIN`; an
/// application grants it to its own groups.
pub const STORY_VIEW: &str = "HEMP_STORY_VIEW";

/// Refuse with `text`, which starts with its code (`STORY_UNAVAILABLE: ...`).
fn refuse(text: &str, kind: ErrorKind) {
    ExecutionContext::with_current(|ec| ec.message().add_failure(text, kind));
}

/// The sets of the loaded components, for a caller who may read stories; the refusal is added when they may not.
fn readable_sets() -> Option<LoadedSets> {
    if !moqui_core::user::has_permission(STORY_VIEW).unwrap_or(false) {
        refuse(
            "STORY_VIEW_REQUIRED: Reading the process stories needs the permission HEMP_STORY_VIEW",
            ErrorKind::Unauthorized,
        );
        return None;
    }
    ExecutionContext::with_current(|ec| LoadedSets::of(ec.factory()))
}

fn parameter(parameters: &BTreeMap<String, Value>, name: &str) -> String {
    parameters
        .get(name)
        .map(object::to_plain_string)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn json_value<T: Serialize>(value: &T) -> Value {
    moqui_lib::json::from_json(&serde_json::to_value(value).unwrap_or(serde_json::Value::Null))
}

fn integer(count: usize) -> Value {
    Value::I64(i64::try_from(count).unwrap_or(i64::MAX))
}

/// The outline of a story's text.
///
/// # Errors
///
/// Why it is not a story that can be shown: no XML, another root, or two activities with one id, of which an arrow or a
/// link could mean either.
pub(super) fn story_outline(text: &str) -> Result<OutlineNode, String> {
    let outline = xml_edit::outline(text).map_err(|err| format!("the file is not well-formed XML: {err}"))?;
    if outline.name != "process-story" {
        return Err("the file is no process story".to_string());
    }
    let mut seen = std::collections::HashSet::new();
    let mut left = vec![&outline];
    while let Some(node) = left.pop() {
        if let Some(id) = node.attr("id").filter(|_| node.name == "activity") {
            if !seen.insert(id) {
                return Err(format!("two activities have the id {id}"));
            }
        }
        left.extend(node.children.iter());
    }
    Ok(outline)
}

/// The live activities of a story, its steps.
fn steps_of(rows: &[Row]) -> impl Iterator<Item = &Row> {
    rows.iter().filter(|row| row.kind == "activity" && !row.removed)
}

/// The actor `token` as written in a file of `component`, with its component.
fn actor_key(token: &str, component: &str) -> String {
    if token.contains(':') {
        token.to_string()
    } else {
        format!("{component}:{token}")
    }
}

/// The lane of a step: its first actor with its component, empty when it names none.
fn lane_of(row: &Row, component: &str) -> String {
    row.actors
        .split_whitespace()
        .next()
        .map(|token| actor_key(token, component))
        .unwrap_or_default()
}

/// How large a story is.
#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct Counts {
    /// Its live activities.
    pub step_count: usize,
    /// The actors its activities name, each once.
    pub actor_count: usize,
    /// The actors an activity names first, each once: the lanes of the story.
    pub lane_count: usize,
}

pub(super) fn counts(rows: &[Row], component: &str) -> Counts {
    let distinct = |mut keys: Vec<String>| {
        keys.sort();
        keys.dedup();
        keys.len()
    };
    Counts {
        step_count: steps_of(rows).count(),
        actor_count: distinct(
            steps_of(rows)
                .flat_map(|row| row.actors.split_whitespace())
                .map(|token| actor_key(token, component))
                .collect(),
        ),
        lane_count: distinct(steps_of(rows).map(|row| lane_of(row, component)).collect()),
    }
}

/// A story in the list.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    component: String,
    story: String,
    title: String,
    /// `story` or `time-flow`.
    kind: String,
    #[serde(flatten)]
    counts: Counts,
    /// Why it cannot be read, empty when it can.
    problem: String,
}

fn listed(sets: &LoadedSets, component: &str, path: &str) -> Listed {
    let read = sets
        .read(component, path)
        .and_then(|text| story_outline(&text.ok_or_else(|| "the file is not there".to_string())?));
    let mut listed = Listed {
        component: component.to_string(),
        story: story_name(path).to_string(),
        title: story_name(path).to_string(),
        kind: "story".to_string(),
        counts: Counts::default(),
        problem: String::new(),
    };
    match read {
        Ok(outline) => {
            if let Some(title) = outline.attr("title").filter(|title| !title.trim().is_empty()) {
                listed.title = title.to_string();
            }
            listed.kind = outline.attr("kind").unwrap_or("story").to_string();
            listed.counts = counts(&story_rows(&outline, component, &|token| token.to_string()), component);
        }
        Err(problem) => {
            tracing::error!("HEMP: {component}:{path} is not read: {problem}");
            listed.problem = problem;
        }
    }
    listed
}

/// `find#Stories`: the stories of the loaded components, in load order and by name, each with its counts. One that
/// cannot be read is listed with its problem. `setCount` is how many components have a `hemp/` at all, so a caller can
/// tell a server that carries no sets from sets with no story.
fn find_stories(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let Some(sets) = readable_sets() else {
        return Ok(BTreeMap::new());
    };
    let wanted = parameter(parameters, "component");
    let components = sets.components();
    let stories: Vec<Listed> = components
        .iter()
        .filter(|component| wanted.is_empty() || **component == wanted)
        .flat_map(|component| {
            sets.stories(component)
                .iter()
                .map(|path| listed(&sets, component, path))
                .collect::<Vec<_>>()
        })
        .collect();
    Ok(BTreeMap::from([
        ("stories".to_string(), json_value(&stories)),
        ("setCount".to_string(), integer(components.len())),
    ]))
}

/// A lane of a story: an actor who comes first in a step.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct Lane {
    /// The actor with its component (`mr-mantle:Packer`); empty for the steps that name no actor.
    pub lane_id: String,
    /// The actor's name; with its component when another lane has the name too.
    pub title: String,
}

/// The lanes of `rows`, a story of `component`, in the order their actors come.
pub(super) fn lanes(rows: &[Row], component: &str, name_of: &dyn Fn(&str) -> String) -> Vec<Lane> {
    let mut lanes: Vec<Lane> = Vec::new();
    for row in steps_of(rows) {
        let lane_id = lane_of(row, component);
        if !lanes.iter().any(|lane| lane.lane_id == lane_id) {
            let title = if lane_id.is_empty() {
                String::new()
            } else {
                name_of(&lane_id)
            };
            lanes.push(Lane { lane_id, title });
        }
    }
    let titles: Vec<String> = lanes.iter().map(|lane| lane.title.clone()).collect();
    for lane in &mut lanes {
        if titles.iter().filter(|title| **title == lane.title).count() > 1 {
            if let Some((owner, _)) = lane.lane_id.split_once(':') {
                lane.title = format!("{} ({owner})", lane.title);
            }
        }
    }
    lanes
}

/// The story that tells a high-level step in detail.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Detail {
    component: String,
    story: String,
    title: String,
    /// It is a story of a loaded component.
    loaded: bool,
}

/// A step of a story.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Step<'r> {
    step_id: &'r str,
    lane_id: String,
    /// The names of its actors, the first one's lane is the step's.
    actor_names: &'r str,
    condition: &'r str,
    action: &'r str,
    /// The whole sentence as plain text.
    sentence: &'r str,
    /// The period of a time flow it is under.
    period: &'r str,
    /// It is in an alternate flow.
    alternate: bool,
    leads_to: &'r [Lead],
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<Detail>,
}

/// The detailed story the step `row` names, where it is now.
fn detail_of(sets: &LoadedSets, stories: &Stories, row: &Row) -> Option<Detail> {
    let written = Reference::parse(&row.detail_reference)?.file();
    let reference = stories.present(sets, &written);
    let component = reference.component.clone().unwrap_or_default();
    let path = sets
        .story(&component, reference.name())
        .filter(|_| reference.dir() == Some("story"));
    Some(Detail {
        title: path.map_or_else(
            || reference.name().to_string(),
            |path| stories.title(sets, &component, path),
        ),
        story: reference.name().to_string(),
        loaded: path.is_some(),
        component,
    })
}

/// `get#Story`: one story, by its component's name and its own: its lanes and its steps in the order of the file, each
/// with what it leads to. A name that is no story of a loaded component is refused, whatever it says.
fn get_story(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let Some(sets) = readable_sets() else {
        return Ok(BTreeMap::new());
    };
    let component = parameter(parameters, "component");
    let name = parameter(parameters, "story");
    let unavailable = || {
        refuse(
            "STORY_UNAVAILABLE: No component loaded here has a process story of that name",
            ErrorKind::NotFound,
        );
        Ok(BTreeMap::new())
    };
    let Some(path) = sets.story(&component, &name) else {
        return unavailable();
    };
    let text = match sets.read(&component, path) {
        Ok(Some(text)) => text,
        Ok(None) => return unavailable(),
        Err(problem) => {
            refuse(
                &format!("STORY_UNREADABLE: {name} of {component} cannot be read: {problem}"),
                ErrorKind::General,
            );
            return Ok(BTreeMap::new());
        }
    };
    let outline = match story_outline(&text) {
        Ok(outline) => outline,
        Err(problem) => {
            refuse(
                &format!("STORY_UNREADABLE: {name} of {component} cannot be read: {problem}"),
                ErrorKind::General,
            );
            return Ok(BTreeMap::new());
        }
    };
    let stories = Stories::default();
    let name_of = |token: &str| stories.actor_name(&sets, &component, token);
    let rows = story_rows(&outline, &component, &name_of);
    let leads = leads(&outline);
    let steps: Vec<Step<'_>> = steps_of(&rows)
        .map(|row| Step {
            step_id: &row.key,
            lane_id: lane_of(row, &component),
            actor_names: &row.actor_names,
            condition: &row.condition,
            action: &row.action,
            sentence: &row.text,
            period: &row.period,
            alternate: row.depth > 0,
            leads_to: leads.get(&row.key).map(Vec::as_slice).unwrap_or_default(),
            detail: detail_of(&sets, &stories, row),
        })
        .collect();
    let counts = counts(&rows, &component);
    let hash = moqui_lib::codec::hex_encode(&Sha256::digest(text.as_bytes()));
    let title = outline
        .attr("title")
        .filter(|title| !title.trim().is_empty())
        .unwrap_or(&name);
    Ok(BTreeMap::from([
        ("title".to_string(), Value::string(title)),
        (
            "kind".to_string(),
            Value::string(outline.attr("kind").unwrap_or("story")),
        ),
        (
            "description".to_string(),
            Value::string(child_text(&outline, "description")),
        ),
        ("hash".to_string(), Value::string(hash)),
        ("stepCount".to_string(), integer(counts.step_count)),
        ("actorCount".to_string(), integer(counts.actor_count)),
        ("laneCount".to_string(), integer(counts.lane_count)),
        ("lanes".to_string(), json_value(&lanes(&rows, &component, &name_of))),
        ("steps".to_string(), json_value(&steps)),
    ]))
}

#[cfg(test)]
#[path = "services_tests.rs"]
mod tests;
