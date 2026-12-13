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

//! Assist settings in the terminal (F10 › Settings in the pane): what the user turns off for agents, the lists of
//! `GET settings` (docs/ai/Assist.md) as an overlay with a filter and Space to toggle a row, which posts `POST settings`.
//! The browser's Settings dialog is `m-assist-settings` in `js/WebrootAssist.js`.

use std::collections::BTreeMap;

use serde_json::Value;

/// The lists, in tab order: General, then what `POST settings` takes (`kind`).
pub const TABS: [Tab; 4] = [
    Tab {
        key: "general",
        title: "General",
        kind: "",
    },
    Tab {
        key: "tools",
        title: "Tools",
        kind: "tool",
    },
    Tab {
        key: "permissions",
        title: "Permissions",
        kind: "permission",
    },
    Tab {
        key: "authorizations",
        title: "Authorizations",
        kind: "authz",
    },
];

/// A list of the overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tab {
    /// Its list in the `GET settings` answer.
    pub key: &'static str,
    pub title: &'static str,
    /// The `kind` of `POST settings`; empty for General.
    pub kind: &'static str,
}

/// The General row of the memory gate.
pub const MEMORY: &str = "memory";
/// The General row of the user's name for Assist (docs/ai/Assist.md "The assistant's name"), edited with Enter.
pub const NAME: &str = "name";
/// The General row of the user's Turns allowed (docs/ai/Assist.md "Settings"), edited with Enter.
pub const TURNS: &str = "turns";

/// One row: what it is, whether it is on, and why it cannot change when it cannot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub on: bool,
    /// Read-only: `AgentUse`, a deny, a line of General that only says something.
    pub locked: bool,
    pub why: String,
}

/// The overlay's state: the lists as the server answered them, the tab, the filter of each list, the row at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub agent_id: String,
    pub lists: [Vec<Row>; 4],
    pub tab: usize,
    pub filters: [String; 4],
    pub at: usize,
    pub loading: bool,
    /// The user's name for Assist (empty: none) and the name without one, from `general.name`; `None` from a server
    /// without it.
    pub name: Option<(String, String)>,
    /// The user's Turns allowed (`None`: the agent's) and the agent's own, from `general.turns`; `None` from a server
    /// without it.
    pub turns: Option<(Option<u64>, u64)>,
}

fn text(value: &Value, name: &str) -> String {
    value.get(name).and_then(Value::as_str).unwrap_or("").to_string()
}

