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
//! Entity Watch in the terminal (docs/logic/Entity-Watch.md, "The terminal"): what the session says to the server of what it
//! shows, the quiet looks after news, what the title line says, the questions for what was typed over a value that
//! others changed, and a form filled in with them.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use moqui_tui::{
    Choice, ConfirmKind, Key, KeyPress, LinkCall, LinkError, Look, Mark, Overlay, Push, Reply, ScreenLink, ScreenModel,
    Session, ShellInfo, TabAsk, TransitionOutcome, Watched, Window, WATCH_TOPIC,
};
use serde_json::{json, Value};

const PATH: &str = "/apps/app/Task";

/// A server with one screen, a form of a task, that watches what it answers.
struct Server {
    name: Mutex<String>,
    note: Mutex<String>,
    mark: Mutex<Mark>,
    /// Another text in the screen at each render.
    restless: Mutex<Option<u32>>,
    people: Mutex<Value>,
    entity_watch: Option<bool>,
    /// What the screen shows without the form that edits it, and that the user does not have it.
    reads_only: Mutex<bool>,
    refused: Mutex<bool>,
    asked: Mutex<Vec<(LinkCall, Option<TabAsk>)>>,
    saved: Mutex<Vec<BTreeMap<String, String>>>,
}

impl Server {
    fn new() -> Self {
        Self {
            name: Mutex::new("Fence".to_string()),
            note: Mutex::new("Along the road".to_string()),
            mark: Mutex::new(Mark::Watched),
            restless: Mutex::new(None),
            people: Mutex::new(json!({ "recordList": [] })),
            entity_watch: Some(true),
            reads_only: Mutex::default(),
            refused: Mutex::default(),
            asked: Mutex::default(),
            saved: Mutex::default(),
        }
    }

    fn text(&self) -> String {
        let count = self.restless.lock().unwrap().as_mut().map(|count| {
            *count += 1;
            *count
        });
        if *self.reads_only.lock().unwrap() {
            return json!({ "v": 1, "screen": { "path": PATH, "pathList": ["apps", "app", "Task"], "title": "Task" },
                "c": [{ "t": "text", "id": "name", "text": *self.name.lock().unwrap() }] })
            .to_string();
        }
        json!({
            "v": 1, "screen": { "path": PATH, "pathList": ["apps", "app", "Task"], "title": "Task" },
            "c": [
                { "t": "text", "id": "count", "text": format!("Seen {}", count.unwrap_or(0)) },
                { "t": "dynamicDialog", "id": "View", "url": "/view", "button": "View", "title": "View it" },
                { "t": "form", "id": "F", "name": "F", "transitionUrl": "/apps/app/Task/update", "writes": true, "coEdit": "k1 Task T1", "c": [
                    { "t": "field", "id": "F.memo", "name": "memo", "title": "Memo",
                        "w": { "kind": "textArea", "value": "One two", "editorType": "md" } },
                    { "t": "field", "id": "F.name", "name": "name", "title": "Name",
                        "w": { "kind": "textLine", "value": *self.name.lock().unwrap() } },
                    { "t": "field", "id": "F.note", "name": "note", "title": "Note",
                        "w": { "kind": "textLine", "value": *self.note.lock().unwrap() } },
                    { "t": "field", "id": "F.save", "name": "save", "title": "Save", "w": { "kind": "submit", "text": "Save" } }
                ] }
            ]
        })
        .to_string()
    }

    fn watched(&self, text: &str) -> Watched {
        let mark = *self.mark.lock().unwrap();
        Watched {
            mark,
            look: (mark == Mark::Watched).then(|| Look::of(text)).flatten(),
        }
    }

    /// How often it was asked to look, and the header of the last request that loaded or looked at a part.
    fn looks(&self) -> usize {
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .filter(|(_, tab)| tab.as_ref().is_some_and(|tab| tab.check))
            .count()
    }

    fn last_part(&self) -> String {
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .rev()
            .filter_map(|(_, tab)| tab.as_ref())
            .find(|tab| !tab.header.ends_with(';'))
            .map(|tab| tab.header.clone())
            .unwrap_or_default()
    }

    fn people_asked(&self) -> Vec<BTreeMap<String, String>> {
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .filter_map(|(call, _)| match call {
                LinkCall::Json { url, parameters, .. } if url == "/watchPeople" => Some(parameters.clone()),
                _ => None,
            })
            .collect()
    }
}

impl ScreenLink for Server {
    fn level(&self, _path: &str, _parameters: &BTreeMap<String, String>) -> Result<ScreenModel, LinkError> {
        let text = self.text();
        let mut model = ScreenModel::from_json(&text).map_err(LinkError::Model)?;
        model.watched = Some(Box::new(self.watched(&text)));
        Ok(model)
    }

    fn transition(
        &self,
        _url: &str,
        _method: &str,
        fields: &BTreeMap<String, String>,
    ) -> Result<TransitionOutcome, LinkError> {
        self.saved.lock().unwrap().push(fields.clone());
        *self.name.lock().unwrap() = fields["name"].clone();
        Ok(TransitionOutcome::saved("Saved"))
    }

    fn json(&self, _url: &str, _method: &str, _parameters: &BTreeMap<String, String>) -> Result<Value, LinkError> {
        Ok(self.people.lock().unwrap().clone())
    }

    fn options(&self, _url: &str, _parameters: &BTreeMap<String, String>) -> Result<Vec<Choice>, LinkError> {
        Ok(Vec::new())
    }

    fn shell(&self, _path: &str) -> Result<ShellInfo, LinkError> {
        Ok(ShellInfo {
            entity_watch: self.entity_watch,
            ..ShellInfo::default()
        })
    }

