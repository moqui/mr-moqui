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

//! The HEMP check (plans/archive/Dev-HEMP.md §3.5 "The check", §8): `moqui check --hemp`, the Problems of a save in Dev
//! AIDE, and the HEMP links a change broke (H32). Three parts:
//!
//! - [`file_problems`], what one file's text says alone: a duplicate id, a link of a type not allowed there or with its
//!   target in the wrong attribute, an idea marked incorporated with no `incorporates` link, and the story sentence
//!   checks (an activity with no actor, "System" as an actor, an action starting with a verb the book replaces), and what
//!   looks like a secret in a deployment plan.
//! - [`link_problems`] and [`loop_problems`], over an index ([`DocIndex`]: the memory index of `moqui check`, the rows
//!   of a server): a link or tag to nothing or to something removed, into a component not loaded, through an alias, to
//!   a target of a kind its type does not allow, a built-for link with no tag, a tag with no link, a link whose activity
//!   changed since its pin, a loop of detailed stories.
//! - [`check_components`], the command line's run of both over the components asked for, in the framework's
//!   checkout with the tags in its crates' Rust.
//!
//! Every rule is a warning but the duplicate id and the loop, which are errors ([`RULES`]).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::node::MNode;

use super::pin::is_changed;
use super::registry::{self, Tag, Target};
use super::secret::looks_secret;
use super::{owner, Reference, REF_TYPE_PREFIX};
use crate::autodoc::source::{DocIndex, MemorySource};
use crate::index::extract::{short_of, ArtifactRow, FileInfo};
use crate::index::hemp::{self as indexed, BrokenLink, Dropped, CRATE_SCHEME, FILE_KIND, TAG_REF_TYPE};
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
/// A link of a type not allowed from its item, with its target in the wrong attribute, or with a pin its type does not
/// take.
pub const TYPE: &str = "hemp.type";
/// A link whose activity says something else than when the link was made or last confirmed: its pin does not match
/// ([`super::pin`]).
pub const CHANGED: &str = "hemp.changed";
/// An idea marked incorporated that names no activity.
pub const IDEA: &str = "hemp.idea";
/// An activity with no actor.
pub const NO_ACTOR: &str = "hemp.story.no-actor";
/// "System" as an actor.
pub const SYSTEM_ACTOR: &str = "hemp.story.system-actor";
/// An action that starts with a verb the book replaces.
pub const VERB: &str = "hemp.story.verb";
/// What looks like a secret in a deployment plan ([`super::secret`]).
pub const SECRET: &str = "hemp.secret";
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
        "a link of a type not allowed from its item, with its target in the wrong attribute, or with a pin its type does \
         not take",
    ),
    (
        CHANGED,
        Severity::Warning,
        "a link's activity says something else than when the link was made or last confirmed",
    ),
    (IDEA, Severity::Warning, "an idea marked incorporated names no activity"),
    (NO_ACTOR, Severity::Warning, "an activity has no actor"),
    (SYSTEM_ACTOR, Severity::Warning, "System is not an actor"),
    (VERB, Severity::Warning, "an action starts with a system-specific verb"),
    (
        SECRET,
        Severity::Warning,
        "a deployment plan has what looks like a password, a key or a token",
    ),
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
            Dropped::Type | Dropped::Attribute | Dropped::Pin => TYPE,
            Dropped::Target => BROKEN,
        };
        let left_out = if dropped.dropped == Dropped::Pin {
            "remove the pin"
        } else {
            "the link is left out"
        };
        problems.push(problem(
            path,
            dropped.line,
            dropped.column,
            rule,
            format!("{}: {left_out}", dropped.message),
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
/// actor, with System as one, or whose action starts with a verb the book replaces; what looks like a secret in a
/// deployment plan. A removed item is not checked, nor anything in it.
fn sentence_problems(path: &str, root: &MNode, problems: &mut Vec<Problem>) {
    let plan = root.has_name("deployment-plan");
    if plan {
        secret_problem(path, root, problems);
    }
    let mut stack = vec![root.clone()];
    while let Some(node) = stack.pop() {
        for child in node.child_iter() {
            if child.attribute_is("removed", "true") {
                continue;
            }
            stack.push(child.clone());
            if plan {
                secret_problem(path, &child, problems);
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

/// The problem of an element of a deployment plan whose own text or title looks like it has a secret in it: what it
/// looks like, never the text itself.
fn secret_problem(path: &str, node: &MNode, problems: &mut Vec<Problem>) {
    let looks = [node.text(), node.attribute("title")]
        .into_iter()
        .flatten()
        .find_map(|text| looks_secret(&text));
    if let Some(looks) = looks {
        problems.push(problem(
            path,
            node.line(),
            node.column(),
            SECRET,
            format!(
                "the {} has what looks like {}: a deployment plan names no password, key or token, only where it is kept",
                node.name(),
                looks.text()
            ),
        ));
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
    if kind == FILE_KIND {
        let name = name.rsplit('/').next().unwrap_or(name);
        return Some((vec![FILE_KIND], name.to_string()));
    }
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

/// The most places a broken link's message offers as where its target may have moved.
const MOVED_TO: usize = 3;

/// A link problem, with the owner its target is not verifiable in (for one warning per owner and file).
type Found = (Problem, Option<String>);

/// The checks of links over one index. Each asks the index a bounded question: a link's refs, a short name with a
/// small limit, one id by prefix.
struct Links<'a> {
    source: &'a dyn DocIndex,
    scope: &'a Scope<'a>,
}

impl Links<'_> {
    /// The names of up to [`MOVED_TO`] artifacts of the kinds and short name of what a broken link names.
    fn moved_to(&self, to_kind: &str, to_name: &str) -> Vec<String> {
        let Some((kinds, short)) = kinds_and_short(to_kind, to_name) else {
            return Vec::new();
        };
        // one more than kept, so a tombstone among them does not hide a live one
        let mut found: Vec<String> = self
            .source
            .with_short_name(&kinds, &short, MOVED_TO + 1)
            .unwrap_or_default()
            .iter()
            .filter(|artifact| !indexed::is_removed(artifact))
            .map(indexed::link_name)
            .collect();
        found.sort();
        found.dedup();
        found.truncate(MOVED_TO);
        found
    }

    /// The problem of a link or tag at `at` (path, line, column) that resolves to nothing: not verifiable when the
    /// owner of its target is not loaded or not told ([`owner::target_loaded`]), else broken.
    fn unresolved(&self, at: (&str, u32, u32), ref_type: &str, to_kind: &str, to_name: &str) -> Found {
        let (path, line, column) = at;
        let what = match ref_type {
            TAG_REF_TYPE => "the tag",
            _ => "the link",
        };
        let owner = owner::owner_of(to_kind, to_name);
        match owner::owner_loaded(self.source, &owner) {
            Some(true) => {}
            loaded => {
                let why = match (&owner, loaded) {
                    (owner::Owner::Component(component), _) => format!("{component} is not loaded"),
                    (owner::Owner::Package { package, .. }, _) => {
                        format!("no loaded component has anything in {package}")
                    }
                    (owner::Owner::Unknown, _) => "its name does not tell its component".to_string(),
                };
                return (
                    problem(
                        path,
                        line,
                        column,
                        UNVERIFIABLE,
                        format!("{what} names {to_name}, and {why}, so it is not verifiable"),
                    ),
                    owner.label(),
                );
            }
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
        (
            problem(
                path,
                line,
                column,
                BROKEN,
                with_moved_to(message, &self.moved_to(to_kind, to_name)),
            ),
            None,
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
                entry.column,
                BROKEN,
                with_moved_to(message, &self.moved_to(&entry.to_kind, &entry.to_name)),
            )];
        }
        let mut problems = Vec::new();
        if entry.to_kind == "hemp" && target.name != entry.to_name {
            problems.push(problem(
                &entry.path,
                entry.line,
                entry.column,
                ALIAS,
                format!("{what} names {}, which moved: it is {} now", entry.to_name, target.name),
            ));
        }
        if let Some(row) = registry::rows_of_ref_type(&entry.ref_type).find(|row| row.from.contains(&from_kind)) {
            let allowed: &[&str] = match row.to {
                Target::Hemp(kinds) | Target::Artifact(kinds) => kinds,
                // a script is a file the index reads as an artifact of its own
                Target::File => &[FILE_KIND, "script"],
                Target::Page => &[FILE_KIND],
                Target::Any => &[],
            };
            if !allowed.is_empty() && !allowed.contains(&target.kind.as_str()) {
                problems.push(problem(
                    &entry.path,
                    entry.line,
                    entry.column,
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
            None if entry.to_name.contains(CRATE_SCHEME) => crate::index::CRATES_COMPONENT.to_string(),
            None => match owner::owner_of(&entry.to_kind, &entry.to_name) {
                owner::Owner::Component(component) => component,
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
        let place = if row.to == Target::Page {
            "a comment on a line of its own"
        } else {
            "a comment before it"
        };
        Some(problem(
            &entry.path,
            entry.line,
            entry.column,
            UNTAGGED,
            format!(
                "{} {} {shown}, which has no tag naming it: add `hemp: {}` in {place}",
                item.name, row.name, item.name
            ),
        ))
    }

    /// The link `entry` from `item` to the activity `target`, when that says something else than the link's pin.
    fn changed(&self, entry: &RefEntry, item: &ArtifactRow, target: &ArtifactRow) -> Option<Problem> {
        is_changed(entry.pin.as_deref(), indexed::pin_of(target)).then(|| {
            problem(
                &entry.path,
                entry.line,
                entry.column,
                CHANGED,
                format!(
                    "{} was changed since {} was linked to it or last confirmed: read what it says now, and when the \
                     link still fits, confirm it (Still fits in Dev AIDE, or moqui check --hemp --repin {})",
                    target.name, item.name, item.name
                ),
            )
        })
    }

    /// The tag `entry` on `tagged`, when the item it names has no link to `tagged`. An item is linked by its file's link
    /// of a type the registry declares to cover its items ([`registry::LinkType::covers_items`]): a scenario's `spec`
    /// link covers the tag of each step above the feature made for it (§3.4). No other link covers an item.
    fn unlinked(&self, entry: &RefEntry, tagged: &ArtifactRow, item: &ArtifactRow) -> Option<Problem> {
        let links_tagged = |from: &str| -> Vec<String> {
            self.source
                .refs_of_type(from, Direction::Out, REF_TYPE_PREFIX)
                .unwrap_or_default()
                .into_iter()
                .filter(|link| link.from == from && link.to_id.as_deref() == Some(tagged.id.as_str()))
                .map(|link| link.ref_type)
                .collect()
        };
        let linked = !links_tagged(&item.id).is_empty()
            || file_of_item(item).is_some_and(|file| {
                let file_kind = file.split_once(':').map_or("", |(kind, _)| kind);
                links_tagged(&file).iter().any(|ref_type| {
                    registry::rows_of_ref_type(ref_type).any(|row| row.covers_items && row.from.contains(&file_kind))
                })
            });
        (!linked).then(|| {
            problem(
                &entry.path,
                entry.line,
                entry.column,
                UNLINKED,
                format!(
                    "the tag names {}, which has no link to {}: add the link in its HEMP file, or remove the tag",
                    item.name, tagged.id
                ),
            )
        })
    }
}

/// `found` with the not-verifiable warnings of one file into one owner (a component or a package) made one, at the
/// first, saying how many more there are: a design that maps fifty fields of a component not loaded says so once.
fn collapse(found: Vec<Found>) -> Vec<Problem> {
    let mut first: HashMap<(String, String), usize> = HashMap::new();
    let mut more: Vec<usize> = Vec::new();
    let mut problems: Vec<Problem> = Vec::new();
    for (problem, owner) in found {
        if let Some(owner) = owner {
            let key = (problem.path.clone(), owner);
            if let Some(at) = first.get(&key) {
                more[*at] += 1;
                continue;
            }
            first.insert(key, problems.len());
        }
        problems.push(problem);
        more.push(0);
    }
    for (problem, more) in problems.iter_mut().zip(more) {
        if more > 0 {
            problem.message = format!(
                "{} (and {more} more link{} into it in this file)",
                problem.message,
                if more == 1 { "" } else { "s" }
            );
        }
    }
    problems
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
/// The index id of the file a HEMP item is in (`scenario-step:my-site:scenario/Fulfil#c5jx` is in
/// `scenario:my-site:scenario/Fulfil`), `None` for a file or an artifact of no HEMP item kind.
fn file_of_item(item: &ArtifactRow) -> Option<String> {
    let kind = registry::item_of_kind(&item.kind)?;
    let file = registry::file_of_root(kind.root)?;
    let reference = item.id.strip_prefix(&format!("{}:", item.kind))?;
    let (file_reference, _) = reference.rsplit_once('#')?;
    Some(format!("{}:{file_reference}", file.kind))
}

fn article(word: &str) -> &'static str {
    if word.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    }
}

/// The problems of the HEMP links and tags from `from` (HEMP items and files, and artifacts carrying tags) in `source`:
/// broken, not verifiable (one warning per owner and file, [`collapse`]), through an alias, of a kind the type does not
/// point to, changed since its pin, a built-for link with no tag in a writable component ([`Scope::writable`]), and a
/// tag with no link (on an artifact of a file the index reads, a crate's file or a documentation page, not a component's
/// other `file:` ones read only for their tags, whose functions' tags name what links to their services). An index that cannot be read gives what was
/// found before.
#[must_use]
pub fn link_problems(source: &dyn DocIndex, from: &[ArtifactRow], scope: &Scope<'_>) -> Vec<Problem> {
    let by_id: HashMap<&str, &ArtifactRow> = from.iter().map(|artifact| (artifact.id.as_str(), artifact)).collect();
    let ids: Vec<&str> = by_id.keys().copied().collect();
    let mut entries = match source.refs_of_type_ids(&ids, Direction::Out, REF_TYPE_PREFIX) {
        Ok(entries) => entries,
        Err(err) => {
            tracing::error!("HEMP check: the links were not read: {err}");
            return Vec::new();
        }
    };
    // in file order, so the first of a file's links into an owner not loaded is the one reported
    entries.sort_by(|a, b| (&a.path, a.line, a.column).cmp(&(&b.path, b.line, b.column)));
    let links = Links { source, scope };
    let mut seen = HashSet::new();
    let mut found: Vec<Found> = Vec::new();
    for entry in &entries {
        // a parent's list has its children's links too
        let Some(item) = by_id.get(entry.from.as_str()) else {
            continue;
        };
        if !seen.insert((
            entry.path.clone(),
            entry.line,
            entry.column,
            entry.from.clone(),
            entry.ref_type.clone(),
            entry.to_name.clone(),
        )) {
            continue;
        }
        if !entry.resolved {
            found.push(links.unresolved(
                (&entry.path, entry.line, entry.column),
                &entry.ref_type,
                &entry.to_kind,
                &entry.to_name,
            ));
            continue;
        }
        let target = match (&entry.other, &entry.to_id) {
            (Some(other), _) => Some(other.clone()),
            (None, Some(id)) => source.describe(id).ok().flatten(),
            (None, None) => None,
        };
        if let Some(target) = &target {
            let problems = links.resolved(entry, &item.kind, target);
            let removed = problems.iter().any(|problem| problem.rule == BROKEN);
            found.extend(problems.into_iter().map(|problem| (problem, None)));
            if removed {
                continue;
            }
            found.extend(links.changed(entry, item, target).map(|problem| (problem, None)));
        }
        let problem = if entry.ref_type == TAG_REF_TYPE {
            target
                .as_ref()
                .filter(|_| item.kind != FILE_KIND || is_crate_file(item) || is_page(item))
                .and_then(|target| links.unlinked(entry, item, target))
        } else {
            links.untagged(entry, item, target.as_ref())
        };
        found.extend(problem.map(|problem| (problem, None)));
    }
    collapse(found)
}

/// The way from the story `next` back to the story `start` by detail links (`details_of` a story: the stories it
/// details), walked with a visited set: `start → next → ... → start`, or `None` when there is none.
fn way_back(start: &str, next: &str, details_of: &dyn Fn(&str) -> Vec<String>) -> Option<Vec<String>> {
    let mut back: HashMap<String, String> = HashMap::new();
    let mut queue = VecDeque::from([next.to_string()]);
    let mut visited = HashSet::from([next.to_string()]);
    let mut found = next == start;
    while let (false, Some(at)) = (found, queue.pop_front()) {
        for to in details_of(&at) {
            if visited.insert(to.clone()) {
                back.insert(to.clone(), at.clone());
                if to == start {
                    found = true;
                    break;
                }
                queue.push_back(to);
            }
        }
    }
    if !found {
        return None;
    }
    // back from the start to the detailed one, then the start in front
    let mut way = vec![start.to_string()];
    let mut at = start.to_string();
    while at != next {
        let Some(before) = back.get(&at) else {
            break;
        };
        way.push(before.clone());
        at = before.clone();
    }
    way.push(start.to_string());
    way.reverse();
    Some(way)
}

/// A loop's stories as a problem names them: `my-site:story/A → my-site:story/B → my-site:story/A`.
fn loop_named(way: &[String]) -> String {
    way.iter()
        .map(|id| id.strip_prefix("story:").unwrap_or(id))
        .collect::<Vec<_>>()
        .join(" → ")
}

/// The detail links of `story` in `source` that resolve to a story.
fn story_details(source: &dyn DocIndex, story: &str) -> Vec<RefEntry> {
    source
        .refs_of_type(story, Direction::Out, "hemp-detail")
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| entry.to_id.as_deref().is_some_and(|id| id.starts_with("story:")))
        .collect()
}

/// The loops of detailed stories through each of `stories` (§3.5: a loop can arrive by a merge or a pull as well as by
/// a save): each `detail` link of a story whose detailed story leads back to it, an error naming the loop.
#[must_use]
pub fn loop_problems(source: &dyn DocIndex, stories: &[ArtifactRow]) -> Vec<Problem> {
    let details = RefCell::new(HashMap::<String, Vec<RefEntry>>::new());
    let entries_of = |story: &str| -> Vec<RefEntry> {
        details
            .borrow_mut()
            .entry(story.to_string())
            .or_insert_with(|| story_details(source, story))
            .clone()
    };
    let details_of =
        |story: &str| -> Vec<String> { entries_of(story).into_iter().filter_map(|entry| entry.to_id).collect() };
    let mut problems = Vec::new();
    for story in stories.iter().filter(|story| story.kind == "story") {
        for detail in entries_of(&story.id) {
            let Some(next) = detail.to_id.as_deref() else {
                continue;
            };
            if let Some(way) = way_back(&story.id, next, &details_of) {
                problems.push(problem(
                    &detail.path,
                    detail.line,
                    detail.column,
                    LOOP,
                    format!(
                        "the detailed stories loop: {}; a walk of the stories would never end",
                        loop_named(&way)
                    ),
                ));
            }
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

/// The file `location` (in `component`, at `path`) as the index reads it: a HEMP XML file or a board.
fn located(path: &Path, location: &str, component: &str) -> crate::index::Located {
    crate::index::Located {
        path: path.to_path_buf(),
        component: component.to_string(),
        location: location.to_string(),
        kind: if location.ends_with(".excalidraw") {
            ArtifactKind::Board
        } else {
            ArtifactKind::Hemp
        },
    }
}

/// Why a save of `text` as the story at `path` (`location` in `component`) is refused (§3.5, §8: "the save that would
/// make one is refused"): its detail links reach a story that leads back to it over the index's rows, named as
/// `A → B → A`. `None` for a file that is no story, text that does not read (the XML check says why), no loop, or an
/// index not built here (the check after the save, and `moqui check --hemp`, still find it).
#[must_use]
pub fn save_loop(
    factory: &std::sync::Arc<ExecutionContextFactory>,
    path: &Path,
    location: &str,
    component: &str,
    text: &str,
) -> Option<String> {
    let in_stories = location
        .strip_prefix(&format!("component://{component}/"))
        .and_then(|inner| inner.strip_prefix("hemp/story/"))
        .is_some_and(|name| name.ends_with(".xml") && !name.contains('/'));
    if !in_stories || !crate::index::is_built(factory) {
        return None;
    }
    let read = located(path, location, component).extract_text(factory, text).ok()?;
    let source = crate::autodoc::source::DbSource::new(std::sync::Arc::clone(factory));
    text_loop(&source, &read)
}

/// The loop of detailed stories the story `read` (a story's rows as its new text has them) would make with the other
/// stories of `source`, named (`the detailed stories would loop: A → B → A`), or `None`.
#[must_use]
pub fn text_loop(source: &dyn DocIndex, read: &crate::index::FileIndex) -> Option<String> {
    let story = read
        .artifacts
        .iter()
        .find(|artifact| artifact.kind == "story")?
        .id
        .clone();
    // this story's details as the text has them, every other story's as the index does
    let own: Vec<String> = read
        .refs
        .iter()
        .filter(|row| row.ref_type == "hemp-detail")
        .map(|row| format!("story:{}", row.to_name))
        .collect();
    let details = RefCell::new(HashMap::<String, Vec<String>>::new());
    let details_of = |at: &str| -> Vec<String> {
        if at == story {
            return own.clone();
        }
        details
            .borrow_mut()
            .entry(at.to_string())
            .or_insert_with(|| {
                story_details(source, at)
                    .into_iter()
                    .filter_map(|entry| entry.to_id)
                    .collect()
            })
            .clone()
    };
    own.iter().find_map(|next| {
        way_back(&story, next, &details_of).map(|way| format!("the detailed stories would loop: {}", loop_named(&way)))
    })
}

/// The HEMP problems of a save of `text`, the HEMP file or board at `path` (`location` in `component`), for the
/// Problems of a save in Dev AIDE (§8): [`file_problems`], and with `indexed` (a file the save reloaded, so the rows
/// hold its links now) and the server's index built, its own links and tags ([`link_problems`]) and the detail loops
/// through its story ([`loop_problems`]) over the rows. One file's rows and its links: a few bounded queries.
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
    let artifacts = match crate::index::of_file(factory, &display) {
        Ok(artifacts) => artifacts,
        Err(err) => {
            tracing::error!("HEMP check: the rows of {} were not read: {err}", path.display());
            return problems;
        }
    };
    let source = crate::autodoc::source::DbSource::new(std::sync::Arc::clone(factory));
    problems.extend(link_problems(&source, &artifacts, scope));
    problems.extend(loop_problems(&source, &artifacts));
    problems.sort_by_key(|problem| (problem.line, problem.column));
    problems.dedup();
    problems
}

// ---------------------------------------------------------------------------------------------------------------------
// The command line.

/// The components `moqui check --hemp` treats as written by the user (§3.4: a built-for link's target carries its tag
/// only in one), by Dev AIDE's rule as the conf has it: the site components (`dev-aide@site-component`), every loaded
/// one when nothing is upstream ([`upstream_locked`]). When no site component is set, every loaded component but those
/// of the framework's own `base` set (`runtime/components/base/...`), which an application does not edit. (Dev AIDE
/// itself also reads the site components stored in its settings and each user's upstream lock.)
#[must_use]
pub fn writable_components(factory: &ExecutionContextFactory) -> HashSet<String> {
    let loaded = factory.components();
    let sites: HashSet<String> = factory
        .conf_setting("dev-aide", "site-component")
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    if !sites.is_empty() {
        if !upstream_locked(factory) {
            return loaded.iter().map(|component| component.name.clone()).collect();
        }
        return sites;
    }
    loaded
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

/// Whether the conf locks the components that are not the site's, so that a change to one is an extension in the site
/// component: `dev-aide@developed-default` is false (or empty on a shared dev server), and `dev-aide@allow-upstream-edits`
/// does not lift it. Dev AIDE's own rule (`Settings::developed_default`), but for what its Settings store of a root.
#[must_use]
pub fn upstream_locked(factory: &ExecutionContextFactory) -> bool {
    let setting = |name: &str| factory.conf_setting("dev-aide", name);
    let developed = match setting("developed-default").as_str() {
        "" => setting("shared") != "true",
        value => value == "true",
    };
    !developed && setting("allow-upstream-edits") != "true"
}

/// The components whose HEMP files the command line may write (`moqui check --hemp --pin`): every loaded one while the
/// conf does not lock the upstream ones ([`upstream_locked`]), else those of [`writable_components`].
#[must_use]
pub fn unlocked_components(factory: &ExecutionContextFactory) -> HashSet<String> {
    if upstream_locked(factory) {
        return writable_components(factory);
    }
    factory
        .components()
        .iter()
        .map(|component| component.name.clone())
        .collect()
}

/// Whether `artifact` is a tagged Rust file of the framework's crates.
fn is_crate_file(artifact: &ArtifactRow) -> bool {
    artifact.kind == FILE_KIND && artifact.name.starts_with(CRATE_SCHEME)
}

/// Whether `artifact` is a tagged documentation page.
fn is_page(artifact: &ArtifactRow) -> bool {
    artifact.kind == FILE_KIND && indexed::page_location("", &artifact.name).is_some_and(|page| page == artifact.name)
}

/// The problems of `index`'s HEMP links and tags in `components`, with `crates` of the tags in the framework's crates
/// too, and of the detail loops through the components' stories: the index part of [`check_components`].
#[must_use]
pub fn index_problems(index: &MemoryIndex, components: &[String], crates: bool, scope: &Scope<'_>) -> Vec<Problem> {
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
        .filter(|artifact| {
            if is_crate_file(artifact) {
                crates
            } else {
                components.contains(&artifact.component)
            }
        })
        .filter(|artifact| linking.contains(artifact.id.as_str()))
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

/// `moqui check --hemp` over `components` (names of loaded components): the text of each of their HEMP files and
/// boards ([`file_problems`]), their links and tags and the detail loops through their stories over the memory index
/// of every loaded component ([`index_problems`], writable by [`writable_components`]), and with `crates` the tags in
/// the framework's Rust. In file and line order. A file that does not read is logged and
/// passed over.
#[must_use]
pub fn check_components(factory: &ExecutionContextFactory, components: &[String], crates: bool) -> Vec<Problem> {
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
        let text = match std::fs::read_to_string(&file.path) {
            Ok(text) => text,
            Err(err) => {
                tracing::error!("HEMP check: {} not read: {err}", file.path.display());
                continue;
            }
        };
        problems.extend(file_problems(
            &file.path.display().to_string(),
            &file.location,
            &file.component,
            &text,
        ));
    }
    problems.extend(index_problems(&index, components, crates, &scope));
    problems.sort_by(|a, b| (&a.path, a.line, a.column, &a.rule).cmp(&(&b.path, b.line, b.column, &b.rule)));
    problems.dedup();
    problems
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
