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

//! Process Outlines and System Interfaces (plans/archive/Dev-HEMP.md §7.4, §3.3): an automated process's trigger (a
//! time, a user's action, a data change) and its steps in pseudo code (`process/<Name>.xml`, steps `t` and four
//! characters), and the format, transport and fields of one system-to-system interaction (`interface/<Name>.xml`,
//! fields `f` and four characters, each field's `maps` link to the entity field it carries: the Data Mapping). Each
//! file names the activities it designs (`designs`, under its root) and what it became once built (`implements`, with
//! its tag: [`super::built`]): a process outline a service or an ECA rule with an `id` (a process a job runs names the
//! job's service, since a job is a row and no file defines it), an interface a service or a REST path.
//!
//! The two kinds are one set of operations over a [`Kind`]: the file made with its title, its head fields set in the
//! schema's order, an item added below another or at the end, edited, and moved up or down. A delete is
//! `delete#HempItem`'s tombstone, a `designs` or `maps` link `add#HempLink`, a built-for link `link#HempBuilt`.

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::Reference;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{Locator, Op, OutlineNode, Position};
use serde_json::{json, Value as Json};

use super::changed::{Changed, Now};
use super::changes::{self, FileChange};
use super::items::{add_item, live_item, new_file_text, opt, set_attribute, Edit};
use super::place::text::{put, Spot, Unit};
use super::read::{header, item_text, Catalog};
use super::statements::file_path;
use super::{apply, attr, child, child_text, esc, outline_of, qualified, set_of, Set};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(
        moqui_core::service_location!(get_process_outlines),
        get_process_outlines,
    )?;
    registry.service_function(
        moqui_core::service_location!(create_process_outline),
        create_process_outline,
    )?;
    registry.service_function(
        moqui_core::service_location!(update_process_outline),
        update_process_outline,
    )?;
    registry.service_function(moqui_core::service_location!(create_process_step), create_process_step)?;
    registry.service_function(moqui_core::service_location!(update_process_step), update_process_step)?;
    registry.service_function(moqui_core::service_location!(move_process_step), move_process_step)?;
    registry.service_function(
        moqui_core::service_location!(get_system_interfaces),
        get_system_interfaces,
    )?;
    registry.service_function(
        moqui_core::service_location!(create_system_interface),
        create_system_interface,
    )?;
    registry.service_function(
        moqui_core::service_location!(update_system_interface),
        update_system_interface,
    )?;
    registry.service_function(
        moqui_core::service_location!(create_interface_field),
        create_interface_field,
    )?;
    registry.service_function(
        moqui_core::service_location!(update_interface_field),
        update_interface_field,
    )?;
    registry.service_function(
        moqui_core::service_location!(move_interface_field),
        move_interface_field,
    )
}

// ---------------------------------------------------------------------------------------------------------------------
// The two kinds.

/// A kind of technical design file with a head and a list of items.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Kind {
    /// Its directory under `hemp/`.
    pub dir: &'static str,
    /// Its root element.
    pub root: &'static str,
    /// What it is called in a message.
    pub what: &'static str,
    /// The parameter naming a file of it.
    pub param: &'static str,
    /// The head's elements, each a text (a process's trigger; an interface's format and transport).
    pub heads: &'static [&'static str],
    /// Its items' element and id letter, and the parameter naming one.
    pub item: &'static str,
    pub prefix: char,
    pub item_param: &'static str,
    /// The root's children in the schema's order.
    pub order: &'static [&'static str],
}

/// A Process Outline.
pub(crate) const PROCESS: Kind = Kind {
    dir: "process",
    root: "process-outline",
    what: "process outline",
    param: "outline",
    heads: &["trigger"],
    item: "step",
    prefix: 't',
    item_param: "stepId",
    order: &["description", "link", "trigger", "step"],
};

/// A System Interface.
pub(crate) const INTERFACE: Kind = Kind {
    dir: "interface",
    root: "system-interface",
    what: "system interface",
    param: "interface",
    heads: &["format", "transport"],
    item: "field",
    prefix: 'f',
    item_param: "fieldId",
    order: &["description", "link", "format", "transport", "field"],
};

