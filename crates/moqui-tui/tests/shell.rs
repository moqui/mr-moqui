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

//! The shell around the screens: the palette and go to, quick create, the counters, the tray, the help's documents,
//! the message history, find text, the drawer's choice, and a list's saved finds, columns and exports. No Revue.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use moqui_tui::{
    FakeLink, Key, KeyPress, KeyScheme, LinkCall, MenuAct, MenuItem, Overlay, RawBody, Session, ShellAction, ShellInfo,
    ShellKey, Timer,
};

const MAIN_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/apps/app/Main", "pathList": ["apps", "app", "Main"], "title": "Main" },
  "c": [
    { "t": "link", "id": "toOrders", "text": "Orders", "url": "/apps/app/Orders" },
    { "t": "link", "id": "toParties", "text": "Parties", "url": "/apps/app/Parties" },
    { "t": "formList", "id": "Things", "name": "Things",
      "columns": [{ "title": "Name" }, { "title": "Status" }],
      "rows": [ { "id": "T1", "cells": ["Anvil", "Open"] }, { "id": "T2", "cells": ["Bellows", "Closed"] } ],
      "headerFields": [ { "t": "field", "id": "Things.name", "name": "name", "title": "Name", "w": { "kind": "textLine", "value": "" } } ],
      "savedFinds": { "saveUrl": "/apps/app/Main/formSaveFind", "formLocation": "Main.Things", "parameters": { "name": "A" },
        "clearUrl": "/apps/app/Main?formListFindId=_clear",
        "finds": [ { "id": "F1", "name": "Open things", "url": "/apps/app/Main?formListFindId=F1", "mine": true } ] },
      "selectColumns": { "url": "/apps/app/Main/formSelectColumns", "formLocation": "Things", "parameters": { "name": "A" },
        "shown": [[{ "name": "name", "title": "Name" }], [{ "name": "status", "title": "Status" }]],
        "hidden": [{ "name": "notes", "title": "Notes" }] },
      "exports": [ { "kind": "csv", "label": "CSV", "url": "/apps/app/Main?renderMode=csv" },
                   { "kind": "text", "label": "Text", "url": "/apps/app/Main?renderMode=text" } ] }
  ]
}"#;

const QUICK_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/apps/app/QuickTask" },
  "c": [ { "t": "form", "id": "Q", "name": "Q", "transitionUrl": "/apps/app/QuickTask/create",
    "c": [ { "t": "field", "id": "Q.title", "name": "title", "title": "Title", "w": { "kind": "textLine", "value": "" } } ] } ]
}"#;

const TODAY_JSON: &str = r#"{ "v": 1, "screen": { "path": "/apps/hub/Today" }, "c": [ { "t": "text", "id": "t", "text": "Nothing due" } ] }"#;
const CHAT_JSON: &str =
    r#"{ "v": 1, "screen": { "path": "/apps/hub/Chat" }, "c": [ { "t": "text", "id": "t", "text": "No chats" } ] }"#;

fn press(session: &mut Session, link: &FakeLink, key: Key) -> bool {
    session.press(&KeyPress::plain(key), link)
}

fn typed(session: &mut Session, link: &FakeLink, text: &str) {
    for ch in text.chars() {
        press(session, link, Key::Char(ch));
    }
}

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

fn shell() -> ShellInfo {
    ShellInfo {
        menu: vec![MenuItem {
            title: "App".to_string(),
            url: "/apps/app".to_string(),
            children: vec![MenuItem {
                title: "Orders".to_string(),
                url: "/apps/app/Orders".to_string(),
                children: Vec::new(),
                disabled: false,
                group: String::new(),
            }],
            disabled: false,
            group: String::new(),
        }],
        user: "john.doe".to_string(),
        apps: vec![
            MenuItem {
                title: "Sales".to_string(),
                url: "/qapps/sales?from=palette&note=A%20B".to_string(),
                children: Vec::new(),
                disabled: false,
                group: String::new(),
            },
            MenuItem {
                title: "Tools".to_string(),
                url: "/apps/tools".to_string(),
                children: Vec::new(),
                disabled: false,
                group: String::new(),
            },
            MenuItem {
                title: "Archive".to_string(),
                url: "/qapps-archive/tools".to_string(),
                children: Vec::new(),
                disabled: false,
                group: String::new(),
            },
            MenuItem {
                title: "Outside".to_string(),
                url: "https://example.invalid/qapps/help".to_string(),
                children: Vec::new(),
                disabled: false,
                group: String::new(),
            },
        ],
        quick_create: vec![ShellAction {
            label: "New task".to_string(),
            url: "/qapps/app/QuickTask".to_string(),
            app: "App".to_string(),
            requires_record: false,
        }],
        tray: vec![
            ("Today".to_string(), "/qapps/hub/Today".to_string()),
            ("Chat".to_string(), "/apps/hub/Chat".to_string()),
        ],
        counts: BTreeMap::from([("chat".to_string(), 1), ("today".to_string(), 3)]),
        drawer_open: Some(true),
        ..ShellInfo::default()
    }
}

fn started() -> (Session, FakeLink) {
    started_with(shell())
}

fn started_with(shell: ShellInfo) -> (Session, FakeLink) {
    let sales =
        r#"{ "v": 1, "screen": { "path": "/apps/sales", "pathList": ["apps", "sales"], "title": "Sales" }, "c": [] }"#;
    let link = FakeLink::from_json(&[MAIN_JSON, QUICK_JSON, TODAY_JSON, CHAT_JSON, sales]).unwrap();
    link.answer_shell(shell);
    link.answer_json(
        "/menuData/apps/app/Main",
        BTreeMap::new(),
        serde_json::json!([{ "title": "App", "screenDocList": [{ "title": "App guide", "index": "100", "path": "/apps/app" }] }, {
            "title": "Main",
            "screenDocList": [{ "title": "How to", "index": "1" }, { "title": "App guide", "index": "100", "path": "/apps/app/Main" }],
            "savedFinds": [{ "name": "F1", "title": "Open things", "pathWithParams": "/apps/app/Main?formListFindId=F1" }],
            "extActions": [
                { "name": "x.report", "label": "Report", "kind": "screen", "url": "/apps/app/Main/Report", "parameters": [] },
                { "name": "x.post", "label": "Post", "kind": "transition", "url": "/apps/app/Main/post", "parameters": [] },
                { "name": "x.record", "label": "Record", "kind": "screen", "url": "/apps/app/Record",
                  "parameters": [{ "name": "recordId", "from": "thingId" }] },
                { "name": "x.closed", "label": "Closed only", "kind": "screen", "url": "/apps/app/Closed", "parameters": [],
                  "condition": { "field": "status", "op": "equals", "value": "Closed" } }
            ]
        }]),
    );
    let mut session = Session::start("/apps/app/Main");
    session.run_now(&link);
    (session, link)
}

fn calls(link: &FakeLink) -> Vec<LinkCall> {
    link.calls()
}

fn last_transition(link: &FakeLink) -> Option<(String, BTreeMap<String, String>)> {
    calls(link)
        .into_iter()
        .filter_map(|call| match call {
            LinkCall::Transition { url, fields, .. } => Some((url, fields)),
            _ => None,
        })
        .next_back()
}