    fn call_at(&self, call: &LinkCall, tab: &TabAsk) -> Reply {
        self.asked.lock().unwrap().push((call.clone(), Some(tab.clone())));
        if tab.check && *self.refused.lock().unwrap() {
            return Reply::Looked(Err(LinkError::Refused {
                text: "You do not have this page".to_string(),
                gone: false,
            }));
        }
        if tab.check {
            let text = self.text();
            return Reply::Looked(Ok(self.watched(&text)));
        }
        self.call(call)
    }
}

/// A session with the screen open, whose channel takes frames.
fn open(server: &Server) -> Session {
    let mut session = Session::start(PATH);
    session.set_frames(true);
    session.run_now(server);
    session
}

fn push(session: &mut Session, message: Value) {
    session.on_push(&Push {
        topic: WATCH_TOPIC.to_string(),
        message,
        frame: true,
        ..Push::default()
    });
}

/// The tab, the scope and the load of the part last loaded.
fn part(server: &Server) -> (String, String, u64) {
    let header = server.last_part();
    let parts: Vec<&str> = header.split(';').collect();
    (parts[0].to_string(), parts[2].to_string(), parts[3].parse().unwrap())
}

/// Tell the session that its screen was changed, `records` being those it is about, and let the time of its looks come.
fn tell(session: &mut Session, server: &Server, news: Value) {
    let (tab, scope, load) = part(server);
    let mut one = json!({ "scope": scope, "load": load, "changed": true, "own": false, "lapsed": false, "documents": [], "records": [] });
    for (key, value) in news.as_object().unwrap() {
        one[key] = value.clone();
    }
    push(
        session,
        json!({ "watch": "news", "tab": tab, "number": 1, "scopes": [one] }),
    );
    pass_time(session, server);
}

fn pass_time(session: &mut Session, server: &Server) {
    for minutes in 1..4 {
        session.on_time(Instant::now() + Duration::from_secs(61 * minutes));
        session.run_now(server);
    }
}

fn by_ana() -> Value {
    json!({ "records": [{ "entity": "Task", "id": "T1", "by": "user" }] })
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

/// The server is told which part shows which load, once, and that someone types; every request says the tab.
#[test]
fn the_server_is_told_what_the_screen_shows() {
    let server = Server::new();
    let mut session = open(&server);
    let (tab, scope, load) = part(&server);
    assert_eq!(tab.len(), 24);
    let said = session.take_frames();
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0]["watch"], "live");
    assert_eq!(said[0]["tab"], json!(tab));
    assert_eq!(said[0]["scopes"], json!([[scope, load]]));
    assert_eq!(said[0]["upTo"], json!(load));
    assert_eq!(said[0]["editing"], json!(false));
    assert!(session.take_frames().is_empty());
    session.focus_key("F.name");
    typed(&mut session, &server, "x");
    assert_eq!(session.take_frames()[0]["editing"], json!(true));
    // the channel is there again: the server knows nothing of what was said
    push(&mut session, json!({ "watch": "open" }));
    assert_eq!(session.take_frames().len(), 1);
    // the member that holds the channel is in the requests from then on
    push(
        &mut session,
        json!({ "watch": "hold", "tab": tab, "member": "m1", "expire": 15, "missing": [] }),
    );
    press(&mut session, &server, Key::F(5));
    let asked = server.asked.lock().unwrap();
    assert!(asked.iter().all(|(_, ask)| ask
        .as_ref()
        .is_some_and(|ask| ask.header.starts_with(&format!("{tab};")))));
    assert!(asked
        .last()
        .unwrap()
        .1
        .as_ref()
        .unwrap()
        .header
        .starts_with(&format!("{tab};m1;")));
}

/// News are looked at quietly; what shows the same says nothing, and what does not says who changed it until it is read.
#[test]
fn a_change_is_told_by_who_made_it() {
    let server = Server::new();
    let mut session = open(&server);
    tell(&mut session, &server, by_ana());
    assert_eq!(server.looks(), 1);
    assert_eq!(changed(&session), "");
    assert!(!session.is_busy());

    *server.people.lock().unwrap() = json!({ "recordList": [{ "changedBy": { "name": "Ana", "username": "ana" } }] });
    *server.name.lock().unwrap() = "Wall".to_string();
    tell(&mut session, &server, by_ana());
    assert_eq!(changed(&session), "Changed by Ana, F5 reads it");
    assert_eq!(session.changed_notice().unwrap().short, "Changed (F5)");
    let asked = server.people_asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["records"], r#"[["Task","T1"]]"#);
    assert_eq!(asked[0]["lastChange"], "true");
    // what is shown is what was read
    assert_eq!(session.buffer("F.name"), "Fence");

    press(&mut session, &server, Key::F(5));
    assert_eq!(changed(&session), "");
    assert_eq!(session.buffer("F.name"), "Wall");

    // a change taken back is none
    *server.name.lock().unwrap() = "Hedge".to_string();
    tell(
        &mut session,
        &server,
        json!({ "records": [{ "entity": "Task", "id": "T1", "by": "you" }] }),
    );
    assert_eq!(changed(&session), "Changed by you elsewhere, F5 reads it");
    *server.name.lock().unwrap() = "Wall".to_string();
    tell(&mut session, &server, by_ana());
    assert_eq!(changed(&session), "");
}

/// The user's own save here is not told, and neither is a screen that is another each time it is made.
#[test]
fn what_is_no_news_to_the_user_is_not_told() {
    let server = Server::new();
    let mut session = open(&server);
    *server.name.lock().unwrap() = "Wall".to_string();
    tell(&mut session, &server, json!({ "changed": false, "own": true }));
    assert_eq!(changed(&session), "");
    // something it shows, but not what it is about: seen twice before it counts
    *server.name.lock().unwrap() = "Gate".to_string();
    let before = server.looks();
    tell(&mut session, &server, json!({}));
    assert_eq!(server.looks(), before + 2);
    assert_eq!(changed(&session), "Changed, F5 reads it");

    let restless = Server::new();
    *restless.restless.lock().unwrap() = Some(0);
    let mut session = open(&restless);
    tell(&mut session, &restless, json!({}));
    assert_eq!(changed(&session), "");
    tell(&mut session, &restless, by_ana());
    assert_eq!(changed(&session), "Changed, F5 reads it");

    // one that cannot be looked at says it changed, unseen
    let once = Server::new();
    *once.mark.lock().unwrap() = Mark::Once;
    let mut session = open(&once);
    tell(&mut session, &once, json!({}));
    assert_eq!(once.looks(), 0);
    assert_eq!(changed(&session), "Changed, F5 reads it");
}

