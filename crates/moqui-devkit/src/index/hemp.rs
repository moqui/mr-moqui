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

//! What the artifact index reads of HEMP (plans/archive/Dev-HEMP.md §3.5, "What the index learns"): the files of a
//! component's
//! `hemp/` set and their items, their links as references, a board's links, and the tags in code that name a HEMP item
//! (§3.4). Every kind, element, id letter and link type comes from [`crate::hemp::registry`].
//!
//! The conventions the trace and the check read:
//! - A file is the artifact `<kind>:<component>:<path>` (`story:my-site:story/FulfilOrder`) and an item
//!   `<item kind>:<component>:<path>#<id>` ([`Reference::index_id`]); its name is its reference with its component
//!   (`my-site:story/FulfilOrder#a7k2`), its short name the item's id or the file's name, its parent the enclosing item
//!   or the file.
//! - A tombstone (`removed="true"`) is an artifact with the mark [`REMOVED_MARK`]; a moved or renamed item's earlier
//!   references are its mark `was <reference> ...` ([`WAS_MARK`], [`aliases_of`]), each with its component. A renamed
//!   or moved file's are its root's `was`, and each of its items was at each of them with its id.
//! - A live activity's pin ([`crate::hemp::pin`], the hash of what it says) is its mark `says <pin>` ([`SAYS_MARK`],
//!   [`pin_of`]), and the pin a link to it has, as written, is on its reference ([`RefRow::pin`]): both are in the
//!   memory index and in a server's rows, so what is changed since is told without reading a file.
//! - A link is a reference of type `hemp-<type>` from the item it is under ([`ToKind::Hemp`] for a `ref`, `actors` and
//!   `detail`, its name the qualified reference; [`ToKind::Id`] for an `artifact`, its name the index id as written, and
//!   for a `file`, `file:component://<component>/<path>` or `file:crate://<crate>/src/<path>`, which resolves to the
//!   `script:` artifact of a script the index reads). One whose type may not be written there, or whose target is
//!   not of the attribute its type takes, is no reference: the check reports it.
//! - A tag is a `hemp-tag` reference ([`TAG_REF_TYPE`], [`ToKind::Hemp`]) from the artifact of the element it is before,
//!   or in a file the index reads only for its tags from the artifact `file:<location>` ([`FILE_KIND`]).

use std::collections::{BTreeMap, HashMap};

use moqui_lib::node::MNode;

use super::extract::{join_marks, split_marks, ArtifactRow, FileIndex, FileInfo, RefRow, ToKind};
use crate::hemp::pin::{written_pin, Said, PIN, RECORD};
use crate::hemp::{self, registry, Reference};
use crate::ArtifactKind;

/// The mark of a tombstone: an item deleted, kept so that a link to it resolves to "removed" (§3.2).
pub const REMOVED_MARK: &str = "removed";

/// The word that starts the mark of an item's earlier references, `was <reference> <reference>`, the oldest first.
pub const WAS_MARK: &str = "was";

/// The word that starts the mark of what a live activity says, `says <pin>` ([`crate::hemp::pin::Said::pin`]).
pub const SAYS_MARK: &str = "says";

/// The most characters of a link's pin that are kept: a pin has [`crate::hemp::pin::PIN_LENGTH`], and one written by
/// hand that is longer matches nothing, cut or whole.
const PIN_KEPT: usize = 32;

/// The reference type of a tag in code (§3.4).
pub const TAG_REF_TYPE: &str = "hemp-tag";

/// The kind of the artifact of a file the index reads only for its tags: `file:<location>`.
pub const FILE_KIND: &str = "file";

/// The scheme of the location of a Rust file of the framework's own crates, `crate://<crate>/src/<path>`: no component
/// holds it (§3.4).
pub const CRATE_SCHEME: &str = "crate://";

/// The location a `code` link's `file` names, in a HEMP file of `component`: a path in the component, or a crate's Rust
/// file as `crate://<crate>/src/<path>.rs`. `None` when it is neither: no empty, `.` or `..` segment, as a reference's.
#[must_use]
pub fn code_location(component: &str, file: &str) -> Option<String> {
    let file = file.trim();
    let whole = |path: &str| {
        !path
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    };
    if let Some(rest) = file.strip_prefix(CRATE_SCHEME) {
        let (_, path) = rest.split_once('/')?;
        return (whole(rest) && path.starts_with("src/") && path.ends_with(".rs")).then(|| file.to_string());
    }
    let path = file.trim_start_matches('/');
    (whole(path) && !path.contains("://")).then(|| format!("component://{component}/{path}"))
}

/// The scheme of a component's file.
const COMPONENT_SCHEME: &str = "component://";

/// The directory of a component's documentation.
pub const DOCS_DIR: &str = "docs";

/// Whether the file at `relative` in a component is a documentation page (plans/archive/Dev-HEMP.md §3.3, H38): a
/// Markdown file of its `docs/`, at any depth, but one of plans (`plan/`, `plans/`) or of a directory the index does
/// not walk.
#[must_use]
pub fn is_doc_page(relative: &str) -> bool {
    let Some(inside) = relative.strip_prefix(DOCS_DIR).and_then(|rest| rest.strip_prefix('/')) else {
        return false;
    };
    let mut parts = inside.split('/').rev();
    parts.next().is_some_and(|name| {
        name.strip_suffix(".md")
            .is_some_and(|stem| !stem.is_empty() && !stem.starts_with('.'))
    }) && !parts.any(|part| {
        matches!(part, "" | "." | ".." | "plan" | "plans")
            || part.starts_with('.')
            || super::SKIPPED_DIRS.contains(&part)
    })
}

/// The location a `documents` link's `file` names, in a HEMP file of `component`: a page ([`is_doc_page`]) of the
/// component by its path there, or of another component by its whole location (`component://my-site/docs/Packing.md`).
#[must_use]
pub fn page_location(component: &str, file: &str) -> Option<String> {
    let file = file.trim();
    let (owner, path) = match file.strip_prefix(COMPONENT_SCHEME) {
        Some(rest) => rest.split_once('/').filter(|(owner, _)| !owner.is_empty())?,
        None => (component, file.trim_start_matches('/')),
    };
    is_doc_page(path).then(|| format!("{COMPONENT_SCHEME}{owner}/{path}"))
}

