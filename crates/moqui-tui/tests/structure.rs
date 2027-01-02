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

//! The structure of a screen with state of its own: a tree, a collapsible box, a wizard, a status bar, a button menu,
//! components, the references of html and markdown, a number card and an image. No Revue.

use std::collections::BTreeMap;

use moqui_tui::{
    layout_levels, outline_of, Breakpoints, FakeLink, Key, KeyPress, LinkCall, Overlay, Session, TransitionOutcome,
};

const TREE_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/tree", "title": "Tree" },
  "c": [
    { "t": "tree", "id": "Accounts", "url": "/tree/actions/Accounts", "openPath": "", "parameters": { "orgId": "O1" } },
    { "t": "box", "id": "More", "title": "More", "initial": "closed",
      "c": [ { "t": "field", "id": "F.hidden", "name": "hidden", "title": "Hidden", "w": { "kind": "textLine", "value": "" } } ] },
    { "t": "buttonMenu", "id": "Actions", "text": "Actions",
      "c": [ { "t": "link", "id": "a1", "text": "Approve", "url": "/tree/approve", "kind": "hidden-form-link", "method": "post" },
             { "t": "link", "id": "a2", "text": "Print", "url": "/print" },
             { "t": "dialog", "id": "AddThing", "title": "Add Thing", "button": "New thing of any kind",
               "c": [ { "t": "field", "id": "AddThing.name", "name": "name", "title": "Name", "w": { "kind": "textLine", "value": "" } } ] },
             { "t": "dialog", "id": "Untitled", "title": "Only a title", "c": [] } ] },
    { "t": "statusBar", "id": "Status", "text": "Approved",
      "stages": [ { "statusId": "P", "label": "Placed", "state": "done" }, { "statusId": "A", "label": "Approved", "state": "current" },
                  { "statusId": "S", "label": "Shipped", "state": "todo" } ],
      "c": [ { "t": "link", "id": "Status.S", "text": "Ship", "url": "/tree/setStatus?statusId=S", "method": "post",
               "kind": "hidden-form-link", "btnType": "primary", "confirm": "Ship?" } ] },
    { "t": "html", "id": "Doc", "blocks": [ { "kind": "p", "text": "See the guide[1]." } ],
      "links": [ { "text": "the guide", "url": "https://docs.example/guide" } ] },
    { "t": "markdown", "id": "Md", "text": "Read [this](/apps/wiki/Page)." },
    { "t": "numberCard", "id": "Open", "title": "Open orders", "value": "12", "url": "/orders?status=open" },
    { "t": "image", "id": "Logo", "alt": "Logo", "url": "https://example.com/logo.png" },
    { "t": "component", "id": "Pipeline", "name": "board", "base": "/tree",
      "props": { "source": "boardRows", "groups": "stages", "groupOf": "stage", "move": "moveCard", "moveGroup": "stage" } },
    { "t": "component", "id": "Mystery", "name": "inbox", "props": {} }
  ]
}"#;

const WIZARD_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/wiz/Options", "title": "Options" },
  "c": [
    { "t": "subscreens", "id": "Steps", "kind": "wizard", "finishText": "Finish",
      "items": [ { "title": "Start", "url": "/wiz/Start" }, { "title": "Options", "url": "/wiz/Options", "active": true },
                 { "title": "Confirm", "url": "/wiz/Confirm" } ],
      "c": [ { "t": "form", "id": "Opt", "name": "Opt", "transitionUrl": "/wiz/Options/save",
        "c": [ { "t": "field", "id": "Opt.size", "name": "size", "title": "Size", "w": { "kind": "textLine", "value": "" } } ] } ] },
    { "t": "subscreens", "id": "Trail", "kind": "stack",
      "items": [ { "title": "Orders", "url": "/o" }, { "title": "SO-1", "url": "/o/SO-1", "active": true } ] }
  ]
}"#;

fn press(session: &mut Session, link: &FakeLink, key: Key) -> bool {
    session.press(&KeyPress::plain(key), link)
}

fn focus(session: &mut Session, link: &FakeLink, key: &str) {
    for _ in 0..60 {
        if session.focus_id() == key {
            return;
        }
        press(session, link, Key::Tab);
    }
    panic!("no focus on {key}: {:?}", session.focus_order());
}

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

fn tree_session() -> (Session, FakeLink) {
    let link = FakeLink::from_json(&[TREE_JSON]).unwrap();
    link.answer_json(
        "/tree/actions/Accounts",
        map(&[("orgId", "O1"), ("treeNodeId", "#"), ("treeOpenPath", "")]),
        serde_json::json!([
            { "id": "1000", "text": "Assets", "children": true, "li_attr": { "treeNodeName": "account" } },
            { "id": "2000", "text": "Liabilities", "children": false, "a_attr": { "urlText": "/gl?id=2000" } }
        ]),
    );
    link.answer_json(
        "/tree/actions/Accounts",
        map(&[("orgId", "O1"), ("treeNodeId", "1000"), ("treeNodeName", "account"), ("treeOpenPath", "")]),
        serde_json::json!([{ "id": "1100", "text": "Cash", "children": false, "a_attr": { "urlText": "/gl?id=1100" } }]),
    );
    link.answer_json(
        "/tree/boardRows",
        BTreeMap::new(),
        serde_json::json!({ "stages": [{ "id": "q", "name": "Qualify" }, { "id": "w", "name": "Won" }],
            "rows": [{ "id": "O1", "title": "Acme", "stage": "q" }] }),
    );
    let mut session = Session::start("/tree");
    session.run_now(&link);
    (session, link)
}

