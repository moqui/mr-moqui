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

//! HEMP links (plans/archive/Dev-HEMP.md §3.3): adding and removing a `<link>` under an item, validated by the registry
//! ([`registry::link_type`] for the item's kind, and the target's attribute and kind), the Objectives of an activity
//! dialog (which writes `business-case.xml`), and the rewrite of every link and tag that names something moved or
//! renamed ([`Remap`], §3.2): in the HEMP files of every set in scope (`ref`, `detail`, `actors`, a file's named
//! artifact, a board's `hemp:` links) and in the implementation files' tags (§3.4), which the index knows for an
//! indexed set and a scan of the component finds for one that is not.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::{self, registry, Reference};
use moqui_devkit::index;
use moqui_devkit::index::hemp::{code_location, is_doc_page, page_location, tag_lines, written_page};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::{Locator, Op, OutlineNode, Position};

use super::changes::{self, FileChange};
use super::{
    apply, attr, find_id, outline_of, qualified, read_file, read_only_reason, require_file, scope, set_of, written, Set,
};
use crate::tier::Tier;
use crate::workspace::{text, Context};

// hemp: dev-aide:outline/StoryEditor dev-aide:outline/Statements dev-aide:outline/BusinessCase
// hemp: dev-aide:outline/Experience dev-aide:process/ChangeSetCommit
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(add_link), add_link)?;
    registry.service_function(moqui_core::service_location!(remove_link), remove_link)?;
    registry.service_function(
        moqui_core::service_location!(set_activity_objectives),
        set_activity_objectives,
    )
}

// ---------------------------------------------------------------------------------------------------------------------
// The kind of an item, and the target of a link.

/// The kind of the item `id` (the file's own kind with no id) in a file of the root element `root` whose outline is
/// `outline`, or `None` when the file has no such item.
pub(crate) fn kind_in(outline: &OutlineNode, id: Option<&str>) -> Option<&'static str> {
    let file = registry::file_of_root(&outline.name)?;
    let Some(id) = id else {
        return Some(file.kind);
    };
    if file.kind == "actors" {
        return outline
            .children
            .iter()
            .any(|actor| actor.name == "actor" && actor.attr("name").map(hemp::actor_id).as_deref() == Some(id))
            .then_some("actor");
    }
    let node = find_id(outline, id)?;
    registry::item_of_element(&outline.name, &node.name).map(|item| item.kind)
}

/// The kinds a reference may name by its form alone: its file's kind, or its id letter's kinds in that file (an
/// overlap and a gap share theirs).
pub(crate) fn kinds_of(reference: &Reference) -> Vec<&'static str> {
    let Some(file) = registry::file_of_path(&format!("{}.xml", reference.path)) else {
        return Vec::new();
    };
    let Some(id) = &reference.id else {
        return vec![file.kind];
    };
    let letter = id.chars().next();
    registry::ITEMS
        .iter()
        .filter(|item| item.root == file.root)
        .filter(|item| match item.prefix {
            Some(prefix) => letter == Some(prefix),
            None => true,
        })
        .map(|item| item.kind)
        .collect()
}

/// What a `<link>` points to: its one attribute and value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LinkTarget {
    /// A HEMP item or file (`ref`).
    Ref(String),
    /// An implementation artifact by its index id (`artifact`).
    Artifact(String),
    /// A file of the component, or a Rust file of the framework's crates (`file`).
    File(String),
}

impl LinkTarget {
    fn attribute(&self) -> (&'static str, &str) {
        match self {
            Self::Ref(value) => ("ref", value),
            Self::Artifact(value) => ("artifact", value),
            Self::File(value) => ("file", value),
        }
    }

    /// The target of the parameters `ref`, `artifact` and `file`: exactly one of them.
    pub(crate) fn of(parameters: &Parameters) -> Result<Self, LibError> {
        let given: Vec<LinkTarget> = [
            ("ref", Self::Ref as fn(String) -> Self),
            ("artifact", Self::Artifact),
            ("file", Self::File),
        ]
        .into_iter()
        .filter_map(|(name, make)| {
            let value = text(parameters, name);
            (!value.trim().is_empty()).then(|| make(value.trim().to_string()))
        })
        .collect();
        match <[LinkTarget; 1]>::try_from(given) {
            Ok([one]) => Ok(one),
            Err(_) => Err(LibError::new("a link has one of ref, artifact and file")),
        }
    }
}

