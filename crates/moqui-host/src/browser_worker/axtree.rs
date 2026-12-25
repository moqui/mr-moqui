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

//! The page as text for the `browser` tool's `read` (plans/archive/Assist-Presenter.md §2.7): Chromium's accessibility
//! tree (`Accessibility.getFullAXTree`) as one indented line per element that matters, `[e<id>] role "name"` with its
//! value and states, the id being the element's backend DOM node id (its ref for an `act` or a `point`). Containers
//! with no role of their own are left out and their children lifted; text is kept as `text "..."` lines. The page's URL
//! and title come first, and the text is cut to a budget.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use serde_json::Value;

/// Characters of a read when the command names none.
pub(crate) const DEFAULT_MAX_CHARS: usize = 12_000;
/// Most characters of a read.
pub(crate) const MAX_CHARS: usize = 60_000;
/// Deepest indentation shown.
const MAX_DEPTH: usize = 24;
/// Longest name or text shown on one line.
const MAX_NAME: usize = 200;

/// Roles that are containers only: left out, their children lifted.
const SKIPPED: [&str; 8] = [
    "generic",
    "none",
    "presentation",
    "GenericContainer",
    "LineBreak",
    "InlineTextBox",
    "Ignored",
    "paragraph",
];

/// The states shown after an element, as `name` or `name=value`.
const STATES: [&str; 10] = [
    "checked", "selected", "expanded", "disabled", "required", "readonly", "focused", "level", "invalid", "pressed",
];

/// The attribute that marks what a read leaves out, its value the number of the reason (the webroot's
/// `js/WebrootAssistCover.js` `mark`).
pub(crate) const KEPT_MARK: &str = "data-picture-kept";
/// The reason of a field for a password or another secret, whose place and name are told and not its value.
const SECRET_FIELD: &str = "a secret field";
/// The fields a person types in, whose name comes from their label and never from their value.
const TYPED: [&str; 3] = ["textbox", "searchbox", "spinbutton"];

/// What of a page a read leaves out, by backend DOM node id: from copies of its DOM with the marks in it.
#[derive(Debug, Default)]
pub(crate) struct Kept {
    /// Every node of a marked element, with its reason.
    closed: HashMap<i64, String>,
    /// The nodes that are not marked and whose name in the accessibility tree may be made of what is, with the name
    /// they have of their own (`aria-label`), if any.
    unnamed: HashMap<i64, Option<String>>,
    /// The nodes that the marks were looked for on.
    known: HashSet<i64>,
    /// Those of them that are inputs and text areas, whose inner parts the browser makes and a copy does not have.
    fields: HashSet<i64>,
    /// Those that the browser puts parts of its own in, around the page's ([`HOLDERS`]).
    holders: HashSet<i64>,
}

/// The elements that the browser makes parts of its own in, which a copy of the page does not have: what the page put in
/// an open `details` or a `select` stands under one.
const HOLDERS: [&str; 6] = ["select", "details", "audio", "video", "progress", "meter"];

/// What a node is in, for the browser's own parts in it, which carry no mark.
#[derive(Clone, Copy, PartialEq)]
enum Inside {
    /// An input or a text area: they are its value, which is `told` or not.
    Field { told: bool },
    /// One of [`HOLDERS`]: they say nothing, and what the page put in them is judged by its own marks.
    Holder,
}

