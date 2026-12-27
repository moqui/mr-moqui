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

//! Data Statements (plans/archive/Dev-HEMP.md §7.3, §3.3, §3.6): a component's data concepts, a file each
//! (`data-statement/<Concept>.xml`, its name from its title), and their statements, each a sentence of two data
//! concepts and a verb ("Party has zero to many Contact Mechanisms.") with an id (`d` and four characters), its
//! `designs` links to the activities it comes from and its `implements` links to what was made for it in the model (an
//! entity, a field, a relationship or a data file, by exact index ids, each with its tag: [`super::built`]). A data
//! statement alone never makes an activity designed (§3.6).
//!
//! Listed by story flow (the activities in the order the component's stories tell them, from its summary stories
//! through the detailed ones) as they are written, and by data concept as they are mapped. **Add to data model** makes
//! what a statement names in the design's own component, by the entity modeler's rule for where an edit goes (D17): a
//! new entity in its entities file, a new field on its own entity, or for an upstream entity an `extend-entity` (made,
//! or the one there extended) with the new field; and writes the `implements` link with its tag in one change set,
//! answering the entity modeler's url on the entity. One operation per submit, through the save pipeline; a delete is
//! `delete#HempItem`'s tombstone, a `designs` link `add#HempLink`.

use std::collections::{HashMap, HashSet};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::Reference;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{Locator, Op, OutlineNode, Position};
use serde_json::{json, Value as Json};

use super::built::{self, full_entity_name, Built, Text};
use super::changed::{Changed, Now};
use super::changes::{self, FileChange};
use super::items::{add_item, live_item, new_file_text, opt, set_attribute, set_child_text, update_item_text, Edit};
use super::read::{header, Catalog};
use super::{attr, child_text, esc, list, outline_of, qualified, set_of, Set};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_data_statements), get_data_statements)?;
    registry.service_function(moqui_core::service_location!(create_data_concept), create_data_concept)?;
    registry.service_function(moqui_core::service_location!(update_data_concept), update_data_concept)?;
    registry.service_function(
        moqui_core::service_location!(create_data_statement),
        create_data_statement,
    )?;
    registry.service_function(
        moqui_core::service_location!(update_data_statement),
        update_data_statement,
    )?;
    registry.service_function(moqui_core::service_location!(add_data_model), add_data_model)
}

/// The directory of the data concepts under `hemp/` (H33: not `data/`, which reads as a data file).
pub(crate) const DIR: &str = "data-statement";

/// A data concept's path under `hemp/` from a name, a reference's path or a path (`Party`,
/// `data-statement/Party`, `data-statement/Party.xml`).
pub(crate) fn concept_path(name: &str) -> Result<String, LibError> {
    file_path(DIR, name, "data concept")
}

/// A file's path under `hemp/` in the directory `dir` from a name, a reference's path or a path.
pub(crate) fn file_path(dir: &str, name: &str, what: &str) -> Result<String, LibError> {
    let name = name.trim();
    let name = name.rsplit(':').next().unwrap_or(name);
    let name = name.strip_suffix(".xml").unwrap_or(name);
    let name = name.strip_prefix(&format!("{dir}/")).unwrap_or(name);
    if !super::valid_name(name) {
        return Err(LibError::new(format!(
            "{name} is no {what} name: letters, digits, - and _"
        )));
    }
    Ok(format!("{dir}/{name}.xml"))
}

// ---------------------------------------------------------------------------------------------------------------------
// The texts of a data concept.

/// A new data concept's text: its title and, when given, its description.
///
/// # Errors
///
/// Returns an error when the title is empty.
pub(crate) fn new_concept_text(title: &str, description: &str) -> Result<String, LibError> {
    if title.trim().is_empty() {
        return Err(LibError::new("a data concept has a title"));
    }
    let text = new_file_text("data-concept", &[("title", title.trim())]);
    if description.trim().is_empty() {
        return Ok(text);
    }
    set_child_text(&text, &[], "description", description, true)
}

/// A statement's XML: its text, then a `designs` link to each of `activities` (as a HEMP file writes them).
fn statement_xml(id: &str, body: &str, activities: &[String]) -> String {
    let mut xml = format!("<statement id=\"{}\">", attr(id));
    if !body.trim().is_empty() {
        xml.push_str(&format!("<text>{}</text>", esc(body.trim())));
    }
    for reference in activities {
        xml.push_str(&format!("<link type=\"designs\" ref=\"{}\"/>", attr(reference)));
    }
    xml.push_str("</statement>");
    xml
}