// ---------------------------------------------------------------------------------------------------------------------
// The texts.

/// `text`, a file of `kind`, with its root's child `name` (a head or the description) set to `value`: its text set,
/// added where the schema orders it (after the last child that comes before it), or removed for an empty value.
///
/// # Errors
///
/// Returns an error when the text does not parse or `name` is no head of the kind.
pub(crate) fn set_head_text(kind: &Kind, text: &str, name: &str, value: &str) -> Result<String, LibError> {
    let rank = kind
        .order
        .iter()
        .position(|other| *other == name)
        .ok_or_else(|| LibError::new(format!("a {} has no {name}", kind.what)))?;
    let outline = outline_of(text)?;
    let value = value.trim();
    let op = match (child(&outline, name), value.is_empty()) {
        (Some(element), true) => Op::Remove {
            at: Locator::Path(element.path.clone()),
        },
        (None, true) => return Ok(text.to_string()),
        (Some(element), false) => Op::SetText {
            at: Locator::Path(element.path.clone()),
            text: value.to_string(),
        },
        (None, false) => {
            let xml = format!("<{name}>{}</{name}>", esc(value));
            let before = outline.children.iter().rposition(|node| {
                kind.order
                    .iter()
                    .position(|other| *other == node.name)
                    .is_some_and(|other| other < rank)
            });
            match before {
                Some(at) => Op::Insert {
                    at: Locator::Path(outline.children[at].path.clone()),
                    position: Position::After,
                    xml,
                },
                None => Op::Insert {
                    at: Locator::Path(Vec::new()),
                    position: Position::First,
                    xml,
                },
            }
        }
    };
    apply(text, &[op])
}

/// A new file of `kind`: its title, its description and its heads (each name and value, those empty left out), and a
/// `designs` link to each of `activities` (as written in the file).
///
/// # Errors
///
/// Returns an error when the title is empty.
pub(crate) fn new_text(
    kind: &Kind,
    title: &str,
    description: &str,
    heads: &[(&str, &str)],
    activities: &[String],
) -> Result<String, LibError> {
    if title.trim().is_empty() {
        return Err(LibError::new(format!("a {} has a title", kind.what)));
    }
    let mut text = new_file_text(kind.root, &[("title", title.trim())]);
    text = set_head_text(kind, &text, "description", description)?;
    for (name, value) in heads {
        text = set_head_text(kind, &text, name, value)?;
    }
    for reference in activities {
        text = super::links::add_link_text(
            &text,
            "",
            None,
            "designs",
            &super::links::LinkTarget::Ref(reference.clone()),
        )?;
    }
    Ok(text)
}

/// An item's XML: a process step's text, or an interface field's label and description.
fn item_xml(kind: &Kind, id: &str, body: &str, label: &str) -> String {
    if kind.item == "field" {
        let mut xml = format!("<field id=\"{}\"", attr(id));
        if !label.trim().is_empty() {
            xml.push_str(&format!(" label=\"{}\"", attr(label.trim())));
        }
        if body.trim().is_empty() {
            xml.push_str("/>");
        } else {
            xml.push_str(&format!("><description>{}</description></field>", esc(body.trim())));
        }
        xml
    } else {
        format!("<step id=\"{}\"><text>{}</text></step>", attr(id), esc(body.trim()))
    }
}

/// `text`, a file of `kind`, with a new item `id` below the item `after` (else at the end): a step of `body`, or a
/// field labelled `label` with `body` as its description.
///
/// # Errors
///
/// Returns an error when a step has no text or a field no label, or `after` is not there.
pub(crate) fn add_item_text(
    kind: &Kind,
    text: &str,
    id: &str,
    body: &str,
    label: &str,
    after: Option<&str>,
) -> Result<String, LibError> {
    if kind.item == "field" && label.trim().is_empty() {
        return Err(LibError::new("a field has a label"));
    }
    if kind.item == "step" && body.trim().is_empty() {
        return Err(LibError::new("write the step, in pseudo code"));
    }
    add_item(
        Some(text),
        kind.root,
        &[],
        None,
        after.filter(|after| !after.is_empty()),
        &item_xml(kind, id, body, label),
    )
}

