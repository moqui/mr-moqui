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

//! The HEMP check (plans/Dev-HEMP.md §3.5 "The check", §8): `moqui check --hemp`, the Problems of a save in Dev AIDE,
//! and the HEMP links a change broke (H32). Three parts:
//!
//! - [`file_problems`], what one file's text says alone: a duplicate id, a link of a type not allowed there or with its
//!   target in the wrong attribute, an idea marked incorporated with no `incorporates` link, and the story sentence
//!   checks (an activity with no actor, "System" as an actor, an action starting with a verb the book replaces).
//! - [`link_problems`] and [`loop_problems`], over an index ([`DocIndex`]: the memory index of `moqui check`, the rows
//!   of a server): a link or tag to nothing or to something removed, into a component not loaded, through an alias, to
//!   a target of a kind its type does not allow, a built-for link with no tag, a tag with no link, a loop of detailed
//!   stories.
//! - [`check_components`], the command line's run of both over the components asked for, with the framework's own
//!   Rust tags ([`crate_tag_problems`]) in its checkout.
//!
//! Every rule is a warning but the duplicate id and the loop, which are errors ([`RULES`]).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::node::MNode;

use super::registry::{self, Tag, Target};
use super::{Reference, REF_TYPE_PREFIX};
use crate::autodoc::source::{DocIndex, MemorySource};
use crate::index::extract::{short_of, ArtifactRow, FileInfo};
use crate::index::hemp::{self as indexed, BrokenLink, Dropped, FILE_KIND, TAG_REF_TYPE};
use crate::index::{Direction, MemoryIndex, RefEntry};
use crate::{ArtifactKind, Problem, Severity};

/// A link or tag to nothing: no artifact has its reference or id, or the one that had it is removed.
pub const BROKEN: &str = "hemp.broken";
/// A built-for link whose target, in a writable component, has no tag naming the item.
pub const UNTAGGED: &str = "hemp.untagged";
/// A tag naming an item that has no link to the tagged artifact.
pub const UNLINKED: &str = "hemp.unlinked";
/// Two items of one id in a file.
pub const DUPLICATE_ID: &str = "hemp.duplicate-id";
/// A loop of detailed stories.
pub const LOOP: &str = "hemp.loop";
/// A link or tag that resolves through an item's earlier reference (`was`).
pub const ALIAS: &str = "hemp.alias";
/// A link into a component that is not loaded.
pub const UNVERIFIABLE: &str = "hemp.unverifiable";
/// A link whose target is of a kind its type does not point to.
pub const KIND: &str = "hemp.kind";
/// A link of a type not allowed from its item, or with its target in the wrong attribute.
pub const TYPE: &str = "hemp.type";
/// An idea marked incorporated that names no activity.
pub const IDEA: &str = "hemp.idea";
/// An activity with no actor.
pub const NO_ACTOR: &str = "hemp.story.no-actor";
/// "System" as an actor.
pub const SYSTEM_ACTOR: &str = "hemp.story.system-actor";
/// An action that starts with a verb the book replaces.
pub const VERB: &str = "hemp.story.verb";
/// A board that does not read as JSON.
pub const BOARD: &str = "hemp.board";

/// Each rule with its severity and what it is.
pub const RULES: &[(&str, Severity, &str)] = &[
    (
        BROKEN,
        Severity::Warning,
        "a link or tag names nothing, or an item that is removed",
    ),
    (
        UNTAGGED,
        Severity::Warning,
        "a built-for link's target, in a writable component, has no tag naming the item",
    ),
    (
        UNLINKED,
        Severity::Warning,
        "a tag names an item that has no link to the tagged artifact",
    ),
    (DUPLICATE_ID, Severity::Error, "two items of one id in a file"),
    (LOOP, Severity::Error, "a loop of detailed stories"),
    (
        ALIAS,
        Severity::Warning,
        "a link or tag resolves through an item's earlier reference",
    ),
    (
        UNVERIFIABLE,
        Severity::Warning,
        "a link into a component that is not loaded",
    ),
    (
        KIND,
        Severity::Warning,
        "a link's target is of a kind its type does not point to",
    ),
    (
        TYPE,
        Severity::Warning,
        "a link of a type not allowed from its item, or with its target in the wrong attribute",
    ),
    (IDEA, Severity::Warning, "an idea marked incorporated names no activity"),
    (NO_ACTOR, Severity::Warning, "an activity has no actor"),
    (SYSTEM_ACTOR, Severity::Warning, "System is not an actor"),
    (VERB, Severity::Warning, "an action starts with a system-specific verb"),
    (BOARD, Severity::Warning, "a board does not read"),
];