/// The server says that it cannot tell what comes into a list of the screen, which is to be looked at each two minutes.
fn hold(session: &mut Session, server: &Server) {
    let (tab, scope, _) = part(server);
    push(
        session,
        json!({ "watch": "hold", "tab": tab, "member": "", "expire": 15, "missing": [], "look": { scope: 120 } }),
    );
}

fn at(session: &mut Session, server: &Server, seconds: u64) {
    session.on_time(Instant::now() + Duration::from_secs(seconds));
    session.run_now(server);
}

/// A server whose screen has the name in no form, as a list has its rows.
fn lists() -> Server {
    let server = Server::new();
    *server.reads_only.lock().unwrap() = true;
    server
}

/// A list that nobody can tell of is looked at by the clock while the session is in use. Nothing is said when nothing is
/// another, and else that the screen changed, without who or what; it is not shown before the user asks for it.
#[test]
fn a_list_that_nobody_tells_of_is_looked_at_by_the_clock() {
    let server = lists();
    let mut session = open(&server);
    at(&mut session, &server, 121);
    assert_eq!(server.looks(), 0, "the server named no such part");
    hold(&mut session, &server);
    at(&mut session, &server, 88);
    assert_eq!(server.looks(), 0);
    for looks in 1..=10 {
        at(&mut session, &server, 121);
        assert_eq!((server.looks(), changed(&session)), (looks, String::new()));
    }
    // news are looked at as soon as if it had not been looked at at all
    let (_, _, load) = part(&server);
    hears(&mut session, &server, load, json!({ "changed": true }), 1_750);
    assert_eq!(server.looks(), 11);

    *server.name.lock().unwrap() = "Wall".to_string();
    at(&mut session, &server, 121);
    assert_eq!((server.looks(), changed(&session)), (12, String::new()));
    at(&mut session, &server, 1);
    assert_eq!(server.looks(), 13, "seen twice before it counts");
    assert_eq!(changed(&session), "Changed, F5 reads it");
    assert!(shown(&session).contains("Fence") && !shown(&session).contains("Wall"));
    assert!(server.people_asked().is_empty());
    press(&mut session, &server, Key::F(5));
    assert!(shown(&session).contains("Wall") && changed(&session).is_empty());
}

/// Who does not use the terminal, or does not see it, asks for nothing; nor is a screen asked for that is another at each of
/// three looks and the ones right after them, or that writes as it is made.
#[test]
fn a_look_by_the_clock_is_left_out_where_it_is_of_no_use() {
    let server = lists();
    let mut session = open(&server);
    hold(&mut session, &server);
    session.set_window(Window::Hidden);
    at(&mut session, &server, 121);
    assert_eq!(server.looks(), 0, "out of view");
    session.set_window(Window::Shown);
    at(&mut session, &server, 121);
    assert_eq!(server.looks(), 1);
    at(&mut session, &server, 301);
    assert_eq!(server.looks(), 1, "nobody used it for five minutes");

    let restless = lists();
    let mut session = open(&restless);
    hold(&mut session, &restless);
    for name in ["Wall", "Gate", "Hedge", "Moat"] {
        for (more, seconds) in [("", 121), (" and more", 1)] {
            *restless.name.lock().unwrap() = format!("{name}{more}");
            at(&mut session, &restless, seconds);
        }
    }
    assert_eq!((restless.looks(), changed(&session)), (6, String::new()));
    // news of it count as before
    let (_, _, load) = part(&restless);
    hears(&mut session, &restless, load, json!({ "changed": true }), 1_750);
    at(&mut session, &restless, 1);
    assert_eq!(
        (restless.looks(), changed(&session).as_str()),
        (8, "Changed, F5 reads it")
    );

    let refuses = lists();
    let mut session = open(&refuses);
    hold(&mut session, &refuses);
    *refuses.mark.lock().unwrap() = Mark::Refused;
    for _ in 0..3 {
        at(&mut session, &refuses, 121);
    }
    assert_eq!((refuses.looks(), changed(&session)), (1, String::new()));
}

/// Two rows that come within a moment, one before a look and one before the one right after it, are no screen that is another
/// each time: they are told with the next look by the clock, and with the third one after news.
#[test]
fn two_rows_within_a_moment_are_told() {
    let two = |by_news: bool| {
        let server = lists();
        let mut session = open(&server);
        hold(&mut session, &server);
        *server.name.lock().unwrap() = "Wall".to_string();
        if by_news {
            let (_, _, load) = part(&server);
            hears(&mut session, &server, load, json!({ "changed": true }), 1_750);
        } else {
            at(&mut session, &server, 121);
        }
        *server.name.lock().unwrap() = "Wall, Gate".to_string();
        at(&mut session, &server, 1);
        assert_eq!((server.looks(), changed(&session)), (2, String::new()));
        (server, session)
    };
    let (server, mut session) = two(false);
    at(&mut session, &server, 121);
    at(&mut session, &server, 1);
    assert_eq!(
        (server.looks(), changed(&session).as_str()),
        (4, "Changed, F5 reads it")
    );
    let (server, mut session) = two(true);
    at(&mut session, &server, 1);
    assert_eq!(
        (server.looks(), changed(&session).as_str()),
        (3, "Changed, F5 reads it")
    );
}