#[test]
fn the_palette_finds_apps_then_asks_the_server_once_the_typing_stops() {
    let (mut session, link) = started();
    link.answer_json(
        "/shellSearch",
        map(&[("text", "sa"), ("limit", "5")]),
        serde_json::json!({ "groups": [{ "label": "Orders", "rows": [{ "title": "SO-10023", "url": "/qapps/sales/Order?orderId=SO-10023" }] }] }),
    );
    session.press(&KeyPress::with_ctrl(Key::Char('k')), &link);
    let app_urls: Vec<String> = session
        .palette_rows()
        .into_iter()
        .filter(|row| row.group == "Apps")
        .map(|row| row.subtitle)
        .collect();
    assert_eq!(
        app_urls,
        [
            "/apps/sales?from=palette&note=A%20B",
            "/apps/tools",
            "/qapps-archive/tools",
            "https://example.invalid/qapps/help"
        ]
    );
    typed(&mut session, &link, "sa");
    let titles =
        |session: &Session| -> Vec<String> { session.palette_rows().into_iter().map(|row| row.title).collect() };
    assert_eq!(titles(&session), ["Sales"]);
    press(&mut session, &link, Key::Enter);
    assert_eq!(
        session.path(),
        "/apps/sales",
        "the browser mount is never rendered as a terminal screen"
    );
    assert!(calls(&link).iter().any(|call| matches!(call,
        LinkCall::Level { path, parameters } if path == "/apps/sales" && parameters.get("note").map(String::as_str) == Some("A B")
    )));
    session.press(&KeyPress::with_alt(Key::Left), &link);
    assert_eq!(session.path(), "/apps/app/Main");
    session.press(&KeyPress::with_ctrl(Key::Char('k')), &link);
    typed(&mut session, &link, "sa");
    assert!(session.timer(&Timer::Palette).is_some());
    session.on_time(Instant::now() + Duration::from_secs(1));
    session.run_now(&link);
    assert_eq!(titles(&session), ["Sales", "SO-10023"]);
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Enter);
    assert!(calls(&link).iter().any(|call| matches!(
        call,
        LinkCall::Level { path, parameters } if path == "/apps/sales/Order" && parameters.get("orderId").map(String::as_str) == Some("SO-10023")
    )));
}

#[test]
fn go_to_takes_a_path_or_a_menu_title() {
    // a plain path and a Material /qapps path both go to the terminal's /apps screen
    for input in ["apps/tools", "qapps/tools"] {
        let (mut session, link) = started();
        press(&mut session, &link, Key::Char('g'));
        typed(&mut session, &link, input);
        press(&mut session, &link, Key::Enter);
        assert!(
            calls(&link)
                .iter()
                .any(|call| matches!(call, LinkCall::Level { path, .. } if path == "/apps/tools")),
            "{input}"
        );
    }
}

#[test]
fn quick_create_opens_its_form_in_a_dialog() {
    let (mut session, link) = started();
    press(&mut session, &link, Key::Char('+'));
    let Some(Overlay::Menu(menu)) = session.top_overlay() else {
        panic!("{:?}", session.overlays());
    };
    assert_eq!(menu.items[0].label, "New task");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.dialogs_open().len(), 1);
    assert_eq!(session.focus_id(), "shell-quick/Q.title");
    typed(&mut session, &link, "Call Acme");
    press(&mut session, &link, Key::Enter);
    assert_eq!(
        last_transition(&link),
        Some(("/apps/app/QuickTask/create".to_string(), map(&[("title", "Call Acme")])))
    );
    assert!(session.dialogs_open().is_empty());
    assert!(session.extras().is_empty());
}

#[test]
fn the_counters_come_with_the_shell_and_are_read_again_each_minute() {
    let (mut session, link) = started();
    assert_eq!(session.counts().get("today"), Some(&3));
    link.answer_json(
        "/shellCounts",
        BTreeMap::new(),
        serde_json::json!({ "counts": { "today": 4, "chat": 0 } }),
    );
    let at = session.timer(&Timer::Counts).expect("a count timer");
    assert!(at > Instant::now() + Duration::from_secs(50));
    session.on_time(at);
    session.run_now(&link);
    assert_eq!(session.counts().get("today"), Some(&4));
    assert!(session.timer(&Timer::Counts).is_some());
}

/// Of an answer with the counts of a suite of its own, the shell of that suite takes its own and the theme's its own.
#[test]
fn the_counts_of_an_answer_are_those_of_the_shells_suite() {
    let answer = serde_json::json!({ "counts": { "today": 4 }, "suites": { "home": { "today": 1 } } });
    assert_eq!(moqui_tui::counts_for(&answer, "")["today"], 4);
    assert_eq!(moqui_tui::counts_for(&answer, "home")["today"], 1);
    assert!(moqui_tui::counts_for(&answer, "other").is_empty());
}

/// In an app of another suite the counters are that shell's, none where it has none, and the palette's screens gone to are not
/// the other suite's. A shell of the same suite whose counts failed leaves them as they were.
#[test]
fn another_suites_shell_has_its_own_counters_and_recent_screens() {
    let (mut session, link) = started();
    let recent = |session: &mut Session| {
        session.press(&KeyPress::with_ctrl(Key::Char('k')), &link);
        let rows = session.palette_rows().into_iter().filter(|row| row.group == "Recent");
        let titles = rows.map(|row| row.title).collect::<Vec<_>>().join(",");
        press(session, &link, Key::Escape);
        titles
    };
    let mut go = |to: &str, suite: &str, others: &str, today: Option<i64>| {
        let mut next = shell();
        next.suite = suite.to_string();
        next.other_apps = vec![others.to_string()];
        next.counts = today.map(|count| ("today".to_string(), count)).into_iter().collect();
        link.answer_shell(next);
        session.navigate(to, true);
        session.run_now(&link);
        (session.counts().get("today").copied(), recent(&mut session))
    };
    assert_eq!(go("/apps/sales", "home", "app", None), (None, String::new()));
    assert_eq!(
        go("/apps/app/Main", "", "sales", Some(5)),
        (Some(5), "/apps/app/Main".to_string())
    );
    assert_eq!(go("/apps/hub/Today", "", "sales", None).0, Some(5));
}

#[test]
fn the_tray_shows_its_tabs_and_left_and_right_go_between_them() {
    let (mut session, link) = started();
    session.press(&KeyPress::with_alt(Key::Char('t')), &link);
    let extra = &session.extras()[0];
    assert!(extra.title.starts_with("Today"), "{}", extra.title);
    assert!(matches!(&extra.c[0], moqui_tui::Node::Text { text, .. } if text == "Nothing due"));
    press(&mut session, &link, Key::Right);
    assert_eq!(session.tray_tab(), 1);
    assert!(matches!(&session.extras()[0].c[0], moqui_tui::Node::Text { text, .. } if text == "No chats"));
    press(&mut session, &link, Key::Escape);
    assert!(session.extras().is_empty());
}

#[test]
fn the_tray_opens_on_an_empty_quick_add_and_right_still_goes_to_the_next_tab() {
    // Today's first item is its quick-add text field; Right in it, while empty, goes to Chat; with text it stays
    let today = r#"{ "v": 1, "screen": { "path": "/apps/hub/Today" }, "c": [ { "t": "form", "id": "Add", "name": "Add",
        "transitionUrl": "/apps/hub/Today/add", "c": [ { "t": "field", "id": "Add.text", "name": "text", "title": "Add",
        "w": { "kind": "textLine", "value": "" } } ] } ] }"#;
    let link = FakeLink::from_json(&[MAIN_JSON, QUICK_JSON, today, CHAT_JSON]).unwrap();
    link.answer_shell(shell());
    let mut session = Session::start("/apps/app/Main");
    session.run_now(&link);
    session.press(&KeyPress::with_alt(Key::Char('t')), &link);
    assert!(session.focused_is_text(), "Today opens on its quick add");
    typed(&mut session, &link, "x");
    press(&mut session, &link, Key::Right);
    assert_eq!(session.tray_tab(), 0, "Right in a field with text moves its cursor");
    press(&mut session, &link, Key::Backspace);
    press(&mut session, &link, Key::Right);
    assert_eq!(session.tray_tab(), 1);
}