#[test]
fn a_tree_loads_its_roots_opens_a_node_by_its_children_and_follows_a_leaf() {
    let (mut session, link) = tree_session();
    let rows = |session: &Session| -> Vec<String> {
        session
            .tree("Accounts")
            .map(|tree| {
                tree.rows()
                    .into_iter()
                    .map(|row| format!("{}{}", "  ".repeat(row.depth), row.text))
                    .collect()
            })
            .unwrap_or_default()
    };
    assert_eq!(rows(&session), ["Assets", "Liabilities"]);
    focus(&mut session, &link, "Accounts");
    press(&mut session, &link, Key::Right);
    assert_eq!(rows(&session), ["Assets", "  Cash", "Liabilities"]);
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Left);
    assert_eq!(
        session.tree("Accounts").unwrap().at,
        0,
        "Left on a leaf goes to its parent"
    );
    press(&mut session, &link, Key::Left);
    assert_eq!(rows(&session), ["Assets", "Liabilities"]);
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Enter);
    assert!(link
        .calls()
        .iter()
        .any(|call| matches!(call, LinkCall::Level { path, parameters } if path == "/gl" && parameters.get("id").map(String::as_str) == Some("2000"))));
}

/// A tree link through a transition that changes data (the server marks it `loadMethod` post, as the data document field
/// tree's createFieldDynamic, SEC-RTE-08) is posted with its parameters, never got: a GET of it is refused.
#[test]
fn a_tree_link_that_changes_data_is_posted_with_its_parameters() {
    let link = FakeLink::from_json(&[TREE_JSON]).unwrap();
    link.answer_json(
        "/tree/actions/Accounts",
        map(&[("orgId", "O1"), ("treeNodeId", "#"), ("treeOpenPath", "")]),
        serde_json::json!([
            { "id": "3000", "text": "Add field", "children": false,
              "a_attr": { "urlText": "/tree/createFieldDynamic?fieldPath=partyId", "loadMethod": "post", "loadId": "Fields" } }
        ]),
    );
    let mut session = Session::start("/tree");
    session.run_now(&link);
    focus(&mut session, &link, "Accounts");
    press(&mut session, &link, Key::Enter);
    let calls = link.calls();
    assert!(
        calls.iter().any(|call| matches!(call, LinkCall::Transition { url, method, fields }
            if url == "/tree/createFieldDynamic" && method == "post" && fields.get("fieldPath").map(String::as_str) == Some("partyId"))),
        "{calls:?}"
    );
    assert!(!calls
        .iter()
        .any(|call| matches!(call, LinkCall::Level { path, .. } if path == "/tree/createFieldDynamic")));
}

/// Home and End go to a tree's first and last rows; a search finds a tree's row (made its current row) and a button
/// menu by one of its items.
#[test]
fn a_tree_has_home_and_end_and_a_search_finds_its_rows_and_a_menus_items() {
    let (mut session, link) = tree_session();
    focus(&mut session, &link, "Accounts");
    press(&mut session, &link, Key::Right);
    press(&mut session, &link, Key::End);
    assert_eq!(session.tree("Accounts").unwrap().at, 2);
    press(&mut session, &link, Key::Home);
    assert_eq!(session.tree("Accounts").unwrap().at, 0);
    let search = |session: &mut Session, text: &str| {
        session.open_text_search();
        for ch in text.chars() {
            press(session, &link, Key::Char(ch));
        }
        press(session, &link, Key::Enter);
    };
    focus(&mut session, &link, "More");
    search(&mut session, "cash");
    assert_eq!(session.focus_id(), "Accounts", "{}", session.message());
    assert_eq!(session.tree("Accounts").unwrap().at, 1);
    search(&mut session, "print");
    assert_eq!(session.focus_id(), "Actions", "{}", session.message());
}

#[test]
fn a_closed_box_keeps_its_fields_out_of_the_focus_until_enter_opens_it() {
    let (mut session, link) = tree_session();
    assert!(!session.focus_order().iter().any(|item| item.key == "F.hidden"));
    let outline = outline_of(&layout_levels(
        session.nav().models(),
        100,
        &Breakpoints::default(),
        &session,
    ));
    assert!(outline.contains("box More w=100 closed"), "{outline}");
    focus(&mut session, &link, "More");
    press(&mut session, &link, Key::Enter);
    assert!(session.focus_order().iter().any(|item| item.key == "F.hidden"));
    assert!(!session.is_collapsed("More"));
    // the screen gone to again shows the box as the user left it (MR-Upgrade §5.4), for the session
    let path = session.path().to_string();
    session.navigate(&path, true);
    session.run_now(&link);
    assert!(!session.is_collapsed("More"), "remembered open");
    focus(&mut session, &link, "More");
    press(&mut session, &link, Key::Enter);
    session.navigate(&path, true);
    session.run_now(&link);
    assert!(session.is_collapsed("More"), "remembered closed");
}

#[test]
fn a_button_menu_opens_its_items_and_one_posts() {
    let (mut session, link) = tree_session();
    focus(&mut session, &link, "Actions");
    press(&mut session, &link, Key::Enter);
    let Some(Overlay::Menu(menu)) = session.top_overlay() else {
        panic!("{:?}", session.overlays());
    };
    let labels: Vec<&str> = menu.items.iter().map(|item| item.label.as_str()).collect();
    // a dialog's item is its button text, else its title
    assert_eq!(labels, ["Approve", "Print", "New thing of any kind", "Only a title"]);
    press(&mut session, &link, Key::Enter);
    assert!(link
        .calls()
        .iter()
        .any(|call| matches!(call, LinkCall::Transition { url, .. } if url == "/tree/approve")));
}

#[test]
fn a_dialog_among_a_button_menus_items_opens_from_the_menu_and_is_no_stop_of_its_own() {
    let (mut session, link) = tree_session();
    assert!(
        !session.focus_order().iter().any(|item| item.key == "AddThing"),
        "{:?}",
        session.focus_order()
    );
    focus(&mut session, &link, "Actions");
    press(&mut session, &link, Key::Enter);
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Enter);
    assert!(
        matches!(session.top_overlay(), Some(Overlay::Dialog(id)) if id == "AddThing"),
        "{:?}",
        session.overlays()
    );
    assert_eq!(session.focus_id(), "AddThing.name");
}

