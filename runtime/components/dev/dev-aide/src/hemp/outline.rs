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

//! User Interface Design's Screen Outlines (plans/Dev-HEMP.md §7.2, H20, H30): `outline/<Screen>.xml`, its sections,
//! their elements (label, link, button, form, table, field: what each shows, the interaction and the response) and the
//! elements' fields, each operation one edit of the file given the hash it was read at; Move up and down among the
//! item's siblings. A delete is `delete#HempItem`'s tombstone, and the `designs`, `target` and `maps` links are
//! `add#HempLink`'s, which the registry validates.
//!
//! The hand-off to the screen builder: Create screen makes the outline's screen in a component the user may write, a
//! subscreen of a screen they pick, from a gallery archetype with a box for each section and a form for each form or
//! table element, and writes in one change set the outline's `prototype` link and the screen's tag (the forms made too,
//! each with its element's `implements` link and tag); Finish makes the prototype the `implements`, once the screen is
//! there. Link element records a form or transition of the screen on an element, link and tag together. The images
//! beside an outline (`outline/<Screen>.png`, `<Screen>-2.svg`) are its attached wireframes (H20). And the Screen Flow
//! Diagram, Mermaid made from the elements' `target` links, one per component (H26).

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::Reference;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{self, Locator, Op, OutlineNode, Position};
use serde_json::{json, Value as Json};

use super::changes::{self, FileChange};
use super::ids::new_id;
use super::items::{add_item, new_file_text, set_child_text};
use super::links::{add_link_text, remove_link_text, LinkTarget};
use super::read::{header, Catalog};
use super::{
    apply, at_path, attr, child, child_text, esc, file_ref, find_id, find_set, name_of_title, names_in, outline_of,
    qualified, read_file, read_only_reason, read_relative, require_file, set_of, sets, valid_name, Loaded, Set,
};
use crate::audit::{self, Write};
use crate::tier::Tier;
use crate::workspace::{json_value, sha256, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_outlines), get_outlines)?;
    registry.service_function(moqui_core::service_location!(get_outline), get_outline)?;
    registry.service_function(moqui_core::service_location!(get_screen_flow), get_screen_flow)?;
    registry.service_function(moqui_core::service_location!(get_screen_parents), get_screen_parents)?;
    registry.service_function(moqui_core::service_location!(get_outline_image), get_outline_image)?;
    registry.service_function(moqui_core::service_location!(create_outline), create_outline)?;
    registry.service_function(moqui_core::service_location!(update_outline), update_outline)?;
    registry.service_function(moqui_core::service_location!(create_section), create_section)?;
    registry.service_function(moqui_core::service_location!(update_section), update_section)?;
    registry.service_function(moqui_core::service_location!(create_element), create_element)?;
    registry.service_function(moqui_core::service_location!(update_element), update_element)?;
    registry.service_function(moqui_core::service_location!(create_field), create_field)?;
    registry.service_function(moqui_core::service_location!(update_field), update_field)?;
    registry.service_function(moqui_core::service_location!(move_outline_item), move_outline_item)?;
    registry.service_function(
        moqui_core::service_location!(create_outline_screen),
        create_outline_screen,
    )?;
    registry.service_function(
        moqui_core::service_location!(finish_outline_screen),
        finish_outline_screen,
    )?;
    registry.service_function(
        moqui_core::service_location!(link_outline_element),
        link_outline_element,
    )?;
    registry.service_function(
        moqui_core::service_location!(unlink_outline_element),
        unlink_outline_element,
    )?;
    registry.service_function(
        moqui_core::service_location!(upload_outline_image),
        upload_outline_image,
    )?;
    registry.service_function(
        moqui_core::service_location!(remove_outline_image),
        remove_outline_image,
    )
}

/// The kinds of an outline element (`mr-hemp.xsd`), as the book lists them (p. 48).
pub(crate) const ELEMENT_KINDS: &[&str] = &["label", "link", "button", "form", "table", "field"];

/// An element's text children in the schema's order, before its links and fields.
const ELEMENT_TEXTS: &[&str] = &["shows", "interaction", "response"];

/// The image files that are an outline's attached wireframe (H20), as the Overview counts them.
pub(crate) const IMAGE_EXTENSIONS: &[&str] = &["png", "svg", "jpg", "jpeg", "webp", "gif"];

/// The most screen files the parent picker walks in a component.
const SCREEN_FILES_LIMIT: usize = 2000;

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

/// The kind of an element from a parameter, `label` when empty.
fn element_kind(value: &str) -> Result<&'static str, LibError> {
    let value = value.trim();
    if value.is_empty() {
        return Ok("label");
    }
    ELEMENT_KINDS
        .iter()
        .find(|kind| **kind == value)
        .copied()
        .ok_or_else(|| LibError::new(format!("{value} is no element kind: {}", ELEMENT_KINDS.join(", "))))
}

// ---------------------------------------------------------------------------------------------------------------------
// The operations on an outline's text.

/// The text of a new outline titled `title`.
pub(crate) fn new_outline_text(title: &str) -> String {
    new_file_text("screen-outline", &[("title", title.trim())])
}

/// The element at `path` of `outline`.
fn node_at<'a>(outline: &'a OutlineNode, path: &[usize]) -> Result<&'a OutlineNode, LibError> {
    at_path(outline, path).ok_or_else(|| LibError::new(format!("no element at {path:?}")))
}

/// `text` with the attribute `name` of the element at `path` set, or removed for an empty value.
fn set_attr(text: &str, path: &[usize], name: &str, value: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = node_at(&outline, path)?;
    let value = value.trim();
    if value.is_empty() {
        if node.attr(name).is_none() {
            return Ok(text.to_string());
        }
        return apply(
            text,
            &[Op::RemoveAttribute {
                at: Locator::Path(path.to_vec()),
                name: name.to_string(),
            }],
        );
    }
    if node.attr(name) == Some(value) {
        return Ok(text.to_string());
    }
    apply(
        text,
        &[Op::SetAttribute {
            at: Locator::Path(path.to_vec()),
            name: name.to_string(),
            value: value.to_string(),
        }],
    )
}

/// `text` with the element at `path`'s child `name` (one of `order`) set to `value`, put in after the children of
/// `order` before it when it is not there, removed for an empty value.
fn set_ordered_text(text: &str, path: &[usize], name: &str, value: &str, order: &[&str]) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = node_at(&outline, path)?;
    let value = value.trim();
    let op = match (child(node, name), value.is_empty()) {
        (Some(element), true) => Op::Remove {
            at: Locator::Path(element.path.clone()),
        },
        (None, true) => return Ok(text.to_string()),
        (Some(element), false) => {
            if element.text.as_deref() == Some(value) {
                return Ok(text.to_string());
            }
            Op::SetText {
                at: Locator::Path(element.path.clone()),
                text: value.to_string(),
            }
        }
        (None, false) => {
            let xml = format!("<{name}>{}</{name}>", esc(value));
            let preceding = &order[..order.iter().position(|item| *item == name).unwrap_or(0)];
            match node
                .children
                .iter()
                .rposition(|item| item.name == "description" || preceding.contains(&item.name.as_str()))
            {
                Some(at) => Op::Insert {
                    at: Locator::Path(node.children[at].path.clone()),
                    position: Position::After,
                    xml,
                },
                None => Op::Insert {
                    at: Locator::Path(node.path.clone()),
                    position: Position::First,
                    xml,
                },
            }
        }
    };
    apply(text, &[op])
}

