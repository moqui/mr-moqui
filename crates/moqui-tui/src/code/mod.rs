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

//! The Agent Code views of the TUI and the CLI (plan 14 §1.2, phase C4). Each view is a pure function of the canonical
//! reducer state (`moqui_client::code::Shell::to_json` and `ThreadView::to_json`), the same JSON the shared vectors in
//! `tests/fixtures/agent-code/reducer/` compare. The web twins are the Threads, Board and Thread views of
//! `Workbench.qvue`. A view never invents state the server did not send.
//!
//! Transport state shows in one place: the header line ([`header`]). It is never a thread row (plan 14 §5).

use std::collections::BTreeMap;

use serde_json::Value;

use crate::layout::{display_width, truncate_width};

/// The name a thread with no project is grouped under on the board.
pub const NO_PROJECT: &str = "(no project)";

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn status(state: &Value) -> &str {
    text(state, "status").unwrap_or("empty")
}

/// One line cut to `width` display columns.
fn fit(line: &str, width: usize) -> String {
    if display_width(line) <= width {
        line.to_string()
    } else {
        truncate_width(line, width)
    }
}

/// The header line: the view name and the one connection pill.
#[must_use]
pub fn header(view: &str, state: &Value, width: usize) -> String {
    let pill = match status(state) {
        "live" => "[live]",
        "resync" => "[resyncing]",
        "ended" => "[ended]",
        _ => "[connecting]",
    };
    let gap = width.saturating_sub(display_width(view) + display_width(pill)).max(1);
    fit(&format!("{view}{}{pill}", " ".repeat(gap)), width)
}

/// The threads of a shell state in display order: the newest update first, then by id.
#[must_use]
pub fn threads(state: &Value) -> Vec<&Value> {
    let mut rows: Vec<&Value> = state
        .get("threads")
        .and_then(Value::as_object)
        .map(|threads| threads.values().collect())
        .unwrap_or_default();
    rows.sort_by(|a, b| {
        let at = |v: &Value| {
            text(v, "updatedAt")
                .or_else(|| text(v, "createdAt"))
                .unwrap_or("")
                .to_string()
        };
        at(b).cmp(&at(a)).then_with(|| text(a, "id").cmp(&text(b, "id")))
    });
    rows
}

fn title(thread: &Value) -> &str {
    text(thread, "title").unwrap_or("(untitled)")
}

fn thread_state(thread: &Value) -> &str {
    text(thread, "runStatus")
        .or_else(|| text(thread, "status"))
        .unwrap_or("idle")
}

/// The thread list view (the sidebar twin).
#[must_use]
pub fn thread_list(state: &Value, width: usize) -> Vec<String> {
    let mut lines = vec![header("Threads", state, width)];
    match status(state) {
        "live" => {}
        "resync" => {
            lines.push(fit("Reloading the thread list.", width));
            return lines;
        }
        _ => {
            lines.push(fit("Loading.", width));
            return lines;
        }
    }
    let rows = threads(state);
    if rows.is_empty() {
        lines.push(fit("No threads.", width));
    }
    for thread in rows {
        lines.push(fit(&format!("  {}  {}", title(thread), thread_state(thread)), width));
    }
    lines
}

/// The board groups: projects by name, then the threads with no project (`None`); each group in the view order. The
/// web twin is `AgentCodeSync.boardGroups`; `tests/fixtures/agent-code/views/board-groups.json` checks both.
#[must_use]
pub fn groups(state: &Value) -> Vec<(Option<String>, Vec<&Value>)> {
    let mut groups: BTreeMap<(bool, String), Vec<&Value>> = BTreeMap::new();
    for thread in threads(state) {
        let project = text(thread, "projectId");
        groups
            .entry((project.is_none(), project.unwrap_or("").to_string()))
            .or_default()
            .push(thread);
    }
    groups
        .into_iter()
        .map(|((none, project), cards)| ((!none).then_some(project), cards))
        .collect()
}

/// The board view: one card per thread, in [`groups`].
#[must_use]
pub fn board(state: &Value, width: usize) -> Vec<String> {
    let mut lines = vec![header("Board", state, width)];
    if status(state) != "live" {
        lines.push(fit("Loading.", width));
        return lines;
    }
    let groups = groups(state);
    if groups.is_empty() {
        lines.push(fit("No work.", width));
    }
    for (project, cards) in groups {
        let project = project.as_deref().unwrap_or(NO_PROJECT);
        lines.push(fit(&format!("{project} ({})", cards.len()), width));
        for card in cards {
            let mut line = format!("  [{}] {}", thread_state(card), title(card));
            if let Some(root) = text(card, "workRootId") {
                line.push_str(&format!("  root {root}"));
            }
            lines.push(fit(&line, width));
        }
    }
    lines
}