/// `text` with the item `id` changed by what is given: a step's text, a field's label and description.
///
/// # Errors
///
/// Returns an error when the item is not there or is removed, or a step's text or a field's label is given empty.
pub(crate) fn update_item_text(
    kind: &Kind,
    text: &str,
    id: &str,
    body: Option<&str>,
    label: Option<&str>,
) -> Result<String, LibError> {
    let mut current = text.to_string();
    if kind.item == "field" {
        if let Some(label) = label {
            if label.trim().is_empty() {
                return Err(LibError::new("a field has a label"));
            }
            let path = live_item(&outline_of(&current)?, id)?.path.clone();
            current = set_attribute(&current, &path, "label", label)?;
        }
        if let Some(body) = body {
            let path = live_item(&outline_of(&current)?, id)?.path.clone();
            current = super::items::set_child_text(&current, &path, "description", body, true)?;
        }
        return Ok(current);
    }
    if let Some(body) = body {
        if body.trim().is_empty() {
            return Err(LibError::new("a step has its text: delete it instead"));
        }
        live_item(&outline_of(&current)?, id)?;
        current = super::items::update_item_text(&current, id, Some(body), &[])?;
    }
    Ok(current)
}

/// `text` with the item `id` one place up or down among the live and removed items of its kind; unchanged at an end.
///
/// # Errors
///
/// Returns an error when the item is not there or `direction` is neither up nor down.
pub(crate) fn move_item_text(kind: &Kind, text: &str, id: &str, direction: &str) -> Result<String, LibError> {
    let up = match direction {
        "up" => true,
        "down" => false,
        other => return Err(LibError::new(format!("{other} is no direction: up or down"))),
    };
    let outline = outline_of(text)?;
    let items: Vec<&OutlineNode> = outline.children.iter().filter(|node| node.name == kind.item).collect();
    let at = items
        .iter()
        .position(|node| node.attr("id") == Some(id))
        .ok_or_else(|| LibError::new(format!("there is no {} {id} in the file", kind.item)))?;
    let other = if up { at.checked_sub(1) } else { Some(at + 1) };
    let Some(other) = other.and_then(|other| items.get(other)) else {
        return Ok(text.to_string());
    };
    let to = other.path.clone();
    put(
        text,
        &Unit {
            parent: Vec::new(),
            run: items[at].path.clone(),
        },
        &if up { Spot::Before(to) } else { Spot::After(to) },
    )
}

// ---------------------------------------------------------------------------------------------------------------------
// Reading.

/// The links of `node` of the type `name`, each its target as written, a `ref` with its component.
fn links_of(node: &OutlineNode, name: &str, component: &str) -> Vec<String> {
    node.children
        .iter()
        .filter(|link| link.name == "link" && link.attr("type") == Some(name))
        .filter_map(|link| {
            link.attr("ref")
                .map(|value| qualified(value, component).map_or_else(|| value.to_string(), |r| r.to_string()))
                .or_else(|| link.attr("artifact").map(str::to_string))
                .or_else(|| link.attr("file").map(str::to_string))
        })
        .collect()
}

/// The activities `references` name, each with its sentence.
fn activities(catalog: &Catalog<'_>, references: &[String]) -> Vec<Json> {
    references
        .iter()
        .map(|reference| {
            json!({
                "reference": reference,
                "sentence": Reference::parse(reference)
                    .and_then(|r| catalog.activity_text(&r))
                    .unwrap_or_else(|| "not there".to_string()),
            })
        })
        .collect()
}