impl Kept {
    /// From the result of `DOMSnapshot.captureSnapshot`, with the reason of each mark by its number; None when it is no
    /// snapshot.
    pub(crate) fn of(snapshot: &Value, why: Vec<String>) -> Option<Self> {
        let strings = snapshot.get("strings")?.as_array()?;
        let nodes = snapshot.pointer("/documents/0/nodes")?;
        let list = |name: &str| nodes.get(name).and_then(Value::as_array);
        let (parents, ids) = (list("parentIndex")?, list("backendNodeId")?);
        let (names, attributes) = (list("nodeName")?, list("attributes")?);
        let string = |at: Option<&Value>| {
            at.and_then(Value::as_u64)
                .and_then(|at| usize::try_from(at).ok())
                .and_then(|at| strings.get(at)?.as_str())
        };
        let attribute = |node: usize, wanted: &str| {
            let pairs = attributes.get(node)?.as_array()?;
            pairs
                .as_chunks::<2>()
                .0
                .iter()
                .find(|[name, _]| string(Some(name)) == Some(wanted))
                .and_then(|[_, value]| string(Some(value)))
        };
        let parent = |node: usize| {
            let at = parents.get(node)?.as_i64()?;
            usize::try_from(at).ok().filter(|at| *at < node)
        };
        let count = ids.len();
        // a node's parent is before it in the list
        let mut reason: Vec<Option<usize>> = vec![None; count];
        let mut holds = vec![false; count];
        let mut by_id: HashMap<&str, Vec<usize>> = HashMap::new();
        for node in 0..count {
            reason[node] = parent(node).and_then(|up| reason[up]);
            if let Some(id) = attribute(node, "id") {
                by_id.entry(id).or_default().push(node);
            }
            if reason[node].is_some() {
                continue;
            }
            if let Some(mark) = attribute(node, KEPT_MARK) {
                reason[node] = Some(mark.parse().unwrap_or(usize::MAX));
                let mut above = parent(node);
                while let Some(up) = above.filter(|up| !holds[*up]) {
                    holds[up] = true;
                    above = parent(up);
                }
            }
        }
        let partly = |node: &usize| reason[*node].is_some() || holds[*node];
        // a field named by a label that holds, or is, what is left out
        let mut unnamed: HashSet<usize> = (0..count).filter(|node| holds[*node]).collect();
        let mut in_label = vec![false; count];
        for node in 0..count {
            let label = string(names.get(node)).is_some_and(|name| name.eq_ignore_ascii_case("label"));
            in_label[node] = (label && holds[node]) || parent(node).is_some_and(|up| in_label[up]);
            let named_by = attribute(node, "aria-labelledby").unwrap_or_default();
            if in_label[node]
                || named_by
                    .split_whitespace()
                    .any(|id| by_id.get(id).is_some_and(|named| named.iter().any(&partly)))
            {
                unnamed.insert(node);
            }
            if label && partly(&node) {
                let fields = attribute(node, "for").and_then(|id| by_id.get(id));
                unnamed.extend(fields.into_iter().flatten());
            }
        }
        let id_of = |node: usize| ids.get(node).and_then(Value::as_i64);
        let named = |elements: &[&str]| -> HashSet<i64> {
            (0..count)
                .filter(|node| {
                    let name = string(names.get(*node)).unwrap_or_default();
                    elements.iter().any(|element| name.eq_ignore_ascii_case(element))
                })
                .filter_map(id_of)
                .collect()
        };
        Some(Self {
            closed: (0..count)
                .filter_map(|node| {
                    let why = why
                        .get(reason[node]?)
                        .map_or("a part of the page, kept from AI", String::as_str);
                    Some((id_of(node)?, why.to_string()))
                })
                .collect(),
            unnamed: unnamed
                .into_iter()
                .filter_map(|node| Some((id_of(node)?, attribute(node, "aria-label").map(str::to_string))))
                .collect(),
            known: (0..count).filter_map(id_of).collect(),
            fields: named(&["input", "textarea"]),
            holders: named(&HOLDERS),
        })
    }

    /// With what `other`, of the same page at another moment, leaves out too.
    pub(crate) fn join(&mut self, other: Self) {
        self.closed.extend(other.closed);
        self.unnamed.extend(other.unnamed);
        self.known.extend(other.known);
        self.fields.extend(other.fields);
        self.holders.extend(other.holders);
    }

    /// Why the node `id` is left out, if it is.
    fn why(&self, id: i64) -> Option<&str> {
        match self.closed.get(&id) {
            Some(why) => Some(why),
            None => (!self.known.contains(&id)).then_some("a part of the page that changed while it was read"),
        }
    }
}