/// A `row-selection` action posts the rows selected in the list. In a board, tree or lanes of it none can be selected, so its
/// actions are there only with the list, as in the browser.
#[test]
fn the_actions_of_selected_rows_show_with_the_list_and_not_with_a_view_of_it() {
    let json = r#"{ "v": 1, "screen": { "path": "/rows", "title": "Rows" }, "c": [
      { "t": "formList", "id": "Rows", "name": "Rows", "columns": [{ "title": "Name" }],
        "rowSelection": { "idField": "id", "parameter": "ids", "listMode": "true" },
        "rows": [{ "id": "0", "key": "R1", "cells": ["One"] }],
        "views": { "formId": "Rows", "chosen": "lanes", "kinds": ["list", "lanes"], "lanes": { "items": [], "lanes": [] } } },
      { "t": "form", "id": "Cut", "name": "Cut", "transitionUrl": "/cut", "list": "Rows",
        "c": [ { "t": "field", "id": "Cut.go", "name": "go", "title": "Cut", "w": { "kind": "submit", "text": "Cut" } } ] },
      { "t": "dialog", "id": "CopyTo", "title": "Copy to", "button": "Copy to", "list": "Rows", "c": [] },
      { "t": "link", "id": "after", "text": "After", "url": "/after" } ] }"#;
    let link = FakeLink::from_json(&[json]).unwrap();
    let mut session = Session::start("/rows");
    session.run_now(&link);
    let keys = |session: &Session| -> Vec<String> {
        let order = session.focus_order().iter();
        order.map(|item| item.key.clone()).collect()
    };
    assert_eq!(keys(&session), ["Rows~lanes", "after"]);
    focus(&mut session, &link, "Rows~lanes");
    press(&mut session, &link, Key::Char('v'));
    assert_eq!(keys(&session), ["Rows", "Cut.go", "CopyTo", "after"]);
    press(&mut session, &link, Key::Char('v'));
    assert_eq!(keys(&session), ["Rows~lanes", "after"]);
    press(&mut session, &link, Key::F(5));
    assert_eq!(keys(&session), ["Rows~lanes", "after"]);
    focus(&mut session, &link, "Rows~lanes");
    press(&mut session, &link, Key::Char('v'));
    assert_eq!(keys(&session), ["Rows", "Cut.go", "CopyTo", "after"]);
}

#[test]
fn a_status_bar_shows_its_stages_and_its_transitions_ask_first() {
    let (mut session, link) = tree_session();
    let outline = outline_of(&layout_levels(
        session.nav().models(),
        100,
        &Breakpoints::default(),
        &session,
    ));
    assert!(
        outline.contains("status Approved Placed:done Approved:current Shipped:todo"),
        "{outline}"
    );
    assert!(outline.contains("inline Status.S"), "{outline}");
    focus(&mut session, &link, "Status.S");
    press(&mut session, &link, Key::Enter);
    assert!(matches!(session.top_overlay(), Some(Overlay::Confirm(_))));
    press(&mut session, &link, Key::Char('y'));
    assert!(link.calls().iter().any(|call| matches!(
        call,
        LinkCall::Transition { url, fields, .. } if url == "/tree/setStatus" && fields.get("statusId").map(String::as_str) == Some("S")
    )));
}

#[test]
fn references_of_html_and_markdown_a_card_and_an_image_are_links() {
    let (mut session, link) = tree_session();
    let keys: Vec<&str> = session.focus_order().iter().map(|item| item.key.as_str()).collect();
    for key in ["Doc#ref1", "Md#ref1", "Open", "Logo"] {
        assert!(keys.contains(&key), "{key} in {keys:?}");
    }
    focus(&mut session, &link, "Md#ref1");
    press(&mut session, &link, Key::Enter);
    assert!(link
        .calls()
        .iter()
        .any(|call| matches!(call, LinkCall::Level { path, .. } if path == "/apps/wiki/Page")));
    let (mut session, link) = tree_session();
    focus(&mut session, &link, "Logo");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.take_open().as_deref(), Some("https://example.com/logo.png"));
}

#[test]
fn a_component_gets_its_data_from_its_screen_and_posts_a_move() {
    let (mut session, link) = tree_session();
    assert!(link.calls().iter().any(|call| matches!(
        call,
        LinkCall::Json { url, .. } if url == "/tree/boardRows"
    )));
    let lines = session.component_state("Pipeline").and_then(|state| state.data.clone());
    assert!(lines.is_some());
    let outline = outline_of(&layout_levels(
        session.nav().models(),
        100,
        &Breakpoints::default(),
        &session,
    ));
    assert!(outline.contains("line Qualify · 1"), "{outline}");
    assert!(outline.contains("placeholder The inbox component"), "{outline}");
    focus(&mut session, &link, "Pipeline");
    press(&mut session, &link, Key::Char('m'));
    press(&mut session, &link, Key::Right);
    press(&mut session, &link, Key::Enter);
    assert!(link.calls().iter().any(|call| matches!(
        call,
        LinkCall::Transition { url, fields, .. } if url == "/tree/moveCard" && fields == &map(&[("id", "O1"), ("stage", "w")])
    )));
}

#[test]
fn a_wizard_saves_its_step_before_next_and_a_stack_shows_its_trail() {
    let link = FakeLink::from_json(&[WIZARD_JSON]).unwrap();
    let mut session = Session::start("/wiz/Options");
    session.run_now(&link);
    let outline = outline_of(&layout_levels(
        session.nav().models(),
        100,
        &Breakpoints::default(),
        &session,
    ));
    assert!(
        outline.contains("status Step 2 of 3 · Options Start:done Options:current Confirm:todo"),
        "{outline}"
    );
    assert!(outline.contains("inline Steps#back Steps#next"), "{outline}");
    assert!(outline.contains("text Orders ▸ SO-1"), "{outline}");
    focus(&mut session, &link, "Opt.size");
    press(&mut session, &link, Key::Char('L'));
    // PgDn on a wizard with no list is Next: the step's form is saved, then the next step follows.
    press(&mut session, &link, Key::PageDown);
    let calls = link.calls();
    let saved = calls
        .iter()
        .position(|call| matches!(call, LinkCall::Transition { url, .. } if url == "/wiz/Options/save"));
    let next = calls
        .iter()
        .position(|call| matches!(call, LinkCall::Level { path, .. } if path == "/wiz/Confirm"));
    assert!(saved.is_some() && next.is_some() && saved < next, "{calls:?}");
}

