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

//! `place#HempItem` (plans/archive/Dev-HEMP.md H41): an item of an ordered HEMP list put at a place, in one change of
//! its file, by a drag in a list or in a story's lanes. The arrows ([`super::story`], [`super::outline`],
//! [`super::process`], [`super::scenario`]) move an item by one place through the same [`text::put`].
//!
//! A place is the item it goes under and the item it comes after among those, as a tree view posts it, or only the row
//! before it in the list as it shows, as the lanes post it: then what it goes under is worked out from that row. The
//! items of most files are of fixed levels ([`LEVELS`]): a section of an outline, an element in a section, a field in
//! an element, and flat lists. A story has rules of its own ([`story`]).

pub(crate) mod story;
pub(crate) mod text;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::registry;
use moqui_lib::error::Error as LibError;
use moqui_lib::xml_edit::OutlineNode;

use super::changes::{self, FileChange};
use super::{at_path, find_id, given, outline_of, require_file, set_of};
use crate::tier::Tier;
use crate::workspace::{text as param, Context};
use text::{put, Spot, Unit};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(place_item), place_item)
}

/// The items of the files whose lists have an order, by the file's root element: each item's element, and the element it
/// goes under. A list of a file is the items of one element: a cut-over step never goes among the environments.
const LEVELS: &[(&str, &[(&str, &str)])] = &[
    (
        "screen-outline",
        &[
            ("section", "screen-outline"),
            ("element", "section"),
            ("field", "element"),
        ],
    ),
    ("process-outline", &[("step", "process-outline")]),
    ("system-interface", &[("field", "system-interface")]),
    ("test-scenario", &[("step", "test-scenario")]),
    ("graphic-design", &[("rule", "graphic-design")]),
    (
        "deployment-plan",
        &[
            ("environment", "deployment-plan"),
            ("migration", "deployment-plan"),
            ("step", "deployment-plan"),
        ],
    ),
];

/// Where a drag puts an item, by keys: the item it goes under (`None` when it is not said, `Some("")` at the top) and
/// the one before it (empty for the first; with neither, the first of those it is among).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place<'a> {
    pub parent: Option<&'a str>,
    pub previous: &'a str,
}

/// Whether `node` is a tombstone.
pub(crate) fn is_removed(node: &OutlineNode) -> bool {
    node.attr("removed") == Some("true")
}

/// Whether `node` is a row, or an alternate flow of rows, that a list does not show.
fn is_hidden(node: &OutlineNode) -> bool {
    is_removed(node) || (node.name == "alternate" && node.children.iter().all(is_removed))
}

/// What an element is called in a message.
fn called(name: &str) -> &str {
    match name {
        "migration" => "migration item",
        "rule" => "style rule",
        other => other,
    }
}

/// `a step`, `an environment`.
fn one(name: &str) -> String {
    let name = called(name);
    let article = if name.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    };
    format!("{article} {name}")
}

/// The parent's path and the index of `path` in it.
pub(crate) fn split(path: &[usize]) -> (&[usize], usize) {
    path.split_last()
        .map_or((&[][..], 0), |(index, parent)| (parent, *index))
}

/// Where an item goes among the children of `container`: after its child `previous`, or before the first of `rows`, its
/// children that are of the list, or in it when it has none; after its other children (a description, links) then.
pub(crate) fn spot_in(container: &OutlineNode, rows: &[usize], previous: Option<usize>) -> Spot {
    let child = |index: usize| {
        let mut path = container.path.clone();
        path.push(index);
        path
    };
    match (previous, rows.first(), container.children.len()) {
        (Some(previous), _, _) => Spot::After(child(previous)),
        (None, Some(first), _) => Spot::Before(child(*first)),
        (None, None, 0) => Spot::In(container.path.clone()),
        (None, None, count) => Spot::After(child(count - 1)),
    }
}