/// A read: the text, and the refs it shows.
#[derive(Debug, Default)]
pub(crate) struct Rendered {
    pub(crate) text: String,
    pub(crate) refs: HashSet<i64>,
}

/// Render the result of `Accessibility.getFullAXTree` (`{nodes: [...]}`) for a page at `url` titled `title`, cut to
/// `max_chars`. What `kept` leaves out is one line with its reason for each part.
#[must_use]
pub(crate) fn render(tree: &Value, url: &str, title: &str, max_chars: usize, kept: Option<&Kept>) -> Rendered {
    let nodes = tree
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let by_id: HashMap<&str, &Value> = nodes
        .iter()
        .filter_map(|node| Some((node.get("nodeId")?.as_str()?, node)))
        .collect();
    let mut out = Writer {
        text: format!("url: {url}\ntitle: {}\n", clip(title)),
        refs: HashSet::new(),
        max_chars,
        cut: 0,
    };
    let root = nodes
        .iter()
        .find(|node| node.get("parentId").is_none())
        .or_else(|| nodes.first());
    if let Some(root) = root {
        walk(root, &Page { by_id: &by_id, kept }, 0, None, None, &mut out);
    }
    if out.cut > 0 {
        let _ = writeln!(
            out.text,
            "…cut ({} more lines; use find or scroll, then read again)",
            out.cut
        );
    }
    Rendered {
        text: out.text,
        refs: out.refs,
    }
}

struct Writer {
    text: String,
    refs: HashSet<i64>,
    max_chars: usize,
    /// Lines left out past the budget.
    cut: usize,
}

impl Writer {
    /// The line of a part left out, once for those next to each other that are for the same reason.
    fn left_out(&mut self, depth: usize, why: &str) {
        let line = format!("[kept from agents: {}]", clip(why));
        if self.text.lines().next_back().map(str::trim_start) != Some(line.as_str()) {
            self.line(depth, &line, None);
        }
    }

    fn line(&mut self, depth: usize, line: &str, reference: Option<i64>) {
        if self.cut > 0 || self.text.len() + line.len() + depth * 2 + 1 > self.max_chars {
            self.cut += 1;
            return;
        }
        for _ in 0..depth.min(MAX_DEPTH) {
            self.text.push_str("  ");
        }
        self.text.push_str(line);
        self.text.push('\n');
        if let Some(reference) = reference {
            self.refs.insert(reference);
        }
    }
}

struct Page<'a> {
    by_id: &'a HashMap<&'a str, &'a Value>,
    kept: Option<&'a Kept>,
}

