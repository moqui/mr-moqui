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

//! The trace (plans/archive/Dev-HEMP.md §3.5, H31): from code to the requirements it was built for, or from a
//! requirement or design to its code, over the HEMP links of the artifact index. It is written once against
//! [`DocIndex`], so the memory index of `moqui refs`, the rows of a server and another project's index answer it alike.
//!
//! A link points one of two ways when followed from the item it is written under ([`points_up`]): back toward
//! requirements (a design to its activity, a tag to its design) or on toward implementation (a design to its screen, an
//! objective to its activity, a high-level activity to its detailed story). Toward requirements the walk follows the
//! first kind forward and the second backward; toward implementation the other way round. Besides the links:
//!
//! - toward requirements, the start and every artifact or design reached by a link are walked with everything under
//!   them (the index's own incoming query stops at direct children; below the start a part is shown only when a
//!   followed link leaves from it), an activity leads to its story, a design item to the items and the file it is in
//!   (for the activities they design), and an artifact to the `screen-extend`s of it;
//! - toward implementation, the start and every item reached are walked with everything under them, except an
//!   implementation artifact, where the walk ends; a design item leads to the items and the file it is in, for their
//!   own implementations and tags, never to their other parts.
//!
//! Never through an actor or a board, never along a Screen Flow link (their flow is [`Flow::None`]), never on from a
//! tombstone (a removed item is shown, marked, and not walked), each artifact once (a loop of `detail` links can
//! arrive by a merge), and an unresolved link into a component that is not loaded is not verifiable rather than
//! broken. A link that resolved through an item's earlier reference (its `was`) says so on its edge, as does one whose
//! activity changed since the link was made or last confirmed (its pin, [`super::pin`]).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use moqui_lib::error::Error;
use serde::{Deserialize, Serialize};

use super::pin::is_changed;
use super::registry::{self, Flow};
use super::{Reference, REF_TYPE_PREFIX};
use crate::autodoc::source::DocIndex;
use crate::index::extract::ToKind;
use crate::index::hemp::{is_removed, pin_of};
use crate::index::{exact_ids, ArtifactRow, Direction, RefEntry};

/// Which way a trace goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Toward {
    /// From code or a design back to the activities, stories and requirements it was built for.
    Requirements,
    /// From a requirement, story, activity or design on to what is built for it.
    Implementation,
}

impl Toward {
    /// `requirements` or `implementation` (or their first letters).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "requirements" | "requirement" | "req" | "r" | "up" => Some(Self::Requirements),
            "implementation" | "impl" | "i" | "down" => Some(Self::Implementation),
            _ => None,
        }
    }

    /// The way a trace from an artifact of `kind` goes when not told: on toward implementation from a HEMP item or
    /// file (a story, an activity, a design, a requirement), back toward requirements from anything else (a screen, a
    /// service, a tagged file).
    #[must_use]
    pub fn from_kind(kind: &str) -> Self {
        if role_of(kind) == Role::Implementation {
            Self::Requirements
        } else {
            Self::Implementation
        }
    }

    /// `requirements` or `implementation`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Requirements => "requirements",
            Self::Implementation => "implementation",
        }
    }
}

/// The type of the edge from an item to the item or file it is in, or from an artifact to its parent.
pub const PARENT: &str = "parent";

/// The type of the reference from a `screen-extend` to the screen it extends, which a trace toward requirements also
/// starts from (§3.5).
const EXTEND: &str = "extend";

/// The nodes a trace holds at most by default.
pub const DEFAULT_LIMIT: usize = 500;

/// An artifact of a trace.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceNode {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub component: String,
    pub path: String,
    pub line: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    /// The links from the start it was reached by; a part of an artifact has the artifact's.
    pub depth: usize,
    /// A tombstone: the item was deleted; the walk does not go on from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

/// A link of a trace as it is written: `from` the item or artifact it is under, `to` what it names, with the file and
/// line it is on (none for a [`PARENT`] edge).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceEdge {
    pub from: String,
    pub to: String,
    pub ref_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub line: u32,
    /// The reference the link names when it resolved through the target's earlier one (its `was`): the link is stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
    /// The activity the link names says something else than when the link was made or last confirmed ([`super::pin`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
}

fn is_zero(line: &u32) -> bool {
    *line == 0
}

