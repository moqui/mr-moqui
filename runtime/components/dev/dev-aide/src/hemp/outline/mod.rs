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

//! User Interface Design's Screen Outlines (plans/archive/Dev-HEMP.md §7.2, H20, H30): `outline/<Screen>.xml`, its
//! sections, their elements (label, link, button, form, table, field: what each shows, the interaction and the
//! response) and the elements' fields. Reading an outline and the list of a component's outlines are here; the
//! operations on its text are [`ops`] (each one edit of the file given the hash it was read at; a delete is
//! `delete#HempItem`'s tombstone, and the `designs`, `target` and `maps` links are `add#HempLink`'s, which the registry
//! validates); the hand-off to the screen builder, Create screen, Finish and Link element, which write a link and its
//! tag in one change set, are [`screen`]; the attached wireframes beside an outline (`outline/<Screen>.png`,
//! `<Screen>-2.svg`, H20) are [`images`]; and the Screen Flow Diagram, Mermaid made from the elements' `target` links
//! (H26), is [`flow`].

mod flow;
pub(crate) mod images;
mod ops;
mod screen;

use std::collections::{BTreeSet, HashSet};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::Reference;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::OutlineNode;
use serde_json::{json, Value as Json};

use self::images::images_in;
use self::screen::{screen_link, screen_parts, screen_place, ScreenLink, ScreenState};
use super::changed::{Changed, Now};
use super::changes::{self, FileChange};
use super::ids::new_id;
use super::read::{header, Catalog};
use super::{
    child_text, file_ref, find_set, names_in, outline_of, qualified, read_file, read_only_reason, read_relative,
    require_file, set_of, sets, valid_name, Loaded, Set,
};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_outlines), get_outlines)?;
    registry.service_function(moqui_core::service_location!(get_outline), get_outline)?;
    ops::register(registry)?;
    screen::register(registry)?;
    images::register(registry)?;
    flow::register(registry)
}
/// The kinds of an outline element (`mr-hemp.xsd`), as the book lists them (p. 48).
pub(crate) const ELEMENT_KINDS: &[&str] = &["label", "link", "button", "form", "table", "field"];

/// The path under `hemp/` of an outline from its name, a reference's path or a path (`Pack`, `outline/Pack`,
/// `outline/Pack.xml`).
///
/// # Errors
///
/// Returns an error when the name is no file name.
pub(crate) fn outline_path(name: &str) -> Result<String, LibError> {
    let name = name.trim();
    let name = name.strip_suffix(".xml").unwrap_or(name);
    let name = name.strip_prefix("outline/").unwrap_or(name);
    if !valid_name(name) {
        return Err(LibError::new(format!(
            "{name} is no outline name: letters, digits, - and _"
        )));
    }
    Ok(format!("outline/{name}.xml"))
}

/// Text for a placeholder's attribute: `${` would be read as an expression.
fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").replace("${", "{")
}

/// An outline's links of the type `name` from `node`, their targets in `attribute` as written.
fn links_of<'a>(node: &'a OutlineNode, name: &str, attribute: &str) -> Vec<&'a str> {
    node.children
        .iter()
        .filter(|link| link.name == "link" && link.attr("type").map(str::trim) == Some(name))
        .filter_map(|link| link.attr(attribute).map(str::trim))
        .collect()
}

/// What an outline holds, for the list and the Screen Flow: its title, live counts, the activities its live elements
/// design (with their component), its live elements' targets, and its screen link.
#[derive(Clone, Debug, Default)]
pub(crate) struct Summary {
    pub title: String,
    pub sections: usize,
    pub elements: usize,
    pub fields: usize,
    pub activities: BTreeSet<String>,
    /// Each element's label and the outline its response goes to, with its component.
    pub targets: Vec<(String, Reference)>,
    pub link: Option<ScreenLink>,
}

/// The [`Summary`] of an outline of `component`.
pub(crate) fn summarize(outline: &OutlineNode, component: &str) -> Summary {
    let mut summary = Summary {
        title: outline.attr("title").unwrap_or_default().to_string(),
        link: screen_link(outline),
        ..Summary::default()
    };
    let alive = |node: &&OutlineNode| node.attr("removed") != Some("true");
    for section in outline
        .children
        .iter()
        .filter(|node| node.name == "section")
        .filter(alive)
    {
        summary.sections += 1;
        for element in section
            .children
            .iter()
            .filter(|node| node.name == "element")
            .filter(alive)
        {
            summary.elements += 1;
            summary.fields += element
                .children
                .iter()
                .filter(|node| node.name == "field")
                .filter(alive)
                .count();
            for written_as in links_of(element, "designs", "ref") {
                if let Some(reference) = qualified(written_as, component) {
                    summary.activities.insert(reference.to_string());
                }
            }
            for written_as in links_of(element, "target", "ref") {
                if let Some(reference) = qualified(written_as, component) {
                    summary
                        .targets
                        .push((element.attr("label").unwrap_or_default().to_string(), reference));
                }
            }
        }
    }
    summary
}