/// Next on a step whose form nothing changed still posts the form, so the step's validation runs (Hire employee's
/// employer), and the next step follows the answer; a refused post stays on the step.
#[test]
fn a_wizard_posts_an_unchanged_step_before_next() {
    let link = FakeLink::from_json(&[WIZARD_JSON]).unwrap();
    let mut session = Session::start("/wiz/Options");
    session.run_now(&link);
    press(&mut session, &link, Key::PageDown);
    let calls = link.calls();
    let saved = calls
        .iter()
        .position(|call| matches!(call, LinkCall::Transition { url, .. } if url == "/wiz/Options/save"));
    let next = calls
        .iter()
        .position(|call| matches!(call, LinkCall::Level { path, .. } if path == "/wiz/Confirm"));
    assert!(saved.is_some() && next.is_some() && saved < next, "{calls:?}");

    let link = FakeLink::from_json(&[WIZARD_JSON]).unwrap();
    link.answer_transition(
        "/wiz/Options/save",
        moqui_tui::TransitionOutcome::invalid(vec![moqui_tui::ValidationError {
            form: "Opt".to_string(),
            field: "size".to_string(),
            message: "Choose a size".to_string(),
        }]),
    );
    let mut session = Session::start("/wiz/Options");
    session.run_now(&link);
    press(&mut session, &link, Key::PageDown);
    assert!(
        !link
            .calls()
            .iter()
            .any(|call| matches!(call, LinkCall::Level { path, .. } if path == "/wiz/Confirm")),
        "{:?}",
        link.calls()
    );
    assert_eq!(session.mark("Opt.size"), Some("Choose a size"));
}

/// A Markdown text area: Alt+B, Alt+I and Alt+K wrap the word at the cursor in its source, which stays the value.
#[test]
fn alt_keys_wrap_a_word_of_markdown_source() {
    let json = r#"{ "v": 1, "screen": { "path": "/md", "title": "Md" }, "c": [
        { "t": "form", "id": "Note", "name": "Note", "transitionUrl": "/md/save", "c": [
          { "t": "field", "id": "Note.body", "name": "body", "title": "Body",
            "w": { "kind": "textArea", "value": "make it bold", "rows": 4, "editorType": "md" } } ] } ] }"#;
    let link = FakeLink::from_json(&[json]).unwrap();
    let mut session = Session::start("/md");
    session.run_now(&link);
    focus(&mut session, &link, "Note.body");
    assert!(session.markdown_field("Note.body"));
    for _ in 0..12 {
        press(&mut session, &link, Key::Right);
    }
    session.press(&KeyPress::with_alt(Key::Char('b')), &link);
    assert_eq!(session.buffer("Note.body"), "make it **bold**");
    session.press(&KeyPress::plain(Key::Char(' ')), &link);
    session.press(&KeyPress::with_alt(Key::Char('k')), &link);
    assert_eq!(session.buffer("Note.body"), "make it **bold** []()");
}

