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

//! The Existing System's Overlap and Gap Descriptions (plans/archive/Dev-HEMP.md §7.1, H11, H34): a story's activities
//! in order with their analysis and derived state, and the operations on `analysis/<Story>.xml`, made by its first item
//! with the story it is named for. An item describes an activity or a run of them (its `analysed` links): an overlap,
//! full or partial, with the instructions an end user would follow and the upstream screens and services that support
//! it (its
//! `existing` links, exact index ids), or a gap, or no system interaction with the reason in its text. One operation
//! per submit, through the save pipeline; a delete is `delete#HempItem`'s tombstone, and one upstream artifact more or
//! less is `add#HempLink` and `remove#HempLink` of the type `existing`.

use std::collections::HashSet;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::Reference;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{Locator, Op, OutlineNode, Position};
use serde_json::{json, Value as Json};

use super::changed::{Changed, Now};
use super::changes::{self, FileChange};
use super::ids::new_id;
use super::links::{
    add_link_text, indexed_component, link_allowed, refuse_site_existing, remove_link_text, LinkTarget,
};
use super::read::{header, with_states, Catalog, Row};
use super::{apply, attr, child_text, esc, find_id, given, list, outline_of, qualified, read_file, set_of, Set};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_analysis), get_analysis)?;
    registry.service_function(
        moqui_core::service_location!(create_analysis_item),
        create_analysis_item,
    )?;
    registry.service_function(
        moqui_core::service_location!(update_analysis_item),
        update_analysis_item,
    )
}

// ---------------------------------------------------------------------------------------------------------------------
// The kinds of an analysis item.

/// What an analysis item says of its activities: the kinds a screen offers, each as its element and attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Overlap,
    Partial,
    Gap,
    NoSystem,
}

impl Kind {
    /// The kind of a parameter: `overlap` (`full` too), `partial` (`partial-overlap`), `gap`, `no-system-interaction`.
    pub(crate) fn parse(value: &str) -> Result<Kind, LibError> {
        match value.trim() {
            "overlap" | "full" => Ok(Kind::Overlap),
            "partial" | "partial-overlap" => Ok(Kind::Partial),
            "gap" => Ok(Kind::Gap),
            "no-system-interaction" | "no-system" => Ok(Kind::NoSystem),
            other => Err(LibError::new(format!(
                "{other} is no analysis kind: overlap, partial, gap or no-system-interaction"
            ))),
        }
    }

    /// The kind of an item's element (`overlap`, `gap`) and its attributes; `None` for another element.
    pub(crate) fn of(node: &OutlineNode) -> Option<Kind> {
        match node.name.as_str() {
            "overlap" if node.attr("extent") == Some("partial") => Some(Kind::Partial),
            "overlap" => Some(Kind::Overlap),
            "gap" if node.attr("kind") == Some("no-system-interaction") => Some(Kind::NoSystem),
            "gap" => Some(Kind::Gap),
            _ => None,
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Kind::Overlap => "overlap",
            Kind::Partial => "partial",
            Kind::Gap => "gap",
            Kind::NoSystem => "no-system-interaction",
        }
    }