/// A link the walk would have followed whose target is no artifact: one that names nothing, or a file of the component
/// with no tag (which the index has no artifact for).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Unresolved {
    pub from: String,
    pub ref_type: String,
    /// What the link names, as written.
    pub target: String,
    /// The component of the target, when its name tells it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    pub path: String,
    pub line: u32,
}

/// A trace: what was reached, the links between, the links that resolve to nothing, and its counts.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trace {
    /// The first artifact it started from.
    pub start: String,
    /// Every artifact it started from, when there were more than one (a file's).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub starts: Vec<String>,
    pub toward: Toward,
    pub nodes: Vec<TraceNode>,
    pub edges: Vec<TraceEdge>,
    /// Links into a component that is not loaded, or whose component the name does not tell (an entity, a service).
    pub unverifiable: Vec<Unresolved>,
    /// Links into a loaded component that name nothing there.
    pub broken: Vec<Unresolved>,
    /// Links to a file of the component that is there but has no tag, so no artifact (a design's `code`).
    pub files: Vec<Unresolved>,
    /// The nodes by kind.
    #[serde(default)]
    pub counts: BTreeMap<String, usize>,
    /// The walk stopped at its limit of nodes.
    #[serde(default)]
    pub truncated: bool,
}

impl Trace {
    /// Every file of the trace (its nodes', edges' and links') as `path` gives it: a location in place of the server's
    /// path for an agent, the file here of a server's location for the command line.
    pub fn map_paths(&mut self, path: impl Fn(&str) -> String) {
        let each = |file: &mut String| {
            if !file.is_empty() {
                *file = path(file);
            }
        };
        self.nodes.iter_mut().for_each(|node| each(&mut node.path));
        self.edges.iter_mut().for_each(|edge| each(&mut edge.path));
        for link in self
            .unverifiable
            .iter_mut()
            .chain(&mut self.broken)
            .chain(&mut self.files)
        {
            each(&mut link.path);
        }
    }
}

/// The trace from the artifact `start` (an id, or a name that spells one exactly: [`exact_ids`], so a HEMP reference
/// such as `my-site:story/FulfilOrder` works) `toward` requirements or implementation, at most `limit` nodes; `None`
/// when no artifact has such an id.
///
/// # Errors
///
/// Returns an error when the index cannot be read.
pub fn trace(index: &dyn DocIndex, start: &str, toward: Toward, limit: usize) -> Result<Option<Trace>, Error> {
    trace_from(index, &[start], toward, limit)
}

/// [`trace`] from several artifacts at once (every artifact a file defines), each at depth 0; `None` when none of
/// `starts` names an artifact. One that names none is left out.
///
/// # Errors
///
/// Returns an error when the index cannot be read.
pub fn trace_from(index: &dyn DocIndex, starts: &[&str], toward: Toward, limit: usize) -> Result<Option<Trace>, Error> {
    let mut found: Vec<ArtifactRow> = Vec::new();
    for start in starts {
        for id in exact_ids(start) {
            if let Some(artifact) = index.describe(&id)? {
                if !found.iter().any(|known| known.id == artifact.id) {
                    found.push(artifact);
                }
                break;
            }
        }
    }
    let Some(first) = found.first().map(|artifact| artifact.id.clone()) else {
        return Ok(None);
    };
    let mut walk = Walk {
        described: HashMap::new(),
        files: Vec::new(),
        index,
        toward,
        limit: limit.max(1),
        nodes: Vec::new(),
        node_at: HashMap::new(),
        edges: Vec::new(),
        edge_seen: HashSet::new(),
        unresolved_seen: HashSet::new(),
        unverifiable: Vec::new(),
        broken: Vec::new(),
        parts: HashMap::new(),
        linked: HashSet::new(),
        expanded: HashSet::new(),
        queue: VecDeque::new(),
        truncated: false,
    };
    for artifact in &found {
        if walk.nodes.len() >= walk.limit {
            walk.truncated = true;
            break;
        }
        walk.add_node(artifact, 0);
        walk.queue.push_back(Step {
            id: artifact.id.clone(),
            depth: 0,
            mode: Mode::Whole,
        });
    }
    walk.run()?;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for node in &walk.nodes {
        *counts.entry(node.kind.clone()).or_default() += 1;
    }
    Ok(Some(Trace {
        start: first,
        starts: if found.len() > 1 {
            found.into_iter().map(|artifact| artifact.id).collect()
        } else {
            Vec::new()
        },
        toward,
        nodes: walk.nodes,
        edges: walk.edges,
        unverifiable: walk.unverifiable,
        broken: walk.broken,
        files: walk.files,
        counts,
        truncated: walk.truncated,
    }))
}

