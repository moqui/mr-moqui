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

//! A HEMP file whose root holds lists of items in the schema's order, one list a kind of item: a Graphic Design's style
//! rules, a Deployment and Migration Plan's environments, migration items and steps (plans/archive/Dev-HEMP.md H38).
//! The file's own operations (made with its title, its head changed, an item moved up and down) are those of
//! [`super::process`], given the file's [`Kind`]; here is what an item with several texts needs: each text put where
//! the schema orders it, and a new item at the end of its own list, not of the file.

use std::collections::BTreeMap;

use moqui_core::context::ExecutionContext;
use moqui_core::native::Parameters;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{Locator, Op, OutlineNode, Position};
use serde_json::{json, Value as Json};

use super::items::{live_item, opt, set_attribute};
use super::process::{self, Kind};
use super::read::{link_rows, Catalog};
use super::statements::file_path;
use super::{apply, at_path, attr, child, child_text, esc, find_id, outline_of, says_already, Set};
use crate::tier::Tier;
use crate::workspace::{text, Context};

/// A kind of item of these files.
// hemp: dev-aide:outline/DeploymentPlans dev-aide:outline/GraphicDesign
#[derive(Clone, Copy, Debug)]
pub(crate) struct Section {
    /// The file's kind, with this item's element, id letter and parameter.
    pub kind: &'static Kind,
    /// What the item is called in a message.
    pub what: &'static str,
    /// It is named by a title.
    pub title: bool,
    /// Its texts' elements in the schema's order; the first is what an item with no title is.
    pub texts: &'static [&'static str],
    /// It names who does it (`actors`).
    pub actors: bool,
}

/// What an item is given: each part when it is to be written.
#[derive(Clone, Debug, Default)]
pub(crate) struct Given {
    pub title: Option<String>,
    pub actors: Option<String>,
    /// Its texts, by element.
    pub texts: Vec<(&'static str, String)>,
}

impl Given {
    fn of(section: &Section, parameters: &Parameters) -> Self {
        Self {
            title: opt(parameters, "title").filter(|_| section.title),
            actors: opt(parameters, "actors").filter(|_| section.actors),
            texts: section
                .texts
                .iter()
                .filter_map(|name| Some((*name, opt(parameters, name)?)))
                .collect(),
        }
    }
}

/// The place of a new child named `name` among those of `node`, which `order` orders: after the last that is not
/// ordered after it, else first.
fn place_of(node: &OutlineNode, order: &[&str], name: &str) -> (Locator, Position) {
    let rank = |name: &str| order.iter().position(|other| *other == name);
    let own = rank(name);
    node.children
        .iter()
        .rev()
        .find(|other| rank(&other.name).is_some_and(|other| own.is_none_or(|own| other <= own)))
        .map_or_else(
            || (Locator::Path(node.path.clone()), Position::First),
            |before| (Locator::Path(before.path.clone()), Position::After),
        )
}

/// `text` with the child `name` of the item at `path` set to `value`, where the schema orders it (the item's texts,
/// then its links), or removed for an empty value. What it says already is left as it is written.
fn set_item_text(section: &Section, text: &str, path: &[usize], name: &str, value: &str) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = at_path(&outline, path).ok_or_else(|| LibError::new(format!("no element at {path:?}")))?;
    let value = value.trim();
    let op = match (child(node, name), value.is_empty()) {
        (Some(element), true) => Op::Remove {
            at: Locator::Path(element.path.clone()),
        },
        (None, true) => return Ok(text.to_string()),
        (Some(_), false) if says_already(node, name, value) => return Ok(text.to_string()),
        (Some(element), false) => Op::SetText {
            at: Locator::Path(element.path.clone()),
            text: value.to_string(),
        },
        (None, false) => {
            let (at, position) = place_of(node, section.texts, name);
            Op::Insert {
                at,
                position,
                xml: format!("<{name}>{}</{name}>", esc(value)),
            }
        }
    };
    apply(text, &[op])
}