/// Why a link of the type `name` from an item of the kind `from` may not point to `target`, or the registry row when it
/// may (§3.3): the type is allowed from that kind, the target is in the attribute the type takes, and a HEMP target is
/// of a kind the type names; `actors` and `detail` are an activity's attributes, never a `<link>`.
pub(crate) fn link_allowed(
    name: &str,
    from: &str,
    target: &LinkTarget,
) -> Result<&'static registry::LinkType, LibError> {
    if matches!(name, "actors" | "detail" | "drawn" | "tag") {
        return Err(LibError::new(format!(
            "a {name} link is not written as a <link>: {}",
            match name {
                "actors" => "an activity's actors are its row's",
                "detail" => "set an activity's detailed story",
                "drawn" => "a board's element links on the board",
                _ => "a tag is written in the implementation file",
            }
        )));
    }
    let Some(link) = registry::link_type(name, from) else {
        let from_kinds: BTreeSet<&str> = registry::LINKS
            .iter()
            .filter(|link| link.name == name)
            .flat_map(|link| link.from.iter().copied())
            .collect();
        return Err(LibError::new(if from_kinds.is_empty() {
            format!("no link type is named {name}")
        } else {
            format!(
                "a {name} link may not be written from {from}, only from {}",
                from_kinds.into_iter().collect::<Vec<_>>().join(", ")
            )
        }));
    };
    match (link.to, target) {
        (registry::Target::Hemp(kinds), LinkTarget::Ref(written)) => {
            let reference =
                Reference::parse(written).ok_or_else(|| LibError::new(format!("{written} is not a HEMP reference")))?;
            let of = kinds_of(&reference);
            if !of.iter().any(|kind| kinds.contains(kind)) {
                return Err(LibError::new(format!(
                    "a {name} link goes to {}, and {written} is {}",
                    kinds.join(" or "),
                    if of.is_empty() {
                        "no HEMP item".to_string()
                    } else {
                        of.join(" or ")
                    }
                )));
            }
        }
        (registry::Target::Any, LinkTarget::Ref(written)) => {
            Reference::parse(written).ok_or_else(|| LibError::new(format!("{written} is not a HEMP reference")))?;
        }
        (registry::Target::Artifact(_) | registry::Target::Any, LinkTarget::Artifact(id)) => {
            let kind = id.split_once(':').map_or("", |(kind, _)| kind);
            if let registry::Target::Artifact(kinds) = link.to {
                if !kinds.contains(&kind) {
                    return Err(LibError::new(format!(
                        "a {name} link from {from} goes to {}, and {id} is {}",
                        kinds.join(" or "),
                        if kind.is_empty() { "no artifact id" } else { kind }
                    )));
                }
            }
        }
        (registry::Target::File, LinkTarget::File(path)) => {
            if code_location("", path).is_none() {
                return Err(LibError::new(format!(
                    "{path} is not a path in the component, nor crate://<crate>/src/<path>.rs"
                )));
            }
        }
        (registry::Target::Page, LinkTarget::File(path)) => {
            if page_location("", path).is_none() {
                return Err(LibError::new(format!(
                    "{path} is not a page: a Markdown file of a component's docs/, but plans"
                )));
            }
        }
        (to, _) => {
            return Err(LibError::new(format!(
                "a {name} link takes {}",
                match to {
                    registry::Target::Hemp(_) => "ref",
                    registry::Target::Artifact(_) => "artifact",
                    registry::Target::File | registry::Target::Page => "file",
                    registry::Target::Any => "ref or artifact",
                }
            )))
        }
    }
    Ok(link)
}

// ---------------------------------------------------------------------------------------------------------------------
// Adding and removing a link, on a file's text.

/// The children an item's links come after, in the schema's order (a review item's links come first).
const BEFORE_LINKS: &[&str] = &[
    "description",
    "condition",
    "action",
    "text",
    "reason",
    "check",
    "shows",
    "interaction",
    "response",
];

/// The element of the item `id`, or the root for `None`.
fn item_node<'a>(outline: &'a OutlineNode, id: Option<&str>) -> Result<&'a OutlineNode, LibError> {
    match id {
        None => Ok(outline),
        Some(id) => find_id(outline, id).ok_or_else(|| LibError::new(format!("no item {id} in the file"))),
    }
}

/// Whether `link` (a `<link>` element in a file of `component`) is of the type `name` to `target`.
fn is_link_to(link: &OutlineNode, name: &str, target: &LinkTarget, component: &str) -> bool {
    if link.name != "link" || link.attr("type").map(str::trim) != Some(name) {
        return false;
    }
    match target {
        LinkTarget::Ref(written) => match (link.attr("ref"), qualified(written, component)) {
            (Some(have), Some(want)) => qualified(have, component).as_ref() == Some(&want),
            _ => false,
        },
        LinkTarget::Artifact(id) => link.attr("artifact").map(str::trim) == Some(id.as_str()),
        LinkTarget::File(path) => {
            let Some(have) = link.attr("file").map(str::trim) else {
                return false;
            };
            // a page may be written with its component or without it
            have.trim_start_matches('/') == path.trim_start_matches('/')
                || page_location(component, have)
                    .is_some_and(|page| page_location(component, path).as_ref() == Some(&page))
        }
    }
}

