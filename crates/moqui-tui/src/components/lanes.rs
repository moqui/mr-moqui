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
//! Props: `rows` (`[{id, title, number, lane, badge, f0…, keys: {name: value}, next: [{id, label, style}], divider, _open}]`, the
//! list's page in its order; `number` is a step's own, counted for a list whose rows have none; a row with `divider` is a line
//! across the lanes and no step), `lanes` (`[{value, label}]`, in order), `fields` (the row values shown under the title),
//! `open` (a url with `{name}` of a row's values), `move` (the transition a move posts to; empty when steps do not move),
//! `moveFields` (what each move posts besides the row's `keys`),
//! `moveLane` (the name the lane is posted as) and `moveAfter` (the name the key of the row before is posted as).

use std::collections::BTreeMap;

use serde_json::Value;

use super::{fit, list, prop, text_of, Act, Component, ComponentState, Line, Span};
use crate::keys::{Key, KeyPress};
use crate::theme::Role;

pub struct Lanes;

/// A row of the props: a step with its place among the steps and the number it shows, or a divider with its text.
struct Row<'a> {
    id: String,
    title: String,
    lane: usize,
    place: usize,
    number: String,
    divider: String,
    value: &'a Value,
}

struct Read<'a> {
    /// The lanes' values and labels; none for a list with no lanes.
    lanes: Vec<(String, String)>,
    rows: Vec<Row<'a>>,
}

/// The step picked up and where it goes: the lane, and the place among the rows it is put before (their number: at the end).
/// The state has them as the step's id, the lane's value and the id of the row before, since the rows may be read again
/// meanwhile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Lift {
    step: usize,
    lane: usize,
    at: usize,
}

/// Whether a step is picked up, whatever became of it.
fn is_lifted(state: &ComponentState) -> bool {
    state.local.get("lifted").is_some()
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
    let mut place = 0;
    let rows = list(props, state, "rows")
        .into_iter()
        .map(|row| {
            let divider = text_of(row.get("divider"));
            if divider.is_empty() {
                place += 1;
            }
            let lane = text_of(row.get("lane"));
            Row {
                id: text_of(row.get("id")),
                title: text_of(row.get("title")),
                lane: lanes.iter().position(|(value, _)| *value == lane).unwrap_or(0),
                place,
                number: row
                    .get("number")
                    .map_or_else(|| place.to_string(), |own| text_of(Some(own))),
                divider,
                value: row,
            }
        })
        .collect();
    Read { lanes, rows }
}

impl Read<'_> {
    /// The step picked up in the rows as they are now; none when it, its lane or the row before its place is not there.
    fn lift(&self, state: &ComponentState) -> Option<Lift> {
        let text = |name: &str| state.local.get(name).map(|value| text_of(Some(value)));
        let step = self.step_of(&text("lifted")?)?;
        let lane = text("lane")?;
        let after = text("after")?;
        Some(Lift {
            step,
            lane: match self.lanes.iter().position(|(value, _)| *value == lane) {
                Some(index) => index,
                None if self.lanes.is_empty() => 0,
                None => return None,
            },
            at: if after.is_empty() {
                0
            } else {
                self.rows.iter().position(|row| row.id == after)? + 1
            },
        })
    }

    fn set_lift(&self, state: &mut ComponentState, lift: Lift) {
        state.local = serde_json::json!({
            "lifted": self.rows[lift.step].id,
            "lane": self.lanes.get(lift.lane).map_or("", |(value, _)| value.as_str()),
            "after": self.previous(lift.step, lift.at),
        });
    }

    fn step_of(&self, id: &str) -> Option<usize> {
        self.rows.iter().position(|row| row.id == id && row.divider.is_empty())
    }

    /// The highlighted step: the one picked up or just moved, else the one at the state's place.
    fn highlighted(&self, state: &ComponentState) -> Option<usize> {
        let held = state.local.get("lifted").or_else(|| state.local.get("moved"));
        held.and_then(|id| self.step_of(&text_of(Some(id))))
            .or_else(|| self.current(state.at))
    }

    /// The step at a place, else the first after it, else the last before it.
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

    /// The steps `row` leads to as texts, and whether a plain arrow goes to the very next step, which is a mark and no text.
    fn next_texts(&self, row: &Row<'_>) -> (Vec<String>, bool) {
        let entries = row
            .value
            .get("next")
            .and_then(Value::as_array)
            .map_or(&[] as &[Value], Vec::as_slice);
        let mut goes_on = false;
        let texts = entries
            .iter()
            .filter_map(|entry| {
                let id = text_of(entry.get("id"));
                let target = self
                    .rows
                    .iter()
                    .find(|other| other.id == id && other.divider.is_empty())?;
                let label = text_of(entry.get("label"));
                let dotted = text_of(entry.get("style")) == "dotted";
                if target.place == row.place + 1 && label.is_empty() && !dotted {
                    goes_on = true;
                    return None;
                }
                let arrow = if dotted { "⇢" } else { "→" };
                let label = if label.is_empty() { label } else { format!("{label}:") };
                let words = [arrow, &label, &target.number, &target.title];
                Some(
                    words
                        .into_iter()
                        .filter(|word| !word.is_empty())
                        .collect::<Vec<_>>()
                        .join(" "),
                )
            })
            .collect();
        (texts, goes_on)
    }
}

