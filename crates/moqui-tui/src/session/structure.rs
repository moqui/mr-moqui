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

//! The structure of a screen that has state of its own: trees, whose nodes load as they open; collapsible boxes;
//! components and their data; a wizard's Next; the editor of a list's row; the editor of a click-to-edit value. And
//! what a screen asks for once it has come.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use super::{shell, Editor, Joined, Overlay, Session, Timer};
use crate::components::{Act, ComponentState};
use crate::edit::{self, Limits};
use crate::forms::{ComponentInfo, FocusKind};
use crate::keys::{Key, KeyPress, KeyScheme};
use crate::layout::{Shown, TreeMark, TreeRow};
use crate::link::{LinkCall, LinkError, RawBody};
use crate::model::{Node, Widget};

/// The rows PgUp and PgDn move in a tree.
const TREE_PAGE: usize = 10;
use crate::nav::Location;
use crate::state::{Purpose, Then};

/// A tree's nodes as loaded, which are open, and the highlighted row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeState {
    pub roots: Vec<TreeNode>,
    pub open: BTreeSet<String>,
    pub loading: BTreeSet<String>,
    pub at: usize,
}

/// A node of a tree, as `m-tree-item` reads it: children as a list when they came with it, else whether it has any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeNode {
    pub id: String,
    pub text: String,
    pub url: String,
    /// The link goes through a transition that changes data (`a_attr.loadMethod` post, SEC-RTE-08): it is posted.
    pub post: bool,
    /// The `treeNodeName` its children are asked for with.
    pub name: String,
    pub children: Option<Vec<TreeNode>>,
    pub folder: bool,
}

impl TreeNode {
    fn of(value: &serde_json::Value) -> Option<Self> {
        let id = shell::json_text(value, "id");
        if id.is_empty() {
            return None;
        }
        let attr = |name: &str, key: &str| {
            value
                .get(name)
                .map(|map| shell::json_text(map, key))
                .unwrap_or_default()
        };
        let mut url = attr("a_attr", "urlText");
        if url.is_empty() {
            url = attr("a_attr", "href");
        }
        let (children, folder) = match value.get("children") {
            Some(serde_json::Value::Array(items)) => {
                let list: Vec<Self> = items.iter().filter_map(Self::of).collect();
                let folder = !list.is_empty();
                (Some(list), folder)
            }
            Some(serde_json::Value::Bool(flag)) => (None, *flag),
            _ => (Some(Vec::new()), false),
        };
        Some(Self {
            text: crate::model::clean_text(&shell::json_text(value, "text")),
            post: attr("a_attr", "loadMethod") == "post",
            url,
            name: attr("li_attr", "treeNodeName"),
            children,
            folder,
            id,
        })
    }

    fn find_mut<'a>(nodes: &'a mut [Self], id: &str) -> Option<&'a mut Self> {
        for node in nodes {
            if node.id == id {
                return Some(node);
            }
            if let Some(found) = node.children.as_deref_mut().and_then(|kids| Self::find_mut(kids, id)) {
                return Some(found);
            }
        }
        None
    }
}

impl TreeState {
    /// The rows as drawn: each loaded node, and under an open one its children.
    pub fn rows(&self) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        self.add_rows(&self.roots, 0, &mut rows);
        rows
    }

    fn add_rows(&self, nodes: &[TreeNode], depth: usize, rows: &mut Vec<TreeRow>) {
        for node in nodes {
            let open = self.open.contains(&node.id);
            let mark = if self.loading.contains(&node.id) {
                TreeMark::Loading
            } else if !node.folder {
                TreeMark::Leaf
            } else if open {
                TreeMark::Open
            } else {
                TreeMark::Closed
            };
            rows.push(TreeRow {
                key: node.id.clone(),
                depth,
                text: node.text.clone(),
                url: node.url.clone(),
                post: node.post,
                mark,
            });
            if open {
                if let Some(children) = &node.children {
                    self.add_rows(children, depth + 1, rows);
                }
            }
        }
    }
}

/// The key of a tree request: the tree, then the node whose children are asked for (`#` for the roots).
fn tree_key(tree: &str, node: &str) -> String {
    format!("{tree}\u{1f}{node}")
}

impl Shown for Session {
    fn link_number(&self, id: &str) -> Option<usize> {
        Session::link_number(self, id)
    }

    fn hscroll(&self, id: &str) -> usize {
        Session::hscroll(self, id)
    }

    fn collapsed(&self, id: &str, initial: &str) -> bool {
        self.collapsed
            .get(id)
            .or_else(|| self.box_memory.get(&self.box_key(id)))
            .copied()
            .unwrap_or(initial == "closed")
    }

    fn tree_rows(&self, id: &str) -> Vec<TreeRow> {
        self.trees.get(id).map(TreeState::rows).unwrap_or_default()
    }

    fn component_lines(
        &self,
        id: &str,
        name: &str,
        props: &serde_json::Value,
        width: u16,
        wide: bool,
    ) -> Option<Vec<crate::components::Line>> {
        let component = crate::components::find(name)?;
        let mut state = self.components.get(id).cloned().unwrap_or_default();
        state.focused = self.focus_id() == id;
        state.pushed = self.frames;
        Some(component.lines(props, &state, width, wide))
    }
}

