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
//! What the terminal says changed (docs/logic/Entity-Watch.md, "The terminal"): only what someone else changed, by the right
//! name, and never what F5 cannot read. The screens here are a tab of a task, its header above it with a dialog that loads its
//! own body, and a dialog of the shell (quick create, the tray).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use moqui_tui::{
    Choice, ConfirmKind, Key, KeyPress, LinkCall, LinkError, Locale, Look, Mark, Overlay, Push, Reply, ScreenLink,
    ScreenModel, Session, ShellAction, ShellInfo, TabAsk, TransitionOutcome, Watched, WATCH_TOPIC,
};
use serde_json::{json, Value};

const HEADER: &str = "/apps/app/Task";
const TAB: &str = "/apps/app/Task/Edit";

/// What of the screens may change.
#[derive(Clone)]
struct Data {
    /// The name in the header's dialog and in the shell's.
    name: &'static str,
    /// A title in the tab.
    title: &'static str,
    /// The date and time a field of the tab starts with.
    from: String,
    /// The view of its list that the user chose last.
    view: &'static str,
    /// How long ago something was, as the user reads it.
    ago: &'static str,
    /// Who changed the task last.
    changer: &'static str,
}

struct Server {
    data: Mutex<Data>,
    /// The words for a time ago in the user's language.
    ago_words: Vec<String>,
    asked: Mutex<Vec<(LinkCall, TabAsk)>>,
    saved: Mutex<usize>,
}

impl Server {
    fn new() -> Self {
        Self {
            data: Mutex::new(Data {
                name: "Fence",
                title: "One",
                from: "2026-01-02 03:04".to_string(),
                view: "list",
                ago: "",
                changer: "Ana",
            }),
            ago_words: Vec::new(),
            asked: Mutex::default(),
            saved: Mutex::default(),
        }
    }

    fn set(&self, change: impl FnOnce(&mut Data)) {
        change(&mut self.data.lock().unwrap());
    }

    fn text(&self, call: &LinkCall) -> String {
        let mut document = self.document(call);
        document["ago"] = json!(self.ago_words);
        document.to_string()
    }

    fn document(&self, call: &LinkCall) -> Value {
        let data = self.data.lock().unwrap().clone();
        let named = |form: &str| {
            json!({ "t": "form", "id": form, "name": form, "transitionUrl": "/apps/app/Task/update", "writes": true, "c": [
                { "t": "field", "id": format!("{form}.name"), "name": "name", "title": "Name", "w": { "kind": "textLine", "value": data.name } },
                { "t": "field", "id": format!("{form}.save"), "name": "save", "title": "Save", "w": { "kind": "submit", "text": "Save" } }] })
        };
        let screen = |path: &str| {
            let list: Vec<&str> = path.split('/').skip(1).collect();
            json!({ "path": path, "pathList": list, "title": "Task" })
        };
        match call {
            LinkCall::Parent { .. } => json!({ "v": 1, "screen": screen(HEADER), "c": [
                { "t": "dynamicDialog", "id": "Map", "url": "/map", "button": "Map", "title": "Map" }] }),
            LinkCall::Fragment { .. } => json!({ "v": 1, "screen": screen(HEADER), "c": [named("N")] }),
            LinkCall::Level { parameters, .. } => json!({ "v": 1, "screen": screen(TAB), "c": [
                { "t": "text", "id": "title", "text": data.title },
                { "t": "text", "id": "ago", "text": format!("Seen {}", data.ago) },
                { "t": "form", "id": "F", "name": "F", "transitionUrl": "/apps/app/Task/update", "writes": true, "c": [
                    { "t": "field", "id": "F.from", "name": "from", "title": "From Date",
                        "w": { "kind": "dateTime", "type": "date-time", "format": "yyyy-MM-dd HH:mm", "value": data.from } }] },
                { "t": "formList", "id": "L", "name": "L", "columns": [{ "title": "Item" }], "rows": [{ "id": "0", "cells": ["A"] }],
                    "views": { "formId": "L", "chosen": data.view },
                    "paging": { "index": 0, "size": parameters.get("pageSize").and_then(|size| size.parse().ok()).unwrap_or(20), "count": 1 } },
                { "t": "text", "id": "wide", "text": if parameters.contains_key("_uiType") { "narrow" } else { "wide" } }] }),
            _ => json!({}),
        }
    }