fn groups(row: &Value) -> String {
    row.get("groups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|group| {
            let description = text(group, "description");
            if description.is_empty() {
                text(group, "userGroupId")
            } else {
                description
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

impl Settings {
    /// A new overlay on the Tools list, waiting for `GET settings`.
    pub fn loading() -> Self {
        Self {
            tab: 1,
            loading: true,
            ..Self::default()
        }
    }

    /// Take the lists of a `GET settings` or `POST settings` answer, keeping the tab, the filters and the row.
    pub fn take(&mut self, value: &Value) {
        self.loading = false;
        self.agent_id = text(value, "agentId");
        let rows = |key: &str| -> Vec<&Value> {
            value
                .get(key)
                .and_then(Value::as_array)
                .map(|list| list.iter().collect())
                .unwrap_or_default()
        };
        let general = value.get("general").cloned().unwrap_or_default();
        let memory = general
            .get("memory")
            .and_then(|memory| memory.get("preference"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let surfaces: Vec<String> = general
            .get("surfaces")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        self.name = general.get("name").map(|name| {
            let default = Some(text(name, "default"))
                .filter(|default| !default.is_empty())
                .unwrap_or_else(|| "Assist".to_string());
            (text(name, "value"), default)
        });
        self.turns = general.get("turns").map(|turns| {
            let value = turns.get("value").and_then(Value::as_u64).filter(|value| *value > 0);
            (value, turns.get("default").and_then(Value::as_u64).unwrap_or(0))
        });
        self.lists[0] = Vec::new();
        if let Some((value, default)) = &self.name {
            self.lists[0].push(Row {
                id: NAME.to_string(),
                label: if value.is_empty() {
                    format!("Name: {default} (the default)")
                } else {
                    format!("Name: {value}")
                },
                detail: "what you call your assistant; its replies use it from the next conversation".to_string(),
                on: true,
                ..Row::default()
            });
        }
        if let Some((value, default)) = self.turns {
            self.lists[0].push(Row {
                id: TURNS.to_string(),
                label: match value {
                    Some(value) => format!("Turns allowed: {value}"),
                    None => format!("Turns allowed: {default} (the default)"),
                },
                detail: "the steps a request may take before Assist asks whether to go on".to_string(),
                on: true,
                ..Row::default()
            });
        }
        self.lists[0].extend([
            Row {
                id: MEMORY.to_string(),
                label: format!("{} may remember what I ask", self.shown_name()),
                detail: "what it remembers is still used when this is off".to_string(),
                on: memory,
                ..Row::default()
            },
            Row {
                id: "surfaces".to_string(),
                label: format!("Applies to: {}", surfaces.join(", ")),
                detail: "MCP, A2A and chat agents keep your full access".to_string(),
                on: true,
                locked: true,
                ..Row::default()
            },
        ]);
        self.lists[1] = rows("tools")
            .into_iter()
            .map(|tool| Row {
                id: text(tool, "name"),
                label: text(tool, "name"),
                detail: [
                    text(tool, "kind"),
                    text(tool, "classification"),
                    text(tool, "description"),
                ]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
                on: tool.get("on").and_then(Value::as_bool).unwrap_or(true),
                locked: tool.get("locked").and_then(Value::as_bool).unwrap_or(false),
                why: text(tool, "why"),
            })
            .collect();
        self.lists[2] = rows("permissions")
            .into_iter()
            .map(|permission| {
                let groups = groups(permission);
                Row {
                    id: text(permission, "id"),
                    label: text(permission, "id"),
                    detail: [
                        text(permission, "description"),
                        if groups.is_empty() {
                            String::new()
                        } else {
                            format!("from {groups}")
                        },
                    ]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · "),
                    on: permission.get("on").and_then(Value::as_bool).unwrap_or(true),
                    locked: permission.get("locked").and_then(Value::as_bool).unwrap_or(false),
                    why: text(permission, "why"),
                }
            })
            .collect();
        self.lists[3] = rows("authorizations")
            .into_iter()
            .map(|authz| {
                let id = text(authz, "artifactGroupId");
                let description = text(authz, "description");
                let members = authz.get("members").and_then(Value::as_array).map_or(0, Vec::len);
                let groups = groups(authz);
                Row {
                    label: if description.is_empty() {
                        id.clone()
                    } else {
                        description
                    },
                    detail: [
                        id.clone(),
                        format!("{members} member{}", if members == 1 { "" } else { "s" }),
                        if groups.is_empty() {
                            String::new()
                        } else {
                            format!("from {groups}")
                        },
                    ]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · "),
                    id,
                    on: authz.get("on").and_then(Value::as_bool).unwrap_or(true),
                    locked: authz.get("deny").and_then(Value::as_bool).unwrap_or(false),
                    why: text(authz, "why"),
                }
            })
            .collect();
        self.at = self.at.min(self.shown().len().saturating_sub(1));
    }

    pub fn tab(&self) -> Tab {
        TABS[self.tab.min(TABS.len() - 1)]
    }

    pub fn filter(&self) -> &str {
        &self.filters[self.tab]
    }

    /// The rows of the tab that have every word of its filter.
    pub fn shown(&self) -> Vec<&Row> {
        let words: Vec<String> = self.filter().split_whitespace().map(str::to_lowercase).collect();
        self.lists[self.tab]
            .iter()
            .filter(|row| {
                let hay = format!("{} {} {}", row.id, row.label, row.detail).to_lowercase();
                words.iter().all(|word| hay.contains(word))
            })
            .collect()
    }

    /// How many of the shown rows are on, and off.
    pub fn counts(&self) -> (usize, usize) {
        let shown = self.shown();
        let on = shown.iter().filter(|row| row.on).count();
        (on, shown.len() - on)
    }

    /// Go to the next tab (or the one before), at its first row.
    pub fn next_tab(&mut self, forward: bool) {
        let len = TABS.len();
        self.tab = if forward {
            (self.tab + 1) % len
        } else {
            (self.tab + len - 1) % len
        };
        self.at = 0;
    }

    pub fn move_by(&mut self, delta: isize) {
        let last = self.shown().len().saturating_sub(1);
        self.at = self.at.saturating_add_signed(delta).min(last);
    }

    /// Type into the tab's filter (`None` takes the last character away).
    pub fn type_filter(&mut self, ch: Option<char>) {
        match ch {
            Some(ch) => self.filters[self.tab].push(ch),
            None => {
                self.filters[self.tab].pop();
            }
        }
        self.at = 0;
    }

    /// The name the user knows Assist by: theirs, else the default.
    pub fn shown_name(&self) -> String {
        match &self.name {
            Some((value, _)) if !value.is_empty() => value.clone(),
            Some((_, default)) => default.clone(),
            None => "Assist".to_string(),
        }
    }

    /// The user's Turns allowed (empty: the agent's) when the row at is General's turns row: what Enter edits.
    pub fn turns_at(&self) -> Option<String> {
        let at_turns = self.tab().kind.is_empty() && self.shown().get(self.at).is_some_and(|row| row.id == TURNS);
        at_turns.then(|| {
            self.turns
                .and_then(|(value, _)| value)
                .map(|value| value.to_string())
                .unwrap_or_default()
        })
    }

    /// The user's name for Assist when the row at is General's name row: what Enter edits.
    pub fn name_at(&self) -> Option<String> {
        let at_name = self.tab().kind.is_empty() && self.shown().get(self.at).is_some_and(|row| row.id == NAME);
        at_name.then(|| self.name.as_ref().map(|(value, _)| value.clone()).unwrap_or_default())
    }

    /// Space: the row at turned the other way at once, and the call that says so to the server: `POST settings`
    /// (`kind`, `id`, `on`, `agentId`), or for General's memory row `POST memory` (op `setting`). None for a row that
    /// cannot change.
    pub fn toggle(&mut self) -> Option<(&'static str, BTreeMap<String, String>)> {
        let id = self
            .shown()
            .get(self.at)
            .filter(|row| !row.locked && !(self.tab().kind.is_empty() && (row.id == NAME || row.id == TURNS)))
            .map(|row| row.id.clone())?;
        let tab = self.tab();
        let row = self.lists[self.tab].iter_mut().find(|row| row.id == id)?;
        row.on = !row.on;
        let on = row.on.to_string();
        if tab.kind.is_empty() {
            return (id == MEMORY).then(|| {
                (
                    "memory",
                    BTreeMap::from([
                        ("op".to_string(), "setting".to_string()),
                        ("scope".to_string(), "always".to_string()),
                        ("create".to_string(), on),
                    ]),
                )
            });
        }
        let mut params = BTreeMap::from([
            ("kind".to_string(), tab.kind.to_string()),
            ("id".to_string(), id),
            ("on".to_string(), on),
            ("surface".to_string(), "tui".to_string()),
        ]);
        if !self.agent_id.is_empty() {
            params.insert("agentId".to_string(), self.agent_id.clone());
        }
        Some(("settings", params))
    }
}