#[test]
fn report_tail_timer_pauses_does_not_block_settle_and_exports_real_bytes() {
    use moqui_tui::Timer;
    let json = r#"{"v":1,"screen":{"path":"/monitor","title":"Monitor"},"c":[
        {"t":"component","id":"Tail","name":"log-tail","props":{"source":"/monitor/tail"}},
        {"t":"component","id":"Dashboard","name":"report-dashboard","props":{"dashboard":{"definitionId":"test-dashboard","variableValues":{},"absoluteTime":{"from":"2026-01-01T00:00:00Z","thru":"2026-01-02T00:00:00Z"},"panels":{"first":{"title":"First"}}},"frames":{}}}] }"#;
    let link = FakeLink::from_json(&[json]).unwrap();
    link.answer_json(
        "/monitor/tail",
        BTreeMap::new(),
        serde_json::json!({"hits":[{"documentId":"otel_logs","id":"first"}],"nextCursor":{"id":1}}),
    );
    link.answer_json(
        "/monitor/tail",
        map(&[("cursor", "{\"id\":1}")]),
        serde_json::json!({"hits":[{"documentId":"otel_logs","id":"second"}],"nextCursor":{"id":2}}),
    );
    link.answer_json(
        "/monitor/tail",
        map(&[("cursor", "{\"id\":2}")]),
        serde_json::json!({"hits":[{"documentId":"otel_logs","id":"third"}],"nextCursor":{"id":3}}),
    );
    link.answer_json("/apps/dashboards/Dashboard/exportPanel",map(&[("definitionId","test-dashboard"),("panelId","first"),("renderMode","xlsx"),("from","2026-01-01T00:00:00Z"),("thru","2026-01-02T00:00:00Z"),("variables","{}")]),serde_json::json!({"filename":"first.xlsx","contentType":"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet","contentBase64":"UEsDBA=="}));
    let mut session = Session::start("/monitor");
    session.run_now(&link);
    focus(&mut session, &link, "Tail");
    press(&mut session, &link, Key::Char('p'));
    let deadline = session
        .timer(&Timer::Component("Tail".into()))
        .expect("opt-in tail timer");
    assert!(
        !session.fire_waits(),
        "agent settling never consumes continuous tail timers"
    );
    session.on_time(deadline);
    session.run_now(&link);
    assert_eq!(
        session.component_state("Tail").unwrap().data.as_ref().unwrap()["hits"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    press(&mut session, &link, Key::Char('p'));
    assert!(session.timer(&Timer::Component("Tail".into())).is_none());
    focus(&mut session, &link, "Dashboard");
    press(&mut session, &link, Key::Char('x'));
    let downloads = session.take_downloads();
    assert_eq!(downloads.len(), 1);
    assert_eq!(downloads[0].bytes, vec![80, 75, 3, 4]);
    assert_eq!(downloads[0].file_name, "first.xlsx");
}

#[test]
fn report_structured_editors_update_normal_form_buffers_without_posting() {
    let screen = r#"{"v":1,"screen":{"path":"/editor","title":"Editor"},"c":[{"t":"form","id":"EditDefinition","name":"EditDefinition","transitionUrl":"/editor/save","c":[{"t":"field","id":"EditDefinition.definitionJson","name":"definitionJson","w":{"kind":"textArea","value":"{}"}},{"t":"component","id":"Editor","name":"report-definition-editor","props":{"form":"EditDefinition","field":"definitionJson","kind":"dashboard","value":{}}}]}]}"#;
    let link = FakeLink::from_json(&[screen]).unwrap();
    let mut session = Session::start("/editor");
    session.run_now(&link);
    focus(&mut session, &link, "Editor");
    press(&mut session, &link, Key::Char('a'));
    press(&mut session, &link, Key::Enter);
    let body: serde_json::Value = serde_json::from_str(session.buffer("EditDefinition.definitionJson")).unwrap();
    assert!(body.get("layout").is_some());
    assert!(session.form_dirty("EditDefinition"));
    assert!(
        session.take_requests().is_empty(),
        "authoring changes buffers, not persistent data"
    );
    session.set_buffer(
        "EditDefinition.definitionJson",
        r#"{"custom":"manual edit","panels":{}}"#.into(),
    );
    press(&mut session, &link, Key::Char('a'));
    press(&mut session, &link, Key::Enter);
    let body: serde_json::Value = serde_json::from_str(session.buffer("EditDefinition.definitionJson")).unwrap();
    assert_eq!(
        body["custom"], "manual edit",
        "returning to structured controls preserves manual JSON edits"
    );
    assert!(body.get("layout").is_some());
}

#[test]
fn report_playlist_timer_loads_next_authorized_dashboard_and_pauses() {
    use moqui_tui::Timer;
    let screen = r#"{"v":1,"screen":{"path":"/playlist","title":"Playlist"},"c":[{"t":"component","id":"Playlist","name":"report-playlist","props":{"source":"data","definitionId":"list","from":"now-1h","thru":"now","seconds":5,"items":[{"title":"One"},{"title":"Two"}]}}]}"#;
    let link = FakeLink::from_json(&[screen]).unwrap();
    for (index, title) in [("0", "First dashboard"), ("1", "Second dashboard")] {
        link.answer_json(
            "/playlist/data",
            map(&[
                ("definitionId", "list"),
                ("from", "now-1h"),
                ("thru", "now"),
                ("index", index),
            ]),
            serde_json::json!({"dashboard":{"definitionId":index,"panels":{"p":{"title":title}}},"frames":{}}),
        );
    }
    let mut session = Session::start("/playlist");
    session.run_now(&link);
    focus(&mut session, &link, "Playlist");
    let deadline = session
        .timer(&Timer::Component("Playlist".into()))
        .expect("playlist deadline");
    assert!(!session.fire_waits(), "settling never advances scheduled playlists");
    session.on_time(deadline);
    session.run_now(&link);
    assert_eq!(
        session.component_state("Playlist").unwrap().data.as_ref().unwrap()["dashboard"]["definitionId"],
        "1"
    );
    press(&mut session, &link, Key::Char('p'));
    assert!(session.timer(&Timer::Component("Playlist".into())).is_none());
}

#[test]
fn a_card_opens_a_relative_url_under_its_screen() {
    let board = r#"{ "v": 1, "screen": { "path": "/apps/M/ShopFloor/Station", "title": "Station" }, "c": [
        { "t": "component", "id": "Queue", "name": "board", "base": "/apps/M/ShopFloor/Station",
          "props": { "source": "queueRows", "groups": "stages", "groupOf": "stage",
                     "open": "../OperationExecution?operationWorkEffortId={id}" } } ] }"#;
    let link = FakeLink::from_json(&[board]).unwrap();
    link.answer_json(
        "/apps/M/ShopFloor/Station/queueRows",
        BTreeMap::new(),
        serde_json::json!({ "stages": [{ "id": "q", "name": "Queued" }], "rows": [{ "id": "OP1", "title": "Cut", "stage": "q" }] }),
    );
    let mut session = Session::start("/apps/M/ShopFloor/Station");
    session.run_now(&link);
    focus(&mut session, &link, "Queue");
    press(&mut session, &link, Key::Enter);
    assert!(
        link.calls()
            .iter()
            .any(|call| matches!(call, LinkCall::Level { path, parameters }
            if path == "/apps/M/ShopFloor/OperationExecution"
                && parameters.get("operationWorkEffortId").map(String::as_str) == Some("OP1"))),
        "{:?}",
        link.calls()
    );
}

/// A disabled step (`disable-when`) is left out of a wizard, as qvt's `m-subscreens-wizard` does: the bar counts the
/// others, and Next from the step before it goes to the step after it, never to a step that is not a link.
#[test]
fn a_wizard_leaves_a_disabled_step_out() {
    let json = r#"{ "v": 1, "screen": { "path": "/wiz/Start", "title": "Start" }, "c": [
        { "t": "subscreens", "id": "Steps", "kind": "wizard",
          "items": [ { "title": "Start", "url": "/wiz/Start", "active": true },
                     { "title": "Locked", "url": "/wiz/Locked", "disabled": true },
                     { "title": "Confirm", "url": "/wiz/Confirm" } ], "c": [] } ] }"#;
    let link = FakeLink::from_json(&[json]).unwrap();
    let mut session = Session::start("/wiz/Start");
    session.run_now(&link);
    let outline = outline_of(&layout_levels(
        session.nav().models(),
        100,
        &Breakpoints::default(),
        &session,
    ));
    assert!(
        outline.contains("status Step 1 of 2 · Start Start:current Confirm:todo"),
        "{outline}"
    );
    press(&mut session, &link, Key::PageDown);
    let calls = link.calls();
    assert!(
        calls
            .iter()
            .any(|call| matches!(call, LinkCall::Level { path, .. } if path == "/wiz/Confirm")),
        "{calls:?}"
    );
    assert!(
        !calls
            .iter()
            .any(|call| matches!(call, LinkCall::Level { path, .. } if path.is_empty() || path == "/wiz/Locked")),
        "{calls:?}"
    );
}

