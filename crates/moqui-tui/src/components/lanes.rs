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

//! `lanes`: a list's rows as steps in their order, each with the lane it is in and the steps it leads to (`view-lanes`): a
//! process story by actor, a flow map, a routing by work center, a status flow. `m` moves the highlighted step to another lane
//! and place through the `move` transition.
//!
//! Props: `rows` (`[{id, title, lane, badge, f0…, keys: {name: value}, next: [{id, label, style}], divider, _open}]`, the
//! list's page in its order; a row with `divider` is a line across the lanes and no step), `lanes` (`[{value, label}]`, in
//! order), `fields` (the row values shown under the title), `open` (a url with `{name}` of a row's values), `move` (the
//! transition a move posts to; empty when steps do not move), `moveFields` (what each move posts besides the row's `keys`),
//! `moveLane` (the name the lane is posted as) and `moveAfter` (the name the key of the row before is posted as).

use std::collections::BTreeMap;

use serde_json::Value;

use super::{fit, list, prop, text_of, Act, Component, ComponentState, Line, Span};
use crate::keys::{Key, KeyPress};
use crate::theme::Role;

pub struct Lanes;

/// A row of the props: a step with its number, or a divider with its text.
struct Row<'a> {
    id: String,
    title: String,
    lane: usize,
    number: usize,
    divider: String,
    value: &'a Value,
}

struct Read<'a> {
    /// The lanes' values and labels; none for a list with no lanes.
    lanes: Vec<(String, String)>,
    rows: Vec<Row<'a>>,
}

/// Where a step picked up goes: the lane, and the place among the rows it is put before (their number: at the end).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Lift {
    lane: usize,
    at: usize,
}

fn lift_of(state: &ComponentState) -> Option<Lift> {
    let number = |name: &str| {
        state
            .local
            .get(name)
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
    };
    Some(Lift {
        lane: number("lane")?,
        at: number("place")?,
    })
}

fn set_lift(state: &mut ComponentState, lift: Option<Lift>) {
    state.local = lift.map_or(
        Value::Null,
        |lift| serde_json::json!({"lane": lift.lane, "place": lift.at}),
    );
}

fn read<'a>(props: &'a Value, state: &'a ComponentState) -> Read<'a> {
    let lanes: Vec<(String, String)> = list(props, state, "lanes")
        .into_iter()
        .map(|lane| {
            let value = text_of(lane.get("value"));
            let label = text_of(lane.get("label"));
            (value.clone(), if label.is_empty() { value } else { label })
        })
        .collect();
    let mut number = 0;
    let rows = list(props, state, "rows")
        .into_iter()
        .map(|row| {
            let divider = text_of(row.get("divider"));
            if divider.is_empty() {
                number += 1;
            }
            let lane = text_of(row.get("lane"));
            Row {
                id: text_of(row.get("id")),
                title: text_of(row.get("title")),
                lane: lanes.iter().position(|(value, _)| *value == lane).unwrap_or(0),
                number,
                divider,
                value: row,
            }
        })
        .collect();
    Read { lanes, rows }
}

impl Read<'_> {
    /// The highlighted step: the one at the state's place, else the first step after it, else the last before it.
    fn current(&self, at: usize) -> Option<usize> {
        let step = |index: &usize| self.rows.get(*index).is_some_and(|row| row.divider.is_empty());
        (at..self.rows.len())
            .find(step)
            .or_else(|| (0..at.min(self.rows.len())).rev().find(step))
    }

    /// The next step from `from`, forward or back, past any divider.
    fn step_from(&self, from: usize, forward: bool) -> Option<usize> {
        let step = |index: &usize| self.rows[*index].divider.is_empty();
        if forward {
            (from + 1..self.rows.len()).find(step)
        } else {
            (0..from).rev().find(step)
        }
    }

    /// The key of the row a step put at `place` comes after, empty at the start.
    fn previous(&self, moved: usize, place: usize) -> String {
        (0..place)
            .rev()
            .find(|index| *index != moved)
            .map_or(String::new(), |index| self.rows[index].id.clone())
    }

    /// The steps `row` leads to as texts, less a plain arrow to the very next step: the order says that one.
    fn next_texts(&self, row: &Row<'_>) -> Vec<String> {
        let entries = row
            .value
            .get("next")
            .and_then(Value::as_array)
            .map_or(&[] as &[Value], Vec::as_slice);
        entries
            .iter()
            .filter_map(|entry| {
                let id = text_of(entry.get("id"));
                let target = self
                    .rows
                    .iter()
                    .find(|other| other.id == id && other.divider.is_empty())?;
                let label = text_of(entry.get("label"));
                let dotted = text_of(entry.get("style")) == "dotted";
                if target.number == row.number + 1 && label.is_empty() && !dotted {
                    return None;
                }
                let arrow = if dotted { "⇢" } else { "→" };
                let name = if label.is_empty() {
                    String::new()
                } else {
                    format!("{label}: ")
                };
                Some(format!("{arrow} {name}{} {}", target.number, target.title))
            })
            .collect()
    }
}