/// A file of `kind` as a row of a list: its name, title, heads, item count, activities (and how many of those links are
/// changed since) and built-for links.
fn file_row(kind: &Kind, catalog: &Catalog<'_>, set: &Set, name: &str, outline: &OutlineNode, hash: &str) -> Json {
    let changed = Changed::of(&Now::default(), catalog, outline, &set.component);
    let designs = links_of(outline, "designs", &set.component);
    let implements = links_of(outline, "implements", &set.component);
    let code = links_of(outline, "code", &set.component);
    let mut row = json!({
        "name": name, "title": outline.attr("title").unwrap_or(name),
        "description": child_text(outline, "description"),
        "reference": format!("{}:{}/{name}", set.component, kind.dir),
        "path": set.relative(&format!("{}/{name}.xml", kind.dir)), "hash": hash,
        "itemCount": outline.children.iter()
            .filter(|node| node.name == kind.item && node.attr("removed") != Some("true")).count(),
        "activities": activities(catalog, &designs),
        "activitiesText": super::join_sentences(designs.iter().map(|reference| Reference::parse(reference)
            .and_then(|r| catalog.activity_text(&r)).unwrap_or_else(|| reference.clone()))),
        "implements": implements, "code": code,
        "implementsText": links_of(outline, "implements", &set.component).into_iter()
            .chain(links_of(outline, "code", &set.component)).collect::<Vec<_>>().join(", "),
        "changed": changed.all(),
    });
    for head in kind.heads {
        row[*head] = json!(child_text(outline, head));
    }
    row
}

/// The items of a file of `kind`, live and removed: id, reference, text (a step's), label and description (a
/// field's), tombstone, and its links (a field's `maps`, any item's `code`).
fn item_rows(kind: &Kind, set: &Set, name: &str, outline: &OutlineNode) -> Vec<Json> {
    outline
        .children
        .iter()
        .filter(|node| node.name == kind.item)
        .enumerate()
        .map(|(index, node)| {
            let id = node.attr("id").unwrap_or_default();
            let maps = links_of(node, "maps", &set.component);
            json!({
                "number": index + 1, "id": id,
                "reference": format!("{}:{}/{name}#{id}", set.component, kind.dir),
                "text": child_text(node, "text"), "label": node.attr("label").unwrap_or_default(),
                "description": child_text(node, "description"), "shown": item_text(node),
                "removed": node.attr("removed") == Some("true"),
                "maps": maps, "mapsText": maps.join(", "),
                "code": links_of(node, "code", &set.component),
            })
        })
        .collect()
}

/// The list of a kind's files, and with the parameter of the kind one file in full (none when it is not there).
fn get_files(kind: &Kind, ec: &ExecutionContext, parameters: &Parameters) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let mut rows = Vec::new();
    let asked = text(parameters, kind.param);
    let asked = if asked.trim().is_empty() {
        String::new()
    } else {
        super::file_ref(&file_path(kind.dir, &asked, kind.what)?)
            .trim_start_matches(&format!("{}/", kind.dir))
            .to_string()
    };
    let mut shown = None;
    for name in super::names_in(&set, kind.dir) {
        let path = format!("{}/{name}.xml", kind.dir);
        let Some(loaded) = super::read_file(&context, &set, &path)? else {
            continue;
        };
        match outline_of(&loaded.text) {
            Ok(outline) => {
                let row = file_row(kind, &catalog, &set, &name, &outline, &loaded.hash);
                if name == asked {
                    shown = Some((row.clone(), item_rows(kind, &set, &name, &outline)));
                }
                rows.push(row);
            }
            Err(err) => {
                // one file that does not read is named and the rest listed (AGENTS.md, failure tolerance)
                tracing::error!("HEMP {}: {}:{path} does not read: {err}", kind.what, set.component);
                rows.push(json!({"name": name, "title": name, "error": err.to_string(), "itemCount": 0}));
            }
        }
    }
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("path".into(), Value::string(set.relative(&format!("{}/", kind.dir))));
    out.insert("files".into(), json_value(&rows));
    out.insert(kind.param.into(), Value::string(&asked));
    // one asked for that is not there: the list, with no file (the screen says so)
    if let Some((file, items)) = shown {
        out.insert("file".into(), json_value(&file));
        out.insert(
            "items".into(),
            json_value(
                &items
                    .iter()
                    .filter(|item| item["removed"] != json!(true))
                    .collect::<Vec<_>>(),
            ),
        );
        out.insert(
            "removedItems".into(),
            json_value(
                &items
                    .iter()
                    .filter(|item| item["removed"] == json!(true))
                    .collect::<Vec<_>>(),
            ),
        );
    }
    Ok(out)
}