    fn model(&self, call: &LinkCall) -> Result<ScreenModel, LinkError> {
        let text = self.text(call);
        let mut model = ScreenModel::from_json(&text).map_err(LinkError::Model)?;
        model.watched = Some(Box::new(watched(&text)));
        Ok(model)
    }

    /// The tab, the scope and the load of the part whose request's kind is `kind`, loaded last.
    fn part(&self, kind: fn(&LinkCall) -> bool) -> (String, String, u64) {
        let asked = self.asked.lock().unwrap();
        let (_, tab) = asked.iter().rev().find(|(call, _)| kind(call)).expect("a request");
        let parts: Vec<&str> = tab.header.split(';').collect();
        (parts[0].to_string(), parts[2].to_string(), parts[3].parse().unwrap())
    }

    fn looks(&self) -> usize {
        self.asked.lock().unwrap().iter().filter(|(_, tab)| tab.check).count()
    }
}

fn watched(text: &str) -> Watched {
    Watched {
        mark: Mark::Watched,
        look: Look::of(text),
    }
}

impl ScreenLink for Server {
    fn level(&self, path: &str, parameters: &BTreeMap<String, String>) -> Result<ScreenModel, LinkError> {
        let (path, parameters) = (path.to_string(), parameters.clone());
        self.model(&LinkCall::Level { path, parameters })
    }

    fn transition(
        &self,
        _url: &str,
        _method: &str,
        _fields: &BTreeMap<String, String>,
    ) -> Result<TransitionOutcome, LinkError> {
        *self.saved.lock().unwrap() += 1;
        Ok(TransitionOutcome::saved("Saved"))
    }

    fn json(&self, _url: &str, _method: &str, _parameters: &BTreeMap<String, String>) -> Result<Value, LinkError> {
        let changer = self.data.lock().unwrap().changer;
        Ok(json!({ "recordList": [{ "changedBy": { "name": changer } }] }))
    }

    fn options(&self, _url: &str, _parameters: &BTreeMap<String, String>) -> Result<Vec<Choice>, LinkError> {
        Ok(Vec::new())
    }

    fn shell(&self, _path: &str) -> Result<ShellInfo, LinkError> {
        Ok(ShellInfo {
            entity_watch: Some(true),
            quick_create: vec![ShellAction {
                label: "New task".to_string(),
                url: "/qapps/app/QuickTask".to_string(),
                app: "App".to_string(),
                requires_record: false,
            }],
            locale: Locale {
                zone: Some(jiff::tz::TimeZone::UTC),
                ..Locale::default()
            },
            ..ShellInfo::default()
        })
    }

    fn call_at(&self, call: &LinkCall, tab: &TabAsk) -> Reply {
        if !tab.header.ends_with(';') {
            self.asked.lock().unwrap().push((call.clone(), tab.clone()));
        }
        match call {
            LinkCall::Level { .. } | LinkCall::Parent { .. } | LinkCall::Fragment { .. } if tab.check => {
                Reply::Looked(Ok(watched(&self.text(call))))
            }
            LinkCall::Level { .. } | LinkCall::Parent { .. } => Reply::Level(self.model(call)),
            LinkCall::Fragment { .. } => Reply::Fragment(self.model(call)),
            _ => self.call(call),
        }
    }
}

fn open(server: &Server) -> Session {
    let mut session = Session::start(TAB);
    session.set_frames(true);
    session.resize(120, 40);
    session.run_now(server);
    assert_eq!(session.paths(), [HEADER, TAB]);
    session
}

