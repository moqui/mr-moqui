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

//! The Artifact Browser by the process's flow (plans/archive/Dev-HEMP.md H9, §3.3, §3.5, §6). A HEMP item or file in
//! the center has its neighbours grouped by the links' flow, not by the direction a link is written in: what it came
//! from toward requirements on one side, what it led to toward implementation on the other, and the boards it is drawn
//! on as a group of their own. The sides are the trace's ([`moqui_devkit::hemp::trace`]) one step each way, so its flow
//! rules decide them:
//!
//! - toward requirements, the artifacts one link away (an activity's story, objectives, requirement statements, ideas
//!   and experience paragraphs) and, further, every objective, requirement statement, idea and experience paragraph and
//!   every high-level activity above (by its `detail` link) the trace reaches; and the items and file the center is in;
//! - toward implementation, the artifacts one link away (an activity's overlap or gap, outline elements, data
//!   statements, process outlines, interfaces, scenario steps and reviews, with the files they are in) and, through
//!   them, every implementation artifact the trace reaches (the screens, entities and services);
//! - a node the trace reached only as a part of a neighbour (an element's fields, a detailed story's activities) is
//!   left to the Trace list, so it does not crowd a side;
//! - the links the trace never walks, by what they are: an activity's actors toward requirements and an actor's
//!   activities toward implementation, a Screen Flow target forward and its sources back, and the boards (`hemp-drawn`).
//!
//! Any other artifact keeps the direction's grouping, its HEMP references in a Designed by group of their own (the
//! design items naming it or one of its parts, [`crate::hemp::designed`]) and its boards. Each side is bounded by the
//! trace's limit; a link to nothing on a side is a row marked broken or not verifiable. `get#ArtifactFlow` answers the
//! sides as references for the browser's cards (`devstatic/DevAideBrowser.js`), and `get#ArtifactTrace` the whole trace
//! both ways as a list by step (`Artifacts/Trace`).

use std::collections::{HashMap, HashSet};

use moqui_core::context::ExecutionContext;
use moqui_core::native::{Parameters, ServiceInfo};
use moqui_devkit::autodoc::source::{DbSource, DocIndex};
use moqui_devkit::hemp::registry::{self, Flow, Target};
use moqui_devkit::hemp::trace::{self, Toward, Trace, TraceEdge, TraceNode, Unresolved, PARENT};
use moqui_devkit::hemp::REF_TYPE_PREFIX;
use moqui_devkit::index::{self, hemp::is_hemp_kind, hemp::is_removed, ArtifactRow, Direction, RefEntry};
use moqui_lib::error::Error as LibError;
use serde_json::{json, Value as Json};

use crate::artifacts::shown;
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

/// The nodes each of the two traces behind the sides holds at most.
pub(crate) const SIDE_LIMIT: usize = 200;

/// The longest summary a HEMP item's row shows after its id.
const LABEL_SUMMARY: usize = 60;

/// A group of the browser by flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Side {
    /// What the center came from.
    Requirements,
    /// What it led to.
    Implementation,
    /// The boards it is drawn on (or, for a board, what it draws).
    Drawn,
}

/// A neighbour on a side: its id and how it is joined to the center: the links' types without `hemp-`, `parent` for
/// an item or file that the center or a neighbour is in. A node the trace reached only as a part of a neighbour (an
/// outline's other elements and fields) is no neighbour: it is in the Trace list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Neighbour {
    pub side: Side,
    pub id: String,
    pub how: Vec<String>,
    /// A link that joins it is changed since ([`Graph::changed`]).
    pub changed: bool,
}

/// A link on a side whose target is no artifact: `broken` (its component is loaded) or `not verifiable`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Dangling<'a> {
    pub side: Side,
    pub state: &'static str,
    pub link: &'a Unresolved,
}