impl Session {
    // ---- what the view reads ----

    pub fn tree(&self, id: &str) -> Option<&TreeState> {
        self.trees.get(id)
    }

    pub fn component_state(&self, id: &str) -> Option<&ComponentState> {
        self.components.get(id)
    }

    /// The component in kiosk mode, the focused one first: it alone draws, over the whole terminal, and takes the keys.
    pub fn kiosk_component(&self) -> Option<String> {
        let kiosk = |id: &str| {
            self.index
                .components
                .get(id)
                .zip(self.components.get(id))
                .is_some_and(|(info, state)| {
                    crate::components::find(&info.name).is_some_and(|component| component.kiosk(&info.props, state))
                })
        };
        if kiosk(self.focus_id()) {
            return Some(self.focus_id().to_string());
        }
        self.index.components.keys().find(|id| kiosk(id)).cloned()
    }

    /// The kiosk component's id and its lines at `width`.
    pub fn kiosk_lines(&self, width: u16) -> Option<(String, Vec<crate::components::Line>)> {
        let id = self.kiosk_component()?;
        let info = self.index.components.get(&id)?;
        let state = self.components.get(&id)?;
        let lines = crate::components::find(&info.name)?.lines(&info.props, state, width, width >= 180);
        Some((id, lines))
    }

    /// A display's text from its value url, when one came.
    pub fn shown_text(&self, field: &str) -> Option<&str> {
        self.shown_text.get(field).map(String::as_str)
    }

    pub fn is_collapsed(&self, id: &str) -> bool {
        let initial = self.index.boxes.get(id).map(String::as_str).unwrap_or("");
        Shown::collapsed(self, id, initial)
    }

    /// The fields of the row being edited, and the row's list and index.
    pub fn row_editing(&self) -> Option<(&str, usize)> {
        self.overlays.iter().rev().find_map(|overlay| match overlay {
            Overlay::Row(list, row) => Some((list.as_str(), *row)),
            _ => None,
        })
    }

    // ---- after a screen comes ----

    /// What a screen asks for once it is here: its menu data (documents, saved finds) when it is another screen, the
    /// counters on a navigation, the bodies of its dynamic containers, its trees' roots and its components' data.
    pub(super) fn after_screen(&mut self, navigate: bool, path_changed: bool) {
        self.load_parts(navigate, None);
        if path_changed {
            self.docs.clear();
            self.finds.clear();
            self.deep_menu.clear();
            self.ext_actions.clear();
            self.request_menu();
        }
        if navigate && !self.counts.is_empty() {
            self.read_counts();
        }
    }

    /// The parts that load on their own: dynamic containers, trees and components. For a screen, all of them; for the
    /// body of a dynamic dialog or container (`within`, its id), only the new ones inside it, so a body does not ask
    /// for itself again.
    pub(super) fn load_parts(&mut self, fresh: bool, within: Option<&str>) {
        let inside = |id: &str| within.is_none_or(|prefix| id.starts_with(&format!("{prefix}/")));
        let containers: Vec<(String, String)> = self
            .index
            .dynamic
            .iter()
            .filter(|(id, info)| !info.dialog && !info.url.is_empty() && inside(id))
            .map(|(id, info)| (id.clone(), info.url.clone()))
            .collect();
        for (id, url) in containers {
            self.request_fragment(&id, &url);
        }
        let trees: Vec<String> = self.index.trees.keys().filter(|id| inside(id)).cloned().collect();
        for id in trees {
            if !self.trees.contains_key(&id) {
                self.trees.insert(id.clone(), TreeState::default());
                self.request_tree(&id, "#", "");
            }
        }
        let components: Vec<String> = self.index.components.keys().filter(|id| inside(id)).cloned().collect();
        let mut restored = false;
        for id in components {
            if within.is_some() && self.components.contains_key(&id) {
                continue;
            }
            if fresh || !self.components.contains_key(&id) {
                let state = self.restored_state(&id);
                restored |= state.is_some();
                self.components.insert(id.clone(), state.unwrap_or_default());
            }
            self.request_component(&id);
            self.schedule_component(&id);
        }
        if restored {
            self.follow_editors();
        }
    }

    /// A component's state as its screen had it when Back left it, or a code editor's in a container whose screen came
    /// again, for the same component: where it was (its row, mode, closed rows, parameters), not a read that was in
    /// flight, which the load after it asks for again. A row past the end of what that load brings is clamped where the
    /// component draws or takes a key (report's `clamp_row`).
    fn restored_state(&mut self, id: &str) -> Option<ComponentState> {
        let (name, mut state) = self.restoring.remove(id)?;
        if self.index.components.get(id).is_none_or(|info| info.name != name) {
            return None;
        }
        state.loading = false;
        state.reload_pending = false;
        state.error.clear();
        Some(state)
    }

    // ---- boxes ----