/// `text`, a file with a list of [`LEVELS`] or a story, with the item `key` put at `place`: the same text when it is
/// there already.
///
/// # Errors
///
/// Returns an error when the item is not there or is removed, or the place is none for it, saying where it may go.
pub(crate) fn place_text(text: &str, key: &str, place: Place<'_>) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    if outline.name == "process-story" {
        return story::place_row_text(text, key, place);
    }
    let levels = LEVELS
        .iter()
        .find(|(root, _)| *root == outline.name)
        .map(|(_, levels)| *levels)
        .ok_or_else(|| LibError::new(format!("the items of a {} have no order of their own", outline.name)))?;
    let parent_of = |name: &str| levels.iter().find(|(item, _)| *item == name).map(|(_, parent)| *parent);
    let item = |key: &str| {
        find_id(&outline, key)
            .filter(|node| parent_of(&node.name).is_some())
            .ok_or_else(|| LibError::new(format!("there is no item {key} in the file")))
    };
    let moved = item(key)?;
    if is_removed(moved) {
        return Err(LibError::new(format!("{key} is removed: restore it first")));
    }
    let under = parent_of(&moved.name).unwrap_or_default();
    let where_it_goes = || {
        if under == outline.name {
            format!(
                "{} goes only among the other {}s, under nothing",
                one(&moved.name),
                called(&moved.name)
            )
        } else {
            format!("{} goes in {}", one(&moved.name), one(under))
        }
    };
    let before = (!place.previous.is_empty()).then(|| item(place.previous)).transpose()?;
    if before.is_some_and(|before| before.path.starts_with(&moved.path)) {
        return Err(LibError::new(format!("{key} does not go after itself or in itself")));
    }
    // the row before, or the one of its kind that it is in
    let sibling = before.and_then(|before| {
        (0..=before.path.len())
            .rev()
            .filter_map(|length| at_path(&outline, &before.path[..length]))
            .find(|node| node.name == moved.name)
    });
    let holds = |node: &OutlineNode| at_path(&outline, split(&node.path).0).unwrap_or(&outline);
    let container = match (place.parent, sibling, before) {
        // after one of its kind that a list shows at its top, without what it is in
        (Some(""), Some(sibling), Some(before)) if sibling.path == before.path => holds(sibling),
        (Some(""), _, _) => &outline,
        (Some(parent), _, _) => {
            find_id(&outline, parent).ok_or_else(|| LibError::new(format!("there is no item {parent} in the file")))?
        }
        (None, Some(sibling), _) => holds(sibling),
        // right below the head of what it goes in
        (None, None, Some(before)) => before,
        (None, None, None) => holds(moved),
    };
    if container.name != under {
        return Err(LibError::new(where_it_goes()));
    }
    if is_removed(container) {
        return Err(LibError::new(format!(
            "{} is removed: restore it first",
            container.attr("id").unwrap_or_default()
        )));
    }
    let previous = match (sibling, before) {
        (Some(sibling), _) if split(&sibling.path).0 == container.path => Some(split(&sibling.path).1),
        (None, Some(before)) if before.path == container.path => None,
        (None, None) => None,
        (Some(_), _) => {
            return Err(LibError::new(format!(
                "{} is not in {}: it goes after one that is",
                place.previous,
                container.attr("id").unwrap_or("the file")
            )))
        }
        _ => return Err(LibError::new(where_it_goes())),
    };
    let rows: Vec<usize> = container
        .children
        .iter()
        .enumerate()
        .filter(|(_, node)| node.name == moved.name)
        .map(|(index, _)| index)
        .collect();
    let (parent, index) = split(&moved.path);
    let there = rows.iter().rev().find(|row| **row < index).copied();
    if parent == container.path && previous == there {
        return Ok(text.to_string());
    }
    put(
        text,
        &Unit {
            parent: parent.to_vec(),
            run: vec![index],
        },
        &spot_in(container, &rows, previous),
    )
}

/// Whether the child `index` of a story's flow is after `previous` already (or first of `rows` for `None`), with nothing
/// but tombstones between them: the lanes do not show those, so a row dropped where it was stays there.
fn stays(container: &OutlineNode, rows: &[usize], previous: Option<usize>, index: usize) -> bool {
    previous.is_none_or(|previous| previous < index)
        && rows
            .iter()
            .filter(|row| previous.is_none_or(|previous| **row > previous) && **row < index)
            .all(|row| is_hidden(&container.children[*row]))
}

// hemp: dev-aide:process/PlaceItem
/// `place#HempItem`: the item `itemId` (a story's row by its key) of the file `path` (`story/Fulfil`) put after the item
/// `previousSiblingId` (first for none) of those under `parentId` ([`place_text`]), and for a story's activity with
/// `actor` that actor made its first ([`story::first_actor_text`]), in one change of the file. The file's `hash` is
/// needed: a place is among the items as they were read. Nothing is written when it is there already.
fn place_item(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let set = set_of(&context, parameters)?;
    let named = param(parameters, "path");
    let path = format!("{}.xml", super::file_ref(named.trim()));
    if registry::file_of_path(&path).is_none() {
        return Err(LibError::new(format!("{named} is no HEMP file")));
    }
    let hash = param(parameters, "hash");
    if hash.trim().is_empty() {
        return Err(LibError::new("give the hash of the file as it was read"));
    }
    let loaded = require_file(&context, &set, &path)?;
    super::check_read(&hash, &loaded, &format!("{}:{}", set.component, super::file_ref(&path)))?;
    let key = param(parameters, "itemId");
    let parent = given(parameters, "parentId").then(|| param(parameters, "parentId"));
    let previous = param(parameters, "previousSiblingId");
    let mut new = place_text(
        &loaded.text,
        key.trim(),
        Place {
            parent: parent.as_deref().map(str::trim),
            previous: previous.trim(),
        },
    )?;
    if given(parameters, "actor") {
        new = story::first_actor_text(&new, key.trim(), &set.component, param(parameters, "actor").trim())?;
    }
    if new == loaded.text {
        return super::built::commit_or_none(&context, Vec::new());
    }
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
#[path = "tests.rs"]
mod tests;