impl<'a> Page<'a> {
    fn children(&self, node: &'a Value) -> impl Iterator<Item = &'a Value> + use<'a, '_> {
        let ids = node.get("childIds").and_then(Value::as_array);
        ids.into_iter()
            .flatten()
            .filter_map(|id| self.by_id.get(id.as_str()?).copied())
    }

    /// The fields to type in of a part left out as a secret field: where each is and its name, for a person to be shown.
    fn typed(&self, node: &'a Value, depth: usize, out: &mut Writer) -> bool {
        let role = value_text(node.get("role"));
        if TYPED.contains(&role.as_str()) {
            if let Some(reference) = node.get("backendDOMNodeId").and_then(Value::as_i64) {
                let name = value_text(node.get("name"));
                let line = format!("[e{reference}] {role} \"{}\" ({SECRET_FIELD})", clip(name.trim()));
                out.line(depth, &line, Some(reference));
                return true;
            }
        }
        self.children(node)
            .filter(|child| self.typed(child, depth, out))
            .count()
            > 0
    }
}

/// `inside` is the nearest element above the node that the browser makes parts of its own in, if no other of the page's is
/// between.
fn walk(
    node: &Value,
    page: &Page<'_>,
    depth: usize,
    parent_name: Option<&str>,
    mut inside: Option<Inside>,
    out: &mut Writer,
) {
    let ignored = node.get("ignored").and_then(Value::as_bool).unwrap_or(false);
    let role = value_text(node.get("role"));
    let mut name = value_text(node.get("name"));
    let id = node.get("backendDOMNodeId").and_then(Value::as_i64);
    let mut unnamed = false;
    // a box of the browser's own among its parts, of no element of the page, says nothing itself
    if page.kept.is_some() && id.is_none() && inside == Some(Inside::Holder) {
        for child in page.children(node) {
            walk(child, page, depth, parent_name, inside, out);
        }
        return;
    }
    if let (Some(kept), Some(id)) = (page.kept, id) {
        // a part of the browser's own, which is not marked
        let part = inside.filter(|_| !kept.known.contains(&id));
        match part {
            Some(Inside::Field { told: false }) => return,
            Some(Inside::Holder) => {
                for child in page.children(node) {
                    walk(child, page, depth, parent_name, inside, out);
                }
                return;
            }
            Some(Inside::Field { told: true }) | None => {}
        }
        if let Some(why) = kept.why(id).filter(|_| part.is_none()) {
            if why != SECRET_FIELD || !page.typed(node, depth, out) {
                out.left_out(depth, why);
            }
            return;
        }
        if let Some(own) = kept.unnamed.get(&id) {
            name = own.clone().unwrap_or_default();
            unnamed = true;
        }
        if kept.fields.contains(&id) {
            inside = Some(Inside::Field { told: !unnamed });
        } else if kept.holders.contains(&id) {
            inside = Some(Inside::Holder);
        } else if part.is_none() {
            inside = None;
        }
    }
    let mut child_depth = depth;
    let mut named = parent_name;
    if !ignored && role != "InlineTextBox" {
        if role == "StaticText" {
            // a link's or a button's text is its name already
            if !name.trim().is_empty() && parent_name != Some(name.trim()) {
                out.line(depth, &format!("text \"{}\"", clip(name.trim())), None);
            }
            return;
        }
        if role == "RootWebArea" || role == "WebArea" {
            named = None;
        } else if !SKIPPED.contains(&role.as_str()) && !role.is_empty() {
            let mut line = String::new();
            if let Some(reference) = id {
                let _ = write!(line, "[e{reference}] ");
            }
            line.push_str(&role);
            if !name.trim().is_empty() {
                let _ = write!(line, " \"{}\"", clip(name.trim()));
            }
            let value = value_text(node.get("value"));
            if !unnamed && !value.trim().is_empty() && value.trim() != name.trim() {
                let _ = write!(line, " value=\"{}\"", clip(value.trim()));
            }
            for state in states(node) {
                line.push(' ');
                line.push_str(&state);
            }
            out.line(depth, &line, id);
            child_depth = depth + 1;
            named = (!name.trim().is_empty()).then_some(name.trim());
        }
    }
    if role == "InlineTextBox" {
        return;
    }
    for child in page.children(node) {
        walk(child, page, child_depth, named, inside, out);
    }
}

/// The states of [`STATES`] that are set, as `name` or `name=value`.
fn states(node: &Value) -> Vec<String> {
    let mut found = Vec::new();
    let Some(properties) = node.get("properties").and_then(Value::as_array) else {
        return found;
    };
    for property in properties {
        let name = property.get("name").and_then(Value::as_str).unwrap_or("");
        if !STATES.contains(&name) {
            continue;
        }
        let value = value_text(property.get("value"));
        match value.as_str() {
            "false" | "" => {
                if name == "expanded" {
                    found.push("collapsed".to_string());
                }
            }
            "true" => found.push(name.to_string()),
            other => found.push(format!("{name}={other}")),
        }
    }
    found
}

/// The `value` of an `AXValue` (`{type, value}`) as text.
fn value_text(value: Option<&Value>) -> String {
    match value.and_then(|value| value.get("value")) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

/// `text` on one line, cut to [`MAX_NAME`] characters, its quotes escaped.
fn clip(text: &str) -> String {
    let one_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut cut: String = one_line.chars().take(MAX_NAME).collect();
    if one_line.chars().count() > MAX_NAME {
        cut.push('…');
    }
    cut.replace('"', "\\\"")
}

#[cfg(test)]
#[path = "axtree_tests.rs"]
mod tests;