    /// What a box is remembered by: the screen that holds it (its `memory`, a record header's box on each of the record's
    /// subscreens), else the screen's path, and its id.
    pub(super) fn box_key(&self, id: &str) -> String {
        match self.index.box_memory.get(id).filter(|memory| !memory.is_empty()) {
            Some(memory) => format!("{memory}#{id}"),
            None => format!("{}#{id}", self.path()),
        }
    }

    pub(super) fn toggle_box(&mut self, id: &str) {
        let closed = self.is_collapsed(id);
        self.collapsed.insert(id.to_string(), !closed);
        let key = self.box_key(id);
        self.box_memory.insert(key, !closed);
        self.rebuild_focus();
    }

    // ---- trees ----

    fn request_tree(&mut self, tree: &str, node: &str, name: &str) {
        let Some(info) = self.index.trees.get(tree).cloned() else {
            return;
        };
        let mut parameters = info.parameters.clone();
        parameters.insert("treeNodeId".to_string(), node.to_string());
        parameters.insert("treeOpenPath".to_string(), info.open_path.clone());
        if !name.is_empty() {
            parameters.insert("treeNodeName".to_string(), name.to_string());
        }
        if node != "#" {
            if let Some(state) = self.trees.get_mut(tree) {
                state.loading.insert(node.to_string());
            }
        }
        self.lanes.push(
            Purpose::Tree(tree_key(tree, node)),
            LinkCall::Json {
                url: info.url,
                method: "post".to_string(),
                parameters,
            },
        );
    }

    pub(super) fn tree_reply(&mut self, key: &str, result: Result<serde_json::Value, LinkError>) {
        let (tree, node) = key.split_once('\u{1f}').unwrap_or((key, "#"));
        let Some(state) = self.trees.get_mut(tree) else {
            return;
        };
        state.loading.remove(node);
        let nodes: Vec<TreeNode> = match result {
            Ok(serde_json::Value::Array(items)) => items.iter().filter_map(TreeNode::of).collect(),
            Ok(_) => {
                // An answer that is not a list leaves the node to ask again on the next open, as m-tree-item does.
                return;
            }
            Err(err) => {
                self.set_message(format!("The tree did not load: {err}"), true);
                return;
            }
        };
        if node == "#" {
            // The nodes on the open path come with their children: those start open.
            fn opened(nodes: &[TreeNode], open: &mut BTreeSet<String>) {
                for node in nodes {
                    if let Some(children) = node.children.as_ref().filter(|kids| !kids.is_empty()) {
                        open.insert(node.id.clone());
                        opened(children, open);
                    }
                }
            }
            opened(&nodes, &mut state.open);
            state.roots = nodes;
        } else if let Some(found) = TreeNode::find_mut(&mut state.roots, node) {
            found.folder = !nodes.is_empty();
            found.children = Some(nodes);
            state.open.insert(node.to_string());
        }
    }

    /// Up and Down move through a tree's rows, Home and End to its first and last, PgUp and PgDn a page; Right opens a
    /// node (asking for its children the first time), Left closes it or goes to its parent. Past the first or last row
    /// the keys move the focus on.
    pub(super) fn tree_key(&mut self, press: &KeyPress) -> bool {
        let Some(id) = self
            .focus()
            .filter(|item| item.kind == FocusKind::Tree)
            .map(|item| item.key.clone())
        else {
            return false;
        };
        if !press.is_plain() {
            return false;
        }
        let press = &self.vi_rows(press);
        let Some(state) = self.trees.get(&id) else {
            return false;
        };
        let rows = state.rows();
        let at = state.at.min(rows.len().saturating_sub(1));
        let Some(row) = rows.get(at).cloned() else {
            return false;
        };
        match press.key {
            Key::Up if at > 0 => self.set_tree_at(&id, at - 1),
            Key::Down if at + 1 < rows.len() => self.set_tree_at(&id, at + 1),
            Key::Home => self.set_tree_at(&id, 0),
            Key::End => self.set_tree_at(&id, rows.len() - 1),
            Key::PageUp => self.set_tree_at(&id, at.saturating_sub(TREE_PAGE)),
            Key::PageDown => self.set_tree_at(&id, (at + TREE_PAGE).min(rows.len() - 1)),
            Key::Right => match row.mark {
                TreeMark::Closed => self.open_tree_node(&id, &row.key),
                TreeMark::Open | TreeMark::Loading => {
                    if at + 1 < rows.len() {
                        self.set_tree_at(&id, at + 1);
                    }
                }
                // Classic follows a leaf with Right as Lynx does; Modern leaves that to Enter.
                TreeMark::Leaf if self.scheme == KeyScheme::Classic => self.follow_tree_row(&row),
                TreeMark::Leaf => {}
            },
            Key::Left => {
                if row.mark == TreeMark::Open {
                    if let Some(state) = self.trees.get_mut(&id) {
                        state.open.remove(&row.key);
                    }
                } else if let Some(parent) = rows[..at].iter().rposition(|other| other.depth < row.depth) {
                    self.set_tree_at(&id, parent);
                } else {
                    return false;
                }
            }
            _ => return false,
        }
        true
    }