/// The verbs a story's action does not start with (the book, Gathering Requirements): system-specific terms, where
/// "record" and "review" say what the actor does.
const REPLACED_VERBS: &[&str] = &["submit", "submits", "enter", "enters", "display", "displays"];

fn problem(path: &str, line: u32, column: u32, rule: &str, message: String) -> Problem {
    let severity = RULES
        .iter()
        .find(|(name, _, _)| *name == rule)
        .map_or(Severity::Warning, |(_, severity, _)| *severity);
    Problem {
        path: path.to_string(),
        line,
        column,
        severity,
        rule: rule.to_string(),
        message,
        skill: None,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// One file's text.

/// The problems the text of the HEMP file at `path` (`component://<component>/hemp/...` its `location`) has alone: of an
/// XML file its duplicate ids, the links the extractor leaves out (a type not allowed there, a target in the wrong
/// attribute, a target that is no reference), an idea marked incorporated with no link, and the story sentence checks;
/// of a board, that it does not read. A file that does not parse has none here: the XML check reports it.
#[must_use]
pub fn file_problems(path: &str, location: &str, component: &str, text: &str) -> Vec<Problem> {
    if location.ends_with(".excalidraw") {
        return board_problems(path, text);
    }
    let info = FileInfo {
        path,
        location,
        component,
        kind: ArtifactKind::Hemp,
    };
    let Ok(Some(checked)) = indexed::checked_xml(&info, text) else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    for (id, at) in &checked.duplicates {
        let first = at[0];
        for (line, column) in &at[1..] {
            problems.push(problem(
                path,
                *line,
                *column,
                DUPLICATE_ID,
                format!(
                    "the id {id} is the item's at line {} too: an id is one item's, so a link to it would name either",
                    first.0
                ),
            ));
        }
    }
    for dropped in &checked.dropped {
        let rule = match dropped.dropped {
            Dropped::Type | Dropped::Attribute => TYPE,
            Dropped::Target => BROKEN,
        };
        problems.push(problem(
            path,
            dropped.line,
            dropped.column,
            rule,
            format!("{}: the link is left out", dropped.message),
        ));
    }
    if let Ok(root) = MNode::parse_text(path, text) {
        sentence_problems(path, &root, &mut problems);
    }
    problems.sort_by_key(|problem| (problem.line, problem.column));
    problems
}

/// The board problems: one that does not read as JSON. Its links are checked as references ([`link_problems`]).
fn board_problems(path: &str, text: &str) -> Vec<Problem> {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(_) => Vec::new(),
        Err(err) => vec![problem(
            path,
            u32::try_from(err.line()).unwrap_or(0),
            u32::try_from(err.column()).unwrap_or(0),
            BOARD,
            format!("the board does not read as JSON, so its links are not known: {err}"),
        )],
    }
}

/// The checks of §8 that read one item: an idea marked incorporated with no `incorporates` link; an activity with no
/// actor, with System as one, or whose action starts with a verb the book replaces. A removed item is not checked.
fn sentence_problems(path: &str, root: &MNode, problems: &mut Vec<Problem>) {
    let mut stack = vec![root.clone()];
    while let Some(node) = stack.pop() {
        for child in node.child_iter() {
            stack.push(child.clone());
            if child.attribute_is("removed", "true") {
                continue;
            }
            let id = child.attribute("id").unwrap_or_default();
            let at = (child.line(), child.column());
            match (root.name().as_str(), child.name().as_str()) {
                ("requirements", "idea") if child.attribute_is("status", "incorporated") => {
                    let linked = child
                        .children_named("link")
                        .iter()
                        .any(|link| link.attribute_is("type", "incorporates"));
                    if !linked {
                        problems.push(problem(
                            path,
                            at.0,
                            at.1,
                            IDEA,
                            format!(
                                "idea {id} is marked incorporated and names no activity: link the activities that \
                                 incorporate it (incorporates), or mark it open"
                            ),
                        ));
                    }
                }
                ("process-story", "activity") => activity_problems(path, &child, &id, at, problems),
                _ => {}
            }
        }
    }
}

fn activity_problems(path: &str, activity: &MNode, id: &str, at: (u32, u32), problems: &mut Vec<Problem>) {
    let actors = activity.attribute("actors").unwrap_or_default();
    let names: Vec<&str> = actors
        .split_whitespace()
        .map(|actor| actor.rsplit(':').next().unwrap_or(actor))
        .collect();
    if names.is_empty() {
        problems.push(problem(
            path,
            at.0,
            at.1,
            NO_ACTOR,
            format!("activity {id} has no actor: a story's sentence is an actor performing an action"),
        ));
    }
    if names.iter().any(|name| name.eq_ignore_ascii_case("system")) {
        problems.push(problem(
            path,
            at.0,
            at.1,
            SYSTEM_ACTOR,
            format!(
                "activity {id} has System as an actor: a story does not name the system being built; what happens \
                 automatically is the company's (\"Company automatically ...\")"
            ),
        ));
    }
    let action = activity
        .first_named("action")
        .and_then(|action| action.text())
        .unwrap_or_default();
    let first = action
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if REPLACED_VERBS.contains(&first.as_str()) {
        problems.push(problem(
            path,
            at.0,
            at.1,
            VERB,
            format!(
                "activity {id}'s action starts with \"{first}\", a system-specific verb: say what the actor does, as \
                 \"records\" or \"reviews\""
            ),
        ));
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Links over an index.

/// What is known of the components a check reads: which a built-for link's target must carry its tag in.
pub struct Scope<'a> {
    /// Whether a component's files are the user's to write (§3.4: never a locked upstream file).
    pub writable: &'a dyn Fn(&str) -> bool,
}

/// The owner of a link's target, for telling a target not there from one not loaded.
enum Owner {
    /// A component named in the target (a HEMP reference, a `component://` location).
    Component(String),
    /// The first segment of an entity's, a service's or a REST path's name, with the kinds that have such names.
    Package(&'static [&'static str], String),
    Unknown,
}

/// The owner of a link's target written as `to_name`, a reference ([`crate::index::ToKind::Hemp`], `to_kind` "hemp")
/// or an index id.
fn owner_of(to_kind: &str, to_name: &str) -> Owner {
    if to_kind == "hemp" {
        return Reference::parse(to_name)
            .and_then(|reference| reference.component)
            .map_or(Owner::Unknown, Owner::Component);
    }
    if let Some((_, rest)) = to_name.split_once("component://") {
        return rest
            .split_once('/')
            .map_or(Owner::Unknown, |(component, _)| Owner::Component(component.to_string()));
    }
    let Some((kind, name)) = to_name.split_once(':') else {
        return Owner::Unknown;
    };
    if indexed::is_hemp_kind(kind) {
        return name
            .split_once(':')
            .map_or(Owner::Unknown, |(component, _)| Owner::Component(component.to_string()));
    }
    const ENTITIES: &[&str] = &["entity", "view-entity"];
    let head = |separator: char| name.split(separator).next().unwrap_or(name).to_string();
    match kind {
        "entity" | "view-entity" | "extend-entity" | "field" | "relationship" => Owner::Package(ENTITIES, head('.')),
        "service" => Owner::Package(&["service"], head('.')),
        "rest" => Owner::Package(
            &["rest"],
            name.trim_start_matches('/').split('/').next().unwrap_or("").to_string(),
        ),
        _ => Owner::Unknown,
    }
}

/// The first segment of an artifact's name, as [`owner_of`] takes it for its kind.
fn head_of(artifact: &ArtifactRow) -> String {
    let name = artifact
        .id
        .split_once(':')
        .map_or(artifact.id.as_str(), |(_, name)| name);
    if artifact.kind == "rest" {
        name.trim_start_matches('/').split('/').next().unwrap_or("").to_string()
    } else {
        name.split('.').next().unwrap_or(name).to_string()
    }
}

/// The kinds and short name of what a link names, for offering where it may have moved: of a HEMP reference its item
/// kinds and id, or its file's kind and name; of an index id its kind and short name.
fn kinds_and_short(to_kind: &str, to_name: &str) -> Option<(Vec<&'static str>, String)> {
    if to_kind == "hemp" {
        let reference = Reference::parse(to_name)?;
        let file = registry::file_of_path(&format!("{}.xml", reference.path))
            .or_else(|| registry::file_of_path(&format!("{}.excalidraw", reference.path)));
        return Some(match (&reference.id, file) {
            (Some(id), Some(file)) => (
                registry::ITEMS
                    .iter()
                    .filter(|item| item.root == file.root)
                    .map(|item| item.kind)
                    .collect(),
                id.clone(),
            ),
            (Some(id), None) => (registry::ITEMS.iter().map(|item| item.kind).collect(), id.clone()),
            (None, Some(file)) => (vec![file.kind], reference.name().to_string()),
            (None, None) => return None,
        });
    }
    let (kind, name) = to_name.split_once(':')?;
    let kind = registry::LINKS.iter().find_map(|link| match link.to {
        Target::Artifact(kinds) => kinds.iter().find(|known| **known == kind).copied(),
        _ => None,
    })?;
    let short = match kind {
        "form" | "transition" => name.rsplit('#').next().unwrap_or(name).to_string(),
        _ => short_of(kind, name),
    };
    Some((vec![kind], short))
}

/// The checks of links over one index, with what it read once kept.
struct Links<'a> {
    source: &'a dyn DocIndex,
    scope: &'a Scope<'a>,
    /// The first segments of the names of each kind's artifacts ([`Owner::Package`]), read at the first need.
    heads: RefCell<HashMap<&'static str, HashSet<String>>>,
    /// The artifacts of each kind, read at the first need of a moved-to candidate.
    of_kind: RefCell<HashMap<&'static str, Vec<ArtifactRow>>>,
}

