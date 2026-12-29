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
//! A page that others write, in the terminal (docs/logic/Entity-Watch.md, "The terminal"): its text is shown as they write it,
//! with the reader where they are, and one who writes it in a dialog has their text merged with what others wrote meanwhile.

#![cfg(feature = "ui")]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_tui::{
    AppView, Choice, Key, KeyPress, LinkCall, LinkError, Look, Mark, Messages, Mouse, MouseKind, Push, Reply,
    ScreenLink, ScreenModel, TabAsk, TransitionOutcome, Watched, WATCH_TOPIC,
};
use serde_json::{json, Value};

const PATH: &str = "/apps/app/Page";

/// A server with a screen that is a container of a page: its text, and a dialog that edits it.
struct Server {
    text: Mutex<String>,
    /// Words beside the text, which are no text that others write.
    note: Mutex<String>,
    refuses: Mutex<bool>,
    /// Why there is no form to edit it with.
    gone: Mutex<Option<String>>,
    asked: Mutex<Vec<(String, TabAsk)>>,
    saved: Mutex<Vec<BTreeMap<String, String>>>,
}

fn lines(from: usize, to: usize) -> String {
    let lines: Vec<String> = (from..to).map(|at| format!("Line number {at}.")).collect();
    lines.join("\n\n")
}

impl Server {
    fn new(text: &str) -> Self {
        Self {
            text: Mutex::new(text.to_string()),
            note: Mutex::default(),
            refuses: Mutex::new(false),
            gone: Mutex::default(),
            asked: Mutex::default(),
            saved: Mutex::default(),
        }
    }

    fn body(&self, call: &LinkCall) -> String {
        let text = self.text.lock().unwrap().clone();
        let gone = self.gone.lock().unwrap().clone();
        let nodes = match call {
            LinkCall::Fragment { url, .. } if url == "/edit" && gone.is_some() => {
                json!([{ "t": "error", "text": gone }])
            }
            LinkCall::Fragment { url, .. } if url == "/edit" => json!([
                { "t": "text", "id": "said", "text": *self.note.lock().unwrap() },
                { "t": "form", "id": "E", "name": "E", "transitionUrl": "/apps/app/Page/save", "writes": true, "c": [
                    { "t": "field", "id": "E.pageText", "name": "pageText", "title": "Text",
                        "w": { "kind": "textArea", "value": text, "editorType": "md", "merge": true } },
                    { "t": "field", "id": "E.save", "name": "save", "title": "", "w": { "kind": "submit", "text": "Save" } }
                ] }
            ]),
            LinkCall::Fragment { .. } => json!([
                { "t": "dynamicDialog", "id": "Edit", "url": "/edit", "button": "Edit", "title": "Edit the page" },
                { "t": "markdown", "id": "text", "text": text, "live": true }
            ]),
            _ => json!([{ "t": "dynamicContainer", "id": "Body", "url": "/body" }]),
        };
        let screen = json!({ "path": PATH, "pathList": ["apps", "app", "Page"], "title": "Page" });
        json!({ "v": 1, "screen": screen, "c": nodes }).to_string()
    }

    fn model(&self, call: &LinkCall) -> Result<ScreenModel, LinkError> {
        let text = self.body(call);
        let mut model = ScreenModel::from_json(&text).map_err(LinkError::Model)?;
        model.watched = Some(Box::new(Watched {
            mark: Mark::Watched,
            look: Look::of(&text),
        }));
        Ok(model)
    }

    /// The looks that were made: the bodies asked for, and whether as one that is shown.
    fn looks(&self) -> Vec<(String, bool)> {
        let asked = self.asked.lock().unwrap();
        let looks = asked.iter().filter(|(_, tab)| tab.check);
        looks.map(|(url, tab)| (url.clone(), tab.live)).collect()
    }
}