/// `text`, a data concept of `component`, with a new statement `id` of `body`: below the statement `after`, else at
/// the end; with a `designs` link to each of `activities` (references, written without the component when it is the
/// file's own).
///
/// # Errors
///
/// Returns an error when the text is empty, the file is no data concept, or `after` is not there.
pub(crate) fn add_statement_text(
    text: &str,
    component: &str,
    id: &str,
    body: &str,
    after: Option<&str>,
    activities: &[String],
) -> Result<String, LibError> {
    if body.trim().is_empty() {
        return Err(LibError::new(
            "write the statement: two data concepts and a verb (Party has zero to many Contact Mechanisms.)",
        ));
    }
    let written: Vec<String> = activities
        .iter()
        .map(|reference| {
            qualified(reference, component)
                .map(|r| super::written(&r, component))
                .ok_or_else(|| LibError::new(format!("{reference} is not a HEMP reference")))
        })
        .collect::<Result<_, _>>()?;
    add_item(
        Some(text),
        "data-concept",
        &[],
        None,
        after.filter(|after| !after.is_empty()),
        &statement_xml(id, body, &written),
    )
}

/// A data statement as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Statement {
    pub id: String,
    pub text: String,
    pub removed: bool,
    /// The activities it designs, with their component.
    pub designs: Vec<String>,
    /// What was made for it: index ids (`implements`) and files (`code`).
    pub implements: Vec<String>,
    pub code: Vec<String>,
}