    pub(crate) fn text(self) -> &'static str {
        match self {
            Kind::Overlap => "overlap",
            Kind::Partial => "partial overlap",
            Kind::Gap => "gap",
            Kind::NoSystem => "no system interaction",
        }
    }

    fn element(self) -> &'static str {
        match self {
            Kind::Overlap | Kind::Partial => "overlap",
            Kind::Gap | Kind::NoSystem => "gap",
        }
    }

    /// The attribute that says it, when it is not its element's default: `extent="partial"`, a gap's
    /// `kind="no-system-interaction"`.
    fn attribute(self) -> Option<(&'static str, &'static str)> {
        match self {
            Kind::Partial => Some(("extent", "partial")),
            Kind::NoSystem => Some(("kind", "no-system-interaction")),
            Kind::Overlap | Kind::Gap => None,
        }
    }

    /// Whether it may name upstream screens and services (`existing`): an overlap, full or partial.
    pub(crate) fn overlaps(self) -> bool {
        matches!(self, Kind::Overlap | Kind::Partial)
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The operations on an analysis file's text.

/// The written reference of the activity `id` of the story `story` (`story/Fulfil#a2pck`).
fn activity_ref(story: &str, id: &str) -> String {
    format!("{story}#{id}")
}

/// An item's XML: `<overlap id=".." extent="partial"><text>..</text><link type="analysed" ref=".."/>..</overlap>`, the
/// text first and then the links, as the schema orders them.
fn item_xml(id: &str, kind: Kind, body: &str, activities: &[String], existing: &[String]) -> String {
    let element = kind.element();
    let mut xml = format!("<{element} id=\"{}\"", attr(id));
    if let Some((name, value)) = kind.attribute() {
        xml.push_str(&format!(" {name}=\"{value}\""));
    }
    xml.push('>');
    if !body.trim().is_empty() {
        xml.push_str(&format!("<text>{}</text>", esc(body.trim())));
    }
    for reference in activities {
        xml.push_str(&format!("<link type=\"analysed\" ref=\"{}\"/>", attr(reference)));
    }
    for artifact in existing {
        xml.push_str(&format!("<link type=\"existing\" artifact=\"{}\"/>", attr(artifact)));
    }
    xml.push_str(&format!("</{element}>"));
    xml
}

/// Refuse upstream artifacts on a gap, and an artifact id of a kind an overlap may not name (the registry's).
fn check_existing(kind: Kind, existing: &[String]) -> Result<(), LibError> {
    if existing.is_empty() {
        return Ok(());
    }
    if !kind.overlaps() {
        return Err(LibError::new(
            "only an overlap names upstream screens and services: a gap has none",
        ));
    }
    for artifact in existing {
        link_allowed("existing", "overlap", &LinkTarget::Artifact(artifact.clone()))?;
    }
    Ok(())
}

/// `text`, the analysis of the story `story` (`story/Fulfil`; a new file for `None`, named for it), with a new item
/// `id` of `kind` at its end, describing `activity_ids` (ids of the story's activities), with `body` and the upstream
/// artifacts `existing` of an overlap.
///
/// # Errors
///
/// Returns an error when no activity is named, an upstream artifact is named for a gap or is of a kind an overlap may
/// not name, or the file is no analysis.
pub(crate) fn add_analysis_text(
    text: Option<&str>,
    story: &str,
    id: &str,
    kind: Kind,
    body: &str,
    activity_ids: &[String],
    existing: &[String],
) -> Result<String, LibError> {
    if activity_ids.is_empty() {
        return Err(LibError::new("select the activities the description is for"));
    }
    check_existing(kind, existing)?;
    let activities: Vec<String> = activity_ids.iter().map(|id| activity_ref(story, id)).collect();
    super::items::add_item(
        text,
        "analysis",
        &[("story", story)],
        None,
        None,
        &item_xml(id, kind, body, &activities, existing),
    )
}

/// The live analysis item `id` of an analysis file's outline.
fn live_item<'a>(outline: &'a OutlineNode, id: &str) -> Result<&'a OutlineNode, LibError> {
    let node = find_id(outline, id)
        .filter(|node| Kind::of(node).is_some())
        .ok_or_else(|| LibError::new(format!("there is no overlap or gap {id} in the file")))?;
    if node.attr("removed") == Some("true") {
        return Err(LibError::new(format!("{id} is removed: restore it first")));
    }
    Ok(node)
}