/// A page's location as a `documents` link in a HEMP file of `component` writes it: the path alone for the component's
/// own ([`page_location`] reads it back).
#[must_use]
pub fn written_page(component: &str, location: &str) -> String {
    location
        .strip_prefix(COMPONENT_SCHEME)
        .and_then(|rest| rest.strip_prefix(component)?.strip_prefix('/'))
        .unwrap_or(location)
        .to_string()
}

/// The longest summary: `DevArtifact.summary` is `text-medium`.
pub const SUMMARY_LENGTH: usize = 255;

/// Whether `kind` is the kind of a HEMP file or item.
#[must_use]
pub fn is_hemp_kind(kind: &str) -> bool {
    registry::file_of_kind(kind).is_some() || registry::item_of_kind(kind).is_some()
}

/// Whether `artifact` is a tombstone.
#[must_use]
pub fn is_removed(artifact: &ArtifactRow) -> bool {
    split_marks(&artifact.marks).contains(&REMOVED_MARK)
}

/// The references a HEMP item was at before it was moved or renamed (its `was`), each with its component.
#[must_use]
pub fn aliases_of(artifact: &ArtifactRow) -> Vec<&str> {
    split_marks(&artifact.marks)
        .into_iter()
        .filter_map(|mark| mark.strip_prefix(WAS_MARK)?.strip_prefix(' '))
        .flat_map(str::split_whitespace)
        .collect()
}

/// The pin of what an activity says now ([`crate::hemp::pin`]), `None` for a tombstone and for any other artifact.
#[must_use]
pub fn pin_of(artifact: &ArtifactRow) -> Option<&str> {
    split_marks(&artifact.marks)
        .into_iter()
        .find_map(|mark| mark.strip_prefix(SAYS_MARK)?.strip_prefix(' '))
}

/// Whether an artifact of `kind` is one a link names by its index id (§3.1): an implementation kind a link type of the
/// registry may point to, or a tagged file. A reference waiting for one resolves when it is added
/// ([`super::resolve::Resolver::names_of`]).
#[must_use]
pub fn is_link_target_kind(kind: &str) -> bool {
    kind == FILE_KIND
        || registry::LINKS.iter().any(|link| match link.to {
            registry::Target::Artifact(kinds) => kinds.contains(&kind),
            _ => false,
        })
}

/// Whether the index reads the file of `kind` at `location` only for its tags (§3.4): Rust in a component's or a crate's
/// `src/`, a `.qvue`, a `.fancy` template, client JavaScript, its modules (`.mjs`) too, and CSS (webroot's, and a screen directory's
/// static files), and a documentation page ([`is_doc_page`]). A template directory's XML that has no widget templates is
/// read so too, which only its text tells. Generated bundles (`*.qvt.*`, `*.render.js`, `*.min.js`, `*.min.css`, and as
/// `.mjs`) and webroot's `test/` scripts are not read.
#[must_use]
pub fn is_tag_scanned(kind: ArtifactKind, location: &str) -> bool {
    let relative = location
        .strip_prefix(COMPONENT_SCHEME)
        .or_else(|| location.strip_prefix(CRATE_SCHEME))
        .and_then(|rest| rest.split_once('/'))
        .map_or(location, |(_, relative)| relative);
    let name = relative.rsplit('/').next().unwrap_or(relative);
    let client = || {
        // a module of a page is one as a script is
        let script = name.strip_suffix(".mjs").or_else(|| name.strip_suffix(".js"));
        script.is_some_and(|stem| !name.contains(".qvt.") && !stem.ends_with(".render") && !stem.ends_with(".min"))
            || (name.ends_with(".css") && !name.ends_with(".min.css"))
    };
    match kind {
        ArtifactKind::Rust => relative.starts_with("src/") && relative.ends_with(".rs"),
        ArtifactKind::ScreenText => name.ends_with(".qvue") || name.ends_with(".fancy") || client(),
        ArtifactKind::Client => !relative.starts_with("test/") && client(),
        ArtifactKind::Doc => true,
        _ => false,
    }
}

/// `text` with its whitespace made single spaces, cut to [`SUMMARY_LENGTH`] characters (the last an ellipsis when cut).
#[must_use]
pub fn summary_of(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= SUMMARY_LENGTH {
        return text;
    }
    let mut cut: String = text.chars().take(SUMMARY_LENGTH - 1).collect();
    cut.push('…');
    cut
}

/// The path of a HEMP file under its component's `hemp/` (`story/FulfilOrder.xml`), from its location.
fn hemp_path<'a>(info: &FileInfo<'a>) -> Option<&'a str> {
    info.location
        .strip_prefix("component://")?
        .split_once('/')?
        .1
        .strip_prefix(hemp::HEMP_DIR)?
        .strip_prefix('/')
}

/// The rows of one file as they are made.
struct Rows<'a> {
    info: &'a FileInfo<'a>,
    hash: &'a str,
    origin: &'static str,
    index: FileIndex,
}