/// A component that loads what fits on screen is sized by the terminal, posts with an answer back to it, and takes a
/// paste: a CalcGrid sheet's reads, edits and pasted rows.
#[test]
fn a_sheet_component_reads_what_fits_posts_its_edits_and_takes_a_paste() {
    let screen = r#"{"v":1,"screen":{"path":"/sheet","title":"Sheet"},"c":[{"t":"component","id":"Sheet","name":"calcgrid","base":"/sheet",
        "props":{"editable":true,"room":{"roomId":"r1","seq":0,"sheets":[{"index":0,"name":"Notes","rows":1,"columns":1,"widths":[90]}]}}}]}"#;
    let link = FakeLink::from_json(&[screen]).unwrap();
    let mut session = Session::start("/sheet");
    session.resize(100, 40);
    session.run_now(&link);
    // the rows asked for follow the terminal's: 40 less the frame and the sheet's own lines
    let cells = link.calls().into_iter().find_map(|call| match call {
        LinkCall::Json {
            url,
            method,
            parameters,
        } if url == "/sheet/calcCells" => Some((method, parameters)),
        _ => None,
    });
    let (method, parameters) = cells.expect("the cells are read");
    assert_eq!(method, "get");
    assert_eq!(parameters["height"], "28");
    assert_eq!(session.component_state("Sheet").unwrap().rows, 40);
    focus(&mut session, &link, "Sheet");
    press(&mut session, &link, Key::Char('='));
    press(&mut session, &link, Key::Char('1'));
    press(&mut session, &link, Key::Enter);
    let posted = |link: &FakeLink, what: &str| {
        link.calls().iter().any(|call| matches!(
            call,
            LinkCall::Json { url, method, parameters } if url == "/sheet/calcEdit" && method == "post" && parameters["opsJson"].contains(what)
        ))
    };
    assert!(posted(&link, r#""value":"=1""#), "{:?}", link.calls());
    session.paste("a\tb");
    session.run_now(&link);
    assert!(posted(&link, r#""rows":[["a","b"]]"#), "{:?}", link.calls());
}

/// A form-bound code editor: its edits set the form's field, a check follows the typing, Ctrl+C copies, and Ctrl+S
/// submits the form with the text while the editor has the focus.
#[test]
fn a_code_editor_sets_its_form_field_checks_after_typing_and_submits_with_ctrl_s() {
    use moqui_tui::Timer;
    let screen = r#"{"v":1,"screen":{"path":"/edit","title":"Edit"},"c":[{"t":"form","id":"EditFile","name":"EditFile","transitionUrl":"/edit/save","c":[
        {"t":"field","id":"EditFile.body","name":"body","w":{"kind":"hidden","value":"<a/>"}},
        {"t":"component","id":"Editor","name":"code","base":"/edit","props":{"text":"<a/>","language":"xml","form":"EditFile","field":"body",
            "check":"check","parameters":{"path":"a.xml"}}}]}]}"#;
    let link = FakeLink::from_json(&[screen]).unwrap();
    link.answer_json(
        "/edit/check",
        map(&[("language", "xml"), ("path", "a.xml"), ("text", "<a/>b")]),
        serde_json::json!({"problems": [{"line": 1, "column": 5, "severity": "error", "message": "text after the root"}]}),
    );
    let mut session = Session::start("/edit");
    session.run_now(&link);
    focus(&mut session, &link, "Editor");
    press(&mut session, &link, Key::End);
    press(&mut session, &link, Key::Char('b'));
    assert_eq!(session.buffer("EditFile.body"), "<a/>b");
    assert!(session.form_dirty("EditFile"));
    let deadline = session
        .timer(&Timer::Component("Editor".into()))
        .expect("a check once the typing stops");
    session.on_time(deadline);
    session.run_now(&link);
    let lines = session.component_state("Editor").unwrap().local["checked"].clone();
    assert_eq!(lines[0]["message"], "text after the root", "{:?}", link.calls());
    assert!(session.timer(&Timer::Component("Editor".into())).is_none());
    session.press(&KeyPress::with_ctrl(Key::Char('c')), &link);
    assert_eq!(session.take_copy().as_deref(), Some("<a/>b\n"));
    session.press(&KeyPress::with_ctrl(Key::Char('s')), &link);
    let saved = link.calls().into_iter().find_map(|call| match call {
        LinkCall::Transition { url, fields, .. } if url == "/edit/save" => Some(fields),
        _ => None,
    });
    assert_eq!(saved.expect("the form is submitted")["body"], "<a/>b");
}

/// A form-bound code editor over a text that another user saved meanwhile: the reload asks, and the editor shows what its
/// field holds, the user's own while it is kept and the other's once it is taken.
#[test]
fn a_code_editor_shows_what_its_field_holds_after_a_reload_brings_another_text() {
    let screen = |text: &str| {
        let json = r#"{"v":1,"screen":{"path":"/edit","title":"Edit"},"c":[{"t":"form","id":"EditFile","name":"EditFile","transitionUrl":"/edit/save","c":[
            {"t":"field","id":"EditFile.body","name":"body","w":{"kind":"hidden","value":"TEXT"}},
            {"t":"component","id":"Editor","name":"code","base":"/edit","props":{"text":"TEXT","form":"EditFile","field":"body"}}]}]}"#;
        FakeLink::from_json(&[&json.replace("TEXT", text)]).unwrap()
    };
    for (answer, shown) in [("Keep mine", "mine one"), ("Take theirs", "one theirs")] {
        let (link, theirs) = (screen("one"), screen("one theirs"));
        let mut session = Session::start("/edit");
        session.run_now(&link);
        focus(&mut session, &link, "Editor");
        for typed in "mine ".chars() {
            press(&mut session, &link, Key::Char(typed));
        }
        let text = |session: &Session| session.component_state("Editor").unwrap().local["text"].clone();
        press(&mut session, &theirs, Key::F(5));
        assert_eq!(text(&session), "mine one");
        if answer == "Take theirs" {
            press(&mut session, &theirs, Key::Right);
        }
        press(&mut session, &theirs, Key::Enter);
        assert_eq!(session.buffer("EditFile.body"), shown);
        // the next key goes on from it
        focus(&mut session, &theirs, "Editor");
        press(&mut session, &theirs, Key::End);
        press(&mut session, &theirs, Key::Char('!'));
        assert_eq!(text(&session), format!("{shown}!"));
        assert_eq!(session.buffer("EditFile.body"), format!("{shown}!"));
    }
}

const EDIT: &str = "/apps/app/files/edit";