impl ScreenLink for Server {
    fn level(&self, path: &str, parameters: &BTreeMap<String, String>) -> Result<ScreenModel, LinkError> {
        let (path, parameters) = (path.to_string(), parameters.clone());
        self.model(&LinkCall::Level { path, parameters })
    }

    fn fragment(&self, url: &str, parameters: &BTreeMap<String, String>) -> Result<ScreenModel, LinkError> {
        let (url, parameters) = (url.to_string(), parameters.clone());
        self.model(&LinkCall::Fragment { url, parameters })
    }

    fn transition(
        &self,
        _url: &str,
        _method: &str,
        fields: &BTreeMap<String, String>,
    ) -> Result<TransitionOutcome, LinkError> {
        self.saved.lock().unwrap().push(fields.clone());
        if *self.refuses.lock().unwrap() {
            return Ok(TransitionOutcome {
                messages: Messages {
                    errors: vec!["Ben changed the same part. Your text is kept here.".to_string()],
                    ..Messages::default()
                },
                ..TransitionOutcome::saved("")
            });
        }
        Ok(TransitionOutcome::saved("Saved"))
    }

    fn json(&self, _url: &str, _method: &str, _parameters: &BTreeMap<String, String>) -> Result<Value, LinkError> {
        Ok(json!({ "recordList": [] }))
    }

    fn options(&self, _url: &str, _parameters: &BTreeMap<String, String>) -> Result<Vec<Choice>, LinkError> {
        Ok(Vec::new())
    }

    fn shell(&self, _path: &str) -> Result<moqui_tui::ShellInfo, LinkError> {
        Ok(moqui_tui::ShellInfo {
            entity_watch: Some(true),
            ..moqui_tui::ShellInfo::default()
        })
    }

    fn call_at(&self, call: &LinkCall, tab: &TabAsk) -> Reply {
        let url = match call {
            LinkCall::Fragment { url, .. } => url.clone(),
            _ => String::new(),
        };
        self.asked.lock().unwrap().push((url, tab.clone()));
        match self.model(call) {
            Ok(model) if tab.check && !tab.live => {
                Reply::Looked(Ok(model.watched.map(|watched| *watched).unwrap_or_default()))
            }
            Ok(model) if tab.check => Reply::Fragment(Ok(model)),
            _ => self.call(call),
        }
    }
}

fn open(server: &Arc<Server>) -> AppView<Arc<Server>> {
    let mut session = moqui_tui::Session::start(PATH);
    session.set_frames(true);
    session.run_now(server.as_ref());
    let mut view = AppView::with_session(session, server.clone());
    view.set_clock("Tue 14:32");
    view.screen_text(80, 24);
    view
}

/// The server says that something `url`'s body read was changed.
fn tell(view: &mut AppView<Arc<Server>>, url: &str) {
    let header = {
        let asked = view.link().asked.lock().unwrap();
        let last = asked.iter().rev().find(|(asked, _)| asked == url).unwrap();
        last.1.header.clone()
    };
    let said: Vec<&str> = header.split(';').collect();
    let (tab, scope, load) = (said[0], said[2], said[3].parse::<u64>().unwrap());
    let one = json!({ "scope": scope, "load": load, "changed": true, "own": false, "lapsed": false, "documents": [],
        "records": [{ "entity": "Document", "id": "D1", "by": "user" }] });
    view.session_mut().on_push(&Push {
        topic: WATCH_TOPIC.to_string(),
        message: json!({ "watch": "news", "tab": tab, "number": 1, "scopes": [one] }),
        frame: true,
        ..Push::default()
    });
}

fn wait(view: &mut AppView<Arc<Server>>, server: &Server, time: Duration) {
    view.session_mut().on_time(Instant::now() + time);
    view.session_mut().run_now(server);
}

fn press(view: &mut AppView<Arc<Server>>, server: &Server, key: Key) {
    view.on_key(&KeyPress::plain(key));
    view.session_mut().run_now(server);
}