/// The live item `id` of the element `name` (`section`, `element`, `field`) of an outline.
fn live<'a>(outline: &'a OutlineNode, id: &str, name: &str) -> Result<&'a OutlineNode, LibError> {
    let node = find_id(outline, id)
        .filter(|node| node.name == name)
        .ok_or_else(|| LibError::new(format!("there is no {name} {id} in the outline")))?;
    if node.attr("removed") == Some("true") {
        return Err(LibError::new(format!("{id} is removed: restore it first")));
    }
    Ok(node)
}

/// `text`, an outline, with its title and description set when given.
///
/// # Errors
///
/// Returns an error when the file is no outline or the title is given empty.
pub(crate) fn set_outline_text(text: &str, title: Option<&str>, description: Option<&str>) -> Result<String, LibError> {
    if outline_of(text)?.name != "screen-outline" {
        return Err(LibError::new("the file is no screen outline"));
    }
    let mut current = text.to_string();
    if let Some(title) = title {
        if title.trim().is_empty() {
            return Err(LibError::new("an outline has a title"));
        }
        current = set_attr(&current, &[], "title", title)?;
    }
    if let Some(description) = description {
        current = set_child_text(&current, &[], "description", description, true)?;
    }
    Ok(current)
}

/// A new item's XML: `<name id=".." attrs..><description>..</description></name>`.
fn item_with_description(name: &str, id: &str, attributes: &[(&str, &str)], description: &str) -> String {
    let mut xml = format!("<{name} id=\"{}\"", attr(id));
    for (attribute, value) in attributes {
        if !value.trim().is_empty() {
            xml.push_str(&format!(" {attribute}=\"{}\"", attr(value.trim())));
        }
    }
    if description.trim().is_empty() {
        xml.push_str("/>");
    } else {
        xml.push_str(&format!(
            "><description>{}</description></{name}>",
            esc(description.trim())
        ));
    }
    xml
}

/// `text`, an outline, with a section `id` titled `title`: below the section `after`, else at the end.
///
/// # Errors
///
/// Returns an error when the title is empty or `after` is no section.
pub(crate) fn add_section_text(
    text: &str,
    id: &str,
    title: &str,
    description: &str,
    after: Option<&str>,
) -> Result<String, LibError> {
    if title.trim().is_empty() {
        return Err(LibError::new("a section has a title"));
    }
    if let Some(after) = after {
        live(&outline_of(text)?, after, "section")?;
    }
    add_item(
        Some(text),
        "screen-outline",
        &[],
        None,
        after,
        &item_with_description("section", id, &[("title", title)], description),
    )
}

/// `text` with the section `id`'s title and description set when given.
pub(crate) fn update_section_text(
    text: &str,
    id: &str,
    title: Option<&str>,
    description: Option<&str>,
) -> Result<String, LibError> {
    let mut current = text.to_string();
    if let Some(title) = title {
        if title.trim().is_empty() {
            return Err(LibError::new("a section has a title"));
        }
        let path = live(&outline_of(&current)?, id, "section")?.path.clone();
        current = set_attr(&current, &path, "title", title)?;
    }
    if let Some(description) = description {
        let path = live(&outline_of(&current)?, id, "section")?.path.clone();
        current = set_child_text(&current, &path, "description", description, true)?;
    }
    Ok(current)
}

/// What an element says: its kind, label, what it shows, the interaction and the system's response.
#[derive(Clone, Debug, Default)]
pub(crate) struct ElementInput {
    pub kind: Option<String>,
    pub label: Option<String>,
    pub shows: Option<String>,
    pub interaction: Option<String>,
    pub response: Option<String>,
}

impl ElementInput {
    fn texts(&self) -> [(&'static str, Option<&str>); 3] {
        [
            ("shows", self.shows.as_deref()),
            ("interaction", self.interaction.as_deref()),
            ("response", self.response.as_deref()),
        ]
    }
}

/// `text`, an outline, with an element `id` in the section `section_id`: below the element `after` of that section,
/// else at the section's end.
///
/// # Errors
///
/// Returns an error when the section is not there or removed, `after` is no element of it, the kind is none of
/// [`ELEMENT_KINDS`], or the element has no label.
pub(crate) fn add_element_text(
    text: &str,
    section_id: &str,
    after: Option<&str>,
    id: &str,
    input: &ElementInput,
) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let section = live(&outline, section_id, "section")?;
    if let Some(after) = after {
        if !section
            .children
            .iter()
            .any(|item| item.name == "element" && item.attr("id") == Some(after))
        {
            return Err(LibError::new(format!(
                "{after} is no element of the section {section_id}"
            )));
        }
    }
    let kind = element_kind(input.kind.as_deref().unwrap_or_default())?;
    let label = input.label.as_deref().unwrap_or_default().trim();
    if label.is_empty() {
        return Err(LibError::new("an element has a label"));
    }
    let mut xml = format!("<element id=\"{}\" kind=\"{kind}\" label=\"{}\"", attr(id), attr(label));
    let texts: Vec<(&str, &str)> = input
        .texts()
        .into_iter()
        .filter_map(|(name, value)| {
            value
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|v| (name, v))
        })
        .collect();
    if texts.is_empty() {
        xml.push_str("/>");
    } else {
        xml.push('>');
        for (name, value) in texts {
            xml.push_str(&format!("<{name}>{}</{name}>", esc(value)));
        }
        xml.push_str("</element>");
    }
    add_item(
        Some(text),
        "screen-outline",
        &[],
        after.is_none().then_some(section_id),
        after,
        &xml,
    )
}

/// `text` with the element `id` changed by what `input` gives (an empty text removes its child).
///
/// # Errors
///
/// Returns an error when the element is not there or removed, the kind is none of [`ELEMENT_KINDS`], or the label is
/// given empty.
pub(crate) fn update_element_text(text: &str, id: &str, input: &ElementInput) -> Result<String, LibError> {
    let mut current = text.to_string();
    if let Some(kind) = &input.kind {
        let kind = element_kind(kind)?;
        let path = live(&outline_of(&current)?, id, "element")?.path.clone();
        current = set_attr(&current, &path, "kind", kind)?;
    }
    if let Some(label) = &input.label {
        if label.trim().is_empty() {
            return Err(LibError::new("an element has a label"));
        }
        let path = live(&outline_of(&current)?, id, "element")?.path.clone();
        current = set_attr(&current, &path, "label", label)?;
    }
    for (name, value) in input.texts() {
        if let Some(value) = value {
            let path = live(&outline_of(&current)?, id, "element")?.path.clone();
            current = set_ordered_text(&current, &path, name, value, ELEMENT_TEXTS)?;
        }
    }
    Ok(current)
}

/// `text`, an outline, with a field `id` labelled `label` in the element `element_id`: below its field `after`, else at
/// its end.
///
/// # Errors
///
/// Returns an error when the element is not there or removed, `after` is no field of it, or the label is empty.
pub(crate) fn add_field_text(
    text: &str,
    element_id: &str,
    after: Option<&str>,
    id: &str,
    label: &str,
    description: &str,
) -> Result<String, LibError> {
    if label.trim().is_empty() {
        return Err(LibError::new("a field has a label"));
    }
    let outline = outline_of(text)?;
    let element = live(&outline, element_id, "element")?;
    if let Some(after) = after {
        if !element
            .children
            .iter()
            .any(|item| item.name == "field" && item.attr("id") == Some(after))
        {
            return Err(LibError::new(format!(
                "{after} is no field of the element {element_id}"
            )));
        }
    }
    add_item(
        Some(text),
        "screen-outline",
        &[],
        after.is_none().then_some(element_id),
        after,
        &item_with_description("field", id, &[("label", label)], description),
    )
}