/// The file of `path` in `component` (a screen's `screen/MySite/Pack.xml`): its root and its path there, looked for in
/// `of`'s root first.
fn component_file(context: &Context, of: &Set, component: &str, path: &str) -> Option<(String, String)> {
    let set = find_set(context, component, &of.root_id)
        .or_else(|_| find_set(context, component, ""))
        .ok()?;
    let relative = if set.dir.is_empty() {
        path.to_string()
    } else {
        format!("{}/{path}", set.dir)
    };
    Some((set.root_id, relative))
}

/// Where the screen `artifact` is (its root and path there) and whether its file is there.
fn screen_file(context: &Context, of: &Set, artifact: &str) -> Option<(String, String, bool)> {
    let (component, path) = screen_place(artifact)?;
    let (root_id, relative) = component_file(context, of, component, path)?;
    let exists = context
        .root(&root_id)
        .and_then(|root| context.resolve(root, &relative))
        .is_ok_and(|resolved| resolved.path.is_file());
    Some((root_id, relative, exists))
}

/// The screen builder's url of a file.
fn builder_url(root_id: &str, relative: &str) -> String {
    format!(
        "/qapps/dev/Implementation/Screens/Design?rootId={}&path={}",
        super::query_value(root_id),
        super::query_value(relative)
    )
}

/// The outline of the parameters' `outline` in the set of `component` and `rootId`, read and checked against `hash`.
fn edit_of(context: &Context, parameters: &Parameters) -> Result<(Set, String, Loaded), LibError> {
    let set = set_of(context, parameters)?;
    let path = outline_path(&text(parameters, "outline"))?;
    let loaded = require_file(context, &set, &path)?;
    super::check_hash(
        parameters,
        "hash",
        &loaded,
        &format!("{}:{}", set.component, file_ref(&path)),
    )?;
    if outline_of(&loaded.text)?.name != "screen-outline" {
        return Err(LibError::new(format!("{} is no screen outline", file_ref(&path))));
    }
    Ok((set, path, loaded))
}

/// The answer of an edit of the outline: nothing written when the text did not change.
fn save(context: &Context, set: &Set, path: &str, loaded: &Loaded, new: String) -> Result<Parameters, LibError> {
    if new == loaded.text {
        let mut out = Parameters::new();
        out.insert("saved".into(), Value::List(Vec::new()));
        out.insert("problems".into(), Value::List(Vec::new()));
        return Ok(out);
    }
    changes::commit(
        context,
        vec![FileChange::update(&set.root_id, &set.relative(path), &loaded.hash, new)],
    )
}

/// A new id of the letter `prefix`, free in the outline.
fn fresh_id(context: &Context, set: &Set, path: &str, text: &str, prefix: char) -> Result<String, LibError> {
    new_id(prefix, &super::taken_ids(context, set, path, &outline_of(text)?))
}

/// An optional text parameter: `Some` when it was given.
fn opt(parameters: &Parameters, name: &str) -> Option<String> {
    super::given(parameters, name).then(|| text(parameters, name))
}

/// A parameter given but empty as `None`.
fn nonempty(parameters: &Parameters, name: &str) -> Option<String> {
    Some(text(parameters, name).trim().to_string()).filter(|value| !value.is_empty())
}

/// The answer of a write with the new item's `id`.
fn with_id(mut out: Parameters, id: &str) -> Parameters {
    out.insert("id".into(), Value::string(id));
    out
}

/// The name of an outline from its path (`outline/Pack.xml` is `Pack`).
fn name_of(path: &str) -> &str {
    file_ref(path).strip_prefix("outline/").unwrap_or(path)
}

/// The components a screen may be made in: those of every set the user may write, each with its root.
fn writable_targets(context: &Context) -> Vec<Json> {
    let mut seen = HashSet::new();
    sets(context)
        .into_iter()
        .filter(|set| read_only_reason(context, set).is_none())
        .filter(|set| seen.insert((set.component.clone(), set.root_id.clone())))
        .map(|set| {
            let value = if set.indexed {
                set.component.clone()
            } else {
                format!("{}@{}", set.component, set.root_id)
            };
            json!({"value": value, "label": if set.site { format!("{} (site)", set.component) } else { value.clone() },
                "component": set.component, "rootId": set.root_id})
        })
        .collect()
}

