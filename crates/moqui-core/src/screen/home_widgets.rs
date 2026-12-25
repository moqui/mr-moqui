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

//! An app home's widgets (plans/archive/MR-Upgrade-Framework.md, Round 2; docs/ui/Qvt-Client.md, Home pins and recent records):
//! `saved-find-pins` and `recent-records` are written as the widgets they stand for when a screen is read, so every
//! render mode (qvt, server-static, html, the terminal, the text modes) draws them as it draws a section of links.
//!
//! - `saved-find-pins` is a section whose actions ask `org.moqui.ui.HomeServices.get#SavedFindPins` for the user's saved
//!   finds under `under` (a location prefix) that a screen under `screen-root` shows, with the count of each, and whose
//!   widgets are a link per pin to its screen (`link-base` and the pin's path) with its `formListFindId`.
//! - `recent-records` is a section whose actions ask `get#RecentRecords` for the records the user last opened in `app`
//!   whose screens under `screen-root` still show them to the user, and whose widgets are a link per record (`link-base`
//!   and its path, with its parameters).
//!
//! The attributes are checked here: an id is a name, a link base a relative path of names and `..`, a limit a number;
//! the text attributes go into the actions as string literals, never as code.

use moqui_lib::node::MNode;

use crate::context::Error;

/// The elements this module writes as other widgets.
pub const HOME_WIDGETS: [&str; 2] = ["saved-find-pins", "recent-records"];

/// Replace every `saved-find-pins`, `recent-records` and `custom-fields` under `node` with the widgets it stands for.
/// `location` names the screen in an error.
///
/// # Errors
///
/// An element with an attribute that is not of its form (an id that is no name, a link base with `${`, a limit that
/// is no number, a `saved-find-pins` with no `screen-root`, a `recent-records` with no `app` or `screen-root`, or a
/// `custom-fields` with no `entity-name` or `record`).
pub fn expand(node: &MNode, location: &str) -> Result<(), Error> {
    let children = node.children();
    for (index, child) in children.iter().enumerate() {
        let name = child.name();
        let made = match name.as_str() {
            "saved-find-pins" => Some(saved_find_pins(child, location)?),
            "recent-records" => Some(recent_records(child, location)?),
            super::custom_fields_widget::ELEMENT => Some(super::custom_fields_widget::section(child, location)?),
            _ => None,
        };
        match made {
            Some(section) => node.replace_child(index, section)?,
            None => expand(child, location)?,
        }
    }
    Ok(())
}

/// Whether `node` holds one of the [`HOME_WIDGETS`] or a `custom-fields`, so a caller can skip the walk's copy.
pub fn has_home_widgets(node: &MNode) -> bool {
    node.child_iter().any(|child| {
        let name = child.name_rc();
        HOME_WIDGETS.contains(&&*name) || *name == *super::custom_fields_widget::ELEMENT || has_home_widgets(&child)
    })
}

pub(super) fn problem(element: &MNode, location: &str, text: &str) -> Error {
    Error::new(format!("<{}> at {location}:{}: {text}", element.name(), element.line()))
}

/// An attribute that is a name (`[A-Za-z][A-Za-z0-9_]*`), else `default`.
pub(super) fn name_attr(element: &MNode, attr: &str, default: &str, location: &str) -> Result<String, Error> {
    let value = element.attribute(attr).unwrap_or_default();
    let value = if value.trim().is_empty() {
        default.to_string()
    } else {
        value.trim().to_string()
    };
    let mut chars = value.chars();
    let ok = chars.next().is_some_and(|first| first.is_ascii_alphabetic())
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    if ok {
        Ok(value)
    } else {
        Err(problem(element, location, &format!("{attr}=\"{value}\" is not a name")))
    }
}

/// `link-base`: a relative screen path of names, `.` and `..` (`..` by default), with no expression.
fn link_base(element: &MNode, location: &str) -> Result<String, Error> {
    let value = element.attribute("link-base").unwrap_or_default();
    let value = if value.trim().is_empty() {
        "..".to_string()
    } else {
        value.trim().trim_end_matches('/').to_string()
    };
    let ok = !value.is_empty()
        && value.split('/').all(|part| {
            part == ".."
                || part == "."
                || (!part.is_empty()
                    && part
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'))
        });
    if ok {
        Ok(value)
    } else {
        Err(problem(
            element,
            location,
            &format!("link-base=\"{value}\" is not a relative path of screen names and .."),
        ))
    }
}

fn number_attr(element: &MNode, attr: &str, default: u32, location: &str) -> Result<u32, Error> {
    match element.attribute(attr).filter(|value| !value.trim().is_empty()) {
        None => Ok(default),
        Some(value) => value
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|number| (1..=100).contains(number))
            .ok_or_else(|| {
                problem(
                    element,
                    location,
                    &format!("{attr}=\"{value}\" is not a number from 1 to 100"),
                )
            }),
    }
}

