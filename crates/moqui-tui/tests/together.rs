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
//! What people type stays what they typed (docs/logic/Entity-Watch.md): in a form filled in with others over leaving it,
//! coming back, a reload, a save and a lost connection, and in the rows of a list that came again in another order. The
//! user here is Ben, and the other is Ana, whose words the tests say in the server's place.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use moqui_tui::{
    Choice, ConfirmKind, Key, KeyPress, KeyScheme, LinkCall, LinkError, Locale, Look, Mark, Overlay, Push, Reply,
    ScreenLink, ScreenModel, Session, ShellInfo, TabAsk, Timer, TransitionOutcome, Watched, Window, WATCH_TOPIC,
};
use serde_json::{json, Value};

const PATH: &str = "/apps/app/Task";

/// A server with the screen of a task: a form of it others may fill in too, another form, a dialog with a form others may
/// fill in, and a list with a form for each row.
struct Server {
    /// The task's own values, by field.
    record: Mutex<BTreeMap<&'static str, String>>,
    /// The rows of the list: the item of each, which its form posts, and its quantity.
    items: Mutex<Vec<(&'static str, &'static str)>>,
    /// The header of the last request for a part of the screen.
    asked: Mutex<String>,
    saved: Mutex<Vec<(String, BTreeMap<String, String>)>>,
    /// The screen a save answers with.
    goes_to: Mutex<&'static str>,
    /// The screens asked for, by path, but not the looks.
    screens: Mutex<Vec<String>>,
}

impl Server {
    fn new() -> Self {
        Self {
            record: Mutex::new(BTreeMap::from([
                ("memo", "One".to_string()),
                ("name", "Fence".to_string()),
                ("due", String::new()),
                ("at", "2026-01-01 08:00".to_string()),
                ("customer", "C1".to_string()),
            ])),
            items: Mutex::new(vec![("A", "1"), ("B", "2"), ("C", "3")]),
            asked: Mutex::default(),
            saved: Mutex::default(),
            goes_to: Mutex::new(""),
            screens: Mutex::default(),
        }
    }

    fn set(&self, field: &'static str, value: &str) {
        self.record.lock().unwrap().insert(field, value.to_string());
    }

    fn text(&self) -> String {
        let record = self.record.lock().unwrap();
        let line = |form: &str, name: &str, title: &str, kind: &str, more: Value| {
            let mut w = json!({ "kind": kind, "value": record.get(name).cloned().unwrap_or_default() });
            for (key, value) in more.as_object().into_iter().flatten() {
                w[key] = value.clone();
            }
            json!({ "t": "field", "id": format!("{form}.{name}"), "name": name, "title": title, "w": w })
        };
        let button = |form: &str| json!({ "t": "field", "id": format!("{form}.save"), "name": "save", "title": "Save", "w": { "kind": "submit", "text": "Save" } });
        let items = self.items.lock().unwrap();
        let rows = items.iter().enumerate().map(|(at, (item, quantity))| {
            json!({ "id": at.to_string(), "hidden": [{ "name": "itemId", "value": item }, { "name": "lastUpdatedStamp", "value": format!("{quantity}00") }],
                "cells": [*item,
                    { "t": "field", "id": format!("L.quantity.{at}"), "name": "quantity", "title": "Quantity", "w": { "kind": "textLine", "value": quantity } },
                    { "t": "field", "id": format!("L.update.{at}"), "name": "update", "title": "Update", "w": { "kind": "submit", "text": "Update" } }] })
        });
        json!({
            "v": 1, "screen": { "path": PATH, "pathList": ["apps", "app", "Task"], "title": "Task" },
            "c": [
                { "t": "form", "id": "F", "name": "F", "transitionUrl": "/apps/app/Task/update", "writes": true, "coEdit": "k1 Task T1", "c": [
                    line("F", "memo", "Memo", "textArea", json!({ "editorType": "md" })), line("F", "name", "Name", "textLine", json!({})),
                    line("F", "due", "Due", "dateTime", json!({ "type": "date", "format": "yyyy-MM-dd" })),
                    line("F", "at", "At", "dateTime", json!({ "type": "date-time", "format": "yyyy-MM-dd HH:mm" })),
                    line("F", "customer", "Customer", "dropDown", json!({ "optionsUrl": "/customers", "serverSearch": true, "allowEmpty": true,
                        "options": [{ "value": "C1", "label": "Customer 1" }] })), button("F")] },
                { "t": "form", "id": "G", "name": "G", "transitionUrl": "/apps/app/Task/comment", "writes": true,
                    "c": [line("G", "comment", "Comment", "textLine", json!({})), button("G")] },
                { "t": "dialog", "id": "Edit", "title": "Edit", "button": "Edit", "c": [
                    { "t": "form", "id": "E", "name": "E", "transitionUrl": "/apps/app/Task/rename", "writes": true, "coEdit": "k2 Task T1",
                        "c": [line("E", "memo", "Memo", "textArea", json!({ "editorType": "md" })), line("E", "name", "Name", "textLine", json!({})), button("E")] }] },
                { "t": "formList", "id": "L", "name": "L", "transitionUrl": "/apps/app/Task/item", "writes": true,
                    "columns": [{ "title": "Item" }, { "title": "Quantity" }, { "title": "" }], "rows": rows.collect::<Vec<Value>>() },
                { "t": "link", "id": "Next", "text": "Next", "url": "/apps/app/Other" },
                { "t": "link", "id": "Start", "text": "Start", "url": "/apps/app/Task/start", "kind": "hidden-form", "method": "post" }
            ]
        })
        .to_string()
    }
}

impl ScreenLink for Server {
    fn level(&self, path: &str, _parameters: &BTreeMap<String, String>) -> Result<ScreenModel, LinkError> {
        self.screens.lock().unwrap().push(path.to_string());
        let mut text = self.text();
        if path.contains("Other") {
            text = json!({ "v": 1, "screen": { "path": "/apps/app/Other", "pathList": ["apps", "app", "Other"], "title": "Other" },
                "c": [{ "t": "text", "id": "other", "text": "Other" }] })
            .to_string();
        }
        let mut model = ScreenModel::from_json(&text).map_err(LinkError::Model)?;
        model.watched = Some(Box::new(Watched {
            mark: Mark::Watched,
            look: Look::of(&text),
        }));
        Ok(model)
    }

    fn transition(
        &self,
        url: &str,
        _method: &str,
        fields: &BTreeMap<String, String>,
    ) -> Result<TransitionOutcome, LinkError> {
        self.saved.lock().unwrap().push((url.to_string(), fields.clone()));
        for (name, value) in self.record.lock().unwrap().iter_mut() {
            if let Some(posted) = fields.get(*name) {
                value.clone_from(posted);
            }
        }
        let mut outcome = TransitionOutcome::saved("Saved");
        outcome.screen_url = (*self.goes_to.lock().unwrap()).to_string();
        Ok(outcome)
    }

    fn json(&self, _url: &str, _method: &str, _parameters: &BTreeMap<String, String>) -> Result<Value, LinkError> {
        Ok(json!({ "recordList": [] }))
    }