// hemp: dev-aide:outline/Outlines
/// `get#HempOutlines`: the Screen Outlines of a component (§7.2), each with its title, its live counts, the activities
/// its elements design (and how many of those links are changed since), its screen and the state of it (none,
/// prototype, finished, missing: a link to a screen that is not there) with the screen builder's url, and its attached
/// images.
fn get_outlines(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let now = Now::default();
    let dir = set.hemp_dir().join("outline");
    let rows: Vec<Json> = names_in(&set, "outline")
        .iter()
        .map(|name| {
            let path = format!("outline/{name}.xml");
            let reference = format!("{}:outline/{name}", set.component);
            let outline = read_file(&context, &set, &path)
                .ok()
                .flatten()
                .and_then(|loaded| outline_of(&loaded.text).ok())
                .filter(|outline| outline.name == "screen-outline");
            let Some(outline) = outline else {
                return json!({"name": name, "reference": reference, "title": name, "error": "it does not read",
                    "screenState": "none", "screenStateText": "", "images": []});
            };
            let summary = summarize(&outline, &set.component);
            let place = summary
                .link
                .as_ref()
                .and_then(|link| screen_file(&context, &set, &link.artifact));
            let state = ScreenState::of(summary.link.as_ref(), place.as_ref().is_some_and(|place| place.2));
            json!({
                "name": name, "reference": reference, "title": summary.title, "sections": summary.sections,
                "elements": summary.elements, "fields": summary.fields, "activities": summary.activities.len(),
                "targets": summary.targets.len(), "screenState": state.key(), "screenStateText": state.text(),
                "screenArtifact": summary.link.as_ref().map(|link| link.artifact.clone()).unwrap_or_default(),
                "builderUrl": place.as_ref().filter(|place| place.2).map(|place| builder_url(&place.0, &place.1))
                    .unwrap_or_default(),
                "images": images_in(&dir, name),
                "changed": Changed::of(&now, &catalog, &outline, &set.component).all(),
            })
        })
        .collect();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("path".into(), Value::string(set.relative("outline/")));
    out.insert("outlines".into(), json_value(&rows));
    Ok(out)
}

