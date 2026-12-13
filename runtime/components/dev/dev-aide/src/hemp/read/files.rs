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

//! The read views of a set's single files and experience stories (plans/Dev-HEMP.md §5): the actors with the activities
//! that name each, the requirement statements and ideas, the business case and an activity's objectives, and the
//! experience stories; each answers its file's hash, which a write gives back.

use super::*;

// hemp: dev-aide:outline/Actors dev-aide:outline/Statements dev-aide:outline/BusinessCase dev-aide:outline/Experience
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_actors), get_actors)?;
    registry.service_function(moqui_core::service_location!(get_requirements), get_requirements)?;
    registry.service_function(moqui_core::service_location!(get_business_case), get_business_case)?;
    registry.service_function(
        moqui_core::service_location!(get_activity_objectives),
        get_activity_objectives,
    )?;
    registry.service_function(moqui_core::service_location!(get_experience), get_experience)
}

/// The activities of every story in scope that name the actor `id` of `component`: a token `id` in that component's
/// stories, `component:id` in another's. Each as reference, story, story title, id and sentence.
pub(crate) fn activities_naming(catalog: &Catalog<'_>, component: &str, id: &str) -> Vec<Json> {
    let mut found = Vec::new();
    for set in &catalog.sets {
        for path in catalog.stories(&set.component) {
            for row in catalog.rows(&set.component, &path) {
                if row.kind != "activity" || row.removed {
                    continue;
                }
                let names = row.actors.split_whitespace().any(|token| {
                    let (owner, name) = token.split_once(':').unwrap_or((&set.component, token));
                    owner == component && hemp::actor_id(name) == id
                });
                if names {
                    let story = crate::hemp::file_ref(&path);
                    found.push(json!({
                        "reference": format!("{}:{story}#{}", set.component, row.id),
                        "component": set.component, "story": story,
                        "storyTitle": catalog.title(&set.component, &path), "id": row.id, "sentence": row.text,
                    }));
                }
            }
        }
    }
    found
}

/// `get#HempActors`: the Actor Definitions of a component (the glossary, §5): each actor's id, name, nature,
/// description, tombstone and earlier ids, and the activities of every story in scope that name it.
fn get_actors(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let show_removed = flag(parameters, "showRemoved");
    let rows: Vec<Json> = catalog
        .outline(&set.component, "actors.xml")
        .map(|outline| actors_of(&outline))
        .unwrap_or_default()
        .into_iter()
        .filter(|actor| show_removed || !actor.removed)
        .map(
            |crate::hemp::read::ActorDef {
                 id,
                 name,
                 nature,
                 description,
                 removed,
                 was,
             }| {
                let activities = activities_naming(&catalog, &set.component, &id);
                json!({
                    "id": id, "name": name, "nature": nature, "description": description, "removed": removed,
                    "was": was, "reference": format!("{}:actors#{id}", set.component),
                    "activityCount": activities.len(), "activities": activities,
                })
            },
        )
        .collect();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    file_parts(&context, &set, "actors.xml", &mut out);
    out.insert("actors".into(), json_value(&rows));
    Ok(out)
}