    fn options(&self, _url: &str, parameters: &BTreeMap<String, String>) -> Result<Vec<Choice>, LinkError> {
        // the search finds an id too
        let number = parameters.get("term").and_then(|term| term.strip_prefix('C'));
        let found = number.map(|number| Choice {
            value: format!("C{number}"),
            label: format!("Customer {number}"),
        });
        Ok(found.into_iter().collect())
    }

    fn shell(&self, _path: &str) -> Result<ShellInfo, LinkError> {
        Ok(ShellInfo {
            entity_watch: Some(true),
            locale: Locale {
                zone: Some(jiff::tz::TimeZone::UTC),
                ..Locale::default()
            },
            ..ShellInfo::default()
        })
    }

    fn call_at(&self, call: &LinkCall, tab: &TabAsk) -> Reply {
        if !tab.header.ends_with(';') {
            self.asked.lock().unwrap().clone_from(&tab.header);
        }
        if tab.check {
            return Reply::Looked(Ok(Watched {
                mark: Mark::Watched,
                look: Look::of(&self.text()),
            }));
        }
        self.call(call)
    }
}

/// What he says to be let in: the ways of writing a value that he knows go along.
fn join() -> Value {
    json!({ "form": "join", "kinds": ["text", "plain", "number", "long", "choice", "choices", "instant", "date", "masked"] })
}

/// The texts of a line, the last of which the form shows, each as it is with what was changed in the one before it.
fn texts_of(line: &Value) -> Vec<String> {
    let mut texts: Vec<String> = Vec::new();
    for one in line.as_array().unwrap() {
        let text = match one[1].as_str() {
            Some(text) => text.to_string(),
            None => edited(texts.last().unwrap(), &one[1]),
        };
        texts.push(text);
    }
    texts
}

fn edited(text: &str, edits: &Value) -> String {
    let mut text = text.to_string();
    for edit in edits.as_array().unwrap() {
        let [at, out] = [0, 1].map(|place| usize::try_from(edit[place].as_u64().unwrap()).unwrap());
        text.replace_range(at..at + out, edit[2].as_str().unwrap());
    }
    text
}

/// What was changed last in a longer text that was sent, and in what: the text before it, or the version of the draft.
fn change(sent: &Value) -> (String, Value) {
    let Some(line) = sent.get("line") else {
        return (sent["base"].as_str().unwrap().to_string(), sent["edit"].clone());
    };
    let mut texts = texts_of(line);
    texts.pop();
    let edits = line.as_array().unwrap().last().unwrap()[1].clone();
    (texts.pop().unwrap_or_default(), edits)
}

/// Ben at his terminal.
struct Ben {
    server: Server,
    session: Session,
    tab: String,
    /// The memo of each form in the draft, with its version.
    memos: BTreeMap<String, (String, String)>,
    /// What the record has in it, as the form said last.
    records: BTreeMap<String, String>,
    /// What was sent while the room was answering.
    held: Vec<Value>,
}

impl Ben {
    fn new() -> Self {
        let server = Server::new();
        let mut session = Session::start(PATH);
        session.set_frames(true);
        session.run_now(&server);
        session.take_frames();
        let tab = server.asked.lock().unwrap().split(';').next().unwrap().to_string();
        Self {
            server,
            session,
            tab,
            memos: BTreeMap::new(),
            records: BTreeMap::new(),
            held: Vec::new(),
        }
    }

    /// A memo that only says what the form has, or that it is saved, is answered as the room does, with what the draft has of it.
    /// What else was sent is held.
    fn room_answers(&mut self) {
        loop {
            let (says, others): (Vec<Value>, Vec<Value>) = self.session.take_frames().into_iter().partition(|frame| {
                let last = frame.get("line").and_then(Value::as_array).and_then(|line| line.last());
                last.is_some_and(|last| {
                    last[0].as_str().is_some_and(|name| !name.contains('/')) || frame.get("saved").is_some()
                })
            });
            self.held.extend(others);
            if says.is_empty() {
                return;
            }
            for frame in says {
                let form = frame["key"].as_str().unwrap().to_string();
                let own = texts_of(&frame["line"]).pop().unwrap();
                if frame.get("saved").is_some() {
                    // which the record has now, and nobody else types here meanwhile
                    self.memos.remove(&form);
                }
                if let Some(shows) = frame.get("shows") {
                    // a draft in which nobody typed is what the record has
                    let at = shows.as_u64().and_then(|at| usize::try_from(at).ok());
                    let shown = match at {
                        Some(at) => texts_of(&frame["line"]).swap_remove(at),
                        None => shows.as_str().unwrap().to_string(),
                    };
                    let had = self.records.insert(form.clone(), shown);
                    self.memos
                        .retain(|key, (text, _)| *key != form || had.as_ref() != Some(text));
                }
                let known = self.memos.entry(form.clone());
                let (text, version) = known.or_insert_with(|| (own.clone(), "1-0".to_string()));
                let mut answer = json!({ "form": "ack", "field": "memo", "no": frame["no"], "version": version, "shown": frame.get("shows").is_some() });
                if *text != own {
                    answer["value"] = json!(text);
                }
                self.told_of(&form, answer);
            }
        }
    }

    /// The room hears what is due by now and answers.
    fn settles(&mut self) {
        for millis in [0, 300] {
            self.session.on_time(Instant::now() + Duration::from_millis(millis));
            self.room_answers();
        }
    }

    /// Editing the task together with Ana, whose draft has `values`, as `[value, version]` each.
    fn together(values: Value) -> Self {
        let mut ben = Self::new();
        ben.alt_e();
        assert_eq!(ben.sent(0), [join()]);
        ben.joined(values, &[]);
        ben
    }

    fn press(&mut self, key: Key) {
        self.session.press(&KeyPress::plain(key), &self.server);
    }

    fn typed(&mut self, field: &str, text: &str) {
        assert!(
            self.session.focus_key(field),
            "{field}: {:?}",
            self.session.focus_order()
        );
        self.press(Key::End);
        for ch in text.chars() {
            self.press(Key::Char(ch));
        }
    }

    fn cleared(&mut self, field: &str) {
        self.typed(field, "");
        while !self.session.buffer(field).is_empty() {
            self.press(Key::Backspace);
        }
    }

    fn alt_e(&mut self) {
        self.session.press(&KeyPress::with_alt(Key::Char('e')), &self.server);
    }

    fn shows(&self, field: &str) -> &str {
        self.session.buffer(field)
    }

    /// The label of the choice a drop-down shows; empty for one it does not know.
    fn label(&self, field: &str) -> &str {
        let choices = self.session.index().choices(field);
        let shown = choices.iter().find(|choice| choice.value == self.shows(field));
        shown.map_or("", |choice| choice.label.as_str())
    }

    /// What goes to the others by `millis` from now, but the field the user is in and what the record has.
    fn sent(&mut self, millis: u64) -> Vec<Value> {
        self.sent_of("k1", millis)
    }