#[test]
fn the_help_lists_the_screen_documents_and_opens_one() {
    let (mut session, link) = started();
    // the documents of the screens above it first, each from its own screen, and a title once
    let text = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
    assert_eq!(
        session.docs(),
        [text("App guide", "100", "/apps/app"), text("How to", "1", "")]
    );
    link.answer_json(
        "/apps/app/screenDoc",
        map(&[("docIndex", "100"), ("renderMode", "tui")]),
        serde_json::json!({ "t": "html", "id": "screenDoc", "blocks": [{ "kind": "p", "text": "The app." }] }),
    );
    press(&mut session, &link, Key::F(1));
    press(&mut session, &link, Key::Char('1'));
    let doc = &session.extras()[0];
    assert_eq!(doc.title, "App guide");
    assert!(matches!(&doc.c[0], moqui_tui::Node::Html { blocks, .. } if blocks[0].text == "The app."));
    // a document with no path is the screen's own
    link.answer_json(
        "/apps/app/Main/screenDoc",
        map(&[("docIndex", "1"), ("renderMode", "tui")]),
        serde_json::json!({ "t": "html", "id": "screenDoc", "blocks": [{ "kind": "p", "text": "Do this." }] }),
    );
    press(&mut session, &link, Key::Escape);
    press(&mut session, &link, Key::F(1));
    press(&mut session, &link, Key::Char('2'));
    let doc = session
        .extras()
        .iter()
        .find(|extra| extra.title == "How to")
        .expect("How to is open");
    assert!(matches!(&doc.c[0], moqui_tui::Node::Html { blocks, .. } if blocks[0].text == "Do this."));
    // The saved finds of the screen are in the drawer.
    let drawer: Vec<String> = session.drawer_rows().into_iter().map(|row| row.title).collect();
    assert!(
        drawer.contains(&"Saved finds".to_string()) && drawer.contains(&"Open things".to_string()),
        "{drawer:?}"
    );
    // The declared actions that open a screen are there too: not a transition, not one whose parameter or condition the
    // page does not meet (screen/ext.rs).
    let actions: Vec<(String, String)> = session
        .drawer_rows()
        .into_iter()
        .skip_while(|row| row.title != "Actions")
        .skip(1)
        .take_while(|row| row.depth == 1)
        .map(|row| (row.title, row.url))
        .collect();
    assert_eq!(actions, [("Report".to_string(), "/apps/app/Main/Report".to_string())]);
}

#[test]
fn find_text_moves_to_a_link_or_a_list_row_and_n_goes_on() {
    let (mut session, link) = started();
    press(&mut session, &link, Key::Char('/'));
    typed(&mut session, &link, "bell");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.focus_id(), "Things");
    assert_eq!(session.row_at("Things"), 1);
    session.press(&KeyPress::plain(Key::Char('/')), &link);
    typed(&mut session, &link, "r");
    press(&mut session, &link, Key::Enter);
    let first = session.focus_id().to_string();
    press(&mut session, &link, Key::Char('n'));
    assert_ne!(session.focus_id(), first, "n goes to the next match");
    press(&mut session, &link, Key::Char('/'));
    typed(&mut session, &link, "zzz");
    press(&mut session, &link, Key::Enter);
    assert!(session.message_is_error());
    // Every message is in the history.
    session.press(&KeyPress::with_alt(Key::Char('m')), &link);
    assert_eq!(session.top_overlay(), Some(&Overlay::Messages));
    assert!(session.history().iter().any(|message| message.text.contains("zzz")));
}

/// A menu item whose link is disabled (`disableLink`) is a drawer row with no url: drawn dimmed, never followed, and not
/// offered by the palette's Go to.
#[test]
fn a_disabled_menu_item_is_a_drawer_row_without_a_link() {
    let menu = vec![MenuItem {
        title: "App".to_string(),
        url: "/apps/app".to_string(),
        children: vec![
            MenuItem {
                title: "Orders".to_string(),
                url: "/apps/app/Orders".to_string(),
                ..MenuItem::default()
            },
            MenuItem {
                title: "Locked".to_string(),
                url: "/apps/app/Locked".to_string(),
                disabled: true,
                group: String::new(),
                ..MenuItem::default()
            },
        ],
        disabled: false,
        group: String::new(),
    }];
    let rows = moqui_tui::drawer_rows(&menu);
    let shown: Vec<(&str, &str, bool)> = rows
        .iter()
        .map(|row| (row.title.as_str(), row.url.as_str(), row.disabled))
        .collect();
    assert_eq!(
        shown,
        [
            ("App", "/apps/app", false),
            ("Orders", "/apps/app/Orders", false),
            ("Locked", "", true)
        ]
    );
}

/// A menu item's group (a `menu-group`) is a heading above the first of each run of items that share it; an item with
/// no group has none, and a heading is not a link.
#[test]
fn a_menu_group_is_a_heading_above_its_run_of_items() {
    let item = |title: &str, group: &str| MenuItem {
        title: title.to_string(),
        url: format!("/apps/system/{title}"),
        group: group.to_string(),
        ..MenuItem::default()
    };
    let menu = vec![MenuItem {
        title: "System".to_string(),
        url: "/apps/system".to_string(),
        children: vec![
            item("Home", ""),
            item("Caches", "Server"),
            item("Threads", "Server"),
            item("Users", "Security"),
            item("Print", ""),
            item("Jobs", "Server"),
        ],
        ..MenuItem::default()
    }];
    let rows = moqui_tui::drawer_rows(&menu);
    let shown: Vec<(&str, bool)> = rows
        .iter()
        .map(|row| (row.title.as_str(), row.url.is_empty()))
        .collect();
    assert_eq!(
        shown,
        [
            ("System", false),
            ("Home", false),
            ("Server", true),
            ("Caches", false),
            ("Threads", false),
            ("Security", true),
            ("Users", false),
            ("Print", false),
            ("Server", true),
            ("Jobs", false),
        ]
    );
    assert!(
        rows.iter().filter(|row| row.url.is_empty()).all(|row| row.depth == 1),
        "a heading at its items' level"
    );
}

/// Enter or Right on a disabled drawer row does nothing: the drawer stays open on it and nothing is loaded.
#[test]
fn enter_on_a_disabled_drawer_row_keeps_the_drawer_open() {
    let (mut session, link) = started();
    // Classic, where Right follows a drawer row as Enter does.
    session.set_key_scheme_override(Some(KeyScheme::Classic));
    session.set_menu(vec![MenuItem {
        title: "App".to_string(),
        url: "/apps/app".to_string(),
        children: vec![
            MenuItem {
                title: "Orders".to_string(),
                url: "/apps/app/Orders".to_string(),
                ..MenuItem::default()
            },
            MenuItem {
                title: "Locked".to_string(),
                url: "/apps/app/Locked".to_string(),
                disabled: true,
                group: String::new(),
                ..MenuItem::default()
            },
        ],
        disabled: false,
        group: String::new(),
    }]);
    if session.top_overlay() != Some(&Overlay::Drawer(0)) {
        press(&mut session, &link, Key::F(9));
    }
    if session.top_overlay() != Some(&Overlay::Drawer(0)) {
        press(&mut session, &link, Key::F(9));
    }
    assert_eq!(session.top_overlay(), Some(&Overlay::Drawer(0)));
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Down);
    let before = calls(&link).len();
    for key in [Key::Enter, Key::Right] {
        let shown = format!("{key:?}");
        press(&mut session, &link, key);
        assert_eq!(session.top_overlay(), Some(&Overlay::Drawer(2)), "{shown}");
    }
    assert!(
        !calls(&link)[before..]
            .iter()
            .any(|call| matches!(call, LinkCall::Level { path, .. } if path.contains("Locked") || path.is_empty())),
        "{:?}",
        calls(&link)
    );
}

#[test]
fn the_drawer_choice_is_kept_as_a_preference() {
    let (mut session, link) = started();
    // The shell's preference: open.
    assert_eq!(session.drawer_choice(), Some(true));
    link.answer_json("/apps/setPreference", BTreeMap::new(), serde_json::json!({}));
    press(&mut session, &link, Key::F(9));
    press(&mut session, &link, Key::F(9));
    let kept: Vec<BTreeMap<String, String>> = calls(&link)
        .into_iter()
        .filter_map(|call| match call {
            LinkCall::Json { url, parameters, .. } if url == "/apps/setPreference" => Some(parameters),
            _ => None,
        })
        .collect();
    assert_eq!(
        kept.last(),
        Some(&map(&[
            ("preferenceKey", "TUI_DRAWER_OPEN"),
            ("preferenceValue", "false")
        ]))
    );
}