/// `text`, a HEMP file of `component`, with a link of the type `name` to `target` under the item `id` (the file's root
/// for `None`), validated by the registry ([`link_allowed`]).
///
/// # Errors
///
/// Returns an error when the item is not there, the link may not be written there, or it is there already.
pub(crate) fn add_link_text(
    text: &str,
    component: &str,
    id: Option<&str>,
    name: &str,
    target: &LinkTarget,
) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = item_node(&outline, id)?;
    if node.attr("removed") == Some("true") {
        return Err(LibError::new(format!(
            "{} is removed: restore it first",
            id.unwrap_or("the file")
        )));
    }
    let from = kind_in(&outline, id).ok_or_else(|| LibError::new("the item is of no HEMP kind"))?;
    link_allowed(name, from, target)?;
    if node
        .children
        .iter()
        .any(|link| is_link_to(link, name, target, component))
    {
        return Err(LibError::new(format!("the {name} link is there already")));
    }
    let (attribute, value) = target.attribute();
    let value = match target {
        // a reference into this component is written without it (§3.1)
        LinkTarget::Ref(value) => qualified(value, component).map_or_else(|| value.clone(), |r| written(&r, component)),
        // and so is a page of it
        LinkTarget::File(path) => {
            page_location(component, path).map_or_else(|| path.clone(), |page| written_page(component, &page))
        }
        LinkTarget::Artifact(_) => value.to_string(),
    };
    let xml = format!("<link type=\"{}\" {attribute}=\"{}\"/>", attr(name), attr(&value));
    let last_link = node.children.iter().rposition(|child| child.name == "link");
    let before = node
        .children
        .iter()
        .rposition(|child| BEFORE_LINKS.contains(&child.name.as_str()));
    let op = match (last_link, before) {
        (Some(at), _) => Op::Insert {
            at: Locator::Path(node.children[at].path.clone()),
            position: Position::After,
            xml,
        },
        (None, Some(at)) if node.name != "item" => Op::Insert {
            at: Locator::Path(node.children[at].path.clone()),
            position: Position::After,
            xml,
        },
        _ => Op::Insert {
            at: Locator::Path(node.path.clone()),
            position: Position::First,
            xml,
        },
    };
    apply(text, &[op])
}

/// Whether the item `id` (the file's root for `None`) of a file of `component` whose outline is `outline` has a link of
/// the type `name` to `target`.
///
/// # Errors
///
/// Returns an error when the item is not there.
pub(crate) fn has_link(
    outline: &OutlineNode,
    component: &str,
    id: Option<&str>,
    name: &str,
    target: &LinkTarget,
) -> Result<bool, LibError> {
    let node = item_node(outline, id)?;
    Ok(node
        .children
        .iter()
        .any(|link| is_link_to(link, name, target, component)))
}

/// `text` without the link of the type `name` to `target` under the item `id` (the root for `None`).
///
/// # Errors
///
/// Returns an error when there is no such link.
pub(crate) fn remove_link_text(
    text: &str,
    component: &str,
    id: Option<&str>,
    name: &str,
    target: &LinkTarget,
) -> Result<String, LibError> {
    let outline = outline_of(text)?;
    let node = item_node(&outline, id)?;
    let link = node
        .children
        .iter()
        .find(|link| is_link_to(link, name, target, component))
        .ok_or_else(|| LibError::new(format!("there is no such {name} link")))?;
    apply(
        text,
        &[Op::Remove {
            at: Locator::Path(link.path.clone()),
        }],
    )
}

/// `text`, a business case of `component`, with exactly the objectives `chosen` linked to `activity` (a reference with
/// its component): an objective link added to each chosen one that lacks it and removed from each other.
///
/// # Errors
///
/// Returns an error when a chosen objective is not there or is removed.
pub(crate) fn set_objectives_text(
    text: &str,
    component: &str,
    activity: &Reference,
    chosen: &[String],
) -> Result<String, LibError> {
    let target = LinkTarget::Ref(activity.to_string());
    let mut current = text.to_string();
    let outline = outline_of(&current)?;
    for id in chosen {
        let node = find_id(&outline, id)
            .filter(|node| node.name == "objective")
            .ok_or_else(|| LibError::new(format!("no objective {id}")))?;
        if node.attr("removed") == Some("true") {
            return Err(LibError::new(format!("objective {id} is removed")));
        }
    }
    let mut objectives = Vec::new();
    let mut stack = vec![&outline];
    while let Some(node) = stack.pop() {
        for item in &node.children {
            if item.name == "objective" {
                if let Some(id) = item.attr("id") {
                    let linked = item
                        .children
                        .iter()
                        .any(|link| is_link_to(link, "objective", &target, component));
                    objectives.push((id.to_string(), linked));
                }
                stack.push(item);
            }
        }
    }
    for (id, linked) in objectives {
        let wanted = chosen.contains(&id);
        if wanted && !linked {
            current = add_link_text(&current, component, Some(&id), "objective", &target)?;
        } else if !wanted && linked {
            current = remove_link_text(&current, component, Some(&id), "objective", &target)?;
        }
    }
    Ok(current)
}