    fn sent_of(&mut self, form: &str, millis: u64) -> Vec<Value> {
        self.room_answers();
        self.session.on_time(Instant::now() + Duration::from_millis(millis));
        self.room_answers();
        let out = std::mem::take(&mut self.held);
        let of_form = out
            .into_iter()
            .filter(|frame| frame["key"] == form && frame["form"] != "focus" && frame["form"] != "record");
        let bare = of_form.map(|mut frame| {
            let fields = frame.as_object_mut().unwrap();
            // of which screen it is said is told in form_chance.rs
            ["tab", "key", "load"]
                .iter()
                .for_each(|name| drop(fields.remove(*name)));
            if fields["form"] == "join" {
                fields.remove("no");
            }
            frame
        });
        bare.collect()
    }

    fn told(&mut self, message: Value) {
        self.told_of("k1", message);
    }

    fn told_of(&mut self, form: &str, mut message: Value) {
        message["tab"] = json!(self.tab);
        message["key"] = json!(form);
        self.push(message);
    }

    fn push(&mut self, message: Value) {
        self.session.on_push(&Push {
            topic: WATCH_TOPIC.to_string(),
            message,
            frame: true,
            ..Push::default()
        });
    }

    /// The answer to a join: the unsaved `values` of the draft, and the fields of which it had some that are saved now.
    fn joined(&mut self, values: Value, saved: &[&str]) {
        self.joined_of("k1", values, saved);
    }

    fn joined_of(&mut self, form: &str, values: Value, saved: &[&str]) {
        let fields = json!({ "memo": "long", "name": "text", "due": "date YYYY-MM-DD", "at": "instant YYYY-MM-DD HH:mm", "customer": "choice" });
        let answer = json!({ "form": "joined", "fields": fields, "values": values, "saved": saved, "peers": [["m2", ""]],
            "saving": null, "draft": "1", "old": false });
        self.joined_as(form, answer);
    }

    fn joined_as(&mut self, form: &str, answer: Value) {
        let memo = ["values", "kept"].iter().find_map(|of| answer.get(*of)?.get("memo"));
        let part = |memo: &Value, at: usize| memo[at].as_str().unwrap().to_string();
        match memo {
            Some(memo) => drop(self.memos.insert(form.to_string(), (part(memo, 0), part(memo, 1)))),
            None => drop(self.memos.remove(form)),
        }
        self.told_of(form, answer);
        self.settles();
    }

    fn ana(&mut self, field: &str, value: &str, version: &str) {
        if field == "memo" {
            self.memos
                .insert("k1".to_string(), (value.to_string(), version.to_string()));
        }
        self.told(json!({ "form": "set", "field": field, "value": value, "version": version, "by": "m2" }));
        self.settles();
    }

    fn ana_saved(&mut self, fields: Value) {
        self.told(json!({ "form": "saved", "ok": true, "by": "m2", "fields": fields }));
    }

    /// The last change that was sent is in the draft now, under `version`.
    fn acked(&mut self, sent: &Value, version: &str) {
        if sent["field"] == "memo" {
            let text = match sent.get("line") {
                Some(line) => texts_of(line).pop().unwrap(),
                None => edited(&self.memos["k1"].0, &sent["edit"]),
            };
            self.memos.insert("k1".to_string(), (text, version.to_string()));
        }
        self.told(json!({ "form": "ack", "field": sent["field"], "no": sent["no"], "version": version }));
    }

    /// The same, where the others typed too: the draft has `text`.
    fn answered(&mut self, sent: &Value, version: &str, text: &str) {
        self.memos
            .insert("k1".to_string(), (text.to_string(), version.to_string()));
        self.told(json!({ "form": "ack", "field": "memo", "no": sent["no"], "version": version, "value": text }));
    }

    /// The connection was gone and is there again; Ben asks to be let in anew.
    fn reconnected(&mut self) {
        self.push(json!({ "watch": "open" }));
        assert_eq!(self.sent(400), [join()]);
    }

    /// The question about a field both typed in: whose text is which.
    fn question(&self) -> Option<(String, String)> {
        match self.session.top_overlay() {
            Some(Overlay::Confirm(confirm)) => match &confirm.kind {
                ConfirmKind::Changed(field) => Some((field.mine.clone(), field.theirs.clone())),
                _ => None,
            },
            _ => None,
        }
    }

    fn asked_to_leave(&self) -> bool {
        matches!(self.session.top_overlay(), Some(Overlay::Confirm(confirm)) if confirm.kind == ConfirmKind::Leave)
    }

    /// Answer the question on leaving with the choice that many to the right of Stay.
    fn answer(&mut self, right: usize) {
        for _ in 0..right {
            self.press(Key::Right);
        }
        self.press(Key::Enter);
    }
}

/// To discard the user's own edits puts nothing over what the others typed, though the next screen is slow to come.
#[test]
fn discard_leaves_the_others_text_alone() {
    let mut ben = Ben::together(json!({ "name": ["Wall", "1-2"], "memo": ["One two", "2-2"] }));
    ben.typed("F.due", "2026-01-05");
    let sent = ben.sent(300);
    assert_eq!(sent.len(), 1, "{sent:?}");
    ben.acked(&sent[0], "3-1");
    ben.session.focus_key("Next");
    ben.press(Key::Enter);
    assert!(ben.asked_to_leave());
    ben.press(Key::Right);
    ben.session.on_key(&KeyPress::plain(Key::Enter));
    assert_eq!(ben.sent(300), [json!({ "form": "leave" })]);

    // one in a dialog, which closes as the user goes
    let mut ben = Ben::new();
    ben.session.focus_key("Edit");
    ben.press(Key::Enter);
    ben.alt_e();
    assert_eq!(ben.sent_of("k2", 0), [join()]);
    ben.joined_of("k2", json!({ "memo": ["One two", "2-2"] }), &[]);
    ben.typed("E.name", "!");
    assert_eq!(ben.sent_of("k2", 300).len(), 1);
    ben.session.on_key(&KeyPress::with_alt(Key::Left));
    assert!(ben.asked_to_leave());
    ben.press(Key::Right);
    ben.session.on_key(&KeyPress::plain(Key::Enter));
    assert_eq!(ben.sent_of("k2", 300), [json!({ "form": "leave" })]);
}

/// Where Esc asks about the edits it does so for the user's own alone, and to discard them gives none back of the others'.
#[test]
fn esc_asks_about_the_users_own_edits_alone() {
    let mut ben = Ben::together(json!({ "name": ["Wall", "1-2"] }));
    ben.session.set_key_scheme_override(Some(KeyScheme::Classic));
    ben.typed("F.name", "");
    for _ in 0..3 {
        ben.press(Key::Escape);
        assert!(!ben.asked_to_leave());
    }
    ben.typed("F.due", "2026-01-05");
    ben.sent(300);
    ben.press(Key::Escape);
    assert!(ben.asked_to_leave());
    ben.answer(1);
    assert_eq!((ben.shows("F.due"), ben.shows("F.name")), ("", "Fence"));
    assert_eq!(ben.sent(300), [json!({ "form": "leave" })]);
    assert!(ben.sent(900).is_empty() && !ben.session.any_dirty());
}