/// `get#HempOutline`: one outline (§7.2): its title, description, file and hash; its screen with its state and the
/// screen builder's url, and the screen's forms and transitions an element may be linked to; its sections, its
/// elements with their links (the activities they design with their sentences, the outlines their responses go to, the
/// form or transition made for them) and its fields with the entity fields they map to (the Data Mapping), each with
/// its tombstone; its attached images; the component's other outlines (an element's target) and the components a
/// screen may be made in.
fn get_outline(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let path = outline_path(&text(parameters, "outline"))?;
    let name = name_of(&path).to_string();
    let loaded = require_file(&context, &set, &path)?;
    let outline = outline_of(&loaded.text)?;
    if outline.name != "screen-outline" {
        return Err(LibError::new(format!("{} is no screen outline", file_ref(&path))));
    }
    let catalog = Catalog::new(&context, &set);
    let reference = format!("{}:outline/{name}", set.component);
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("name".into(), Value::string(&name));
    out.insert("reference".into(), Value::string(&reference));
    out.insert("title".into(), Value::string(outline.attr("title").unwrap_or_default()));
    out.insert("description".into(), Value::string(child_text(&outline, "description")));
    out.insert("path".into(), Value::string(set.relative(&path)));
    out.insert("hash".into(), Value::string(&loaded.hash));
    // its own links: the screen, and any code file
    let link_rows: Vec<Json> = outline
        .children
        .iter()
        .filter(|link| link.name == "link")
        .map(|link| {
            let target = ["artifact", "ref", "file"]
                .iter()
                .find_map(|attribute| link.attr(attribute))
                .unwrap_or_default();
            json!({"type": link.attr("type").unwrap_or_default(), "target": target})
        })
        .collect();
    out.insert("links".into(), json_value(&link_rows));
    let link = screen_link(&outline);
    let place = link
        .as_ref()
        .and_then(|link| screen_file(&context, &set, &link.artifact));
    let exists = place.as_ref().is_some_and(|place| place.2);
    let state = ScreenState::of(link.as_ref(), exists);
    let mut parts = Vec::new();
    if let (Some(link), Some((root_id, relative, true))) = (&link, &place) {
        if let Ok(Some(screen)) = read_relative(&context, root_id, relative) {
            let location = link.artifact.split_once(':').map_or("", |(_, location)| location);
            parts = screen_parts(&screen.text, location)
                .unwrap_or_default()
                .into_iter()
                .map(|(value, label)| json!({"value": value, "label": label}))
                .collect();
            out.insert("screenHash".into(), Value::string(&screen.hash));
        }
    }
    out.insert(
        "screen".into(),
        json_value(&json!({
            "state": state.key(), "stateText": state.text(),
            "linkType": link.as_ref().map(|link| link.kind).unwrap_or_default(),
            "artifact": link.as_ref().map(|link| link.artifact.clone()).unwrap_or_default(),
            "rootId": place.as_ref().map(|place| place.0.clone()).unwrap_or_default(),
            "path": place.as_ref().map(|place| place.1.clone()).unwrap_or_default(),
            "builderUrl": place.as_ref().filter(|place| place.2).map(|place| builder_url(&place.0, &place.1))
                .unwrap_or_default(),
        })),
    );
    out.insert("screenParts".into(), json_value(&parts));
    let changed = Changed::of(&Now::default(), &catalog, &outline, &set.component);
    out.insert(
        "changed".into(),
        Value::I64(i64::try_from(changed.all()).unwrap_or_default()),
    );
    let mut sections = Vec::new();
    let mut elements = Vec::new();
    let mut fields = Vec::new();
    let summary_of = |written_as: &str| -> (String, String) {
        match qualified(written_as, &set.component) {
            Some(reference) => {
                let summary = catalog.summary(&reference);
                (reference.to_string(), summary)
            }
            None => (written_as.to_string(), String::new()),
        }
    };
    for section in outline.children.iter().filter(|node| node.name == "section") {
        let section_id = section.attr("id").unwrap_or_default();
        let section_title = section.attr("title").unwrap_or_default();
        let section_removed = section.attr("removed") == Some("true");
        let mut count = 0;
        for element in section.children.iter().filter(|node| node.name == "element") {
            let element_id = element.attr("id").unwrap_or_default();
            let removed = section_removed || element.attr("removed") == Some("true");
            if element.attr("removed") != Some("true") {
                count += 1;
            }
            let designs: Vec<Json> = links_of(element, "designs", "ref")
                .into_iter()
                .map(|written_as| {
                    let (reference, summary) = summary_of(written_as);
                    json!({"written": written_as, "reference": reference, "summary": summary})
                })
                .collect();
            let targets: Vec<Json> = links_of(element, "target", "ref")
                .into_iter()
                .map(|written_as| {
                    let (reference, summary) = summary_of(written_as);
                    json!({"written": written_as, "reference": reference, "title": summary})
                })
                .collect();
            let label = element.attr("label").unwrap_or_default();
            let mut field_count = 0;
            for field in element.children.iter().filter(|node| node.name == "field") {
                if field.attr("removed") != Some("true") {
                    field_count += 1;
                }
                let field_id = field.attr("id").unwrap_or_default();
                fields.push(json!({
                    "id": field_id, "reference": format!("{reference}#{field_id}"), "elementId": element_id,
                    "elementLabel": label, "label": field.attr("label").unwrap_or_default(),
                    "description": child_text(field, "description"),
                    "removed": removed || field.attr("removed") == Some("true"),
                    "maps": links_of(field, "maps", "artifact"),
                }));
            }
            elements.push(json!({
                "id": element_id, "reference": format!("{reference}#{element_id}"), "sectionId": section_id,
                "sectionTitle": section_title, "kind": element.attr("kind").unwrap_or("label"), "label": label,
                "shows": child_text(element, "shows"), "interaction": child_text(element, "interaction"),
                "response": child_text(element, "response"), "removed": removed,
                "designs": designs, "targets": targets, "implements": links_of(element, "implements", "artifact"),
                "fieldCount": field_count, "changed": if removed { 0 } else { changed.item(element_id) },
            }));
        }
        sections.push(json!({
            "id": section_id, "reference": format!("{reference}#{section_id}"), "title": section_title,
            "description": child_text(section, "description"), "removed": section_removed, "elementCount": count,
        }));
    }
    out.insert("sections".into(), json_value(&sections));
    out.insert("elements".into(), json_value(&elements));
    out.insert("fields".into(), json_value(&fields));
    let dir = set.hemp_dir().join("outline");
    let images: Vec<Json> = images_in(&dir, &name)
        .into_iter()
        .map(|image| json!({"name": image, "path": set.relative(&format!("outline/{image}"))}))
        .collect();
    out.insert("images".into(), json_value(&images));
    let others: Vec<Json> = names_in(&set, "outline")
        .into_iter()
        .map(|other| {
            let other_path = format!("outline/{other}.xml");
            json!({"value": format!("outline/{other}"), "label": catalog.title(&set.component, &other_path)})
        })
        .collect();
    out.insert("outlines".into(), json_value(&others));
    out.insert("targetComponents".into(), json_value(&writable_targets(&context)));
    // the gallery's archetypes Create screen offers, as create#Subscreen takes them
    out.insert("archetypes".into(), json_value(&crate::screens::ARCHETYPES));
    Ok(out)
}

#[cfg(test)]
mod test_support;