    /// A tree row's link: followed, or, for one through a transition that changes data, posted with its parameters (as the
    /// browser clients do; a GET of it is refused), after which the screen's data is asked for again.
    fn follow_tree_row(&mut self, row: &TreeRow) {
        if row.post {
            let location = crate::nav::Location::of_url(&row.url);
            self.post_simple(&location.path, location.parameters);
        } else {
            self.follow_url(&row.url);
        }
    }

    /// Focus the tree `id` with its cursor on the row `at`, for a row named to the agent mode. False when there is none.
    pub fn focus_tree_row(&mut self, id: &str, at: usize) -> bool {
        if self.trees.get(id).is_none_or(|state| at >= state.rows().len()) || !self.focus_key(id) {
            return false;
        }
        self.set_tree_at(id, at);
        true
    }

    pub(super) fn set_tree_at(&mut self, id: &str, at: usize) {
        if let Some(state) = self.trees.get_mut(id) {
            state.at = at;
        }
    }

    fn open_tree_node(&mut self, tree: &str, node: &str) {
        let Some(state) = self.trees.get_mut(tree) else {
            return;
        };
        let Some(found) = TreeNode::find_mut(&mut state.roots, node) else {
            return;
        };
        if found.children.is_some() {
            state.open.insert(node.to_string());
            return;
        }
        let name = found.name.clone();
        self.request_tree(tree, node, &name);
    }

    /// Enter on a tree: follow the node's link, or open or close a node without one.
    pub(super) fn tree_enter(&mut self, id: &str) {
        let Some(state) = self.trees.get(id) else {
            return;
        };
        let rows = state.rows();
        let Some(row) = rows.get(state.at.min(rows.len().saturating_sub(1))).cloned() else {
            return;
        };
        if !row.url.is_empty() {
            self.follow_tree_row(&row);
            return;
        }
        match row.mark {
            TreeMark::Closed => self.open_tree_node(id, &row.key),
            TreeMark::Open => {
                if let Some(state) = self.trees.get_mut(id) {
                    state.open.remove(&row.key);
                }
            }
            TreeMark::Leaf | TreeMark::Loading => {}
        }
    }

    // ---- components ----

    /// The url of a component's transition: a name or a relative path goes under the screen's path (its `base`).
    /// A url a component names, under its screen: `../Other?x=1` from `/apps/A/Board` is `/apps/A/Other?x=1`, as the
    /// browser's screen links resolve it. An absolute url is itself.
    fn component_url(base: &str, url: &str) -> String {
        if url.starts_with('/') || url.contains("://") || url.starts_with("mailto:") || base.is_empty() {
            return url.to_string();
        }
        let (path, rest) = url.find(['?', '#']).map_or((url, ""), |at| url.split_at(at));
        let mut names: Vec<&str> = base.split('/').filter(|name| !name.is_empty()).collect();
        for name in path.split('/') {
            match name {
                "" | "." => {}
                ".." => {
                    names.pop();
                }
                _ => names.push(name),
            }
        }
        format!("/{}{rest}", names.join("/"))
    }

    pub(super) fn component_poll_enabled(&self, id: &str) -> bool {
        let Some(info) = self.index.components.get(id) else {
            return false;
        };
        let Some(state) = self.components.get(id) else {
            return false;
        };
        crate::components::find(&info.name)
            .and_then(|component| component.poll_millis(&info.props, state))
            .is_some()
    }

    /// Whether the component's scheduled tick is a wait for typing to stop ([`crate::components::Component::tick_is_wait`]).
    pub(super) fn component_tick_is_wait(&self, id: &str) -> bool {
        let (Some(info), Some(state)) = (self.index.components.get(id), self.components.get(id)) else {
            return false;
        };
        crate::components::find(&info.name).is_some_and(|component| component.tick_is_wait(&info.props, state))
    }

    fn schedule_component(&mut self, id: &str) {
        self.timers.remove(&Timer::Component(id.into()));
        if let (Some(info), Some(state)) = (self.index.components.get(id), self.components.get(id)) {
            if let Some(millis) =
                crate::components::find(&info.name).and_then(|component| component.poll_millis(&info.props, state))
            {
                self.set_timer(
                    Timer::Component(id.into()),
                    Instant::now() + Duration::from_millis(millis.max(500)),
                );
            }
        }
    }

    pub(super) fn request_component(&mut self, id: &str) {
        let Some(info) = self.index.components.get(id).cloned() else {
            return;
        };
        let Some(component) = crate::components::find(&info.name) else {
            return;
        };
        let (rows, pushed) = (self.terminal_rows, self.frames);
        let state = self.components.entry(id.to_string()).or_default();
        state.rows = rows;
        state.pushed = pushed;
        let Some((url, parameters)) = component.source(&info.props, state) else {
            return;
        };
        if state.loading {
            state.reload_pending = true;
            return;
        }
        state.loading = true;
        let base = if info.base.is_empty() {
            self.path().to_string()
        } else {
            info.base
        };
        self.lanes.push(
            Purpose::Component(id.to_string()),
            LinkCall::Json {
                url: Self::component_url(&base, &url),
                method: "get".to_string(),
                parameters,
            },
        );
    }