/// A screen under a parent, with a form-bound code editor over `text`, in its own level or in the container `Tui`, whose
/// body is then another level.
fn editor_link(contained: bool, text: &str) -> FakeLink {
    let form = r#"{"t":"form","id":"EditFile","name":"EditFile","transitionUrl":"/edit/save","c":[
        {"t":"field","id":"EditFile.body","name":"body","w":{"kind":"hidden","value":"TEXT"}},
        {"t":"component","id":"Editor","name":"code","base":"/edit","props":{"text":"TEXT","form":"EditFile","field":"body"}}]}"#;
    let form = form.replace("TEXT", text);
    let level = |path: &str, nodes: &str| {
        let list = serde_json::json!(path.split('/').skip(1).collect::<Vec<_>>());
        format!(r#"{{"v":1,"screen":{{"path":"{path}","pathList":{list},"title":"Edit"}},"c":[{nodes}]}}"#)
    };
    let part = r#"{"t":"dynamicContainer","id":"Tui","url":"/part"}"#;
    let levels = if contained {
        [level(EDIT, part), level("/part", &form)]
    } else {
        [level(EDIT, &form), level("/part", "")]
    };
    let link = FakeLink::from_json(&[&levels[0], &levels[1], &level("/apps/app/files", "")]).unwrap();
    let mut saved = TransitionOutcome::saved("Saved");
    saved.screen_url = EDIT.to_string();
    link.answer_transition("/edit/save", saved);
    link
}

/// The editor of a text just saved goes on where it was, whether the screen brings it or a container of it, also after F5;
/// and it shows the text that came where that is not the one it sent.
#[test]
fn a_code_editor_keeps_its_place_over_a_save_and_a_reload() {
    for contained in [false, true] {
        let (before, after) = (editor_link(contained, r"a\nb\nc"), editor_link(contained, r"a\nb\nxc"));
        let id = |id: &str| if contained { format!("Tui/{id}") } else { id.to_string() };
        let editor = id("Editor");
        let mut session = Session::start(EDIT);
        session.run_now(&before);
        focus(&mut session, &before, &editor);
        press(&mut session, &before, Key::Down);
        press(&mut session, &before, Key::Down);
        press(&mut session, &before, Key::Char('x'));
        session.press(&KeyPress::with_ctrl(Key::Char('s')), &after);
        assert_eq!(session.message(), "Saved", "contained {contained}");
        let kept = |session: &Session, name: &str| session.component_state(&editor).unwrap().local[name].clone();
        assert_eq!(
            (session.focus_id(), kept(&session, "cursor")),
            (editor.as_str(), 5.into())
        );
        press(&mut session, &after, Key::F(5));
        press(&mut session, &after, Key::Char('y'));
        assert_eq!(kept(&session, "text"), "a\nb\nxyc", "contained {contained}");
        // the edits before the save are undone as well
        for _ in 0..2 {
            session.press(&KeyPress::with_ctrl(Key::Char('z')), &after);
        }
        assert_eq!(kept(&session, "text"), "a\nb\nc", "contained {contained}");
        assert_eq!(session.buffer(&id("EditFile.body")), "a\nb\nc");
        // a save that did not take, whose answer has the text as it was: the editor has no other than its field
        session.press(&KeyPress::with_ctrl(Key::Char('s')), &after);
        press(&mut session, &after, Key::Char('z'));
        assert_eq!(kept(&session, "text"), "za\nb\nxc", "contained {contained}");
        assert_eq!(session.buffer(&id("EditFile.body")), "za\nb\nxc");
        // saved, and the screen does not come: the editor and its field have one text
        let down = FakeLink::from_json(&[]).unwrap();
        session.press(&KeyPress::with_ctrl(Key::Char('s')), &down);
        assert_eq!(session.buffer(&id("EditFile.body")), "a\nb\nxc");
        press(&mut session, &down, Key::Down);
        assert_eq!(kept(&session, "text"), "a\nb\nxc", "contained {contained}");
    }
}

/// A text typed in a code editor stays on screen when its container comes again with no form for it: the file is gone, or may
/// not be edited any more. It can still be saved.
#[test]
fn a_text_typed_in_a_code_editor_stays_when_its_container_comes_without_the_form() {
    let link = editor_link(true, "one");
    let gone = FakeLink::from_json(&[
        r#"{"v":1,"screen":{"path":"/apps/app/files/edit","title":"Edit"},"c":[{"t":"dynamicContainer","id":"Tui","url":"/part"}]}"#,
        r#"{"v":1,"screen":{"path":"/part"},"c":[{"t":"text","id":"Note","text":"This file is not there"}]}"#,
    ])
    .unwrap();
    let mut session = Session::start(EDIT);
    session.run_now(&link);
    focus(&mut session, &link, "Tui/Editor");
    press(&mut session, &link, Key::Char('x'));
    press(&mut session, &gone, Key::F(5));
    assert!(
        session.message().starts_with("What you typed has no place"),
        "{}",
        session.message()
    );
    assert_eq!(session.component_state("Tui/Editor").unwrap().local["text"], "xone");
    session.press(&KeyPress::with_ctrl(Key::Char('s')), &gone);
    let saved = gone.calls().into_iter().find_map(|call| match call {
        LinkCall::Transition { fields, .. } => Some(fields["body"].clone()),
        _ => None,
    });
    assert_eq!(saved.as_deref(), Some("xone"));
    // saved, there is nothing to keep: what the server shows takes its place
    assert!(!session.index().components.contains_key("Tui/Editor"));
}