fn scroll(view: &mut AppView<Arc<Server>>, turns: usize) {
    for _ in 0..turns {
        view.on_mouse(&Mouse::at(MouseKind::WheelDown, 30, 12), Instant::now());
        view.screen_text(80, 24);
    }
}

fn notice(view: &AppView<Arc<Server>>) -> String {
    let notice = view.session().changed_notice();
    notice.map(|notice| notice.text).unwrap_or_default()
}

/// What others write is shown as they write it, no more often than every two seconds, and the lines the reader has before
/// them stay where they are.
#[test]
fn a_page_that_others_write_is_followed() {
    let server = Arc::new(Server::new(&lines(0, 60)));
    let mut view = open(&server);
    scroll(&mut view, 6);
    let first = |view: &mut AppView<Arc<Server>>| {
        let text = view.screen_text(80, 24);
        let line = text.lines().find(|line| line.contains("Line number"));
        let at = text.lines().position(|line| line.contains("Line number"));
        (line.unwrap_or_default().trim().to_string(), at)
    };
    let before = first(&mut view);
    assert!(!before.0.contains("number 0."), "{before:?}");

    // nobody says anything: nothing is asked
    wait(&mut view, &server, Duration::from_secs(30));
    assert!(server.looks().is_empty());
    *server.text.lock().unwrap() = format!("New at the top.\n\nMore of it.\n\n{}\n\nThe end.", lines(0, 60));
    tell(&mut view, "/body");
    wait(&mut view, &server, Duration::from_secs(1));
    assert!(server.looks().is_empty(), "it was read a moment ago");
    wait(&mut view, &server, Duration::from_secs(4));
    assert_eq!(server.looks(), [("/body".to_string(), true)]);
    assert_eq!(first(&mut view), before);
    assert_eq!(notice(&view), "");
    assert!(!view.session().is_busy());
    scroll(&mut view, 80);
    assert!(view.screen_text(80, 24).contains("The end."));

    // looked at again, it is as it was
    tell(&mut view, "/body");
    wait(&mut view, &server, Duration::from_secs(8));
    assert_eq!(server.looks().len(), 2);
    assert!(view.screen_text(80, 24).contains("The end."));
}

/// One who writes the page in a dialog: what others write meanwhile is no question for them, the text theirs is made of goes
/// with it, also after F5, and what is refused stays in the editor.
#[test]
fn a_text_that_is_merged_goes_with_what_it_was_made_of() {
    let server = Arc::new(Server::new("One."));
    let mut view = open(&server);
    view.session_mut().focus_key("Body/Edit");
    press(&mut view, &server, Key::Enter);
    assert_eq!(view.session().dialogs_open(), ["Body/Edit"]);
    let field = "Body/Edit/E.pageText";
    view.session_mut().focus_key(field);
    for ch in "Mine. ".chars() {
        press(&mut view, &server, Key::Char(ch));
    }
    let mine = view.session().buffer(field).to_string();
    assert!(mine.contains("Mine.") && mine.contains("One."), "{mine}");

    *server.text.lock().unwrap() = "One. And Ben's.".to_string();
    for url in ["/body", "/edit"] {
        tell(&mut view, url);
    }
    // the page is in both, and is not read twice at once
    wait(&mut view, &server, Duration::from_secs(90));
    assert_eq!(server.looks().len(), 1);
    wait(&mut view, &server, Duration::from_secs(91));
    assert_eq!(server.looks().len(), 1);
    wait(&mut view, &server, Duration::from_secs(93));
    assert_eq!(server.looks().len(), 2);
    assert_eq!(notice(&view), "");
    assert_eq!(view.session().dialogs_open(), ["Body/Edit"]);
    assert_eq!(view.session().buffer(field), mine);
    press(&mut view, &server, Key::F(5));
    assert_eq!(view.session().buffer(field), mine);
    assert!(view.session().top_overlay().is_some());

    *server.refuses.lock().unwrap() = true;
    let save = |view: &mut AppView<Arc<Server>>| {
        view.session_mut().focus_key("Body/Edit/E.save");
        press(view, &server, Key::Enter);
    };
    save(&mut view);
    assert_eq!(view.session().dialogs_open(), ["Body/Edit"]);
    assert_eq!(view.session().buffer(field), mine);
    *server.refuses.lock().unwrap() = false;
    save(&mut view);
    assert!(view.session().dialogs_open().is_empty());
    let saved = server.saved.lock().unwrap();
    assert_eq!(saved.len(), 2);
    for one in saved.iter() {
        assert_eq!(
            (one["pageText"].as_str(), one["pageText_base"].as_str()),
            (mine.as_str(), "One.")
        );
    }
}