    pub(super) fn component_reply(&mut self, id: &str, result: Result<serde_json::Value, LinkError>) {
        let Some(state) = self.components.get_mut(id) else {
            return;
        };
        state.loading = false;
        match result {
            Ok(value) => {
                if let Some(component) = self
                    .index
                    .components
                    .get(id)
                    .and_then(|info| crate::components::find(&info.name))
                {
                    let props = &self.index.components[id].props;
                    let before = component.items(props, state);
                    component.receive(props, state, value);
                    crate::components::follow_item(component, &before, props, state);
                } else {
                    state.data = Some(value);
                }
                state.error.clear();
            }
            Err(err) => state.error = err.to_string(),
        }
        let pending = std::mem::take(&mut state.reload_pending);
        if pending {
            self.request_component(id);
        }
        self.schedule_component(id);
    }

    pub(super) fn report_export_reply(&mut self, result: Result<serde_json::Value, LinkError>) {
        use base64::Engine as _;
        let body = match result {
            Ok(value) => {
                let content_type = value["contentType"].as_str().unwrap_or("");
                if !matches!(
                    content_type,
                    "text/csv"
                        | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                        | "application/pdf"
                        | "image/png"
                ) {
                    self.set_message("Report export returned an unsupported content type".into(), true);
                    return;
                }
                match base64::engine::general_purpose::STANDARD.decode(value["contentBase64"].as_str().unwrap_or("")) {
                    Ok(bytes) => RawBody {
                        content_type: content_type.into(),
                        file_name: value["filename"].as_str().unwrap_or("report").into(),
                        bytes,
                    },
                    Err(error) => {
                        self.set_message(format!("Report export could not be decoded: {error}"), true);
                        return;
                    }
                }
            }
            Err(error) => {
                self.set_message(format!("Report export failed: {error}"), true);
                return;
            }
        };
        self.export_reply(Ok(body));
    }

    /// Component `id`'s lines that hold `needle`, for the text search ([`crate::components::Component::text_lines`]).
    pub(super) fn component_text_lines(&self, id: &str, needle: &str) -> Vec<usize> {
        let Some(info) = self.index.components.get(id) else {
            return Vec::new();
        };
        let Some(component) = crate::components::find(&info.name) else {
            return Vec::new();
        };
        match self.components.get(id) {
            Some(state) => component.text_lines(&info.props, state, needle),
            None => component.text_lines(&info.props, &ComponentState::default(), needle),
        }
    }

    pub(super) fn component_text_line(&self, id: &str) -> Option<usize> {
        let info = self.index.components.get(id)?;
        let state = self.components.get(id)?;
        Some(crate::components::find(&info.name)?.text_line(&info.props, state))
    }

    pub(super) fn component_go_to_text(&mut self, id: &str, line: usize, needle: &str) {
        let Some(info) = self.index.components.get(id).cloned() else {
            return;
        };
        let Some(component) = crate::components::find(&info.name) else {
            return;
        };
        let rows = self.terminal_rows;
        let state = self.components.entry(id.to_string()).or_default();
        state.rows = rows;
        component.go_to_text(&info.props, state, line, needle);
    }

    /// Whether pressing Enter in the component `id` writes in its text ([`crate::components::Component::enter_writes`]).
    pub fn enter_writes_in(&self, id: &str) -> bool {
        self.index
            .components
            .get(id)
            .and_then(|info| crate::components::find(&info.name))
            .is_some_and(|component| component.enter_writes())
    }

    /// The focused component's keys come before the screen's: its own moves, then what it asks for.
    pub(super) fn component_key(&mut self, press: &KeyPress) -> bool {
        let Some(id) = self
            .focus()
            .filter(|item| item.kind == FocusKind::Component)
            .map(|item| item.key.clone())
        else {
            return false;
        };
        let Some(info) = self.index.components.get(&id).cloned() else {
            return false;
        };
        let Some(component) = crate::components::find(&info.name) else {
            return false;
        };
        // The optional JSON textarea and structured controls edit the same form value.
        // Rehydrate before a key so returning from a manual edit cannot overwrite it
        // with the component's older snapshot.
        let bound = self
            .component_form_field(
                info.props["form"].as_str().unwrap_or(""),
                info.props["field"].as_str().unwrap_or(""),
            )
            .map(|key| self.buffer(&key).to_string());
        let filters = self
            .component_form_field(
                info.props["form"].as_str().unwrap_or(""),
                info.props["filtersField"].as_str().unwrap_or(""),
            )
            .and_then(|key| serde_json::from_str::<serde_json::Value>(self.buffer(&key)).ok());
        let wide = self.columns >= 180;
        let (rows, pushed) = (self.terminal_rows, self.frames);
        let state = self.components.entry(id.clone()).or_default();
        state.rows = rows;
        state.pushed = pushed;
        if let Some(bound) = bound {
            if info.name == "report-definition-editor" {
                match serde_json::from_str::<serde_json::Value>(&bound) {
                    Ok(document) => state.local["document"] = document,
                    Err(_) => {
                        state.error =
                            "The definition JSON contains an error; correct it before using structured controls".into();
                        return !matches!(press.key, Key::Tab | Key::BackTab | Key::Escape);
                    }
                }
            } else if info.name == "report-query-editor" {
                state.local["query"] = serde_json::Value::String(bound);
                if let Some(filters) = filters {
                    state.local["filters"] = filters;
                }
            }
        }
        let Some(acts) = component.key(&info.props, state, press, wide) else {
            return false;
        };
        self.component_actions(&id, acts);
        true
    }