/// `text` with the field `id`'s label and description set when given.
pub(crate) fn update_field_text(
    text: &str,
    id: &str,
    label: Option<&str>,
    description: Option<&str>,
) -> Result<String, LibError> {
    let mut current = text.to_string();
    if let Some(label) = label {
        if label.trim().is_empty() {
            return Err(LibError::new("a field has a label"));
        }
        let path = live(&outline_of(&current)?, id, "field")?.path.clone();
        current = set_attr(&current, &path, "label", label)?;
    }
    if let Some(description) = description {
        let path = live(&outline_of(&current)?, id, "field")?.path.clone();
        current = set_child_text(&current, &path, "description", description, true)?;
    }
    Ok(current)
}

/// `text` with the section, element or field `id` moved one place up or down among its live siblings of its kind
/// (a tombstone between them is passed over).
///
/// # Errors
///
/// Returns an error when there is no such item, it is removed, or it is first or last already.
pub(crate) fn move_item_text(text: &str, id: &str, up: bool) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = find_id(&outline, id)
        .filter(|node| matches!(node.name.as_str(), "section" | "element" | "field"))
        .ok_or_else(|| LibError::new(format!("there is no section, element or field {id} in the outline")))?;
    if node.attr("removed") == Some("true") {
        return Err(LibError::new(format!("{id} is removed: restore it first")));
    }
    let Some((index, parent_path)) = node.path.split_last() else {
        return Err(LibError::new("the outline itself does not move"));
    };
    let parent = node_at(&outline, parent_path)?;
    let same = |item: &&OutlineNode| item.name == node.name && item.attr("removed") != Some("true");
    let other = if up {
        parent.children[..*index].iter().rev().find(same)
    } else {
        parent.children.get(index + 1..).and_then(|rest| rest.iter().find(same))
    };
    let Some(other) = other else {
        return Err(LibError::new(format!(
            "{id} is the {} {} already",
            if up { "first" } else { "last" },
            node.name
        )));
    };
    let op = if up {
        Op::Move {
            at: Locator::Path(node.path.clone()),
            to: Locator::Path(other.path.clone()),
            position: Position::Before,
        }
    } else {
        Op::Move {
            at: Locator::Path(other.path.clone()),
            to: Locator::Path(node.path.clone()),
            position: Position::Before,
        }
    };
    apply(text, &[op])
}

// ---------------------------------------------------------------------------------------------------------------------
// The outline's screen: Create screen, Finish, and an element's form or transition.

/// The screen an outline's own link names: its `implements` link to a screen (the finished Screen), else its
/// `prototype` (the Functional Wireframe).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScreenLink {
    /// `prototype` or `implements`.
    pub kind: &'static str,
    /// The screen's index id (`screen:component://my-site/screen/MySite/Pack.xml`).
    pub artifact: String,
}

/// The screen link of an outline's root, [`ScreenLink`].
pub(crate) fn screen_link(outline: &OutlineNode) -> Option<ScreenLink> {
    let of = |kind: &'static str| {
        outline
            .children
            .iter()
            .filter(|link| link.name == "link" && link.attr("type").map(str::trim) == Some(kind))
            .filter_map(|link| link.attr("artifact").map(str::trim))
            .find(|artifact| screen_place(artifact).is_some())
            .map(|artifact| ScreenLink {
                kind,
                artifact: artifact.to_string(),
            })
    };
    of("implements").or_else(|| of("prototype"))
}

/// The component and the path in it of a screen's index id (`screen:component://my-site/screen/MySite/Pack.xml` is
/// `my-site` and `screen/MySite/Pack.xml`), `None` for another id.
pub(crate) fn screen_place(artifact: &str) -> Option<(&str, &str)> {
    let rest = artifact
        .strip_prefix("screen:")
        .or_else(|| artifact.strip_prefix("screen-extend:"))?;
    let (component, path) = rest.strip_prefix("component://")?.split_once('/')?;
    let safe = !component.is_empty()
        && path.ends_with(".xml")
        && !path
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..");
    safe.then_some((component, path))
}

/// Where an outline's screen is: none, its prototype, finished, or a link to a screen that is not there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScreenState {
    None,
    Prototype,
    Finished,
    Missing,
}

impl ScreenState {
    /// The state of `link` whose screen file `exists`.
    pub(crate) fn of(link: Option<&ScreenLink>, exists: bool) -> Self {
        match link {
            None => Self::None,
            Some(_) if !exists => Self::Missing,
            Some(link) if link.kind == "implements" => Self::Finished,
            Some(_) => Self::Prototype,
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Prototype => "prototype",
            Self::Finished => "finished",
            Self::Missing => "missing",
        }
    }

    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::None => "no screen yet",
            Self::Prototype => "prototype",
            Self::Finished => "finished",
            Self::Missing => "missing",
        }
    }
}

/// A name for a form or a field from a label: its words joined with their first letters upper case (the first one lower
/// case with `lower`), letters and digits only, starting with a letter; `fallback` when nothing is left.
fn identifier(label: &str, lower: bool, fallback: &str) -> String {
    let name: String = name_of_title(label)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let name = if name.chars().next().is_some_and(|first| first.is_ascii_alphabetic()) {
        name
    } else {
        fallback.to_string()
    };
    if !lower {
        return name;
    }
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_ascii_lowercase().to_string() + chars.as_str(),
        None => name,
    }
}

/// `name`, or it with a number after it, none of `taken`; the one returned is added to it.
fn unique(name: String, taken: &mut HashSet<String>) -> String {
    let mut candidate = name.clone();
    let mut number = 2;
    while taken.contains(&candidate) {
        candidate = format!("{name}{number}");
        number += 1;
    }
    taken.insert(candidate.clone());
    candidate
}

/// Text for a placeholder's attribute: `${` would be read as an expression.
fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").replace("${", "{")
}

/// What Create screen puts in a new screen for an outline: a box for each live section with a placeholder for each of
/// its live elements, a form for a form element and a list for a table one, each with a field for each of the element's
/// live fields. Each XML to put at the end of the screen's widgets, and the forms made, by their element's id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Placeholders {
    pub sections: Vec<String>,
    pub forms: Vec<(String, String)>,
}