/// The kinds of HEMP file and item (the registry's), sorted, for the browser's kind filter.
pub(crate) fn hemp_kinds() -> Vec<&'static str> {
    let mut kinds: Vec<&'static str> = registry::FILES
        .iter()
        .map(|file| file.kind)
        .chain(registry::ITEMS.iter().map(|item| item.kind))
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    kinds
}

/// A reference type as a row says it: `designs` for `hemp-designs`.
fn way(ref_type: &str) -> String {
    ref_type.strip_prefix(REF_TYPE_PREFIX).unwrap_or(ref_type).to_string()
}

fn push_way(ways: &mut Vec<String>, way: String) {
    if !ways.contains(&way) {
        ways.push(way);
    }
}

/// A trace read once for its sides and its list: each node's depth and the edges at each node, so that how each node
/// was reached and what the center is in take one pass over the edges.
pub(crate) struct Graph<'a> {
    trace: &'a Trace,
    depth: HashMap<&'a str, usize>,
    edges_at: HashMap<&'a str, Vec<&'a TraceEdge>>,
}

impl<'a> Graph<'a> {
    pub(crate) fn new(trace: &'a Trace) -> Self {
        let depth = trace.nodes.iter().map(|node| (node.id.as_str(), node.depth)).collect();
        let mut edges_at: HashMap<&'a str, Vec<&'a TraceEdge>> = HashMap::new();
        for edge in &trace.edges {
            edges_at.entry(edge.from.as_str()).or_default().push(edge);
            if edge.to != edge.from {
                edges_at.entry(edge.to.as_str()).or_default().push(edge);
            }
        }
        Self { trace, depth, edges_at }
    }

    /// The items and file `center` is in, by the trace's [`PARENT`] edges up from it.
    fn ancestors(&self, center: &str) -> HashSet<&'a str> {
        let mut found: HashSet<&'a str> = HashSet::new();
        let mut at: Vec<&str> = vec![center];
        while let Some(child) = at.pop() {
            for edge in self.edges_at.get(child).into_iter().flatten() {
                if edge.ref_type == PARENT && edge.from == child && found.insert(edge.to.as_str()) {
                    at.push(edge.to.as_str());
                }
            }
        }
        found
    }

    /// How the trace reached `id`: the types of its edges to nodes no further from the start than it, the structural
    /// ones (`parent`, `part`) only when there is no other, and `parent` over `part`.
    pub(crate) fn how(&self, id: &str) -> Vec<String> {
        let Some(mine) = self.depth.get(id).copied() else {
            return Vec::new();
        };
        let mut ways = Vec::new();
        for edge in self.edges_at.get(id).into_iter().flatten() {
            let other = if edge.from == id { &edge.to } else { &edge.from };
            if self.depth.get(other.as_str()).is_none_or(|at| *at > mine) {
                continue;
            }
            let named = if edge.ref_type != PARENT {
                way(&edge.ref_type)
            } else if edge.to == id {
                "parent".to_string()
            } else {
                "part".to_string()
            };
            push_way(&mut ways, named);
        }
        if ways.iter().any(|way| way != "parent" && way != "part") {
            ways.retain(|way| way != "parent" && way != "part");
        } else if ways.iter().any(|way| way == "parent") {
            // an item between the center and the file it is in (a section) is the center's, not the file's
            ways.retain(|way| way != "part");
        }
        ways
    }

    /// Whether a link by which the trace reached `id` is changed since: its activity says something else than when the link
    /// was made or last confirmed ([`TraceEdge::changed`]).
    pub(crate) fn changed(&self, id: &str) -> bool {
        let Some(mine) = self.depth.get(id).copied() else {
            return false;
        };
        self.edges_at.get(id).into_iter().flatten().any(|edge| {
            let other = if edge.from == id { &edge.to } else { &edge.from };
            edge.changed && self.depth.get(other.as_str()).is_some_and(|at| *at <= mine)
        })
    }

    /// Whether the trace reached `id` as a high-level activity, by its `detail` link to a story on the way.
    fn details(&self, id: &str) -> bool {
        self.edges_at
            .get(id)
            .into_iter()
            .flatten()
            .any(|edge| edge.ref_type == DETAIL && edge.from == id)
    }
}