    pub(super) fn component_tick(&mut self, id: &str) {
        let Some(info) = self.index.components.get(id).cloned() else {
            return;
        };
        let Some(component) = crate::components::find(&info.name) else {
            return;
        };
        let (rows, pushed) = (self.terminal_rows, self.frames);
        let state = self.components.entry(id.to_string()).or_default();
        state.rows = rows;
        state.pushed = pushed;
        let acts = component.tick(&info.props, state);
        self.component_actions(id, acts);
    }

    /// Pasted text for the focused component, when it takes one.
    pub(super) fn component_paste(&mut self, text: &str) -> bool {
        let Some(id) = self
            .focus()
            .filter(|item| item.kind == FocusKind::Component)
            .map(|item| item.key.clone())
        else {
            return false;
        };
        let Some(info) = self.index.components.get(&id).cloned() else {
            return false;
        };
        let Some(component) = crate::components::find(&info.name) else {
            return false;
        };
        let (rows, pushed) = (self.terminal_rows, self.frames);
        let state = self.components.entry(id.clone()).or_default();
        state.rows = rows;
        state.pushed = pushed;
        let Some(acts) = component.paste(&info.props, state, text) else {
            return false;
        };
        self.component_actions(&id, acts);
        true
    }

    fn component_actions(&mut self, id: &str, acts: Vec<Act>) {
        let Some(info) = self.index.components.get(id).cloned() else {
            return;
        };
        let base = if info.base.is_empty() {
            self.path().to_string()
        } else {
            info.base
        };
        for act in acts {
            match act {
                Act::Reload => self.request_component(id),
                Act::ReloadScreen => self.refresh(),
                Act::DownloadReport(url) => {
                    let location = Location::of_url(&Self::component_url(&base, &url));
                    self.lanes.push(
                        Purpose::ReportExport,
                        LinkCall::Json {
                            url: location.path,
                            method: "get".into(),
                            parameters: location.parameters,
                        },
                    );
                }
                Act::Read(url) => {
                    let location = Location::of_url(&Self::component_url(&base, &url));
                    self.components.entry(id.to_string()).or_default().loading = true;
                    self.lanes.push(
                        Purpose::Component(id.to_string()),
                        LinkCall::Json {
                            url: location.path,
                            method: "get".into(),
                            parameters: location.parameters,
                        },
                    );
                }
                Act::SetFormField { form, field, value } => {
                    let key = self.component_form_field(&form, &field);
                    if let Some(key) = key {
                        self.set_buffer(&key, value);
                    } else {
                        self.set_message(format!("The form field {form}.{field} is unavailable"), true);
                    }
                }
                Act::Post { url, fields } => self.post_simple(&Self::component_url(&base, &url), fields),
                Act::Call { url, parameters } => {
                    self.components.entry(id.to_string()).or_default().loading = true;
                    self.lanes.push(
                        Purpose::Component(id.to_string()),
                        LinkCall::Json {
                            url: Self::component_url(&base, &url),
                            method: "post".into(),
                            parameters,
                        },
                    );
                }
                Act::Follow(url) => self.follow_url(&Self::component_url(&base, &url)),
                Act::Message(text) => self.set_message(text, false),
                Act::Copy(text) => self.copy_text(text),
                Act::Frame(frame) => {
                    if self.frames {
                        self.frames_out.push(frame);
                    }
                }
            }
        }
        self.schedule_component(id);
    }

    // ---- the push channel's frames ----

    /// Whether the loop sends the components' frames ([`crate::link::Pushes::takes_frames`]): then a component that
    /// wants a topic joins it and is given its frames, and polls only as a fallback.
    pub fn set_frames(&mut self, on: bool) {
        self.frames = on;
        for state in self.components.values_mut() {
            state.pushed = on;
        }
        if !on {
            self.joined.clear();
            self.frames_out.clear();
        }
        self.watch_channel(on);
    }