/// Two changes of numbers within the 40 seconds look like a clock that runs. News are told all the same, and without any the
/// next look finds that the numbers stand still.
#[test]
fn numbers_that_changed_twice_are_told() {
    let twice = || {
        let server = lists();
        *server.name.lock().unwrap() = "Fence 5".to_string();
        let mut session = open(&server);
        hold(&mut session, &server);
        for (name, seconds) in [("Fence 6", 121), ("Fence 7", 41)] {
            *server.name.lock().unwrap() = name.to_string();
            at(&mut session, &server, seconds);
        }
        assert_eq!((server.looks(), changed(&session)), (2, String::new()));
        (server, session)
    };
    let (server, mut session) = twice();
    *server.name.lock().unwrap() = "Fence 8".to_string();
    let (_, _, load) = part(&server);
    hears(&mut session, &server, load, json!({ "changed": true }), 1_750);
    at(&mut session, &server, 1);
    assert_eq!(
        (server.looks(), changed(&session).as_str()),
        (4, "Changed, F5 reads it")
    );
    let (server, mut session) = twice();
    at(&mut session, &server, 121);
    assert_eq!(
        (server.looks(), changed(&session).as_str()),
        (3, "Changed, F5 reads it")
    );
}

/// The hours of a clock that runs are others at each look and say nothing: numbers alone are looked at again after a while, and
/// where they went on the rest is what counts from then on. A row that comes beside them is told, and a number that stays another.
#[test]
fn numbers_that_run_on_are_no_change() {
    let look = |session: &mut Session, server: &Server, name: &str, seconds: u64| {
        *server.name.lock().unwrap() = name.to_string();
        at(session, server, seconds);
        changed(session)
    };
    let told = "Changed, F5 reads it";
    let server = lists();
    let mut session = open(&server);
    hold(&mut session, &server);
    assert_eq!(
        look(&mut session, &server, "Fence 1.53 h", 121),
        "",
        "not a number alone"
    );
    assert_eq!(look(&mut session, &server, "Fence 1.53 h", 1), told);
    press(&mut session, &server, Key::F(5));
    hold(&mut session, &server);
    assert_eq!(look(&mut session, &server, "Fence 1.56 h", 121), "");
    assert_eq!(server.looks(), 3);
    assert_eq!(look(&mut session, &server, "Fence 1.56 h", 1), "");
    assert_eq!(server.looks(), 3, "not at once");
    // it is known to run from the second on, and looked at once in each period
    for (at, hours, looks) in [(41, "1.58", 4), (121, "1.61", 5), (41, "1.63", 5), (121, "1.65", 6)] {
        assert_eq!(look(&mut session, &server, &format!("Fence {hours} h"), at), "");
        assert_eq!(server.looks(), looks, "{hours}");
    }
    assert_eq!(look(&mut session, &server, "Fence 1.68 h, Wall 2 h", 121), "");
    assert_eq!(look(&mut session, &server, "Fence 1.69 h, Wall 2 h", 1), told);

    let server = lists();
    *server.name.lock().unwrap() = "Fence 5".to_string();
    let mut session = open(&server);
    hold(&mut session, &server);
    assert_eq!(look(&mut session, &server, "Fence 6", 121), "");
    assert_eq!(look(&mut session, &server, "Fence 6", 41), told);
    // a row that comes between the two looks
    press(&mut session, &server, Key::F(5));
    hold(&mut session, &server);
    assert_eq!(look(&mut session, &server, "Fence 7", 121), "");
    assert_eq!(look(&mut session, &server, "Fence 7, Wall", 41), "");
    assert_eq!(look(&mut session, &server, "Fence 7, Wall", 1), told);
}

/// The record of a form is told of by itself: a look by the clock says nothing of it, and does not take it for seen.
#[test]
fn a_look_by_the_clock_leaves_a_form_to_its_news() {
    let server = Server::new();
    let mut session = open(&server);
    hold(&mut session, &server);
    *server.name.lock().unwrap() = "Wall".to_string();
    at(&mut session, &server, 121);
    at(&mut session, &server, 41);
    assert_eq!((server.looks(), changed(&session)), (1, String::new()));
    // of the load before the look: what is shown is still that one
    let (_, _, load) = part(&server);
    let mut news = by_ana();
    news["load"] = json!(load - 1);
    tell(&mut session, &server, news);
    assert_eq!(changed(&session), "Changed, F5 reads it");
}

/// The time of a screen that writes as it is made runs out, as it cannot be registered again: the server is told no more that
/// it is shown, else it would ask for it as for one it knows nothing of, and the user would read of a change nobody made.
#[test]
fn a_screen_that_cannot_be_registered_again_is_named_no_more() {
    let server = lists();
    let mut session = open(&server);
    hold(&mut session, &server);
    *server.mark.lock().unwrap() = Mark::Refused;
    at(&mut session, &server, 121);
    session.take_frames();
    let named = |session: &mut Session| {
        push(session, json!({ "watch": "open" }));
        let said = session.take_frames();
        said[0]["scopes"].as_array().unwrap().len()
    };
    assert_eq!((server.looks(), named(&mut session)), (1, 1));
    // three minutes, of which the last two are for registering it again
    push(
        &mut session,
        json!({ "watch": "hold", "tab": part(&server).0, "member": "", "expire": 3, "missing": [] }),
    );
    at(&mut session, &server, 61);
    assert_eq!((server.looks(), named(&mut session)), (2, 0));
    assert_eq!(changed(&session), "");
}

/// News of load `load` of the screen, `at` that many milliseconds from now.
fn hears(session: &mut Session, server: &Server, load: u64, news: Value, at: u64) {
    let (tab, scope, _) = part(server);
    let mut one = json!({ "scope": scope, "load": load, "changed": false, "own": false });
    one.as_object_mut().unwrap().extend(news.as_object().unwrap().clone());
    push(
        session,
        json!({ "watch": "news", "tab": tab, "number": 1, "scopes": [one] }),
    );
    session.on_time(Instant::now() + Duration::from_millis(at));
    session.run_now(server);
}