impl Links<'_> {
    /// Whether a loaded artifact of `kinds` has a name starting with `head`.
    fn head_known(&self, kinds: &'static [&'static str], head: &str) -> bool {
        let mut heads = self.heads.borrow_mut();
        kinds.iter().any(|kind| {
            heads
                .entry(kind)
                .or_insert_with(|| {
                    self.source
                        .artifacts(&[kind])
                        .unwrap_or_default()
                        .iter()
                        .map(head_of)
                        .collect()
                })
                .contains(head)
        })
    }

    /// The names of up to three artifacts of the kinds and short name of what a broken link names.
    fn moved_to(&self, to_kind: &str, to_name: &str) -> Vec<String> {
        let Some((kinds, short)) = kinds_and_short(to_kind, to_name) else {
            return Vec::new();
        };
        let mut of_kind = self.of_kind.borrow_mut();
        let mut found = Vec::new();
        for kind in kinds {
            let artifacts = of_kind
                .entry(kind)
                .or_insert_with(|| self.source.artifacts(&[kind]).unwrap_or_default());
            found.extend(
                artifacts
                    .iter()
                    .filter(|artifact| artifact.short_name == short && !indexed::is_removed(artifact))
                    .map(indexed::link_name),
            );
        }
        found.sort();
        found.dedup();
        found.truncate(3);
        found
    }

    /// The problem of a link or tag that resolves to nothing: not verifiable when its component is not loaded, else
    /// broken.
    fn unresolved(&self, path: &str, line: u32, ref_type: &str, to_kind: &str, to_name: &str) -> Problem {
        let what = match ref_type {
            TAG_REF_TYPE => "the tag",
            _ => "the link",
        };
        match owner_of(to_kind, to_name) {
            Owner::Component(component) if !self.source.loaded(&component) => {
                return problem(
                    path,
                    line,
                    0,
                    UNVERIFIABLE,
                    format!("{what} names {to_name} in {component}, which is not loaded, so it is not verifiable"),
                );
            }
            Owner::Package(kinds, head) if !self.head_known(kinds, &head) => {
                return problem(
                    path,
                    line,
                    0,
                    UNVERIFIABLE,
                    format!(
                        "{what} names {to_name}, and no loaded component has a name in {head}, so it is not verifiable"
                    ),
                );
            }
            _ => {}
        }
        let message = match ref_type {
            "hemp-actor" => {
                let reference = Reference::parse(to_name);
                let (component, actor) = reference.as_ref().map_or(("", to_name), |reference| {
                    (
                        reference.component.as_deref().unwrap_or_default(),
                        reference.id.as_deref().unwrap_or_default(),
                    )
                });
                format!("the actor {actor} is not defined in {component}'s actors.xml")
            }
            "hemp-detail" => format!("the detailed story {to_name} does not exist"),
            _ => format!("{what} names {to_name}, which does not exist"),
        };
        problem(
            path,
            line,
            0,
            BROKEN,
            with_moved_to(message, &self.moved_to(to_kind, to_name)),
        )
    }

    /// The problems of a link or tag that resolves to `target`: removed, through an alias, of a kind its type does not
    /// point to.
    fn resolved(&self, entry: &RefEntry, from_kind: &str, target: &ArtifactRow) -> Vec<Problem> {
        let what = if entry.ref_type == TAG_REF_TYPE {
            "the tag"
        } else {
            "the link"
        };
        if indexed::is_removed(target) {
            let message = format!("{what} names {}, which is removed", entry.to_name);
            return vec![problem(
                &entry.path,
                entry.line,
                0,
                BROKEN,
                with_moved_to(message, &self.moved_to(&entry.to_kind, &entry.to_name)),
            )];
        }
        let mut problems = Vec::new();
        if entry.to_kind == "hemp" && target.name != entry.to_name {
            problems.push(problem(
                &entry.path,
                entry.line,
                0,
                ALIAS,
                format!("{what} names {}, which moved: it is {} now", entry.to_name, target.name),
            ));
        }
        if let Some(row) = registry::rows_of_ref_type(&entry.ref_type).find(|row| row.from.contains(&from_kind)) {
            let allowed: &[&str] = match row.to {
                Target::Hemp(kinds) | Target::Artifact(kinds) => kinds,
                Target::File => &[FILE_KIND],
                Target::Any => &[],
            };
            if !allowed.is_empty() && !allowed.contains(&target.kind.as_str()) {
                problems.push(problem(
                    &entry.path,
                    entry.line,
                    0,
                    KIND,
                    format!(
                        "a {} link from {} {from_kind} names {}, {} {}: it points to {} only",
                        row.name,
                        article(from_kind),
                        target.name,
                        article(&target.kind),
                        target.kind,
                        allowed.join(", ")
                    ),
                ));
            }
        }
        problems
    }

    /// The built-for link `entry` from `item`, when its target (a file of `component` when it has no artifact) is in a
    /// writable component and has no tag naming the item.
    fn untagged(&self, entry: &RefEntry, item: &ArtifactRow, target: Option<&ArtifactRow>) -> Option<Problem> {
        let row = registry::rows_of_ref_type(&entry.ref_type).find(|row| row.from.contains(&item.kind.as_str()))?;
        if row.tag != Tag::Yes {
            return None;
        }
        let component = match target {
            Some(target) => target.component.clone(),
            None => match owner_of(&entry.to_kind, &entry.to_name) {
                Owner::Component(component) => component,
                _ => return None,
            },
        };
        if !(self.scope.writable)(&component) {
            return None;
        }
        let tagged = target.is_some_and(|target| {
            self.source
                .refs_of_type(&target.id, Direction::Out, TAG_REF_TYPE)
                .unwrap_or_default()
                .iter()
                .any(|tag| tag.from == target.id && tag.to_id.as_deref() == Some(item.id.as_str()))
        });
        if tagged {
            return None;
        }
        let shown = target.map_or(entry.to_name.as_str(), |target| target.id.as_str());
        Some(problem(
            &entry.path,
            entry.line,
            0,
            UNTAGGED,
            format!(
                "{} {} {shown}, which has no tag naming it: add `hemp: {}` in a comment before it",
                item.name, row.name, item.name
            ),
        ))
    }

    /// The tag `entry` on `tagged`, when the item it names has no link to `tagged`.
    fn unlinked(&self, entry: &RefEntry, tagged: &ArtifactRow, item: &ArtifactRow) -> Option<Problem> {
        let linked = self
            .source
            .refs_of_type(&item.id, Direction::Out, REF_TYPE_PREFIX)
            .unwrap_or_default()
            .iter()
            .any(|link| link.from == item.id && link.to_id.as_deref() == Some(tagged.id.as_str()));
        (!linked).then(|| {
            problem(
                &entry.path,
                entry.line,
                0,
                UNLINKED,
                format!(
                    "the tag names {}, which has no link to {}: add the link in its HEMP file, or remove the tag",
                    item.name, tagged.id
                ),
            )
        })
    }
}