    /// The frames to send now, in order: the joins of the topics the components on screen want and the session has
    /// not joined (or joined with another frame, as a sheet opened again with a new client: its old leave first), the
    /// frames the components asked to send, the leaves of the topics no component wants any more, and which parts of the
    /// screen are watched, when that is new. Empty while the loop sends no frames.
    pub fn take_frames(&mut self) -> Vec<serde_json::Value> {
        if !self.frames {
            return Vec::new();
        }
        let mut wanted: BTreeMap<String, Joined> = BTreeMap::new();
        for (id, info) in &self.index.components {
            let (Some(component), Some(state)) = (crate::components::find(&info.name), self.components.get(id)) else {
                continue;
            };
            for topic in component.topics(&info.props, state) {
                let joined = Joined {
                    id: id.clone(),
                    join: topic.join,
                    leave: topic.leave,
                };
                wanted.insert(topic.name, joined);
            }
        }
        let mut out = Vec::new();
        for (name, want) in &wanted {
            let had = self.joined.get(name);
            if had.is_some_and(|had| had.id == want.id && had.join == want.join) {
                continue;
            }
            if let Some(had) = had {
                out.push(had.leave.clone());
            }
            out.push(want.join.clone());
            self.joined.insert(name.clone(), want.clone());
        }
        out.append(&mut self.frames_out);
        let gone: Vec<String> = self
            .joined
            .keys()
            .filter(|name| !wanted.contains_key(*name))
            .cloned()
            .collect();
        for name in gone {
            if let Some(had) = self.joined.remove(&name) {
                out.push(had.leave);
            }
        }
        // the parts first: a form is shared by one who shows it
        out.extend(self.watch_say());
        self.together_step(Instant::now());
        out.append(&mut self.frames_out);
        out
    }

    /// A frame pushed on a topic: given to the component that joined it, whose answer is acted on. A frame of a topic
    /// no component holds now (one left a moment ago) is dropped.
    pub(super) fn component_push(&mut self, push: &crate::link::Push) {
        let Some(id) = self.joined.get(&push.topic).map(|joined| joined.id.clone()) else {
            return;
        };
        let Some(info) = self.index.components.get(&id).cloned() else {
            return;
        };
        let Some(component) = crate::components::find(&info.name) else {
            return;
        };
        let (rows, pushed) = (self.terminal_rows, self.frames);
        let state = self.components.entry(id.clone()).or_default();
        state.rows = rows;
        state.pushed = pushed;
        let acts = component.push(&info.props, state, &push.message);
        self.component_actions(&id, acts);
    }

    /// The form a component's `form` prop names: what Ctrl+S submits while a form-bound component (a `code` editor) has
    /// the focus.
    pub(super) fn component_form(&self, id: &str) -> Option<String> {
        let name = self.index.components.get(id)?.props["form"].as_str()?;
        self.index
            .forms
            .values()
            .find(|form| form.name == name)
            .map(|form| form.id.clone())
    }

    fn component_form_field(&self, form: &str, field: &str) -> Option<String> {
        self.index
            .fields
            .values()
            .find(|item| {
                item.name == field
                    && item
                        .form
                        .as_ref()
                        .and_then(|id| self.index.forms.get(id))
                        .is_some_and(|item| item.name == form)
            })
            .map(|item| item.id.clone())
    }

    /// The form field that a component writes its text to: a code editor's.
    pub(super) fn editor_field(&self, info: &ComponentInfo) -> Option<String> {
        let prop = |name: &str| info.props[name].as_str().unwrap_or("");
        (info.name == "code")
            .then(|| self.component_form_field(prop("form"), prop("field")))
            .flatten()
    }

    /// The code editors bound to a form field show what the field holds ([`crate::components::code::follow`]): after a
    /// reload, whose edits stay in the fields, and after an answer that keeps, takes or gives up a field's text.
    pub(super) fn follow_editors(&mut self) {
        // after a save the fields have the text from before it until the screen comes again, which its parents may do first, or
        // until the body of the container they are in does
        let is_level_coming = self.lanes.busy(&Purpose::Level);
        for (id, info) in &self.index.components {
            let Some(key) = self.editor_field(info) else {
                continue;
            };
            let edited = self.edits.is_dirty(&key).then(|| self.edits.get(&key));
            let text = info.props["text"].as_str().unwrap_or("");
            let is_around = |body: &str| id.strip_prefix(body).is_some_and(|rest| rest.starts_with('/'));
            let mut dynamic = self.index.dynamic.iter();
            let is_coming = is_level_coming
                || (self.bodies_before && dynamic.any(|(body, info)| !info.dialog && is_around(body)))
                || self
                    .lanes
                    .any_waiting(|purpose| matches!(purpose, Purpose::Fragment(body) if is_around(body)));
            // a field that came without the editor's text, or was saved while the screen stayed, says nothing of the props'
            if edited.is_none() && (is_coming || self.edits.get(&key) != text.replace("\r\n", "\n")) {
                continue;
            }
            if let Some(state) = self.components.get_mut(id) {
                crate::components::code::follow(&info.props, state, edited);
            } else if edited.is_some() {
                let mut state = ComponentState::default();
                crate::components::code::follow(&info.props, &mut state, edited);
                self.components.insert(id.clone(), state);
            }
        }
    }

    // ---- a wizard ----