/// What the user saved is shown by itself, once it is heard that nothing of another's is in it; with a change of another's
/// it waits for F5 as any does, whichever is told first.
#[test]
fn a_change_of_anothers_is_told_with_the_users_own_save() {
    let server = Server::new();
    let mut session = open(&server);
    let load = part(&server).2;
    *server.name.lock().unwrap() = "Wall".to_string();
    hears(&mut session, &server, load, json!({ "own": true }), 1900);
    assert_eq!(
        (server.looks(), session.buffer("F.name")),
        (1, "Fence"),
        "it waits for the news"
    );
    session.on_time(Instant::now() + Duration::from_millis(1200));
    session.run_now(&server);
    assert_eq!((session.buffer("F.name"), changed(&session)), ("Wall", String::new()));

    // the others' news come after the look, and are of the load before it
    let load = part(&server).2;
    *server.name.lock().unwrap() = "Do not ship".to_string();
    hears(&mut session, &server, load, json!({ "own": true }), 1900);
    assert!(part(&server).2 > load, "looked at");
    let theirs = json!({ "changed": true, "records": by_ana()["records"] });
    hears(&mut session, &server, load, theirs, 100);
    session.on_time(Instant::now() + Duration::from_secs(3));
    session.run_now(&server);
    assert_eq!(session.buffer("F.name"), "Wall", "not without a word");
    assert_eq!(changed(&session), "Changed, F5 reads it");
}

fn lapsed() -> Value {
    json!({ "changed": false, "lapsed": true })
}

fn shown(session: &Session) -> String {
    session.model().c.iter().map(|node| format!("{node:?}")).collect()
}

/// What the user was shown with a right that ended is read again and shown as it is, with no reason and no F5: not under
/// their hands, and not before they use the terminal again.
#[test]
fn what_ran_out_is_shown_without_a_word() {
    let server = Server::new();
    let mut session = open(&server);
    tell(&mut session, &server, lapsed());
    let load = part(&server).2;
    assert_eq!((server.looks(), load), (1, 2), "looked at, and nothing is another");

    assert!(session.focus_key("F.note"));
    press(&mut session, &server, Key::End);
    typed(&mut session, &server, " s");
    *server.name.lock().unwrap() = "Wall".to_string();
    // the palette is open: it waits
    session.press(&KeyPress::with_ctrl(Key::Char('k')), &server);
    assert!(matches!(session.top_overlay(), Some(Overlay::Palette(_))));
    tell(&mut session, &server, lapsed());
    assert_eq!((server.looks(), session.buffer("F.name")), (1, "Fence"));
    press(&mut session, &server, Key::Escape);
    // also with a change of another's
    tell(
        &mut session,
        &server,
        json!({ "lapsed": true, "records": by_ana()["records"] }),
    );
    assert_eq!(session.buffer("F.name"), "Wall");
    assert_eq!(
        (changed(&session), session.message()),
        (String::new(), ""),
        "nothing is said"
    );
    assert_eq!(
        (session.buffer("F.note"), session.focus_id()),
        ("Along the road s", "F.note")
    );

    // the form is not for them any more: what they typed is told
    *server.reads_only.lock().unwrap() = true;
    tell(&mut session, &server, lapsed());
    assert!(shown(&session).contains("Wall") && !shown(&session).contains("F.note"));
    assert!(
        session.message().contains("Note Along the road s"),
        "{}",
        session.message()
    );

    // nobody is at the terminal: a change is told, but what ran out waits
    let server = Server::new();
    let mut session = open(&server);
    let (tab, scope, load) = part(&server);
    *server.name.lock().unwrap() = "Wall".to_string();
    let news = json!({ "scope": scope, "load": load, "changed": true, "lapsed": true, "records": [] });
    session.on_time(Instant::now() + Duration::from_secs(400));
    push(
        &mut session,
        json!({ "watch": "news", "tab": tab, "number": 1, "scopes": [news] }),
    );
    session.on_time(Instant::now() + Duration::from_secs(500));
    session.run_now(&server);
    assert_eq!((server.looks(), changed(&session)), (0, String::new()));
}

/// A screen the user may not see any more is not shown on, and is not asked for again and again.
#[test]
fn a_screen_the_user_does_not_have_any_more_goes() {
    let server = Server::new();
    let mut session = open(&server);
    assert!(session.focus_key("F.note"));
    typed(&mut session, &server, "!");
    let (tab, scope, load) = part(&server);
    assert!(session.focus_key("View"));
    press(&mut session, &server, Key::Enter);
    assert_eq!(session.dialogs_open(), ["View"]);
    *server.refused.lock().unwrap() = true;
    // the body of the dialog, and then the screen
    tell(&mut session, &server, lapsed());
    assert!(shown(&session).contains("This part did not load: You do not have this page"));
    let is_menu = |(call, _): &&(LinkCall, Option<TabAsk>)| matches!(call, LinkCall::Shell { .. });
    let menus = || server.asked.lock().unwrap().iter().filter(is_menu).count();
    let before = menus();
    let news = json!({ "scope": scope, "load": load, "changed": false, "lapsed": true, "records": [] });
    push(
        &mut session,
        json!({ "watch": "news", "tab": tab, "number": 2, "scopes": [news] }),
    );
    pass_time(&mut session, &server);
    // the menu beside it is asked for again
    assert_eq!(menus(), before + 1);
    let page = shown(&session);
    assert!(
        page.contains("You do not have this page") && !page.contains("Fence"),
        "{page}"
    );
    assert!(session.dialogs_open().is_empty() && changed(&session).is_empty());
    assert!(session.message().contains("Note "), "{}", session.message());
    let looks = server.looks();
    tell(&mut session, &server, by_ana());
    assert_eq!(server.looks(), looks);
    // they may again, and read it: what they typed is in its place
    *server.refused.lock().unwrap() = false;
    press(&mut session, &server, Key::F(5));
    assert!(shown(&session).contains("Fence") && session.buffer("F.note").contains('!'));
}