/// A date goes to the others when it is one: half of it would come back from a browser's control with its blanks.
#[test]
fn a_date_goes_out_whole() {
    let mut ben = Ben::together(json!({}));
    ben.typed("F.due", "2026-1");
    assert!(ben.sent(300).is_empty());
    ben.cleared("F.due");
    ben.typed("F.due", "2026-10-05");
    let sent = ben.sent(300);
    assert_eq!((sent.len(), &sent[0]["value"]), (1, &json!("2026-10-05")), "{sent:?}");
    ben.acked(&sent[0], "1-1");
    ben.cleared("F.due");
    assert_eq!(ben.sent(300)[0]["value"], "");
}

/// What the others typed is not the user's, who sends none of it when they are back after it was saved: neither after a
/// lost connection nor after they left. What they typed themselves meanwhile goes to where it belongs.
#[test]
fn coming_back_sends_only_what_the_user_typed() {
    for lost in [true, false] {
        let mut ben = Ben::together(json!({}));
        ben.ana("memo", "One two", "2-2");
        ben.ana("name", "Wall", "3-2");
        assert_eq!((ben.shows("F.memo"), ben.shows("F.name")), ("One two", "Wall"));
        assert!(ben.sent(300).is_empty());
        if lost {
            ben.typed("F.memo", "!");
            ben.reconnected();
        } else {
            ben.alt_e();
            assert_eq!(ben.sent(0), [json!({ "form": "leave" })]);
            ben.typed("F.memo", "!");
            ben.alt_e();
            assert_eq!(ben.sent(0), [join()]);
        }
        // Ana saved it all, and more since
        ben.server.set("name", "Gate");
        ben.joined(json!({}), &["memo", "name"]);
        let sent = ben.sent(300);
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(change(&sent[0]), ("One two".to_string(), json!([[7, 0, "!"]])));
        // what she saved is no edit of anyone's: the form takes the record as it is now
        assert!(!ben.session.is_dirty("F.name"));
        ben.session.run_now(&ben.server);
        assert_eq!((ben.shows("F.name"), ben.shows("F.memo")), ("Gate", "One two!"));
    }
}

/// A text the user typed in stays theirs with what others put beside it, until it is saved, by whomever.
#[test]
fn a_text_of_both_is_the_users_until_it_is_saved() {
    let mut ben = Ben::together(json!({}));
    ben.typed("F.memo", " two");
    let sent = ben.sent(300);
    ben.acked(&sent[0], "2-1");
    ben.ana("memo", "Zero, One two", "3-2");
    ben.session.focus_key("Next");
    ben.press(Key::Enter);
    assert!(ben.asked_to_leave(), "his words are in it");
    ben.answer(0);
    ben.server.set("memo", "Zero, One two");
    ben.ana_saved(json!({ "memo": "3-2" }));
    assert!(!ben.session.any_dirty());
}

/// A draft that is no more, as after all left it for a while, has what the user typed again, and not what the others did.
#[test]
fn a_draft_that_is_gone_gets_the_users_own_text_again() {
    let mut ben = Ben::together(json!({}));
    ben.ana("name", "Wall", "2-2");
    ben.typed("F.memo", " two");
    let sent = ben.sent(300);
    ben.acked(&sent[0], "3-1");
    ben.reconnected();
    let fields = json!({ "memo": "long", "name": "text" });
    let gone = json!({ "form": "joined", "fields": fields, "values": {}, "saved": [], "peers": [], "saving": null, "draft": "5", "old": false });
    ben.joined_as("k1", gone);
    let sent = ben.sent(300);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(change(&sent[0]), ("One".to_string(), json!([[3, 0, " two"]])));
    // hers goes with the draft, and she sends it again when she has it still
    assert_eq!((ben.shows("F.name"), ben.session.is_dirty("F.name")), ("Fence", false));
}

/// A screen read again between leaving and coming back holds what the others saved: that is not put in a second time.
#[test]
fn a_text_read_again_is_not_doubled() {
    let mut ben = Ben::together(json!({}));
    ben.alt_e();
    ben.sent(0);
    ben.server.set("memo", "One two");
    ben.press(Key::F(5));
    assert_eq!(ben.shows("F.memo"), "One two");
    ben.alt_e();
    assert_eq!(ben.sent(0), [join()]);
    ben.joined(json!({ "memo": ["One two three", "5-2"] }), &[]);
    assert_eq!(ben.shows("F.memo"), "One two three");
    assert!(ben.sent(300).is_empty());
}

/// What is typed in a short field while the connection is down is sent when it is back, and when another typed there too
/// the user is asked.
#[test]
fn a_name_typed_without_a_connection_is_kept() {
    for (draft, asked) in [("Wall", false), ("Hedge", true)] {
        let mut ben = Ben::together(json!({}));
        ben.cleared("F.name");
        ben.typed("F.name", "Wall");
        let sent = ben.sent(300);
        ben.acked(sent.last().unwrap(), "2-1");
        // two changes that did not arrive
        ben.typed("F.name", "a");
        assert_eq!(ben.sent(300).len(), 1);
        ben.typed("F.name", "ce");
        assert_eq!(ben.sent(300).len(), 1);
        ben.reconnected();
        ben.joined(json!({ "name": [draft, "3-2"] }), &[]);
        if asked {
            assert_eq!(ben.question(), Some(("Wallace".to_string(), "Hedge".to_string())));
            ben.press(Key::Enter);
        }
        assert_eq!((ben.question(), ben.shows("F.name")), (None, "Wallace"));
        assert_eq!(ben.sent(300)[0]["value"], "Wallace");
    }
}

/// What was typed in a row of a list goes with the row's record. When that is not shown it is kept apart, and none of it
/// is in another row.
#[test]
fn what_was_typed_in_a_row_goes_with_its_record() {
    let mut ben = Ben::new();
    ben.session.focus_key("L");
    ben.press(Key::Down);
    ben.press(Key::Down);
    ben.press(Key::Char('e'));
    ben.typed("L.quantity.2", "7");
    // another deleted the first row, and changed what the second has
    *ben.server.items.lock().unwrap() = vec![("B", "5"), ("C", "3")];
    ben.press(Key::F(5));
    assert_eq!(ben.question(), None);
    assert_eq!((ben.shows("L.quantity.0"), ben.shows("L.quantity.1")), ("5", "37"));
    assert_eq!(ben.session.top_overlay(), Some(&Overlay::Row("L".to_string(), 1)));

    // another changed the one typed in
    *ben.server.items.lock().unwrap() = vec![("B", "5"), ("D", "6"), ("C", "4")];
    ben.press(Key::F(5));
    assert_eq!(ben.question(), Some(("37".to_string(), "4".to_string())));
    ben.press(Key::Enter);
    assert_eq!((ben.shows("L.quantity.1"), ben.shows("L.quantity.2")), ("6", "37"));

    // the next page, and back
    *ben.server.items.lock().unwrap() = vec![("E", "8"), ("F", "8"), ("G", "8")];
    ben.press(Key::F(5));
    assert!(ben.session.message().contains("37"), "{}", ben.session.message());
    assert_eq!((ben.question(), ben.shows("L.quantity.2")), (None, "8"));
    assert!(!matches!(ben.session.top_overlay(), Some(Overlay::Row(..))));
    *ben.server.items.lock().unwrap() = vec![("C", "4"), ("H", "8")];
    ben.press(Key::F(5));
    assert_eq!((ben.shows("L.quantity.0"), ben.shows("L.quantity.1")), ("37", "8"));
}