/// A body that has no field any more for a text typed in it does not take its place: the text stays, with what the server says,
/// and can still be saved.
#[test]
fn a_typed_text_stays_when_its_body_has_no_place_for_it() {
    let server = Arc::new(Server::new("One."));
    let mut view = open(&server);
    let field = "Body/Edit/E.pageText";
    let edit = |view: &mut AppView<Arc<Server>>| {
        view.session_mut().focus_key("Body/Edit");
        press(view, &server, Key::Enter);
        assert!(view.session_mut().focus_key(field));
    };
    edit(&mut view);
    press(&mut view, &server, Key::Char('x'));
    let mine = view.session().buffer(field).to_string();
    let why = "Someone took this section out of the page.";
    *server.gone.lock().unwrap() = Some(why.to_string());
    tell(&mut view, "/edit");
    wait(&mut view, &server, Duration::from_secs(90));
    assert_ne!(notice(&view), "");
    press(&mut view, &server, Key::F(5));
    assert_eq!(view.session().buffer(field), mine);
    let shown = view.screen_text(80, 24);
    assert!(shown.contains(&mine) && shown.contains(why), "{shown}");
    // left and opened again too
    press(&mut view, &server, Key::Escape);
    assert!(view.session().dialogs_open().is_empty());
    edit(&mut view);
    assert_eq!(view.session().buffer(field), mine);
    view.session_mut().focus_key("Body/Edit/E.save");
    press(&mut view, &server, Key::Enter);
    assert_eq!(server.saved.lock().unwrap()[0]["pageText"], mine);
}

/// The focus stays on the link of a followed text that it was on, whatever number that has by now, and is on none when the link
/// is gone.
#[test]
fn the_focus_stays_on_the_link_of_a_followed_text() {
    let link = |name: &str| format!("[{name}](/apps/app/{name})\n\n");
    let server = Arc::new(Server::new(&["A", "B", "C"].map(link).concat()));
    let mut view = open(&server);
    let focused = |view: &AppView<Arc<Server>>| view.session().focus_id().to_string();
    let mut seconds = 0;
    let mut write = |view: &mut AppView<Arc<Server>>, names: &[&str]| {
        *server.text.lock().unwrap() = names.iter().map(|name| link(name)).collect();
        tell(view, "/body");
        seconds += 10;
        wait(view, &server, Duration::from_secs(seconds));
    };
    assert!(view.session_mut().focus_key("Body/text#ref2"));
    write(&mut view, &["New", "A", "B", "C"]);
    assert_eq!(focused(&view), "Body/text#ref3");
    // the nearest of several
    write(&mut view, &["B", "New", "A", "B", "C"]);
    assert_eq!(focused(&view), "Body/text#ref4");
    write(&mut view, &["New", "A", "C"]);
    assert_eq!(focused(&view), "");
    press(&mut view, &server, Key::Enter);
    assert_eq!(view.session().path(), PATH);
    write(&mut view, &["A", "C"]);
    assert_eq!(focused(&view), "");
    press(&mut view, &server, Key::Tab);
    assert_eq!(focused(&view), "Body/text#ref1");
}