/// `message`, with where the target may have moved when anything of its kind and short name is there.
fn with_moved_to(message: String, candidates: &[String]) -> String {
    if candidates.is_empty() {
        message
    } else {
        format!("{message}; moved to {}?", candidates.join(" or "))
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

/// The problems of the HEMP links and tags from `from` (HEMP items and files, and artifacts carrying tags) in `source`:
/// broken, not verifiable, through an alias, of a kind the type does not point to, a built-for link with no tag in a
/// writable component ([`Scope::writable`]), and a tag with no link (on an artifact of a file the index reads, not a
/// `file:` one read only for its tags). An index that cannot be read gives what was found before.
#[must_use]
pub fn link_problems(source: &dyn DocIndex, from: &[ArtifactRow], scope: &Scope<'_>) -> Vec<Problem> {
    let by_id: HashMap<&str, &ArtifactRow> = from.iter().map(|artifact| (artifact.id.as_str(), artifact)).collect();
    let ids: Vec<&str> = by_id.keys().copied().collect();
    let entries = match source.refs_of_type_ids(&ids, Direction::Out, REF_TYPE_PREFIX) {
        Ok(entries) => entries,
        Err(err) => {
            tracing::error!("HEMP check: the links were not read: {err}");
            return Vec::new();
        }
    };
    let links = Links {
        source,
        scope,
        heads: RefCell::default(),
        of_kind: RefCell::default(),
    };
    let mut seen = HashSet::new();
    let mut problems = Vec::new();
    for entry in &entries {
        // a parent's list has its children's links too
        let Some(item) = by_id.get(entry.from.as_str()) else {
            continue;
        };
        if !seen.insert((
            entry.path.clone(),
            entry.line,
            entry.from.clone(),
            entry.ref_type.clone(),
            entry.to_name.clone(),
        )) {
            continue;
        }
        if !entry.resolved {
            problems.push(links.unresolved(&entry.path, entry.line, &entry.ref_type, &entry.to_kind, &entry.to_name));
            continue;
        }
        let target = match (&entry.other, &entry.to_id) {
            (Some(other), _) => Some(other.clone()),
            (None, Some(id)) => source.describe(id).ok().flatten(),
            (None, None) => None,
        };
        if let Some(target) = &target {
            let found = links.resolved(entry, &item.kind, target);
            let removed = found.iter().any(|problem| problem.rule == BROKEN);
            problems.extend(found);
            if removed {
                continue;
            }
        }
        if entry.ref_type == TAG_REF_TYPE {
            if let Some(target) = target.as_ref().filter(|_| item.kind != FILE_KIND) {
                problems.extend(links.unlinked(entry, item, target));
            }
        } else {
            problems.extend(links.untagged(entry, item, target.as_ref()));
        }
    }
    problems
}

/// The loops of detailed stories through each of `stories` (§3.5: a loop can arrive by a merge or a pull as well as by
/// a save): each `detail` link of a story whose detailed story leads back to it, an error naming the loop.
#[must_use]
pub fn loop_problems(source: &dyn DocIndex, stories: &[ArtifactRow]) -> Vec<Problem> {
    let details = RefCell::new(HashMap::<String, Vec<RefEntry>>::new());
    let details_of = |story: &str| -> Vec<RefEntry> {
        details
            .borrow_mut()
            .entry(story.to_string())
            .or_insert_with(|| {
                source
                    .refs_of_type(story, Direction::Out, "hemp-detail")
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|entry| entry.to_id.as_deref().is_some_and(|id| id.starts_with("story:")))
                    .collect()
            })
            .clone()
    };
    let mut problems = Vec::new();
    for story in stories.iter().filter(|story| story.kind == "story") {
        for detail in details_of(&story.id) {
            let Some(next) = detail.to_id.as_deref() else {
                continue;
            };
            // the way from the detailed story back to this one, by a walk with a visited set
            let mut back: HashMap<String, String> = HashMap::new();
            let mut queue = VecDeque::from([next.to_string()]);
            let mut visited = HashSet::from([next.to_string()]);
            let mut found = next == story.id;
            while let (false, Some(at)) = (found, queue.pop_front()) {
                for step in details_of(&at) {
                    let Some(to) = step.to_id else {
                        continue;
                    };
                    if visited.insert(to.clone()) {
                        back.insert(to.clone(), at.clone());
                        if to == story.id {
                            found = true;
                            break;
                        }
                        queue.push_back(to);
                    }
                }
            }
            if !found {
                continue;
            }
            // back from this story to the detailed one, then this story in front: this → next → ... → this
            let mut way = vec![story.id.clone()];
            let mut at = story.id.clone();
            while at != next {
                let Some(before) = back.get(&at) else {
                    break;
                };
                way.push(before.clone());
                at = before.clone();
            }
            way.push(story.id.clone());
            way.reverse();
            let named: Vec<&str> = way.iter().map(|id| id.strip_prefix("story:").unwrap_or(id)).collect();
            problems.push(problem(
                &detail.path,
                detail.line,
                0,
                LOOP,
                format!(
                    "the detailed stories loop: {}; a walk of the stories would never end",
                    named.join(" → ")
                ),
            ));
        }
    }
    problems
}

/// The problem of a HEMP link or tag a change broke (H32): in the HEMP file (or the tagged file) at its line.
#[must_use]
pub fn broken_link_problem(link: &BrokenLink) -> Problem {
    let what = if link.ref_type == TAG_REF_TYPE {
        "the tag"
    } else {
        "the link"
    };
    let target = link
        .target
        .split_once(':')
        .map_or(link.target.as_str(), |(_, name)| name);
    problem(
        &link.path,
        link.line,
        link.column,
        BROKEN,
        with_moved_to(
            format!(
                "{what} names {}, which this change removed or renamed ({target})",
                link.to_name
            ),
            &link.moved_to,
        ),
    )
}

// ---------------------------------------------------------------------------------------------------------------------
// A save.

/// The HEMP problems of a save of `text`, the HEMP file or board at `path` (`location` in `component`), for the
/// Problems of a save in Dev AIDE (§8): [`file_problems`], and with `indexed` (a file the save reloaded, so the rows
/// hold its links now) and the server's index built, its own links and tags ([`link_problems`]) and the detail loops
/// through its story ([`loop_problems`]) over the rows. One file's links: a few queries.
#[must_use]
pub fn save_problems(
    factory: &std::sync::Arc<ExecutionContextFactory>,
    path: &Path,
    location: &str,
    component: &str,
    text: &str,
    indexed: bool,
    scope: &Scope<'_>,
) -> Vec<Problem> {
    let display = path.display().to_string();
    let mut problems = file_problems(&display, location, component, text);
    if !indexed || !crate::index::is_built(factory) {
        return problems;
    }
    let located = crate::index::Located {
        path: path.to_path_buf(),
        component: component.to_string(),
        location: location.to_string(),
        kind: if location.ends_with(".excalidraw") {
            ArtifactKind::Board
        } else {
            ArtifactKind::Hemp
        },
    };
    // the artifacts of the text saved; a file that does not read has its problem from the XML check
    let Ok(read) = located.extract_text(factory, text) else {
        return problems;
    };
    let source = crate::autodoc::source::DbSource::new(std::sync::Arc::clone(factory));
    problems.extend(link_problems(&source, &read.artifacts, scope));
    problems.extend(loop_problems(&source, &read.artifacts));
    problems.sort_by_key(|problem| (problem.line, problem.column));
    problems.dedup();
    problems
}

// ---------------------------------------------------------------------------------------------------------------------
// The command line.

/// The components `moqui check --hemp` treats as written by the user (§3.4: a built-for link's target carries its tag
/// only in one): every loaded component but those of the framework's own `base` set
/// (`runtime/components/base/...`), which an application does not edit. Dev AIDE uses its own rule, the site
/// components and the upstream lock.
#[must_use]
pub fn writable_components(factory: &ExecutionContextFactory) -> HashSet<String> {
    factory
        .components()
        .iter()
        .filter(|component| {
            component
                .location
                .parent()
                .and_then(Path::file_name)
                .is_none_or(|set| set != "base")
        })
        .map(|component| component.name.clone())
        .collect()
}

/// The problems of `index`'s HEMP links and tags in `components`, and of the detail loops through their stories: the
/// index part of [`check_components`].
#[must_use]
pub fn index_problems(index: &MemoryIndex, components: &[String], scope: &Scope<'_>) -> Vec<Problem> {
    let source = MemorySource::new(index);
    let linking: HashSet<&str> = index
        .refs
        .iter()
        .filter(|(_, row)| row.ref_type.starts_with(REF_TYPE_PREFIX))
        .map(|(_, row)| row.from.as_str())
        .collect();
    let from: Vec<ArtifactRow> = index
        .artifacts
        .iter()
        .filter(|artifact| components.contains(&artifact.component) && linking.contains(artifact.id.as_str()))
        .cloned()
        .collect();
    let stories: Vec<ArtifactRow> = index
        .artifacts
        .iter()
        .filter(|artifact| artifact.kind == "story" && components.contains(&artifact.component))
        .cloned()
        .collect();
    let mut problems = link_problems(&source, &from, scope);
    problems.extend(loop_problems(&source, &stories));
    problems
}

/// The tags in the Rust files under `crates_dir` (the framework's `crates/`, §3.4), resolved in `index`: a tag to
/// nothing or to a removed item is broken, one into a component not loaded not verifiable, one through an alias
/// named. They have no HEMP side, so they are never unlinked.
#[must_use]
pub fn crate_tag_problems(index: &MemoryIndex, crates_dir: &Path) -> Vec<Problem> {
    let source = MemorySource::new(index);
    let scope = Scope { writable: &|_| false };
    let links = Links {
        source: &source,
        scope: &scope,
        heads: RefCell::default(),
        of_kind: RefCell::default(),
    };
    let mut files = Vec::new();
    rust_files(crates_dir, &mut files);
    let mut problems = Vec::new();
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let path = file.display().to_string();
        for (line, refs) in indexed::tag_lines(&text) {
            for reference in refs {
                let name = reference.to_string();
                match index.resolver.hemp_target(&name).and_then(|id| index.describe(&id)) {
                    None => problems.push(links.unresolved(&path, line, TAG_REF_TYPE, "hemp", &name)),
                    Some(target) => {
                        let entry = RefEntry {
                            path: path.clone(),
                            line,
                            ref_type: TAG_REF_TYPE.to_string(),
                            from: format!("{FILE_KIND}:{path}"),
                            to_kind: "hemp".to_string(),
                            to_name: name,
                            to_id: Some(target.id.clone()),
                            resolved: true,
                            other: None,
                            calls: 0,
                            observed_only: false,
                            operation: String::new(),
                            origin: String::new(),
                            origin_hash: String::new(),
                        };
                        problems.extend(links.resolved(&entry, FILE_KIND, &target));
                    }
                }
            }
        }
    }
    problems
}