/// To close a dialog leaves its form, and what the others typed there is not the user's to be asked about.
#[test]
fn a_closed_dialog_keeps_the_users_own_text_alone() {
    let mut ben = Ben::new();
    ben.session.focus_key("Edit");
    ben.press(Key::Enter);
    ben.alt_e();
    assert_eq!(ben.sent_of("k2", 0), [join()]);
    ben.joined_of(
        "k2",
        json!({ "name": ["Wall", "1-2"], "memo": ["One two", "2-2"] }),
        &[],
    );
    ben.typed("E.memo", "!");
    let sent = ben.sent_of("k2", 300);
    ben.told_of(
        "k2",
        json!({ "form": "ack", "field": "memo", "no": sent[0]["no"], "version": "3-1" }),
    );
    ben.press(Key::Escape);
    assert_eq!(ben.sent_of("k2", 300), [json!({ "form": "leave" })]);
    assert!(!ben.session.is_dirty("E.name"));
    assert_eq!(ben.shows("E.memo"), "One two!");

    ben.session.focus_key("Edit");
    ben.press(Key::Enter);
    assert_eq!(ben.sent_of("k2", 0), [join()]);
    ben.joined_of(
        "k2",
        json!({ "name": ["Wall street", "4-2"], "memo": ["One two! three", "5-2"] }),
        &[],
    );
    assert_eq!((ben.question(), ben.shows("E.name")), (None, "Wall street"));
    assert_eq!(ben.shows("E.memo"), "One two! three");
    assert!(ben.sent_of("k2", 300).is_empty());
}

/// A save goes when all that was typed is in the draft, so the server is told of all of it that it is saved.
#[test]
fn a_save_is_of_all_that_was_typed() {
    let mut ben = Ben::together(json!({}));
    *ben.server.goes_to.lock().unwrap() = PATH;
    ben.typed("F.memo", " two");
    let first = ben.sent(300);
    ben.typed("F.memo", " three");
    ben.typed("F.name", "s");
    ben.session.focus_key("F.save");
    ben.press(Key::Enter);
    let sent = ben.sent(0);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(
        (&sent[0]["value"], &sent[1]["form"]),
        (&json!("Fences"), &json!("saving"))
    );
    assert!(ben.server.saved.lock().unwrap().is_empty(), "the memo is on its way");
    ben.acked(&sent[0], "2-1");
    ben.acked(&first[0], "3-1");
    let rest = ben.sent(0);
    assert_eq!(change(&rest[0]).1, json!([[7, 0, " three"]]));
    ben.acked(&rest[0], "4-1");
    let mut said = ben.sent(0);
    ben.session.run_now(&ben.server);
    said.extend(ben.sent(300));
    assert_eq!(ben.server.saved.lock().unwrap()[0].1["memo"], "One two three");
    assert!(
        said.iter()
            .any(|one| one["form"] == "saved" && one["fields"] == json!({ "name": "2-1" })),
        "{said:?}"
    );
    assert_eq!(
        ben.records["k1"], "One two three",
        "the room is told that the record has it"
    );
}

/// With no answer from the draft a save goes all the same, and what it saved is not put back when the draft, which has
/// only what came before it, is there again.
#[test]
fn a_draft_from_before_a_save_does_not_come_back() {
    let mut ben = Ben::together(json!({}));
    *ben.server.goes_to.lock().unwrap() = PATH;
    ben.typed("F.name", "s");
    let sent = ben.sent(300);
    ben.acked(&sent[0], "2-1");
    ben.typed("F.name", "!");
    ben.typed("F.memo", " two");
    ben.sent(300);
    ben.session.focus_key("F.save");
    ben.press(Key::Enter);
    ben.sent(3000);
    ben.session.run_now(&ben.server);
    assert_eq!(ben.server.saved.lock().unwrap()[0].1["name"], "Fences!");
    ben.push(json!({ "watch": "open" }));
    ben.sent(400);
    // of the name the draft has what was there before the last change, of the memo what Ana typed since too
    ben.joined(json!({ "name": ["Fences", "2-1"], "memo": ["One three", "4-2"] }), &[]);
    assert_eq!(ben.shows("F.name"), "Fences!");
    let sent = ben.sent(300);
    assert!(
        sent.contains(&json!({ "form": "saved", "ok": true, "fields": { "name": "2-1" } })),
        "{sent:?}"
    );
    assert_eq!(ben.question(), None);
}

/// A save while the user is not back in the room yet is told to the others when they are: what the draft has from before it
/// goes over nothing that was saved, whether the screen or the draft comes first.
#[test]
fn a_save_without_the_room_is_told_later() {
    for screen_first in [true, false] {
        let mut ben = Ben::together(json!({}));
        *ben.server.goes_to.lock().unwrap() = PATH;
        ben.typed("F.name", "s");
        let sent = ben.sent(300);
        ben.acked(&sent[0], "2-1");
        ben.push(json!({ "watch": "open" }));
        ben.typed("F.name", "!");
        ben.session.focus_key("F.save");
        ben.session.on_key(&KeyPress::plain(Key::Enter));
        assert!(
            ben.session.take_requests().is_empty(),
            "what the others typed meanwhile goes with it"
        );
        assert_eq!(ben.sent(400), [join()]);
        // but it does not wait long for the room
        ben.sent(6000);
        let requests = ben.session.take_requests();
        assert_eq!(requests.len(), 1);
        let draft = json!({ "name": ["Fences", "2-1"] });
        if !screen_first {
            ben.joined(draft.clone(), &[]);
        }
        let reply = ben.server.answer(&requests[0]);
        ben.session.on_reply(requests[0].id, reply);
        ben.session.run_now(&ben.server);
        let mut sent = ben.sent(400);
        if screen_first {
            ben.joined(draft, &[]);
        }
        assert_eq!((ben.shows("F.name"), ben.question()), ("Fences!", None));
        sent.extend(ben.sent(300));
        sent.retain(|frame| frame["form"] == "set");
        assert_eq!((sent.len(), &sent[0]["value"]), (1, &json!("Fences!")), "{sent:?}");
        ben.acked(&sent[0], "3-1");
        let said = ben.sent(300);
        let saved = said.iter().rev().find(|frame| frame["form"] == "saved");
        assert_eq!(
            saved.map(|frame| &frame["fields"]["name"]),
            Some(&json!("3-1")),
            "{said:?}"
        );
    }
}