/// The type of a high-level activity's link to its detailed story.
const DETAIL: &str = "hemp-detail";

/// The roots of the files that hold what an activity is asked for by (the business case, the requirements, the
/// experience stories), as the trace has them.
const REQUIREMENT_ROOTS: &[&str] = &["business-case", "requirements", "experience-story"];

/// Whether `kind` is what an activity is asked for by: an objective, a requirement statement, an idea, an experience
/// paragraph, or their files.
pub(crate) fn requirement_kind(kind: &str) -> bool {
    registry::item_of_kind(kind)
        .map(|item| item.root)
        .or_else(|| registry::file_of_kind(kind).map(|file| file.root))
        .is_some_and(|root| REQUIREMENT_ROOTS.contains(&root))
}

/// How `graph` is read for its side ([`walked`]).
fn walked_in(center: &str, graph: &Graph<'_>) -> Vec<Neighbour> {
    let trace = graph.trace;
    let ancestors = graph.ancestors(center);
    let toward = match trace.toward {
        Toward::Requirements => Side::Requirements,
        Toward::Implementation => Side::Implementation,
    };
    let mut out = Vec::new();
    for node in trace.nodes.iter().filter(|node| node.id != center) {
        let side = if ancestors.contains(node.id.as_str()) {
            Side::Requirements
        } else if node.depth == 1
            || (node.depth > 1
                && match toward {
                    Side::Implementation => !is_hemp_kind(&node.kind),
                    _ => requirement_kind(&node.kind) || (node.kind == "activity" && graph.details(&node.id)),
                })
        {
            toward
        } else {
            continue;
        };
        let how = graph.how(&node.id);
        // a part of a neighbour reached as nothing else (an element's fields) is the Trace list's only
        if !ancestors.contains(node.id.as_str()) && how.iter().all(|way| way == "part") && !how.is_empty() {
            continue;
        }
        out.push(Neighbour {
            side,
            id: node.id.clone(),
            how,
            changed: graph.changed(&node.id),
        });
    }
    out
}

/// The neighbours of `center` that `trace` gives its side: the nodes one link away; further, toward implementation every
/// implementation artifact it reached (the screens, entities and services built through the designs), toward
/// requirements every objective, requirement statement, idea and experience paragraph and every high-level activity
/// above (by its `detail` link); the items and file the center is in go toward requirements whichever way the trace
/// went. A node reached only as a part of a neighbour is left out. The trace's limit bounds each side.
pub(crate) fn walked(center: &str, trace: &Trace) -> Vec<Neighbour> {
    walked_in(center, &Graph::new(trace))
}

/// The neighbours by the center's own links that the trace never walks (flow none, §3.3): an activity's actors toward
/// requirements and an actor's activities toward implementation, a Screen Flow target forward and the elements that go
/// to the center back, and the boards it is drawn on (or a board's drawn items). A link to nothing is left out (the
/// check reports it).
pub(crate) fn unwalked(center: &str, own: &[(Direction, RefEntry)]) -> Vec<Neighbour> {
    let mut out: Vec<Neighbour> = Vec::new();
    for (direction, entry) in own {
        if registry::flow_of(&entry.ref_type) != Some(Flow::None) {
            continue;
        }
        let other = match direction {
            Direction::Out => entry.to_id.clone().filter(|_| entry.from == center),
            Direction::In => (entry.to_id.as_deref() == Some(center)).then(|| entry.from.clone()),
        };
        let Some(other) = other.filter(|other| !other.is_empty() && other != center) else {
            continue;
        };
        let side = match (entry.ref_type.as_str(), direction) {
            ("hemp-drawn", _) => Side::Drawn,
            ("hemp-actor", Direction::Out) | ("hemp-target", Direction::In) => Side::Requirements,
            _ => Side::Implementation,
        };
        match out.iter_mut().find(|known| known.side == side && known.id == other) {
            Some(known) => push_way(&mut known.how, way(&entry.ref_type)),
            None => out.push(Neighbour {
                side,
                id: other,
                how: vec![way(&entry.ref_type)],
                changed: false,
            }),
        }
    }
    out
}