fn is_tab(call: &LinkCall) -> bool {
    matches!(call, LinkCall::Level { .. })
}

fn is_body(call: &LinkCall) -> bool {
    matches!(call, LinkCall::Fragment { .. })
}

fn is_header(call: &LinkCall) -> bool {
    matches!(call, LinkCall::Parent { .. })
}

/// Tell the session that a part of its screen was changed, and let the time of its looks come.
fn tell(session: &mut Session, server: &Server, (tab, scope, load): (String, String, u64), records: Value) {
    let news = json!({ "scope": scope, "load": load, "changed": true, "own": false, "lapsed": false, "documents": [], "records": records });
    session.on_push(&Push {
        topic: WATCH_TOPIC.to_string(),
        message: json!({ "watch": "news", "tab": tab, "number": 1, "scopes": [news] }),
        frame: true,
        ..Push::default()
    });
    for minutes in 1..4 {
        session.on_time(Instant::now() + Duration::from_secs(61 * minutes));
        session.run_now(server);
    }
}

fn by_user() -> Value {
    json!([{ "entity": "Task", "id": "T1", "by": "user" }])
}

fn press(session: &mut Session, server: &Server, key: Key) {
    session.press(&KeyPress::plain(key), server);
}

fn typed(session: &mut Session, server: &Server, text: &str) {
    for ch in text.chars() {
        press(session, server, Key::Char(ch));
    }
}

fn changed(session: &Session) -> String {
    session.changed_notice().map(|notice| notice.text).unwrap_or_default()
}

fn question(session: &Session) -> Option<&ConfirmKind> {
    match session.top_overlay() {
        Some(Overlay::Confirm(confirm)) => Some(&confirm.kind),
        _ => None,
    }
}

/// The dialogs of the shell are looked at and read again as the screen's own are.
#[test]
fn a_quick_create_is_looked_at_and_read_again() {
    let server = Server::new();
    let mut session = open(&server);
    session.focus_key("Map");
    press(&mut session, &server, Key::Char('+'));
    press(&mut session, &server, Key::Enter);
    assert_eq!(session.dialogs_open(), ["shell-quick"]);
    let looks = server.looks();
    tell(&mut session, &server, server.part(is_body), json!([]));
    assert!(server.looks() > looks);
    assert_eq!(changed(&session), "", "nothing it shows is another");

    server.set(|data| data.name = "Wall");
    tell(&mut session, &server, server.part(is_body), json!([]));
    assert_eq!(changed(&session), "Changed, F5 reads it");
    press(&mut session, &server, Key::F(5));
    assert_eq!(changed(&session), "");
    assert_eq!(session.dialogs_open(), ["shell-quick"]);
    assert_eq!(session.buffer("shell-quick/N.name"), "Wall");
    session.focus_key("shell-quick/N.save");
    press(&mut session, &server, Key::Enter);
    assert_eq!((question(&session), *server.saved.lock().unwrap()), (None, 1));
}

/// A look asks for what is on screen, whatever the terminal's size and the user's views are by then.
#[test]
fn another_size_or_view_is_no_change() {
    let server = Server::new();
    let mut session = open(&server);
    session.resize(70, 60);
    session.run_now(&server);
    tell(&mut session, &server, server.part(is_tab), by_user());
    assert_eq!(changed(&session), "");
    server.set(|data| data.view = "board");
    tell(&mut session, &server, server.part(is_tab), by_user());
    assert_eq!(changed(&session), "");
    server.set(|data| data.title = "Two");
    tell(&mut session, &server, server.part(is_tab), by_user());
    assert_eq!(changed(&session), "Changed by Ana, F5 reads it");
}