impl<'a> Rows<'a> {
    fn new(info: &'a FileInfo<'a>, hash: &'a str, origin: &'static str) -> Self {
        Self {
            info,
            hash,
            origin,
            index: FileIndex::default(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn artifact(
        &mut self,
        id: String,
        kind: &str,
        name: String,
        short_name: String,
        at: (u32, u32),
        summary: &str,
        parent: Option<String>,
        marks: &[String],
    ) {
        self.index.artifacts.push(ArtifactRow {
            id,
            kind: kind.to_string(),
            name,
            short_name,
            component: self.info.component.to_string(),
            path: self.info.path.to_string(),
            line: at.0,
            column: at.1,
            summary: summary_of(summary),
            parent,
            origin: String::new(),
            marks: join_marks(marks),
        });
    }

    fn reference(&mut self, from: &str, to_kind: ToKind, to_name: String, ref_type: &str, at: (u32, u32)) {
        self.index.refs.push(RefRow {
            from: from.to_string(),
            to_kind,
            to_name,
            to_scope: String::new(),
            ref_type: ref_type.to_string(),
            line: at.0,
            column: at.1,
            to_id: None,
            resolved: false,
            operation: String::new(),
            origin: self.origin.to_string(),
            origin_hash: self.hash.to_string(),
            pin: None,
        });
    }
}

/// The artifacts and links of a HEMP XML file. A file of no HEMP kind gives nothing; one with two items of one id is
/// refused, naming the ids (§3.2: the rows would otherwise keep the later definition).
pub(super) fn xml_file(info: &FileInfo<'_>, text: &str, hash: &str) -> Result<FileIndex, String> {
    read_xml(info, text, hash, true).map(|read| read.index)
}

/// What the check reads of a HEMP XML file ([`checked_xml`]): its rows, the links the extractor leaves out, and its
/// duplicate ids.
#[derive(Debug, Default)]
pub struct CheckedXml {
    pub index: FileIndex,
    /// The links that are no reference, and the pins that are no pin, with why.
    pub dropped: Vec<DroppedLink>,
    /// Each id written more than once, with the line and column of each item that has it.
    pub duplicates: Vec<(String, Vec<(u32, u32)>)>,
}

/// Why a link of a HEMP file is no reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dropped {
    /// Its `type` is none the registry has, or one that may not be written from its item's kind.
    Type,
    /// Its target is not in the attribute its type takes (`ref`, `artifact` or `file`), or it has none or several.
    Attribute,
    /// Its target does not read as a reference or a path in the component.
    Target,
    /// The link is a reference, but its `pin` is not: its type carries none ([`registry::LinkType::pinned`]).
    Pin,
}

/// A link of a HEMP file the extractor leaves out, or a part of one (§3.3), for the check to report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DroppedLink {
    pub line: u32,
    pub column: u32,
    pub dropped: Dropped,
    pub message: String,
}

/// [`xml_file`] for the check (plans/archive/Dev-HEMP.md §3.5, "The check"): the same walk, keeping the links it leaves
/// out and, rather than refusing the file, its duplicate ids. `None` for a file of no HEMP kind.
///
/// # Errors
///
/// Returns why when the text does not parse or its root is not its kind's.
pub fn checked_xml(info: &FileInfo<'_>, text: &str) -> Result<Option<CheckedXml>, String> {
    if hemp_path(info).and_then(registry::file_of_path).is_none() {
        return Ok(None);
    }
    read_xml(info, text, "", false).map(Some)
}

fn read_xml(info: &FileInfo<'_>, text: &str, hash: &str, refuse_duplicates: bool) -> Result<CheckedXml, String> {
    let Some(file) = hemp_path(info).and_then(registry::file_of_path) else {
        return Ok(CheckedXml::default());
    };
    let path = hemp_path(info).unwrap_or_default().trim_end_matches(".xml");
    let root = MNode::parse_text(info.path, text).map_err(|err| err.to_string())?;
    if root.name() != file.root {
        return Err(format!(
            "the root element of hemp/{path}.xml is {}, not {}",
            root.name(),
            file.root
        ));
    }
    let duplicates = duplicate_ids(&root, file.root);
    if refuse_duplicates && !duplicates.is_empty() {
        return Err(format!(
            "duplicate HEMP ids in {path}: {}",
            duplicates.into_keys().collect::<Vec<_>>().join(", ")
        ));
    }
    let mut rows = Rows::new(info, hash, "xml");
    let reference = Reference {
        component: Some(info.component.to_string()),
        path: path.to_string(),
        id: None,
    };
    let file_id = reference.index_id(file.kind, info.component);
    // a renamed or moved file's earlier references (its root's was), each with its component; an item in it was at
    // each of them with its id too, so an old link to one of its items resolves through the alias
    let file_aliases: Vec<String> = root
        .attribute("was")
        .unwrap_or_default()
        .split_whitespace()
        .filter_map(Reference::parse)
        .filter(|alias| alias.id.is_none())
        .map(|alias| alias.qualified(info.component).to_string())
        .collect();
    let file_marks: Vec<String> = if file_aliases.is_empty() {
        Vec::new()
    } else {
        vec![format!("{WAS_MARK} {}", file_aliases.join(" "))]
    };
    let summary = root
        .attribute("title")
        .filter(|title| !title.is_empty())
        .or_else(|| first_sentence(&root))
        .unwrap_or_default();
    rows.artifact(
        file_id.clone(),
        file.kind,
        reference.to_string(),
        reference.name().to_string(),
        (root.line(), root.column()),
        &summary,
        None,
        &file_marks,
    );
    let mut walk = Walk {
        rows,
        root: file.root,
        reference,
        file_aliases,
        record: false,
        dropped: Vec::new(),
    };
    walk.children(&root, &file_id, file.kind, true);
    Ok(CheckedXml {
        index: walk.rows.index,
        dropped: walk.dropped,
        duplicates: duplicates.into_iter().collect(),
    })
}

/// The first sentence of an element's `description`.
fn first_sentence(node: &MNode) -> Option<String> {
    let text = node.first_named("description")?.text()?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let first = text.split(". ").next().unwrap_or(&text).trim_end_matches('.');
    (!first.is_empty()).then(|| first.to_string())
}

/// The id of an item element, as written (an actor's from its name).
fn item_id(node: &MNode, item: &registry::ItemKind) -> Option<String> {
    let id = match item.prefix {
        None => hemp::actor_id(&node.attribute("name")?),
        Some(_) => node.attribute("id")?.trim().to_string(),
    };
    (!id.is_empty()).then_some(id)
}

/// The ids written more than once in the file of the root element `root`, each with the line and column of every item
/// that has it, in file order.
fn duplicate_ids(root: &MNode, root_name: &str) -> BTreeMap<String, Vec<(u32, u32)>> {
    let mut seen: BTreeMap<String, Vec<(u32, u32)>> = BTreeMap::new();
    let mut stack = vec![root.clone()];
    while let Some(node) = stack.pop() {
        for child in node.child_iter() {
            if let Some(id) = registry::item_of_element(root_name, &child.name()).and_then(|item| item_id(&child, item))
            {
                seen.entry(id).or_default().push((child.line(), child.column()));
            }
            stack.push(child);
        }
    }
    seen.retain(|_, at| at.len() > 1);
    for at in seen.values_mut() {
        at.sort_unstable();
    }
    seen
}

/// The walk of a HEMP file's elements.
struct Walk<'a> {
    rows: Rows<'a>,
    root: &'static str,
    /// The file's reference, with its component.
    reference: Reference,
    /// The file's earlier references (its root's `was`), each with its component.
    file_aliases: Vec<String>,
    /// In a review's round before its last: its links are records, whose pins are compared with nothing ([`RECORD`]).
    record: bool,
    /// The links left out, for the check ([`checked_xml`]).
    dropped: Vec<DroppedLink>,
}