/// `text`, an analysis of the story `story` in a file of `component`, with the item `id` changed by what is given: its
/// kind (an overlap made a gap loses its upstream artifacts, which a gap does not name), its text, and the activities
/// it describes, exactly `activity_ids` (ids of the story's activities).
///
/// # Errors
///
/// Returns an error when the item is not there or is removed, or `activity_ids` is given empty.
pub(crate) fn update_analysis_text(
    text: &str,
    component: &str,
    story: &str,
    id: &str,
    kind: Option<Kind>,
    body: Option<&str>,
    activity_ids: Option<&[String]>,
) -> Result<String, LibError> {
    let mut current = text.to_string();
    if let Some(kind) = kind {
        let outline = outline_of(&current)?;
        let node = live_item(&outline, id)?;
        let was = Kind::of(node).unwrap_or(kind);
        if was.element() != kind.element() {
            // another element: the item made again with its text and its links but the upstream artifacts a gap lacks
            let mut links = String::new();
            for link in node.children.iter().filter(|child| child.name == "link") {
                if link.attr("type") == Some("existing") && !kind.overlaps() {
                    continue;
                }
                links.push_str("<link");
                for (name, value) in &link.attrs {
                    links.push_str(&format!(" {name}=\"{}\"", attr(value)));
                }
                links.push_str("/>");
            }
            let mut xml = format!("<{} id=\"{}\"", kind.element(), attr(id));
            if let Some((name, value)) = kind.attribute() {
                xml.push_str(&format!(" {name}=\"{value}\""));
            }
            if let Some(was_at) = node.attr("was") {
                xml.push_str(&format!(" was=\"{}\"", attr(was_at)));
            }
            xml.push('>');
            let old_text = child_text(node, "text");
            if !old_text.is_empty() {
                xml.push_str(&format!("<text>{}</text>", esc(&old_text)));
            }
            xml.push_str(&links);
            xml.push_str(&format!("</{}>", kind.element()));
            // put in before it, laid out as an insert is, and the old one taken out: it is one further on then
            let mut after = node.path.clone();
            if let Some(last) = after.last_mut() {
                *last += 1;
            }
            current = apply(
                &current,
                &[
                    Op::Insert {
                        at: Locator::Path(node.path.clone()),
                        position: Position::Before,
                        xml,
                    },
                    Op::Remove {
                        at: Locator::Path(after),
                    },
                ],
            )?;
        } else if was != kind {
            let path = node.path.clone();
            let mut ops = Vec::new();
            for (name, _) in [was.attribute(), kind.attribute()].into_iter().flatten() {
                if node.attr(name).is_some() {
                    ops.push(Op::RemoveAttribute {
                        at: Locator::Path(path.clone()),
                        name: name.to_string(),
                    });
                }
            }
            if let Some((name, value)) = kind.attribute() {
                ops.push(Op::SetAttribute {
                    at: Locator::Path(path.clone()),
                    name: name.to_string(),
                    value: value.to_string(),
                });
            }
            current = apply(&current, &ops)?;
        }
    }
    if let Some(body) = body {
        live_item(&outline_of(&current)?, id)?;
        current = super::items::update_item_text(&current, id, Some(body), &[])?;
    }
    if let Some(activity_ids) = activity_ids {
        if activity_ids.is_empty() {
            return Err(LibError::new(
                "a description is for one activity or more: delete it instead",
            ));
        }
        let wanted: Vec<String> = activity_ids.iter().map(|id| activity_ref(story, id)).collect();
        let wanted_refs: HashSet<String> = wanted
            .iter()
            .filter_map(|written| qualified(written, component).map(|r| r.to_string()))
            .collect();
        let outline = outline_of(&current)?;
        let node = live_item(&outline, id)?;
        // the links to this story's activities: one to another story's (an activity moved there since) stays as written
        let this_story = qualified(story, component).map(|r| r.to_string()).unwrap_or_default();
        let have: Vec<String> = node
            .children
            .iter()
            .filter(|link| link.name == "link" && link.attr("type") == Some("analysed"))
            .filter_map(|link| link.attr("ref").map(str::to_string))
            .filter(|written| qualified(written, component).is_some_and(|r| r.file().to_string() == this_story))
            .collect();
        for written_as in &have {
            let qualified_ref = qualified(written_as, component)
                .map(|r| r.to_string())
                .unwrap_or_default();
            if !wanted_refs.contains(&qualified_ref) {
                current = remove_link_text(
                    &current,
                    component,
                    Some(id),
                    "analysed",
                    &LinkTarget::Ref(written_as.clone()),
                )?;
            }
        }
        let had: HashSet<String> = have
            .iter()
            .filter_map(|written| qualified(written, component).map(|r| r.to_string()))
            .collect();
        for written_as in &wanted {
            let qualified_ref = qualified(written_as, component)
                .map(|r| r.to_string())
                .unwrap_or_default();
            if !had.contains(&qualified_ref) {
                current = add_link_text(
                    &current,
                    component,
                    Some(id),
                    "analysed",
                    &LinkTarget::Ref(written_as.clone()),
                )?;
            }
        }
    }
    Ok(current)
}