#[test]
fn saved_finds_apply_save_and_delete() {
    let (mut session, link) = started();
    while session.focus_id() != "Things" {
        press(&mut session, &link, Key::Tab);
    }
    press(&mut session, &link, Key::F(10));
    let Some(Overlay::Menu(menu)) = session.top_overlay().cloned() else {
        panic!();
    };
    let labels: Vec<&str> = menu.items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(
        labels,
        ["Find…", "Saved finds…", "Columns…", "Export CSV", "Export Text"]
    );
    let at = labels.iter().position(|label| *label == "Saved finds…").unwrap();
    for _ in 0..at {
        press(&mut session, &link, Key::Down);
    }
    press(&mut session, &link, Key::Enter);
    let Some(Overlay::Menu(finds)) = session.top_overlay().cloned() else {
        panic!();
    };
    let labels: Vec<&str> = finds.items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Clear the current find",
            "Open things",
            "Save the current find…",
            "Make default: Open things",
            "Delete: Open things"
        ]
    );
    for _ in 0..2 {
        press(&mut session, &link, Key::Down);
    }
    press(&mut session, &link, Key::Enter);
    typed(&mut session, &link, "Mine");
    press(&mut session, &link, Key::Enter);
    assert_eq!(
        last_transition(&link),
        Some((
            "/apps/app/Main/formSaveFind".to_string(),
            map(&[
                ("_findDescription", "Mine"),
                ("formLocation", "Main.Things"),
                ("name", "A")
            ])
        ))
    );
}

#[test]
fn columns_show_hide_and_save_as_the_column_tree() {
    let (mut session, link) = started();
    while session.focus_id() != "Things" {
        press(&mut session, &link, Key::Tab);
    }
    press(&mut session, &link, Key::F(10));
    press(&mut session, &link, Key::Char('c'));
    let Some(Overlay::Columns(columns)) = session.top_overlay().cloned() else {
        panic!("{:?}", session.overlays());
    };
    assert_eq!(columns.entries.len(), 3);
    // Hide Name, then show Notes: Status is column 1, Notes column 2.
    press(&mut session, &link, Key::Char(' '));
    let Some(Overlay::Columns(columns)) = session.top_overlay().cloned() else {
        panic!();
    };
    let at = columns.entries.iter().position(|entry| entry.name == "notes").unwrap();
    for _ in 0..at {
        press(&mut session, &link, Key::Down);
    }
    while !matches!(session.top_overlay(), Some(Overlay::Columns(c)) if c.entries[c.at].name == "notes") {
        press(&mut session, &link, Key::Down);
    }
    press(&mut session, &link, Key::Char(' '));
    press(&mut session, &link, Key::Enter);
    let (url, fields) = last_transition(&link).unwrap();
    assert_eq!(url, "/apps/app/Main/formSelectColumns");
    assert_eq!(fields.get("SaveColumns").map(String::as_str), Some("SaveColumns"));
    let tree: serde_json::Value = serde_json::from_str(&fields["columnsTree"]).unwrap();
    assert_eq!(tree[0]["id"], "hidden");
    assert_eq!(tree[0]["children"][0]["id"], "name");
    assert_eq!(tree[1]["children"][0]["id"], "status");
    assert_eq!(tree[2]["children"][0]["id"], "notes");
}

#[test]
fn an_export_is_a_file_to_save_or_text_to_read() {
    let (mut session, link) = started();
    link.answer_raw(
        "/apps/app/Main",
        RawBody {
            content_type: "text/csv".to_string(),
            file_name: "Things.csv".to_string(),
            bytes: b"name\nAnvil\n".to_vec(),
        },
    );
    while session.focus_id() != "Things" {
        press(&mut session, &link, Key::Tab);
    }
    press(&mut session, &link, Key::F(10));
    while !matches!(session.top_overlay(), Some(Overlay::Menu(m)) if m.items[m.at].label == "Export CSV") {
        press(&mut session, &link, Key::Down);
    }
    press(&mut session, &link, Key::Enter);
    let files = session.take_downloads();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].file_name, "Things.csv");
    assert!(calls(&link).iter().any(|call| matches!(
        call,
        LinkCall::Raw { url, parameters } if url == "/apps/app/Main" && parameters.get("renderMode").map(String::as_str) == Some("csv")
    )));
    session.saved(Ok("/tmp/Things.csv".to_string()));
    assert!(session.message().contains("Things.csv"));
}

#[test]
fn a_record_header_refreshes_after_a_write_or_f5_and_stays_cached_between_tabs() {
    use moqui_tui::{Node, TransitionOutcome};

    let child = r#"{"v":1,"screen":{"path":"/apps/app/Project/Overview","pathList":["apps","app","Project","Overview"]},"c":[]}"#;
    let team =
        r#"{"v":1,"screen":{"path":"/apps/app/Project/Team","pathList":["apps","app","Project","Team"]},"c":[]}"#;
    let parent = |status: &str| {
        serde_json::json!({"v":1,"screen":{"path":"/apps/app/Project","pathList":["apps","app","Project"]},
            "c":[{"t":"text","id":"status","text":status},
                {"t":"link","id":"change","text":"Change status","url":"/apps/app/Project/change","method":"post"}]})
        .to_string()
    };
    let header = |session: &Session| match &session.nav().parents()[0].model.c[0] {
        Node::Text { text, .. } => text.clone(),
        other => panic!("expected the header's status, got {other:?}"),
    };
    let planning = parent("Planning");
    let old = FakeLink::from_json(&[child, team, &planning]).unwrap();
    let mut session = Session::start("/apps/app/Project/Overview?id=P1");
    session.run_now(&old);
    assert_eq!(header(&session), "Planning");

    let approved = parent("Approved");
    let current = FakeLink::from_json(&[child, team, &approved]).unwrap();
    session.navigate("/apps/app/Project/Team?id=P1", true);
    session.run_now(&current);
    assert_eq!(
        header(&session),
        "Planning",
        "normal tab navigation keeps the parent cache"
    );
    press(&mut session, &current, Key::F(5));
    assert_eq!(
        header(&session),
        "Approved",
        "explicit refresh reloads the record header too"
    );

    let complete = parent("Complete");
    let changed = FakeLink::from_json(&[child, team, &complete]).unwrap();
    let mut outcome = TransitionOutcome::saved("Status changed");
    outcome.screen_url = "/apps/app/Project/Team".into();
    outcome.parameters = map(&[("id", "P1")]);
    changed.answer_transition("/apps/app/Project/change", outcome);
    assert_eq!(session.focus_id(), "change");
    press(&mut session, &changed, Key::Enter);
    assert_eq!(session.path(), "/apps/app/Project/Team");
    assert_eq!(
        header(&session),
        "Complete",
        "a write refreshes the header after its redirect"
    );

    // A save that stays on the screen asks for the header once, not again through the screen's own reload.
    let header_calls = |link: &FakeLink| {
        calls(link)
            .iter()
            .filter(|call| matches!(call, LinkCall::Parent { path, .. } if path == "/apps/app/Project.tui"))
            .count()
    };
    let closed = parent("Closed");
    let stay = FakeLink::from_json(&[child, team, &closed]).unwrap();
    stay.answer_transition("/apps/app/Project/change", TransitionOutcome::saved("Status changed"));
    assert_eq!(session.focus_id(), "change");
    press(&mut session, &stay, Key::Enter);
    assert_eq!(session.path(), "/apps/app/Project/Team");
    assert_eq!(header(&session), "Closed");
    assert_eq!(header_calls(&stay), 1, "{:?}", calls(&stay));
}