/// A field typed in whose value another changed is asked about when the screen comes again: the text typed stays unless
/// the other's is taken, and a letter typed on is no answer.
#[test]
fn text_typed_over_a_changed_value_is_asked_about() {
    let server = Server::new();
    let mut session = open(&server);
    session.focus_key("F.name");
    typed(&mut session, &server, "s");
    *server.note.lock().unwrap() = "Behind the barn".to_string();
    press(&mut session, &server, Key::F(5));
    // another field changed, which takes its new value
    assert_eq!(question(&session), None);
    assert_eq!(session.buffer("F.note"), "Behind the barn");

    *server.name.lock().unwrap() = "Wall".to_string();
    press(&mut session, &server, Key::F(5));
    let Some(ConfirmKind::Changed(field)) = question(&session) else {
        panic!("{:?}", session.top_overlay());
    };
    assert_eq!(
        (field.label.as_str(), field.mine.as_str(), field.theirs.as_str()),
        ("Name", "Fences", "Wall")
    );
    typed(&mut session, &server, "take");
    assert!(question(&session).is_some());
    press(&mut session, &server, Key::Enter);
    assert_eq!(question(&session), None);
    assert_eq!(session.buffer("F.name"), "Fences");
    assert!(session.is_dirty("F.name"));
    // it is asked once for the value
    press(&mut session, &server, Key::F(5));
    assert_eq!(question(&session), None);

    *server.name.lock().unwrap() = "Gate".to_string();
    press(&mut session, &server, Key::F(5));
    press(&mut session, &server, Key::Right);
    press(&mut session, &server, Key::Enter);
    assert_eq!(session.buffer("F.name"), "Gate");
    assert!(!session.is_dirty("F.name"));
}

/// A save on a screen that is known to have changed asks first.
#[test]
fn a_save_over_a_change_asks_first() {
    let server = Server::new();
    let mut session = open(&server);
    session.focus_key("F.name");
    typed(&mut session, &server, "s");
    *server.note.lock().unwrap() = "Behind the barn".to_string();
    tell(&mut session, &server, by_ana());
    session.focus_key("F.save");
    press(&mut session, &server, Key::Enter);
    assert_eq!(question(&session), Some(&ConfirmKind::Stale));
    assert!(server.saved.lock().unwrap().is_empty());
    // Enter reads it first, with the text typed kept
    press(&mut session, &server, Key::Enter);
    assert_eq!(changed(&session), "");
    assert_eq!(session.buffer("F.note"), "Behind the barn");
    assert_eq!(session.buffer("F.name"), "Fences");
    session.focus_key("F.save");
    press(&mut session, &server, Key::Enter);
    assert_eq!(server.saved.lock().unwrap().len(), 1);

    // Esc saves nothing, and to save anyway saves once
    session.focus_key("F.name");
    typed(&mut session, &server, "!");
    *server.note.lock().unwrap() = "In front".to_string();
    tell(&mut session, &server, by_ana());
    session.focus_key("F.save");
    press(&mut session, &server, Key::Enter);
    press(&mut session, &server, Key::Escape);
    assert_eq!(server.saved.lock().unwrap().len(), 1);
    press(&mut session, &server, Key::Enter);
    press(&mut session, &server, Key::Right);
    press(&mut session, &server, Key::Enter);
    let saved = server.saved.lock().unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[1]["name"], "Fences!");
    assert_eq!(saved[1]["save"], "save");
}

/// In a dialog with a body of its own F5 reads that again too, and the user stays in the field they are in.
#[test]
fn f5_in_a_dialog_reads_its_own_body_again() {
    let server = Server::new();
    let mut session = open(&server);
    session.focus_key("View");
    press(&mut session, &server, Key::Enter);
    assert_eq!(session.dialogs_open(), ["View"]);
    session.focus_key("View/F.note");
    *server.name.lock().unwrap() = "Wall".to_string();
    tell(&mut session, &server, by_ana());
    assert_eq!(changed(&session), "Changed, F5 reads it");
    assert_eq!(session.buffer("View/F.name"), "Fence");
    press(&mut session, &server, Key::F(5));
    assert_eq!(
        (session.buffer("View/F.name"), session.focus_id()),
        ("Wall", "View/F.note")
    );
    assert_eq!(changed(&session), "");
    press(&mut session, &server, Key::Escape);
    assert!(session.dialogs_open().is_empty());
}

/// Who else is there is asked for the records the server names, and says who types.
#[test]
fn the_others_at_the_record_are_named() {
    let server = Server::new();
    let mut session = open(&server);
    let (tab, _, _) = part(&server);
    *server.people.lock().unwrap() = json!({ "recordList": [{ "entity": "Task", "id": "T1", "more": 0, "people": [
        { "name": "Ana" }, { "name": null, "username": "ben", "editing": true }, { "name": "Cleo", "agent": "Dev", "editing": true },
        { "name": null, "outside": true }] }] });
    push(
        &mut session,
        json!({ "watch": "people", "tab": tab, "records": [["Task", "T1"]] }),
    );
    assert_eq!(session.people_notice(), None);
    pass_time(&mut session, &server);
    let notice = session.people_notice().unwrap();
    assert_eq!(notice.text, "Also here: Ana, ben (editing), Dev for Cleo (editing) +1");
    assert_eq!(notice.short, "+4 here");
    assert_eq!(server.people_asked()[0].get("lastChange"), None);
    push(&mut session, json!({ "watch": "people", "tab": tab, "records": [] }));
    assert_eq!(session.people_notice(), None);
}

fn said(session: &mut Session, tab: &str, message: Value) {
    let mut message = message;
    message["tab"] = json!(tab);
    message["key"] = json!("k1");
    push(session, message);
}