/// The [`Placeholders`] of `outline`, the form names in `taken` (the archetype's) left to them.
pub(crate) fn placeholders(outline: &OutlineNode, taken: &HashSet<String>) -> Placeholders {
    let mut taken = taken.clone();
    let mut out = Placeholders::default();
    let alive = |node: &&OutlineNode| node.attr("removed") != Some("true");
    for section in outline
        .children
        .iter()
        .filter(|node| node.name == "section")
        .filter(alive)
    {
        let mut body = String::new();
        for element in section
            .children
            .iter()
            .filter(|node| node.name == "element")
            .filter(alive)
        {
            let label = plain(element.attr("label").unwrap_or_default());
            let shows = plain(&child_text(element, "shows"));
            let described = if shows.is_empty() {
                label.clone()
            } else {
                format!("{label}: {shows}")
            };
            let fields: Vec<&OutlineNode> = element
                .children
                .iter()
                .filter(|node| node.name == "field")
                .filter(alive)
                .collect();
            let kind = element.attr("kind").unwrap_or("label");
            let form = match kind {
                "form" => Some(("form-single", "Form")),
                "table" => Some(("form-list", "List")),
                _ => None,
            };
            match form {
                Some((tag, suffix)) if !fields.is_empty() => {
                    let name = unique(format!("{}{suffix}", identifier(&label, false, "Outline")), &mut taken);
                    let mut field_names = HashSet::new();
                    let mut xml = if tag == "form-list" {
                        format!("<form-list name=\"{name}\" list=\"[]\" skip-form=\"true\" paginate=\"false\">")
                    } else {
                        format!("<form-single name=\"{name}\">")
                    };
                    for field in fields {
                        let title = plain(field.attr("label").unwrap_or_default());
                        let field_name = unique(identifier(&title, true, "field"), &mut field_names);
                        let widget = if tag == "form-list" {
                            "<display/>"
                        } else {
                            "<text-line/>"
                        };
                        xml.push_str(&format!(
                            "<field name=\"{field_name}\"><default-field title=\"{}\">{widget}</default-field></field>",
                            attr(&title)
                        ));
                    }
                    xml.push_str(&format!("</{tag}>"));
                    body.push_str(&xml);
                    out.forms
                        .push((element.attr("id").unwrap_or_default().to_string(), name));
                }
                _ => body.push_str(&match kind {
                    "link" => format!("<link url=\".\" text=\"{}\" link-type=\"anchor\"/>", attr(&label)),
                    "button" => format!("<link url=\".\" text=\"{}\"/>", attr(&label)),
                    _ => format!("<label type=\"p\" text=\"{}\"/>", attr(&described)),
                }),
            }
        }
        if body.is_empty() {
            body.push_str("<label type=\"p\" text=\"\" style=\"m-muted\"/>");
        }
        let title = plain(section.attr("title").unwrap_or_default());
        out.sections.push(format!(
            "<container-box><box-header title=\"{}\"/><box-body>{body}</box-body></container-box>",
            attr(&title)
        ));
    }
    out
}

/// The names of the forms anywhere in a screen's outline.
fn form_names(node: &OutlineNode, found: &mut HashSet<String>) {
    if matches!(node.name.as_str(), "form-single" | "form-list") {
        if let Some(name) = node.attr("name") {
            found.insert(name.to_string());
        }
    }
    for item in &node.children {
        form_names(item, found);
    }
}

/// The element at `path` in a parsed text, by its child element indexes from the root.
fn doc_element(doc: &xml_edit::Doc<'_>, path: &[usize]) -> Option<usize> {
    let mut at = doc.root()?;
    for index in path {
        at = doc.elements(at).nth(*index)?;
    }
    Some(at)
}

/// The references of the tag of the element at `path` of `text`, none when it has no tag.
fn tag_refs_at(text: &str, path: &[usize]) -> Result<Vec<String>, LibError> {
    let doc = xml_edit::Doc::parse(text)?;
    Ok(doc_element(&doc, path)
        .and_then(|element| xml_edit::comments::tag_refs(&doc, element))
        .unwrap_or_default())
}

/// The op that adds `reference` to the tag of the element at `path` of `text`, `None` when it names it already.
fn tag_op(text: &str, path: &[usize], reference: &str) -> Result<Option<Op>, LibError> {
    let mut refs = tag_refs_at(text, path)?;
    if refs.iter().any(|written| written == reference) {
        return Ok(None);
    }
    refs.push(reference.to_string());
    Ok(Some(Op::SetTag {
        at: Locator::Path(path.to_vec()),
        refs,
    }))
}

/// The text of the screen Create screen makes, from `base` (an archetype's text or an empty screen) at `location`
/// (`component://my-site/screen/MySite/Pack.xml`), for the outline `outline` whose reference is `reference` (with its
/// component): `outline`'s [`Placeholders`] at the end of its widgets, its tag before its root, and each form made
/// tagged with its element. Also each element's id with the index id of its form, for its `implements` link.
///
/// # Errors
///
/// Returns an error when `base` is no screen.
pub(crate) fn prototype_screen_text(
    base: &str,
    outline: &OutlineNode,
    reference: &str,
    location: &str,
) -> Result<(String, Vec<(String, String)>), LibError> {
    let screen = outline_of(base)?;
    if screen.name != "screen" {
        return Err(LibError::new("the archetype is no screen"));
    }
    let mut taken = HashSet::new();
    form_names(&screen, &mut taken);
    let made = placeholders(outline, &taken);
    let mut current = base.to_string();
    if !made.sections.is_empty() {
        if child(&screen, "widgets").is_none() {
            current = apply(
                &current,
                &[Op::Insert {
                    at: Locator::Path(Vec::new()),
                    position: Position::Last,
                    xml: "<widgets></widgets>".into(),
                }],
            )?;
        }
        let widgets = child(&outline_of(&current)?, "widgets")
            .map(|node| node.path.clone())
            .unwrap_or_default();
        let ops: Vec<Op> = made
            .sections
            .iter()
            .map(|xml| Op::Insert {
                at: Locator::Path(widgets.clone()),
                position: Position::Last,
                xml: xml.clone(),
            })
            .collect();
        current = apply(&current, &ops)?;
    }
    // the tags: the root's names the outline, each form's its element
    let mut ops = vec![Op::SetTag {
        at: Locator::Path(Vec::new()),
        refs: vec![reference.to_string()],
    }];
    let tree = outline_of(&current)?;
    let mut links = Vec::new();
    for (element, form) in &made.forms {
        if let Some(path) = form_path(&tree, form) {
            ops.push(Op::SetTag {
                at: Locator::Path(path),
                refs: vec![format!("{reference}#{element}")],
            });
            links.push((element.clone(), format!("form:{location}#{form}")));
        }
    }
    Ok((apply(&current, &ops)?, links))
}

/// The path of the form `name` anywhere in a screen's outline.
fn form_path(node: &OutlineNode, name: &str) -> Option<Vec<usize>> {
    if matches!(node.name.as_str(), "form-single" | "form-list") && node.attr("name") == Some(name) {
        return Some(node.path.clone());
    }
    node.children.iter().find_map(|item| form_path(item, name))
}

/// `text`, an outline of `component`, with its `prototype` link to the screen `artifact` (an old link to a screen that
/// is not there, `old`, taken out) and each element of `elements` linked to the form made for it.
///
/// # Errors
///
/// Returns an error when the outline already has the link or an element is not there.
pub(crate) fn with_prototype_text(
    text: &str,
    component: &str,
    artifact: &str,
    old: Option<&ScreenLink>,
    elements: &[(String, String)],
) -> Result<String, LibError> {
    let mut current = text.to_string();
    if let Some(old) = old {
        current = remove_link_text(
            &current,
            component,
            None,
            old.kind,
            &LinkTarget::Artifact(old.artifact.clone()),
        )?;
    }
    current = add_link_text(
        &current,
        component,
        None,
        "prototype",
        &LinkTarget::Artifact(artifact.to_string()),
    )?;
    for (element, form) in elements {
        current = add_link_text(
            &current,
            component,
            Some(element),
            "implements",
            &LinkTarget::Artifact(form.clone()),
        )?;
    }
    Ok(current)
}

/// `text`, an outline, with its prototype finished: the `prototype` link made the `implements` link (§3.3).
///
/// # Errors
///
/// Returns an error when the outline has no prototype link.
pub(crate) fn finish_text(text: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let link = outline
        .children
        .iter()
        .find(|link| {
            link.name == "link"
                && link.attr("type").map(str::trim) == Some("prototype")
                && link
                    .attr("artifact")
                    .is_some_and(|artifact| screen_place(artifact).is_some())
        })
        .ok_or_else(|| LibError::new("the outline has no prototype screen to finish: Create screen first"))?;
    apply(
        text,
        &[Op::SetAttribute {
            at: Locator::Path(link.path.clone()),
            name: "type".into(),
            value: "implements".into(),
        }],
    )
}