/// `get#HempRequirements`: the Requirement Statements and Ideas to Incorporate of a component, in file order: id, kind
/// (`requirement` or `idea`), text, an idea's status, tombstone, and the links with their activities' sentences.
fn get_requirements(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let show_removed = flag(parameters, "showRemoved");
    let rows: Vec<Json> = catalog
        .outline(&set.component, "requirements.xml")
        .map(|outline| {
            outline
                .children
                .iter()
                .filter(|node| matches!(node.name.as_str(), "requirement" | "idea"))
                .filter(|node| show_removed || node.attr("removed") != Some("true"))
                .map(|node| {
                    let id = node.attr("id").unwrap_or_default();
                    json!({
                        "id": id, "kind": node.name, "text": child_text(node, "text"),
                        "status": if node.name == "idea" { node.attr("status").unwrap_or("open") } else { "" },
                        "removed": node.attr("removed") == Some("true"),
                        "was": node.attr("was").unwrap_or_default(),
                        "reference": format!("{}:requirements#{id}", set.component),
                        "links": link_rows(&catalog, node, &set.component),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    file_parts(&context, &set, "requirements.xml", &mut out);
    out.insert("requirements".into(), json_value(&rows));
    Ok(out)
}

/// The objectives under `node` in file order, each with its depth and its parent's id.
fn objective_rows<'n>(
    node: &'n OutlineNode,
    depth: usize,
    parent: &str,
    into: &mut Vec<(&'n OutlineNode, usize, String)>,
) {
    for objective in node.children.iter().filter(|child| child.name == "objective") {
        into.push((objective, depth, parent.to_string()));
        objective_rows(objective, depth + 1, objective.attr("id").unwrap_or_default(), into);
    }
}

/// `get#HempBusinessCase`: the Business Case of a component (§5): its title and description, the narrative sections,
/// and the objectives, general ones with the detailed ones under them, each with its priority, tombstone, depth,
/// parent and the activities it links to with their sentences.
fn get_business_case(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let show_removed = flag(parameters, "showRemoved");
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    file_parts(&context, &set, "business-case.xml", &mut out);
    let outline = catalog.outline(&set.component, "business-case.xml");
    out.insert("exists".into(), Value::Bool(outline.is_some()));
    let Some(outline) = outline else {
        out.insert("narratives".into(), Value::List(Vec::new()));
        out.insert("objectives".into(), Value::List(Vec::new()));
        return Ok(out);
    };
    out.insert("title".into(), Value::string(outline.attr("title").unwrap_or_default()));
    out.insert("description".into(), Value::string(child_text(&outline, "description")));
    let narratives: Vec<Json> = outline
        .children
        .iter()
        .filter(|node| node.name == "narrative")
        .map(|node| json!({"title": node.attr("title").unwrap_or_default(), "text": node.text.clone().unwrap_or_default()}))
        .collect();
    let mut found = Vec::new();
    objective_rows(&outline, 0, "", &mut found);
    let objectives: Vec<Json> = found
        .into_iter()
        .filter(|(node, ..)| show_removed || node.attr("removed") != Some("true"))
        .map(|(node, depth, parent)| {
            let id = node.attr("id").unwrap_or_default();
            json!({
                "id": id, "text": child_text(node, "text"), "priority": node.attr("priority").unwrap_or_default(),
                "removed": node.attr("removed") == Some("true"), "was": node.attr("was").unwrap_or_default(),
                "depth": depth, "parentId": parent, "reference": format!("{}:business-case#{id}", set.component),
                "links": link_rows(&catalog, node, &set.component),
            })
        })
        .collect();
    out.insert("narratives".into(), json_value(&narratives));
    out.insert("objectives".into(), json_value(&objectives));
    Ok(out)
}

/// `get#HempActivityObjectives`: the Objectives of an activity dialog (§5): every live objective of the component's
/// business case, with its depth and priority and whether it links to the activity `activity`.
fn get_activity_objectives(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let activity = qualified(&text(parameters, "activity"), &set.component)
        .filter(|activity| activity.id.is_some())
        .ok_or_else(|| LibError::new("name the activity by its reference (story/Name#id)"))?;
    let catalog = Catalog::new(&context, &set);
    let outline = catalog.outline(&set.component, "business-case.xml");
    let mut found = Vec::new();
    if let Some(outline) = &outline {
        objective_rows(outline, 0, "", &mut found);
    }
    let rows: Vec<Json> = found
        .into_iter()
        .filter(|(node, ..)| node.attr("removed") != Some("true"))
        .map(|(node, depth, parent)| {
            let linked = node.children.iter().any(|link| {
                link.name == "link"
                    && link.attr("type") == Some("objective")
                    && link
                        .attr("ref")
                        .and_then(|value| qualified(value, &set.component))
                        .as_ref()
                        == Some(&activity)
            });
            json!({
                "id": node.attr("id").unwrap_or_default(), "text": child_text(node, "text"),
                "priority": node.attr("priority").unwrap_or_default(), "depth": depth, "parentId": parent,
                "linked": linked,
            })
        })
        .collect();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    file_parts(&context, &set, "business-case.xml", &mut out);
    out.insert("activity".into(), Value::string(activity.to_string()));
    out.insert(
        "activityText".into(),
        Value::string(catalog.activity_text(&activity).unwrap_or_default()),
    );
    out.insert(
        "linkedIds".into(),
        json_value(
            &rows
                .iter()
                .filter(|row| row["linked"] == json!(true))
                .map(|row| row["id"].clone())
                .collect::<Vec<_>>(),
        ),
    );
    out.insert("objectives".into(), json_value(&rows));
    Ok(out)
}

/// `get#HempExperience`: the Experience Stories of a component, one per actor (`stories`: actor, title, paragraph
/// count); with `actor`, that story's paragraphs too (id, text, tombstone, links).
fn get_experience(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let stories: Vec<Json> = crate::hemp::names_in(&set, "experience")
        .into_iter()
        .map(|name| {
            let path = format!("experience/{name}.xml");
            let outline = catalog.outline(&set.component, &path);
            let actor = outline
                .as_ref()
                .and_then(|outline| outline.attr("actor").map(str::to_string))
                .unwrap_or_else(|| name.clone());
            json!({
                "name": name, "actor": actor, "actorName": catalog.actor_name(&set.component, &actor),
                "hash": hash_of(&context, &set, &path), "path": set.relative(&path),
                "title": outline.as_ref().and_then(|o| o.attr("title").map(str::to_string)).unwrap_or_default(),
                "paragraphCount": outline.as_ref().map_or(0, |o| o.children.iter()
                    .filter(|p| p.name == "paragraph" && p.attr("removed") != Some("true")).count()),
            })
        })
        .collect();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("stories".into(), json_value(&stories));
    let actor = text(parameters, "actor");
    if !actor.is_empty() {
        let path = format!("experience/{actor}.xml");
        let outline = catalog
            .outline(&set.component, &path)
            .ok_or_else(|| LibError::new(format!("{}:experience/{actor} is not there", set.component)))?;
        let show_removed = flag(parameters, "showRemoved");
        let paragraphs: Vec<Json> = outline
            .children
            .iter()
            .filter(|node| node.name == "paragraph")
            .filter(|node| show_removed || node.attr("removed") != Some("true"))
            .map(|node| {
                let id = node.attr("id").unwrap_or_default();
                json!({
                    "id": id, "text": child_text(node, "text"), "removed": node.attr("removed") == Some("true"),
                    "reference": format!("{}:experience/{actor}#{id}", set.component),
                    "links": link_rows(&catalog, node, &set.component),
                })
            })
            .collect();
        out.insert("actor".into(), Value::string(&actor));
        out.insert("title".into(), Value::string(outline.attr("title").unwrap_or_default()));
        out.insert("path".into(), Value::string(set.relative(&path)));
        out.insert("hash".into(), Value::string(hash_of(&context, &set, &path)));
        out.insert("paragraphs".into(), json_value(&paragraphs));
    }
    Ok(out)
}
