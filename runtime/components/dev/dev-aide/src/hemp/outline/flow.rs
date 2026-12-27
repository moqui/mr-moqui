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

//! The Screen Flow Diagram (plans/archive/Dev-HEMP.md §7.2, H26): derived from a component's outlines, never edited, a
//! node for each outline and an edge for each live element's `target`, as Mermaid for `markdown-view`.

use std::collections::{BTreeMap, BTreeSet};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::Reference;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::{plain, summarize};
use crate::hemp::read::{header, Catalog};
use crate::hemp::{names_in, set_of};
use crate::tier::Tier;
use crate::workspace::{json_value, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_screen_flow), get_screen_flow)
}

/// A transition of the Screen Flow: from an outline (its name) by an element (its label) to an outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FlowEdge {
    pub from: String,
    pub element: String,
    pub to: Reference,
}

/// A Mermaid node id of a name: its letters and digits as they are, and every other byte `_` and its two hex digits,
/// so two names never share an id (`Pack-List` is `n_Pack_2DList`, `Pack_List` is `n_Pack_5FList`).
fn node_id(prefix: &str, name: &str) -> String {
    let mut id = format!("{prefix}_");
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() {
            id.push(char::from(byte));
        } else {
            id.push_str(&format!("_{byte:02X}"));
        }
    }
    id
}

/// Text in a Mermaid label's quotes.
fn mermaid_text(text: &str) -> String {
    plain(text).replace('"', "#quot;")
}

/// The Screen Flow Diagram of `component` as Mermaid (H26): a node for each of its outlines (`nodes`: name and title),
/// an edge for each element's target labelled with the element; a target in another component is a node of its own
/// named with its component, as the book draws an external reference (p. 51), and one that is not there says so.
pub(crate) fn flow_mermaid(component: &str, nodes: &[(String, String)], edges: &[FlowEdge]) -> String {
    let mut lines = vec!["flowchart LR".to_string()];
    for (name, title) in nodes {
        lines.push(format!("    {}[\"{}\"]", node_id("n", name), mermaid_text(title)));
    }
    let mut outside: BTreeSet<String> = BTreeSet::new();
    for edge in edges {
        let target_component = edge.to.component.as_deref().unwrap_or(component);
        let name = edge
            .to
            .path
            .strip_prefix("outline/")
            .unwrap_or(&edge.to.path)
            .to_string();
        let to = if target_component == component {
            let id = node_id("n", &name);
            if !nodes.iter().any(|(node, _)| *node == name) && outside.insert(id.clone()) {
                lines.push(format!("    {id}[\"{} (not there)\"]", mermaid_text(&name)));
            }
            id
        } else {
            let id = node_id("x", &format!("{target_component}:{name}"));
            if outside.insert(id.clone()) {
                lines.push(format!(
                    "    {id}([\"{}: {}\"])",
                    mermaid_text(target_component),
                    mermaid_text(&name)
                ));
            }
            id
        };
        let from = node_id("n", &edge.from);
        if edge.element.trim().is_empty() {
            lines.push(format!("    {from} --> {to}"));
        } else {
            lines.push(format!("    {from} -->|\"{}\"| {to}", mermaid_text(&edge.element)));
        }
    }
    lines.join("\n")
}

/// What a board's Mermaid frame of the flow links (H24, H26): each node of [`flow_mermaid`] by its id, an outline of
/// `component` or an outside one, with its `hemp:` link (`hemp:my-site:outline/Pack`) and its label; a target that is not
/// there has none.
pub(crate) fn flow_links(
    component: &str,
    nodes: &[(String, String)],
    edges: &[FlowEdge],
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut links = BTreeMap::new();
    let mut labels = BTreeMap::new();
    for (name, title) in nodes {
        let id = node_id("n", name);
        links.insert(id.clone(), format!("hemp:{component}:outline/{name}"));
        labels.insert(id, plain(title));
    }
    for edge in edges {
        let target_component = edge.to.component.as_deref().unwrap_or(component);
        if target_component == component {
            continue;
        }
        let name = edge.to.path.strip_prefix("outline/").unwrap_or(&edge.to.path);
        let id = node_id("x", &format!("{target_component}:{name}"));
        links.insert(id.clone(), format!("hemp:{target_component}:outline/{name}"));
        labels.insert(id, format!("{target_component}: {}", plain(name)));
    }
    (links, labels)
}

// hemp: dev-aide:outline/ScreenFlow
/// `get#HempScreenFlow`: the Screen Flow Diagram of a component (§7.2, H26): its outlines as nodes and their live
/// elements' targets as edges, as Mermaid in a Markdown code block for `markdown-view`, and the edges as rows for the
/// terminal (from, element, to, whether in another component); and for a board's Mermaid frame of it (Open as board,
/// `Boards.js` `frame`), its title and each node's `hemp:` link and label by its node id.
fn get_screen_flow(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for name in names_in(&set, "outline") {
        let path = format!("outline/{name}.xml");
        let Some(outline) = catalog.outline(&set.component, &path) else {
            continue;
        };
        if outline.name != "screen-outline" {
            continue;
        }
        let summary = summarize(&outline, &set.component);
        nodes.push((name.clone(), catalog.title(&set.component, &path)));
        for (element, to) in summary.targets {
            edges.push(FlowEdge {
                from: name.clone(),
                element,
                to,
            });
        }
    }
    let rows: Vec<Json> = edges
        .iter()
        .map(|edge| {
            let from_title = nodes
                .iter()
                .find(|(name, _)| *name == edge.from)
                .map_or_else(|| edge.from.clone(), |(_, title)| title.clone());
            let external = edge.to.component.as_deref() != Some(set.component.as_str());
            json!({"from": edge.from, "fromTitle": from_title, "element": edge.element,
                "to": edge.to.to_string(), "toTitle": catalog.summary(&edge.to), "external": external})
        })
        .collect();
    let mermaid = flow_mermaid(&set.component, &nodes, &edges);
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("outlineCount".into(), Value::I64(nodes.len() as i64));
    out.insert("mermaid".into(), Value::string(&mermaid));
    out.insert(
        "markdown".into(),
        Value::string(if nodes.is_empty() {
            String::new()
        } else {
            format!("```mermaid\n{mermaid}\n```\n")
        }),
    );
    out.insert("edges".into(), json_value(&rows));
    let (links, labels) = flow_links(&set.component, &nodes, &edges);
    out.insert("links".into(), json_value(&links));
    out.insert("labels".into(), json_value(&labels));
    out.insert(
        "title".into(),
        Value::string(format!("Screen Flow Diagram of {}", set.component)),
    );
    Ok(out)
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod tests;