/// The forms (anywhere) and transitions (of its own) of a screen's text at `location`, each its index id and a label
/// (`Form PackForm`, `Transition pack`), in file order.
pub(crate) fn screen_parts(text: &str, location: &str) -> Result<Vec<(String, String)>, LibError> {
    let screen = outline_of(text)?;
    let mut found = Vec::new();
    for item in &screen.children {
        if matches!(item.name.as_str(), "transition" | "transition-include") {
            if let Some(name) = item.attr("name") {
                let method = item.attr("method").unwrap_or("any").to_ascii_lowercase();
                found.push((
                    format!("transition:{location}#{name}:{method}"),
                    format!("Transition {name}"),
                ));
            }
        }
    }
    let mut stack = vec![&screen];
    let mut forms = Vec::new();
    while let Some(node) = stack.pop() {
        if matches!(node.name.as_str(), "form-single" | "form-list") {
            if let Some(name) = node.attr("name") {
                forms.push((node.path.clone(), name.to_string()));
            }
        }
        stack.extend(node.children.iter().rev());
    }
    forms.sort();
    found.extend(
        forms
            .into_iter()
            .map(|(_, name)| (format!("form:{location}#{name}"), format!("Form {name}"))),
    );
    Ok(found)
}

/// The path in a screen's text of its part `part` (a form's or a transition's index id at `location`).
fn part_path(screen: &OutlineNode, location: &str, part: &str) -> Option<Vec<usize>> {
    if let Some(name) = part.strip_prefix(&format!("form:{location}#")) {
        return form_path(screen, name);
    }
    let rest = part.strip_prefix(&format!("transition:{location}#"))?;
    let name = rest.rsplit_once(':').map_or(rest, |(name, _)| name);
    screen
        .children
        .iter()
        .find(|item| {
            matches!(item.name.as_str(), "transition" | "transition-include") && item.attr("name") == Some(name)
        })
        .map(|item| item.path.clone())
}

/// `text`, a screen at `location`, with `reference` added to (`add`) or taken from the tag of its form or transition
/// `part`; the tag taken out when it names nothing else.
///
/// # Errors
///
/// Returns an error when the screen has no such form or transition.
pub(crate) fn tag_part_text(
    text: &str,
    location: &str,
    part: &str,
    reference: &str,
    add: bool,
) -> Result<String, LibError> {
    let screen = outline_of(text)?;
    let path = part_path(&screen, location, part).ok_or_else(|| LibError::new(format!("the screen has no {part}")))?;
    if add {
        return match tag_op(text, &path, reference)? {
            Some(op) => apply(text, &[op]),
            None => Ok(text.to_string()),
        };
    }
    let refs = tag_refs_at(text, &path)?;
    if !refs.iter().any(|written| written == reference) {
        return Ok(text.to_string());
    }
    let left: Vec<String> = refs.into_iter().filter(|written| written != reference).collect();
    let op = if left.is_empty() {
        Op::RemoveTag {
            at: Locator::Path(path),
        }
    } else {
        Op::SetTag {
            at: Locator::Path(path),
            refs: left,
        }
    };
    apply(text, &[op])
}

// ---------------------------------------------------------------------------------------------------------------------
// Reading an outline.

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
        encode(root_id),
        encode(relative)
    )
}

/// `value` for a url's query.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Whether `file` is an image of the outline `stem` (`Pack.png`, `Pack-2.svg`).
pub(crate) fn image_of(stem: &str, file: &str) -> bool {
    let Some((name, extension)) = file.rsplit_once('.') else {
        return false;
    };
    if !IMAGE_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()) {
        return false;
    }
    match name.strip_prefix(stem) {
        Some("") => true,
        Some(rest) => rest
            .strip_prefix('-')
            .is_some_and(|number| !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit())),
        None => false,
    }
}

/// The names of the images beside the outline `stem` in `dir` (its `outline/` directory), sorted.
fn images_in(dir: &Path, stem: &str) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
                .filter(|name| image_of(stem, name))
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

/// The name of a new image of the outline `stem` with `extension`: `<stem>.<extension>` when the outline has no image
/// yet, else `<stem>-<n>.<extension>` with the first number from 2 no image of it has.
pub(crate) fn next_image_name(names: &[String], stem: &str, extension: &str) -> String {
    let numbered = |file: &str| -> Option<u32> {
        let (name, _) = file.rsplit_once('.')?;
        match name.strip_prefix(stem)? {
            "" => Some(1),
            rest => rest.strip_prefix('-')?.parse().ok(),
        }
    };
    let used: HashSet<u32> = names.iter().filter_map(|file| numbered(file)).collect();
    if used.is_empty() {
        return format!("{stem}.{extension}");
    }
    let mut number = 2;
    while used.contains(&number) {
        number += 1;
    }
    format!("{stem}-{number}.{extension}")
}

/// The extension an uploaded image is kept with, from its file name, checked against its first bytes: PNG, JPEG, GIF
/// and WebP by their signature, SVG as UTF-8 text with an `<svg` element.
///
/// # Errors
///
/// Returns an error when it is not one of those or its bytes are not what its name says.
pub(crate) fn image_extension(file_name: &str, bytes: &[u8]) -> Result<&'static str, LibError> {
    let extension = file_name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    let (kept, matches) = match extension.as_str() {
        "png" => ("png", bytes.starts_with(b"\x89PNG\r\n\x1a\n")),
        "jpg" | "jpeg" => ("jpg", bytes.starts_with(&[0xff, 0xd8, 0xff])),
        "gif" => ("gif", bytes.starts_with(b"GIF8")),
        "webp" => (
            "webp",
            bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        ),
        "svg" => (
            "svg",
            std::str::from_utf8(bytes).is_ok_and(|text| text.trim_start().starts_with('<') && text.contains("<svg")),
        ),
        _ => {
            return Err(LibError::new(format!(
                "an attached wireframe is an image: {}",
                IMAGE_EXTENSIONS.join(", ")
            )))
        }
    };
    if !matches {
        return Err(LibError::new(format!("{file_name} is not the image its name says")));
    }
    Ok(kept)
}

/// A content type of an image's extension.
fn content_type(extension: &str) -> &'static str {
    match extension {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "image/svg+xml",
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The Screen Flow Diagram.

/// A transition of the Screen Flow: from an outline (its name) by an element (its label) to an outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FlowEdge {
    pub from: String,
    pub element: String,
    pub to: Reference,
}

/// A Mermaid node id of a name: letters, digits and `_`.
fn node_id(prefix: &str, name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect();
    format!("{prefix}_{safe}")
}

/// Text in a Mermaid label's quotes.
fn mermaid_text(text: &str) -> String {
    plain(text).replace('"', "#quot;")
}