/// Refuse a part given empty that the item is known by: its title, or for one without a title its first text.
fn refuse_unnamed(section: &Section, given: &Given, new: bool) -> Result<(), LibError> {
    let known_by = if section.title {
        given.title.as_deref()
    } else {
        let first = section.texts.first();
        given
            .texts
            .iter()
            .find(|(name, _)| Some(name) == first)
            .map(|(_, value)| value.as_str())
    };
    match known_by {
        Some(value) if !value.trim().is_empty() => Ok(()),
        None if !new => Ok(()),
        _ if section.title => Err(LibError::new(format!(
            "a {} has a title: say what it is of",
            section.what
        ))),
        _ => Err(LibError::new(format!("write the {}", section.what))),
    }
}

/// `text`, a file of the section's kind, with a new item `id` of what is `given`: below the item `after`, else at the
/// end of its own list.
///
/// # Errors
///
/// Returns an error when the item has no title (or no text, for one without), or `after` is no item of the list.
pub(crate) fn add_text(
    section: &Section,
    text: &str,
    id: &str,
    given: &Given,
    after: Option<&str>,
) -> Result<String, LibError> {
    refuse_unnamed(section, given, true)?;
    let element = section.kind.item;
    let mut xml = format!("<{element} id=\"{}\"", attr(id));
    for (name, value) in [("title", &given.title), ("actors", &given.actors)] {
        if let Some(value) = value.as_deref().map(words).filter(|value| !value.is_empty()) {
            xml.push_str(&format!(" {name}=\"{}\"", attr(&value)));
        }
    }
    let texts: String = section
        .texts
        .iter()
        .filter_map(|name| given.texts.iter().find(|(given, _)| given == name))
        .filter(|(_, value)| !value.trim().is_empty())
        .map(|(name, value)| format!("<{name}>{}</{name}>", esc(value.trim())))
        .collect();
    if texts.is_empty() {
        xml.push_str("/>");
    } else {
        xml.push_str(&format!(">{texts}</{element}>"));
    }
    let outline = outline_of(text)?;
    if outline.name != section.kind.root {
        return Err(LibError::new(format!(
            "the file is a {}, not a {}",
            outline.name, section.kind.root
        )));
    }
    let (at, position) = match after.filter(|after| !after.is_empty()) {
        Some(after) => {
            let node = find_id(&outline, after)
                .filter(|node| node.name == element)
                .ok_or_else(|| LibError::new(format!("no {} {after} in the file", section.what)))?;
            (Locator::Path(node.path.clone()), Position::After)
        }
        None => place_of(&outline, section.kind.order, element),
    };
    apply(text, &[Op::Insert { at, position, xml }])
}

/// `text` with the item `id` changed by what is `given`.
///
/// # Errors
///
/// Returns an error when the item is not there or is removed, or what it is known by is given empty.
pub(crate) fn update_text(section: &Section, text: &str, id: &str, given: &Given) -> Result<String, LibError> {
    refuse_unnamed(section, given, false)?;
    let path = {
        let outline = outline_of(text)?;
        let node = live_item(&outline, id)?;
        if node.name != section.kind.item {
            return Err(LibError::new(format!("{id} is no {}", section.what)));
        }
        node.path.clone()
    };
    let mut current = text.to_string();
    for (name, value) in [("title", &given.title), ("actors", &given.actors)] {
        if let Some(value) = value {
            current = set_attribute(&current, &path, name, &words(value))?;
        }
    }
    for (name, value) in &given.texts {
        current = set_item_text(section, &current, &path, name, value)?;
    }
    Ok(current)
}