/// A text attribute as a JavaScript string literal (JSON), never code. A `$` is an escape in it, as what expands the text
/// is called with it: the screen lint takes `"${` for a Groovy string.
pub(super) fn literal(element: &MNode, attr: &str) -> String {
    let text = element.attribute(attr).unwrap_or_default().trim().to_string();
    serde_json::Value::String(text).to_string().replace('$', "\\u0024")
}

/// The section a home widget is: its actions set `list` from `call`, its widgets are a container of `id` with the
/// title (and under it "None yet" while the list is empty) and a section-iterate of `entry` whose widgets `link` makes.
fn section(element: &MNode, id: &str, style: &str, list: &str, call: &str, entry: &str, link: MNode) -> MNode {
    let section = MNode::new("section");
    section.set_attribute("name", id);
    let actions = section.append("actions");
    let set = actions.append("set");
    set.set_attribute("field", list);
    set.set_attribute("from", call);
    let widgets = section.append("widgets");
    let container = widgets.append("container");
    container.set_attribute("id", id);
    container.set_attribute("style", style);
    let title = element.attribute("title").unwrap_or_default();
    if !title.trim().is_empty() {
        let label = container.append("label");
        label.set_attribute("text", title.trim());
        label.set_attribute("type", "strong");
        // under its title an empty list says so, rather than a heading with nothing under it (a new user's home)
        let none = container.append("label");
        none.set_attribute("text", "None yet");
        none.set_attribute("type", "span");
        none.set_attribute("style", "m-muted");
        none.set_attribute("condition", format!("!{list}?.length"));
    }
    let iterate = container.append("section-iterate");
    iterate.set_attribute("name", format!("{id}Items"));
    iterate.set_attribute("list", list);
    iterate.set_attribute("entry", entry);
    iterate.append("widgets").append_node(link);
    section
}

fn saved_find_pins(element: &MNode, location: &str) -> Result<MNode, Error> {
    let id = name_attr(element, "id", "SavedFindPins", location)?;
    let base = link_base(element, location)?;
    let limit = number_attr(element, "limit", 12, location)?;
    if element
        .attribute("screen-root")
        .is_none_or(|root| root.trim().is_empty())
    {
        return Err(problem(
            element,
            location,
            "screen-root (the location the pins' paths are under) is required",
        ));
    }
    let counts = !element.attribute_is("counts", "false");
    let call = format!(
        "ec.service.sync().name('org.moqui.ui.HomeServices.get#SavedFindPins').parameters({{screenRoot: {}, under: {}, limit: {limit}, \
         counts: {counts}}}).call()?.pins ?? []",
        literal(element, "screen-root"),
        literal(element, "under"),
    );
    let link = MNode::new("link");
    link.set_attribute("url", format!("{base}/${{pin.path}}"));
    link.set_attribute("text", "${pin.label}${pin.count == null ? '' : ' ' + pin.count}");
    link.set_attribute("parameter-map", "{formListFindId: pin.formListFindId}");
    link.set_attribute("link-type", "anchor-button");
    link.set_attribute("btn-type", "default");
    Ok(section(
        element,
        &id,
        "m-home-pins",
        &format!("{id}List"),
        &call,
        "pin",
        link,
    ))
}

fn recent_records(element: &MNode, location: &str) -> Result<MNode, Error> {
    let id = name_attr(element, "id", "RecentRecords", location)?;
    let base = link_base(element, location)?;
    let limit = number_attr(element, "limit", 10, location)?;
    let app = name_attr(element, "app", "", location).map_err(|_| {
        problem(
            element,
            location,
            "app (the name of the app under the apps root) is required, a name",
        )
    })?;
    if element
        .attribute("screen-root")
        .is_none_or(|root| root.trim().is_empty())
    {
        return Err(problem(
            element,
            location,
            "screen-root (the location of the app's root, whose screens show the records) is required",
        ));
    }
    let call = format!(
        "ec.service.sync().name('org.moqui.ui.HomeServices.get#RecentRecords').parameters({{app: {}, screenRoot: {}, limit: {limit}}}).call()?.records ?? []",
        serde_json::Value::String(app),
        literal(element, "screen-root"),
    );
    let link = MNode::new("link");
    link.set_attribute("url", format!("{base}/${{record.path}}"));
    link.set_attribute("text", "${record.title}");
    link.set_attribute("parameter-map", "record.parameters");
    link.set_attribute("link-type", "anchor");
    Ok(section(
        element,
        &id,
        "m-home-recent",
        &format!("{id}List"),
        &call,
        "record",
        link,
    ))
}

#[cfg(test)]
#[path = "home_widgets_tests.rs"]
mod tests;