/// The links of `trace` to nothing that belong on its side: toward requirements those from the center and its parts,
/// toward implementation also those from an artifact one link away (an outline's screen that is gone).
pub(crate) fn dangling<'a>(trace: &'a Trace) -> Vec<Dangling<'a>> {
    let depth: HashMap<&str, usize> = trace.nodes.iter().map(|node| (node.id.as_str(), node.depth)).collect();
    let (side, deepest) = match trace.toward {
        Toward::Requirements => (Side::Requirements, 0),
        Toward::Implementation => (Side::Implementation, 1),
    };
    let near = |link: &&Unresolved| depth.get(link.from.as_str()).is_some_and(|at| *at <= deepest);
    trace
        .broken
        .iter()
        .filter(near)
        .map(|link| Dangling {
            side,
            state: "broken",
            link,
        })
        .chain(trace.unverifiable.iter().filter(near).map(|link| Dangling {
            side,
            state: "not verifiable",
            link,
        }))
        .collect()
}

/// The kind of what a link to nothing names: for an index id one of the kinds the registry says the link is to, its
/// prefix; else the first kind the registry names (`activity` for `designs`), `file` for a file.
pub(crate) fn dangling_kind(ref_type: &str, target: &str) -> String {
    let prefix = target
        .split_once(':')
        .map(|(kind, _)| kind)
        .filter(|kind| !kind.is_empty() && !kind.contains(['/', '#']));
    let mut named: Vec<&str> = Vec::new();
    for link in registry::rows_of_ref_type(ref_type) {
        match link.to {
            Target::Hemp(kinds) | Target::Artifact(kinds) => named.extend(kinds),
            Target::File | Target::Page => named.push(index::hemp::FILE_KIND),
            Target::Any => {}
        }
    }
    match prefix {
        Some(kind) if named.is_empty() || named.contains(&kind) => kind.to_string(),
        _ => named.first().copied().or(prefix).unwrap_or("other").to_string(),
    }
}

