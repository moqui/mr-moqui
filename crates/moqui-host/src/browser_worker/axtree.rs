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

/// A read: the text, and the refs it shows.
#[derive(Debug, Default)]
pub(crate) struct Rendered {
    pub(crate) text: String,
    pub(crate) refs: HashSet<i64>,
}

/// Render the result of `Accessibility.getFullAXTree` (`{nodes: [...]}`) for a page at `url` titled `title`, cut to
/// `max_chars`.
#[must_use]
pub(crate) fn render(tree: &Value, url: &str, title: &str, max_chars: usize) -> Rendered {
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
        walk(root, &by_id, 0, None, &mut out);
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

fn walk(node: &Value, by_id: &HashMap<&str, &Value>, depth: usize, parent_name: Option<&str>, out: &mut Writer) {
    let ignored = node.get("ignored").and_then(Value::as_bool).unwrap_or(false);
    let role = value_text(node.get("role"));
    let name = value_text(node.get("name"));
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
            let reference = node.get("backendDOMNodeId").and_then(Value::as_i64);
            let mut line = String::new();
            if let Some(reference) = reference {
                let _ = write!(line, "[e{reference}] ");
            }
            line.push_str(&role);
            if !name.trim().is_empty() {
                let _ = write!(line, " \"{}\"", clip(name.trim()));
            }
            let value = value_text(node.get("value"));
            if !value.trim().is_empty() && value.trim() != name.trim() {
                let _ = write!(line, " value=\"{}\"", clip(value.trim()));
            }
            for state in states(node) {
                line.push(' ');
                line.push_str(&state);
            }
            out.line(depth, &line, reference);
            child_depth = depth + 1;
            named = (!name.trim().is_empty()).then_some(name.trim());
        }
    }
    if role == "InlineTextBox" {
        return;
    }
    let children = node
        .get("childIds")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for child in children {
        if let Some(child) = child.as_str().and_then(|id| by_id.get(id)) {
            walk(child, by_id, child_depth, named, out);
        }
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