#[test]
fn app_links_use_the_terminal_mount_but_explicit_browser_opening_keeps_the_material_address() {
    let main = r#"{"v":1,"screen":{"path":"/apps/app/Main","pathList":["apps","app","Main"]},"c":[
        {"t":"link","id":"inside","text":"See changes","url":"/qapps/app/Changes?id=MR1&note=A%20B"},
        {"t":"link","id":"outside","text":"External","url":"https://example.invalid/qapps/help"},
        {"t":"link","id":"print","text":"Print","url":"/apps/app/Main?renderMode=html-print&id=P1&note=A%20B"},
        {"t":"link","id":"otherMount","text":"Other mount","url":"/qapps-archive/help"},
        {"t":"formList","id":"Files","name":"Files","columns":[{"name":"file","title":"File"}],"rows":[{"key":"R1","cells":[
            {"t":"link","id":"inline","text":"Open estimate","url":"/apps/app/estimateFile?id=E1&note=A%20B","browser":true}
        ]}]}]}"#;
    let changes = r#"{"v":1,"screen":{"path":"/apps/app/Changes","pathList":["apps","app","Changes"]},"c":[]}"#;
    let link = FakeLink::from_json(&[main, changes]).unwrap();
    let mut session = Session::start("/apps/app/Main");
    session.run_now(&link);
    press(&mut session, &link, Key::Char('o'));
    assert_eq!(
        session.take_open().as_deref(),
        Some("/qapps/app/Changes?id=MR1&note=A%20B")
    );
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.path(), "/apps/app/Changes");
    assert_eq!(session.parameters().get("note").map(String::as_str), Some("A B"));
    assert_eq!(session.parameters().get("id").map(String::as_str), Some("MR1"));
    assert!(!link
        .calls()
        .iter()
        .any(|call| matches!(call, LinkCall::Level {path, ..} if path.starts_with("/qapps/"))));
    session.press(&KeyPress::with_alt(Key::Left), &link);
    press(&mut session, &link, Key::Tab);
    assert_eq!(session.focus_id(), "outside");
    press(&mut session, &link, Key::Enter);
    assert_eq!(
        session.take_open().as_deref(),
        Some("https://example.invalid/qapps/help")
    );
    let before_print = link.calls().len();
    press(&mut session, &link, Key::Tab);
    assert_eq!(session.focus_id(), "print");
    press(&mut session, &link, Key::Enter);
    assert_eq!(
        session.take_open().as_deref(),
        Some("/apps/app/Main?renderMode=html-print&id=P1&note=A%20B")
    );
    assert_eq!(session.path(), "/apps/app/Main");
    assert_eq!(
        link.calls().len(),
        before_print,
        "print opens in the browser without asking for a TUI model"
    );
    assert!(session.focus_key("Files"));
    let before_inline = link.calls().len();
    press(&mut session, &link, Key::Enter);
    assert_eq!(
        session.take_open().as_deref(),
        Some("/apps/app/estimateFile?id=E1&note=A%20B")
    );
    assert_eq!(session.path(), "/apps/app/Main");
    assert_eq!(
        link.calls().len(),
        before_inline,
        "an authored browser row link is not requested as TUI JSON"
    );
    assert!(session.focus_key("otherMount"));
    press(&mut session, &link, Key::Enter);
    assert!(link
        .calls()
        .iter()
        .any(|call| matches!(call, LinkCall::Level {path, ..} if path == "/qapps-archive/help")));
}

#[test]
fn f10_offers_only_the_focused_rows_actions_and_keeps_their_confirmation() {
    let rows: Vec<serde_json::Value> = ["R1", "R2"]
        .iter()
        .map(|id| {
            serde_json::json!({"id":id,"cells":[
                {"t":"link","id":format!("open-{id}"),"text":format!("Open {id}"),"url":format!("/record?id={id}")},
                {"t":"dialog","id":format!("edit-{id}"),"title":format!("Edit {id}"),"c":[]},
                {"t":"link","id":format!("approve-{id}"),"text":"Approve","url":format!("/approve?id={id}"),
                    "method":"post","writes":true,"browser":true,"confirm":format!("Approve {id}?")}
            ]})
        })
        .collect();
    let main = serde_json::json!({"v":1,"screen":{"path":"/rows"},"c":[
        {"t":"formList","id":"Rows","name":"Rows","columns":[{"title":"Record"},{"title":"Edit"},{"title":"Approve"}],"rows":rows}
    ]}).to_string();
    let link = FakeLink::from_json(&[&main]).unwrap();
    link.answer_transition("/approve", moqui_tui::TransitionOutcome::saved("Approved"));
    let mut session = Session::start("/rows");
    session.run_now(&link);
    let labels = |session: &Session| match session.top_overlay() {
        Some(Overlay::Menu(menu)) => menu.items.iter().map(|item| item.label.clone()).collect::<Vec<_>>(),
        other => panic!("expected row actions, got {other:?}"),
    };
    press(&mut session, &link, Key::F(10));
    // the row's link that goes somewhere is listed too, under its column
    assert_eq!(labels(&session), ["Edit R1…", "Approve", "Record ▸ Open R1"]);
    press(&mut session, &link, Key::Escape);
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::F(10));
    assert_eq!(labels(&session), ["Edit R2…", "Approve", "Record ▸ Open R2"]);
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Enter);
    assert!(matches!(session.top_overlay(), Some(Overlay::Confirm(confirm))
        if matches!(&confirm.kind, moqui_tui::ConfirmKind::Ask(text) if text == "Approve R2?")));
    assert_eq!(last_transition(&link), None);
    press(&mut session, &link, Key::Escape);
    assert_eq!(last_transition(&link), None);
    press(&mut session, &link, Key::F(10));
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Enter);
    press(&mut session, &link, Key::Right);
    press(&mut session, &link, Key::Enter);
    assert_eq!(last_transition(&link), Some(("/approve".into(), map(&[("id", "R2")]))));
}

/// Enter on a row opens its link to another screen before one back to the screen shown (a filter, a toggle); a row
/// with no link says there is nothing to open and points to F10 when it has actions.
#[test]
fn enter_prefers_a_link_to_another_screen_and_says_when_nothing_opens() {
    let main = serde_json::json!({"v":1,"screen":{"path":"/caps"},"c":[
        {"t":"formList","id":"Caps","name":"Caps","columns":[{"title":"Toggle"},{"title":"Group"}],"rows":[
            {"id":"A","cells":[{"t":"link","id":"t-A","text":"End","url":"/caps?end=A"},
                               {"t":"link","id":"g-A","text":"Group A","url":"/group?groupId=A"}]},
            {"id":"B","cells":["Ended", ""]}
        ]}
    ]})
    .to_string();
    let group = serde_json::json!({"v":1,"screen":{"path":"/group"},"c":[]}).to_string();
    let link = FakeLink::from_json(&[&main, &group]).unwrap();
    let mut session = Session::start("/caps");
    session.run_now(&link);
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Enter);
    assert!(
        session.message().starts_with("Nothing to open on this row"),
        "{}",
        session.message()
    );
    press(&mut session, &link, Key::Up);
    press(&mut session, &link, Key::Enter);
    assert!(
        link.calls()
            .iter()
            .any(|call| matches!(call, LinkCall::Level {path, ..} if path == "/group")),
        "{:?}",
        link.calls()
    );
}

/// The link a list names to open its rows (`open`, its row-open-field's) may post: Enter posts it and goes where it
/// answers (a notification read as its record opens). A post that is not the open link stays off Enter.
#[test]
fn enter_posts_a_rows_open_link_and_follows_its_answer() {
    let main = serde_json::json!({"v":1,"screen":{"path":"/notes"},"c":[
        {"t":"formList","id":"Notes","name":"Notes","columns":[{"title":"Title"},{"title":"Read"}],"rows":[
            {"id":"A","cells":[{"t":"link","id":"open-A","text":"Note A","url":"/openRead?id=A","method":"post","writes":true,"open":true},
                               ""]},
            {"id":"B","cells":["Note B",
                               {"t":"link","id":"mark-B","text":"Mark read","url":"/markRead?id=B","method":"post","writes":true}]}
        ]}
    ]})
    .to_string();
    let record = serde_json::json!({"v":1,"screen":{"path":"/record"},"c":[]}).to_string();
    let link = FakeLink::from_json(&[&main, &record]).unwrap();
    let mut outcome = moqui_tui::TransitionOutcome::saved("");
    outcome.screen_url = "/record".into();
    outcome.parameters = map(&[("id", "A")]);
    link.answer_transition("/openRead", outcome);
    let mut session = Session::start("/notes");
    session.run_now(&link);
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Enter);
    assert!(
        session.message().starts_with("Nothing to open on this row"),
        "{}",
        session.message()
    );
    assert_eq!(last_transition(&link), None);
    press(&mut session, &link, Key::Up);
    press(&mut session, &link, Key::Enter);
    assert_eq!(last_transition(&link), Some(("/openRead".into(), map(&[("id", "A")]))));
    assert_eq!(session.path(), "/record");
}