/// A text that is too long to share is saved with what the draft has of it, which does not come back.
#[test]
fn a_text_too_long_to_share_is_saved() {
    let mut ben = Ben::together(json!({ "memo": ["One. Notes:", "1-2"] }));
    ben.session
        .set_buffer("F.memo", format!("One. Notes:{}", " word".repeat(5000)));
    let refused = |ben: &mut Ben| {
        let sent = ben.sent(5000);
        assert_eq!(sent.len(), 1, "{sent:?}");
        ben.told(json!({ "form": "ack", "field": "memo", "no": sent[0]["no"], "refused": true }));
        assert!(ben.sent(5000).is_empty(), "not again and again");
    };
    refused(&mut ben);
    assert!(ben.session.message().contains("Memo"));
    ben.typed("F.memo", "!");
    refused(&mut ben);
    ben.session.focus_key("F.save");
    ben.press(Key::Enter);
    ben.sent(3000);
    ben.session.run_now(&ben.server);
    let all = format!("One. Notes:{}!", " word".repeat(5000));
    assert_eq!(ben.server.saved.lock().unwrap()[0].1["memo"], all);
    ben.push(json!({ "watch": "open" }));
    ben.sent(400);
    ben.told(json!({ "form": "joined", "fields": { "memo": "long" }, "values": { "memo": ["One. Notes:", "1-2"] }, "saved": [],
        "peers": [], "saving": null, "draft": "1", "old": false }));
    assert_eq!((ben.shows("F.memo"), ben.question()), (all.as_str(), None));
}

/// What was typed without a connection goes in the text the others saved meanwhile, though the server made another text of the
/// change that was on its way than either of them had; a short field both typed in is asked about.
#[test]
fn what_was_typed_goes_in_what_the_others_saved() {
    let mut ben = Ben::together(json!({}));
    ben.typed("F.memo", " mine");
    let sent = ben.sent(300);
    ben.typed("F.memo", " more");
    ben.typed("F.name", "s");
    ben.reconnected();
    ben.told(json!({ "form": "joined", "fields": { "memo": "long", "name": "text" }, "values": {}, "saved": ["memo", "name"],
        "kept": { "memo": ["his One mine", "4-2"], "name": ["Gate", "5-2"] }, "draft": "1", "peers": [], "saving": null }));
    let again = ben.sent(300);
    let line = &again[0]["line"];
    assert_eq!(texts_of(line), ["One", "One mine", "One mine more"], "{again:?}");
    assert_eq!(line[1][0], sent[0]["no"], "the room knows it by its name");
    ben.answered(&again[0], "6-1", "his One mine more");
    assert_eq!(ben.shows("F.memo"), "his One mine more");
    assert_eq!(ben.question(), Some(("Fences".to_string(), "Gate".to_string())));
}

/// Of a draft that is gone, as the server was started again, who is back first gives the next one all that their form has,
/// and what the others have of it too is there once.
#[test]
fn a_draft_that_is_gone_is_made_again_of_what_each_has() {
    let joined = |draft: &str, values: Value| {
        json!({ "form": "joined", "fields": { "memo": "long" }, "values": values, "saved": [], "kept": {}, "arrived": null, "draft": draft,
            "peers": [], "saving": null })
    };
    let mut ben = Ben::new();
    ben.alt_e();
    ben.sent(0);
    ben.joined_as("k1", joined("1", json!({})));
    ben.ana("memo", "One two", "2-2");
    ben.reconnected();
    ben.joined_as("k1", joined("5", json!({})));
    let sent = ben.sent(300);
    assert_eq!(
        change(&sent[0]),
        ("One".to_string(), json!([[3, 0, " two"]])),
        "{sent:?}"
    );
    ben.acked(&sent[0], "6-1");
    ben.typed("F.memo", " three");
    ben.reconnected();
    ben.joined_as("k1", joined("8", json!({ "memo": ["Now One two", "9-2"] })));
    let sent = ben.sent(300);
    assert_eq!(texts_of(&sent[0]["line"]), ["One", "One two", "One two three"]);
    ben.answered(&sent[0], "10-1", "Now One two three");
    assert_eq!(ben.shows("F.memo"), "Now One two three");
    assert!(ben.sent(300).is_empty());
}

/// The screen was read again after Ben asked to be in the room: the answer is of the one before, and may lack what the record
/// has now. He asks again, and the form shows no draft before that is answered.
#[test]
fn an_answer_for_a_screen_read_again_since_is_asked_for_once_more() {
    let mut ben = Ben::new();
    ben.alt_e();
    ben.session.on_time(Instant::now());
    let number = |frames: Vec<Value>| {
        let mut joins = frames.into_iter().filter(|frame| frame["form"] == "join");
        joins.next().map(|join| join["no"].clone())
    };
    let first = number(ben.session.take_frames()).unwrap();
    ben.server.set("memo", "One new");
    ben.press(Key::F(5));
    ben.session.run_now(&ben.server);
    assert_eq!(ben.shows("F.memo"), "One new");
    let answer = |no: &Value, old: bool, values: Value| {
        json!({ "form": "joined", "fields": { "memo": "long" }, "values": values, "saved": [], "kept": {}, "arrived": null, "draft": "1",
            "peers": [], "saving": null, "old": old, "join": no })
    };
    ben.told(answer(&first, true, json!({ "memo": ["One two", "2-2"] })));
    assert_eq!(ben.shows("F.memo"), "One new");
    ben.session.on_time(Instant::now());
    let second = number(ben.session.take_frames()).expect("asked again");
    assert_ne!(first, second);
    ben.joined_as("k1", answer(&second, true, json!({ "memo": ["One new two", "3-2"] })));
    assert_eq!(ben.shows("F.memo"), "One new two", "once");
}

/// Half a date typed as the save of the empty field was on its way is no part of it.
#[test]
fn half_a_date_is_not_what_was_saved() {
    let mut ben = Ben::together(json!({}));
    ben.cleared("F.at");
    ben.session.focus_key("F.save");
    ben.press(Key::Enter);
    let sent = ben.sent(0);
    ben.acked(&sent[0], "2-1");
    let requests = ben.session.take_requests();
    ben.typed("F.at", "2026-1");
    for request in requests {
        let reply = ben.server.answer(&request);
        ben.session.on_reply(request.id, reply);
    }
    ben.session.run_now(&ben.server);
    assert_eq!((ben.shows("F.at"), ben.session.is_dirty("F.at")), ("2026-1", true));
    // nor of another's
    ben.sent(300);
    ben.ana_saved(json!({ "at": "2-1" }));
    ben.sent(300);
    ben.session.run_now(&ben.server);
    assert_eq!((ben.shows("F.at"), ben.session.is_dirty("F.at")), ("2026-1", true));
}

/// The changes of a tab are numbered on over the screens it shows: the server knows its last by the number.
#[test]
fn changes_are_numbered_on() {
    let mut ben = Ben::together(json!({}));
    ben.typed("F.memo", " two");
    let first = ben.sent(300);
    ben.acked(&first[0], "2-1");
    ben.session.focus_key("Next");
    ben.press(Key::Enter);
    ben.answer(1);
    assert_eq!(ben.session.path(), "/apps/app/Other");
    ben.sent(300);
    std::thread::sleep(Duration::from_millis(2));
    ben.session.on_key(&KeyPress::with_alt(Key::Left));
    ben.session.run_now(&ben.server);
    if ben.sent(400).is_empty() {
        ben.alt_e();
        assert_eq!(ben.sent(0), [join()]);
    }
    ben.joined(json!({}), &[]);
    ben.typed("F.memo", "!");
    let sent = ben.sent(300);
    assert!(sent[0]["no"].as_u64() > first[0]["no"].as_u64(), "{first:?} {sent:?}");
}

