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

//! A trace as text, for `moqui refs <name> --hemp` (plans/archive/Dev-HEMP.md §3.5): its artifacts grouped by the step
//! of the process they are (the requirements; the stories and activities; the designs; the implementation; the tagged
//! files), then what is wrong with it (removed items, links through an earlier reference, links whose activity changed
//! since, broken and not verifiable links, and linked files with no tag). Each line is `file:line: id`, as `moqui refs`
//! prints a reference, in file order in its group.

use std::fmt::Write as _;

use super::trace::{requirement_side, role_of, Role, Trace, TraceNode, Unresolved};
use crate::index::hemp::FILE_KIND;

/// The groups a trace's artifacts are shown in, in the order of the process.
const GROUPS: [&str; 5] = [
    "Requirements",
    "Stories and activities",
    "Designs",
    "Implementation",
    "Tagged files",
];

/// The group of an artifact of `kind`, an index into [`GROUPS`].
fn group_of(kind: &str) -> usize {
    if kind == FILE_KIND {
        return 4;
    }
    match role_of(kind) {
        Role::Activity | Role::Story => 1,
        Role::Implementation => 3,
        Role::Hub | Role::Hemp if requirement_side(kind) => 0,
        Role::Hub | Role::Hemp => 2,
    }
}

/// `trace` as text, each file shown by `path` (the working directory's relative path of an absolute one, or the file
/// a server's location is here).
#[must_use]
pub fn render(trace: &Trace, path: &dyn Fn(&str) -> String) -> String {
    let mut out = String::new();
    let at = |file: &str, line: u32| {
        if file.is_empty() {
            String::new()
        } else {
            format!("{}:{line}: ", path(file))
        }
    };
    let node_line = |node: &TraceNode| {
        let mut line = format!("  {}{}", at(&node.path, node.line), node.id);
        let shown = if node.summary.is_empty() {
            &node.name
        } else {
            &node.summary
        };
        if !shown.is_empty() && !node.id.ends_with(shown.as_str()) {
            let _ = write!(line, "  {shown}");
        }
        line
    };
    for (index, title) in GROUPS.iter().enumerate() {
        let mut nodes: Vec<&TraceNode> = trace
            .nodes
            .iter()
            .filter(|node| group_of(&node.kind) == index && !node.removed)
            .collect();
        nodes.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
        if nodes.is_empty() {
            continue;
        }
        let _ = writeln!(out, "{title}");
        for node in nodes {
            let _ = writeln!(out, "{}", node_line(node));
        }
    }
    let removed: Vec<&TraceNode> = trace.nodes.iter().filter(|node| node.removed).collect();
    if !removed.is_empty() {
        let _ = writeln!(out, "Removed (a tombstone, not walked)");
        for node in removed {
            let _ = writeln!(out, "{}", node_line(node));
        }
    }
    let aliased: Vec<_> = trace.edges.iter().filter(|edge| edge.was.is_some()).collect();
    if !aliased.is_empty() {
        let _ = writeln!(
            out,
            "Through an earlier reference (was): rewrite the link to name the item"
        );
        for edge in aliased {
            let _ = writeln!(
                out,
                "  {}{} {} names {}, now {}",
                at(&edge.path, edge.line),
                edge.from,
                edge.ref_type,
                edge.was.as_deref().unwrap_or_default(),
                edge.to
            );
        }
    }
    let changed: Vec<_> = trace.edges.iter().filter(|edge| edge.changed).collect();
    if !changed.is_empty() {
        let _ = writeln!(
            out,
            "Changed since the link was made or last confirmed: read the activity, then --repin the item when it still fits"
        );
        for edge in changed {
            let _ = writeln!(
                out,
                "  {}{} {} {}",
                at(&edge.path, edge.line),
                edge.from,
                edge.ref_type,
                edge.to
            );
        }
    }
    let unresolved = |out: &mut String, title: &str, links: &[Unresolved]| {
        if links.is_empty() {
            return;
        }
        let _ = writeln!(out, "{title}");
        for link in links {
            let _ = writeln!(
                out,
                "  {}{} {} {}",
                at(&link.path, link.line),
                link.from,
                link.ref_type,
                link.target
            );
        }
    };
    unresolved(&mut out, "Broken (names nothing in a loaded component)", &trace.broken);
    unresolved(
        &mut out,
        "Not verifiable (its component is not loaded or not told by the name)",
        &trace.unverifiable,
    );
    unresolved(&mut out, "Linked files with no tag", &trace.files);
    out
}

#[cfg(test)]
#[path = "trace_text_tests.rs"]
mod tests;