/// The thread view: the messages in order, a rolled-back message marked, then the pending approvals.
#[must_use]
pub fn thread(view: &Value, width: usize) -> Vec<String> {
    let snapshot = view.get("snapshot").filter(|s| !s.is_null());
    let name = snapshot.and_then(|s| s.get("thread")).map_or("Thread", title);
    let mut lines = vec![header(name, view, width)];
    match (status(view), snapshot) {
        ("ended", _) => {
            lines.push(fit("This thread ended or was removed.", width));
            return lines;
        }
        ("live", Some(_)) => {}
        _ => {
            lines.push(fit("Loading.", width));
            return lines;
        }
    }
    let snapshot = snapshot.unwrap_or(&Value::Null);
    let messages = snapshot.get("messages").and_then(Value::as_array);
    for message in messages.into_iter().flatten() {
        let role = text(message, "role").unwrap_or("?");
        let mark = if message.get("rolledBack").and_then(Value::as_bool) == Some(true) {
            " (rolled back)"
        } else {
            ""
        };
        lines.push(fit(&format!("{role}{mark}:"), width));
        for part in message.get("parts").and_then(Value::as_array).into_iter().flatten() {
            let body = match text(part, "kind") {
                Some("tool") => format!("[tool {}]", text(part, "toolCallId").unwrap_or("?")),
                Some("reasoning") => format!("[thinking] {}", text(part, "text").unwrap_or("")),
                _ => text(part, "text").unwrap_or("").to_string(),
            };
            for row in body.lines() {
                lines.push(fit(&format!("  {row}"), width));
            }
        }
    }
    let pending = snapshot
        .get("approvals")
        .and_then(Value::as_array)
        .map_or(0, |a| a.iter().filter(|x| text(x, "status") != Some("decided")).count());
    if pending > 0 {
        lines.push(fit(&format!("{pending} approval(s) wait for you."), width));
    }
    lines
}

/// The CLI thread table (`moqui code threads`): tab-separated id, project, state and title, one thread per line, in
/// the view order. An empty or resyncing state prints nothing.
#[must_use]
pub fn cli_threads(state: &Value) -> String {
    if status(state) != "live" {
        return String::new();
    }
    let clean = |s: &str| s.replace(['\t', '\n'], " ");
    threads(state)
        .into_iter()
        .map(|t| {
            format!(
                "{}\t{}\t{}\t{}\n",
                clean(text(t, "id").unwrap_or("")),
                clean(text(t, "projectId").unwrap_or("-")),
                clean(thread_state(t)),
                clean(title(t)),
            )
        })
        .collect()
}

/// Pure renderer for the Smithy landing queue panel (plan 14 C6, D5).
#[must_use]
pub fn landing_panel(landings: &[Value], width: usize) -> Vec<String> {
    let mut lines = vec![fit("Landing Queue (Smithy)", width)];
    if landings.is_empty() {
        lines.push(fit("  No landing requests.", width));
        return lines;
    }
    for row in landings {
        let id = text(row, "landingId").unwrap_or("?");
        let st = text(row, "status").unwrap_or("unknown");
        let attempt = row.get("attempt").and_then(Value::as_i64).unwrap_or(0);
        let commit = text(row, "candidateCommit").unwrap_or("-");
        let short_commit = if commit.len() > 8 { &commit[..8] } else { commit };
        lines.push(fit(&format!("  {id}  [{st}]  att={attempt}  {short_commit}"), width));
    }
    lines
}

/// Pure renderer for linked Smithy merge requests on a thread (plan 08 §8, D5).
#[must_use]
pub fn mr_links_panel(links: &[Value], width: usize) -> Vec<String> {
    let mut lines = vec![fit("Linked Merge Requests", width)];
    if links.is_empty() {
        lines.push(fit("  No linked merge requests.", width));
        return lines;
    }
    for link in links {
        let key = text(link, "displayKey").unwrap_or("?");
        let host = text(link, "hostKind").unwrap_or("smithy");
        let state = text(link, "state").unwrap_or("open");
        let watched = if link.get("watch").is_some_and(|w| !w.is_null()) {
            " [watching]"
        } else {
            ""
        };
        lines.push(fit(&format!("  {key} ({host}) {state}{watched}"), width));
    }
    lines
}

/// Pure renderer for Kubernetes cluster nodes, heavy slots, general-purpose GPUs (D100), and kill switches (C6).
#[must_use]
pub fn cluster_panel(nodes: &[Value], switches: &[Value], width: usize) -> Vec<String> {
    let mut lines = vec![fit("Cluster & Operations", width)];
    if nodes.is_empty() {
        lines.push(fit("  No cluster nodes reported.", width));
    } else {
        for n in nodes {
            let name = text(n, "name").unwrap_or("?");
            let ready = if n.get("ready").and_then(Value::as_bool) == Some(true) {
                "Ready"
            } else {
                "NotReady"
            };
            let heavy = text(n, "heavy").unwrap_or("0");
            let gpus = n.get("gpus").and_then(Value::as_u64).unwrap_or(0);
            lines.push(fit(&format!("  {name}  {ready}  heavy={heavy}  gpu={gpus}"), width));
        }
    }
    if switches.is_empty() {
        lines.push(fit("  Kill switches: none active", width));
    } else {
        for sw in switches {
            let scope = text(sw, "scope").unwrap_or("?");
            let id = text(sw, "scopeId").unwrap_or("*");
            let reason = text(sw, "reason").unwrap_or("");
            lines.push(fit(&format!("  SWITCH {scope}:{id} ({reason})"), width));
        }
    }
    lines
}

#[cfg(test)]
mod tests;