/// F5 in a dialog of the header reads the header too: whichever comes first, the dialog has its body and what was typed over
/// a changed value is asked about.
#[test]
fn a_dialog_of_the_header_keeps_its_body_over_f5() {
    for header_last in [false, true] {
        let server = Server::new();
        let mut session = open(&server);
        session.focus_key("Map");
        press(&mut session, &server, Key::Enter);
        session.focus_key("Map/N.name");
        typed(&mut session, &server, "s");
        server.set(|data| data.name = "Wall");
        tell(&mut session, &server, server.part(is_body), by_user());
        assert_eq!(changed(&session), "Changed by Ana, F5 reads it");
        session.on_key(&KeyPress::plain(Key::F(5)));
        let mut requests = session.take_requests();
        requests.sort_by_key(|request| is_header(&request.call) == header_last);
        assert_eq!(requests.len(), 3);
        for request in requests {
            let reply = server.answer(&request);
            session.on_reply(request.id, reply);
        }
        session.run_now(&server);
        let Some(ConfirmKind::Changed(field)) = question(&session) else {
            panic!("header last {header_last}: {:?}", session.top_overlay());
        };
        assert_eq!((field.mine.as_str(), field.theirs.as_str()), ("Fences", "Wall"));
        press(&mut session, &server, Key::Enter);
        assert_eq!(question(&session), None);
        assert_eq!(session.buffer("Map/N.name"), "Fences");
        assert!(session.focus().is_some(), "the dialog has its body");
    }
}

/// A date that starts with the present time is another at each load, and nobody changed it.
#[test]
fn the_present_time_a_field_starts_with_is_nobodys_change() {
    let at = |minutes: i64| {
        let at = jiff::Timestamp::now() + jiff::SignedDuration::from_mins(minutes);
        at.strftime("%Y-%m-%d %H:%M").to_string()
    };
    let server = Server::new();
    // a server's clock is not quite the terminal's
    server.set(|data| data.from = at(-1));
    let mut session = open(&server);
    session.focus_key("F.from");
    session.set_buffer("F.from", "2026-12-01 10:00".to_string());
    server.set(|data| data.from = at(0));
    press(&mut session, &server, Key::F(5));
    assert_eq!(question(&session), None);
    assert_eq!(session.buffer("F.from"), "2026-12-01 10:00");
    // a date someone gave it is a change
    server.set(|data| data.from = "2026-11-05 09:30".to_string());
    press(&mut session, &server, Key::F(5));
    assert!(matches!(question(&session), Some(ConfirmKind::Changed(_))));
    press(&mut session, &server, Key::Enter);
    // and so is the present time where the record had another
    server.set(|data| data.from = at(0));
    press(&mut session, &server, Key::F(5));
    assert!(matches!(question(&session), Some(ConfirmKind::Changed(_))));
}

/// Who changed the screen is asked anew after a change that was taken back.
#[test]
fn a_change_after_one_taken_back_is_by_who_made_it() {
    let server = Server::new();
    let mut session = open(&server);
    server.set(|data| data.title = "Two");
    tell(&mut session, &server, server.part(is_tab), by_user());
    assert_eq!(changed(&session), "Changed by Ana, F5 reads it");
    server.set(|data| data.title = "One");
    tell(&mut session, &server, server.part(is_tab), by_user());
    assert_eq!(changed(&session), "");
    server.set(|data| (data.title, data.changer) = ("Three", "Ben"));
    tell(&mut session, &server, server.part(is_tab), by_user());
    assert_eq!(changed(&session), "Changed by Ben, F5 reads it");
}

/// How long ago something was is no change in the user's language either.
#[test]
fn a_time_ago_in_another_language_is_no_change() {
    let mut server = Server::new();
    server.ago_words = vec!["min atrás".to_string(), "分钟前".to_string()];
    server.set(|data| data.ago = "5 min atrás, 5 分钟前");
    let mut session = open(&server);
    server.set(|data| data.ago = "8 min atrás, 8 分钟前");
    tell(&mut session, &server, server.part(is_tab), by_user());
    assert_eq!(changed(&session), "");
}