impl Walk<'_> {
    /// The items among `node`'s children, and with `links` its links, made in the item `from` of the kind `from_kind`.
    fn children(&mut self, node: &MNode, from: &str, from_kind: &str, links: bool) {
        // the rounds of a review yet to come: a round with one after it is a record
        let mut rounds = node
            .child_iter()
            .filter(|child| child.has_name(registry::ROUND))
            .count();
        for child in node.child_iter() {
            let element = child.name();
            if element == "link" {
                if links {
                    self.link(&child, from, from_kind);
                }
                continue;
            }
            match registry::item_of_element(self.root, &element) {
                Some(item) => match item_id(&child, item) {
                    Some(id) => self.item(&child, item, id, from),
                    // an item with no id cannot be named: its own links are left out, the items in it kept
                    None => self.children(&child, from, from_kind, false),
                },
                None if element == registry::ROUND => {
                    rounds -= 1;
                    self.record = rounds > 0;
                    self.children(&child, from, from_kind, links);
                    self.record = false;
                }
                None => self.children(&child, from, from_kind, links),
            }
        }
    }

    fn item(&mut self, node: &MNode, item: &registry::ItemKind, id: String, parent: &str) {
        let reference = Reference {
            id: Some(id.clone()),
            ..self.reference.clone()
        };
        let component = self.rows.info.component;
        let item_id = reference.index_id(item.kind, component);
        let removed = node.attribute_is("removed", "true");
        let mut marks = Vec::new();
        if removed {
            marks.push(REMOVED_MARK.to_string());
        }
        let mut was: Vec<String> = node
            .attribute("was")
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|alias| self.alias(item, alias))
            .collect();
        for file in &self.file_aliases {
            let alias = format!("{file}#{id}");
            if !was.contains(&alias) {
                was.push(alias);
            }
        }
        if !was.is_empty() {
            marks.push(format!("{WAS_MARK} {}", was.join(" ")));
        }
        let said = (item.kind == "activity" && !removed).then(|| Said::of(node));
        if let Some(said) = &said {
            marks.push(format!("{SAYS_MARK} {}", said.pin()));
        }
        let summary = if removed {
            REMOVED_MARK.to_string()
        } else {
            said.map_or_else(|| item_summary(node, item), |said| said.sentence())
        };
        self.rows.artifact(
            item_id.clone(),
            item.kind,
            reference.to_string(),
            id,
            (node.line(), node.column()),
            &summary,
            Some(parent.to_string()),
            &marks,
        );
        if removed {
            return;
        }
        self.attribute_links(node, &item_id, item.kind);
        self.children(node, &item_id, item.kind, true);
    }

    /// An earlier reference of an item, with its component: an actor's is an earlier id (`was="Packer"`), any other
    /// item's a reference (`was="story/Old#a7k2"`).
    fn alias(&self, item: &registry::ItemKind, alias: &str) -> Option<String> {
        let component = self.rows.info.component;
        let reference = if item.prefix.is_none() && !alias.contains(['#', '/']) {
            Reference {
                component: Some(component.to_string()),
                path: self.reference.path.clone(),
                id: Some(alias.to_string()),
            }
        } else {
            Reference::parse(alias)?.qualified(component)
        };
        Some(reference.to_string())
    }

    /// The links written as attributes: the `actors` of an activity and of a deployment's step, an activity's `detail`.
    fn attribute_links(&mut self, node: &MNode, from: &str, from_kind: &str) {
        let component = self.rows.info.component;
        let at = (node.line(), node.column());
        if let Some(link) = registry::link_type("actors", from_kind) {
            for actor in node.attribute("actors").unwrap_or_default().split_whitespace() {
                let (owner, name) = actor.split_once(':').unwrap_or((component, actor));
                if owner.is_empty() || name.is_empty() {
                    continue;
                }
                let target = Reference {
                    component: Some(owner.to_string()),
                    path: "actors".to_string(),
                    id: Some(hemp::actor_id(name)),
                };
                self.rows
                    .reference(from, ToKind::Hemp, target.to_string(), link.ref_type, at);
            }
        }
        let detail = node.attribute("detail").filter(|detail| !detail.trim().is_empty());
        if let (Some(link), Some(written)) = (registry::link_type("detail", from_kind), detail) {
            match Reference::parse(&written) {
                Some(detail) => self.rows.reference(
                    from,
                    ToKind::Hemp,
                    detail.qualified(component).to_string(),
                    link.ref_type,
                    at,
                ),
                None => self.drop(
                    node,
                    Dropped::Target,
                    format!("detail \"{written}\" is not a reference"),
                ),
            }
        }
    }

    /// Keep that the link at `node` (or its pin) is left out, and why, for the check.
    fn drop(&mut self, node: &MNode, dropped: Dropped, message: String) {
        self.dropped.push(DroppedLink {
            line: node.line(),
            column: node.column(),
            dropped,
            message,
        });
    }

    /// A `<link>` under the item `from`: a reference when its type may be written there and its target is of the
    /// attribute the type takes.
    fn link(&mut self, node: &MNode, from: &str, from_kind: &str) {
        let name = node.attribute("type").unwrap_or_default();
        let name = name.trim();
        let Some(link) = registry::link_type(name, from_kind) else {
            let message = if name.is_empty() {
                "a link with no type".to_string()
            } else if registry::LINKS.iter().any(|link| link.name == name) {
                let from: Vec<&str> = registry::LINKS
                    .iter()
                    .filter(|link| link.name == name)
                    .flat_map(|link| link.from.iter().copied())
                    .collect();
                format!(
                    "a {name} link may not be written in {} {from_kind}, only in {}",
                    article(from_kind),
                    from.join(", ")
                )
            } else {
                format!("no link type is named {name}")
            };
            self.drop(node, Dropped::Type, message);
            return;
        };
        let component = self.rows.info.component;
        let reference = node.attribute("ref").filter(|value| !value.trim().is_empty());
        let artifact = node.attribute("artifact").filter(|value| !value.trim().is_empty());
        let file = node.attribute("file").filter(|value| !value.trim().is_empty());
        let target = match (link.to, reference, artifact, file) {
            (registry::Target::Hemp(_) | registry::Target::Any, Some(reference), None, None) => {
                Reference::parse(&reference)
                    .map(|reference| (ToKind::Hemp, reference.qualified(component).to_string()))
                    .ok_or_else(|| (Dropped::Target, format!("ref \"{reference}\" is not a reference")))
            }
            (registry::Target::Artifact(_) | registry::Target::Any, None, Some(artifact), None) => {
                Ok((ToKind::Id, artifact.trim().to_string()))
            }
            (registry::Target::File, None, None, Some(file)) => code_location(component, &file)
                .map(|location| (ToKind::Id, format!("{FILE_KIND}:{location}")))
                .ok_or_else(|| {
                    (
                        Dropped::Target,
                        format!("file \"{file}\" is not a path in the component, nor crate://<crate>/src/<path>.rs"),
                    )
                }),
            (registry::Target::Page, None, None, Some(file)) => page_location(component, &file)
                .map(|location| (ToKind::Id, format!("{FILE_KIND}:{location}")))
                .ok_or_else(|| {
                    (
                        Dropped::Target,
                        format!("file \"{file}\" is not a page: a Markdown file of a component's docs/, but plans"),
                    )
                }),
            (to, ..) => {
                let takes = match to {
                    registry::Target::Hemp(_) => "ref",
                    registry::Target::Artifact(_) => "artifact",
                    registry::Target::File | registry::Target::Page => "file",
                    registry::Target::Any => "ref or artifact",
                };
                Err((
                    Dropped::Attribute,
                    format!("a {name} link takes {takes}, and only that"),
                ))
            }
        };
        match target {
            Ok((to_kind, to_name)) => {
                self.rows
                    .reference(from, to_kind, to_name, link.ref_type, (node.line(), node.column()));
                let pin = node.attribute(PIN);
                let pin = written_pin(pin.as_deref());
                match (pin, self.rows.index.refs.last_mut()) {
                    (_, Some(row)) if link.pinned && self.record => row.pin = Some(RECORD.to_string()),
                    (Some(pin), Some(row)) if link.pinned => row.pin = Some(pin.chars().take(PIN_KEPT).collect()),
                    (Some(_), _) => self.drop(
                        node,
                        Dropped::Pin,
                        format!("a {name} link takes no pin: only a link made from an activity has one"),
                    ),
                    (None, _) => {}
                }
            }
            Err((dropped, message)) => self.drop(node, dropped, message),
        }
    }
}