/// The Screen Flow Diagram of `component` as Mermaid (H26): a node for each of its outlines (`nodes`: name and title),
/// an edge for each element's target labelled with the element; a target in another component is a node of its own
/// named with its component, as the book draws an external reference (p. 51), and one that is not there says so.
pub(crate) fn flow_mermaid(component: &str, nodes: &[(String, String)], edges: &[FlowEdge]) -> String {
    let mut lines = vec!["flowchart LR".to_string()];
    for (name, title) in nodes {
        lines.push(format!("    {}[\"{}\"]", node_id("n", name), mermaid_text(title)));
    }
    let mut outside: BTreeSet<String> = BTreeSet::new();
    for edge in edges {
        let target_component = edge.to.component.as_deref().unwrap_or(component);
        let name = edge
            .to
            .path
            .strip_prefix("outline/")
            .unwrap_or(&edge.to.path)
            .to_string();
        let to = if target_component == component {
            let id = node_id("n", &name);
            if !nodes.iter().any(|(node, _)| *node == name) && outside.insert(id.clone()) {
                lines.push(format!("    {id}[\"{} (not there)\"]", mermaid_text(&name)));
            }
            id
        } else {
            let id = node_id("x", &format!("{target_component}_{name}"));
            if outside.insert(id.clone()) {
                lines.push(format!(
                    "    {id}([\"{}: {}\"])",
                    mermaid_text(target_component),
                    mermaid_text(&name)
                ));
            }
            id
        };
        let from = node_id("n", &edge.from);
        if edge.element.trim().is_empty() {
            lines.push(format!("    {from} --> {to}"));
        } else {
            lines.push(format!("    {from} -->|\"{}\"| {to}", mermaid_text(&edge.element)));
        }
    }
    lines.join("\n")
}

// ---------------------------------------------------------------------------------------------------------------------
// The services.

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
/// its elements design, its screen and the state of it (none, prototype, finished, missing: a link to a screen that is
/// not there) with the screen builder's url, and its attached images.
fn get_outlines(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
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
                "fieldCount": field_count,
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
    Ok(out)
}

// hemp: dev-aide:outline/ScreenFlow
/// `get#HempScreenFlow`: the Screen Flow Diagram of a component (§7.2, H26): its outlines as nodes and their live
/// elements' targets as edges, as Mermaid in a Markdown code block for `markdown-view`, and the edges as rows for the
/// terminal (from, element, to, whether in another component).
fn get_screen_flow(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for name in names_in(&set, "outline") {
        let path = format!("outline/{name}.xml");
        let Some(outline) = catalog.outline(&set.component, &path) else {
            continue;
        };
        if outline.name != "screen-outline" {
            continue;
        }
        let summary = summarize(&outline, &set.component);
        nodes.push((name.clone(), catalog.title(&set.component, &path)));
        for (element, to) in summary.targets {
            edges.push(FlowEdge {
                from: name.clone(),
                element,
                to,
            });
        }
    }
    let rows: Vec<Json> = edges
        .iter()
        .map(|edge| {
            let from_title = nodes
                .iter()
                .find(|(name, _)| *name == edge.from)
                .map_or_else(|| edge.from.clone(), |(_, title)| title.clone());
            let external = edge.to.component.as_deref() != Some(set.component.as_str());
            json!({"from": edge.from, "fromTitle": from_title, "element": edge.element,
                "to": edge.to.to_string(), "toTitle": catalog.summary(&edge.to), "external": external})
        })
        .collect();
    let mermaid = flow_mermaid(&set.component, &nodes, &edges);
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("outlineCount".into(), Value::I64(nodes.len() as i64));
    out.insert("mermaid".into(), Value::string(&mermaid));
    out.insert(
        "markdown".into(),
        Value::string(if nodes.is_empty() {
            String::new()
        } else {
            format!("```mermaid\n{mermaid}\n```\n")
        }),
    );
    out.insert("edges".into(), json_value(&rows));
    Ok(out)
}

/// The screen files under `dir` (a component's directory) in its `screen/`, their paths in it, sorted.
fn screen_files(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![(dir.join("screen"), "screen".to_string())];
    while let Some((at, relative)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = format!("{relative}/{name}");
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                stack.push((entry.path(), path));
            } else if name.ends_with(".xml") {
                found.push(path);
                if found.len() >= SCREEN_FILES_LIMIT {
                    found.sort();
                    return found;
                }
            }
        }
    }
    found.sort();
    found
}

/// The set a screen is made in: `targetComponent` (`component` or `component@rootId`), the outline's own set when it
/// names none or names its component.
fn target_set(context: &Context, parameters: &Parameters, of: &Set) -> Result<Set, LibError> {
    let asked = text(parameters, "targetComponent");
    let (component, root_id) = match asked.trim().split_once('@') {
        Some((component, root_id)) => (component.to_string(), root_id.to_string()),
        None => (asked.trim().to_string(), String::new()),
    };
    if component.is_empty() || (component == of.component && (root_id.is_empty() || root_id == of.root_id)) {
        return Ok(of.clone());
    }
    find_set(context, &component, &root_id)
}

/// `get#HempScreenParents`: the screens a new screen may be made a subscreen of: the screen files of the component
/// `targetComponent` (the outline's set's when none), whose path has `term`, 50 at most.
fn get_screen_parents(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let of = set_of(&context, parameters)?;
    let target = target_set(&context, parameters, &of)?;
    let term = text(parameters, "term").trim().to_lowercase();
    let options: Vec<Json> = screen_files(&target.component_dir())
        .into_iter()
        .filter(|path| term.is_empty() || path.to_lowercase().contains(&term))
        .take(50)
        .map(|path| json!({"value": path, "label": path}))
        .collect();
    let mut out = Parameters::new();
    out.insert("options".into(), json_value(&options));
    out.insert("component".into(), Value::string(&target.component));
    Ok(out)
}

/// The image `name` of the outline of the parameters: its set, its path under `hemp/`, refused when it is no image of
/// that outline.
fn image_place(context: &Context, parameters: &Parameters) -> Result<(Set, String, String), LibError> {
    let set = set_of(context, parameters)?;
    let path = outline_path(&text(parameters, "outline"))?;
    let stem = name_of(&path).to_string();
    let name = text(parameters, "name");
    if !image_of(&stem, &name) {
        return Err(LibError::new(format!("{name} is no image of the outline {stem}")));
    }
    Ok((set, format!("outline/{name}"), name))
}

/// `get#HempOutlineImage`: an attached wireframe's bytes and content type, for the screen to send with the policy that
/// runs nothing in an SVG (as the Book's figures are sent).
fn get_outline_image(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let (set, path, name) = image_place(&context, parameters)?;
    let root = context.root(&set.root_id)?;
    let resolved = context.resolve(root, &set.relative(&path))?;
    let bytes = std::fs::read(&resolved.path).map_err(|err| LibError::new(format!("{name}: {err}")))?;
    let extension = name
        .rsplit_once('.')
        .map_or("", |(_, extension)| extension)
        .to_ascii_lowercase();
    let mut out = Parameters::new();
    out.insert("bytes".into(), Value::Bytes(bytes));
    out.insert("contentType".into(), Value::string(content_type(&extension)));
    out.insert("name".into(), Value::string(&name));
    Ok(out)
}

/// `create#HempOutline`: a Screen Outline, `outline/<name>.xml` (the name made from the title when none is given),
/// with its title.
fn create_outline(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let set = set_of(&context, parameters)?;
    let title = text(parameters, "title");
    if title.trim().is_empty() {
        return Err(LibError::new("an outline has a title"));
    }
    let name = nonempty(parameters, "name").unwrap_or_else(|| name_of_title(&title));
    let path = outline_path(&name)?;
    if read_file(&context, &set, &path)?.is_some() {
        return Err(LibError::new(format!(
            "{}:{} is there already",
            set.component,
            file_ref(&path)
        )));
    }
    let mut text_in = new_outline_text(&title);
    if let Some(description) = nonempty(parameters, "description") {
        text_in = set_outline_text(&text_in, None, Some(&description))?;
    }
    let mut out = changes::commit(
        &context,
        vec![FileChange::create(&set.root_id, &set.relative(&path), text_in)],
    )?;
    out.insert("name".into(), Value::string(name_of(&path)));
    out.insert(
        "reference".into(),
        Value::string(format!("{}:{}", set.component, file_ref(&path))),
    );
    Ok(out)
}