/// The frames of the form that went out by `millis` from now, without the key, the tab and the load, which all have, and but
/// what the record has.
fn forms(session: &mut Session, tab: &str, millis: u64) -> Vec<Value> {
    let mut out = session.take_frames();
    session.on_time(Instant::now() + Duration::from_millis(millis));
    out.extend(session.take_frames());
    let of_form = out
        .into_iter()
        .filter(|frame| frame.get("form").is_some_and(|form| form != "record"));
    of_form
        .map(|mut frame| {
            assert_eq!((&frame["tab"], &frame["key"]), (&json!(tab), &json!("k1")));
            let fields = frame.as_object_mut().unwrap();
            ["tab", "key", "load"]
                .iter()
                .for_each(|name| drop(fields.remove(*name)));
            if fields["form"] == "join" {
                fields.remove("no");
            }
            frame
        })
        .collect()
}

/// What the form has in its longer text is told to the room, which answers that it is so. The other frames of `sent`.
fn but_the_memo(session: &mut Session, tab: &str, sent: Vec<Value>) -> Vec<Value> {
    let (memos, others): (Vec<Value>, Vec<Value>) = sent.into_iter().partition(|frame| frame.get("line").is_some());
    for memo in memos {
        assert_eq!(memo["line"].as_array().unwrap().len(), 1, "{memo}");
        let answer = json!({ "form": "ack", "field": "memo", "no": memo["no"], "version": "1-1", "shown": memo.get("shows").is_some() });
        said(session, tab, answer);
    }
    others
}

/// The user joins those who edit the form, with their draft `values`.
fn together(session: &mut Session, server: &Server, values: Value) -> String {
    let (tab, _, _) = part(server);
    // the turn of the loop in which the screen came
    session.take_frames();
    session.press(&KeyPress::with_alt(Key::Char('e')), server);
    let kinds = json!(["text", "plain", "number", "long", "choice", "choices", "instant", "date", "masked"]);
    assert_eq!(forms(session, &tab, 0), [json!({ "form": "join", "kinds": kinds })]);
    let joined = json!({ "form": "joined", "fields": { "name": "text", "note": "text", "memo": "long" }, "values": values,
        "peers": [["m2", "name"]], "saving": null, "draft": "1", "old": false });
    said(session, &tab, joined);
    let sent = forms(session, &tab, 300);
    let others = but_the_memo(session, &tab, sent);
    assert!(others.iter().all(|frame| frame["form"] == "focus"), "{others:?}");
    tab
}

fn people(session: &Session) -> String {
    session.people_notice().map(|notice| notice.text).unwrap_or_default()
}

/// A form is filled in with the others from the user's word on it: theirs is in the fields as it comes, the user's goes to
/// them, and the user stays where they are in a text that others change before them.
#[test]
fn a_form_is_filled_in_with_the_others() {
    let server = Server::new();
    let mut session = open(&server);
    session.take_frames();
    let (tab, _, _) = part(&server);
    *server.people.lock().unwrap() = json!({ "recordList": [{ "entity": "Task", "id": "T1", "more": 0,
        "people": [{ "name": "Ana", "mark": "m2", "editing": true }] }] });
    push(
        &mut session,
        json!({ "watch": "people", "tab": tab, "records": [["Task", "T1"]] }),
    );
    pass_time(&mut session, &server);
    assert_eq!(session.people_notice().unwrap().hint, ", Alt+E edits together");
    said(&mut session, &tab, json!({ "form": "open", "peers": ["m2"] }));
    assert_eq!(people(&session), "Ana edits a form here, Alt+E joins");
    assert!(
        forms(&mut session, &tab, 300).is_empty(),
        "nothing is shared before that"
    );

    together(&mut session, &server, json!({ "name": ["Wall", "1-2"] }));
    assert_eq!(
        (session.buffer("F.name"), people(&session).as_str()),
        ("Wall", "Editing with Ana")
    );
    assert_eq!(session.others_in("F.name"), ["Ana"]);
    session.focus_key("F.memo");
    press(&mut session, &server, Key::End);
    typed(&mut session, &server, "!");
    let sent = forms(&mut session, &tab, 400);
    assert_eq!(sent[0], json!({ "form": "focus", "field": "memo" }));
    assert_eq!(sent[1]["edit"], json!([[7, 0, "!"]]));
    said(
        &mut session,
        &tab,
        json!({ "form": "ack", "field": "memo", "no": sent[1]["no"], "version": "2-1" }),
    );
    said(
        &mut session,
        &tab,
        json!({ "form": "set", "field": "memo", "value": "Zero, One two!", "version": "3-2" }),
    );
    typed(&mut session, &server, "?");
    assert_eq!(session.buffer("F.memo"), "Zero, One two!?");

    // what only the others typed is no edit of the user's to keep or to drop
    let sent = forms(&mut session, &tab, 400);
    said(
        &mut session,
        &tab,
        json!({ "form": "ack", "field": "memo", "no": sent[0]["no"], "version": "4-1" }),
    );
    session.press(&KeyPress::with_alt(Key::Char('e')), &server);
    assert_eq!(forms(&mut session, &tab, 0), [json!({ "form": "leave" })]);
    assert_eq!(
        session.buffer("F.name"),
        "Wall",
        "what the form shows is the user's now"
    );
    said(&mut session, &tab, json!({ "form": "open", "peers": ["m2"] }));
    assert_eq!(people(&session), "Ana edits a form here, Alt+E joins");
}