/// The file of the kind's parameter, read, with its hash checked (`hash`).
pub(crate) fn file_edit(kind: &Kind, context: &Context, parameters: &Parameters) -> Result<Edit, LibError> {
    let path = file_path(kind.dir, &text(parameters, kind.param), kind.what)?;
    let edit = Edit::of(context, parameters, &path)?;
    edit.require()?;
    Ok(edit)
}

/// A new file of `kind`, named from its `title` when no `name` is given, with its heads, description and activities.
pub(crate) fn create_file(kind: &Kind, ec: &ExecutionContext, parameters: &Parameters) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let set = set_of(&context, parameters)?;
    let title = text(parameters, "title");
    let name = match text(parameters, "name") {
        name if name.trim().is_empty() => super::name_of_title(&title),
        name => name.trim().to_string(),
    };
    let path = file_path(kind.dir, &name, kind.what)?;
    if super::read_file(&context, &set, &path)?.is_some() {
        return Err(LibError::new(format!(
            "{}:{} is there already",
            set.component,
            super::file_ref(&path)
        )));
    }
    let activities = super::list(parameters, "activities");
    let mut written = Vec::new();
    for reference in &activities {
        let activity = qualified(reference, &set.component)
            .filter(|activity| activity.id.is_some())
            .ok_or_else(|| LibError::new(format!("{reference} is no activity reference (story/Name#id)")))?;
        super::links::target_exists(&context, &set, &activity)?;
        written.push(super::written(&activity, &set.component));
    }
    let heads: Vec<(&str, String)> = kind.heads.iter().map(|head| (*head, text(parameters, head))).collect();
    let heads: Vec<(&str, &str)> = heads.iter().map(|(name, value)| (*name, value.as_str())).collect();
    let new = new_text(kind, &title, &text(parameters, "description"), &heads, &written)?;
    let mut out = changes::commit(
        &context,
        vec![FileChange::create(&set.root_id, &set.relative(&path), new)],
    )?;
    let name = super::file_ref(&path)
        .trim_start_matches(&format!("{}/", kind.dir))
        .to_string();
    out.insert(
        "reference".into(),
        Value::string(format!("{}:{}/{name}", set.component, kind.dir)),
    );
    out.insert(kind.param.into(), Value::string(name));
    Ok(out)
}

/// A file's title, description and heads, those given.
pub(crate) fn update_file(kind: &Kind, ec: &ExecutionContext, parameters: &Parameters) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = file_edit(kind, &context, parameters)?;
    let mut current = edit.require()?.to_string();
    if let Some(title) = opt(parameters, "title") {
        if title.trim().is_empty() {
            return Err(LibError::new(format!("a {} has a title", kind.what)));
        }
        current = set_attribute(&current, &[], "title", &title)?;
    }
    for name in std::iter::once(&"description").chain(kind.heads.iter()) {
        if let Some(value) = opt(parameters, name) {
            current = set_head_text(kind, &current, name, &value)?;
        }
    }
    edit.save(&context, current)
}

/// A new item of a file, below the item `after` or at the end; the answer's `id` names it.
fn create_item(kind: &Kind, ec: &ExecutionContext, parameters: &Parameters) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = file_edit(kind, &context, parameters)?;
    let id = edit.new_id(&context, kind.prefix)?;
    let body = if kind.item == "field" {
        text(parameters, "description")
    } else {
        text(parameters, "text")
    };
    let after = text(parameters, "after");
    let new = add_item_text(
        kind,
        edit.require()?,
        &id,
        &body,
        &text(parameters, "label"),
        Some(after.as_str()),
    )?;
    let mut out = edit.save(&context, new)?;
    out.insert("id".into(), Value::string(id));
    Ok(out)
}