/// A validation error the screen's render added (a find value that is not a date) is on the message line: no submitted
/// form is there to mark it.
#[test]
fn a_validation_error_from_the_render_is_on_the_message_line() {
    let main = serde_json::json!({"v":1,"screen":{"path":"/inbox"},
        "messages":{"info":[],"errors":[],"validationErrors":[
            {"form":"","field":"sentDate","message":"Sent Date: 'zz' is not a valid date and time"}]},
        "c":[{"t":"text","id":"t","text":"No rows match"}]})
    .to_string();
    let link = FakeLink::from_json(&[&main]).unwrap();
    let mut session = Session::start("/inbox");
    session.run_now(&link);
    assert_eq!(session.message(), "Sent Date: 'zz' is not a valid date and time");
}

/// The breadcrumb names each level by its menu title when the server sends them (`pathTitles`), else by its name with
/// the leaf's title.
#[test]
fn the_breadcrumb_uses_each_levels_menu_title() {
    let titled = r#"{"v":1,"screen":{"path":"/apps/mfg/BillsOfMaterials/FindBom",
        "pathList":["apps","mfg","BillsOfMaterials","FindBom"],
        "pathTitles":["Applications","Manufacturing","Bills of Materials","Find BOM"],"title":"FindBom"},"c":[]}"#;
    let session = Session::new(moqui_tui::ScreenModel::from_json(titled).unwrap());
    assert_eq!(session.crumbs(), ["Manufacturing", "Bills of Materials", "Find BOM"]);
    let plain = r#"{"v":1,"screen":{"path":"/apps/mfg/BillsOfMaterials/FindBom",
        "pathList":["apps","mfg","BillsOfMaterials","FindBom"],"title":"Find BOM"},"c":[]}"#;
    let session = Session::new(moqui_tui::ScreenModel::from_json(plain).unwrap());
    assert_eq!(session.crumbs(), ["mfg", "BillsOfMaterials", "Find BOM"]);
    // a level titled as the one after it (a screen whose default subscreen is its own list) is one crumb
    let repeated = r#"{"v":1,"screen":{"path":"/apps/purchasing/Suppliers/Suppliers",
        "pathList":["apps","purchasing","Suppliers","Suppliers"],
        "pathTitles":["Applications","Purchasing","Suppliers","Suppliers"],"title":"Suppliers"},"c":[]}"#;
    let session = Session::new(moqui_tui::ScreenModel::from_json(repeated).unwrap());
    assert_eq!(session.crumbs(), ["Purchasing", "Suppliers"]);
}

/// A saved find is a drawer row on its Find screen's path: the one the screen's parameters hold is marked as shown, not
/// the plain Find row nor the other finds; on the plain Find screen, only the Find row is.
#[test]
fn a_drawer_row_with_a_query_is_shown_only_when_the_screen_holds_it() {
    let row = |title: &str, url: &str, depth: usize| moqui_tui::DrawerRow {
        title: title.to_string(),
        url: url.to_string(),
        depth,
        disabled: false,
    };
    let rows = vec![
        row("Accounting", "/apps/acct", 0),
        row("Find Invoice", "/apps/acct/Invoice/FindInvoice", 1),
        row(
            "AR Customer Statement",
            "/apps/acct/Invoice/FindInvoice?formListFindId=AR_STMT",
            1,
        ),
        row("AP Due", "/apps/acct/Invoice/FindInvoice?formListFindId=AP_DUE", 1),
        row("Payments", "/apps/acct/Payment", 1),
        row("Home", "/apps", 0),
    ];
    let paths = ["/apps/acct", "/apps/acct/Invoice", "/apps/acct/Invoice/FindInvoice"];
    let saved = BTreeMap::from([("formListFindId".to_string(), "AR_STMT".to_string())]);
    assert_eq!(
        moqui_tui::drawer_active(&rows, &paths, &saved),
        [true, false, true, false, false, false]
    );
    assert_eq!(
        moqui_tui::drawer_active(&rows, &paths, &BTreeMap::new()),
        [true, true, false, false, false, false]
    );
}

/// The drawer opens the current path below the app's top-level screens, as the browser's does: each level's subscreens
/// (from the menu data) under its screen's row, a level more indented, the one shown marked; a level whose subscreen on
/// the path has its own title gives way to it; Down walks every row.
#[test]
fn the_drawer_nests_the_deeper_levels_of_the_path() {
    let item = |title: &str, url: &str, children: Vec<MenuItem>| MenuItem {
        title: title.to_string(),
        url: url.to_string(),
        children,
        ..MenuItem::default()
    };
    let leaf = r#"{"v":1,"screen":{"path":"/apps/people/Payroll/Runs/Open","pathList":["apps","people","Payroll","Runs","Open"],
        "title":"Open runs"},"c":[]}"#;
    let closed = r#"{"v":1,"screen":{"path":"/apps/people/Payroll/Runs/Closed","title":"Closed runs"},"c":[]}"#;
    let link = FakeLink::from_json(&[leaf, closed]).unwrap();
    link.answer_shell(ShellInfo {
        menu: vec![item(
            "People",
            "/apps/people",
            vec![
                item("Employees", "/apps/people/Employees", Vec::new()),
                // the url of a screen with a default subscreen goes on to it, as the server's pathWithParams does
                item("Payroll", "/apps/people/Payroll/Runs/Open", Vec::new()),
                item("Time & leave", "/apps/people/Time", Vec::new()),
            ],
        )],
        drawer_open: Some(true),
        ..ShellInfo::default()
    });
    link.answer_json(
        "/menuData/apps/people/Payroll/Runs/Open",
        BTreeMap::new(),
        serde_json::json!([
            { "title": "Applications", "path": "/apps", "subscreens": [{ "title": "People", "path": "/apps/people", "active": true }] },
            { "title": "People", "path": "/apps/people", "subscreens": [
                { "title": "Employees", "path": "/apps/people/Employees" },
                { "title": "Payroll", "path": "/apps/people/Payroll", "active": true } ] },
            { "title": "Payroll", "path": "/apps/people/Payroll", "subscreens": [
                { "title": "Runs", "path": "/apps/people/Payroll/Runs", "pathWithParams": "/apps/people/Payroll/Runs/Open", "active": true },
                { "title": "Pay grades", "path": "/apps/people/Payroll/Grades", "group": "Setup" },
                { "title": "Locked", "path": "/apps/people/Payroll/Locked", "disableLink": true } ] },
            { "title": "Runs", "path": "/apps/people/Payroll/Runs", "subscreens": [
                { "title": "Runs", "path": "/apps/people/Payroll/Runs/Open", "active": true },
                { "title": "Closed runs", "path": "/apps/people/Payroll/Runs/Closed" } ] },
            { "title": "Open runs", "path": "/apps/people/Payroll/Runs/Open", "subscreens": [] }
        ]),
    );
    let mut session = Session::start("/apps/people/Payroll/Runs/Open");
    session.run_now(&link);
    let rows = session.drawer_rows();
    let shown: Vec<(usize, &str)> = rows.iter().map(|row| (row.depth, row.title.as_str())).collect();
    assert_eq!(
        shown,
        [
            (0, "People"),
            (1, "Employees"),
            (1, "Payroll"),
            // Runs' own list has its title: the list takes Runs' place, its sibling beside it
            (2, "Runs"),
            (2, "Closed runs"),
            (2, "Setup"),
            (2, "Pay grades"),
            (2, "Locked"),
            (1, "Time & leave"),
            (0, "Home"),
        ],
        "{rows:?}"
    );
    assert!(rows[7].disabled && rows[7].url.is_empty(), "{rows:?}");
    let marks = moqui_tui::drawer_active(&rows, &session.paths(), session.parameters());
    let marked: Vec<&str> = rows
        .iter()
        .zip(&marks)
        .filter(|(_, on)| **on)
        .map(|(row, _)| row.url.as_str())
        .collect();
    assert_eq!(
        marked,
        // Payroll's row and its Runs row both go on to the default subscreen
        [
            "/apps/people",
            "/apps/people/Payroll/Runs/Open",
            "/apps/people/Payroll/Runs/Open"
        ],
        "{rows:?}"
    );
    // F9 focuses the drawer; the arrows reach a nested row and Enter follows it
    session.press(&KeyPress::plain(Key::F(9)), &link);
    for _ in 0..rows.len() {
        match session.drawer_focus() {
            Some(at) if at < 4 => press(&mut session, &link, Key::Down),
            Some(at) if at > 4 => press(&mut session, &link, Key::Up),
            _ => break,
        };
    }
    assert_eq!(session.drawer_focus(), Some(4), "{:?}", session.overlays());
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.path(), "/apps/people/Payroll/Runs/Closed");
}