/// `update#HempOutline`: an outline's title and description, when given.
fn update_outline(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let new = set_outline_text(
        &loaded.text,
        opt(parameters, "title").as_deref(),
        opt(parameters, "description").as_deref(),
    )?;
    save(&context, &set, &path, &loaded, new)
}

/// `create#HempOutlineSection`: a section of the outline, below the section `after` or at the end.
fn create_section(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let id = fresh_id(&context, &set, &path, &loaded.text, 's')?;
    let new = add_section_text(
        &loaded.text,
        &id,
        &text(parameters, "title"),
        &text(parameters, "description"),
        nonempty(parameters, "after").as_deref(),
    )?;
    Ok(with_id(save(&context, &set, &path, &loaded, new)?, &id))
}

/// `update#HempOutlineSection`: a section's title and description, when given.
fn update_section(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let new = update_section_text(
        &loaded.text,
        &text(parameters, "itemId"),
        opt(parameters, "title").as_deref(),
        opt(parameters, "description").as_deref(),
    )?;
    save(&context, &set, &path, &loaded, new)
}

/// The element of the parameters: what was given of kind, label, shows, interaction and response.
fn element_input(parameters: &Parameters) -> ElementInput {
    ElementInput {
        kind: opt(parameters, "kind"),
        label: opt(parameters, "label"),
        shows: opt(parameters, "shows"),
        interaction: opt(parameters, "interaction"),
        response: opt(parameters, "response"),
    }
}

/// `create#HempOutlineElement`: an element of the section `sectionId`, below its element `after` or at its end.
fn create_element(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let id = fresh_id(&context, &set, &path, &loaded.text, 'e')?;
    let new = add_element_text(
        &loaded.text,
        &text(parameters, "sectionId"),
        nonempty(parameters, "after").as_deref(),
        &id,
        &element_input(parameters),
    )?;
    Ok(with_id(save(&context, &set, &path, &loaded, new)?, &id))
}

/// `update#HempOutlineElement`: an element's kind, label, shows, interaction and response, when given.
fn update_element(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let new = update_element_text(&loaded.text, &text(parameters, "itemId"), &element_input(parameters))?;
    save(&context, &set, &path, &loaded, new)
}

/// `create#HempOutlineField`: a field of the element `elementId`, below its field `after` or at its end.
fn create_field(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let id = fresh_id(&context, &set, &path, &loaded.text, 'f')?;
    let new = add_field_text(
        &loaded.text,
        &text(parameters, "elementId"),
        nonempty(parameters, "after").as_deref(),
        &id,
        &text(parameters, "label"),
        &text(parameters, "description"),
    )?;
    Ok(with_id(save(&context, &set, &path, &loaded, new)?, &id))
}

/// `update#HempOutlineField`: a field's label and description, when given.
fn update_field(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let new = update_field_text(
        &loaded.text,
        &text(parameters, "itemId"),
        opt(parameters, "label").as_deref(),
        opt(parameters, "description").as_deref(),
    )?;
    save(&context, &set, &path, &loaded, new)
}

/// `move#HempOutlineItem`: a section, element or field moved up or down (`direction`) among its live siblings.
fn move_outline_item(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let up = match text(parameters, "direction").trim() {
        "up" => true,
        "down" => false,
        other => return Err(LibError::new(format!("{other} is no direction: up or down"))),
    };
    let new = move_item_text(&loaded.text, &text(parameters, "itemId"), up)?;
    save(&context, &set, &path, &loaded, new)
}

// hemp: dev-aide:outline/Outlines
/// `create#HempOutlineScreen`: Create screen (§7.2, H20): the outline's screen made as a subscreen of `parentPath` (a
/// screen file of the component, `screen/MySite.xml`; the new one is `screen/MySite/<name>.xml`) in `targetComponent`
/// (the outline's own component by default), from the gallery's `archetype` (an empty screen for none) titled
/// `menuTitle` (the outline's title by default), with a box for each section and a form for each form or table
/// element; in one change set with the outline's `prototype` link to it, the screen's tag naming the outline, and each
/// form's `implements` link and tag. Refused while the outline's screen is there; a link to one that is gone is
/// replaced. Answers the screen's root, path, index id and the screen builder's url.
fn create_outline_screen(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let outline = outline_of(&loaded.text)?;
    let name = name_of(&path).to_string();
    let old = screen_link(&outline);
    if let Some(old) = &old {
        if screen_file(&context, &set, &old.artifact).is_some_and(|place| place.2) {
            return Err(LibError::new(format!(
                "{name} has its screen already: {}",
                old.artifact
            )));
        }
    }
    let target = target_set(&context, parameters, &set)?;
    let parent = text(parameters, "parentPath")
        .trim()
        .trim_start_matches('/')
        .to_string();
    let directory = parent
        .strip_suffix(".xml")
        .filter(|directory| directory.starts_with("screen/"))
        .filter(|directory| {
            !directory
                .split('/')
                .any(|segment| segment.is_empty() || segment == "." || segment == "..")
        })
        .ok_or_else(|| LibError::new("pick the screen it is a subscreen of: a screen file of the component"))?;
    let screen_name = nonempty(parameters, "name").unwrap_or_else(|| identifier(&name, false, "Outline"));
    if !crate::screens::valid_screen_name(&screen_name) {
        return Err(LibError::new("a screen name is letters, digits and _"));
    }
    let in_component = format!("{directory}/{screen_name}.xml");
    let (Some((parent_root, parent_relative)), Some((root_id, relative))) = (
        component_file(&context, &target, &target.component, &parent),
        component_file(&context, &target, &target.component, &in_component),
    ) else {
        return Err(LibError::new(format!("{} is not there", target.component)));
    };
    let parent_there = context
        .root(&parent_root)
        .and_then(|root| context.resolve(root, &parent_relative))
        .is_ok_and(|resolved| resolved.path.is_file());
    if !parent_there {
        return Err(LibError::new(format!("{parent} is no screen of {}", target.component)));
    }
    let location = format!("component://{}/{in_component}", target.component);
    let artifact = format!("screen:{location}");
    let title = nonempty(parameters, "menuTitle")
        .or_else(|| outline.attr("title").map(str::to_string))
        .unwrap_or_else(|| screen_name.clone());
    let base = crate::screens::archetype_text(&context, &text(parameters, "archetype"), &title)?;
    let reference = format!("{}:{}", set.component, file_ref(&path));
    let (screen_text, forms) = prototype_screen_text(&base, &outline, &reference, &location)?;
    let outline_text = with_prototype_text(&loaded.text, &set.component, &artifact, old.as_ref(), &forms)?;
    // the screen first, so the outline's save finds its tag
    let mut out = changes::commit(
        &context,
        vec![
            FileChange::create(&root_id, &relative, screen_text),
            FileChange::update(&set.root_id, &set.relative(&path), &loaded.hash, outline_text),
        ],
    )?;
    out.insert("rootId".into(), Value::string(&root_id));
    out.insert("path".into(), Value::string(&relative));
    out.insert("artifact".into(), Value::string(&artifact));
    out.insert("builderUrl".into(), Value::string(builder_url(&root_id, &relative)));
    Ok(out)
}