/// A text changed in more places than are taken at once goes as one change, and one that is not taken stays the user's.
#[test]
fn a_text_changed_in_many_places_goes_out() {
    let old: Vec<String> = (0..400).map(|at| format!("old{at}")).collect();
    let new: Vec<String> = (0..400).map(|at| format!("new{at}")).collect();
    let mut ben = Ben::new();
    ben.server.set("memo", &old.join(" "));
    ben.press(Key::F(5));
    ben.alt_e();
    ben.sent(0);
    ben.joined(json!({}), &[]);
    ben.session.set_buffer("F.memo", new.join(" "));
    let sent = ben.sent(5000);
    assert_eq!(sent.len(), 1);
    assert_eq!(change(&sent[0]).1.as_array().unwrap().len(), 1);

    // refused: the others do not have it, which the user is told
    ben.told(json!({ "form": "ack", "field": "memo", "no": sent[0]["no"], "refused": true }));
    assert!(ben.session.message().contains("Memo"), "{}", ben.session.message());
    assert!(ben.sent(5000).is_empty(), "not again and again");
    ben.typed("F.memo", "!");
    let sent = ben.sent(5000);
    assert_eq!((sent.len(), change(&sent[0]).1.as_array().unwrap().len()), (1, 1));

    // one the server would not even read is not waited for
    ben.acked(&sent[0], "2-1");
    ben.session.set_buffer("F.memo", "long ".repeat(40_000));
    assert!(ben.sent(20_000).is_empty());
    assert!(ben.sent(20_000).is_empty());
    assert!(ben.session.message().contains("Memo"), "{}", ben.session.message());
    ben.session.set_buffer("F.memo", "short".to_string());
    assert_eq!(ben.sent(5000).len(), 1, "the next is sent again");
}

/// What a screen shows when it is read again is of the record: the user did not type it.
#[test]
fn a_screen_read_again_sends_nothing() {
    let mut ben = Ben::together(json!({}));
    ben.ana("due", "2026-01-05", "2-2");
    ben.server.set("name", "Gate");
    ben.server.set("memo", "One four");
    ben.press(Key::F(5));
    assert_eq!((ben.shows("F.name"), ben.shows("F.memo")), ("Gate", "One four"));
    assert_eq!(ben.shows("F.due"), "2026-01-05");
    assert!(ben.sent(300).is_empty());
    // the next change is made of what is shown now
    ben.typed("F.memo", "!");
    let sent = ben.sent(300);
    assert_eq!(change(&sent[0]).1, json!([[8, 0, "!"]]));
    // and one typed back to what it was goes out too
    ben.cleared("F.name");
    ben.typed("F.name", "Fence");
    assert_eq!(ben.sent(300)[0]["value"], "Fence");
}

/// Save, when leaving, saves the form the user typed in, not one that only the others did.
#[test]
fn save_on_leaving_is_of_the_users_own_form() {
    let mut ben = Ben::together(json!({ "name": ["Wall", "1-2"] }));
    ben.typed("G.comment", "Seen");
    ben.session.focus_key("Next");
    ben.press(Key::Enter);
    assert!(ben.asked_to_leave());
    ben.answer(2);
    let saved = ben.server.saved.lock().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(
        (saved[0].0.as_str(), saved[0].1["comment"].as_str()),
        ("/apps/app/Task/comment", "Seen")
    );
}

/// Nor one that only the others typed in when the user's own text is in no form: that of a row that is gone.
#[test]
fn save_on_leaving_leaves_the_others_form_alone() {
    let mut ben = Ben::together(json!({ "name": ["Wall", "1-2"] }));
    ben.session.focus_key("L");
    ben.press(Key::Char('e'));
    ben.typed("L.quantity.0", "7");
    *ben.server.items.lock().unwrap() = vec![("B", "2")];
    ben.press(Key::F(5));
    ben.session.focus_key("Next");
    ben.press(Key::Enter);
    assert!(ben.asked_to_leave());
    ben.answer(2);
    assert!(ben.server.saved.lock().unwrap().is_empty());
    assert_eq!(ben.session.path(), PATH);
}

/// Of two who save at nearly the same time each save goes, and one that is not sent after all does not hold the others.
#[test]
fn a_save_that_waits_goes_or_is_called_off() {
    for whole in [true, false] {
        let mut ben = Ben::together(json!({}));
        ben.typed("F.memo", " two");
        ben.session.focus_key("F.save");
        ben.press(Key::Enter);
        let sent = ben.sent(0);
        assert_eq!(sent.last(), Some(&json!({ "form": "saving" })), "{sent:?}");
        ben.told(json!({ "form": "saving", "by": "m2" }));
        if !whole {
            ben.typed("F.due", "2026-1");
        }
        ben.acked(&sent[0], "2-1");
        ben.session.run_now(&ben.server);
        assert_eq!(ben.server.saved.lock().unwrap().len(), usize::from(whole));
        let called_off = json!({ "form": "saved", "ok": false, "fields": {} });
        assert_eq!(ben.sent(0).contains(&called_off), !whole);
    }
}

/// While a save waits nothing else is submitted in its place, and it waits for another transition without asking the time.
#[test]
fn a_save_that_waits_is_not_dropped() {
    let mut ben = Ben::together(json!({}));
    ben.typed("G.comment", "Seen");
    ben.typed("F.memo", " two");
    ben.session.focus_key("F.save");
    ben.press(Key::Enter);
    ben.session.focus_key("G.save");
    ben.press(Key::Enter);
    assert!(ben.server.saved.lock().unwrap().is_empty());
    ben.session.focus_key("Start");
    ben.session.on_key(&KeyPress::plain(Key::Enter));
    let requests = ben.session.take_requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    ben.sent(3000);
    assert_eq!(ben.session.timer(&Timer::Together), None);
    let reply = ben.server.answer(&requests[0]);
    ben.session.on_reply(requests[0].id, reply);
    ben.sent(3000);
    ben.session.run_now(&ben.server);
    let saved = ben.server.saved.lock().unwrap();
    let urls: Vec<&str> = saved.iter().map(|(url, _)| url.as_str()).collect();
    assert_eq!(urls, ["/apps/app/Task/start", "/apps/app/Task/update"]);
    assert_eq!(saved[1].1["memo"], "One two");
}

/// What the user typed on during their own save is not someone else's change of it.
#[test]
fn typing_on_during_ones_own_save_asks_nothing() {
    let mut ben = Ben::together(json!({}));
    ben.typed("F.memo", " two");
    let sent = ben.sent(300);
    ben.acked(&sent[0], "2-1");
    ben.session.focus_key("F.save");
    ben.session.on_key(&KeyPress::plain(Key::Enter));
    // the save is on its way
    let requests = ben.session.take_requests();
    assert_eq!(requests.len(), 1);
    ben.session.focus_key("F.memo");
    ben.session.on_key(&KeyPress::plain(Key::End));
    for ch in " three".chars() {
        ben.session.on_key(&KeyPress::plain(Key::Char(ch)));
    }
    let reply = ben.server.answer(&requests[0]);
    ben.session.on_reply(requests[0].id, reply);
    ben.session.run_now(&ben.server);
    assert_eq!(ben.server.screens.lock().unwrap().len(), 2, "the screen is read again");
    assert_eq!(ben.question(), None);
    assert_eq!(ben.shows("F.memo"), "One two three");
    assert!(ben.session.is_dirty("F.memo"));
}