/// The ids of the activities of the story `story` that the item `id` of an analysis file of `component` describes now,
/// none when there is no such item: what an edit of its activities adds is checked, what it keeps is not (an activity
/// deleted since stays named until the edit leaves it out).
pub(crate) fn analysed_ids(text: &str, component: &str, story: &str, id: &str) -> Result<HashSet<String>, LibError> {
    let this_story = qualified(story, component).map(|r| r.to_string()).unwrap_or_default();
    Ok(analysis_items(&outline_of(text)?, component)
        .into_iter()
        .filter(|item| item.id == id)
        .flat_map(|item| item.activities)
        .filter_map(|reference| {
            let parsed = Reference::parse(&reference)?;
            (parsed.file().to_string() == this_story).then_some(parsed.id).flatten()
        })
        .collect())
}

/// An analysis item as read: its id, kind, text, the activity references it describes (with their component) and its
/// upstream artifacts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AnalysisItem {
    pub id: String,
    pub kind: Kind,
    pub text: String,
    pub activities: Vec<String>,
    pub existing: Vec<String>,
    pub removed: bool,
}

/// The items of an analysis file's outline of `component`, in file order.
pub(crate) fn analysis_items(outline: &OutlineNode, component: &str) -> Vec<AnalysisItem> {
    outline
        .children
        .iter()
        .filter_map(|node| {
            let kind = Kind::of(node)?;
            let links = |name: &str, attribute: &str| -> Vec<String> {
                node.children
                    .iter()
                    .filter(|link| link.name == "link" && link.attr("type") == Some(name))
                    .filter_map(|link| link.attr(attribute))
                    .map(|value| match attribute {
                        "ref" => qualified(value, component).map_or_else(|| value.to_string(), |r| r.to_string()),
                        _ => value.trim().to_string(),
                    })
                    .collect()
            };
            Some(AnalysisItem {
                id: node.attr("id").unwrap_or_default().to_string(),
                kind,
                text: child_text(node, "text"),
                activities: links("analysed", "ref"),
                existing: links("existing", "artifact"),
                removed: node.attr("removed") == Some("true"),
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// The services.

/// The story of the parameter `story`: its path under `hemp/` (`story/Fulfil.xml`), its written reference
/// (`story/Fulfil`) and its analysis file's path (`analysis/Fulfil.xml`).
fn story_of(parameters: &Parameters) -> Result<(String, String, String), LibError> {
    let path = super::story_path(&text(parameters, "story"))?;
    let story = super::file_ref(&path).to_string();
    let name = story.strip_prefix("story/").unwrap_or(&story).to_string();
    Ok((path, story, format!("analysis/{name}.xml")))
}

/// The ids of the live activities of the story `path` of `set`.
fn live_activities(context: &Context, set: &Set, path: &str) -> Result<HashSet<String>, LibError> {
    let loaded = super::require_file(context, set, path)?;
    let outline = outline_of(&loaded.text)?;
    if outline.name != "process-story" {
        return Err(LibError::new(format!("{path} is no process story")));
    }
    Ok(
        super::read::story_rows(&outline, &set.component, &|token| token.to_string())
            .into_iter()
            .filter(|row| row.kind == "activity" && !row.removed && !row.id.is_empty())
            .map(|row| row.read.id)
            .collect(),
    )
}

/// Refuse an id of `activity_ids` that is no live activity of the story.
fn check_activities(live: &HashSet<String>, activity_ids: &[String], story: &str) -> Result<(), LibError> {
    let missing: Vec<&str> = activity_ids
        .iter()
        .filter(|id| !live.contains(*id))
        .map(String::as_str)
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(LibError::new(format!("no activity {} in {story}", missing.join(", "))))
    }
}

/// Refuse an upstream artifact the index does not have, when it is built, and one of a site component (as
/// `add#HempLink` does for an `existing` link).
fn check_upstream(context: &Context, existing: &[String]) -> Result<(), LibError> {
    for artifact in existing {
        let component = indexed_component(context, artifact)?;
        refuse_site_existing(artifact, component.as_deref(), &context.settings.site_components)?;
    }
    Ok(())
}

// hemp: dev-aide:outline/ExistingSystem
/// `get#HempAnalysis`: the Existing System of a story (§7.1): its live activities in order, each with its derived
/// state, how many links to it are changed since and the analysis items naming it; the analysis file's items with their
/// activities' sentences and their upstream artifacts; the component's stories for the picker; the analysis file's path
/// and hash (empty before its first item) and the story's hash.
fn get_analysis(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let stories: Vec<Json> = catalog
        .stories(&set.component)
        .iter()
        .map(|path| {
            let name = super::file_ref(path)
                .strip_prefix("story/")
                .unwrap_or_default()
                .to_string();
            json!({"name": name, "title": catalog.title(&set.component, path)})
        })
        .collect();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("stories".into(), json_value(&stories));
    let asked = text(parameters, "story");
    let first = stories
        .first()
        .and_then(|story| story["name"].as_str())
        .unwrap_or_default();
    if asked.trim().is_empty() && first.is_empty() {
        out.insert("rows".into(), Value::List(Vec::new()));
        out.insert("items".into(), Value::List(Vec::new()));
        return Ok(out);
    }
    let path = super::story_path(if asked.trim().is_empty() { first } else { &asked })?;
    let story = super::file_ref(&path).to_string();
    let name = story.strip_prefix("story/").unwrap_or(&story).to_string();
    let analysis_path = format!("analysis/{name}.xml");
    // the story read and parsed once: its hash, its rows, and what the state reads of it
    let story_file = super::require_file(&context, &set, &path)?;
    let story_outline = outline_of(&story_file.text)?;
    if story_outline.name != "process-story" {
        return Err(LibError::new(format!("{path} is no process story")));
    }
    let all_rows = super::read::story_rows(&story_outline, &set.component, &|token| {
        catalog.actor_name(&set.component, token)
    });
    let given = super::state::story_of_rows(
        &set.component,
        &path,
        story_outline.attr("was").unwrap_or_default(),
        &all_rows,
    );
    let mut rows: Vec<Row> = all_rows
        .into_iter()
        .filter(|row| row.kind == "activity" && !row.removed)
        .collect();
    let (loaded_sets, existing) = super::state::load(&context, &catalog.sets, Some(&given));
    let states = super::state::States::new(&loaded_sets, existing.as_ref());
    let pins = super::changed::Pins::new(&loaded_sets);
    with_states(&mut rows, &set.component, &path, &states, &pins);
    let analysis = read_file(&context, &set, &analysis_path)?;
    let (items, changed) = match &analysis {
        Some(loaded) => {
            let outline = outline_of(&loaded.text)?;
            (
                analysis_items(&outline, &set.component),
                Changed::of(&Now::default(), &catalog, &outline, &set.component),
            )
        }
        None => (Vec::new(), Changed::default()),
    };
    // where the activities that an item names are now: it may name one by an earlier reference
    let named: Vec<Vec<String>> = items
        .iter()
        .map(|item| item.activities.iter().map(|to| catalog.present_text(to)).collect())
        .collect();
    let reference_of = |id: &str| format!("{}:{story}#{id}", set.component);
    let row_json: Vec<Json> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let reference = reference_of(&row.id);
            let naming: Vec<&AnalysisItem> = items
                .iter()
                .zip(&named)
                .filter(|(item, named)| !item.removed && named.contains(&reference))
                .map(|(item, _)| item)
                .collect();
            json!({
                "number": index + 1, "id": row.id, "reference": reference, "sentence": row.sentence,
                "text": row.text, "actorNames": row.actor_names, "detail": row.detail_reference,
                "depth": row.depth, "state": row.state, "stateText": row.state_text, "changed": row.changed,
                "itemIds": naming.iter().map(|item| item.id.clone()).collect::<Vec<_>>(),
                "analysisText": super::join_sentences(naming.iter().map(|item| if item.text.is_empty() {
                    item.kind.text().to_string()
                } else {
                    format!("{}: {}", item.kind.text(), item.text)
                })),
                "existing": naming.iter().flat_map(|item| item.existing.iter().cloned()).collect::<Vec<_>>(),
            })
        })
        .collect();
    let item_json: Vec<Json> = items
        .iter()
        .zip(&named)
        .map(|(item, named)| {
            let activities: Vec<Json> = named
                .iter()
                .map(|reference| {
                    let number = rows
                        .iter()
                        .position(|row| reference_of(&row.id) == *reference)
                        .map(|index| index + 1);
                    let id = reference.rsplit_once('#').map_or("", |(_, id)| id);
                    json!({
                        "reference": reference, "id": id, "number": number,
                        "sentence": Reference::parse(reference)
                            .and_then(|r| catalog.activity_text(&r))
                            .unwrap_or_else(|| "not there".to_string()),
                    })
                })
                .collect();
            let numbers: Vec<String> = activities
                .iter()
                .filter_map(|activity| activity["number"].as_u64().map(|number| number.to_string()))
                .collect();
            json!({
                "id": item.id, "reference": format!("{}:analysis/{name}#{}", set.component, item.id),
                "kind": item.kind.key(), "kindText": item.kind.text(), "text": item.text, "removed": item.removed,
                "overlaps": item.kind.overlaps(),
                // this story's: the Edit dialog's choices, which leaves another story's link as it is
                "activityIds": item.activities.iter()
                    .filter_map(|reference| reference.strip_prefix(&format!("{}:{story}#", set.component)))
                    .collect::<Vec<_>>(),
                "activities": activities, "activityNumbers": numbers.join(", "),
                "existing": item.existing, "changed": changed.item(&item.id),
            })
        })
        .collect();
    out.insert("story".into(), Value::string(&name));
    out.insert(
        "storyReference".into(),
        Value::string(format!("{}:{story}", set.component)),
    );
    out.insert("title".into(), Value::string(catalog.title(&set.component, &path)));
    out.insert("storyHash".into(), Value::string(&story_file.hash));
    out.insert("path".into(), Value::string(set.relative(&analysis_path)));
    out.insert("exists".into(), Value::Bool(analysis.is_some()));
    out.insert(
        "hash".into(),
        Value::string(analysis.as_ref().map(|loaded| loaded.hash.clone()).unwrap_or_default()),
    );
    out.insert("rows".into(), json_value(&row_json));
    out.insert("items".into(), json_value(&item_json));
    Ok(out)
}

/// The answer of a write with the new item's `id`.
fn with_id(mut out: Parameters, id: &str) -> Parameters {
    out.insert("id".into(), Value::string(id));
    out
}

/// `create#HempAnalysisItem`: an Overlap or Gap Description for one activity or a run of them (`activityIds`, ids of
/// the story's activities), of `kind`, with `text` (the instructions of an overlap, what is missing of a gap, why no
/// system is involved) and an overlap's upstream screens and services (`existing`, exact index ids); at the end of the
/// story's `analysis/<Story>.xml`, which it makes when it is not there.
fn create_analysis_item(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let set = set_of(&context, parameters)?;
    let (path, story, analysis_path) = story_of(parameters)?;
    let kind = Kind::parse(&text(parameters, "kind"))?;
    let activity_ids = list(parameters, "activityIds");
    let existing = list(parameters, "existing");
    check_activities(&live_activities(&context, &set, &path)?, &activity_ids, &story)?;
    check_existing(kind, &existing)?;
    check_upstream(&context, &existing)?;
    let loaded = read_file(&context, &set, &analysis_path)?;
    if let Some(loaded) = &loaded {
        super::check_hash(
            parameters,
            "hash",
            loaded,
            &format!("{}:{}", set.component, super::file_ref(&analysis_path)),
        )?;
    }
    let taken = match &loaded {
        Some(loaded) => super::taken_ids(&context, &set, &analysis_path, &outline_of(&loaded.text)?),
        None => HashSet::new(),
    };
    let id = new_id('n', &taken)?;
    let new = add_analysis_text(
        loaded.as_ref().map(|loaded| loaded.text.as_str()),
        &story,
        &id,
        kind,
        &text(parameters, "text"),
        &activity_ids,
        &existing,
    )?;
    let relative = set.relative(&analysis_path);
    let change = match &loaded {
        Some(loaded) => FileChange::update(&set.root_id, &relative, &loaded.hash, new),
        None => FileChange::create(&set.root_id, &relative, new),
    };
    Ok(with_id(changes::commit(&context, vec![change])?, &id))
}

/// `update#HempAnalysisItem`: an Overlap or Gap Description changed by what is given: its `kind` (an overlap made a gap
/// loses its upstream artifacts), its `text`, and the activities it is for, exactly `activityIds`.
fn update_analysis_item(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let set = set_of(&context, parameters)?;
    let (path, story, analysis_path) = story_of(parameters)?;
    let kind = match text(parameters, "kind") {
        kind if kind.trim().is_empty() => None,
        kind => Some(Kind::parse(&kind)?),
    };
    let activity_ids = given(parameters, "activityIds").then(|| list(parameters, "activityIds"));
    let loaded = super::require_file(&context, &set, &analysis_path)?;
    super::check_hash(
        parameters,
        "hash",
        &loaded,
        &format!("{}:{}", set.component, super::file_ref(&analysis_path)),
    )?;
    let id = text(parameters, "itemId");
    if let Some(ids) = &activity_ids {
        // only what the edit adds has to be a live activity: one it keeps may have been deleted since
        let had = analysed_ids(&loaded.text, &set.component, &story, &id)?;
        let added: Vec<String> = ids.iter().filter(|id| !had.contains(*id)).cloned().collect();
        check_activities(&live_activities(&context, &set, &path)?, &added, &story)?;
    }
    let body = given(parameters, "text").then(|| text(parameters, "text"));
    let new = update_analysis_text(
        &loaded.text,
        &set.component,
        &story,
        &id,
        kind,
        body.as_deref(),
        activity_ids.as_deref(),
    )?;
    if new == loaded.text {
        let mut out = Parameters::new();
        out.insert("saved".into(), Value::List(Vec::new()));
        out.insert("problems".into(), Value::List(Vec::new()));
        return Ok(with_id(out, &id));
    }
    let change = FileChange::update(&set.root_id, &set.relative(&analysis_path), &loaded.hash, new);
    Ok(with_id(changes::commit(&context, vec![change])?, &id))
}

#[cfg(test)]
#[path = "analysis_tests.rs"]
mod tests;
