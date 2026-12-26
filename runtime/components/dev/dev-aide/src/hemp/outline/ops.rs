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

//! The operations on a Screen Outline's text (plans/Dev-HEMP.md §7.2): the outline's title and description, its
//! sections, their elements and the elements' fields, each added, edited and moved up and down among its live
//! siblings, one operation a submit given the hash the outline was read at.

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{Locator, Op, OutlineNode, Position};

use super::{edit_of, fresh_id, name_of, nonempty, opt, outline_path, save, with_id, ELEMENT_KINDS};
use crate::hemp::changes::{self, FileChange};
use crate::hemp::items::{add_item, new_file_text, set_child_text};
use crate::hemp::place::text::{put, Spot, Unit};
use crate::hemp::{
    apply, at_path, attr, child, esc, file_ref, find_id, name_of_title, outline_of, read_file, says_already, set_of,
};
use crate::tier::Tier;
use crate::workspace::{text, Context};

// hemp: dev-aide:outline/Outlines
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(create_outline), create_outline)?;
    registry.service_function(moqui_core::service_location!(update_outline), update_outline)?;
    registry.service_function(moqui_core::service_location!(create_section), create_section)?;
    registry.service_function(moqui_core::service_location!(update_section), update_section)?;
    registry.service_function(moqui_core::service_location!(create_element), create_element)?;
    registry.service_function(moqui_core::service_location!(update_element), update_element)?;
    registry.service_function(moqui_core::service_location!(create_field), create_field)?;
    registry.service_function(moqui_core::service_location!(update_field), update_field)?;
    registry.service_function(moqui_core::service_location!(move_outline_item), move_outline_item)
}

/// An element's text children in the schema's order, before its links and fields.
const ELEMENT_TEXTS: &[&str] = &["shows", "interaction", "response"];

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
pub(super) fn live<'a>(outline: &'a OutlineNode, id: &str, name: &str) -> Result<&'a OutlineNode, LibError> {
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
    // the lower of the two goes before the upper
    let (lower, upper) = if up { (node, other) } else { (other, node) };
    put(
        text,
        &Unit {
            parent: parent_path.to_vec(),
            run: lower.path.last().copied().into_iter().collect(),
        },
        &Spot::Before(upper.path.clone()),
    )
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
    if let Some(why) = crate::hemp::outline_name_refusal(name_of(&path)) {
        return Err(LibError::new(why));
    }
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

#[cfg(test)]
#[path = "ops_tests.rs"]
mod tests;