/// `finish#HempOutlineScreen`: Finish (§3.3): the outline's prototype made its `implements`, once its screen is there;
/// the screen's tag already names the outline.
fn finish_outline_screen(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let outline = outline_of(&loaded.text)?;
    let link = screen_link(&outline)
        .filter(|link| link.kind == "prototype")
        .ok_or_else(|| LibError::new("the outline has no prototype screen to finish: Create screen first"))?;
    if !screen_file(&context, &set, &link.artifact).is_some_and(|place| place.2) {
        return Err(LibError::new(format!(
            "its screen {} is not there: Create screen makes it again",
            link.artifact
        )));
    }
    let new = finish_text(&loaded.text)?;
    save(&context, &set, &path, &loaded, new)
}

/// The outline's screen and its text, for an element's link to a form or transition of it, and the screen's location.
fn screen_of(
    context: &Context,
    set: &Set,
    outline: &OutlineNode,
) -> Result<(String, String, Loaded, String), LibError> {
    let link =
        screen_link(outline).ok_or_else(|| LibError::new("the outline has no screen yet: Create screen first"))?;
    let (root_id, relative, exists) = screen_file(context, set, &link.artifact)
        .ok_or_else(|| LibError::new(format!("{} is in no component here", link.artifact)))?;
    let screen = (if exists {
        read_relative(context, &root_id, &relative)?
    } else {
        None
    })
    .ok_or_else(|| LibError::new(format!("its screen {} is not there", link.artifact)))?;
    let location = link
        .artifact
        .split_once(':')
        .map_or(String::new(), |(_, location)| location.to_string());
    Ok((root_id, relative, screen, location))
}

/// Link element and its undoing: the element `itemId`'s `implements` link to the form or transition `artifact` of the
/// outline's screen, with the reference of the element in that part's tag, added (`add`) or taken out, in one change
/// set.
fn element_part(ec: &ExecutionContext, parameters: &Parameters, add: bool) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, loaded) = edit_of(&context, parameters)?;
    let outline = outline_of(&loaded.text)?;
    let id = text(parameters, "itemId");
    live(&outline, &id, "element")?;
    let part = text(parameters, "artifact").trim().to_string();
    let (root_id, relative, screen, location) = screen_of(&context, &set, &outline)?;
    super::check_read(&text(parameters, "screenHash"), &screen, &relative)?;
    if add
        && !screen_parts(&screen.text, &location)?
            .iter()
            .any(|(value, _)| *value == part)
    {
        return Err(LibError::new(format!(
            "{part} is no form or transition of the outline's screen"
        )));
    }
    let target = LinkTarget::Artifact(part.clone());
    let new_outline = if add {
        add_link_text(&loaded.text, &set.component, Some(&id), "implements", &target)?
    } else {
        remove_link_text(&loaded.text, &set.component, Some(&id), "implements", &target)?
    };
    let reference = format!("{}:{}#{id}", set.component, file_ref(&path));
    let new_screen = tag_part_text(&screen.text, &location, &part, &reference, add)?;
    let mut writes = Vec::new();
    if new_screen != screen.text {
        writes.push(FileChange::update(&root_id, &relative, &screen.hash, new_screen));
    }
    writes.push(FileChange::update(
        &set.root_id,
        &set.relative(&path),
        &loaded.hash,
        new_outline,
    ));
    changes::commit(&context, writes)
}

// hemp: dev-aide:outline/Outlines
/// `link#HempOutlineElement`: Link element (§3.3, §3.4): the form or transition of the outline's screen made for an
/// element (`artifact`, its index id), as the element's optional `implements` link and the element's reference in its
/// tag, in one change set.
fn link_outline_element(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    element_part(ec, parameters, true)
}

/// `unlink#HempOutlineElement`: an element's `implements` link to a form or transition taken out, and its reference out
/// of that part's tag (the tag out when it names nothing else), in one change set.
fn unlink_outline_element(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    element_part(ec, parameters, false)
}

/// The bytes and file name of an upload parameter `file`: an uploaded file, or bytes with `fileName`.
fn upload_of(parameters: &Parameters) -> Result<(Vec<u8>, String), LibError> {
    match parameters.get("file") {
        Some(Value::Object(object)) => {
            let file = object
                .downcast::<moqui_core::web::multipart::UploadedFile>()
                .ok_or_else(|| LibError::new("choose the image to attach"))?;
            Ok((file.read_bytes()?, file.file_name.clone()))
        }
        Some(Value::Bytes(bytes)) => Ok((bytes.clone(), text(parameters, "fileName"))),
        _ => Err(LibError::new("choose the image to attach")),
    }
}

/// `upload#HempOutlineImage`: an attached wireframe (H20), an image drawn elsewhere kept beside its outline as
/// `outline/<Screen>.<ext>`, or `<Screen>-2.<ext>` and on for another state; PNG, JPEG, GIF, WebP or SVG, checked by its
/// first bytes, at most the editor's size limit; written as a save is (the root's confinement, the upstream lock, the
/// audit), never over another file.
fn upload_outline_image(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, _) = edit_of(&context, parameters)?;
    let stem = name_of(&path).to_string();
    let (bytes, file_name) = upload_of(parameters)?;
    if bytes.len() as u64 > context.settings.max_edit_bytes {
        return Err(LibError::new(format!(
            "the image is over {} bytes",
            context.settings.max_edit_bytes
        )));
    }
    let extension = image_extension(&file_name, &bytes)?;
    let name = next_image_name(&images_in(&set.hemp_dir().join("outline"), &stem), &stem, extension);
    let root = context.root(&set.root_id)?;
    let resolved = context.resolve(root, &set.relative(&format!("outline/{name}")))?;
    context.may_write(root, &resolved.relative)?;
    if resolved.path.exists() {
        return Err(LibError::new(format!("{} is there already", resolved.relative)));
    }
    crate::workspace::write_atomic(&resolved.path, &bytes)?;
    let hash = sha256(&bytes);
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_CREATE",
            root: &root.id,
            path: &resolved.relative,
            hash_after: Some(&hash),
            ..Write::default()
        },
    );
    let mut out = Parameters::new();
    out.insert("name".into(), Value::string(&name));
    out.insert("path".into(), Value::string(&resolved.relative));
    out.insert("hash".into(), Value::string(&hash));
    Ok(out)
}

/// `remove#HempOutlineImage`: an attached wireframe taken away (git has it), refused when it changed since it was read
/// (`hash`, when given).
fn remove_outline_image(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, name) = image_place(&context, parameters)?;
    let root = context.root(&set.root_id)?;
    let resolved = context.resolve(root, &set.relative(&path))?;
    context.may_write(root, &resolved.relative)?;
    let bytes = std::fs::read(&resolved.path).map_err(|err| LibError::new(format!("{name}: {err}")))?;
    let hash = sha256(&bytes);
    let asked = text(parameters, "hash");
    if !asked.trim().is_empty() && asked.trim() != hash {
        return Err(LibError::new(format!("{name} changed since it was read; reload")));
    }
    crate::workspace::unfenced(moqui_core::entity::fence::Effect::Resource, &resolved.relative)?;
    std::fs::remove_file(&resolved.path).map_err(|err| LibError::new(format!("{name}: {err}")))?;
    audit::record(
        &context.facade,
        &Write {
            action: "DAA_DELETE",
            root: &root.id,
            path: &resolved.relative,
            hash_before: Some(&hash),
            ..Write::default()
        },
    );
    let mut out = Parameters::new();
    out.insert("name".into(), Value::string(&name));
    Ok(out)
}

#[cfg(test)]
#[path = "outline_tests.rs"]
mod tests;