impl Component for Lanes {
    fn name(&self) -> &'static str {
        "lanes"
    }

    fn source(&self, _props: &Value, _state: &ComponentState) -> Option<(String, BTreeMap<String, String>)> {
        None
    }

    fn lines(&self, props: &Value, state: &ComponentState, width: u16, _wide: bool) -> Vec<Line> {
        let read = read(props, state);
        if read.rows.is_empty() {
            return vec![vec![Span::new("Nothing to show", Role::Muted)]];
        }
        let width = usize::from(width);
        let lane_width = read
            .lanes
            .iter()
            .map(|(_, label)| crate::layout::display_width(label))
            .max()
            .unwrap_or(0)
            .min(width / 4)
            .min(24);
        // the number, the lane and the title in columns; what is under a title starts at its column
        let title_at = 5 + if lane_width > 0 { lane_width + 2 } else { 0 };
        let title_width = width.saturating_sub(title_at).max(10);
        let fields: Vec<&str> = props
            .get("fields")
            .and_then(Value::as_array)
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let current = read.current(state.at);
        let lift = lift_of(state).filter(|_| current.is_some());
        let mut lines = Vec::new();
        if let (Some(lift), Some(moved)) = (lift, current) {
            lines.push(vec![Span::new(
                fit(&format!("Move {}", read.rows[moved].title), width),
                Role::Info,
            )]);
            let lanes = if read.lanes.len() > 1 { "←/→ lane · " } else { "" };
            lines.push(vec![Span::new(
                fit(&format!("{lanes}↑/↓ place · Enter moves · Esc cancels"), width),
                Role::Muted,
            )]);
            debug_assert!(lift.at <= read.rows.len());
        }
        let place_line = |lift: Lift| -> Line {
            let lane = read.lanes.get(lift.lane).map_or("", |(_, label)| label.as_str());
            let text = if lane.is_empty() {
                "  ▸  here".to_string()
            } else {
                format!("  ▸  {}  here", fit(lane, lane_width.max(1)))
            };
            vec![Span::new(fit(&text, width), Role::Info).reverse()]
        };
        for (index, row) in read.rows.iter().enumerate() {
            if let Some(lift) = lift.filter(|lift| lift.at == index) {
                lines.push(place_line(lift));
            }
            if !row.divider.is_empty() {
                lines.push(vec![Span::new(
                    fit(&format!("── {} ", row.divider), width),
                    Role::Muted,
                )
                .bold()]);
                continue;
            }
            let mut line = vec![Span::new(format!("{:>3}  ", row.number), Role::Muted)];
            if lane_width > 0 {
                let label = read.lanes.get(row.lane).map_or("", |(_, label)| label.as_str());
                line.push(Span::new(format!("{}  ", fit(label, lane_width)), Role::Primary));
            }
            let badge = text_of(row.value.get("badge"));
            let badge_width = if badge.is_empty() {
                0
            } else {
                crate::layout::display_width(&badge) + 1
            };
            let shown = crate::layout::truncate_width(&row.title, title_width.saturating_sub(badge_width).max(4));
            let mut title = Span::new(shown, Role::Text);
            if current == Some(index) && lift.is_none() {
                title = title.reverse();
            } else if current == Some(index) {
                title = title.bold();
            }
            line.push(title);
            if !badge.is_empty() {
                line.push(Span::new(format!(" {badge}"), Role::Info));
            }
            lines.push(line);
            let under = |text: &str| -> Line {
                vec![
                    Span::new(" ".repeat(title_at), Role::Text),
                    Span::new(crate::layout::truncate_width(text, title_width), Role::Muted),
                ]
            };
            let facts: Vec<String> = fields
                .iter()
                .map(|name| text_of(row.value.get(*name)))
                .filter(|text| !text.is_empty())
                .collect();
            if !facts.is_empty() {
                lines.push(under(&facts.join(" · ")));
            }
            lines.extend(read.next_texts(row).iter().map(|text| under(text)));
        }
        if let Some(lift) = lift.filter(|lift| lift.at >= read.rows.len()) {
            lines.push(place_line(lift));
        }
        lines
    }

    fn key(&self, props: &Value, state: &mut ComponentState, press: &KeyPress, _wide: bool) -> Option<Vec<Act>> {
        // the rows are read from a copy, so the state can change while they are in hand
        let seen = state.clone();
        let read = read(props, &seen);
        let current = read.current(state.at)?;
        state.at = current;
        if let Some(mut lift) = lift_of(&seen) {
            let lanes = read.lanes.len().max(1);
            match press.key {
                Key::Left => lift.lane = (lift.lane + lanes - 1) % lanes,
                Key::Right | Key::Tab => lift.lane = (lift.lane + 1) % lanes,
                // before and after the step itself are one place
                Key::Up => lift.at = lift.at.saturating_sub(if lift.at == current + 1 { 2 } else { 1 }),
                Key::Down => lift.at = (lift.at + if lift.at == current { 2 } else { 1 }).min(read.rows.len()),
                Key::Home => lift.at = 0,
                Key::End => lift.at = read.rows.len(),
                Key::Escape | Key::F(12) => {
                    set_lift(state, None);
                    return Some(Vec::new());
                }
                Key::Enter | Key::Char('m') => {
                    set_lift(state, None);
                    let row = &read.rows[current];
                    if lift.lane == row.lane && (lift.at == current || lift.at == current + 1) {
                        return Some(Vec::new());
                    }
                    let mut fields = texts(props.get("moveFields"));
                    fields.extend(texts(row.value.get("keys")));
                    let lane = prop(props, "moveLane", "");
                    if let Some((value, _)) = read.lanes.get(lift.lane).filter(|_| !lane.is_empty()) {
                        fields.insert(lane.to_string(), value.clone());
                    }
                    fields.insert(
                        prop(props, "moveAfter", "previousSiblingId").to_string(),
                        read.previous(current, lift.at),
                    );
                    return Some(vec![Act::Post {
                        url: prop(props, "move", "").to_string(),
                        fields,
                    }]);
                }
                _ => {}
            }
            set_lift(state, Some(lift));
            return Some(Vec::new());
        }
        match press.key {
            Key::Down => state.at = read.step_from(current, true)?,
            Key::Up => state.at = read.step_from(current, false)?,
            Key::Home => state.at = read.current(0)?,
            Key::End => state.at = read.current(read.rows.len())?,
            Key::PageUp => state.at = read.current(current.saturating_sub(10))?,
            Key::PageDown => state.at = read.current((current + 10).min(read.rows.len() - 1))?,
            Key::Char('m') if press.is_plain() => {
                if prop(props, "move", "").is_empty() {
                    return Some(vec![Act::Message("These steps do not move.".to_string())]);
                }
                set_lift(
                    state,
                    Some(Lift {
                        lane: read.rows[current].lane,
                        at: current,
                    }),
                );
            }
            Key::Enter => {
                let row = &read.rows[current];
                let mut url = prop(props, "open", "").to_string();
                for (name, value) in row.value.as_object().into_iter().flatten() {
                    url = url.replace(&format!("{{{name}}}"), &text_of(Some(value)));
                }
                if url.is_empty() {
                    return Some(vec![Act::Message(row.title.clone())]);
                }
                return Some(vec![Act::Follow(url)]);
            }
            _ => return None,
        }
        Some(Vec::new())
    }

    fn help(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("Up/Down", "Previous / next step"),
            ("Home/End", "First / last step"),
            ("m", "Move the step to another lane or place"),
            ("Enter", "Open the step"),
        ]
    }
}