/// `text` cut to `most` characters, with `…` when cut.
fn cut(text: &str, most: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= most {
        return text;
    }
    let mut out: String = text.chars().take(most.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// The name a row shows: a HEMP item's id with its summary (an activity's sentence, an element's label), an actor's id
/// alone, any other artifact's short name.
pub(crate) fn label(kind: &str, short: &str, summary: &str) -> String {
    if registry::item_of_kind(kind).is_none() || kind == "actor" || summary.is_empty() {
        return short.to_string();
    }
    format!("{short} {}", cut(summary, LABEL_SUMMARY))
}

/// A trace's node as an artifact row: the trace keeps no short name, so it is the item's id, the file's name (a HEMP
/// file's, or a tagged file's with its extension, `browser.rs`), or the last part of the full name (`OrderHeader`,
/// `place#Order`, `Pack` for a screen's location).
pub(crate) fn row_of(node: &TraceNode) -> ArtifactRow {
    let short = if registry::item_of_kind(&node.kind).is_some() {
        node.name.rsplit('#').next().unwrap_or(&node.name).to_string()
    } else if registry::file_of_kind(&node.kind).is_some() || node.kind == index::hemp::FILE_KIND {
        node.name.rsplit('/').next().unwrap_or(&node.name).to_string()
    } else {
        let name = node.name.trim_end_matches(".xml");
        name.rsplit(['/', '.']).next().unwrap_or(name).to_string()
    };
    ArtifactRow {
        id: node.id.clone(),
        kind: node.kind.clone(),
        name: node.name.clone(),
        short_name: short,
        component: node.component.clone(),
        path: node.path.clone(),
        line: node.line,
        column: 0,
        summary: node.summary.clone(),
        parent: None,
        origin: String::new(),
        marks: if node.removed {
            index::hemp::REMOVED_MARK.to_string()
        } else {
            String::new()
        },
    }
}

/// The references of one side for the browser, in `get#Refs`'s shape so its sections group them as any others: one
/// per way the neighbour is joined, its artifact as `other` (`show` makes it as the browser shows an artifact, with
/// its url), named by [`label`] and marked `removed` for a tombstone, `changed` where its link is changed since.
pub(crate) fn side_refs(neighbours: &[(Neighbour, ArtifactRow)], show: &dyn Fn(&ArtifactRow) -> Json) -> Vec<Json> {
    let mut out = Vec::new();
    for (neighbour, row) in neighbours {
        let mut other = show(row);
        other["shortName"] = json!(label(&row.kind, &row.short_name, &row.summary));
        other["removed"] = json!(is_removed(row));
        other["changed"] = json!(neighbour.changed);
        let ways = if neighbour.how.is_empty() {
            vec![String::new()]
        } else {
            neighbour.how.clone()
        };
        for how in ways {
            out.push(
                json!({"refType": how, "toKind": row.kind, "toId": row.id, "toName": row.name, "resolved": true,
                "calls": 0, "observedOnly": false, "other": other.clone()}),
            );
        }
    }
    out
}

/// The links to nothing of a side as references the browser shows unresolved, each with its state.
pub(crate) fn dangling_refs(links: &[Dangling<'_>]) -> Vec<Json> {
    links
        .iter()
        .map(|dangling| {
            json!({"refType": way(&dangling.link.ref_type), "toKind": dangling_kind(&dangling.link.ref_type, &dangling.link.target),
                "toName": dangling.link.target, "resolved": false, "calls": 0, "observedOnly": false, "state": dangling.state})
        })
        .collect()
}

/// The browser's groups for one center, each as references in `get#Refs`'s shape.
#[derive(Debug, Default)]
pub(crate) struct Groups {
    /// The center is a HEMP item or file: its sides are by flow.
    pub hemp: bool,
    pub requirements: Vec<Json>,
    pub implementation: Vec<Json>,
    pub drawn: Vec<Json>,
    /// Of any other artifact: the design items naming it or one of its parts.
    pub designed_by: Vec<Json>,
    /// The side toward requirements was cut at its limit.
    pub truncated_requirements: bool,
    /// The side toward implementation was cut at its limit.
    pub truncated_implementation: bool,
    /// The Designed by group was cut at its limit.
    pub truncated_designed: bool,
}

impl Groups {
    /// Which groups were cut at their limits, for an answer: `{requirements, implementation, designedBy}`.
    pub(crate) fn truncated(&self) -> Json {
        json!({"requirements": self.truncated_requirements, "implementation": self.truncated_implementation,
            "designedBy": self.truncated_designed})
    }
}

/// The groups of `artifact` read from `source`: by flow for a HEMP item or file, else its Designed by and its boards.
/// With `only`, a HEMP item's one side that way and nothing else, from one trace (a row of a side expanded).
///
/// # Errors
///
/// Returns an error when the index cannot be read.
pub(crate) fn groups(
    source: &dyn DocIndex,
    artifact: &ArtifactRow,
    show: &dyn Fn(&ArtifactRow) -> Json,
    only: Option<Toward>,
) -> Result<Groups, LibError> {
    let center = artifact.id.as_str();
    let wanted = |side: Side| match only {
        None => true,
        Some(Toward::Requirements) => side == Side::Requirements,
        Some(Toward::Implementation) => side == Side::Implementation,
    };
    let mut own: Vec<(Direction, RefEntry)> = Vec::new();
    for direction in [Direction::Out, Direction::In] {
        own.extend(
            source
                .refs_of_type_ids(&[center], direction, REF_TYPE_PREFIX)?
                .into_iter()
                .map(|entry| (direction, entry)),
        );
    }
    let others: HashMap<String, ArtifactRow> = own
        .iter()
        .filter_map(|(_, entry)| entry.other.clone())
        .map(|row| (row.id.clone(), row))
        .collect();
    let mut groups = Groups {
        hemp: is_hemp_kind(&artifact.kind),
        ..Groups::default()
    };
    let mut found: Vec<(Neighbour, ArtifactRow)> = Vec::new();
    let mut add = |neighbour: Neighbour, row: Option<ArtifactRow>| {
        if let Some(known) = found
            .iter_mut()
            .find(|(known, _)| known.side == neighbour.side && known.id == neighbour.id)
        {
            for how in neighbour.how {
                push_way(&mut known.0.how, how);
            }
            known.0.changed |= neighbour.changed;
        } else if let Some(row) = row {
            found.push((neighbour, row));
        }
    };
    let mut links: Vec<(Side, Json)> = Vec::new();
    if groups.hemp {
        for toward in [Toward::Requirements, Toward::Implementation] {
            if only.is_some_and(|only| only != toward) {
                continue;
            }
            let Some(traced) = trace::trace(source, center, toward, SIDE_LIMIT)? else {
                continue;
            };
            match toward {
                Toward::Requirements => groups.truncated_requirements = traced.truncated,
                Toward::Implementation => groups.truncated_implementation = traced.truncated,
            }
            let nodes: HashMap<&str, &TraceNode> = traced.nodes.iter().map(|node| (node.id.as_str(), node)).collect();
            for neighbour in walked(center, &traced) {
                let row = nodes.get(neighbour.id.as_str()).map(|node| row_of(node));
                add(neighbour, row);
            }
            let lost = dangling(&traced);
            for (link, entry) in lost.iter().zip(dangling_refs(&lost)) {
                links.push((link.side, entry));
            }
        }
    } else {
        let (designers, truncated) =
            crate::hemp::designed::designer_rows(source, center, crate::hemp::designed::LIMIT)?;
        groups.truncated_designed = truncated;
        let mut rows: Vec<(Neighbour, ArtifactRow)> = Vec::new();
        for (designer, row) in designers {
            // a board's drawing is not a design: it is in the boards' group
            let how: Vec<String> = designer.how.into_iter().filter(|how| how != "drawn").collect();
            let Some(row) = row.filter(|_| !how.is_empty()) else {
                continue;
            };
            rows.push((
                Neighbour {
                    side: Side::Requirements,
                    id: designer.id,
                    how,
                    changed: false,
                },
                row,
            ));
        }
        groups.designed_by = side_refs(&rows, show);
    }
    for neighbour in unwalked(center, &own) {
        if (!groups.hemp && neighbour.side != Side::Drawn) || !wanted(neighbour.side) {
            continue;
        }
        let row = others.get(&neighbour.id).cloned();
        add(neighbour, row);
    }
    let side = |side: Side| -> Vec<(Neighbour, ArtifactRow)> {
        found
            .iter()
            .filter(|(neighbour, _)| neighbour.side == side)
            .cloned()
            .collect()
    };
    groups.requirements = side_refs(&side(Side::Requirements), show);
    groups.implementation = side_refs(&side(Side::Implementation), show);
    groups.drawn = side_refs(&side(Side::Drawn), show);
    for (side, entry) in links {
        match side {
            Side::Requirements => groups.requirements.push(entry),
            Side::Implementation => groups.implementation.push(entry),
            Side::Drawn => groups.drawn.push(entry),
        }
    }
    Ok(groups)
}

/// The groups of `artifact` on this server's rows, each artifact shown with the Workspace's url on it ([`groups`]).
pub(crate) fn groups_here(context: &Context, artifact: &ArtifactRow, only: Option<Toward>) -> Result<Groups, LibError> {
    let source = DbSource::new(std::sync::Arc::clone(&context.factory));
    groups(&source, artifact, &|row| shown(context, row), only)
}

// hemp: dev-aide:outline/ArtifactBrowser
/// `get#ArtifactFlow`: the browser's groups of an artifact (`artifactId`, an id or a name) as references for its cards:
/// for a HEMP item or file `requirements`, `implementation` and `drawn`; for any other `designedBy` and `drawn`, its
/// users and uses being `get#Refs`'s. With `toward` (requirements or implementation), a HEMP item's one side only, from
/// one trace: what a row expanded along a side reads. With `hemp`, `hempKinds` (the kind filter's) and `truncated`
/// (`{requirements, implementation, designedBy}`, each a group cut at its limit); an artifact not in the index answers
/// `found` false.
fn get_artifact_flow(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let mut out = Parameters::new();
    out.insert("hempKinds".into(), json_value(&hemp_kinds()));
    let Some(artifact) = index::named(&context.factory, &text(parameters, "artifactId"))? else {
        out.insert("found".into(), json_value(&false));
        return Ok(out);
    };
    let toward = Toward::parse(&text(parameters, "toward"));
    let groups = groups_here(&context, &artifact, toward)?;
    out.insert("found".into(), json_value(&true));
    out.insert("artifactId".into(), json_value(&artifact.id));
    out.insert("hemp".into(), json_value(&groups.hemp));
    out.insert("requirements".into(), json_value(&groups.requirements));
    out.insert("implementation".into(), json_value(&groups.implementation));
    out.insert("drawn".into(), json_value(&groups.drawn));
    out.insert("designedBy".into(), json_value(&groups.designed_by));
    out.insert("truncated".into(), json_value(&groups.truncated()));
    Ok(out)
}

/// The step of a trace's node in the list both ways: `-depth` toward requirements, `depth` toward implementation, 0
/// for the start and what it is in or is made of.
fn step_text(step: i64) -> String {
    match step {
        0 => "the artifact".to_string(),
        step if step < 0 => format!("requirements · {}", -step),
        step => format!("implementation · {step}"),
    }
}

/// The whole trace from a center both ways (`up` toward requirements, `down` toward implementation) as one list by
/// step, the farthest requirement first and the farthest implementation last: each node once, with its step, how it
/// was reached, whether by a link that is changed since, and whether it is a tombstone.
pub(crate) fn trace_rows(up: Option<&Trace>, down: Option<&Trace>, show: &dyn Fn(&ArtifactRow) -> Json) -> Vec<Json> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut rows: Vec<(i64, usize, Json)> = Vec::new();
    for (trace, sign) in [(up, -1_i64), (down, 1)] {
        let Some(trace) = trace else {
            continue;
        };
        let graph = Graph::new(trace);
        for node in &trace.nodes {
            if !seen.insert(node.id.as_str()) {
                continue;
            }
            let step = sign * i64::try_from(node.depth).unwrap_or(i64::MAX);
            let row = row_of(node);
            let mut shown_row = show(&row);
            shown_row["label"] = json!(label(&row.kind, &row.short_name, &row.summary));
            shown_row["step"] = json!(step);
            shown_row["stepText"] = json!(step_text(step));
            shown_row["how"] = json!(graph.how(&node.id).join(", "));
            shown_row["removed"] = json!(node.removed);
            shown_row["mark"] = json!(if node.removed { "removed" } else { "" });
            shown_row["changed"] = json!(graph.changed(&node.id));
            rows.push((step, rows.len(), shown_row));
        }
    }
    rows.sort_by_key(|(step, at, _)| (*step, *at));
    rows.into_iter().map(|(_, _, row)| row).collect()
}

/// The links to nothing and to files with no tag of a trace both ways, each with its state, the way it was followed and
/// its file as `locate` names it.
pub(crate) fn trace_links(up: Option<&Trace>, down: Option<&Trace>, locate: &dyn Fn(&str) -> String) -> Vec<Json> {
    let mut out = Vec::new();
    for trace in [up, down].into_iter().flatten() {
        let lists: [(&str, &Vec<Unresolved>); 3] = [
            ("broken", &trace.broken),
            ("not verifiable", &trace.unverifiable),
            ("file with no tag", &trace.files),
        ];
        for (state, links) in lists {
            for link in links {
                let file = locate(&link.path);
                out.push(json!({"state": state, "toward": trace.toward.as_str(), "from": link.from,
                    "refType": way(&link.ref_type), "target": link.target, "component": link.component,
                    "where": format!("{}:{}", file.rsplit('/').next().unwrap_or(&file), link.line), "path": file, "line": link.line}));
            }
        }
    }
    out
}

/// `get#ArtifactTrace`: the trace of plans/archive/Dev-HEMP.md §3.5 from an artifact (`artifactId`: an id, or a name
/// that spells one exactly, such as a HEMP reference with its component) both ways, at most `limit` nodes each:
/// `center` (the artifact as the browser shows it), `rows` by step ([`trace_rows`]), `links` to nothing
/// ([`trace_links`]) and
/// `truncated`. A name that is no artifact's id is looked up once for `candidates` to offer, never traced as its nearest
/// match: the center is null and a message says so.
fn get_artifact_trace(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let mut out = Parameters::new();
    let asked = text(parameters, "artifactId").trim().to_string();
    let artifact = match index::lookup(&context.factory, &asked)? {
        index::Lookup::Found { artifact } => *artifact,
        index::Lookup::Missing { candidates } => {
            let shown_candidates: Vec<Json> = candidates
                .iter()
                .map(|candidate| {
                    let mut row = shown(&context, candidate);
                    row["label"] = json!(label(&candidate.kind, &candidate.short_name, &candidate.summary));
                    row
                })
                .collect();
            out.insert("center".into(), moqui_lib::object::Value::Null);
            out.insert("message".into(), json_value(&format!("No artifact has the id {asked}")));
            out.insert("candidates".into(), json_value(&shown_candidates));
            out.insert("rows".into(), json_value(&Vec::<Json>::new()));
            out.insert("links".into(), json_value(&Vec::<Json>::new()));
            return Ok(out);
        }
    };
    let limit = text(parameters, "limit")
        .parse::<usize>()
        .unwrap_or(trace::DEFAULT_LIMIT)
        .clamp(1, 5000);
    let source = DbSource::new(std::sync::Arc::clone(&context.factory));
    let up = trace::trace(&source, &artifact.id, Toward::Requirements, limit)?;
    let down = trace::trace(&source, &artifact.id, Toward::Implementation, limit)?;
    let show = |row: &ArtifactRow| shown(&context, row);
    let factory = std::sync::Arc::clone(&context.factory);
    let locate = move |path: &str| {
        index::locate_indexed(&factory, std::path::Path::new(path))
            .map(|located| located.location)
            .unwrap_or_else(|| path.to_string())
    };
    let mut center = shown(&context, &artifact);
    center["label"] = json!(label(&artifact.kind, &artifact.short_name, &artifact.summary));
    out.insert("center".into(), json_value(&center));
    out.insert(
        "rows".into(),
        json_value(&trace_rows(up.as_ref(), down.as_ref(), &show)),
    );
    out.insert(
        "links".into(),
        json_value(&trace_links(up.as_ref(), down.as_ref(), &locate)),
    );
    let truncated = up.iter().chain(down.iter()).any(|traced| traced.truncated);
    out.insert("truncated".into(), json_value(&truncated));
    Ok(out)
}

pub(crate) fn register(registry: &mut moqui_core::native::NativeRegistry) -> Result<(), moqui_core::context::Error> {
    registry.service_function(moqui_core::service_location!(get_artifact_flow), get_artifact_flow)?;
    registry.service_function(moqui_core::service_location!(get_artifact_trace), get_artifact_trace)
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod tests;