/// The statements of a data concept's outline of `component`, in file order.
pub(crate) fn statements_of(outline: &OutlineNode, component: &str) -> Vec<Statement> {
    outline
        .children
        .iter()
        .filter(|node| node.name == "statement")
        .map(|node| {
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
            Statement {
                id: node.attr("id").unwrap_or_default().to_string(),
                text: child_text(node, "text"),
                removed: node.attr("removed") == Some("true"),
                designs: links("designs", "ref"),
                implements: links("implements", "artifact"),
                code: links("code", "file"),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------------
// The story flow.

/// An activity in the order the stories tell it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FlowActivity {
    /// Its reference with its component.
    pub reference: String,
    pub sentence: String,
    pub story_title: String,
    /// How deep its story is under the summary story it was reached from.
    pub depth: usize,
}

/// The live activities of the stories of `component` in story flow: from each summary story (one no other story of the
/// component details, time flows last) through each high-level activity to its detailed story, in any component in
/// scope, to any depth; a story reached a second time is not walked again.
pub(crate) fn flow(catalog: &Catalog<'_>, component: &str) -> Vec<FlowActivity> {
    let stories = catalog.stories(component);
    let detailed: HashSet<String> = stories
        .iter()
        .flat_map(|path| catalog.rows(component, path))
        .filter(|row| row.kind == "activity" && !row.removed)
        .filter_map(|row| Reference::parse(&row.detail_reference).map(|r| r.file().to_string()))
        .collect();
    let mut roots: Vec<(bool, String, Reference)> = stories
        .iter()
        .map(|path| Reference {
            component: Some(component.to_string()),
            path: super::file_ref(path).to_string(),
            id: None,
        })
        .filter(|reference| !detailed.contains(&reference.to_string()))
        .map(|reference| {
            let path = format!("{}.xml", reference.path);
            let time_flow = catalog
                .outline(component, &path)
                .is_some_and(|outline| outline.attr("kind") == Some("time-flow"));
            (time_flow, catalog.title(component, &path), reference)
        })
        .collect();
    roots.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let mut out = Vec::new();
    let mut walked = HashSet::new();
    for (_, _, reference) in &roots {
        walk_flow(catalog, reference, 0, &mut walked, &mut out);
    }
    out
}

fn walk_flow(
    catalog: &Catalog<'_>,
    story: &Reference,
    depth: usize,
    walked: &mut HashSet<String>,
    out: &mut Vec<FlowActivity>,
) {
    if !walked.insert(story.to_string()) {
        return;
    }
    let component = story.component.clone().unwrap_or_default();
    let path = format!("{}.xml", story.path);
    let title = catalog.title(&component, &path);
    for row in catalog.rows(&component, &path) {
        if row.kind != "activity" || row.removed || row.id.is_empty() {
            continue;
        }
        out.push(FlowActivity {
            reference: format!("{component}:{}#{}", story.path, row.id),
            sentence: row.text.clone(),
            story_title: title.clone(),
            depth,
        });
        if let Some(detail) = Reference::parse(&row.detail_reference) {
            walk_flow(catalog, &detail.file(), depth + 1, walked, out);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Add to data model: the entities file's text.

/// What Add to data model makes in an entities file, and the index id its link names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Made {
    pub text: String,
    /// The index id of what the statement's `implements` names.
    pub target: String,
    /// What was made, for the answer's message ("" when only a link was written to what was there).
    pub made: String,
}

/// Where the entity of Add to data model is defined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// In the entities file the operation writes (the design's own component).
    Own,
    /// In an upstream component: it is extended in the design's component (D17). `fields` are its fields in the model.
    Upstream { fields: Vec<String> },
    /// Nowhere: a new entity.
    Missing,
}

/// A field's XML.
fn field_xml(name: &str, field_type: &str) -> String {
    format!(
        "<field name=\"{}\" type=\"{}\"/>",
        attr(name),
        attr(if field_type.trim().is_empty() {
            "text-medium"
        } else {
            field_type.trim()
        })
    )
}

/// An entity name split into its package and name (`mantle.party.Party` is `mantle.party` and `Party`).
fn split_entity(full: &str) -> Result<(&str, &str), LibError> {
    full.rsplit_once('.')
        .filter(|(package, name)| !package.is_empty() && !name.is_empty())
        .ok_or_else(|| {
            LibError::new(format!(
                "{full} is no entity name with its package (mantle.party.Party)"
            ))
        })
}

/// The new entities file a component's first entity or extension goes in.
pub(crate) fn new_entities_text() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<entities xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
     xsi:noNamespaceSchemaLocation=\"http://moqui.org/xsd/mr-entity-definition.xsd\">\n</entities>\n"
        .to_string()
}

/// `text` with `field` added to the element at `element` after its last field (before its first other child), unless
/// it has a field of that name.
fn with_field(text: &str, element: &OutlineNode, field: &str, field_type: &str) -> Result<(String, bool), LibError> {
    if element
        .children
        .iter()
        .any(|child| child.name == "field" && child.attr("name") == Some(field))
    {
        return Ok((text.to_string(), false));
    }
    let xml = field_xml(field, field_type);
    let op = match (
        element.children.iter().rposition(|child| child.name == "field"),
        element.children.first(),
    ) {
        (Some(at), _) => Op::Insert {
            at: Locator::Path(element.children[at].path.clone()),
            position: Position::After,
            xml,
        },
        (None, Some(first)) => Op::Insert {
            at: Locator::Path(first.path.clone()),
            position: Position::Before,
            xml,
        },
        (None, None) => Op::Insert {
            at: Locator::Path(element.path.clone()),
            position: Position::Last,
            xml,
        },
    };
    Ok((super::apply(text, &[op])?, true))
}

/// What Add to data model writes in an entities file (`text`, `None` for a new one, at `location`, its
/// `component://` location) for the entity `full` and the optional `field` (with its type when it is made), where
/// `place` says the entity is: a new entity (with the field); a field added to its own entity; for an upstream entity
/// the file's `extend-entity` of it (made when there is none) with the new field. The link names the field when one is
/// given, else the entity, or for an upstream entity its `extend-entity` (its own entity's file is locked).
///
/// # Errors
///
/// Returns an error when the name has no package, the entity is said to be in this file and is not, or the field is an
/// upstream entity's own field (nothing is built for it: a usage of an existing field is a Data Mapping).
pub(crate) fn data_model_text(
    text: Option<&str>,
    location: &str,
    full: &str,
    field: Option<(&str, &str)>,
    place: &Place,
) -> Result<Made, LibError> {
    let (package, name) = split_entity(full)?;
    let text = text.map_or_else(new_entities_text, str::to_string);
    let outline = outline_of(&text)?;
    if outline.name != "entities" {
        return Err(LibError::new(format!("{location} is no entities file")));
    }
    let entity_element = |outline: &OutlineNode, kinds: &[&str]| -> Option<OutlineNode> {
        outline
            .children
            .iter()
            .find(|node| kinds.contains(&node.name.as_str()) && full_entity_name(node).as_deref() == Some(full))
            .cloned()
    };
    let field_target = |field: &str| format!("field:{full}.{field}");
    match place {
        Place::Missing => {
            if entity_element(&outline, &["entity", "view-entity"]).is_some() {
                return Err(LibError::new(format!("{full} is defined in {location} already")));
            }
            let mut new = super::apply(
                &text,
                &[Op::Insert {
                    at: Locator::Path(Vec::new()),
                    position: Position::Last,
                    xml: format!("<entity entity-name=\"{}\" package=\"{}\"/>", attr(name), attr(package)),
                }],
            )?;
            if let Some((field, kind)) = field {
                let element = entity_element(&outline_of(&new)?, &["entity"])
                    .ok_or_else(|| LibError::new("the entity was not made"))?;
                new = with_field(&new, &element, field, kind)?.0;
            }
            Ok(Made {
                text: new,
                target: field.map_or_else(|| format!("entity:{full}"), |(field, _)| field_target(field)),
                made: format!("the entity {full}"),
            })
        }
        Place::Own => {
            let element = entity_element(&outline, &["entity", "view-entity"])
                .ok_or_else(|| LibError::new(format!("{full} is not defined in {location}")))?;
            if element.name == "view-entity" && field.is_some() {
                return Err(LibError::new(format!(
                    "{full} is a view entity: its fields are aliases of its members' fields; add the alias in the \
                     entity modeler, and link the statement to the view entity or to the member's field"
                )));
            }
            match field {
                None => Ok(Made {
                    text,
                    target: format!("entity:{full}"),
                    made: String::new(),
                }),
                Some((field, kind)) => {
                    let (new, added) = with_field(&text, &element, field, kind)?;
                    Ok(Made {
                        text: new,
                        target: field_target(field),
                        made: if added {
                            format!("the field {field} of {full}")
                        } else {
                            String::new()
                        },
                    })
                }
            }
        }
        Place::Upstream { fields } => {
            let (text, extension, made) = match entity_element(&outline, &["extend-entity"]) {
                Some(element) => (text, element, String::new()),
                None => {
                    let new = super::apply(
                        &text,
                        &[Op::Insert {
                            at: Locator::Path(Vec::new()),
                            position: Position::Last,
                            xml: format!(
                                "<extend-entity entity-name=\"{}\" package=\"{}\"/>",
                                attr(name),
                                attr(package)
                            ),
                        }],
                    )?;
                    let element = entity_element(&outline_of(&new)?, &["extend-entity"])
                        .ok_or_else(|| LibError::new("the extend-entity was not made"))?;
                    (new, element, format!("an extend-entity of {full}"))
                }
            };
            match field {
                None => Ok(Made {
                    text,
                    target: format!("extend-entity:{location}#{full}"),
                    made,
                }),
                Some((field, kind)) => {
                    let in_extension = extension
                        .children
                        .iter()
                        .any(|child| child.name == "field" && child.attr("name") == Some(field));
                    if !in_extension && fields.iter().any(|have| have == field) {
                        return Err(LibError::new(format!(
                            "{field} is a field of the upstream entity {full}: nothing is built for the statement \
                             there. Name a new field to add in the extension, or map the field from a screen \
                             outline or interface (Data Mapping)"
                        )));
                    }
                    let (new, added) = with_field(&text, &extension, field, kind)?;
                    Ok(Made {
                        text: new,
                        target: field_target(field),
                        made: if added {
                            format!("the field {field} in an extension of {full}")
                        } else {
                            made
                        },
                    })
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The services.

/// The concept of the parameter `concept`, read, with its hash checked (`hash`).
fn concept_edit(context: &Context, parameters: &Parameters) -> Result<Edit, LibError> {
    let path = concept_path(&text(parameters, "concept"))?;
    let edit = Edit::of(context, parameters, &path)?;
    edit.require()?;
    Ok(edit)
}

/// A statement as a row of the answer: its concept, id, reference, text, tombstone, activities (with their sentences
/// and their place in the flow), how many of its links are changed since, and what was made for it.
#[allow(clippy::too_many_arguments)]
fn statement_row(
    catalog: &Catalog<'_>,
    set: &Set,
    name: &str,
    title: &str,
    hash: &str,
    statement: &Statement,
    numbers: &HashMap<String, usize>,
    changed: &Changed,
) -> Json {
    let activities: Vec<Json> = statement
        .designs
        .iter()
        .map(|reference| {
            json!({
                "reference": reference,
                "sentence": Reference::parse(reference)
                    .and_then(|r| catalog.activity_text(&r))
                    .unwrap_or_else(|| "not there".to_string()),
                "number": numbers.get(reference),
            })
        })
        .collect();
    json!({
        "concept": name, "conceptTitle": title, "hash": hash, "id": statement.id,
        "reference": format!("{}:{DIR}/{name}#{}", set.component, statement.id),
        "text": statement.text, "removed": statement.removed,
        "activities": activities,
        "activitiesText": super::join_sentences(activities.iter().map(|a| a["sentence"].as_str().unwrap_or_default())),
        "changed": if statement.removed { 0 } else { changed.item(&statement.id) },
        "implements": statement.implements, "code": statement.code,
        "implementsText": statement.implements.iter().chain(statement.code.iter()).cloned().collect::<Vec<_>>().join(", "),
    })
}

// hemp: dev-aide:outline/DataStatements
/// `get#HempDataStatements`: the Data Statements of a component (§7.3): its data concepts (name, title, description,
/// path, hash, statement count); every statement with its concept, its activities and what was made for it; the
/// statements by story flow (`flow`: each activity of the component's stories in order with the statements that design
/// it, a statement under the first of its activities, and whether a statement's link to it is changed since, then those
/// that design none in the flow); and with `concept`, that concept's statements in file order, tombstones too
/// (`removed`).
fn get_data_statements(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let order = flow(&catalog, &set.component);
    let numbers: HashMap<String, usize> = order
        .iter()
        .enumerate()
        .map(|(index, activity)| (activity.reference.clone(), index + 1))
        .collect();
    let now = Now::default();
    // the activities reworded since a statement was made from them
    let mut changed_activities: HashSet<String> = HashSet::new();
    let mut concepts = Vec::new();
    let mut statements = Vec::new();
    let asked = text(parameters, "concept");
    let asked = if asked.trim().is_empty() {
        String::new()
    } else {
        super::file_ref(&concept_path(&asked)?)
            .trim_start_matches(&format!("{DIR}/"))
            .to_string()
    };
    let mut removed = Vec::new();
    for name in super::names_in(&set, DIR) {
        let path = format!("{DIR}/{name}.xml");
        let Some(loaded) = super::read_file(&context, &set, &path)? else {
            continue;
        };
        let outline = match outline_of(&loaded.text) {
            Ok(outline) => outline,
            Err(err) => {
                // one file that does not read is named and the rest listed (AGENTS.md, failure tolerance)
                tracing::error!("HEMP data statements: {}:{path} does not read: {err}", set.component);
                concepts.push(json!({"name": name, "title": name, "error": err.to_string(), "statementCount": 0}));
                continue;
            }
        };
        let title = outline.attr("title").unwrap_or(&name).to_string();
        let mut found = statements_of(&outline, &set.component);
        for reference in found.iter_mut().flat_map(|statement| &mut statement.designs) {
            *reference = catalog.present_text(reference);
        }
        let changed = Changed::of(&now, &catalog, &outline, &set.component);
        changed_activities.extend(changed.activities().cloned());
        concepts.push(json!({
            "name": name, "title": title, "description": child_text(&outline, "description"),
            "path": set.relative(&path), "hash": loaded.hash,
            "reference": format!("{}:{DIR}/{name}", set.component),
            "statementCount": found.iter().filter(|statement| !statement.removed).count(),
            "changed": changed.all(),
        }));
        for statement in &found {
            let row = statement_row(
                &catalog,
                &set,
                &name,
                &title,
                &loaded.hash,
                statement,
                &numbers,
                &changed,
            );
            if statement.removed {
                if name == asked {
                    removed.push(row);
                }
            } else {
                statements.push(row);
            }
        }
    }
    // by story flow: each statement once, under the first activity it designs
    let mut placed: HashSet<String> = HashSet::new();
    let mut by_flow = Vec::new();
    for (index, activity) in order.iter().enumerate() {
        let mut under = Vec::new();
        for row in &statements {
            let reference = row["reference"].as_str().unwrap_or_default().to_string();
            let designs = row["activities"].as_array().is_some_and(|all| {
                all.iter()
                    .any(|a| a["reference"].as_str() == Some(activity.reference.as_str()))
            });
            if designs && placed.insert(reference) {
                under.push(row.clone());
            }
        }
        by_flow.push(json!({
            "number": index + 1, "reference": activity.reference, "sentence": activity.sentence,
            "storyTitle": activity.story_title, "depth": activity.depth, "statements": under,
            "changed": changed_activities.contains(&activity.reference),
        }));
    }
    let unplaced: Vec<Json> = statements
        .iter()
        .filter(|row| !placed.contains(row["reference"].as_str().unwrap_or_default()))
        .cloned()
        .collect();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("path".into(), Value::string(set.relative(&format!("{DIR}/"))));
    out.insert("concepts".into(), json_value(&concepts));
    out.insert("statements".into(), json_value(&statements));
    out.insert("flow".into(), json_value(&by_flow));
    out.insert("unplaced".into(), json_value(&unplaced));
    if !asked.is_empty() {
        let concept = concepts.iter().find(|concept| concept["name"] == json!(asked)).cloned();
        let rows: Vec<Json> = statements
            .iter()
            .filter(|row| row["concept"] == json!(asked))
            .cloned()
            .collect();
        out.insert("concept".into(), Value::string(&asked));
        out.insert("conceptInfo".into(), json_value(&concept.unwrap_or(Json::Null)));
        out.insert("conceptStatements".into(), json_value(&rows));
        out.insert("removedStatements".into(), json_value(&removed));
    }
    Ok(out)
}

/// `create#HempDataConcept`: a data concept, `data-statement/<name>.xml` named from its `title` when no `name` is given,
/// with its description.
fn create_data_concept(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let set = set_of(&context, parameters)?;
    let title = text(parameters, "title");
    let name = match text(parameters, "name") {
        name if name.trim().is_empty() => super::name_of_title(&title),
        name => name.trim().to_string(),
    };
    let path = concept_path(&name)?;
    if super::read_file(&context, &set, &path)?.is_some() {
        return Err(LibError::new(format!(
            "{}:{} is there already",
            set.component,
            super::file_ref(&path)
        )));
    }
    let new = new_concept_text(&title, &text(parameters, "description"))?;
    let mut out = changes::commit(
        &context,
        vec![FileChange::create(&set.root_id, &set.relative(&path), new)],
    )?;
    let name = super::file_ref(&path)
        .trim_start_matches(&format!("{DIR}/"))
        .to_string();
    out.insert(
        "reference".into(),
        Value::string(format!("{}:{DIR}/{name}", set.component)),
    );
    out.insert("concept".into(), Value::string(name));
    Ok(out)
}

/// `update#HempDataConcept`: a concept's title and description, those given; its name stays (Rename is
/// `move#HempFile`).
fn update_data_concept(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = concept_edit(&context, parameters)?;
    let mut current = edit.require()?.to_string();
    if let Some(title) = opt(parameters, "title") {
        if title.trim().is_empty() {
            return Err(LibError::new("a data concept has a title"));
        }
        current = set_attribute(&current, &[], "title", &title)?;
    }
    if let Some(description) = opt(parameters, "description") {
        current = set_child_text(&current, &[], "description", &description, true)?;
    }
    edit.save(&context, current)
}

/// `create#HempDataStatement`: a Data Statement in a concept, below the statement `after` or at the end, with a
/// `designs` link to each of `activities` (activity references); the answer's `id` names it.
fn create_data_statement(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = concept_edit(&context, parameters)?;
    let activities = list(parameters, "activities");
    for reference in &activities {
        let activity = qualified(reference, &edit.set.component)
            .filter(|activity| activity.id.is_some())
            .ok_or_else(|| LibError::new(format!("{reference} is no activity reference (story/Name#id)")))?;
        super::links::target_exists(&context, &edit.set, &activity)?;
    }
    let id = edit.new_id(&context, 'd')?;
    let after = text(parameters, "after");
    let new = add_statement_text(
        edit.require()?,
        &edit.set.component,
        &id,
        &text(parameters, "text"),
        Some(after.as_str()),
        &activities,
    )?;
    let mut out = edit.save(&context, new)?;
    out.insert("id".into(), Value::string(id));
    Ok(out)
}

/// `update#HempDataStatement`: a statement's text.
fn update_data_statement(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = concept_edit(&context, parameters)?;
    let body = text(parameters, "text");
    if body.trim().is_empty() {
        return Err(LibError::new("a statement has its text: delete it instead"));
    }
    let new = update_item_text(edit.require()?, &text(parameters, "statementId"), Some(&body), &[])?;
    edit.save(&context, new)
}

/// The field types Add to data model makes a field of (the entity definition's own, mr-entity-definition.xsd).
pub(crate) const FIELD_TYPES: &[&str] = &[
    "id",
    "id-long",
    "text-indicator",
    "text-short",
    "text-medium",
    "text-intermediate",
    "text-long",
    "text-very-long",
    "date-time",
    "time",
    "date",
    "number-integer",
    "number-float",
    "number-decimal",
    "number-rate",
    "currency-amount",
    "currency-precise",
    "binary-very-long",
];

/// Whether `name` is an identifier: a letter or `_` first, then letters, digits and `_`.
pub(crate) fn valid_identifier(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// Refuse an entity name that is not a package and a name of identifiers (`my.site.Pack`).
pub(crate) fn check_entity_name(full: &str) -> Result<(), LibError> {
    if full.contains('.') && full.split('.').all(valid_identifier) {
        Ok(())
    } else {
        Err(LibError::new(format!(
            "{full} is no entity name: its package and its name, letters, digits and _ (my.site.Pack)"
        )))
    }
}

/// Refuse a field type that is not one of [`FIELD_TYPES`]; empty is the default, text-medium.
pub(crate) fn check_field_type(field_type: &str) -> Result<(), LibError> {
    let field_type = field_type.trim();
    if field_type.is_empty() || FIELD_TYPES.contains(&field_type) {
        Ok(())
    } else {
        Err(LibError::new(format!(
            "{field_type} is no field type: {}",
            FIELD_TYPES.join(", ")
        )))
    }
}

/// The most entity files a scan of a component's `entity/` reads for an entity's definition.
const ENTITY_SCAN_LIMIT: usize = 500;

/// The file of the design's component (its path in the set's root) that defines the entity `full` (an `entity` or a
/// `view-entity`): the index's row when the index has it and its file is in the component (moved to the set's root
/// when that is a worktree of the row's), else a scan of the component's `entity/` files, bounded.
fn own_entity_file(context: &Context, set: &Set, full: &str) -> Option<String> {
    let in_component = |relative: &str| set.dir.is_empty() || relative.starts_with(&format!("{}/", set.dir));
    if moqui_devkit::index::is_built(&context.factory) {
        if let Ok(Some(row)) = moqui_devkit::index::describe(&context.factory, &format!("entity:{full}")) {
            if let Some((root, relative)) = crate::roots::locate(&context.roots, std::path::Path::new(&row.path)) {
                let same_root = root.id == set.root_id
                    || context
                        .root(&set.root_id)
                        .is_ok_and(|own| own.worktree_of.as_deref() == Some(root.id.as_str()));
                if same_root && in_component(&relative) {
                    return Some(relative);
                }
            }
            if set.indexed {
                return None;
            }
        }
    }
    let root = context.root(&set.root_id).ok()?;
    let dir = set.component_dir().join("entity");
    let mut stack = vec![dir];
    let mut read = 0;
    while let Some(at) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                stack.push(path);
                continue;
            }
            if !path.to_string_lossy().ends_with(".xml") {
                continue;
            }
            read += 1;
            if read > ENTITY_SCAN_LIMIT {
                return None;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let defines = outline_of(&text).is_ok_and(|outline| {
                outline.children.iter().any(|node| {
                    matches!(node.name.as_str(), "entity" | "view-entity")
                        && full_entity_name(node).as_deref() == Some(full)
                })
            });
            if defines {
                return crate::roots::locate(std::slice::from_ref(root), &path).map(|(_, relative)| relative);
            }
        }
    }
    None
}

/// Where the entity `full` is for Add to data model in the component of `set`, whose entities file is `file`
/// (`Place::Own` when that file defines it), and its fields when it is upstream.
fn place_of(context: &Context, file_text: Option<&str>, full: &str) -> Place {
    if let Some(text) = file_text {
        if outline_of(text).is_ok_and(|outline| {
            outline.children.iter().any(|node| {
                matches!(node.name.as_str(), "entity" | "view-entity")
                    && full_entity_name(node).as_deref() == Some(full)
            })
        }) {
            return Place::Own;
        }
    }
    match moqui_core::entity::info::definition_info(&context.facade, full) {
        Some(info) => Place::Upstream {
            fields: match info.get("allFieldNames") {
                Some(Value::List(names)) => names.iter().map(moqui_lib::object::to_plain_string).collect(),
                _ => Vec::new(),
            },
        },
        None => Place::Missing,
    }
}

/// The full name of the entity named `name` (full, or short when the model knows one of that name), as the model has
/// it, else as given.
fn full_name(context: &Context, name: &str) -> String {
    moqui_core::entity::info::definition_info(&context.facade, name)
        .and_then(|info| info.get("fullEntityName").map(moqui_lib::object::to_plain_string))
        .filter(|full| !full.is_empty())
        .unwrap_or_else(|| name.trim().to_string())
}

/// `add#HempDataModel`: Add to data model (§7.3): for the statement `statementId` of `concept`, the entity `entity` (a
/// new one by its full name, or one the model has) and the optional `field` (made with `fieldType`, text-medium when
/// none, when it is not there) made in the design's own component (its entities file by the entity modeler's rule, D17:
/// an upstream entity in an `extend-entity` there), and the statement's `implements` link with its tag, in one change
/// set. The answer adds `url`, the entity modeler on the entity, `target` (what the link names), `targetPath` and
/// `made`.
fn add_data_model(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = concept_edit(&context, parameters)?;
    let set = edit.set.clone();
    let statement_id = text(parameters, "statementId");
    live_item(&outline_of(edit.require()?)?, &statement_id)?;
    let asked = text(parameters, "entity");
    if asked.trim().is_empty() {
        return Err(LibError::new("pick or name the entity"));
    }
    let full = full_name(&context, &asked);
    check_entity_name(&full)?;
    let field = text(parameters, "field");
    let field_type = text(parameters, "fieldType");
    let field = Some(field.trim()).filter(|field| !field.is_empty());
    if let Some(field) = field {
        if !valid_identifier(field) {
            return Err(LibError::new(format!("{field} is no field name")));
        }
        check_field_type(&field_type)?;
    }
    let (_, short) = split_entity(&full)?;
    // the file that defines the entity in the design's component (any file of its entity/, a view entity too), else
    // the entities file the entity modeler writes an edit to (crate::site)
    let root = context.root(&set.root_id)?;
    let file = match own_entity_file(&context, &set, &full) {
        Some(relative) => crate::site::SiteFile {
            root_id: set.root_id.clone(),
            path: relative,
            component: set.component.clone(),
            exists: true,
        },
        None => {
            let class = crate::site::class_of(&set.component);
            crate::site::file_in(
                root,
                &set.dir,
                &set.component,
                "entity",
                &format!("{class}Entities.xml"),
                ".xml",
                Some(&format!("entity-name=\"{short}\"")),
            )
        }
    };
    let loaded = if file.exists {
        super::read_relative(&context, &file.root_id, &file.path)?
    } else {
        None
    };
    let place = place_of(&context, loaded.as_ref().map(|loaded| loaded.text.as_str()), &full);
    let in_component = file
        .path
        .strip_prefix(&format!("{}/", set.dir))
        .filter(|_| !set.dir.is_empty())
        .unwrap_or(&file.path);
    let location = format!("component://{}/{in_component}", set.component);
    let made = data_model_text(
        loaded.as_ref().map(|loaded| loaded.text.as_str()),
        &location,
        &full,
        field.map(|field| (field, field_type.as_str())),
        &place,
    )?;
    let hemp = Text {
        root_id: set.root_id.clone(),
        relative: set.relative(&edit.path),
        base: edit.loaded.as_ref().map(|loaded| loaded.hash.clone()),
        text: edit.require()?.to_string(),
    };
    let target = Text {
        root_id: file.root_id.clone(),
        relative: file.path.clone(),
        base: loaded.as_ref().map(|loaded| loaded.hash.clone()),
        text: made.text.clone(),
    };
    let design = built::Design {
        set: &set,
        path: edit.path.clone(),
        id: Some(statement_id.clone()),
    };
    let changes = built::plan(
        &hemp,
        &set.component,
        Some(&statement_id),
        "implements",
        &Built::Artifact(made.target.clone()),
        &target,
        None,
        &design.reference(),
    )?;
    let mut out = built::commit_or_none(&context, changes)?;
    out.insert(
        "url".into(),
        Value::string(format!(
            "/qapps/dev/TechnicalDesign/DataModel/Edit?artifact={}",
            urlencoding(&format!("entity:{full}"))
        )),
    );
    out.insert("target".into(), Value::string(&made.target));
    out.insert("targetPath".into(), Value::string(&file.path));
    out.insert("targetRootId".into(), Value::string(&file.root_id));
    out.insert("made".into(), Value::string(&made.made));
    Ok(out)
}

/// `value` for a url's query: the characters an artifact id has that a query does not take, escaped.
pub(crate) fn urlencoding(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b':' | b'/' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
#[path = "statements_tests.rs"]
mod tests;