/// Whether a HEMP link of `ref_type`, followed from the item it is written under, points back toward requirements
/// (`Some(true)`: a design to its activity, a tag to its design) or on toward implementation (`Some(false)`: a design
/// to what is built for it, a requirement, objective, idea or experience paragraph to its activity, a high-level
/// activity to its detailed story); `None` for a link the trace never follows (an actor, a board, the Screen Flow) and
/// for any other reference.
#[must_use]
pub fn points_up(ref_type: &str) -> Option<bool> {
    match registry::flow_of(ref_type)? {
        Flow::None => None,
        Flow::Implementation | Flow::Detail => Some(false),
        Flow::Requirements => {
            // written in the requirements, to the activity they ask for
            let from_requirements = registry::rows_of_ref_type(ref_type)
                .all(|link| !link.from.is_empty() && link.from.iter().all(|kind| requirement_side(kind)));
            Some(!from_requirements)
        }
    }
}

/// The roots of the files that hold what an activity is asked for by: the business case, the requirements and the
/// experience stories.
const REQUIREMENT_ROOTS: &[&str] = &["business-case", "requirements", "experience-story"];

/// Whether `kind` is a requirement-side file or item (an objective, a requirement statement, an idea, an experience
/// paragraph, or their files).
pub(crate) fn requirement_side(kind: &str) -> bool {
    registry::item_of_kind(kind)
        .map(|item| item.root)
        .or_else(|| registry::file_of_kind(kind).map(|file| file.root))
        .is_some_and(|root| REQUIREMENT_ROOTS.contains(&root))
}

/// What an artifact is to the walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Activity,
    Story,
    /// An actor, the actors file or a board: the walk never goes through one.
    Hub,
    /// Any other HEMP file or item: a requirement, a design, an analysis, a scenario, a review.
    Hemp,
    /// An artifact of the code: a screen, a form, a service, an entity, a spec, a tagged file.
    Implementation,
}

pub(crate) fn role_of(kind: &str) -> Role {
    match kind {
        "activity" => Role::Activity,
        "story" => Role::Story,
        "actor" | "actors" | "board" => Role::Hub,
        _ if registry::item_of_kind(kind).is_some() || registry::file_of_kind(kind).is_some() => Role::Hemp,
        _ => Role::Implementation,
    }
}

/// How a step is walked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Its links and what it leads to: its parts, its story, the file it is in (as the direction has them).
    Whole,
    /// Its links only: a story reached from one of its activities, the file a design item is in.
    Links,
}

struct Step {
    id: String,
    depth: usize,
    mode: Mode,
}

struct Walk<'a> {
    index: &'a dyn DocIndex,
    /// Each artifact read, by its id (`None`: no artifact has it), so each is read once.
    described: HashMap<String, Option<ArtifactRow>>,
    files: Vec<Unresolved>,
    toward: Toward,
    limit: usize,
    nodes: Vec<TraceNode>,
    node_at: HashMap<String, usize>,
    edges: Vec<TraceEdge>,
    edge_seen: HashSet<(String, String, String)>,
    unresolved_seen: HashSet<(String, String, String, u32)>,
    unverifiable: Vec<Unresolved>,
    broken: Vec<Unresolved>,
    /// The parts walked with an artifact (its descendants), each with its parent and depth, shown only when a link
    /// reaches one.
    parts: HashMap<String, (String, usize)>,
    /// The ids whose links were read.
    linked: HashSet<String>,
    /// The ids walked whole.
    expanded: HashSet<String>,
    queue: VecDeque<Step>,
    truncated: bool,
}