/// `a` or `an` before `word`.
fn article(word: &str) -> &'static str {
    if word.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    }
}

/// The text of a child element, its whitespace made single spaces.
fn child_text(node: &MNode, name: &str) -> Option<String> {
    let text = node.first_named(name)?.text()?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

/// An item's summary: an actor's name, the title of an item that has both a title and a text (a style rule), else its
/// text, label or title (an activity's is its sentence, [`Said`]).
fn item_summary(node: &MNode, item: &registry::ItemKind) -> String {
    let title = || node.attribute("title").filter(|title| !title.is_empty());
    match item.kind {
        "actor" => node.attribute("name").unwrap_or_default(),
        "style-rule" | "environment" | "migration-item" => {
            title().or_else(|| child_text(node, "text")).unwrap_or_default()
        }
        _ => child_text(node, "text")
            .or_else(|| node.attribute("label").filter(|label| !label.is_empty()))
            .or_else(title)
            .or_else(|| child_text(node, "description"))
            .unwrap_or_default(),
    }
}

/// A board: the artifact `board:<component>:<path>` and a `hemp-drawn` reference for each element linked to a HEMP
/// item (`hemp:<reference>`, its component always written) or an artifact (`artifact:<index id>`). Deleted elements,
/// which Excalidraw keeps in the file, are left out.
pub(super) fn board_file(info: &FileInfo<'_>, text: &str, hash: &str) -> Result<FileIndex, String> {
    let Some(path) = hemp_path(info).filter(|path| registry::file_of_path(path).is_some()) else {
        return Ok(FileIndex::default());
    };
    let path = path.trim_end_matches(".excalidraw");
    let json: serde_json::Value =
        serde_json::from_str(text).map_err(|err| format!("the board does not read: {err}"))?;
    let mut rows = Rows::new(info, hash, "json");
    let reference = Reference {
        component: Some(info.component.to_string()),
        path: path.to_string(),
        id: None,
    };
    let kind = "board";
    let id = reference.index_id(kind, info.component);
    let summary = if reference.dir() == Some("outline") {
        format!("layout sketch of {reference}")
    } else {
        String::new()
    };
    rows.artifact(
        id.clone(),
        kind,
        reference.to_string(),
        reference.name().to_string(),
        (1, 1),
        &summary,
        None,
        &[],
    );
    let Some(link_type) = registry::link_type("drawn", kind) else {
        return Ok(rows.index);
    };
    let elements = json
        .get("elements")
        .and_then(serde_json::Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    // the line of each link, found in order through the text
    let mut cursor = 0;
    for element in elements {
        let Some(link) = element.get("link").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let line = match serde_json::to_string(link)
            .ok()
            .and_then(|quoted| Some((text.get(cursor..)?.find(&quoted)?, quoted.len())))
        {
            Some((at, len)) => {
                let at = cursor + at;
                cursor = at + len;
                line_of(text, at)
            }
            None => 1,
        };
        if element.get("isDeleted").and_then(serde_json::Value::as_bool) == Some(true) {
            continue;
        }
        let target = if let Some(reference) = link.strip_prefix(&format!("{}:", hemp::HEMP_SCHEME)) {
            Reference::parse(reference)
                .filter(|reference| reference.component.is_some())
                .map(|reference| (ToKind::Hemp, reference.to_string()))
        } else {
            link.strip_prefix(&format!("{}:", hemp::ARTIFACT_SCHEME))
                .map(str::trim)
                .filter(|artifact| !artifact.is_empty())
                .map(|artifact| (ToKind::Id, artifact.to_string()))
        };
        if let Some((to_kind, to_name)) = target {
            rows.reference(&id, to_kind, to_name, link_type.ref_type, (line, 1));
        }
    }
    Ok(rows.index)
}

/// The 1-based line of byte `at` of `text`.
fn line_of(text: &str, at: usize) -> u32 {
    let before = text.get(..at).unwrap_or(text);
    u32::try_from(before.matches('\n').count() + 1).unwrap_or(u32::MAX)
}

/// The tags among the comments before each element of an XML file, by the line and column of the element's `<` (§3.4).
/// An element's tag is its leading tag comments as the lossless layer reads them
/// (`moqui_lib::xml_edit::comments::tags`), the one definition its `set-tag`, `remove-tag`, remove and move use: the
/// comments directly before it with no blank line between, not one that starts on the line its previous sibling ends
/// on; the comments before the root are the root's. Empty unless the text has `hemp:`, so a file with no tag costs one
/// search, and only the elements a tag comment is directly before are looked at.
pub(super) fn xml_tags(text: &str) -> HashMap<(u32, u32), Vec<Reference>> {
    use moqui_lib::xml_edit::{comments, Doc, Kind};
    let mut tags: HashMap<(u32, u32), Vec<Reference>> = HashMap::new();
    if !text.contains("hemp:") {
        return tags;
    }
    let Ok(doc) = Doc::parse(text) else {
        return tags;
    };
    let mut elements: Vec<usize> = Vec::new();
    for (index, node) in doc.nodes.iter().enumerate() {
        if node.kind != Kind::Comment || !comments::is_tag(&doc, index) {
            continue;
        }
        // the element after it among its siblings, if any is
        let Some(parent) = node.parent else {
            continue;
        };
        let siblings = &doc.nodes[parent].children;
        let next = siblings
            .iter()
            .skip_while(|sibling| **sibling != index)
            .find(|sibling| doc.nodes[**sibling].kind == Kind::Element);
        if let Some(element) = next.filter(|element| !elements.contains(element)) {
            elements.push(*element);
        }
    }
    for element in elements {
        let Some(written) = comments::tag_refs(&doc, element) else {
            continue;
        };
        let refs = hemp::tag_references(&format!("hemp: {}", written.join(" "))).unwrap_or_default();
        if refs.is_empty() {
            continue;
        }
        let (line, column) = doc.position(doc.nodes[element].span.start);
        if let (Ok(line), Ok(column)) = (u32::try_from(line), u32::try_from(column)) {
            tags.entry((line, column)).or_default().extend(refs);
        }
    }
    tags
}

/// The text of a line that is a comment on its own (`// ...`, `<!-- ... -->`, `<#-- ... -->`, a style sheet's
/// `/* ... */`), or `None`. Only a comment that opens and closes on its line: a tag is on one line.
#[must_use]
pub fn line_comment(line: &str) -> Option<&str> {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix("//") {
        return Some(rest.trim_start_matches(['/', '!']));
    }
    let enclosed = |open: &str, close: &str| line.strip_prefix(open)?.strip_suffix(close);
    enclosed("<!--", "-->")
        .or_else(|| enclosed("<#--", "-->"))
        .or_else(|| enclosed("/*", "*/"))
}

/// The tags on lines of their own in the text of `file` (its name or location) that the index does not read as XML
/// ([`line_comment`]), with their lines. A page's code samples, which show how a tag is written, are not its tags
/// ([`in_code`]). Empty unless the text has `hemp:`.
#[must_use]
pub fn tag_lines(file: &str, text: &str) -> Vec<(u32, Vec<Reference>)> {
    if !text.contains("hemp:") {
        return Vec::new();
    }
    let code = if file.ends_with(".md") {
        in_code(text)
    } else {
        Vec::new()
    };
    let mut found = Vec::new();
    for (at, line) in text.lines().enumerate() {
        if code.get(at).copied().unwrap_or_default() {
            continue;
        }
        let refs = line_comment(line).and_then(hemp::tag_references);
        if let Some(refs) = refs.filter(|refs| !refs.is_empty()) {
            found.push((u32::try_from(at + 1).unwrap_or(u32::MAX), refs));
        }
    }
    found
}

/// Which lines of a Markdown text are code: in a fenced block (its fences too), or indented by four spaces or a tab.
#[must_use]
pub fn in_code(text: &str) -> Vec<bool> {
    let mut fence: Option<(char, usize)> = None;
    text.lines()
        .map(|line| {
            let trimmed = line.trim_start();
            let mark = trimmed.chars().next().filter(|ch| matches!(ch, '`' | '~'));
            let run = mark.map_or(0, |mark| trimmed.chars().take_while(|ch| *ch == mark).count());
            match fence {
                Some((open, length)) => {
                    // a fence closes on a run of its mark at least as long, with nothing after it
                    if mark == Some(open) && run >= length && trimmed[run..].trim().is_empty() {
                        fence = None;
                    }
                    true
                }
                // a backtick after a run of them on its line makes it inline code (```npm run x```), no fence
                None if run >= 3 && !(mark == Some('`') && trimmed[run..].contains('`')) => {
                    fence = mark.map(|mark| (mark, run));
                    true
                }
                None => line.starts_with("    ") || line.starts_with('\t'),
            }
        })
        .collect()
}

/// A `hemp-tag` reference from `from` to `reference`.
pub(super) fn tag_ref(from: &str, reference: &Reference, at: (u32, u32), origin: &str, hash: &str) -> RefRow {
    RefRow {
        from: from.to_string(),
        to_kind: ToKind::Hemp,
        to_name: reference.to_string(),
        to_scope: String::new(),
        ref_type: TAG_REF_TYPE.to_string(),
        line: at.0,
        column: at.1,
        to_id: None,
        resolved: false,
        operation: String::new(),
        origin: origin.to_string(),
        origin_hash: hash.to_string(),
        pin: None,
    }
}

/// A file the index reads only for its tags: with at least one, the artifact `file:<location>` and its tags by line;
/// without, nothing (and no hash: most such files have none).
pub(super) fn scanned_file(info: &FileInfo<'_>, text: &str) -> FileIndex {
    let tags = tag_lines(info.location, text);
    if tags.is_empty() {
        return FileIndex::default();
    }
    let hash = &super::hash_of(text);
    let origin = match info.location.rsplit_once('.').map(|(_, extension)| extension) {
        Some("rs") => "rust",
        Some("qvue") => "qvue",
        Some("fancy") => "fancy",
        Some("xml") => "xml",
        Some("md") => "markdown",
        Some("css") => "css",
        _ => "js",
    };
    let mut rows = Rows::new(info, hash, origin);
    let id = format!("{FILE_KIND}:{}", info.location);
    let name = info.location.rsplit('/').next().unwrap_or(info.location).to_string();
    rows.artifact(
        id.clone(),
        FILE_KIND,
        info.location.to_string(),
        name,
        (1, 1),
        "",
        None,
        &[],
    );
    for (line, refs) in tags {
        for reference in &refs {
            rows.index.refs.push(tag_ref(&id, reference, (line, 1), origin, hash));
        }
    }
    rows.index
}

/// How a link names `artifact` (§3.1): a HEMP item or file by its reference, any other artifact by its index id.
#[must_use]
pub fn link_name(artifact: &ArtifactRow) -> String {
    if is_hemp_kind(&artifact.kind) {
        artifact.name.clone()
    } else {
        artifact.id.clone()
    }
}

/// A HEMP link or tag that a change broke (plans/archive/Dev-HEMP.md §3.5, H32): the artifact it resolved to was
/// removed or renamed by the change, and nothing answers it now.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokenLink {
    /// The file the link or tag is in.
    pub path: String,
    pub line: u32,
    pub column: u32,
    /// Its reference type (`hemp-designs`, `hemp-tag`).
    pub ref_type: String,
    /// The artifact it is from.
    pub from: String,
    /// What it names, as written.
    pub to_name: String,
    /// The id of the artifact it resolved to before the change.
    pub target: String,
    /// The file whose change removed the target.
    pub cause: String,
    /// The artifacts of the target's kind and short name that the same change added: where it may have moved.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub moved_to: Vec<String>,
}

/// What an update knew of an artifact it removed or replaced, for the HEMP links to it that the update breaks.
pub(super) struct OldRow {
    /// The file whose change it was.
    pub path: String,
    pub kind: String,
    pub short_name: String,
    /// It was a tombstone already.
    pub removed: bool,
}

/// The HEMP links and tags an update left unresolved (`unresolve`, each with its file and as it was before) that
/// nothing answers once the update's artifacts are known to `resolver` (an item moved keeps its link through its
/// alias): each with the file whose change removed its target (`gone_from` for an artifact, `files_gone` for a tagged
/// file, its `file:` id and path), and where the target may have moved, the artifacts of its kind and short name the
/// update added.
pub(super) fn broken_links(
    resolver: &super::resolve::Resolver,
    unresolved: Vec<(String, RefRow)>,
    gone_from: &HashMap<String, OldRow>,
    files_gone: &[(String, String)],
    added: &[ArtifactRow],
    exists: &dyn Fn(&str) -> bool,
) -> Vec<BrokenLink> {
    let mut broken = Vec::new();
    for (path, row) in unresolved {
        let target = row.to_id.clone().unwrap_or_else(|| row.to_name.clone());
        let mut again = row.clone();
        resolver.resolve(&mut again, exists);
        if again.resolved {
            continue;
        }
        let (cause, moved_to) = match gone_from.get(&target) {
            Some(old) => (
                old.path.clone(),
                added
                    .iter()
                    .filter(|artifact| artifact.kind == old.kind && artifact.short_name == old.short_name)
                    .filter(|artifact| artifact.id != target && !is_removed(artifact))
                    .map(link_name)
                    .collect(),
            ),
            None => (
                files_gone
                    .iter()
                    .find(|(id, _)| *id == row.to_name)
                    .map(|(_, path)| path.clone())
                    .unwrap_or_default(),
                Vec::new(),
            ),
        };
        broken.push(BrokenLink {
            path,
            line: row.line,
            column: row.column,
            ref_type: row.ref_type,
            from: row.from,
            to_name: row.to_name,
            target,
            cause,
            moved_to,
        });
    }
    broken
}

/// The HEMP links and tags in files other than `changed` to the items an update made tombstones (`added` rows marked
/// removed whose old row in `gone_from` was not): they resolve still, to an item removed (§3.2), so `unresolve` does
/// not see them. Each with the item's file as its cause.
pub(super) fn tombstoned_links(
    facade: &moqui_core::entity::EntityFacade,
    gone_from: &HashMap<String, OldRow>,
    added: &[ArtifactRow],
    changed: &std::collections::HashSet<String>,
) -> Result<Vec<BrokenLink>, moqui_lib::error::Error> {
    use moqui_db::sql::Condition;
    use moqui_lib::object::Value;
    let tombstones: HashMap<&str, &str> = added
        .iter()
        .filter(|artifact| is_removed(artifact))
        .filter_map(|artifact| {
            let old = gone_from.get(&artifact.id).filter(|old| !old.removed)?;
            Some((artifact.id.as_str(), old.path.as_str()))
        })
        .collect();
    let mut broken = Vec::new();
    let ids: Vec<&str> = tombstones.keys().copied().collect();
    for chunk in ids.chunks(500) {
        let rows = facade
            .find(super::REF)?
            .condition(Condition::is_in(
                "toArtifactId",
                chunk.iter().map(|id| Value::string(*id)).collect(),
            ))
            .condition(Condition::like(
                "refType",
                Value::string(format!("{}%", hemp::REF_TYPE_PREFIX)),
            ))
            .list()?
            .into_values();
        for row in rows {
            let path = super::text(&row, "filePath");
            if changed.contains(&path) {
                continue;
            }
            let reference = super::ref_of(&row);
            let target = reference.to_id.clone().unwrap_or_default();
            broken.push(BrokenLink {
                path,
                line: reference.line,
                column: reference.column,
                cause: tombstones
                    .get(target.as_str())
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                ref_type: reference.ref_type,
                from: reference.from,
                to_name: reference.to_name,
                target,
                moved_to: Vec::new(),
            });
        }
    }
    Ok(broken)
}

/// The most files whose broken HEMP links are kept for their save or pull to take: past it the oldest files' are
/// forgotten (most are changes the watcher saw, which no save takes).
pub(super) const KEPT_BROKEN: usize = 1000;

/// The HEMP links updates broke, by the file whose change broke each ([`BrokenLink::cause`]), kept until the save or
/// pull of that file takes them ([`take_broken_links`]): an update that breaks nothing new keeps what is there.
#[derive(Debug, Default)]
pub(super) struct BrokenLinks {
    by_cause: HashMap<String, Vec<BrokenLink>>,
    /// The causes, oldest first.
    order: std::collections::VecDeque<String>,
}

impl BrokenLinks {
    /// Keep `broken` beside what is kept, each once; past [`KEPT_BROKEN`] files the oldest files' go.
    pub(super) fn keep(&mut self, broken: &[BrokenLink]) {
        self.keep_capped(broken, KEPT_BROKEN);
    }

    pub(super) fn keep_capped(&mut self, broken: &[BrokenLink], cap: usize) {
        for link in broken {
            let kept = self.by_cause.entry(link.cause.clone()).or_insert_with(|| {
                self.order.push_back(link.cause.clone());
                Vec::new()
            });
            if !kept.contains(link) {
                kept.push(link.clone());
            }
        }
        while self.order.len() > cap {
            if let Some(oldest) = self.order.pop_front() {
                self.by_cause.remove(&oldest);
            }
        }
    }

    /// The links whose cause is one of `paths` (as given or canonical), taken.
    pub(super) fn take(&mut self, paths: &[std::path::PathBuf]) -> Vec<BrokenLink> {
        let mut taken = Vec::new();
        for path in paths {
            for key in [path.display().to_string(), super::canonical(path).display().to_string()] {
                if let Some(links) = self.by_cause.remove(&key) {
                    self.order.retain(|cause| *cause != key);
                    taken.extend(links);
                }
            }
        }
        taken
    }
}

/// The HEMP links and tags that updates of `paths` broke (plans/archive/Dev-HEMP.md §3.5, H32): those whose target a
/// save or pull of one of them removed, renamed or made a tombstone, each taken once. Empty when the index is not kept
/// here or was not built yet.
#[must_use]
pub fn take_broken_links(
    factory: &moqui_core::context::ExecutionContextFactory,
    paths: &[std::path::PathBuf],
) -> Vec<BrokenLink> {
    moqui_lib::sync::lock(&super::state(factory).broken).take(paths)
}

/// Of `links` (taken from [`take_broken_links`]), those the index holds broken still: a link whose row is gone (its
/// file rewrote it: another name, another place) or now resolves to an item that is not removed is dropped. A change
/// set writes its files one at a time, so a link one file broke can be repaired by a later file of the same set. When
/// the index cannot be read every link is kept.
#[must_use]
pub fn still_broken(factory: &moqui_core::context::ExecutionContextFactory, links: Vec<BrokenLink>) -> Vec<BrokenLink> {
    if links.is_empty() {
        return links;
    }
    let Some(facade) = factory.entity() else {
        return links;
    };
    let _lifted = moqui_core::entity::fence::lift();
    links
        .into_iter()
        .filter(|link| match broken_still(&facade, link) {
            Ok(broken) => broken,
            Err(err) => {
                tracing::warn!(
                    "HEMP broken link {} in {}: not checked again: {err}",
                    link.to_name,
                    link.path
                );
                true
            }
        })
        .collect()
}

/// Whether the index has `link`'s row unresolved, or resolved to a removed item.
fn broken_still(facade: &moqui_core::entity::EntityFacade, link: &BrokenLink) -> Result<bool, moqui_lib::error::Error> {
    use moqui_lib::object::Value;
    let rows = facade
        .find(super::REF)?
        .disable_authz()
        .eq("filePath", Value::string(&link.path))
        .eq("fromArtifactId", Value::string(&link.from))
        .eq("refType", Value::string(&link.ref_type))
        .eq("toName", Value::string(&link.to_name))
        .list()?
        .into_values();
    for row in &rows {
        let reference = super::ref_of(row);
        if !reference.resolved {
            return Ok(true);
        }
        let Some(target) = reference.to_id else {
            return Ok(true);
        };
        let removed = facade
            .find(super::ARTIFACT)?
            .disable_authz()
            .eq("devArtifactId", Value::string(&target))
            .one()?
            .as_ref()
            .map(super::artifact_of)
            .is_none_or(|artifact| is_removed(&artifact));
        if removed {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "hemp_tests.rs"]
mod tests;