fn chord(key: char, label: &str, url: &str, action: &str, app: &str, scope: &str) -> ShellKey {
    ShellKey {
        key,
        label: label.to_string(),
        url: url.to_string(),
        action: action.to_string(),
        app: app.to_string(),
        scope: scope.to_string(),
    }
}

fn chorded(scheme: KeyScheme) -> (Session, FakeLink) {
    let mut with_keys = shell();
    with_keys.keymap = vec![
        chord('o', "Orders", "/qapps/app/Orders", "", "app", "app"),
        chord('t', "Tools", "/qapps/tools", "", "hub", ""),
        // another app's own key does not act here, and the app's own key wins over a global one of the same key
        chord('x', "Elsewhere", "/qapps/sales/X", "", "sales", "sales"),
        chord('o', "Global orders", "/qapps/sales/Orders", "", "sales", "global"),
        chord('k', "Search", "", "palette", "hub", "global"),
    ];
    let (mut session, link) = started_with(with_keys);
    session.set_key_scheme_override(Some(scheme));
    (session, link)
}

/// F4: `g` then a chord's key goes to its screen, in either scheme; `g /` and `g g` open the path prompt, another key
/// opens it with the key typed, Esc leaves it, and Ctrl+G opens the prompt at once.
#[test]
fn the_apps_go_to_chords_go_to_their_screens_and_the_path_prompt_stays() {
    for scheme in [KeyScheme::Modern, KeyScheme::Classic] {
        let (mut session, link) = chorded(scheme);
        assert_eq!(session.current_app(), "app");
        let keys: Vec<(char, &str)> = session
            .go_keys()
            .into_iter()
            .map(|key| (key.key, key.label.as_str()))
            .collect();
        assert_eq!(keys, [('o', "Orders"), ('t', "Tools"), ('k', "Search")], "{scheme:?}");
        press(&mut session, &link, Key::Char('g'));
        assert!(session.go_pending());
        assert!(session.message().contains("o=Orders"), "{}", session.message());
        press(&mut session, &link, Key::Char('o'));
        assert!(!session.go_pending());
        assert!(
            calls(&link)
                .iter()
                .any(|call| matches!(call, LinkCall::Level { path, .. } if path == "/apps/app/Orders")),
            "{scheme:?}"
        );
    }
    let (mut session, link) = chorded(KeyScheme::Modern);
    press(&mut session, &link, Key::Char('g'));
    press(&mut session, &link, Key::Char('k'));
    assert!(matches!(session.top_overlay(), Some(Overlay::Palette(palette)) if !palette.go));
    press(&mut session, &link, Key::Escape);
    for second in ['/', 'g'] {
        press(&mut session, &link, Key::Char('g'));
        press(&mut session, &link, Key::Char(second));
        assert!(matches!(session.top_overlay(), Some(Overlay::Palette(palette)) if palette.go && palette.text == "/"));
        press(&mut session, &link, Key::Escape);
    }
    press(&mut session, &link, Key::Char('g'));
    press(&mut session, &link, Key::Char('a'));
    assert!(matches!(session.top_overlay(), Some(Overlay::Palette(palette)) if palette.go && palette.text == "/a"));
    press(&mut session, &link, Key::Escape);
    press(&mut session, &link, Key::Char('g'));
    press(&mut session, &link, Key::Escape);
    assert!(session.top_overlay().is_none() && !session.go_pending());
    // the hint is not kept in the history, and the wait ends with its time or a click
    assert!(!session
        .history()
        .iter()
        .any(|message| message.text.starts_with("Go to:")));
    press(&mut session, &link, Key::Char('g'));
    session.on_time(Instant::now() + Duration::from_secs(4));
    assert!(!session.go_pending() && session.message().is_empty());
    press(&mut session, &link, Key::Char('o'));
    assert!(session.top_overlay().is_none());
    press(&mut session, &link, Key::Char('g'));
    session.click(&moqui_tui::Target::Block, 1);
    assert!(!session.go_pending());
    session.press(&KeyPress::with_ctrl(Key::Char('g')), &link);
    assert!(matches!(session.top_overlay(), Some(Overlay::Palette(palette)) if palette.go));
}

const RECORD_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/apps/app/Record", "pathList": ["apps", "app", "Record"], "title": "Record" },
  "c": [ { "t": "context", "id": "ctx", "entity": "mantle.order.OrderHeader", "record": "SO 1", "title": "Order SO 1" },
         { "t": "text", "id": "t", "text": "An order" } ]
}"#;

/// Round 2 (plans/archive/MR-Upgrade-Framework.md): the title line draws the shell's indicators (`/shellIndicators`, Marble's
/// organization) as chips that open their screens, asked again on a push their `refreshOn` names; quick create offers a
/// kind that needs a record only on a screen with one (its `context`), and sends the record as the browser's + does.
/// It draws the shell, so it needs the `ui` feature.
#[cfg(feature = "ui")]
#[test]
fn the_shell_indicators_are_chips_and_quick_create_takes_the_screens_record() {
    let mut with_note = shell();
    with_note.quick_create.push(ShellAction {
        label: "Note".to_string(),
        url: "/qapps/app/QuickTask".to_string(),
        app: "App".to_string(),
        requires_record: true,
    });
    let link = FakeLink::from_json(&[MAIN_JSON, QUICK_JSON, RECORD_JSON]).unwrap();
    link.answer_shell(with_note);
    link.answer_json(
        "/shellIndicators",
        BTreeMap::new(),
        serde_json::json!({ "indicators": [{ "key": "org", "label": "ACME", "title": "Active organization: Acme",
            "url": "/qapps/app/Org", "icon": "x" }, { "key": "nolabel" }],
            "refreshOn": [{ "topicPrefix": "MarbleActiveOrganization" }] }),
    );
    let snapshot = moqui_tui::snapshot(link.clone(), "/apps/app/Main", 120, 10, moqui_tui::Theme::default());
    let title = snapshot.lines().next().unwrap_or("");
    assert!(title.contains("[ACME]"), "{snapshot}");
    let mut session = Session::start("/apps/app/Main");
    session.run_now(&link);
    let chips: Vec<&str> = session.indicators().iter().map(|chip| chip.label.as_str()).collect();
    assert_eq!(chips, ["ACME"]);
    // no record here: the kind that needs one is not offered
    press(&mut session, &link, Key::Char('+'));
    let Some(Overlay::Menu(menu)) = session.top_overlay() else {
        panic!("{:?}", session.overlays());
    };
    let labels: Vec<&str> = menu.items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, ["New task"]);
    press(&mut session, &link, Key::Escape);
    // a push of another topic does not ask again; one the answer names does
    let asked = |link: &FakeLink| {
        calls(link)
            .iter()
            .filter(|call| matches!(call, LinkCall::Json { url, .. } if url == "/shellIndicators"))
            .count()
    };
    let before = asked(&link);
    let push = |topic: &str| moqui_tui::Push {
        topic: topic.to_string(),
        title: String::new(),
        message: serde_json::Value::Null,
        frame: false,
    };
    link.answer_json("/shellCounts", BTreeMap::new(), serde_json::json!({ "counts": {} }));
    session.on_push(&push("chatRoom:1"));
    session.run_now(&link);
    assert_eq!(asked(&link), before);
    link.answer_json(
        "/shellIndicators",
        BTreeMap::new(),
        serde_json::json!({ "indicators": [{ "key": "org", "label": "BETA", "url": "/qapps/app/Org" }] }),
    );
    session.on_push(&push("MarbleActiveOrganization"));
    session.run_now(&link);
    assert_eq!(asked(&link), before + 1);
    assert_eq!(session.indicators()[0].label, "BETA");
    // a record screen: both kinds, and the one picked is asked with the record
    let mut session = Session::start("/apps/app/Record");
    session.run_now(&link);
    assert_eq!(
        session.screen_record(),
        Some((
            "mantle.order.OrderHeader".to_string(),
            "SO 1".to_string(),
            "Order SO 1".to_string()
        ))
    );
    press(&mut session, &link, Key::Char('+'));
    let Some(Overlay::Menu(menu)) = session.top_overlay() else {
        panic!("{:?}", session.overlays());
    };
    let labels: Vec<&str> = menu.items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, ["New task", "Note"]);
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Enter);
    let fragment = calls(&link)
        .into_iter()
        .filter_map(|call| match call {
            LinkCall::Fragment { url, .. } => Some(url),
            _ => None,
        })
        .next_back();
    assert_eq!(
        fragment.as_deref(),
        Some("/apps/app/QuickTask?recordEntity=mantle.order.OrderHeader&recordId=SO%201&recordTitle=Order%20SO%201")
    );
}