/// `value` with its whitespace made single spaces.
fn words(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The items of the section in a file's `outline`, live and removed: number, id, reference, title, texts, tombstone,
/// who does it, and the item's links ([`link_rows`]) with how many of them are changed since.
pub(crate) fn rows(
    section: &Section,
    catalog: &Catalog<'_>,
    set: &Set,
    name: &str,
    outline: &OutlineNode,
) -> Vec<Json> {
    let mut number = 0;
    outline
        .children
        .iter()
        .filter(|node| node.name == section.kind.item)
        .map(|node| {
            let id = node.attr("id").unwrap_or_default();
            let removed = node.attr("removed") == Some("true");
            number += usize::from(!removed);
            let links = link_rows(catalog, node, &set.component);
            let mut row = json!({
                "number": number, "id": id, "what": section.what,
                "reference": format!("{}:{}/{name}#{id}", set.component, section.kind.dir),
                "title": node.attr("title").unwrap_or_default(), "removed": removed,
                "changed": links.iter().filter(|link| link["changed"] == json!(true)).count(),
                "links": links,
            });
            for text in section.texts {
                row[*text] = json!(child_text(node, text));
            }
            if section.actors {
                let actors = node.attr("actors").unwrap_or_default();
                row["actors"] = json!(actors);
                row["actorNames"] = json!(actors
                    .split_whitespace()
                    .map(|actor| catalog.actor_name(&set.component, actor))
                    .collect::<Vec<_>>()
                    .join(", "));
            }
            row
        })
        .collect()
}

/// `rows` of an item that is not removed, or with `removed` those that are.
pub(crate) fn only(rows: &[Json], removed: bool) -> Vec<Json> {
    rows.iter()
        .filter(|row| (row["removed"] == json!(true)) == removed)
        .cloned()
        .collect()
}

/// The file of `kind` a read asks for by its parameter, "" for none.
pub(crate) fn asked(kind: &Kind, parameters: &Parameters) -> Result<String, LibError> {
    let asked = text(parameters, kind.param);
    if asked.trim().is_empty() {
        return Ok(String::new());
    }
    let path = file_path(kind.dir, &asked, kind.what)?;
    Ok(super::file_ref(&path)
        .trim_start_matches(&format!("{}/", kind.dir))
        .to_string())
}

/// A file as read: its outline and hash, or for one that does not read a row that says so, the rest still listed
/// (AGENTS.md, failure tolerance).
type Read = Result<(OutlineNode, String), Json>;

/// The files of `kind` of the set, by name.
pub(crate) fn files(kind: &Kind, context: &Context, set: &Set) -> Result<BTreeMap<String, Read>, LibError> {
    let mut found = BTreeMap::new();
    for name in super::names_in(set, kind.dir) {
        let path = format!("{}/{name}.xml", kind.dir);
        let Some(loaded) = super::read_file(context, set, &path)? else {
            continue;
        };
        let read = outline_of(&loaded.text)
            .map(|outline| (outline, loaded.hash))
            .map_err(|err| {
                tracing::error!("HEMP {}: {}:{path} does not read: {err}", kind.what, set.component);
                json!({"name": name, "title": name, "error": err.to_string(), "itemCount": 0})
            });
        found.insert(name, read);
    }
    Ok(found)
}

/// A new item of a file, below the item `after` or at the end of its list; the answer's `id` names it.
pub(crate) fn create(
    section: &Section,
    ec: &ExecutionContext,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = process::file_edit(section.kind, &context, parameters)?;
    let id = edit.new_id(&context, section.kind.prefix)?;
    let given = Given::of(section, parameters);
    let after = text(parameters, "after");
    let new = add_text(section, edit.require()?, &id, &given, Some(after.trim()))?;
    let mut out = edit.save(&context, new)?;
    out.insert("id".into(), Value::string(id));
    Ok(out)
}

/// An item changed by what is given; nothing is written when nothing changed.
pub(crate) fn update(
    section: &Section,
    ec: &ExecutionContext,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = process::file_edit(section.kind, &context, parameters)?;
    let id = text(parameters, section.kind.item_param);
    let new = update_text(section, edit.require()?, &id, &Given::of(section, parameters))?;
    if new == edit.require()? {
        return super::built::commit_or_none(&context, Vec::new());
    }
    edit.save(&context, new)
}

#[cfg(test)]
#[path = "sections_tests.rs"]
mod tests;