/// Of a field both typed in the user says which it is; a screen gone to again begins with the draft.
#[test]
fn a_field_both_typed_in_is_asked_about_as_the_user_joins() {
    let server = Server::new();
    let mut session = open(&server);
    session.focus_key("F.name");
    typed(&mut session, &server, "s");
    let tab = together(&mut session, &server, json!({ "name": ["Wall", "1-2"] }));
    let Some(ConfirmKind::Changed(field)) = question(&session) else {
        panic!("{:?}", session.top_overlay());
    };
    assert_eq!((field.mine.as_str(), field.theirs.as_str()), ("Fences", "Wall"));
    assert_eq!(session.buffer("F.name"), "Wall");
    press(&mut session, &server, Key::Enter);
    assert_eq!(session.buffer("F.name"), "Fences");
    let sent = forms(&mut session, &tab, 400);
    let set = sent.iter().find(|frame| frame["form"] == "set").unwrap();
    assert_eq!((&set["field"], &set["value"]), (&json!("name"), &json!("Fences")));

    // F5 keeps the draft, and asks nothing about what another typed
    said(
        &mut session,
        &tab,
        json!({ "form": "ack", "field": "name", "no": set["no"], "version": "2-1" }),
    );
    said(
        &mut session,
        &tab,
        json!({ "form": "set", "field": "name", "value": "Hedge", "version": "3-2" }),
    );
    *server.name.lock().unwrap() = "Gate".to_string();
    press(&mut session, &server, Key::F(5));
    assert_eq!((question(&session), session.buffer("F.name")), (None, "Hedge"));
}

/// One save is of all: nobody saves while another does, the others' forms stand on what was saved with no question, and
/// what the user typed while their save was on its way is kept for the next.
#[test]
fn a_save_is_of_the_one_draft() {
    let server = Server::new();
    let mut session = open(&server);
    let tab = together(&mut session, &server, json!({ "name": ["Wall", "1-2"] }));
    said(&mut session, &tab, json!({ "form": "saving", "by": "m2" }));
    session.focus_key("F.save");
    press(&mut session, &server, Key::Enter);
    assert!(
        session.message().contains("is saving this form"),
        "{}",
        session.message()
    );
    assert!(server.saved.lock().unwrap().is_empty());

    *server.name.lock().unwrap() = "Wall".to_string();
    let before = server.asked.lock().unwrap().len();
    said(
        &mut session,
        &tab,
        json!({ "form": "saved", "ok": true, "by": "m2", "fields": { "name": "1-2" } }),
    );
    assert!(!session.is_dirty("F.name"));
    forms(&mut session, &tab, 0);
    session.run_now(&server);
    assert!(
        server.asked.lock().unwrap().len() > before,
        "the screen is read again by itself"
    );
    assert_eq!((question(&session), changed(&session).as_str()), (None, ""));

    // the user saves: all of it, and the others are told what
    session.focus_key("F.note");
    typed(&mut session, &server, "!");
    session.focus_key("F.save");
    session.on_key(&KeyPress::plain(Key::Enter));
    let sent = forms(&mut session, &tab, 0);
    let sent = but_the_memo(&mut session, &tab, sent);
    let [.., note, saving] = &sent[..] else {
        panic!("{sent:?}");
    };
    assert_eq!(
        (&note["field"], &note["value"]),
        (&json!("note"), &json!("Along the road!"))
    );
    assert_eq!(*saving, json!({ "form": "saving" }));
    said(
        &mut session,
        &tab,
        json!({ "form": "ack", "field": "note", "no": note["no"], "version": "5-1" }),
    );
    session.focus_key("F.memo");
    typed(&mut session, &server, "More ");
    let sent = forms(&mut session, &tab, 0);
    let saved = sent
        .iter()
        .find(|frame| frame["form"] == "saved")
        .expect("the others are told");
    assert_eq!(
        (&saved["ok"], &saved["fields"]["note"]),
        (&json!(true), &json!("5-1")),
        "{sent:?}"
    );
    // that it is, the server says
    let is_saved = json!({ "form": "saved", "ok": true, "own": true, "by": "m1", "fields": { "note": "5-1" } });
    said(&mut session, &tab, is_saved);
    let posted = server.saved.lock().unwrap();
    assert_eq!(
        (posted.len(), posted[0]["name"].as_str(), posted[0]["note"].as_str()),
        (1, "Wall", "Along the road!")
    );
    assert!(session.is_dirty("F.memo") && session.buffer("F.memo").contains("More "));
    assert!(!session.is_dirty("F.note"));
}

/// Neither a server that turned it off nor a user who did is asked or told anything more.
#[test]
fn it_can_be_turned_off() {
    let server = Server::new();
    let mut session = open(&server);
    session.take_frames();
    push(&mut session, json!({ "watch": "off" }));
    assert!(session.take_frames().is_empty());
    let before = server.asked.lock().unwrap().len();
    press(&mut session, &server, Key::F(5));
    assert_eq!(server.asked.lock().unwrap().len(), before);

    let server = Server {
        entity_watch: Some(false),
        ..Server::new()
    };
    let mut session = open(&server);
    assert!(session.take_frames().is_empty());
}

#[cfg(feature = "ui")]
mod drawn {
    use super::*;
    use moqui_tui::AppView;

    /// The title line says both where there is room, less where there is less, and the change where there is little.
    #[test]
    fn the_title_line_says_what_fits() {
        let server = Server::new();
        let mut session = open(&server);
        let (tab, _, _) = part(&server);
        *server.people.lock().unwrap() = json!({ "recordList": [{ "entity": "Task", "id": "T1", "more": 0,
            "people": [{ "name": "Ben", "editing": true }], "changedBy": { "name": "Ana" } }] });
        push(
            &mut session,
            json!({ "watch": "people", "tab": tab, "records": [["Task", "T1"]] }),
        );
        *server.name.lock().unwrap() = "Wall".to_string();
        tell(&mut session, &server, by_ana());
        let mut view = AppView::with_session(session, server);
        view.set_clock("Thu 10:00");
        let mut title = |width: u16| {
            view.screen_text(width, 24)
                .lines()
                .next()
                .unwrap_or_default()
                .to_string()
        };
        assert!(
            title(120).contains("Changed by Ana, F5 reads it  Also here: Ben (editing)"),
            "{}",
            title(120)
        );
        assert!(
            title(62).contains("Changed by Ana, F5 reads it  +1 here"),
            "{}",
            title(62)
        );
        assert!(title(36).contains("Changed (F5)"), "{}", title(36));
        assert!(title(36).contains("Task"), "{}", title(36));
    }
}