/// Round 2 home: a screen with a record (its `context`) is posted once as one the user opened (`/apps/recentRecord`), its
/// path under the apps root and its parameters without the client's own state; the same record and screen again is not
/// posted, and a screen with no record posts nothing.
#[test]
fn a_record_shown_is_posted_once_as_a_recent_record() {
    let link = FakeLink::from_json(&[MAIN_JSON, RECORD_JSON]).unwrap();
    link.answer_shell(shell());
    link.answer_json(
        "/apps/recentRecord",
        BTreeMap::new(),
        serde_json::json!({ "written": true }),
    );
    let posted = |link: &FakeLink| -> Vec<BTreeMap<String, String>> {
        calls(link)
            .into_iter()
            .filter_map(|call| match call {
                LinkCall::Json {
                    url,
                    method,
                    parameters,
                } if url == "/apps/recentRecord" && method == "post" => Some(parameters),
                _ => None,
            })
            .collect()
    };
    let mut session = Session::start("/apps/app/Main");
    session.run_now(&link);
    assert!(posted(&link).is_empty());
    session.navigate("/apps/app/Record?orderId=SO1&peekId=X", true);
    session.run_now(&link);
    let sent = posted(&link);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(
        sent[0],
        map(&[
            ("recordEntity", "mantle.order.OrderHeader"),
            ("recordId", "SO 1"),
            ("recordTitle", "Order SO 1"),
            ("screenPath", "app/Record"),
            ("screenParameters", r#"{"orderId":"SO1"}"#),
        ])
    );
    session.navigate("/apps/app/Record?orderId=SO1", true);
    session.run_now(&link);
    assert_eq!(posted(&link).len(), 1);
}

/// Round 3: the palette's Recent is the server's recent records (`/apps/recentRecords`, as an app home's recent-records
/// lists them), each to its screen under the apps root with its app's title, asked as the palette opens and not again
/// while the answer is a minute old, an answer shown from the next opening; a record shown goes first at once; an empty
/// answer leaves the screens gone to.
#[test]
fn the_palettes_recent_is_the_servers_records_else_the_screens_gone_to() {
    let link = FakeLink::from_json(&[MAIN_JSON, RECORD_JSON]).unwrap();
    link.answer_shell(shell());
    link.answer_json(
        "/apps/recentRecord",
        BTreeMap::new(),
        serde_json::json!({ "written": true }),
    );
    link.answer_json(
        "/apps/recentRecords",
        BTreeMap::new(),
        serde_json::json!({ "records": [
            { "app": "sales", "recordEntity": "mantle.order.OrderHeader", "recordId": "SO-9", "title": "Order SO-9",
              "path": "Order", "parameters": { "orderId": "SO-9" } },
            { "app": "gone", "recordEntity": "mantle.party.Party", "recordId": "P1", "title": "Acme", "path": "", "parameters": {} }
        ] }),
    );
    let asked = |link: &FakeLink| {
        calls(link)
            .iter()
            .filter(|call| matches!(call, LinkCall::Json { url, .. } if url == "/apps/recentRecords"))
            .count()
    };
    let recent = |session: &Session| -> Vec<(String, String, String)> {
        session
            .palette_rows()
            .into_iter()
            .filter(|row| row.group == "Recent")
            .map(|row| {
                let url = match row.act {
                    MenuAct::Url(url) => url,
                    other => format!("{other:?}"),
                };
                (row.title, row.subtitle, url)
            })
            .collect()
    };
    let mut session = Session::start("/apps/app/Main");
    session.run_now(&link);
    assert_eq!(asked(&link), 0, "asked only as the palette opens");
    session.press(&KeyPress::with_ctrl(Key::Char('k')), &link);
    assert!(
        recent(&session).is_empty(),
        "an answer that comes while the palette is open waits for its next opening"
    );
    press(&mut session, &link, Key::Escape);
    session.press(&KeyPress::with_ctrl(Key::Char('k')), &link);
    assert_eq!(
        recent(&session),
        [
            (
                "Order SO-9".to_string(),
                "Sales".to_string(),
                "/apps/sales/Order?orderId=SO-9".to_string()
            ),
            ("Acme".to_string(), "gone".to_string(), "/apps/gone".to_string()),
        ]
    );
    press(&mut session, &link, Key::Escape);
    assert_eq!(asked(&link), 1, "not asked again while the answer is fresh");
    // a record shown is first at once, before the server lists it, but not on its own screen
    session.navigate("/apps/app/Record?orderId=SO1", true);
    session.run_now(&link);
    session.press(&KeyPress::with_ctrl(Key::Char('k')), &link);
    assert_eq!(recent(&session).len(), 2);
    press(&mut session, &link, Key::Escape);
    session.press(&KeyPress::with_alt(Key::Left), &link);
    assert_eq!(session.path(), "/apps/app/Main");
    session.press(&KeyPress::with_ctrl(Key::Char('k')), &link);
    assert_eq!(
        recent(&session)[0],
        (
            "Order SO 1".to_string(),
            "app".to_string(),
            "/apps/app/Record?orderId=SO1".to_string()
        )
    );
    assert_eq!(recent(&session).len(), 3);
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Escape);

    // none listed (a new sign-in, nothing opened that the user may still see): the screens this session went to
    link.answer_json(
        "/apps/recentRecords",
        BTreeMap::new(),
        serde_json::json!({ "records": [] }),
    );
    let mut session = Session::start("/apps/app/Main");
    session.run_now(&link);
    session.navigate("/apps/app/Record?orderId=SO1", true);
    session.run_now(&link);
    session.press(&KeyPress::with_ctrl(Key::Char('k')), &link);
    press(&mut session, &link, Key::Escape);
    session.press(&KeyPress::with_ctrl(Key::Char('k')), &link);
    assert_eq!(
        recent(&session),
        [(
            "/apps/app/Main".to_string(),
            "/apps/app/Main".to_string(),
            "/apps/app/Main".to_string()
        )]
    );
}

/// A path typed whole over the path prompt's own `/` goes to that path, not `//apps/tools`; and Ctrl+K, whose key line
/// says Go to, offers a typed path as its first row too.
#[test]
fn a_path_typed_over_the_prompts_slash_or_in_the_palette_is_offered_once() {
    let (mut session, link) = chorded(KeyScheme::Modern);
    let first = |session: &Session| {
        session
            .palette_rows()
            .into_iter()
            .next()
            .map(|row| (row.group, row.act))
    };
    press(&mut session, &link, Key::Char('g'));
    press(&mut session, &link, Key::Char('/'));
    for ch in "/apps/tools".chars() {
        press(&mut session, &link, Key::Char(ch));
    }
    assert!(matches!(session.top_overlay(), Some(Overlay::Palette(palette)) if palette.text == "//apps/tools"));
    assert_eq!(
        first(&session),
        Some(("Go to".to_string(), MenuAct::Url("/apps/tools".to_string())))
    );
    press(&mut session, &link, Key::Escape);
    session.press(&KeyPress::with_ctrl(Key::Char('k')), &link);
    for ch in "/apps/tools".chars() {
        press(&mut session, &link, Key::Char(ch));
    }
    assert_eq!(
        first(&session),
        Some(("Go to".to_string(), MenuAct::Url("/apps/tools".to_string())))
    );
    press(&mut session, &link, Key::Escape);
    session.press(&KeyPress::with_ctrl(Key::Char('k')), &link);
    press(&mut session, &link, Key::Char('t'));
    assert!(
        session.palette_rows().iter().all(|row| row.group != "Go to"),
        "a word is a search, not a path"
    );
}