impl Component for Lanes {
    fn name(&self) -> &'static str {
        "lanes"
    }

    fn source(&self, _props: &Value, _state: &ComponentState) -> Option<(String, BTreeMap<String, String>)> {
        None
    }

    fn shows_rows(&self) -> bool {
        true
    }

    fn items(&self, props: &Value, state: &ComponentState) -> Vec<String> {
        let id = |row: Row<'_>| if row.divider.is_empty() { row.id } else { String::new() };
        read(props, state).rows.into_iter().map(id).collect()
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
        let number_width = read
            .rows
            .iter()
            .map(|row| crate::layout::display_width(&row.number))
            .max()
            .unwrap_or(0)
            .clamp(3, 8);
        // the number, the lane and the title in columns; what is under a title starts at its column
        let title_at = number_width + 2 + if lane_width > 0 { lane_width + 2 } else { 0 };
        let title_width = width.saturating_sub(title_at).max(10);
        let fields: Vec<&str> = props
            .get("fields")
            .and_then(Value::as_array)
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let current = read.highlighted(state);
        let lift = read.lift(state);
        let mut lines = Vec::new();
        if let Some(lift) = lift {
            lines.push(vec![Span::new(
                fit(&format!("Move {}", read.rows[lift.step].title), width),
                Role::Info,
            )]);
            let lanes = if read.lanes.len() > 1 { "←/→ lane · " } else { "" };
            lines.push(vec![Span::new(
                fit(&format!("{lanes}↑/↓ place · Enter moves · Esc cancels"), width),
                Role::Muted,
            )]);
        }
        let place_line = |lift: Lift| -> Line {
            let lane = read.lanes.get(lift.lane).map_or("", |(_, label)| label.as_str());
            // the whole name: the column may cut it to where lanes look alike
            let text = if lane.is_empty() {
                "  ▸  here".to_string()
            } else {
                format!("  ▸  {lane}  here")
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
            let (leads, goes_on) = read.next_texts(row);
            let on = if goes_on { '↓' } else { ' ' };
            let number = crate::layout::truncate_width(&row.number, number_width);
            let mut line = vec![Span::new(format!("{number:>number_width$}{on} "), Role::Muted)];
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
            lines.extend(leads.iter().map(|text| under(text)));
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
        let lifted = read.lift(&seen);
        if is_lifted(&seen) && lifted.is_none() {
            state.local = Value::Null;
            return Some(vec![Act::Message("The list has changed. Try again.".to_string())]);
        }
        let current = read.highlighted(&seen)?;
        state.at = current;
        state.local = Value::Null;
        if let Some(mut lift) = lifted {
            let lanes = read.lanes.len().max(1);
            match press.key {
                Key::Left => lift.lane = (lift.lane + lanes - 1) % lanes,
                Key::Right | Key::Tab => lift.lane = (lift.lane + 1) % lanes,
                // before and after the step itself are one place, the one before it (Read::lift)
                Key::Up => lift.at = lift.at.saturating_sub(1),
                Key::Down => lift.at = (lift.at + if lift.at == current { 2 } else { 1 }).min(read.rows.len()),
                Key::Home => lift.at = 0,
                Key::End => lift.at = read.rows.len(),
                Key::Escape | Key::F(12) => return Some(Vec::new()),
                Key::Enter | Key::Char('m') => {
                    let row = &read.rows[current];
                    if lift.lane == row.lane && lift.at == current {
                        return Some(Vec::new());
                    }
                    // the highlight stays on it where it is by then
                    state.at = 0;
                    state.local = serde_json::json!({ "moved": row.id });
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
            read.set_lift(state, lift);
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
                    return Some(vec![Act::Message("The cards here do not move.".to_string())]);
                }
                read.set_lift(
                    state,
                    Lift {
                        step: current,
                        lane: read.rows[current].lane,
                        at: current,
                    },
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
            ("Up/Down", "Previous / next card"),
            ("Home/End", "First / last card"),
            ("m", "Move the card to another lane or place"),
            ("Enter", "Open the card"),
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
        shown_at(&props(), state, 60)
    }

    fn shown_at(props: &Value, state: &ComponentState, width: u16) -> Vec<String> {
        Lanes.lines(props, state, width, false).iter().map(line_text).collect()
    }

    #[test]
    fn steps_are_listed_in_order_with_their_lane_and_where_they_lead() {
        let lines = shown(&ComponentState::default());
        assert!(
            lines[0].contains("1↓ Sales Rep   Enter the order"),
            "the plain arrow to the next step is a mark: {lines:?}"
        );
        assert!(lines[1].contains("2↓ Warehouse   Pick the goods 2"), "{lines:?}");
        assert_eq!(lines[2].trim(), "2 h");
        // the way back has its name and is dotted; the last step leads nowhere
        assert_eq!(lines[3].trim(), "⇢ Short: 1 Enter the order");
        assert!(lines[4].starts_with("── Weekly"), "{lines:?}");
        assert!(lines[5].contains("3  Accounting  Send the invoice"), "{lines:?}");

        // the steps' own numbers, one with none
        let mut own = props();
        for (row, number) in [(0, "7"), (1, "7a"), (3, "")] {
            own["rows"][row]["number"] = number.into();
        }
        let lines = shown_at(&own, &ComponentState::default(), 60);
        assert!(lines[0].starts_with("  7↓ Sales Rep"), "{lines:?}");
        assert!(lines[1].starts_with(" 7a↓ Warehouse"), "{lines:?}");
        assert_eq!(lines[3].trim(), "⇢ Short: 7 Enter the order");
        assert!(lines[5].starts_with("     Accounting"), "{lines:?}");
    }

    /// The rows read again while a step is picked up: it is found by its id, and put down when it is gone.
    #[test]
    fn a_step_picked_up_is_the_same_one_in_rows_read_again() {
        let press =
            |props: &Value, state: &mut ComponentState, key| Lanes.key(props, state, &KeyPress::plain(key), false);
        let first = props();
        let mut state = ComponentState::default();
        press(&first, &mut state, Key::Down);
        press(&first, &mut state, Key::Char('m'));
        press(&first, &mut state, Key::Left);
        press(&first, &mut state, Key::End);

        // a row came in above it: the place is after the same row still, and the lane's whole name shows in a narrow window
        let mut more = props();
        more["lanes"][0]["label"] = "Sales Representative".into();
        let added = serde_json::json!({"id": "n", "title": "Take the call", "lane": "rep"});
        more["rows"].as_array_mut().unwrap().insert(0, added);
        let lines = shown_at(&more, &state, 40);
        assert!(lines[0].starts_with("Move Pick the goods"), "{lines:?}");
        assert!(
            lines.last().unwrap().contains("Sales Representative  here"),
            "{lines:?}"
        );
        let mut moved = state.clone();
        let acts = press(&more, &mut moved, Key::Enter).unwrap();
        let [Act::Post { fields, .. }] = acts.as_slice() else {
            panic!("{acts:?}");
        };
        assert_eq!([&fields["stepId"], &fields["previousSiblingId"]], ["b", "c"]);
        // the highlight is on it where it is once it has moved
        let rows = more["rows"].as_array_mut().unwrap();
        let step = rows.remove(2);
        rows.push(step);
        assert_eq!(press(&more, &mut moved, Key::Down), None, "the last step");

        // fewer rows: it is gone, or the row it goes after is
        for left in [1, 2] {
            let mut fewer = props();
            fewer["rows"].as_array_mut().unwrap().truncate(left);
            let mut state = state.clone();
            let lines = shown_at(&fewer, &state, 60);
            assert!(lines[0].contains("Enter the order"), "no move is shown: {lines:?}");
            let acts = press(&fewer, &mut state, Key::Enter).unwrap();
            assert!(matches!(acts.as_slice(), [Act::Message(_)]), "{acts:?}");
            assert_eq!(
                press(&fewer, &mut state, Key::Char('m')),
                Some(Vec::new()),
                "it was put down"
            );
        }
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