/// An item changed by what is given.
fn update_item(kind: &Kind, ec: &ExecutionContext, parameters: &Parameters) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = file_edit(kind, &context, parameters)?;
    let body = if kind.item == "field" {
        opt(parameters, "description")
    } else {
        opt(parameters, "text")
    };
    let new = update_item_text(
        kind,
        edit.require()?,
        &text(parameters, kind.item_param),
        body.as_deref(),
        opt(parameters, "label").as_deref(),
    )?;
    if new == edit.require()? {
        let mut out = Parameters::new();
        out.insert("saved".into(), Value::List(Vec::new()));
        out.insert("problems".into(), Value::List(Vec::new()));
        return Ok(out);
    }
    edit.save(&context, new)
}

/// An item one place up or down.
pub(crate) fn move_item(kind: &Kind, ec: &ExecutionContext, parameters: &Parameters) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = file_edit(kind, &context, parameters)?;
    let new = move_item_text(
        kind,
        edit.require()?,
        &text(parameters, kind.item_param),
        &text(parameters, "direction"),
    )?;
    if new == edit.require()? {
        let mut out = Parameters::new();
        out.insert("saved".into(), Value::List(Vec::new()));
        out.insert("problems".into(), Value::List(Vec::new()));
        return Ok(out);
    }
    edit.save_moved(&context, new)
}

// ---------------------------------------------------------------------------------------------------------------------
// The services.

// hemp: dev-aide:outline/ProcessOutlines
/// `get#HempProcessOutlines`: a component's Process Outlines (§7.4): each with its title, trigger, step count, the
/// activities it designs and what it became; with `outline`, that outline's steps in order (and its removed ones).
fn get_process_outlines(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    get_files(&PROCESS, ec, parameters)
}

/// `create#HempProcessOutline`: a Process Outline, `process/<name>.xml` named from its `title` when no `name` is given,
/// with its `trigger`, `description` and the `activities` it designs.
fn create_process_outline(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    create_file(&PROCESS, ec, parameters)
}

/// `update#HempProcessOutline`: an outline's title, description and trigger, those given.
fn update_process_outline(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    update_file(&PROCESS, ec, parameters)
}

/// `create#HempProcessStep`: a step in pseudo code, below the step `after` or at the end.
fn create_process_step(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    create_item(&PROCESS, ec, parameters)
}

/// `update#HempProcessStep`: a step's text.
fn update_process_step(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    update_item(&PROCESS, ec, parameters)
}

/// `move#HempProcessStep`: a step one place up or down.
fn move_process_step(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    move_item(&PROCESS, ec, parameters)
}

// hemp: dev-aide:outline/SystemInterfaces
/// `get#HempSystemInterfaces`: a component's System Interfaces (§7.4): each with its title, format, transport, field
/// count, activities and what it became; with `interface`, its fields in order with their mappings.
fn get_system_interfaces(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    get_files(&INTERFACE, ec, parameters)
}

/// `create#HempSystemInterface`: a System Interface, `interface/<name>.xml`, with its `format`, `transport`,
/// `description` and the `activities` it designs.
fn create_system_interface(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    create_file(&INTERFACE, ec, parameters)
}

/// `update#HempSystemInterface`: an interface's title, description, format and transport, those given.
fn update_system_interface(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    update_file(&INTERFACE, ec, parameters)
}

/// `create#HempInterfaceField`: a field of an interface, labelled, with its description, below `after` or at the end.
fn create_interface_field(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    create_item(&INTERFACE, ec, parameters)
}

/// `update#HempInterfaceField`: a field's label and description, those given.
fn update_interface_field(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    update_item(&INTERFACE, ec, parameters)
}

/// `move#HempInterfaceField`: a field one place up or down.
fn move_interface_field(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    move_item(&INTERFACE, ec, parameters)
}

#[cfg(test)]
#[path = "process_tests.rs"]
mod tests;
