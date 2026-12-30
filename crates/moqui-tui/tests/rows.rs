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

//! What is typed in a row of a list stays with that row's record, whatever becomes of the list meanwhile: rows added,
//! deleted, sorted and paged, their ids changed by another, and records that cannot be told from each other. The last test
//! makes such lists and changes by chance.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use moqui_tui::{
    Choice, Key, KeyPress, LinkCall, LinkError, Look, Mark, Overlay, Push, Reply, ScreenLink, ScreenModel, Session,
    ShellInfo, TabAsk, TransitionOutcome, Watched, WATCH_TOPIC,
};
use serde_json::{json, Value};

const PATH: &str = "/apps/app/Items";
/// The runs of the test by chance; `ROWS_SEEDS` asks for more, `ROWS_FROM` begins at another.
const SEEDS: u64 = 300;

#[derive(Clone, Debug, PartialEq)]
struct Row {
    /// Which record it is, which no value need say.
    record: usize,
    /// The list's id-field, when it has one.
    id: String,
    hidden: Vec<(&'static str, String)>,
    shown: String,
    quantity: String,
}

impl Row {
    fn new(record: usize, hidden: &[(&'static str, &str)], shown: &str, quantity: &str) -> Self {
        Self {
            record,
            id: String::new(),
            hidden: hidden
                .iter()
                .map(|(name, value)| (*name, (*value).to_string()))
                .collect(),
            shown: shown.to_string(),
            quantity: quantity.to_string(),
        }
    }

    /// All that says which record it is.
    fn known_by(&self) -> (&str, Vec<&(&'static str, String)>, &str) {
        let told = |(name, _): &&(&str, String)| !name.ends_with("Stamp") && !name.ends_with("Revision");
        (&self.id, self.hidden.iter().filter(told).collect(), &self.shown)
    }
}

/// A server with one list, whose rows each have a form and a dialog with a body of its own.
#[derive(Default)]
struct Server {
    rows: Mutex<Vec<Row>>,
    saved: Mutex<Vec<BTreeMap<String, String>>>,
    /// What the bodies of the dialogs begin with, and the header of the last request for one.
    body: Mutex<String>,
    asked: Mutex<String>,
    /// The header of the last request for the list.
    list: Mutex<String>,
}

impl Server {
    fn text(&self) -> String {
        let rows = self.rows.lock().unwrap();
        let cards = rows
            .iter()
            .map(|row| json!({ "id": format!("R{}", row.record), "title": row.shown, "group": "G" }));
        let cards: Vec<Value> = cards.collect();
        let rows = rows.iter().enumerate().map(|(at, row)| {
            let id = if row.id.is_empty() { at.to_string() } else { row.id.clone() };
            let hidden: Vec<Value> = row.hidden.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
            json!({ "id": id, "selectId": format!("R{}", row.record), "hidden": hidden, "cells": [row.shown,
                { "t": "field", "id": format!("L.quantity.{at}"), "name": "quantity", "title": "Quantity", "w": { "kind": "textLine", "value": row.quantity } },
                { "t": "field", "id": format!("L.update.{at}"), "name": "update", "title": "Update", "w": { "kind": "submit", "text": "Update" } },
                { "t": "dynamicDialog", "id": format!("View.{at}"), "url": format!("/view?record={}", row.record), "button": "View", "title": "View" }] })
        });
        json!({
            "v": 1, "screen": { "path": PATH, "pathList": ["apps", "app", "Items"], "title": "Items" },
            "c": [
                { "t": "component", "id": "Board", "name": "board",
                  "props": { "groups": [{ "id": "G", "label": "Open" }, { "id": "H", "label": "Done" }], "rows": cards, "move": "move" } },
                { "t": "field", "id": "find", "name": "find", "title": "Find", "w": { "kind": "textLine", "value": "" } },
                { "t": "formList", "id": "L", "name": "L", "transitionUrl": "/apps/app/Items/item", "writes": true,
                  "rowSelection": { "idField": "itemId", "parameter": "itemIds", "listMode": "true" },
                  "columns": [{ "title": "Item", "orderBy": "itemId" }, { "title": "Quantity" }, { "title": "" }, { "title": "" }], "rows": rows.collect::<Vec<Value>>() },
                { "t": "link", "id": "Next", "text": "Next", "url": "/apps/app/Other" }]
        })
        .to_string()
    }

    fn set(&self, rows: &[Row]) {
        *self.rows.lock().unwrap() = rows.to_vec();
    }
}

impl ScreenLink for Server {
    fn level(&self, _path: &str, _parameters: &BTreeMap<String, String>) -> Result<ScreenModel, LinkError> {
        let text = self.text();
        let mut model = ScreenModel::from_json(&text).map_err(LinkError::Model)?;
        model.watched = Some(Box::new(Watched {
            mark: Mark::Watched,
            look: Look::of(&text),
        }));
        Ok(model)
    }

    fn transition(
        &self,
        _url: &str,
        _method: &str,
        fields: &BTreeMap<String, String>,
    ) -> Result<TransitionOutcome, LinkError> {
        self.saved.lock().unwrap().push(fields.clone());
        Ok(TransitionOutcome::saved("Saved"))
    }

    fn json(&self, _url: &str, _method: &str, _parameters: &BTreeMap<String, String>) -> Result<Value, LinkError> {
        Ok(json!({}))
    }

    fn options(&self, _url: &str, _parameters: &BTreeMap<String, String>) -> Result<Vec<Choice>, LinkError> {
        Ok(Vec::new())
    }

    fn shell(&self, _path: &str) -> Result<ShellInfo, LinkError> {
        Ok(ShellInfo {
            entity_watch: Some(true),
            ..ShellInfo::default()
        })
    }

    fn call_at(&self, call: &LinkCall, tab: &TabAsk) -> Reply {
        let mut text = self.text();
        if let LinkCall::Level { .. } = call {
            self.list.lock().unwrap().clone_from(&tab.header);
        }
        if let LinkCall::Fragment { url, .. } = call {
            if !tab.check {
                self.asked.lock().unwrap().clone_from(&tab.header);
            }
            let body = format!("{} body of {url}", self.body.lock().unwrap());
            text = json!({ "v": 1, "screen": { "path": PATH, "pathList": ["apps", "app", "Items"], "title": "Items" },
                "c": [{ "t": "text", "id": "of", "text": body }] })
            .to_string();
        }
        let watched = Watched {
            mark: Mark::Watched,
            look: Look::of(&text),
        };
        match call {
            _ if tab.check => Reply::Looked(Ok(watched)),
            LinkCall::Fragment { .. } => {
                let model = ScreenModel::from_json(&text).map_err(LinkError::Model);
                Reply::Fragment(model.map(|mut model| {
                    model.watched = Some(Box::new(watched));
                    model
                }))
            }
            _ => self.call(call),
        }
    }
}

/// Ben at the list.
struct Ben {
    server: Server,
    session: Session,
}

impl Ben {
    fn new(rows: &[Row]) -> Self {
        let server = Server::default();
        server.set(rows);
        let mut session = Session::start(PATH);
        session.set_frames(true);
        session.run_now(&server);
        Self { server, session }
    }

    fn press(&mut self, key: Key) {
        self.session.press(&KeyPress::plain(key), &self.server);
    }

    /// Open the editor of the row at `at`.
    fn edit(&mut self, at: usize) {
        self.close();
        assert!(self.session.focus_key("L"));
        self.press(Key::Home);
        for _ in 0..at {
            self.press(Key::Down);
        }
        self.press(Key::Char('e'));
        assert_eq!(self.editor(), Some(at));
    }

    fn typed(&mut self, at: usize, text: &str) {
        assert!(self.session.focus_key(&format!("L.quantity.{at}")));
        self.press(Key::End);
        for ch in text.chars() {
            self.press(Key::Char(ch));
        }
    }

    fn close(&mut self) {
        while self.editor().is_some() {
            self.press(Key::Escape);
        }
    }

    /// The list is `rows` now, and read again.
    fn reads(&mut self, rows: &[Row]) {
        self.server.set(rows);
        self.press(Key::F(5));
    }

    fn shows(&self, at: usize) -> &str {
        self.session.buffer(&format!("L.quantity.{at}"))
    }

    fn editor(&self) -> Option<usize> {
        match self.session.top_overlay() {
            Some(Overlay::Row(_, at)) => Some(*at),
            _ => None,
        }
    }

    fn message(&self) -> &str {
        self.session.message()
    }

    /// The server tells of the list, and the time to look at it comes.
    fn hears(&mut self, mut news: Value) {
        let asked = self.server.list.lock().unwrap().clone();
        let parts: Vec<&str> = asked.split(';').collect();
        (news["scope"], news["load"]) = (json!(parts[2]), json!(parts[3].parse::<u64>().unwrap()));
        self.session.on_push(&Push {
            topic: WATCH_TOPIC.to_string(),
            message: json!({ "watch": "news", "tab": parts[0], "number": 1, "scopes": [news] }),
            frame: true,
            ..Push::default()
        });
        for minutes in 1..4 {
            self.session.on_time(Instant::now() + Duration::from_secs(61 * minutes));
            self.session.run_now(&self.server);
        }
    }
}

fn item(record: usize, status: &str) -> Row {
    let id = record.to_string();
    Row::new(
        record,
        &[
            ("orderId", "O1"),
            ("itemId", &id),
            ("statusId", status),
            ("lastUpdatedStamp", "1"),
        ],
        &format!("Item {record}"),
        "1",
    )
}

/// The editor that is open stays with its record when rows come before it.
#[test]
fn an_open_editor_stays_with_its_record() {
    let mut ben = Ben::new(&[item(1, "New"), item(2, "New"), item(3, "New")]);
    ben.edit(0);
    ben.typed(0, "7");
    ben.edit(1);
    ben.typed(1, "8");
    ben.edit(0);
    assert!(ben.session.focus_key("L.quantity.0"));
    ben.press(Key::Left);
    ben.reads(&[item(4, "New"), item(1, "New"), item(2, "New"), item(3, "New")]);
    assert_eq!(ben.editor(), Some(1));
    assert_eq!([ben.shows(0), ben.shows(1), ben.shows(2)], ["1", "17", "18"]);
    // the user types on where they were
    assert_eq!(ben.session.focus_id(), "L.quantity.1");
    ben.press(Key::Char('5'));
    assert_eq!(ben.shows(1), "157");
}

/// The next key acts on the record the user has chosen, wherever its row is now, and on what is at its place when it is gone.
#[test]
fn the_cursor_and_the_marks_go_with_their_records() {
    let items = |records: &[usize]| records.iter().map(|record| item(*record, "New")).collect::<Vec<_>>();
    let marks = |ben: &Ben| {
        ben.session
            .selected("L")
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect::<Vec<_>>()
    };
    let mut ben = Ben::new(&items(&[1, 2, 3]));
    // one the user has not been in starts at its first row
    ben.reads(&items(&[9, 1, 2, 3]));
    assert_eq!(ben.session.row_at("L"), 0);
    ben.reads(&items(&[1, 2, 3]));
    assert!(ben.session.focus_key("L"));
    ben.press(Key::Char(' '));
    ben.reads(&items(&[4, 1, 2, 3]));
    assert_eq!((ben.session.row_at("L"), marks(&ben)), (1, vec!["R1".to_string()]));
    ben.press(Key::Down);
    ben.press(Key::Char(' '));
    ben.reads(&items(&[2, 5, 3, 1]));
    assert_eq!(
        (ben.session.row_at("L"), marks(&ben)),
        (0, vec!["R1".to_string(), "R2".to_string()])
    );
    // gone: the cursor stays at the place, and nothing is done to a record that is not shown
    ben.reads(&items(&[5, 3, 1]));
    assert_eq!((ben.session.row_at("L"), marks(&ben)), (0, vec!["R1".to_string()]));
    ben.press(Key::End);
    ben.reads(&items(&[5, 3]));
    assert_eq!((ben.session.row_at("L"), marks(&ben)), (1, Vec::new()));
    // in another order it starts at the first
    ben.server.set(&items(&[3, 5]));
    ben.press(Key::Char('s'));
    assert_eq!(ben.session.row_at("L"), 0);
}

/// The highlight of a board stays on its card, so that the card the user picked up is the one that is moved.
#[test]
fn the_highlight_of_a_board_goes_with_its_card() {
    let items = |records: &[usize]| records.iter().map(|record| item(*record, "New")).collect::<Vec<_>>();
    let at = |ben: &Ben| {
        ben.session
            .component_state("Board")
            .map(|state| (state.at, state.choosing))
    };
    let mut ben = Ben::new(&items(&[1, 2, 3]));
    assert!(ben.session.focus_key("Board"));
    ben.press(Key::Down);
    ben.reads(&items(&[4, 1, 2, 3]));
    assert_eq!(at(&ben), Some((2, None)));
    ben.press(Key::Char('m'));
    ben.server.set(&items(&[1, 2, 3]));
    ben.session.refresh();
    ben.session.run_now(&ben.server);
    assert_eq!(at(&ben), Some((1, Some(0))));
    // gone while it is picked up: no other is moved in its place
    ben.server.set(&items(&[1]));
    ben.session.refresh();
    ben.session.run_now(&ben.server);
    assert_eq!(at(&ben), Some((0, None)));
}

/// A list that does not show what the user saved in this session is read again by itself; one from elsewhere is told.
#[test]
fn a_row_the_user_made_is_shown_without_a_word() {
    let mut ben = Ben::new(&[item(1, "New"), item(2, "New")]);
    assert!(ben.session.focus_key("L"));
    ben.press(Key::Down);
    ben.server.set(&[item(3, "New"), item(1, "New"), item(2, "New")]);
    ben.hears(json!({ "changed": false, "own": true }));
    assert!(ben.session.changed_notice().is_none());
    assert_eq!((ben.session.row_at("L"), ben.message()), (2, ""));
    ben.server.set(&[item(1, "New"), item(2, "New")]);
    ben.hears(json!({ "changed": true, "own": true }));
    assert!(ben.session.changed_notice().is_some());
    assert_eq!(ben.session.row_at("L"), 2);
}

/// A row whose status another changed is still that record's, and one that is another record's is not taken for it.
#[test]
fn an_id_changed_by_another_loses_no_row() {
    let mut ben = Ben::new(&[item(1, "New"), item(2, "Old"), item(3, "New")]);
    ben.edit(0);
    ben.typed(0, "7");
    ben.reads(&[item(1, "Done"), item(2, "Old"), item(3, "New")]);
    assert_eq!((ben.shows(0), ben.editor()), ("17", Some(0)));
    // the second is deleted, and the first has its status now
    ben.edit(1);
    ben.typed(1, "8");
    ben.reads(&[item(1, "Old"), item(3, "New")]);
    assert_eq!([ben.shows(0), ben.shows(1)], ["17", "1"]);
    assert!(ben.message().contains("18"), "{}", ben.message());

    // what a save counts up is no other record, and there is no id at all
    let parameter = |record: usize, revision: &str| {
        let name = format!("p{record}");
        let hidden = [
            ("jobName", "J"),
            ("parameterName", name.as_str()),
            ("expectedRevision", revision),
        ];
        Row::new(record, &hidden, &name, "1")
    };
    let mut ben = Ben::new(&[parameter(1, "1"), parameter(2, "1")]);
    ben.edit(1);
    ben.typed(1, "7");
    ben.reads(&[parameter(1, "2"), parameter(2, "2")]);
    assert_eq!([ben.shows(0), ben.shows(1)], ["1", "17"]);
}

/// Text put apart does not come back over what was typed in that row since.
#[test]
fn text_put_apart_does_not_go_over_a_later_one() {
    let row = |record: usize, sequence: &str| {
        let name = format!("K{record}");
        Row::new(record, &[("name", &name), ("sequence", sequence)], &name, "1")
    };
    // alone, and with another value: nothing says that it is the same record
    let mut ben = Ben::new(&[row(5, "F3")]);
    ben.edit(0);
    ben.typed(0, "7");
    ben.reads(&[row(5, "F1"), row(1, "F1")]);
    assert_eq!(ben.shows(0), "1");
    assert!(ben.message().contains("17"), "{}", ben.message());
    ben.edit(0);
    ben.typed(0, "8");
    // as it was when the first was typed
    ben.reads(&[row(5, "F3"), row(1, "F1")]);
    assert_eq!(ben.shows(0), "18");
}

/// Text of a row that is gone is not put in the one that is left, which has the same parent.
#[test]
fn text_put_apart_goes_to_no_other_record() {
    let preference = |record: usize| {
        let name = format!("K{record}");
        Row::new(record, &[("userId", "U1"), ("preferenceKey", &name)], &name, "1")
    };
    let mut ben = Ben::new(&[preference(1), preference(2)]);
    ben.edit(0);
    ben.typed(0, "7");
    ben.reads(&[preference(2)]);
    assert_eq!((ben.shows(0), ben.editor()), ("1", None));
    assert!(ben.message().contains("17"), "{}", ben.message());
    ben.press(Key::F(5));
    assert_eq!(ben.shows(0), "1");
    // nor when it was the only one
    let mut ben = Ben::new(&[preference(1)]);
    ben.edit(0);
    ben.typed(0, "7");
    ben.reads(&[preference(2)]);
    assert_eq!(ben.shows(0), "1");
    ben.reads(&[preference(2), preference(1)]);
    assert_eq!([ben.shows(0), ben.shows(1)], ["1", "17"]);
}

/// The body of a row's dialog that is read again as the row moves comes to where the row is.
#[test]
fn a_body_read_again_follows_its_row() {
    let mut ben = Ben::new(&[item(1, "New"), item(2, "New")]);
    assert!(ben.session.focus_key("L"));
    ben.press(Key::Down);
    ben.press(Key::F(10));
    for ch in "View".chars() {
        ben.press(Key::Char(ch));
    }
    ben.press(Key::Enter);
    assert_eq!(ben.session.dialogs_open(), ["View.1"]);
    // the body is another now, and the first row is gone
    *ben.server.body.lock().unwrap() = "new".to_string();
    let asked = ben.server.asked.lock().unwrap().clone();
    let parts: Vec<&str> = asked.split(';').collect();
    let news = json!({ "scope": parts[2], "load": parts[3].parse::<u64>().unwrap(), "changed": true, "records": [] });
    ben.session.on_push(&Push {
        topic: WATCH_TOPIC.to_string(),
        message: json!({ "watch": "news", "tab": parts[0], "number": 1, "scopes": [news] }),
        frame: true,
        ..Push::default()
    });
    for minutes in 1..4 {
        ben.session.on_time(Instant::now() + Duration::from_secs(61 * minutes));
        ben.session.run_now(&ben.server);
    }
    assert!(ben.session.changed_notice().is_some());
    ben.server.set(&[item(2, "New")]);
    ben.session.on_key(&KeyPress::plain(Key::F(5)));
    let requests = ben.session.take_requests();
    assert_eq!(requests.len(), 2, "{requests:?}");
    // the list comes first
    for request in requests {
        let reply = ben.server.answer(&request);
        ben.session.on_reply(request.id, reply);
    }
    ben.session.run_now(&ben.server);
    assert_eq!(ben.session.dialogs_open(), ["View.0"]);
    let shown = ben
        .session
        .model()
        .c
        .iter()
        .map(|node| format!("{node:?}"))
        .collect::<String>();
    assert!(shown.contains("new body of /view?record=2"), "{shown}");
}

// ---- by chance ----

/// Numbers that look like chance, the same for a seed.
struct Chance(u64);

impl Chance {
    fn below(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % below.max(1)
    }
}

/// How the rows of a list say which record each is.
const SHAPES: usize = 9;

/// The records there are, and which of them the list shows.
struct World {
    shape: usize,
    records: Vec<Row>,
    made: usize,
    page: usize,
    size: usize,
    stamp: usize,
}

impl World {
    fn new(chance: &mut Chance) -> Self {
        let mut world = Self {
            shape: chance.below(SHAPES),
            records: Vec::new(),
            made: 0,
            page: 0,
            size: 1 + chance.below(4),
            stamp: 1,
        };
        for _ in 0..1 + chance.below(5) {
            world.add(chance);
        }
        world
    }

    fn add(&mut self, chance: &mut Chance) {
        self.made += 1;
        let record = self.made;
        let id = record.to_string();
        let key = format!("K{record}");
        let status = ["New", "Old", "Done"][chance.below(3)];
        let place = ["F1", "F2", "F3"][chance.below(3)];
        let shown = format!("Item {record}");
        let mut row = match self.shape {
            0 => Row::new(
                record,
                &[
                    ("orderId", "O1"),
                    ("itemId", &id),
                    ("statusId", status),
                    ("lastUpdatedStamp", ""),
                ],
                &shown,
                "1",
            ),
            1 => Row::new(record, &[("userId", "U1"), ("preferenceKey", &key)], &shown, "1"),
            2 => Row::new(
                record,
                &[("itemSeqId", &id), ("itemTypeEnumId", status), ("facilityId", place)],
                &shown,
                "1",
            ),
            3 => Row::new(
                record,
                &[("jobName", "J"), ("parameterName", &key), ("expectedRevision", "")],
                &shown,
                "1",
            ),
            // nothing but what it shows, which may be the same
            4 => Row::new(record, &[], &format!("Item {}", chance.below(4)), "1"),
            5 => Row::new(record, &[("orderId", "O1")], &format!("Item {}", chance.below(4)), "1"),
            6 => Row::new(
                record,
                &[("itemId", &id), ("productId", place), ("statusId", status)],
                "",
                "1",
            ),
            7 => Row::new(record, &[("name", &key), ("sequence", place)], &shown, "1"),
            _ => Row::new(record, &[("statusId", status), ("lastUpdatedStamp", "")], &shown, "1"),
        };
        if self.shape == 6 && record.is_multiple_of(2) {
            row.shown = shown;
        }
        let at = chance.below(self.records.len() + 1);
        self.records.insert(at, row);
        self.stamped();
    }

    /// Every stamp and revision is another at each read.
    fn stamped(&mut self) {
        self.stamp += 1;
        for row in &mut self.records {
            for (name, value) in &mut row.hidden {
                if name.ends_with("Stamp") || name.ends_with("Revision") {
                    *value = self.stamp.to_string();
                }
            }
        }
    }

    fn change(&mut self, chance: &mut Chance) -> String {
        let at = chance.below(self.records.len());
        let what = chance.below(10);
        match what {
            0 | 1 => self.add(chance),
            2 | 3 if !self.records.is_empty() => {
                self.records.remove(at);
            }
            4 => self.records.reverse(),
            5 => {
                for from in 0..self.records.len() {
                    let to = chance.below(self.records.len());
                    self.records.swap(from, to);
                }
            }
            6 => self.page = chance.below(3),
            7 if !self.records.is_empty() => self.records[at].quantity = chance.below(50).to_string(),
            8 if !self.records.is_empty() => {
                // a value others change in a record that stays the same
                let row = &mut self.records[at];
                let mut others = row.hidden.iter_mut().filter(|(name, _)| {
                    ["statusId", "itemTypeEnumId", "facilityId", "productId", "sequence"].contains(name)
                });
                if let Some((name, value)) = others.next() {
                    let values = if name.ends_with("statusId") || name.ends_with("EnumId") {
                        ["New", "Old", "Done"]
                    } else {
                        ["F1", "F2", "F3"]
                    };
                    *value = values[chance.below(3)].to_string();
                }
            }
            9 if chance.below(3) == 0 => self.records.truncate(1),
            _ => {}
        }
        self.stamped();
        format!("change {what} at {at}")
    }

    fn page(&self) -> Vec<Row> {
        let pages = self.records.chunks(self.size).collect::<Vec<_>>();
        pages
            .get(self.page.min(pages.len().saturating_sub(1)))
            .map(|page| page.to_vec())
            .unwrap_or_default()
    }
}

/// What was typed: the word, the row as it was typed in, and what became of it.
#[derive(Debug)]
struct Word {
    text: String,
    row: Row,
    told: bool,
    saved: bool,
}

struct Run {
    ben: Ben,
    world: World,
    on_screen: Vec<Row>,
    words: Vec<Word>,
    /// The row whose editor is open.
    editing: Option<Row>,
    trace: Vec<String>,
}

impl Run {
    fn check(&mut self) -> Result<(), String> {
        while matches!(self.ben.session.top_overlay(), Some(Overlay::Confirm(_))) {
            self.ben.press(Key::Enter);
        }
        let message = self.ben.message().to_string();
        for word in &mut self.words {
            word.told |= message.contains(&word.text);
        }
        for (at, row) in self.on_screen.iter().enumerate() {
            let shows = self.ben.shows(at);
            for word in &self.words {
                let here = shows.contains(&word.text);
                let is_its = row.record == word.row.record;
                if here && !is_its && row.known_by() != word.row.known_by() {
                    return Err(format!("{} of {:?} is in {row:?}", word.text, word.row));
                }
                if is_its && !here && !word.told && !word.saved {
                    return Err(format!("{} is not in its row {row:?}, and nobody was told", word.text));
                }
            }
        }
        if let (Some(at), Some(was)) = (self.ben.editor(), &self.editing) {
            let row = &self.on_screen[at];
            if row.record != was.record && row.known_by() != was.known_by() {
                return Err(format!("the editor of {was:?} is that of {row:?}"));
            }
        }
        Ok(())
    }

    fn read(&mut self) {
        self.on_screen = self.world.page();
        self.ben.reads(&self.on_screen.clone());
    }

    fn step(&mut self, chance: &mut Chance) -> Result<(), String> {
        let at = chance.below(self.on_screen.len());
        let said = match chance.below(8) {
            0..=2 => self.world.change(chance),
            3 | 4 => {
                self.read();
                "F5".to_string()
            }
            5 | 6 if !self.on_screen.is_empty() => {
                let text = format!("w{}x", self.words.len());
                let row = self.on_screen[at].clone();
                self.ben.edit(at);
                self.ben.typed(at, &text);
                let said = format!("type {text} in {row:?}");
                self.editing = Some(row.clone());
                self.words.push(Word {
                    text,
                    row,
                    told: false,
                    saved: false,
                });
                if chance.below(2) == 0 {
                    self.ben.close();
                }
                said
            }
            7 if !self.on_screen.is_empty() => {
                let typed = self.ben.shows(at).to_string();
                self.ben.edit(at);
                self.ben.session.focus_key(&format!("L.update.{at}"));
                let row = self.on_screen[at].clone();
                for record in self
                    .world
                    .records
                    .iter_mut()
                    .filter(|record| record.record == row.record)
                {
                    record.quantity.clone_from(&typed);
                }
                // the screen that comes again after it shows what there is by then
                self.on_screen = self.world.page();
                self.ben.server.set(&self.on_screen);
                self.ben.press(Key::Enter);
                let saved = self.ben.server.saved.lock().unwrap().pop().unwrap_or_default();
                if saved.get("quantity") != Some(&typed)
                    || row
                        .hidden
                        .iter()
                        .any(|(name, value)| !value.is_empty() && saved.get(*name) != Some(value))
                {
                    return Err(format!("{row:?} with {typed} was saved as {saved:?}"));
                }
                for word in self.words.iter_mut().filter(|word| typed.contains(&word.text)) {
                    word.saved = true;
                }
                format!("save {row:?} with {typed}")
            }
            _ => return Ok(()),
        };
        self.trace.push(said);
        self.check()
    }
}

/// Whatever becomes of the rows, what was typed in one is in its record or put apart and told, and in no other.
#[test]
fn text_stays_with_its_record_by_chance() {
    let asked = |name: &str, or: u64| {
        std::env::var(name)
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(or)
    };
    let from = asked("ROWS_FROM", 1);
    let (mut typed, mut apart, mut failed) = (0, 0, Vec::new());
    for seed in from..from + asked("ROWS_SEEDS", SEEDS) {
        let mut chance = Chance(seed);
        let world = World::new(&mut chance);
        let on_screen = world.page();
        let mut run = Run {
            ben: Ben::new(&on_screen),
            on_screen,
            world,
            words: Vec::new(),
            editing: None,
            trace: Vec::new(),
        };
        for _ in 0..40 {
            if let Err(what) = run.step(&mut chance) {
                failed.push(format!(
                    "seed {seed}, list {}: {what}\n  {}",
                    run.world.shape,
                    run.trace.join("\n  ")
                ));
                break;
            }
        }
        typed += run.words.len();
        apart += run.words.iter().filter(|word| word.told).count();
    }
    // the shortest says most
    failed.sort_by_key(String::len);
    assert!(failed.is_empty(), "{} runs failed\n{}", failed.len(), failed[0]);
    assert!(
        typed > 0 && apart < typed / 2,
        "{apart} of {typed} words were put apart"
    );
    println!("{typed} words typed, {apart} put apart");
}