/// The `.rs` files under `dir`, but in a `target`, `tests`, `testdata` or hidden directory, and the tests beside the
/// code (`*_tests.rs`, `tests.rs`), whose tags are fixtures' text.
fn rust_files(dir: &Path, into: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("");
        if path.is_dir() {
            if !name.starts_with('.') && !matches!(name, "target" | "tests" | "testdata") {
                rust_files(&path, into);
            }
        } else if name.ends_with(".rs") && !name.ends_with("_tests.rs") && name != "tests.rs" {
            into.push(path);
        }
    }
}

/// `moqui check --hemp` over `components` (names of loaded components): the text of each of their HEMP files and
/// boards ([`file_problems`]), their links and tags and the detail loops through their stories over the memory index
/// of every loaded component ([`index_problems`], writable by [`writable_components`]), and with `crates_dir` the
/// framework's Rust tags ([`crate_tag_problems`]). In file and line order.
#[must_use]
pub fn check_components(
    factory: &ExecutionContextFactory,
    components: &[String],
    crates_dir: Option<&Path>,
) -> Vec<Problem> {
    let index = MemoryIndex::build(factory);
    let writable = writable_components(factory);
    let scope = Scope {
        writable: &|component| writable.contains(component),
    };
    let mut problems = Vec::new();
    for file in crate::index::component_files(factory)
        .iter()
        .filter(|file| matches!(file.kind, ArtifactKind::Hemp | ArtifactKind::Board))
        .filter(|file| components.contains(&file.component))
    {
        let Ok(text) = std::fs::read_to_string(&file.path) else {
            continue;
        };
        problems.extend(file_problems(
            &file.path.display().to_string(),
            &file.location,
            &file.component,
            &text,
        ));
    }
    problems.extend(index_problems(&index, components, &scope));
    if let Some(dir) = crates_dir {
        problems.extend(crate_tag_problems(&index, dir));
    }
    problems.sort_by(|a, b| (&a.path, a.line, a.column, &a.rule).cmp(&(&b.path, b.line, b.column, &b.rule)));
    problems.dedup();
    problems
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