// ---------------------------------------------------------------------------------------------------------------------
// The rewrite of links and tags to what moved (§3.2).

/// The `file` of a `documents` link in a file of the component `from` as one of the component `to` writes it, or `None`
/// when it is the same: a page is named by its path in its own component's files only. `link` is the `<link>` element.
pub(crate) fn moved_page(link: &OutlineNode, from: &str, to: &str) -> Option<String> {
    let have = link.attr("file").filter(|_| link.attr("type") == Some("documents"))?;
    let moved = written_page(to, &page_location(from, have)?);
    (moved != have).then_some(moved)
}

/// Where moved or renamed items went: each pair from an old reference to its new one, both with their component. A
/// pair without an id is a file's: every item of the old file is at the new file with its id.
#[derive(Clone, Debug, Default)]
pub(crate) struct Remap {
    pairs: Vec<(Reference, Reference)>,
}

impl Remap {
    pub(crate) fn add(&mut self, from: Reference, to: Reference) {
        if from != to {
            self.pairs.push((from, to));
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    pub(crate) fn pairs(&self) -> &[(Reference, Reference)] {
        &self.pairs
    }

    /// Where `reference` (with its component) is now, or `None` when it did not move. An item's own pair goes before
    /// its file's.
    pub(crate) fn map(&self, reference: &Reference) -> Option<Reference> {
        if reference.id.is_some() {
            if let Some((_, to)) = self.pairs.iter().find(|(from, _)| from == reference) {
                return Some(to.clone());
            }
        }
        self.pairs
            .iter()
            .find(|(from, _)| from.id.is_none() && from.component == reference.component && from.path == reference.path)
            .map(|(_, to)| Reference {
                component: to.component.clone(),
                path: to.path.clone(),
                id: reference.id.clone(),
            })
    }
}

/// `written`, a reference in a file of `component`, rewritten by `remap` as a HEMP file writes one (§3.1: without the
/// component when it is the file's own), or `None` when it did not move.
fn remapped(written_as: &str, component: &str, remap: &Remap) -> Option<String> {
    let reference = Reference::parse(written_as)?;
    let to = remap.map(&reference.qualified(component))?;
    Some(written(&to, component))
}

/// An `actors` token (`Packer`, `other:Packer`) in a file of `component`, rewritten by `remap`, or `None`.
fn remapped_actor(token: &str, component: &str, remap: &Remap) -> Option<String> {
    let (owner, name) = match token.split_once(':') {
        Some((owner, name)) => (Some(owner), name),
        None => (None, token),
    };
    let reference = Reference {
        component: Some(owner.unwrap_or(component).to_string()),
        path: "actors".to_string(),
        id: Some(hemp::actor_id(name)),
    };
    let to = remap.map(&reference)?;
    let id = to.id.clone().unwrap_or_default();
    Some(match (owner, to.component.as_deref()) {
        (None, Some(owner)) if owner == component => id,
        (_, Some(owner)) => format!("{owner}:{id}"),
        _ => id,
    })
}

/// The `actors` of an activity in a file of `component`, each token `remap` moves rewritten, separated by one space.
pub(crate) fn remapped_actors(actors: &str, component: &str, remap: &Remap) -> String {
    actors
        .split_whitespace()
        .map(|token| remapped_actor(token, component, remap).unwrap_or_else(|| token.to_string()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `text`, a HEMP XML file of `component`, with every reference `remap` moves rewritten: links' `ref`, activities'
/// `detail`, the `actors` of activities and of a deployment's steps, and the artifact the file is named for (an
/// analysis's story, an experience story's actor). `None` when nothing in it moved.
///
/// # Errors
///
/// Returns an error when the text does not parse.
pub(crate) fn rewrite_xml(text: &str, component: &str, remap: &Remap) -> Result<Option<String>, LibError> {
    if remap.is_empty() {
        return Ok(None);
    }
    let outline = outline_of(text)?;
    let mut ops = Vec::new();
    let mut set = |node: &OutlineNode, name: &str, value: String| {
        ops.push(Op::SetAttribute {
            at: Locator::Path(node.path.clone()),
            name: name.to_string(),
            value,
        });
    };
    if let Some(file) = registry::file_of_root(&outline.name) {
        match file.names {
            Some("actor") => {
                if let Some(to) = outline
                    .attr("actor")
                    .and_then(|actor| remapped_actor(actor, component, remap))
                {
                    set(&outline, "actor", to);
                }
            }
            Some(names) => {
                if let Some(to) = outline.attr(names).and_then(|story| remapped(story, component, remap)) {
                    set(&outline, names, to);
                }
            }
            None => {}
        }
    }
    let mut stack = vec![&outline];
    while let Some(node) = stack.pop() {
        match node.name.as_str() {
            "link" => {
                if let Some(to) = node.attr("ref").and_then(|value| remapped(value, component, remap)) {
                    set(node, "ref", to);
                }
            }
            "activity" | "step" => {
                if let Some(to) = node.attr("detail").and_then(|value| remapped(value, component, remap)) {
                    set(node, "detail", to);
                }
                if let Some(actors) = node.attr("actors") {
                    let joined = remapped_actors(actors, component, remap);
                    if joined != actors.split_whitespace().collect::<Vec<_>>().join(" ") {
                        set(node, "actors", joined);
                    }
                }
            }
            _ => {}
        }
        stack.extend(node.children.iter());
    }
    if ops.is_empty() {
        return Ok(None);
    }
    apply(text, &ops).map(Some)
}

/// Whether `ch` may be in a reference as a tag or a board writes it.
fn reference_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.' | ':' | '/' | '#')
}

/// `text` with every reference after a `hemp:` that `remap` moves rewritten, each written with its component as a tag
/// (§3.4) or a board's link (H24) always is: a tag's references up to the end of its line, a board's link up to its
/// quote. `None` when nothing in it moved.
pub(crate) fn rewrite_tokens(text: &str, remap: &Remap) -> Option<String> {
    if remap.is_empty() || !text.contains("hemp:") {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    let mut rest = text;
    while let Some(at) = rest.find("hemp:") {
        let after = at + "hemp:".len();
        out.push_str(&rest[..after]);
        rest = &rest[after..];
        // the references after it: words of reference characters separated by spaces or commas, on its line
        loop {
            let spaces = rest
                .char_indices()
                .find(|(_, ch)| !(*ch == ' ' || *ch == '\t' || *ch == ','))
                .map_or(rest.len(), |(at, _)| at);
            out.push_str(&rest[..spaces]);
            rest = &rest[spaces..];
            let end = rest
                .char_indices()
                .find(|(_, ch)| !reference_char(*ch))
                .map_or(rest.len(), |(at, _)| at);
            if end == 0 {
                break;
            }
            let word = &rest[..end];
            let moved = Reference::parse(word)
                .filter(|reference| reference.component.is_some())
                .and_then(|reference| remap.map(&reference));
            match moved {
                Some(to) => {
                    out.push_str(&to.to_string());
                    changed = true;
                }
                None => out.push_str(word),
            }
            rest = &rest[end..];
        }
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// What a rewrite found: the changes, and the files it did not rewrite, each with why: one the user may not write (an
/// upstream file under the lock), where the alias keeps the old link resolving, or one that does not read.
#[derive(Debug, Default)]
pub(crate) struct Rewrites {
    pub changes: Vec<FileChange>,
    pub skipped: Vec<String>,
}

/// The files that name what `remap` moves, rewritten: every HEMP file and board of the sets in `scope` (but those in
/// `own`, which the operation writes itself), and the implementation files with a tag naming one of `ids` (the index
/// ids of the items moved): the index's for the indexed sets in scope when it is built (not in a component a set of the
/// operation's root stands for), and a scan of the component of each other set. A file that does not read, or is not
/// UTF-8 text, is skipped with why rather than ending the operation (one independent file, AGENTS.md).
pub(crate) fn rewrite_everywhere(
    context: &Context,
    of: &Set,
    remap: &Remap,
    ids: &[String],
    own: &[(String, String)],
) -> Result<Rewrites, LibError> {
    let mut found = Rewrites::default();
    if remap.is_empty() {
        return Ok(found);
    }
    let sets = scope(context, of);
    let mut seen: HashSet<(String, String)> = own.iter().cloned().collect();
    for set in &sets {
        let writable = read_only_reason(context, set).is_none();
        for path in super::hemp_files(set) {
            let relative = set.relative(&path);
            if !seen.insert((set.root_id.clone(), relative.clone())) {
                continue;
            }
            let shown = format!("{}:{}", set.component, relative);
            let loaded = match read_file(context, set, &path) {
                Ok(Some(loaded)) => loaded,
                Ok(None) => continue,
                Err(err) => {
                    found.skipped.push(format!("{shown}: {err}"));
                    continue;
                }
            };
            let rewritten = if path.ends_with(".xml") {
                match rewrite_xml(&loaded.text, &set.component, remap) {
                    Ok(rewritten) => rewritten,
                    Err(err) => {
                        found.skipped.push(format!("{shown}: it does not read: {err}"));
                        continue;
                    }
                }
            } else {
                rewrite_tokens(&loaded.text, remap)
            };
            if let Some(text) = rewritten {
                if writable {
                    found
                        .changes
                        .push(FileChange::update(&set.root_id, &relative, &loaded.hash, text));
                } else {
                    found.skipped.push(format!("{shown}: read only"));
                }
            }
        }
    }
    // the tagged implementation files: the index knows those of the indexed sets, when it is built
    let mut tagged: Vec<PathBuf> = Vec::new();
    let built = moqui_devkit::index::is_built(&context.factory);
    if built && sets.iter().any(|set| set.indexed) {
        use moqui_devkit::autodoc::source::{DbSource, DocIndex};
        // a loaded component that a set of the operation's root (a worktree) stands for is not this operation's
        let standing_for: HashSet<&str> = sets
            .iter()
            .filter(|set| !set.indexed)
            .map(|set| set.component.as_str())
            .collect();
        let shadowed: Vec<PathBuf> = super::sets(context)
            .into_iter()
            .filter(|set| set.indexed && standing_for.contains(set.component.as_str()))
            .flat_map(|set| std::iter::once(set.component_dir()).chain(crates_of(&set)))
            .collect();
        let source = DbSource::new(std::sync::Arc::clone(&context.factory));
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        match source.refs_of_type_ids(&refs, moqui_devkit::index::Direction::In, hemp::REF_TYPE_PREFIX) {
            Ok(entries) => tagged.extend(
                entries
                    .into_iter()
                    .filter(|entry| entry.ref_type == moqui_devkit::index::hemp::TAG_REF_TYPE)
                    .map(|entry| PathBuf::from(entry.path))
                    .filter(|path| !shadowed.iter().any(|dir| path.starts_with(dir))),
            ),
            Err(err) => tracing::error!("HEMP rewrite: the tags were not read from the index: {err}"),
        }
    }
    for set in sets.iter().filter(|set| !set.indexed || !built) {
        tagged.extend(scan_tags(&set.component_dir(), &set.hemp_dir()));
        if let Some(crates) = crates_of(set) {
            tagged.extend(index::tagged_crate_files(&crates).into_iter().map(|file| file.path));
        }
    }
    let mut done: HashSet<PathBuf> = HashSet::new();
    for path in tagged {
        if super::in_hemp_dir(&sets, &path) || !done.insert(path.clone()) {
            continue;
        }
        let Some((root, relative)) = crate::roots::locate(&context.roots, &path) else {
            continue;
        };
        if !seen.insert((root.id.clone(), relative.clone())) {
            continue;
        }
        let loaded = match super::read_relative(context, &root.id, &relative) {
            Ok(Some(loaded)) => loaded,
            Ok(None) => continue,
            Err(err) => {
                found.skipped.push(format!("{relative}: {err}"));
                continue;
            }
        };
        if let Some(text) = rewrite_tags(&relative, &loaded.text, remap) {
            if context.may_write(root, &relative).is_ok() {
                found
                    .changes
                    .push(FileChange::update(&root.id, &relative, &loaded.hash, text));
            } else {
                found.skipped.push(format!("{relative}: read only"));
            }
        }
    }
    Ok(found)
}

/// The `crates/` that go with the framework's set, of its checkout or worktree: their tags are its component's.
fn crates_of(set: &Set) -> Option<PathBuf> {
    (set.component == index::CRATES_COMPONENT)
        .then(|| index::crates_beside(&set.component_dir()))
        .flatten()
}

/// `text`, the text of the implementation file `file`, with the references of its tags that `remap` moves rewritten
/// ([`rewrite_tokens`]): in a page only on the lines the index reads as its tags, so a code sample that shows how a tag is
/// written keeps its words. `None` when nothing in it moved.
fn rewrite_tags(file: &str, text: &str, remap: &Remap) -> Option<String> {
    if !file.ends_with(".md") {
        return rewrite_tokens(text, remap);
    }
    let tags: HashSet<u32> = tag_lines(file, text).into_iter().map(|(line, _)| line).collect();
    let mut changed = false;
    let mut out = String::with_capacity(text.len());
    for (line, number) in text.split_inclusive('\n').zip(1u32..) {
        let moved = tags.contains(&number).then(|| rewrite_tokens(line, remap)).flatten();
        changed |= moved.is_some();
        out.push_str(moved.as_deref().unwrap_or(line));
    }
    changed.then_some(out)
}

/// The most files a scan for tags looks at in one component.
const SCAN_LIMIT: usize = 20_000;

/// The files under `dir`, a component's (but `hemp`, hidden directories and build output), that may hold a tag: the kinds
/// the index reads tags in, of the Markdown files only the documentation's pages, with `hemp:` in their text.
pub(crate) fn scan_tags(dir: &Path, hemp: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut looked = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(at) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name == "target" || name == "node_modules" || path == hemp {
                continue;
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                stack.push(path);
                continue;
            }
            looked += 1;
            if looked > SCAN_LIMIT {
                tracing::warn!(
                    "HEMP rewrite: {} has over {SCAN_LIMIT} files; the rest were not scanned",
                    dir.display()
                );
                return found;
            }
            let page = || {
                path.strip_prefix(dir)
                    .is_ok_and(|inside| is_doc_page(&inside.to_string_lossy().replace('\\', "/")))
            };
            let tagged_kind = [".xml", ".rs", ".js", ".qvue", ".ts", ".fancy", ".css"]
                .iter()
                .any(|extension| name.ends_with(extension))
                && !name.ends_with(".min.css")
                || page();
            if tagged_kind && std::fs::read_to_string(&path).is_ok_and(|text| text.contains("hemp:")) {
                found.push(path);
            }
        }
    }
    found
}

// ---------------------------------------------------------------------------------------------------------------------
// The services.

/// The set, file path and item id of the `reference` parameter (`story/X#a1`, `my-site:story/X#a1`), the set from its
/// component or the `component` parameter.
pub(crate) fn item_of(context: &Context, parameters: &Parameters) -> Result<(Set, String, Option<String>), LibError> {
    let written_as = text(parameters, "reference");
    let reference =
        Reference::parse(&written_as).ok_or_else(|| LibError::new(format!("{written_as} is not a HEMP reference")))?;
    let set = match &reference.component {
        Some(component) => super::find_set(context, component, &text(parameters, "rootId"))?,
        None => set_of(context, parameters)?,
    };
    Ok((set, format!("{}.xml", reference.path), reference.id))
}

/// The answer of a write: the change set's, with `reference` when there is one to give.
fn write(context: &Context, set: &Set, path: &str, base: &str, text: String) -> Result<Parameters, LibError> {
    changes::commit(
        context,
        vec![FileChange::update(&set.root_id, &set.relative(path), base, text)],
    )
}

/// Whether the HEMP item `reference` is there, for a link to it: a component not in scope is not verifiable and allowed
/// (§3.5); a file or item that is not there is refused.
pub(crate) fn target_exists(context: &Context, of: &Set, reference: &Reference) -> Result<(), LibError> {
    let component = reference.component.clone().unwrap_or_else(|| of.component.clone());
    let Some(set) = scope(context, of).into_iter().find(|set| set.component == component) else {
        return Ok(());
    };
    let path = format!("{}.xml", reference.path);
    let Some(loaded) = read_file(context, &set, &path)? else {
        return Err(LibError::new(format!("{component}:{} is not there", reference.path)));
    };
    if let Some(id) = &reference.id {
        let outline = outline_of(&loaded.text)?;
        if kind_in(&outline, Some(id)).is_none() {
            return Err(LibError::new(format!(
                "there is no {id} in {component}:{}",
                reference.path
            )));
        }
    }
    Ok(())
}

/// The component an implementation artifact's index id names in its location (`screen:component://my-site/...` is
/// `my-site`), `None` for an id with no location (`service:a.B.verb#Noun`).
pub(crate) fn component_in_id(id: &str) -> Option<&str> {
    let (_, rest) = id.split_once("component://")?;
    rest.split('/').next().filter(|component| !component.is_empty())
}

/// The component of the implementation artifact `id`: the index's row when the index is built (refused when it has
/// none), else the component its location names, `None` when it names none.
///
/// # Errors
///
/// Returns an error when the index is built and has no such artifact (one that cannot be read is logged, and the
/// location's component taken).
pub(crate) fn indexed_component(context: &Context, id: &str) -> Result<Option<String>, LibError> {
    if !moqui_devkit::index::is_built(&context.factory) {
        return Ok(component_in_id(id).map(str::to_string));
    }
    use moqui_devkit::autodoc::source::{DbSource, DocIndex};
    let source = DbSource::new(std::sync::Arc::clone(&context.factory));
    match source.describe(id) {
        Ok(Some(row)) => Ok(Some(row.component).filter(|component| !component.is_empty())),
        Ok(None) => Err(LibError::new(format!("there is no artifact {id} in the index"))),
        Err(err) => {
            tracing::error!("HEMP links: the index could not be read for {id}: {err}");
            Ok(component_in_id(id).map(str::to_string))
        }
    }
}

/// Refuse an overlap's `existing` link to an artifact of a site component (`component`, its own; `sites`, the site
/// components): the existing system an overlap names is the upstream components (H11). What the site builds is a
/// design's, linked by `implements`.
///
/// # Errors
///
/// Returns an error naming the component when it is a site component.
pub(crate) fn refuse_site_existing(id: &str, component: Option<&str>, sites: &[String]) -> Result<(), LibError> {
    match component {
        Some(component) if sites.iter().any(|site| site == component) => Err(LibError::new(format!(
            "{id} is of the site component {component}: an overlap names the upstream components' screens and \
             services, the existing system"
        ))),
        _ => Ok(()),
    }
}

/// Refuse a built-for link type (`implements`, `prototype`, `spec`, `code`: its registry rows' tag column says yes)
/// for `add#HempLink` and `remove#HempLink`: such a link goes with its tag in the target, which `service` (the built-for
/// service, [`super::built`]) writes and takes out in the same change set.
///
/// # Errors
///
/// Returns the refusal, naming the service to use.
pub(crate) fn refuse_built_type(name: &str, service: &str) -> Result<(), LibError> {
    if registry::LINKS
        .iter()
        .any(|link| link.name == name.trim() && link.tag == registry::Tag::Yes)
    {
        return Err(LibError::new(format!(
            "a {name} link is built for its target and carries a tag there: use {service}, which writes both together"
        )));
    }
    Ok(())
}

/// `add#HempLink`: a link of `type` from the item `reference` (or its file) to `ref`, `artifact` or `file`, validated by
/// the registry; a HEMP target must be there (or in a component not loaded), an artifact in the index when it is built,
/// and an overlap's `existing` artifact of an upstream component, never a site component's.
fn add_link(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, id) = item_of(&context, parameters)?;
    let name = text(parameters, "type");
    refuse_built_type(&name, "link#HempBuilt")?;
    let target = LinkTarget::of(parameters)?;
    match &target {
        LinkTarget::Ref(value) => {
            let reference = qualified(value, &set.component)
                .ok_or_else(|| LibError::new(format!("{value} is not a HEMP reference")))?;
            target_exists(&context, &set, &reference)?;
        }
        LinkTarget::Artifact(artifact) => {
            let component = indexed_component(&context, artifact)?;
            if name == "existing" {
                refuse_site_existing(artifact, component.as_deref(), &context.settings.site_components)?;
            }
        }
        _ => {}
    }
    let loaded = require_file(&context, &set, &path)?;
    super::check_hash(
        parameters,
        "hash",
        &loaded,
        &format!("{}:{}", set.component, super::file_ref(&path)),
    )?;
    let new = add_link_text(&loaded.text, &set.component, id.as_deref(), &name, &target)?;
    write(&context, &set, &path, &loaded.hash, new)
}

/// `remove#HempLink`: the link of `type` from the item `reference` to `ref`, `artifact` or `file` taken out.
fn remove_link(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let (set, path, id) = item_of(&context, parameters)?;
    refuse_built_type(&text(parameters, "type"), "unlink#HempBuilt")?;
    let target = LinkTarget::of(parameters)?;
    let loaded = require_file(&context, &set, &path)?;
    super::check_hash(
        parameters,
        "hash",
        &loaded,
        &format!("{}:{}", set.component, super::file_ref(&path)),
    )?;
    let new = remove_link_text(
        &loaded.text,
        &set.component,
        id.as_deref(),
        &text(parameters, "type"),
        &target,
    )?;
    write(&context, &set, &path, &loaded.hash, new)
}

/// `set#ActivityObjectives`: the Objectives of an activity dialog (§5): the business case of `component` links exactly
/// the objectives `objectiveIds` to the activity `activity`.
fn set_activity_objectives(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let set = set_of(&context, parameters)?;
    let activity = qualified(&text(parameters, "activity"), &set.component)
        .filter(|activity| activity.id.is_some())
        .ok_or_else(|| LibError::new("name the activity by its reference (story/Name#id)"))?;
    target_exists(&context, &set, &activity)?;
    let chosen = super::list(parameters, "objectiveIds");
    let path = "business-case.xml";
    let loaded = require_file(&context, &set, path)?;
    super::check_hash(parameters, "hash", &loaded, &format!("{}:business-case", set.component))?;
    let new = set_objectives_text(&loaded.text, &set.component, &activity, &chosen)?;
    if new == loaded.text {
        let mut out = Parameters::new();
        out.insert("saved".into(), Value::List(Vec::new()));
        out.insert("problems".into(), Value::List(Vec::new()));
        return Ok(out);
    }
    write(&context, &set, path, &loaded.hash, new)
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