    /// Next: the step's form is saved first, changed or not, and the next step follows its answer, so the step's
    /// validation always runs; a step with no form goes to the next step at once (`m-subscreens-wizard`'s `next`).
    pub(super) fn wizard_next(&mut self) {
        let Some(wizard) = self.index.wizard.clone() else {
            return;
        };
        let form = self.first_dirty_form().or_else(|| self.wizard_step_form(&wizard.id));
        let Some(next) = wizard.steps.get(wizard.active + 1).map(|step| step.url.clone()) else {
            // The last step: its finish is its form's submit.
            if let Some(form) = form {
                self.submit_form(&form, None);
            }
            return;
        };
        // a step that is not a link (disabled) goes nowhere
        if next.is_empty() {
            return;
        }
        match form {
            Some(form) => self.submit_form(&form, Some(Then::Navigate(next))),
            None => self.navigate(&next, true),
        }
    }

    /// The step's form, as the browser's `stepForm`: the first form in document order inside the wizard (its own
    /// children, then the levels below it) that is not a list's row form, a row action's form or in a dialog, and posts
    /// somewhere.
    fn wizard_step_form(&self, wizard_id: &str) -> Option<String> {
        fn first_form(nodes: &[Node]) -> Option<&str> {
            nodes.iter().find_map(|node| match node {
                Node::Dialog { .. } | Node::DynamicDialog { .. } | Node::FormList { .. } => None,
                Node::Form {
                    id,
                    list,
                    transition_url,
                    ..
                } if list.is_empty() && !transition_url.is_empty() => Some(id.as_str()),
                other => first_form(other.children()),
            })
        }
        fn wizard_body<'a>(nodes: &'a [Node], wizard_id: &str) -> Option<&'a [Node]> {
            nodes.iter().find_map(|node| match node {
                Node::Subscreen { id, c, .. } if id == wizard_id => Some(c.as_slice()),
                other => wizard_body(other.children(), wizard_id),
            })
        }
        let mut inside = false;
        for model in self.nav().models() {
            let nodes = if inside {
                Some(model.c.as_slice())
            } else {
                wizard_body(&model.c, wizard_id)
            };
            if let Some(nodes) = nodes {
                inside = true;
                if let Some(id) = first_form(nodes).filter(|id| self.index.forms.contains_key(*id)) {
                    return Some(id.to_string());
                }
            }
        }
        None
    }

    // ---- the row editor ----

    /// `e` or Enter on a row with fields: the row's fields in a dialog, saved with Enter (Ctrl+S where Enter breaks a
    /// line) as the row's form, or as the list's multi form with every row. In a list that posts nowhere, the row's
    /// click-to-edit values, each saved by its own editor.
    pub(super) fn edit_row(&mut self) {
        let Some(list) = self.target_list() else {
            return;
        };
        let row = self.row_at(&list);
        if !self.index.rows.contains_key(&(list.clone(), row)) {
            self.set_message("This row has nothing to edit.".to_string(), false);
            return;
        }
        self.overlays.push(Overlay::Row(list, row));
        self.rebuild_focus();
        self.focus_first_in_scope();
    }

    // ---- click to edit ----

    pub(super) fn open_editor(&mut self, field: &str) {
        let Some(Widget::Editable {
            text, value, options, ..
        }) = self.field_widget(field).cloned()
        else {
            return;
        };
        let current = value.unwrap_or(text);
        let at = options.iter().position(|choice| choice.value == current).unwrap_or(0);
        self.overlays.push(Overlay::Editor(Editor {
            field: field.to_string(),
            cursor: current.chars().count(),
            text: current,
            at,
        }));
    }

    /// Typing edits the value (Up and Down choose for a select); Enter posts it to the value's transition.
    pub(super) fn editor_key(&mut self, mut editor: Editor, press: &KeyPress) {
        self.overlays.pop();
        let Some(Widget::Editable {
            url,
            parameters,
            parameter_name,
            widget_type,
            options,
            ..
        }) = self.field_widget(&editor.field).cloned()
        else {
            return;
        };
        let multiline = widget_type == "textarea";
        match &press.key {
            Key::Escape | Key::F(12) => return,
            Key::Up | Key::Down if !options.is_empty() => {
                let last = options.len() - 1;
                editor.at = if press.key == Key::Up {
                    editor.at.saturating_sub(1)
                } else {
                    (editor.at + 1).min(last)
                };
                editor.text = options[editor.at].value.clone();
            }
            Key::Enter if !multiline || press.alt => {
                let mut fields = parameters;
                fields.insert(
                    if parameter_name.is_empty() {
                        "value".to_string()
                    } else {
                        parameter_name
                    },
                    editor.text.clone(),
                );
                self.post_simple(&url, fields);
                return;
            }
            _ if press.ctrl && press.key == Key::Char('s') => {
                let mut fields = parameters;
                fields.insert(
                    if parameter_name.is_empty() {
                        "value".to_string()
                    } else {
                        parameter_name
                    },
                    editor.text.clone(),
                );
                self.post_simple(&url, fields);
                return;
            }
            _ if options.is_empty() => {
                let limits = Limits {
                    multiline,
                    ..Limits::default()
                };
                edit::apply(&mut editor.text, &mut editor.cursor, press, &limits);
            }
            _ => {}
        }
        self.overlays.push(Overlay::Editor(editor));
    }
}