/// A map of texts of the props (`moveFields`, a row's `keys`).
fn texts(value: Option<&Value>) -> BTreeMap<String, String> {
    value
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(name, value)| (name.clone(), text_of(Some(value))))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::line_text;

    fn props() -> Value {
        serde_json::json!({
            "lanes": [{"value": "rep", "label": "Sales Rep"}, {"value": "wh", "label": "Warehouse"}, {"value": "acct", "label": "Accounting"}],
            "rows": [
                {"id": "a", "title": "Enter the order", "lane": "rep", "keys": {"stepId": "a"}, "next": [{"id": "b"}]},
                {"id": "b", "title": "Pick the goods", "lane": "wh", "f0": "2 h", "badge": "2", "keys": {"stepId": "b"}, "_open": "/apps/Step?id=b",
                    "next": [{"id": "c"}, {"id": "a", "label": "Short", "style": "dotted"}]},
                {"id": "p", "divider": "Weekly"},
                {"id": "c", "title": "Send the invoice", "lane": "acct", "keys": {"stepId": "c"}}
            ],
            "fields": ["f0"], "open": "{_open}", "move": "/apps/moveStep", "moveFields": {"hash": "h1"}, "moveLane": "laneId", "moveAfter": "previousSiblingId"
        })
    }

    fn shown(state: &ComponentState) -> Vec<String> {
        Lanes.lines(&props(), state, 60, false).iter().map(line_text).collect()
    }

    #[test]
    fn steps_are_listed_in_order_with_their_lane_and_where_they_lead() {
        let lines = shown(&ComponentState::default());
        assert!(
            lines[0].contains("1  Sales Rep   Enter the order"),
            "the plain arrow to the next step is not written: {lines:?}"
        );
        assert!(lines[1].contains("2  Warehouse   Pick the goods 2"), "{lines:?}");
        assert_eq!(lines[2].trim(), "2 h");
        // a plain arrow to the next step is said by the order; the way back has its name and is dotted
        assert_eq!(lines[3].trim(), "⇢ Short: 1 Enter the order");
        assert!(lines[4].starts_with("── Weekly"), "{lines:?}");
        assert!(lines[5].contains("3  Accounting  Send the invoice"), "{lines:?}");
    }

    #[test]
    fn m_moves_a_step_to_another_lane_and_place() {
        let mut state = ComponentState::default();
        let mut press = |key| Lanes.key(&props(), &mut state, &KeyPress::plain(key), false);
        // past the divider to the last step, which the key after leaves to the screen
        press(Key::Down);
        press(Key::Down);
        assert_eq!(press(Key::Down), None);
        press(Key::Char('m'));
        // Accounting to Warehouse, and up before the divider and the step before it
        press(Key::Left);
        press(Key::Up);
        press(Key::Up);
        let acts = press(Key::Enter).unwrap();
        let fields = BTreeMap::from(
            [
                ("hash", "h1"),
                ("stepId", "c"),
                ("laneId", "wh"),
                ("previousSiblingId", "a"),
            ]
            .map(|(name, value)| (name.to_string(), value.to_string())),
        );
        assert_eq!(
            acts,
            [Act::Post {
                url: "/apps/moveStep".to_string(),
                fields
            }]
        );
        // put down where it was, and Escape: nothing is posted
        press(Key::Char('m'));
        assert_eq!(press(Key::Enter), Some(Vec::new()));
        press(Key::Char('m'));
        press(Key::Home);
        assert_eq!(press(Key::Escape), Some(Vec::new()));
        press(Key::Up);
        assert_eq!(
            press(Key::Enter),
            Some(vec![Act::Follow("/apps/Step?id=b".to_string())])
        );
    }
}