/// CG3.4: while the loop sends frames, each sheet joins its room's topic, a frame pushed on a topic goes to the sheet
/// that joined it and not to another, and reads no counter; a notification is not taken for a frame however it is
/// named; a sheet's place goes out as a `select`; a room that cannot follow is left.
#[test]
fn a_rooms_frames_go_to_the_sheet_that_joined_its_topic_and_no_other() {
    use moqui_tui::Push;
    use serde_json::json;
    let room = |id: &str| {
        format!(
            r#"{{"editable":true,"room":{{"roomId":"{id}","shared":true,"seq":1,"sheets":[{{"index":0,"name":"Notes","rows":1,"columns":1,"widths":[90]}}]}}}}"#
        )
    };
    let screen = format!(
        r#"{{"v":1,"screen":{{"path":"/sheets","title":"Sheets"}},"c":[{{"t":"component","id":"West","name":"calcgrid","base":"/sheets","props":{}}},
        {{"t":"component","id":"East","name":"calcgrid","base":"/sheets","props":{}}}]}}"#,
        room("r-west"),
        room("r-east")
    );
    let link = FakeLink::from_json(&[&screen]).unwrap();
    link.answer_json(
        "/sheets/calcCells",
        BTreeMap::new(),
        json!({"row": 1, "column": 1, "width": 40, "height": 28, "seq": 1, "texts": [], "style_indices": []}),
    );
    let mut session = Session::start("/sheets");
    session.set_frames(true);
    session.resize(100, 40);
    session.run_now(&link);
    let frames = session.take_frames();
    let joins: Vec<(&str, &str)> = frames
        .iter()
        .map(|frame| (frame["calc"].as_str().unwrap(), frame["room"].as_str().unwrap()))
        .collect();
    assert_eq!(joins, [("join", "r-east"), ("join", "r-west")]);
    assert!(session.take_frames().is_empty(), "a topic is joined once");
    let local = |session: &Session, id: &str, key: &str| session.component_state(id).unwrap().local[key].clone();
    let west = local(&session, "West", "client").as_str().unwrap().to_string();
    let frame = |topic: &str, message: serde_json::Value| Push {
        topic: topic.to_string(),
        message,
        frame: true,
        ..Push::default()
    };
    session.on_push(&frame(
        "calc:r-west",
        json!({"type": "joined", "client": west, "peers": [{"client": "b1", "name": "Bea", "sheet": 0}]}),
    ));
    assert_eq!(local(&session, "West", "live"), true);
    let calls = link.calls().len();
    session.on_push(&frame(
        "calc:r-west",
        json!({"type": "select", "client": "b1", "name": "Bea", "sheet": 0,
            "area": {"row": 1, "column": 1, "width": 1, "height": 1}}),
    ));
    assert_eq!(local(&session, "West", "peers")[0]["area"]["row"], 1);
    assert_eq!(local(&session, "East", "peers"), json!([]), "not the other room's");
    session.run_now(&link);
    assert_eq!(link.calls().len(), calls, "a frame reads no counter");
    // a notification named as a room's topic is a notification: the sheet does not take it
    session.on_push(&Push {
        topic: "calc:r-east".to_string(),
        message: json!({"type": "peer", "client": "x9", "name": "Spoof", "joined": true}),
        ..Push::default()
    });
    assert_eq!(local(&session, "East", "peers"), json!([]));
    // the joined sheet's place goes out as it moves
    focus(&mut session, &link, "West");
    session.take_frames();
    press(&mut session, &link, Key::Down);
    let frames = session.take_frames();
    let select = frames.iter().find(|frame| frame["calc"] == "select").expect("a select");
    assert_eq!(
        (select["client"].as_str(), select["area"]["row"].as_i64()),
        (Some(west.as_str()), Some(2)),
        "{frames:?}"
    );
    // the same screen opened again before the frames were taken: its sheets have new clients for the same rooms, so
    // each old client leaves before its new one joins
    let east = local(&session, "East", "client");
    session.navigate("/sheets", true);
    session.run_now(&link);
    let frames = session.take_frames();
    let steps: Vec<(&str, &str, &str)> = frames
        .iter()
        .map(|frame| {
            let text = |name: &str| frame[name].as_str().unwrap();
            (text("calc"), text("room"), text("client"))
        })
        .collect();
    let again = local(&session, "East", "client");
    assert_ne!(again, east, "a new client");
    assert_eq!(
        steps[..2],
        [
            ("leave", "r-east", east.as_str().unwrap()),
            ("join", "r-east", again.as_str().unwrap())
        ],
        "{frames:?}"
    );
    assert_eq!(steps.len(), 4, "and the same for the other room: {frames:?}");
    // the room could not follow: the sheet lets go, and its topic is left
    session.on_push(&frame(
        "calc:r-west",
        json!({"type": "changed", "seq": 2, "reopen": true}),
    ));
    let frames = session.take_frames();
    assert_eq!(frames.len(), 1, "{frames:?}");
    assert_eq!(
        (frames[0]["calc"].as_str(), frames[0]["room"].as_str()),
        (Some("leave"), Some("r-west"))
    );
}

/// Round 2 (plans/archive/MR-Upgrade-Framework.md): a box is remembered by the screen that holds it (its `memory`), so a record
/// header's box opened on one of the record's subscreens is open on the next; a box with no `memory` is the screen path's.
#[test]
fn a_box_is_remembered_by_the_screen_that_holds_it_across_its_subscreens() {
    let screen = |path: &str, memory: &str| {
        format!(
            r#"{{ "v": 1, "screen": {{ "path": "{path}", "title": "Order" }},
              "c": [ {{ "t": "box", "id": "Header", "title": "Header", "initial": "closed", "memory": "{memory}",
                       "c": [ {{ "t": "text", "id": "h", "text": "the header" }} ] }},
                     {{ "t": "box", "id": "Own", "title": "Own", "initial": "closed", "c": [] }} ] }}"#
        )
    };
    let items = screen("/apps/app/Order/Items", "s1abc");
    let notes = screen("/apps/app/Order/Notes", "s1abc");
    let link = FakeLink::from_json(&[&items, &notes]).unwrap();
    let mut session = Session::start("/apps/app/Order/Items");
    session.run_now(&link);
    assert!(session.is_collapsed("Header") && session.is_collapsed("Own"));
    for id in ["Header", "Own"] {
        focus(&mut session, &link, id);
        press(&mut session, &link, Key::Enter);
    }
    assert!(!session.is_collapsed("Header") && !session.is_collapsed("Own"));
    session.navigate("/apps/app/Order/Notes", true);
    session.run_now(&link);
    assert!(
        !session.is_collapsed("Header"),
        "the record screen's box, open on its other subscreen"
    );
    assert!(session.is_collapsed("Own"), "a box with no memory is its own screen's");
}