/// A screen read again before the user's own save was written has not what they saved: the room is not told that the record
/// has that older text still, which would take it out for all.
#[test]
fn a_screen_from_before_ones_own_save_is_not_told_after_it() {
    let mut ben = Ben::together(json!({}));
    ben.typed("F.memo", " two");
    let sent = ben.sent(300);
    ben.acked(&sent[0], "2-1");
    ben.session.focus_key("F.save");
    ben.session.on_key(&KeyPress::plain(Key::Enter));
    let save = ben.session.take_requests().remove(0);
    ben.session.on_key(&KeyPress::plain(Key::F(5)));
    let screen = ben.session.take_requests().remove(0);
    let reply = ben.server.answer(&screen);
    ben.session.on_reply(screen.id, reply);
    ben.session.focus_key("F.memo");
    ben.session.on_key(&KeyPress::plain(Key::End));
    for ch in " three".chars() {
        ben.session.on_key(&KeyPress::plain(Key::Char(ch)));
    }
    let reply = ben.server.answer(&save);
    ben.session.on_reply(save.id, reply);
    // the screen that the save asked for is on its way
    ben.session.take_frames();
    ben.push(json!({ "watch": "open" }));
    ben.sent(400);
    ben.told(json!({ "form": "joined", "fields": { "memo": "long" }, "values": { "memo": ["One two", "2-1"] }, "saved": [], "peers": [],
        "saving": null, "draft": "1", "old": false }));
    ben.session.take_frames();
    ben.session.on_time(Instant::now() + Duration::from_millis(300));
    let told = ben.session.take_frames();
    let memo = told.iter().find(|frame| frame["field"] == "memo").unwrap();
    assert_eq!(
        texts_of(&memo["line"]).last().map(String::as_str),
        Some("One two three")
    );
    assert!(memo.get("shows").is_none(), "{memo}");
    assert_eq!(ben.shows("F.memo"), "One two three");
}

/// A date with no time is one at midnight, as when it is saved: it goes to the others, and a question about it shows it.
#[test]
fn a_date_alone_is_the_users_answer() {
    let mut ben = Ben::new();
    ben.cleared("F.at");
    ben.typed("F.at", "2026-01-05");
    ben.alt_e();
    ben.sent(0);
    ben.joined(json!({ "at": [1_767_776_400_000_i64, "1-2"] }), &[]);
    assert_eq!(
        ben.question(),
        Some(("2026-01-05".to_string(), "2026-01-07 09:00".to_string()))
    );
    ben.press(Key::Enter);
    assert_eq!(ben.shows("F.at"), "2026-01-05");
    let sent = ben.sent(300);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        (&sent[0]["field"], &sent[0]["value"]),
        (&json!("at"), &json!(1_767_571_200_000_i64))
    );
}

/// Another's save does not take the user back from the screen they are going to.
#[test]
fn anothers_save_leaves_a_screen_on_its_way_alone() {
    let mut ben = Ben::together(json!({ "name": ["Wall", "1-2"] }));
    ben.session.focus_key("Next");
    ben.session.on_key(&KeyPress::plain(Key::Enter));
    let requests = ben.session.take_requests();
    assert_eq!(requests.len(), 1);
    ben.ana_saved(json!({ "name": "1-2" }));
    ben.sent(300);
    let reply = ben.server.answer(&requests[0]);
    ben.session.on_reply(requests[0].id, reply);
    ben.sent(300);
    ben.session.run_now(&ben.server);
    assert_eq!(ben.session.path(), "/apps/app/Other");
    let screens = ben.server.screens.lock().unwrap();
    assert_eq!(screens.len(), 2, "each is read once: {screens:?}");
}

/// What another chooses in a drop-down that searches at the server is shown by its label, as is what the question about it says.
#[test]
fn anothers_choice_of_a_searched_value_shows_its_label() {
    let mut ben = Ben::together(json!({}));
    assert_eq!(ben.label("F.customer"), "Customer 1");
    ben.ana("customer", "C7", "1-2");
    ben.session.run_now(&ben.server);
    assert_eq!((ben.shows("F.customer"), ben.label("F.customer")), ("C7", "Customer 7"));
    // also after the screen was read again
    ben.press(Key::F(5));
    assert_eq!((ben.shows("F.customer"), ben.label("F.customer")), ("C7", "Customer 7"));
    assert!(ben.sent(300).is_empty());

    let mut ben = Ben::new();
    ben.session.set_buffer("F.customer", "C1x".to_string());
    ben.alt_e();
    ben.sent(0);
    ben.joined(json!({ "customer": ["C8", "1-2"] }), &[]);
    ben.session.run_now(&ben.server);
    assert_eq!(ben.question().map(|(_, theirs)| theirs), Some("Customer 8".to_string()));
}

/// A terminal whose page was closed is not at the record: it leaves the others with what was typed, and comes back with the
/// page. In a page that is only out of view the user is not among the people, and the form goes on.
#[test]
fn a_terminal_in_no_window_is_not_there() {
    let visible = |ben: &mut Ben| {
        let said = ben.session.take_frames().into_iter().rev();
        said.filter(|frame| frame["watch"] == "live")
            .find_map(|frame| frame["visible"].as_bool())
    };
    let mut ben = Ben::together(json!({}));
    ben.session.set_window(Window::Hidden);
    assert_eq!(visible(&mut ben), Some(false));
    ben.ana("name", "Wall", "1-2");
    assert_eq!(ben.shows("F.name"), "Wall");
    ben.session.set_window(Window::Shown);
    assert_eq!(visible(&mut ben), Some(true));

    ben.typed("F.memo", " two");
    ben.session.set_window(Window::Gone);
    let sent = ben.sent(0);
    assert_eq!(
        (sent.len(), &sent[0]["field"], &sent[1]),
        (2, &json!("memo"), &json!({ "form": "leave" }))
    );
    assert!(ben.sent(60_000).is_empty(), "it does not come back by itself");
    assert!(ben.session.timer(&Timer::Together).is_none());
    ben.session.set_window(Window::Shown);
    assert_eq!(ben.sent(400), [join()]);
    ben.joined_as("k1", json!({ "form": "joined", "fields": { "memo": "long", "name": "text" }, "values": { "memo": ["One two", "3-1"], "name": ["Gate", "4-2"] },
        "saved": [], "peers": [["m2", ""]], "saving": null, "draft": "1" }));
    assert_eq!((ben.shows("F.memo"), ben.shows("F.name")), ("One two", "Gate"));
    assert_eq!(ben.question(), None);
    // the answer to that text was not heard: it goes again by its name
    let again = ben.sent(300);
    assert_eq!(again.len(), 1, "{again:?}");
    let name = |line: &Value| line.as_array().unwrap().last().unwrap()[0].clone();
    assert_eq!(name(&again[0]["line"]), sent[0]["no"]);
    ben.acked(&again[0], "3-1");
    assert_eq!(ben.shows("F.memo"), "One two");
    assert!(ben.sent(300).is_empty());
}