impl Walk<'_> {
    fn run(&mut self) -> Result<(), Error> {
        while let Some(step) = self.queue.pop_front() {
            if self.truncated {
                break;
            }
            let Some(artifact) = self.describe(&step.id)? else {
                continue;
            };
            let role = role_of(&artifact.kind);
            // never through a hub or a tombstone; toward implementation an artifact of the code is where the walk ends
            let ends = role == Role::Hub
                || is_removed(&artifact)
                || (self.toward == Toward::Implementation && role == Role::Implementation);
            if ends && step.depth > 0 {
                continue;
            }
            let mut ids = vec![artifact.id.clone()];
            if step.mode == Mode::Whole && self.expanded.insert(artifact.id.clone()) {
                ids.extend(self.structure(&artifact, role, step.depth)?);
            }
            ids.retain(|id| self.linked.insert(id.clone()));
            if !ids.is_empty() && !ends {
                self.links(&ids, step.depth)?;
            }
        }
        Ok(())
    }

    /// What an artifact walked whole leads to besides its links: its parts (returned, to read their links with its
    /// own), and its story or the items and file it is in (queued).
    fn structure(&mut self, artifact: &ArtifactRow, role: Role, depth: usize) -> Result<Vec<String>, Error> {
        let parts = self.parts_of(&artifact.id, depth)?;
        match (self.toward, role) {
            (Toward::Requirements, Role::Activity) => {
                if let Some(story) = artifact.parent.as_deref() {
                    self.parent_edge(&artifact.id, story, depth + 1)?;
                    self.queue.push_back(Step {
                        id: story.to_string(),
                        depth: depth + 1,
                        mode: Mode::Links,
                    });
                }
            }
            (Toward::Requirements, Role::Implementation) => {
                // a base screen's site extensions are built on it too
                for entry in self.index.refs_of_type(&artifact.id, Direction::In, EXTEND)? {
                    if entry.to_id.as_deref() != Some(artifact.id.as_str()) {
                        continue;
                    }
                    if self.reach(&entry.from, depth + 1)? {
                        self.edge(&entry.from, &artifact.id, &entry)?;
                        self.queue.push_back(Step {
                            id: entry.from.clone(),
                            depth: depth + 1,
                            mode: Mode::Whole,
                        });
                    }
                }
            }
            // a design item's own file and the items it is in: toward implementation for their implementations and
            // tags, toward requirements for the activities they design (a tag on an element reaches the designs link
            // of its outline, a process step that of its process outline); a requirement's file leads nowhere further
            (Toward::Implementation, Role::Hemp) => self.parents(artifact, depth)?,
            (Toward::Requirements, Role::Hemp) if !requirement_side(&artifact.kind) => self.parents(artifact, depth)?,
            _ => {}
        }
        Ok(parts)
    }

    /// The HEMP items and the file `artifact` is in, each a node by a [`PARENT`] edge, their links read and never their
    /// other parts.
    fn parents(&mut self, artifact: &ArtifactRow, depth: usize) -> Result<(), Error> {
        let mut child = artifact.id.clone();
        let mut parent = artifact.parent.clone();
        while let Some(at) = parent {
            let Some(found) = self.describe(&at)? else {
                break;
            };
            if role_of(&found.kind) != Role::Hemp {
                break;
            }
            self.parent_edge(&child, &found.id, depth)?;
            self.queue.push_back(Step {
                id: found.id.clone(),
                depth,
                mode: Mode::Links,
            });
            child = found.id;
            parent = found.parent;
        }
        Ok(())
    }

    /// Everything under `id`, recorded as its parts, whose links are read with it: those of the code (a screen's forms
    /// and their fields) shown only when a link reaches them; HEMP items (a story's activities, an outline's elements)
    /// shown at once under the start and toward implementation, and toward requirements below the start only when a
    /// followed link leaves from one (so a tagged outline shows the elements that lead to an activity, not every field).
    ///
    /// Read a level at a time ([`DocIndex::children_of_ids`]: one query a level on a server), at most
    /// [`PARTS_PER_NODE`] for each node the trace may hold; past that the trace is truncated.
    fn parts_of(&mut self, id: &str, depth: usize) -> Result<Vec<String>, Error> {
        let mut found = Vec::new();
        let mut items = Vec::new();
        let mut level = vec![id.to_string()];
        let most = self.limit.saturating_mul(PARTS_PER_NODE);
        while !level.is_empty() {
            let keys: Vec<&str> = level.iter().map(String::as_str).collect();
            let children = self.index.children_of_ids(&keys)?;
            let mut next = Vec::new();
            for child in children {
                let Some(parent) = child.parent.clone() else {
                    continue;
                };
                if child.kind == "record" || self.node_at.contains_key(&child.id) || self.parts.contains_key(&child.id)
                {
                    continue;
                }
                if self.parts.len() >= most {
                    self.truncated = true;
                    break;
                }
                self.parts.insert(child.id.clone(), (parent, depth));
                if role_of(&child.kind) != Role::Implementation {
                    items.push(child.id.clone());
                }
                found.push(child.id.clone());
                next.push(child.id.clone());
                self.described.insert(child.id.clone(), Some(child));
            }
            level = next;
        }
        if depth == 0 || self.toward == Toward::Implementation {
            for item in &items {
                self.shown(item)?;
            }
        }
        Ok(found)
    }

    /// The artifact `id`, read once.
    fn describe(&mut self, id: &str) -> Result<Option<ArtifactRow>, Error> {
        if let Some(found) = self.described.get(id) {
            return Ok(found.clone());
        }
        let found = self.index.describe(id)?;
        self.described.insert(id.to_string(), found.clone());
        Ok(found)
    }

    /// Read the HEMP links of `ids` (an artifact and its parts) and follow those of the walk's direction.
    fn links(&mut self, ids: &[String], depth: usize) -> Result<(), Error> {
        let near: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let keys: Vec<&str> = ids.iter().map(String::as_str).collect();
        let up = self.toward == Toward::Requirements;
        for entry in self.index.refs_of_type_ids(&keys, Direction::Out, REF_TYPE_PREFIX)? {
            if !near.contains(entry.from.as_str()) || points_up(&entry.ref_type) != Some(up) {
                continue;
            }
            match (entry.to_id.clone(), entry.resolved) {
                (Some(to), true) => {
                    if self.shown(&entry.from)? && self.reach(&to, depth + 1)? {
                        self.edge(&entry.from, &to, &entry)?;
                        self.queue.push_back(Step {
                            id: to,
                            depth: depth + 1,
                            mode: Mode::Whole,
                        });
                    }
                }
                // a file of the component with no tag: there, with no artifact
                (None, true) => {
                    if self.shown(&entry.from)? {
                        let found = self.dangling(&entry);
                        if !self.files.contains(&found) {
                            self.files.push(found);
                        }
                    }
                }
                _ => self.unresolved(&entry),
            }
        }
        for entry in self.index.refs_of_type_ids(&keys, Direction::In, REF_TYPE_PREFIX)? {
            let Some(to) = entry.to_id.clone().filter(|to| near.contains(to.as_str())) else {
                continue;
            };
            if points_up(&entry.ref_type) != Some(!up) {
                continue;
            }
            if self.shown(&to)? && self.reach(&entry.from, depth + 1)? {
                self.edge(&entry.from, &to, &entry)?;
                self.queue.push_back(Step {
                    id: entry.from.clone(),
                    depth: depth + 1,
                    mode: Mode::Whole,
                });
            }
        }
        Ok(())
    }

    /// Make `id` a node at `depth` when it is not one; `false` when the limit stops it or no artifact has the id.
    fn reach(&mut self, id: &str, depth: usize) -> Result<bool, Error> {
        if self.node_at.contains_key(id) {
            return Ok(true);
        }
        if self.parts.contains_key(id) {
            return self.shown(id);
        }
        if self.nodes.len() >= self.limit {
            self.truncated = true;
            return Ok(false);
        }
        match self.describe(id)? {
            Some(artifact) => {
                self.add_node(&artifact, depth);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Show `id`, a node or a part: a part with the parts above it up to a node, by [`PARENT`] edges.
    fn shown(&mut self, id: &str) -> Result<bool, Error> {
        let mut at = id.to_string();
        let mut chain = Vec::new();
        while !self.node_at.contains_key(&at) {
            let Some((parent, depth)) = self.parts.get(&at).cloned() else {
                return Ok(false);
            };
            chain.push((at.clone(), parent.clone(), depth));
            at = parent;
        }
        for (child, parent, depth) in chain.into_iter().rev() {
            if !self.node_at.contains_key(&child) {
                if self.nodes.len() >= self.limit {
                    self.truncated = true;
                    return Ok(false);
                }
                let Some(artifact) = self.describe(&child)? else {
                    return Ok(false);
                };
                self.add_node(&artifact, depth);
            }
            self.push_edge(TraceEdge {
                from: child,
                to: parent,
                ref_type: PARENT.to_string(),
                path: String::new(),
                line: 0,
                was: None,
                changed: false,
            });
        }
        Ok(true)
    }

    fn parent_edge(&mut self, child: &str, parent: &str, depth: usize) -> Result<(), Error> {
        if self.reach(parent, depth)? {
            self.push_edge(TraceEdge {
                from: child.to_string(),
                to: parent.to_string(),
                ref_type: PARENT.to_string(),
                path: String::new(),
                line: 0,
                was: None,
                changed: false,
            });
        }
        Ok(())
    }

    fn add_node(&mut self, artifact: &ArtifactRow, depth: usize) {
        self.node_at.insert(artifact.id.clone(), self.nodes.len());
        self.nodes.push(TraceNode {
            id: artifact.id.clone(),
            kind: artifact.kind.clone(),
            name: artifact.name.clone(),
            component: artifact.component.clone(),
            path: artifact.path.clone(),
            line: artifact.line,
            summary: artifact.summary.clone(),
            depth,
            removed: is_removed(artifact),
        });
    }

    /// The edge of the link `entry` from `from` to `to`, with the reference it names when that is the target's earlier
    /// one (a HEMP link that resolved through the item's `was`), and whether the target says something else than its pin.
    fn edge(&mut self, from: &str, to: &str, entry: &RefEntry) -> Result<(), Error> {
        let target = if entry.to_kind == ToKind::Hemp.as_str() {
            self.describe(to)?
        } else {
            None
        };
        let changed = target
            .as_ref()
            .is_some_and(|target| is_changed(entry.pin.as_deref(), pin_of(target)));
        let was = target
            .filter(|target| target.name != entry.to_name)
            .map(|_| entry.to_name.clone());
        self.push_edge(TraceEdge {
            from: from.to_string(),
            to: to.to_string(),
            ref_type: entry.ref_type.clone(),
            path: entry.path.clone(),
            line: entry.line,
            was,
            changed,
        });
        Ok(())
    }

    fn push_edge(&mut self, edge: TraceEdge) {
        if self
            .edge_seen
            .insert((edge.from.clone(), edge.to.clone(), edge.ref_type.clone()))
        {
            self.edges.push(edge);
        }
    }

    /// A followed link that resolves to nothing: broken when its target's owner is loaded, else not verifiable, by the
    /// rule the check uses ([`super::owner::target_loaded`]).
    fn unresolved(&mut self, entry: &RefEntry) {
        let found = self.dangling(entry);
        let key = (
            found.from.clone(),
            found.ref_type.clone(),
            found.target.clone(),
            found.line,
        );
        if !self.unresolved_seen.insert(key) {
            return;
        }
        match super::owner::target_loaded(self.index, &entry.to_kind, &entry.to_name) {
            Some(true) => self.broken.push(found),
            Some(false) | None => self.unverifiable.push(found),
        }
    }

    /// The link `entry`, whose target is no artifact, as the trace lists it.
    fn dangling(&self, entry: &RefEntry) -> Unresolved {
        Unresolved {
            from: entry.from.clone(),
            ref_type: entry.ref_type.clone(),
            target: entry.to_name.clone(),
            component: target_component(&entry.to_kind, &entry.to_name),
            path: entry.path.clone(),
            line: entry.line,
        }
    }
}

/// The component a link's target names, by how the link names it (`to_kind`, [`ToKind`]): a HEMP reference's
/// (`mantle-usl:story/PackShipment#a1b2`, [`ToKind::Hemp`]), and for an index id ([`ToKind::Id`]) or any other name a
/// location's (`screen:component://<component>/...`, `file:component://...`); `None` for a name that does not tell (an
/// entity's or a service's id).
#[must_use]
pub fn target_component(to_kind: &str, to_name: &str) -> Option<String> {
    if to_kind == ToKind::Hemp.as_str() {
        return Reference::parse(to_name).and_then(|reference| reference.component);
    }
    let (_, location) = to_name.split_once("component://")?;
    location
        .split('/')
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// The parts of artifacts a trace reads at most for each node it may hold.
const PARTS_PER_NODE: usize = 8;

#[cfg(test)]
#[path = "trace_tests.rs"]
pub(crate) mod tests;
