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

//! What loads after a screen and what a list posts: dynamic containers and dialogs, a server-search drop-down, value
//! and default urls, click to edit, row forms, a multi form and a row action with its selection. No Revue.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use moqui_tui::{Choice, FakeLink, Key, KeyPress, KeyScheme, LinkCall, Overlay, Session, TransitionOutcome};

const DYN_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/dyn", "title": "Dynamic" },
  "c": [
    { "t": "dynamicContainer", "id": "Part", "url": "/part" },
    { "t": "dynamicDialog", "id": "View", "url": "/view", "button": "View", "title": "View it" },
    {
      "t": "form", "id": "F", "name": "F", "transitionUrl": "/dyn/save",
      "c": [
        { "t": "field", "id": "F.party", "name": "partyId", "title": "Party",
          "w": { "kind": "dropDown", "value": "P1", "options": [{ "value": "P1", "label": "Acme" }],
                 "optionsUrl": "/dyn/parties", "serverSearch": true, "minLength": 2, "allowEmpty": true } },
        { "t": "field", "id": "F.country", "name": "countryGeoId", "title": "Country", "w": { "kind": "textLine", "value": "" } },
        { "t": "field", "id": "F.countryName", "name": "countryName", "title": "Country name",
          "w": { "kind": "display", "text": "", "value": "", "valueUrl": "/dyn/countryName", "dependsOn": { "geoId": "countryGeoId" } } },
        { "t": "field", "id": "F.currency", "name": "currency", "title": "Currency",
          "w": { "kind": "textLine", "value": "", "defaultUrl": "/dyn/currency", "dependsOn": { "geoId": "countryGeoId" } } },
        { "t": "field", "id": "F.about", "name": "about", "title": "About",
          "w": { "kind": "textArea", "value": "", "defaultUrl": "/dyn/about", "dependsOn": { "geoId": "countryGeoId" } } },
        { "t": "field", "id": "F.note", "name": "note", "title": "Note",
          "w": { "kind": "editable", "text": "Old note", "url": "/dyn/note", "parameters": { "noteId": "N1" },
                 "parameterName": "value", "widgetType": "text" } }
      ]
    }
  ]
}"#;

const PART_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/part" },
  "c": [
    { "t": "form", "id": "PF", "name": "PF", "transitionUrl": "/part/save", "backgroundReloadId": "Part",
      "c": [ { "t": "field", "id": "PF.qty", "name": "qty", "title": "Qty", "w": { "kind": "textLine", "value": "1" } } ] }
  ]
}"#;

const VIEW_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/view" },
  "c": [ { "t": "text", "id": "t", "text": "Viewed" }, { "t": "link", "id": "l", "text": "Back home", "url": "/dyn" } ]
}"#;

const LISTS_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/lists", "title": "Lists" },
  "c": [
    { "t": "formList", "id": "Rows", "name": "Rows", "transitionUrl": "/lists/update",
      "hidden": [{ "name": "moquiFormName", "value": "Rows" }],
      "columns": [{ "title": "Item" }, { "title": "Quantity" }, { "title": "" }],
      "rows": [
        { "id": "R1", "cells": [ { "t": "link", "id": "Rows.item.R1", "text": "Item one", "url": "/item?itemId=R1" },
            { "t": "field", "id": "Rows.qty.R1", "name": "qty", "title": "", "w": { "kind": "textLine", "value": "1" } },
            { "t": "field", "id": "Rows.update.R1", "name": "update", "title": "Update", "w": { "kind": "submit", "text": "Update" } } ],
          "hidden": [{ "name": "itemId", "value": "R1" }] },
        { "id": "R2", "cells": [ "Item two",
            [ { "t": "field", "id": "Rows.qty.R2", "name": "qty", "title": "", "w": { "kind": "textLine", "value": "2" } }, "each" ],
            { "t": "field", "id": "Rows.update.R2", "name": "update", "title": "Update", "w": { "kind": "submit", "text": "Update" } } ],
          "hidden": [{ "name": "itemId", "value": "R2" }] }
      ] },
    { "t": "formList", "id": "Multi", "name": "Multi", "transitionUrl": "/lists/multi", "multi": true,
      "hidden": [{ "name": "_isMulti", "value": "true" }, { "name": "moquiFormName", "value": "Multi" }],
      "columns": [{ "title": "Item" }, { "title": "Quantity" }],
      "rows": [
        { "id": "0", "cells": [ "A", { "t": "field", "id": "Multi.qty.0", "name": "qty_0", "title": "", "w": { "kind": "textLine", "value": "2" } } ],
          "hidden": [{ "name": "itemId_0", "value": "A" }] },
        { "id": "1", "cells": [ "B", { "t": "field", "id": "Multi.qty.1", "name": "qty_1", "title": "", "w": { "kind": "textLine", "value": "3" } } ],
          "hidden": [{ "name": "itemId_1", "value": "B" }] }
      ],
      "buttons": [ { "t": "field", "id": "Multi.save", "name": "save", "title": "Save all", "w": { "kind": "submit", "text": "Save all" } } ] },
    { "t": "formList", "id": "Sel", "name": "Sel",
      "rowSelection": { "idField": "itemId", "parameter": "itemIds", "listMode": "true" },
      "columns": [{ "title": "Item" }],
      "rows": [ { "id": "S1", "selectId": "S1", "cells": ["one"] }, { "id": "S2", "selectId": "S2", "cells": ["two"] } ] },
    { "t": "dialog", "id": "Approve", "title": "Approve", "button": "Approve", "list": "Sel",
      "c": [ { "t": "form", "id": "ApproveForm", "name": "ApproveForm", "transitionUrl": "/lists/approve",
        "c": [ { "t": "field", "id": "ApproveForm.note", "name": "note", "title": "Note", "w": { "kind": "textLine", "value": "" } },
               { "t": "field", "id": "ApproveForm.go", "name": "go", "title": "Approve", "w": { "kind": "submit", "text": "Approve" } } ] } ] },
    { "t": "form", "id": "TagForm", "name": "TagForm", "transitionUrl": "/lists/tag", "list": "Sel",
      "c": [ { "t": "field", "id": "TagForm.tag", "name": "tag", "title": "Tag", "w": { "kind": "textLine", "value": "reviewed" } },
             { "t": "field", "id": "TagForm.go", "name": "go", "title": "Tag selected", "w": { "kind": "submit", "text": "Tag selected" } } ] }
  ]
}"#;

fn press(session: &mut Session, link: &FakeLink, key: Key) -> bool {
    session.press(&KeyPress::plain(key), link)
}

fn typed(session: &mut Session, link: &FakeLink, text: &str) {
    for ch in text.chars() {
        press(session, link, Key::Char(ch));
    }
}

fn focus(session: &mut Session, link: &FakeLink, key: &str) {
    for _ in 0..50 {
        if session.focus_id() == key {
            return;
        }
        press(session, link, Key::Tab);
    }
    panic!("no focus on {key}: {:?}", session.focus_order());
}

fn calls(link: &FakeLink) -> Vec<LinkCall> {
    link.calls()
}

fn transitions(link: &FakeLink) -> Vec<(String, BTreeMap<String, String>)> {
    calls(link)
        .into_iter()
        .filter_map(|call| match call {
            LinkCall::Transition { url, fields, .. } => Some((url, fields)),
            _ => None,
        })
        .collect()
}

fn started(path: &str, files: &[&str]) -> (Session, FakeLink) {
    let link = FakeLink::from_json(files).unwrap();
    let mut session = Session::start(path);
    session.run_now(&link);
    (session, link)
}

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

#[test]
fn a_container_loads_with_the_screen_and_a_save_reloads_only_it() {
    let (mut session, link) = started("/dyn", &[DYN_JSON, PART_JSON, VIEW_JSON]);
    let fragments = |link: &FakeLink| {
        calls(link)
            .iter()
            .filter(|call| matches!(call, LinkCall::Fragment { url, .. } if url == "/part"))
            .count()
    };
    assert_eq!(fragments(&link), 1);
    // The body's ids are the container's: they cannot meet the screen's.
    assert!(
        session.index().fields.contains_key("Part/PF.qty"),
        "{:?}",
        session.index().fields.keys()
    );
    focus(&mut session, &link, "Part/PF.qty");
    typed(&mut session, &link, "2");
    press(&mut session, &link, Key::Enter);
    assert_eq!(transitions(&link).last().map(|t| t.0.as_str()), Some("/part/save"));
    // The form names the container in its background-reload-id: it loads again, and the screen does not.
    let screens = calls(&link)
        .iter()
        .filter(|call| matches!(call, LinkCall::Level { .. }))
        .count();
    assert_eq!(fragments(&link), 2);
    assert_eq!(screens, 1);
}

#[test]
fn a_dynamic_dialog_asks_for_its_body_as_it_opens_and_its_links_take_the_focus() {
    let (mut session, link) = started("/dyn", &[DYN_JSON, PART_JSON, VIEW_JSON]);
    focus(&mut session, &link, "View");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.dialogs_open(), ["View"]);
    assert!(calls(&link)
        .iter()
        .any(|call| matches!(call, LinkCall::Fragment { url, .. } if url == "/view")));
    assert_eq!(session.focus_id(), "View/l");
    assert_eq!(session.index().dialogs.get("View").map(String::as_str), Some("View it"));
}

#[test]
fn a_server_search_waits_for_the_typing_to_stop_and_keeps_the_value_chosen() {
    let (mut session, link) = started("/dyn", &[DYN_JSON, PART_JSON, VIEW_JSON]);
    link.answer_options(
        "/dyn/parties",
        map(&[("term", "be"), ("pageIndex", "0")]),
        vec![Choice {
            value: "P2".to_string(),
            label: "Beta".to_string(),
        }],
    );
    focus(&mut session, &link, "F.party");
    press(&mut session, &link, Key::Enter);
    let options = |link: &FakeLink| {
        calls(link)
            .iter()
            .filter(|call| matches!(call, LinkCall::Options { .. }))
            .count()
    };
    assert_eq!(options(&link), 0, "a search does not load as it opens");
    typed(&mut session, &link, "be");
    assert_eq!(options(&link), 0, "nothing is asked while the typing goes on");
    assert!(session.on_time(Instant::now() + Duration::from_secs(1)));
    session.run_now(&link);
    assert_eq!(options(&link), 1);
    let labels: Vec<String> = session
        .dropdown_choices()
        .into_iter()
        .map(|choice| choice.label)
        .collect();
    assert_eq!(labels, ["Acme", "Beta"]);
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.buffer("F.party"), "P2");
}

#[test]
fn a_changed_field_asks_for_the_values_that_depend_on_it() {
    let (mut session, link) = started("/dyn", &[DYN_JSON, PART_JSON, VIEW_JSON]);
    link.answer_json(
        "/dyn/countryName",
        BTreeMap::new(),
        serde_json::json!([{ "value": "USA", "label": "United States" }]),
    );
    link.answer_json("/dyn/currency", BTreeMap::new(), serde_json::json!("USD"));
    focus(&mut session, &link, "F.country");
    typed(&mut session, &link, "USA");
    assert_eq!(session.shown_text("F.countryName"), Some("United States"));
    assert_eq!(session.buffer("F.countryName"), "USA");
    assert_eq!(session.buffer("F.currency"), "USD");
    let asked = calls(&link)
        .into_iter()
        .filter_map(|call| match call {
            LinkCall::Json { url, parameters, .. } if url == "/dyn/currency" => Some(parameters),
            _ => None,
        })
        .next_back();
    assert_eq!(asked, Some(map(&[("geoId", "USA")])));
}

#[test]
fn a_text_area_takes_its_default_until_it_is_typed_in() {
    let (mut session, link) = started("/dyn", &[DYN_JSON, PART_JSON, VIEW_JSON]);
    link.answer_json("/dyn/about", BTreeMap::new(), serde_json::json!("First\nSecond"));
    focus(&mut session, &link, "F.country");
    typed(&mut session, &link, "U");
    assert_eq!(session.buffer("F.about"), "First\nSecond");
    link.answer_json("/dyn/about", BTreeMap::new(), serde_json::json!(""));
    typed(&mut session, &link, "S");
    assert_eq!(
        session.buffer("F.about"),
        "",
        "one with no text takes the one before out"
    );
    session.set_buffer("F.about", "Typed".to_string());
    link.answer_json("/dyn/about", BTreeMap::new(), serde_json::json!("Other"));
    typed(&mut session, &link, "A");
    assert_eq!(session.buffer("F.about"), "Typed");
}

#[test]
fn click_to_edit_posts_the_value_to_its_transition() {
    let (mut session, link) = started("/dyn", &[DYN_JSON, PART_JSON, VIEW_JSON]);
    focus(&mut session, &link, "F.note");
    press(&mut session, &link, Key::Enter);
    assert!(matches!(session.top_overlay(), Some(Overlay::Editor(_))));
    typed(&mut session, &link, "!");
    press(&mut session, &link, Key::Enter);
    assert_eq!(
        transitions(&link).last(),
        Some(&(
            "/dyn/note".to_string(),
            map(&[("noteId", "N1"), ("value", "Old note!")])
        ))
    );
    assert!(session.top_overlay().is_none());
}

#[test]
fn a_row_form_posts_its_row_and_the_editor_closes() {
    let (mut session, link) = started("/lists", &[LISTS_JSON]);
    session.set_key_scheme_override(Some(KeyScheme::Classic));
    focus(&mut session, &link, "Rows");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.top_overlay(), Some(&Overlay::Row("Rows".to_string(), 0)));
    assert_eq!(session.focus_id(), "Rows.qty.R1");
    typed(&mut session, &link, "5");
    press(&mut session, &link, Key::Enter);
    assert_eq!(
        transitions(&link).last(),
        Some(&(
            "/lists/update".to_string(),
            map(&[("itemId", "R1"), ("moquiFormName", "Rows"), ("qty", "15")])
        ))
    );
    assert!(session.row_editing().is_none());
    // Right follows the row's link, as Lynx does.
    press(&mut session, &link, Key::Right);
    assert!(calls(&link)
        .iter()
        .any(|call| matches!(call, LinkCall::Level { path, .. } if path == "/item")));
}

/// A row's text area of one line that grows saves the row with Enter as in the browser, and Shift+Enter breaks its line;
/// any other takes Enter as a new line, and the row editor's title says how to save there.
#[test]
fn enter_in_a_rows_text_area_of_one_line_saves_the_row() {
    let area = |rows: u32, autogrow: bool| {
        LISTS_JSON.replacen(
            r#"{ "kind": "textLine", "value": "1" }"#,
            &format!(r#"{{ "kind": "textArea", "value": "1", "rows": {rows}, "autogrow": {autogrow} }}"#),
            1,
        )
    };
    let one = area(1, true);
    let (mut session, link) = started("/lists", &[&one]);
    session.set_key_scheme_override(Some(KeyScheme::Classic));
    focus(&mut session, &link, "Rows");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.focus_id(), "Rows.qty.R1");
    assert!(!session.enter_breaks_line());
    session.press(
        &KeyPress {
            shift: true,
            ..KeyPress::plain(Key::Enter)
        },
        &link,
    );
    typed(&mut session, &link, "5");
    press(&mut session, &link, Key::Enter);
    assert_eq!(
        transitions(&link).last().map(|(_, sent)| sent["qty"].as_str()),
        Some("1\n5")
    );
    assert!(session.row_editing().is_none());

    let breaking = area(1, false);
    let (mut session, link) = started("/lists", &[&breaking]);
    session.set_key_scheme_override(Some(KeyScheme::Classic));
    focus(&mut session, &link, "Rows");
    press(&mut session, &link, Key::Enter);
    assert!(session.enter_breaks_line());
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.buffer("Rows.qty.R1"), "1\n");
    assert!(session.row_editing().is_some());
    assert!(transitions(&link).is_empty());
}

/// A list that posts nowhere, with click-to-edit values in its rows (Marble's Find Task): `e` opens the row's values,
/// each saved by its own editor, and Enter opens the record in both key schemes; a row with neither says so.
#[test]
fn a_row_of_click_to_edit_values_is_edited_and_enter_opens_its_record() {
    let rows: Vec<_> = ["T1", "T2"]
        .into_iter()
        .map(|id| {
            let mut cells = vec![serde_json::json!({"t":"link", "id":format!("Tasks.id.{id}"), "text":id,
                "url":format!("/item?itemId={id}")})];
            if id == "T1" {
                cells.push(serde_json::json!({"t":"field", "id":"Tasks.due.T1", "name":"due", "title":"", "w":{
                    "kind":"editable", "text":"2026-12-01", "url":"/tasks/row", "parameterName":"value", "widgetType":"date",
                    "parameters":{"workEffortId":"T1", "field":"due"}}}));
            }
            serde_json::json!({"id":id, "cells":cells})
        })
        .collect();
    let screen = serde_json::json!({"v":1, "screen":{"path":"/tasks", "title":"Tasks"}, "c":[
        {"t":"formList", "id":"Tasks", "name":"Tasks", "columns":[{"title":"ID"}, {"title":"Due Date"}], "rows":rows}]})
    .to_string();
    let opened = |link: &FakeLink| {
        calls(link)
            .iter()
            .any(|call| matches!(call, LinkCall::Level { path, .. } if path == "/item"))
    };
    for scheme in [KeyScheme::Modern, KeyScheme::Classic] {
        let (mut session, link) = started("/tasks", &[&screen]);
        session.set_key_scheme_override(Some(scheme));
        focus(&mut session, &link, "Tasks");
        press(&mut session, &link, Key::Char('e'));
        assert_eq!(session.top_overlay(), Some(&Overlay::Row("Tasks".to_string(), 0)));
        assert_eq!(session.focus_id(), "Tasks.due.T1");
        press(&mut session, &link, Key::Enter);
        assert!(matches!(session.top_overlay(), Some(Overlay::Editor(_))));
        press(&mut session, &link, Key::Backspace);
        typed(&mut session, &link, "5");
        press(&mut session, &link, Key::Enter);
        assert_eq!(
            transitions(&link).last(),
            Some(&(
                "/tasks/row".to_string(),
                map(&[("workEffortId", "T1"), ("field", "due"), ("value", "2026-12-05")])
            ))
        );

        let (mut session, link) = started("/tasks", &[&screen]);
        session.set_key_scheme_override(Some(scheme));
        focus(&mut session, &link, "Tasks");
        press(&mut session, &link, Key::Down);
        press(&mut session, &link, Key::Char('e'));
        assert!(session.row_editing().is_none());
        assert_eq!(session.message(), "This row has nothing to edit.");
        press(&mut session, &link, Key::Up);
        press(&mut session, &link, Key::Enter);
        assert!(session.row_editing().is_none());
        assert!(opened(&link));
    }
}

/// Modern: Enter follows a row's link even when the row has fields, `e` edits it, and Right moves on from the list.
#[test]
fn modern_enter_follows_a_row_with_fields_and_e_edits_it() {
    let (mut session, link) = started("/lists", &[LISTS_JSON]);
    focus(&mut session, &link, "Rows");
    press(&mut session, &link, Key::Char('e'));
    assert_eq!(session.top_overlay(), Some(&Overlay::Row("Rows".to_string(), 0)));
    press(&mut session, &link, Key::Escape);
    assert!(session.row_editing().is_none());
    assert_eq!(session.focus_id(), "Rows");
    press(&mut session, &link, Key::Right);
    assert_ne!(session.focus_id(), "Rows", "Right moves the focus on");
    press(&mut session, &link, Key::Left);
    assert_eq!(session.focus_id(), "Rows");
    press(&mut session, &link, Key::Enter);
    assert!(calls(&link)
        .iter()
        .any(|call| matches!(call, LinkCall::Level { path, .. } if path == "/item")));
}

#[test]
fn enter_and_right_open_the_highlighted_task_instead_of_its_leading_done_action() {
    let rows: Vec<_> = ["R1", "R2"]
        .into_iter()
        .map(|id| {
            serde_json::json!({
                "id":id, "cells":[
                    {"t":"link", "id":format!("done.{id}"), "text":"Done", "url":format!("/tasks/done?id={id}"),
                     "kind":"hidden-form-link", "writes":true},
                    [{"t":"link", "id":format!("detail.{id}"), "text":id, "url":format!("/item?itemId={id}")},
                     {"t":"link", "id":format!("related.{id}"), "text":"Related", "url":"/related"}]
                ]
            })
        })
        .collect();
    let tasks = serde_json::json!({
        "v":1, "screen":{"path":"/tasks"}, "c":[
            {"t":"link", "id":"heading", "text":"Heading", "url":"/heading"},
            {"t":"formList", "id":"Tasks", "name":"Tasks", "columns":[{"title":"Done"},{"title":"Task"}], "rows":rows}
        ]
    })
    .to_string();
    let detail = r#"{"v":1,"screen":{"path":"/item"},"c":[]}"#;
    for (key, scheme) in [
        (Key::Enter, KeyScheme::Modern),
        (Key::Enter, KeyScheme::Classic),
        (Key::Right, KeyScheme::Classic),
    ] {
        let (mut session, link) = started("/tasks", &[&tasks, detail]);
        session.set_key_scheme_override(Some(scheme));
        focus(&mut session, &link, "Tasks");
        press(&mut session, &link, Key::Down);
        press(&mut session, &link, Key::Up);
        press(&mut session, &link, Key::Down);
        assert_eq!(session.row_at("Tasks"), 1);
        press(&mut session, &link, key);
        assert_eq!(session.path(), "/item");
        assert!(calls(&link).iter().any(|call| matches!(call,
            LinkCall::Level { path, parameters } if path == "/item" && parameters.get("itemId").map(String::as_str) == Some("R2")
        )));
        assert!(transitions(&link).is_empty());
    }
}

#[test]
fn an_action_only_row_does_not_navigate_but_its_action_still_confirms_and_posts() {
    let tasks = r#"{"v":1,"screen":{"path":"/tasks"},"c":[
        {"t":"formList","id":"Tasks","name":"Tasks","columns":[{"title":"Done"}],"rows":[
            {"cells":[{"t":"link","id":"done.R1","text":"Done","url":"/tasks/done?id=R1",
                "kind":"hidden-form-link","writes":true,"confirm":"Complete task?"}]}
        ]}
    ]}"#;
    let (mut session, link) = started("/tasks", &[tasks]);
    focus(&mut session, &link, "Tasks");
    let before = calls(&link);
    for key in [Key::Enter, Key::Right] {
        press(&mut session, &link, key);
        assert!(session.top_overlay().is_none());
        assert_eq!(calls(&link), before);
    }
    session.click(
        &moqui_tui::Target::RowLink {
            list: "Tasks".to_string(),
            row: 0,
            link: "done.R1".to_string(),
        },
        1,
    );
    assert!(matches!(session.top_overlay(), Some(Overlay::Confirm(_))));
    assert!(transitions(&link).is_empty());
    press(&mut session, &link, Key::Right);
    press(&mut session, &link, Key::Enter);
    assert_eq!(transitions(&link), [("/tasks/done".to_string(), map(&[("id", "R1")]))]);
}

#[test]
fn a_stacked_cell_takes_its_lines_and_its_field_edits_in_the_row() {
    let (mut session, link) = started("/lists", &[LISTS_JSON]);
    focus(&mut session, &link, "Rows");
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Char('e'));
    assert_eq!(session.row_editing(), Some(("Rows", 1)));
    let laid = moqui_tui::layout(session.model(), 100);
    let outline = moqui_tui::outline_of(&laid);
    assert!(outline.contains("list Rows scroll=false rows=2"), "{outline}");
}

#[test]
fn a_multi_list_posts_every_row_once() {
    let (mut session, link) = started("/lists", &[LISTS_JSON]);
    focus(&mut session, &link, "Multi");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.focus_id(), "Multi.qty.0");
    typed(&mut session, &link, "0");
    session.press(&KeyPress::with_ctrl(Key::Char('s')), &link);
    assert_eq!(
        transitions(&link).last(),
        Some(&(
            "/lists/multi".to_string(),
            map(&[
                ("_isMulti", "true"),
                ("itemId_0", "A"),
                ("itemId_1", "B"),
                ("moquiFormName", "Multi"),
                ("qty_0", "20"),
                ("qty_1", "3"),
            ])
        ))
    );
}

#[test]
fn a_row_action_posts_the_selected_rows_and_waits_for_a_selection() {
    let (mut session, link) = started("/lists", &[LISTS_JSON]);
    link.answer_transition("/lists/approve", TransitionOutcome::saved("Approved"));
    focus(&mut session, &link, "Sel");
    press(&mut session, &link, Key::F(10));
    let Some(Overlay::Menu(menu)) = session.top_overlay() else {
        panic!("no actions menu: {:?}", session.overlays());
    };
    assert_eq!(menu.items[0].label, "Approve…");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.dialogs_open(), ["Approve"]);
    typed(&mut session, &link, "ok");
    press(&mut session, &link, Key::Enter);
    assert!(transitions(&link).is_empty());
    assert!(session.message().contains("Select the rows first"));
    press(&mut session, &link, Key::Escape);
    focus(&mut session, &link, "Sel");
    press(&mut session, &link, Key::Char(' '));
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Char(' '));
    focus(&mut session, &link, "Approve");
    press(&mut session, &link, Key::Enter);
    focus(&mut session, &link, "ApproveForm.go");
    press(&mut session, &link, Key::Enter);
    assert_eq!(
        transitions(&link).last(),
        Some(&(
            "/lists/approve".to_string(),
            // the pressed button's field name goes with the post as name and value, as a browser's submit does
            map(&[("go", "go"), ("itemIds", "S1,S2"), ("note", "ok")])
        ))
    );
    assert!(session.selected("Sel").is_none_or(|set| set.is_empty()));
}

/// A row-selection action with no dialog is its form after the list (`list` names it): its submit posts the selected
/// rows as a dialog's does, and waits for a selection.
#[test]
fn a_row_action_without_a_dialog_posts_the_selected_rows() {
    let (mut session, link) = started("/lists", &[LISTS_JSON]);
    link.answer_transition("/lists/tag", TransitionOutcome::saved("Tagged"));
    focus(&mut session, &link, "TagForm.go");
    press(&mut session, &link, Key::Enter);
    assert!(transitions(&link).is_empty());
    assert!(session.message().contains("Select the rows first"));
    focus(&mut session, &link, "Sel");
    press(&mut session, &link, Key::Down);
    press(&mut session, &link, Key::Char(' '));
    focus(&mut session, &link, "TagForm.go");
    press(&mut session, &link, Key::Enter);
    assert_eq!(
        transitions(&link).last(),
        Some(&(
            "/lists/tag".to_string(),
            map(&[("go", "go"), ("itemIds", "S2"), ("tag", "reviewed")])
        ))
    );
    assert!(session.selected("Sel").is_none_or(|set| set.is_empty()));
}

#[test]
fn a_search_of_min_length_zero_asks_as_it_opens_and_one_without_waits_for_a_letter() {
    let options = |link: &FakeLink| {
        calls(link)
            .into_iter()
            .filter_map(|call| match call {
                LinkCall::Options { parameters, .. } => Some(parameters),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let zero = DYN_JSON.replace(r#""minLength": 2"#, r#""minLength": 0"#);
    let (mut session, link) = started("/dyn", &[&zero, PART_JSON, VIEW_JSON]);
    link.answer_options(
        "/dyn/parties",
        map(&[("term", ""), ("pageIndex", "0")]),
        vec![Choice {
            value: "P2".to_string(),
            label: "Beta".to_string(),
        }],
    );
    focus(&mut session, &link, "F.party");
    press(&mut session, &link, Key::Enter);
    session.run_now(&link);
    let asked = options(&link);
    assert_eq!(asked.len(), 1, "min-length 0 searches as the list opens");
    assert_eq!(asked[0].get("term").map(String::as_str), Some(""));
    assert!(!session.dropdown_waits_for_text());
    assert!(session.dropdown_choices().iter().any(|choice| choice.label == "Beta"));

    // No min-length is the XSD's 1: nothing until a letter, and the empty list says so.
    let one = DYN_JSON.replace(r#", "minLength": 2"#, "");
    let (mut session, link) = started("/dyn", &[&one, PART_JSON, VIEW_JSON]);
    focus(&mut session, &link, "F.party");
    press(&mut session, &link, Key::Enter);
    session.run_now(&link);
    assert!(options(&link).is_empty());
    assert!(session.dropdown_waits_for_text());
    typed(&mut session, &link, "b");
    assert!(!session.dropdown_waits_for_text());
    assert!(session.on_time(Instant::now() + Duration::from_secs(1)));
    session.run_now(&link);
    assert_eq!(options(&link).len(), 1);
}

/// Big-Reviews1 4.4 (Q14): opening a search drop-down that may not be empty chooses nothing, whether its answer has
/// several rows or one, and neither does typing and leaving; the browser's chooses so once the form defaults change.
#[test]
fn opening_a_search_drop_down_chooses_nothing() {
    let empty = DYN_JSON
        .replace(
            r#""value": "P1", "options": [{ "value": "P1", "label": "Acme" }]"#,
            r#""value": "", "options": []"#,
        )
        .replace(r#""minLength": 2, "allowEmpty": true"#, r#""minLength": 0"#);
    for rows in [2, 1] {
        let (mut session, link) = started("/dyn", &[&empty, PART_JSON, VIEW_JSON]);
        let choices = [("P2", "Beta"), ("P3", "Gamma")][..rows]
            .iter()
            .map(|(value, label)| Choice {
                value: (*value).to_string(),
                label: (*label).to_string(),
            })
            .collect();
        link.answer_options("/dyn/parties", map(&[("term", ""), ("pageIndex", "0")]), choices);
        focus(&mut session, &link, "F.party");
        press(&mut session, &link, Key::Enter);
        session.run_now(&link);
        assert!(session.dropdown_choices().iter().any(|choice| choice.label == "Beta"));
        assert_eq!(session.buffer("F.party"), "", "{rows} row(s): opening chooses nothing");
        press(&mut session, &link, Key::Escape);
        assert_eq!(session.buffer("F.party"), "", "{rows} row(s): leaving chooses nothing");
    }
}

const ENTRY_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/lines", "title": "Lines" },
  "focus": "LF.product",
  "c": [
    { "t": "dialog", "id": "AddLine", "title": "Add a line", "button": "Add line", "keepOpen": true, "keepValues": ["partyId"],
      "c": [
        { "t": "form", "id": "LF", "name": "LF", "transitionUrl": "/lines/add", "c": [
          { "t": "field", "id": "LF.party", "name": "partyId", "title": "Party", "w": { "kind": "textLine", "value": "" } },
          { "t": "field", "id": "LF.product", "name": "productId", "title": "Product", "w": { "kind": "textLine", "value": "" } }
        ] }
      ] },
    { "t": "dialog", "id": "Once", "title": "Add once", "button": "Add once",
      "c": [
        { "t": "form", "id": "OF", "name": "OF", "transitionUrl": "/lines/add", "c": [
          { "t": "field", "id": "OF.product", "name": "productId", "title": "Product", "w": { "kind": "textLine", "value": "" } }
        ] }
      ] },
    { "t": "dynamicDialog", "id": "Quick", "url": "/quick", "button": "Quick", "title": "Quick add", "keepOpen": true }
  ]
}"#;

const QUICK_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/quick" },
  "c": [
    { "t": "form", "id": "QF", "name": "QF", "transitionUrl": "/quick/add", "c": [
      { "t": "field", "id": "QF.product", "name": "productId", "title": "Product", "w": { "kind": "textLine", "value": "" } }
    ] }
  ]
}"#;

/// F7 (plans/archive/MR-Upgrade-Framework.md): a keep-open dialog stays after a save, its form started again but for the
/// keep-values fields, the first field focused, the message shown and the screen loaded again (not the answer's screen);
/// a dynamic one asks for its body again; a dialog without it still closes.
#[test]
fn a_keep_open_dialog_stays_after_a_save_with_its_form_started_again() {
    let (mut session, link) = started("/lines", &[ENTRY_JSON, QUICK_JSON]);
    let mut answer = TransitionOutcome::saved("Line added");
    answer.screen_url = "/lines/Line?lineId=L1".to_string();
    link.answer_transition("/lines/add", answer);
    link.answer_transition("/quick/add", TransitionOutcome::saved("Quick added"));
    let levels = |link: &FakeLink| {
        calls(link)
            .into_iter()
            .filter_map(|call| match call {
                LinkCall::Level { path, .. } => Some(path),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    focus(&mut session, &link, "AddLine");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.dialogs_open(), ["AddLine"]);
    assert_eq!(session.focus_id(), "LF.party");
    typed(&mut session, &link, "P1");
    press(&mut session, &link, Key::Tab);
    typed(&mut session, &link, "WIDGET");
    press(&mut session, &link, Key::Enter);
    session.run_now(&link);
    assert_eq!(
        transitions(&link).last(),
        Some(&(
            "/lines/add".to_string(),
            map(&[("partyId", "P1"), ("productId", "WIDGET")])
        ))
    );
    assert_eq!(session.dialogs_open(), ["AddLine"], "the dialog stays");
    assert_eq!((session.buffer("LF.party"), session.buffer("LF.product")), ("P1", ""));
    assert_eq!(
        session.focus_id(),
        "LF.product",
        "the form's focus-field, for the next entry"
    );
    assert!(session.message().contains("Line added"));
    assert_eq!(session.path(), "/lines", "the answer's screen is not gone to");
    assert!(
        levels(&link).iter().filter(|path| path.as_str() == "/lines").count() >= 2,
        "the screen loads again"
    );
    assert!(!levels(&link).iter().any(|path| path.starts_with("/lines/Line")));

    // a dialog without keep-open closes after its save, as before
    press(&mut session, &link, Key::Escape);
    focus(&mut session, &link, "Once");
    press(&mut session, &link, Key::Enter);
    typed(&mut session, &link, "GADGET");
    press(&mut session, &link, Key::Enter);
    session.run_now(&link);
    assert!(session.dialogs_open().is_empty());

    // a dynamic one: its body asked for again, its field empty and focused
    let fragments = |link: &FakeLink| {
        calls(link)
            .iter()
            .filter(|call| matches!(call, LinkCall::Fragment { url, .. } if url == "/quick"))
            .count()
    };
    focus(&mut session, &link, "Quick");
    press(&mut session, &link, Key::Enter);
    session.run_now(&link);
    assert_eq!(session.focus_id(), "Quick/QF.product");
    typed(&mut session, &link, "BOLT");
    press(&mut session, &link, Key::Enter);
    session.run_now(&link);
    assert_eq!(session.dialogs_open(), ["Quick"]);
    assert_eq!(fragments(&link), 2);
    assert_eq!(session.buffer("Quick/QF.product"), "");
    assert_eq!(session.focus_id(), "Quick/QF.product");
}

const ENTRY_ROW_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/order", "title": "Order" },
  "focus": "ER.product",
  "c": [
    { "t": "form", "id": "Note", "name": "Note", "transitionUrl": "/order/note", "c": [
      { "t": "field", "id": "Note.text", "name": "text", "title": "Note", "w": { "kind": "textLine", "value": "" } },
      { "t": "field", "id": "Note.save", "name": "save", "title": "Save", "w": { "kind": "submit", "text": "Save" } }
    ] },
    { "t": "form", "id": "ER", "name": "ER", "transitionUrl": "/order/add", "focusField": "productId", "c": [
      { "t": "field", "id": "ER.product", "name": "productId", "title": "Product", "w": { "kind": "textLine", "value": "" } },
      { "t": "field", "id": "ER.quantity", "name": "quantity", "title": "Quantity", "w": { "kind": "textLine", "value": "" } },
      { "t": "field", "id": "ER.add", "name": "add", "title": "Add", "w": { "kind": "submit", "text": "Add" } }
    ] },
    { "t": "dialog", "id": "ReviewDialog", "title": "Review", "button": "Review", "c": [
      { "t": "form", "id": "RF", "name": "RF", "transitionUrl": "/order/post", "c": [
        { "t": "field", "id": "RF.post", "name": "post", "title": "Post", "w": { "kind": "submit", "text": "Post" } }
      ] }
    ] }
  ]
}"#;

/// The entry row (plans/archive/MR-Upgrade-Framework.md, Fixes from the record passes): a form's submit answered with this
/// screen puts the cursor back in the form's focus-field when the screen comes; another form's submit on the same screen
/// leaves the cursor where it was.
#[test]
fn a_submit_answered_with_this_screen_puts_the_cursor_back_in_its_focus_field() {
    let (mut session, link) = started("/order", &[ENTRY_ROW_JSON]);
    let mut added = TransitionOutcome::saved("Line added");
    added.screen_url = "/order".to_string();
    link.answer_transition("/order/add", added);
    let mut noted = TransitionOutcome::saved("Noted");
    noted.screen_url = "/order".to_string();
    link.answer_transition("/order/note", noted);
    focus(&mut session, &link, "ER.product");
    typed(&mut session, &link, "WIDGET");
    focus(&mut session, &link, "ER.add");
    press(&mut session, &link, Key::Enter);
    session.run_now(&link);
    assert_eq!(
        transitions(&link).last().map(|(url, _)| url.as_str()),
        Some("/order/add")
    );
    assert_eq!(session.focus_id(), "ER.product", "the cursor back in the entry row");
    assert_eq!(session.buffer("ER.product"), "");
    // the other form's save reloads the same screen and keeps the cursor on its button
    focus(&mut session, &link, "Note.save");
    press(&mut session, &link, Key::Enter);
    session.run_now(&link);
    assert_eq!(
        transitions(&link).last().map(|(url, _)| url.as_str()),
        Some("/order/note")
    );
    assert_eq!(session.focus_id(), "Note.save");
}

/// A transition's answer that names a dialog (`_openDialog`, a "Review" step handing back what to review) opens it on
/// the screen it shows, as the browser does; so does a link to the screen with it; the screen's reloads do not.
#[test]
fn a_dialog_named_by_open_dialog_opens_when_its_screen_is_gone_to() {
    let (mut session, link) = started("/order", &[ENTRY_ROW_JSON]);
    assert!(session.dialogs_open().is_empty());
    let mut review = TransitionOutcome::saved("");
    review.screen_url = "/order".to_string();
    review.parameters = map(&[("_openDialog", "ReviewDialog"), ("previewId", "PV1")]);
    link.answer_transition("/order/note", review);
    focus(&mut session, &link, "Note.save");
    press(&mut session, &link, Key::Enter);
    session.run_now(&link);
    assert_eq!(session.dialogs_open(), ["ReviewDialog"]);
    assert_eq!(session.focus_id(), "RF.post");
    // closed, the screen loaded again with the same parameters stays without it
    press(&mut session, &link, Key::Escape);
    session.reload();
    session.run_now(&link);
    assert!(session.dialogs_open().is_empty());
    // a dialog the screen does not have is no dialog
    session.navigate("/order?_openDialog=Nothing", true);
    session.run_now(&link);
    assert!(session.dialogs_open().is_empty());
    session.navigate("/order?_openDialog=ReviewDialog", true);
    session.run_now(&link);
    assert_eq!(session.dialogs_open(), ["ReviewDialog"]);
    // an entry row's answer that opens a dialog leaves the cursor in the dialog, not behind it in the row's field
    press(&mut session, &link, Key::Escape);
    let mut added = TransitionOutcome::saved("");
    added.screen_url = "/order".to_string();
    added.parameters = map(&[("_openDialog", "ReviewDialog")]);
    link.answer_transition("/order/add", added);
    focus(&mut session, &link, "ER.add");
    press(&mut session, &link, Key::Enter);
    session.run_now(&link);
    assert_eq!(session.dialogs_open(), ["ReviewDialog"]);
    assert_eq!(session.focus_id(), "RF.post");
}

/// The dialog a link names may be in the record's header, a level that comes after the page (a landing page's review, from its
/// notification): it opens as the header comes, once, and a page whose header has none opens none.
#[test]
fn a_dialog_of_a_parent_level_named_by_open_dialog_opens_as_that_level_comes() {
    let header = r#"{"v":1,"screen":{"path":"/apps/app/Page","pathList":["apps","app","Page"]},"c":[
        {"t":"dynamicDialog","id":"Review","url":"/view","button":"See the change","title":"Review"}]}"#;
    let page = r#"{"v":1,"screen":{"path":"/apps/app/Page/Text","pathList":["apps","app","Page","Text"]},"c":[]}"#;
    let bare = r#"{"v":1,"screen":{"path":"/apps/app/Bare","pathList":["apps","app","Bare"]},"c":[]}"#;
    let bare_page = r#"{"v":1,"screen":{"path":"/apps/app/Bare/Text","pathList":["apps","app","Bare","Text"]},"c":[]}"#;
    let link = FakeLink::from_json(&[header, page, bare, bare_page, VIEW_JSON]).unwrap();
    let mut session = Session::start("/apps/app/Page/Text?id=P1&_openDialog=Review");
    session.run_now(&link);
    assert_eq!(session.paths(), ["/apps/app/Page", "/apps/app/Page/Text"]);
    assert_eq!(session.dialogs_open(), ["Review"]);
    // closed, a reload of the page and its header leaves it closed
    press(&mut session, &link, Key::Escape);
    session.reload();
    session.run_now(&link);
    assert!(session.dialogs_open().is_empty());
    session.navigate("/apps/app/Bare/Text?_openDialog=Review", true);
    session.run_now(&link);
    assert!(session.dialogs_open().is_empty());
}

const FIRST_CHOICE_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/first", "title": "First" },
  "c": [ { "t": "form", "id": "I", "name": "I", "transitionUrl": "/first/save", "c": [
    { "t": "field", "id": "I.type", "name": "itemTypeEnumId", "title": "Item Type",
      "w": { "kind": "dropDown", "value": "", "options": [ { "value": "ItemFee", "label": "Fee" }, { "value": "ItemTax", "label": "Tax" } ] } },
    { "t": "field", "id": "I.blank", "name": "blank", "title": "May be blank",
      "w": { "kind": "dropDown", "value": "", "allowEmpty": true, "options": [ { "value": "A", "label": "A" } ] } },
    { "t": "field", "id": "I.manual", "name": "manual", "title": "Chosen by hand",
      "w": { "kind": "dropDown", "value": "", "requiredManualSelect": true,
             "options": [ { "value": "A", "label": "A" }, { "value": "B", "label": "B" } ] } },
    { "t": "field", "id": "I.manualOne", "name": "manualOne", "title": "Only one",
      "w": { "kind": "dropDown", "value": "", "requiredManualSelect": true, "options": [ { "value": "A", "label": "A" } ] } },
    { "t": "field", "id": "I.account", "name": "glAccountId", "title": "Account",
      "w": { "kind": "dropDown", "value": "", "optionsUrl": "/first/accounts", "dependsOn": { "itemTypeEnumId": "itemTypeEnumId" } } },
    { "t": "field", "id": "I.save", "name": "save", "title": "Save", "w": { "kind": "submit", "text": "Save" } }
  ] } ]
}"#;

/// Round 2 terminal fixes: a drop-down with no value takes its first choice where the browser's does: one that may not
/// be empty, from its own options as the screen comes, and a dynamic one that depends on another field from the options
/// it asks for then (its one choice); not one that may be empty, nor a required manual select of more than one. The
/// value is where the screen starts, not an edit, and the save posts it.
#[test]
fn a_drop_down_with_no_value_takes_its_first_choice_as_the_browser_does() {
    let link = FakeLink::from_json(&[FIRST_CHOICE_JSON]).unwrap();
    link.answer_options(
        "/first/accounts",
        map(&[("itemTypeEnumId", "ItemFee")]),
        vec![Choice {
            value: "400000".into(),
            label: "Fees".into(),
        }],
    );
    let mut session = Session::start("/first");
    session.run_now(&link);
    assert_eq!(session.buffer("I.type"), "ItemFee");
    assert_eq!(session.buffer("I.blank"), "");
    assert_eq!(session.buffer("I.manual"), "");
    assert_eq!(session.buffer("I.manualOne"), "A");
    assert_eq!(session.buffer("I.account"), "400000");
    assert!(!session.any_dirty(), "a value the screen starts with is no edit");
    focus(&mut session, &link, "I.save");
    press(&mut session, &link, Key::Enter);
    session.run_now(&link);
    let (url, fields) = transitions(&link).pop().expect("the save posts");
    assert_eq!(url, "/first/save");
    assert_eq!(fields.get("itemTypeEnumId").map(String::as_str), Some("ItemFee"));
    assert_eq!(fields.get("glAccountId").map(String::as_str), Some("400000"));
}

const SEARCH_LABEL_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/label", "title": "Label" },
  "c": [ { "t": "form", "id": "L", "name": "L", "transitionUrl": "/label/save", "c": [
    { "t": "field", "id": "L.org", "name": "orgId", "title": "Org", "w": { "kind": "textLine", "value": "O1" } },
    { "t": "field", "id": "L.party", "name": "partyId", "title": "Party",
      "w": { "kind": "dropDown", "value": "P2", "options": [ { "value": "P2", "label": "P2" } ], "optionsUrl": "/label/parties",
             "serverSearch": true, "allowEmpty": true, "dependsOn": { "orgId": "orgId" } } }
  ] } ]
}"#;

/// Round 2 terminal fixes: a server-search drop-down whose value the render could not label (its lookup needs the
/// field it depends on) asks for that value as its term as the screen comes, as the browser's does, so it shows the
/// value's label before anything is searched, and keeps its value.
#[test]
fn a_search_drop_down_shows_its_values_label_before_a_search() {
    let link = FakeLink::from_json(&[SEARCH_LABEL_JSON]).unwrap();
    link.answer_options(
        "/label/parties",
        map(&[("orgId", "O1"), ("term", "P2"), ("selected", "P2"), ("pageIndex", "0")]),
        vec![Choice {
            value: "P2".into(),
            label: "Beta Company".into(),
        }],
    );
    let mut session = Session::start("/label");
    session.run_now(&link);
    assert_eq!(session.buffer("L.party"), "P2");
    let label = session
        .index()
        .choices("L.party")
        .iter()
        .find(|choice| choice.value == "P2")
        .map(|choice| choice.label.clone());
    assert_eq!(label.as_deref(), Some("Beta Company"));
    assert!(!session.any_dirty());
}

/// Round 2 terminal fixes, after review: a reload that keeps the edits (F5, a parent's level, a save's answer) neither
/// asks for a start load's options again nor loses the value it chose or its label, so a save after it posts the value.
#[test]
fn a_reload_keeps_a_start_loads_value_and_asks_once() {
    let link = FakeLink::from_json(&[FIRST_CHOICE_JSON]).unwrap();
    link.answer_options(
        "/first/accounts",
        map(&[("itemTypeEnumId", "ItemFee")]),
        vec![Choice {
            value: "400000".into(),
            label: "Fees".into(),
        }],
    );
    let mut session = Session::start("/first");
    session.run_now(&link);
    let asked = |link: &FakeLink| {
        calls(link)
            .iter()
            .filter(|call| matches!(call, LinkCall::Options { url, .. } if url == "/first/accounts"))
            .count()
    };
    assert_eq!(asked(&link), 1);
    press(&mut session, &link, Key::F(5));
    session.run_now(&link);
    assert_eq!(asked(&link), 1, "a reload asks no more");
    assert_eq!(session.buffer("I.account"), "400000");
    assert_eq!(session.buffer("I.type"), "ItemFee");
    assert!(session
        .index()
        .choices("I.account")
        .iter()
        .any(|choice| choice.label == "Fees"));
    assert!(!session.any_dirty());
}

const OLD_VALUE_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/old", "title": "Old" },
  "c": [ { "t": "form", "id": "O", "name": "O", "transitionUrl": "/old/save", "c": [
    { "t": "field", "id": "O.org", "name": "orgId", "title": "Org", "w": { "kind": "textLine", "value": "O1" } },
    { "t": "field", "id": "O.account", "name": "glAccountId", "title": "Account",
      "w": { "kind": "dropDown", "value": "OLD", "options": [ { "value": "OLD", "label": "OLD" } ],
             "optionsUrl": "/old/accounts", "dependsOn": { "orgId": "orgId" } } }
  ] } ]
}"#;

/// Round 2 terminal fixes, after review: a start load whose options lack the value replaces it as the screen's starting
/// value (here with the first choice), so the screen is not changed by it.
#[test]
fn a_start_load_that_drops_a_value_leaves_the_screen_unchanged() {
    let link = FakeLink::from_json(&[OLD_VALUE_JSON]).unwrap();
    link.answer_options(
        "/old/accounts",
        map(&[("orgId", "O1")]),
        vec![Choice {
            value: "400000".into(),
            label: "Fees".into(),
        }],
    );
    let mut session = Session::start("/old");
    session.run_now(&link);
    assert_eq!(session.buffer("O.account"), "400000");
    assert!(!session.any_dirty());
}

const STAY_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/settings", "title": "Settings" },
  "c": [
    { "t": "form", "id": "S", "name": "S", "transitionUrl": "/settings/save", "backgroundSubmit": true,
      "c": [ { "t": "field", "id": "S.size", "name": "size", "title": "Size", "w": { "kind": "textLine", "value": "10" } } ] },
    { "t": "form", "id": "O", "name": "O", "transitionUrl": "/settings/other",
      "c": [ { "t": "field", "id": "O.note", "name": "note", "title": "Note", "w": { "kind": "textLine", "value": "" } } ] },
    { "t": "dynamicContainer", "id": "Part", "url": "/part" }
  ]
}"#;

fn levels(link: &FakeLink) -> usize {
    let level = |call: &&LinkCall| matches!(call, LinkCall::Level { .. });
    calls(link).iter().filter(level).count()
}

/// `background-submit`: an answer that is this screen again leaves the screen, its other edits and the cursor as they are,
/// and the form goes on from what was saved, also when another part of the screen loads again.
#[test]
fn a_background_submit_leaves_the_screen_as_it_is() {
    let (mut session, link) = started("/settings", &[STAY_JSON, PART_JSON]);
    let mut saved = TransitionOutcome::saved("Settings saved");
    saved.screen_url = "/settings".to_string();
    link.answer_transition("/settings/save", saved);
    let before = levels(&link);
    focus(&mut session, &link, "O.note");
    typed(&mut session, &link, "draft");
    focus(&mut session, &link, "S.size");
    typed(&mut session, &link, "5");
    press(&mut session, &link, Key::Enter);
    let sent = |link: &FakeLink| transitions(link).last().and_then(|sent| sent.1.get("size").cloned());
    assert_eq!(sent(&link).as_deref(), Some("105"));
    assert_eq!(levels(&link), before, "the screen is not asked for again");
    assert_eq!(session.focus_id(), "S.size");
    assert_eq!(session.message(), "Settings saved");
    assert_eq!(session.buffer("S.size"), "105");
    assert!(!session.is_dirty("S.size"));
    assert_eq!(session.buffer("O.note"), "draft");

    // a container's own save loads that container, over a model that has the first value of the form
    focus(&mut session, &link, "Part/PF.qty");
    typed(&mut session, &link, "2");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.buffer("S.size"), "105");
    assert!(!session.is_dirty("S.size"));

    // the next save goes on from there; a refused one keeps what was typed as an edit
    let mut refused = TransitionOutcome::saved("");
    refused.messages.errors = vec!["Too large".to_string()];
    link.answer_transition("/settings/save", refused);
    focus(&mut session, &link, "S.size");
    typed(&mut session, &link, "7");
    press(&mut session, &link, Key::Enter);
    assert_eq!(sent(&link).as_deref(), Some("1057"));
    assert!(session.is_dirty("S.size"));
}

/// An answer that is another screen is gone to, with `background-submit` too.
#[test]
fn a_background_submit_answered_with_another_screen_goes_there() {
    let (mut session, link) = started("/settings", &[STAY_JSON, PART_JSON]);
    let mut elsewhere = TransitionOutcome::saved("Made");
    elsewhere.screen_url = "/part".to_string();
    link.answer_transition("/settings/save", elsewhere);
    focus(&mut session, &link, "S.size");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.path(), "/part");
}

const IN_PLACE_JSON: &str = r#"{
  "v": 1,
  "screen": { "path": "/task", "title": "Task" },
  "c": [
    { "t": "form", "id": "S", "name": "S", "transitionUrl": "/task/save",
      "c": [ { "t": "field", "id": "S.size", "name": "size", "title": "Size", "w": { "kind": "textLine", "value": "10" } } ] },
    { "t": "form", "id": "O", "name": "O", "transitionUrl": "/task/other",
      "c": [ { "t": "field", "id": "O.note", "name": "note", "title": "Note", "w": { "kind": "textLine", "value": "" } } ] },
    { "t": "dialog", "id": "D", "title": "More",
      "c": [ { "t": "form", "id": "D.F", "name": "F", "transitionUrl": "/task/more",
        "c": [ { "t": "field", "id": "D.F.x", "name": "x", "title": "X", "w": { "kind": "textLine", "value": "" } } ] } ] }
  ]
}"#;

/// A save answered with this record again reads the screen once and keeps what is typed elsewhere in it, with nothing said of it in
/// the document; one answered with another record goes there, as any does.
#[test]
fn a_screen_updated_in_place_keeps_the_other_edits() {
    let (mut session, link) = started("/task?id=1", &[IN_PLACE_JSON]);
    let answer = |url: &str| {
        let mut saved = TransitionOutcome::saved("Task saved");
        saved.screen_url = url.to_string();
        link.answer_transition("/task/save", saved);
    };
    answer("/task?id=1&list=");
    let before = levels(&link);
    focus(&mut session, &link, "O.note");
    typed(&mut session, &link, "draft");
    focus(&mut session, &link, "S.size");
    typed(&mut session, &link, "5");
    press(&mut session, &link, Key::Enter);
    assert_eq!(levels(&link), before + 1, "the screen is read again, once");
    assert_eq!(session.message(), "Task saved");
    assert_eq!(session.focus_id(), "S.size");
    assert_eq!(session.buffer("S.size"), "10", "what the screen says now");
    assert_eq!(session.buffer("O.note"), "draft");
    assert!(session.is_dirty("O.note"));

    // the dialog the answer asks for opens, over the same edits
    answer("/task?id=1&_openDialog=D");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.focus_id(), "D.F.x");
    assert_eq!(session.buffer("O.note"), "draft");
    press(&mut session, &link, Key::Escape);

    answer("/task?id=2");
    focus(&mut session, &link, "S.size");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.buffer("O.note"), "", "another record");
}

/// `update-in-place="false"`: the save's screen is made anew, so nothing typed before it stays, as a one-time value on it must not.
#[test]
fn a_screen_that_opts_out_is_made_anew_after_a_save() {
    let opted_out = IN_PLACE_JSON.replacen(r#""title": "Task" }"#, r#""title": "Task", "updateInPlace": false }"#, 1);
    let (mut session, link) = started("/task?id=1", &[&opted_out]);
    let mut saved = TransitionOutcome::saved("Task saved");
    saved.screen_url = "/task?id=1".to_string();
    link.answer_transition("/task/save", saved);
    focus(&mut session, &link, "O.note");
    typed(&mut session, &link, "draft");
    focus(&mut session, &link, "S.size");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.path(), "/task");
    assert_eq!(session.message(), "Task saved");
    assert_eq!(session.buffer("O.note"), "");
}

/// A parameter the answer names with nothing in it is taken off the screen's (a review that is done), as the browser does; one it
/// does not name stays.
#[test]
fn a_save_in_place_takes_away_the_parameter_its_answer_names_with_nothing() {
    let (mut session, link) = started("/task?id=1&reviewId=R1&view=all", &[IN_PLACE_JSON]);
    let mut saved = TransitionOutcome::saved("Task saved");
    saved.screen_url = "/task?id=1".to_string();
    saved.parameters = map(&[("id", "1"), ("reviewId", ""), ("_openDialog", "")]);
    link.answer_transition("/task/save", saved);
    focus(&mut session, &link, "O.note");
    typed(&mut session, &link, "draft");
    focus(&mut session, &link, "S.size");
    press(&mut session, &link, Key::Enter);
    assert_eq!(session.parameters(), &map(&[("id", "1"), ("view", "all")]));
    assert_eq!(session.buffer("O.note"), "draft");
    assert!(session.dialogs_open().is_empty());
}

/// A save of a record's own screen is answered with that screen, where its default tab is shown: the tab is read again in place, by
/// the paths that open it. A default that a condition chose is this one only for the same parameters, and another tab is gone from.
#[test]
fn a_save_answered_with_the_screen_over_a_default_tab_is_in_place() {
    let tab = |name: &str, opened_from: &str| {
        let screen = format!(
            r#""screen": {{ "path": "/apps/app/Task/{name}", "pathList": ["apps", "app", "Task", "{name}"]{opened_from} }}"#
        );
        IN_PLACE_JSON.replacen(
            r#""screen": { "path": "/task", "title": "Task" }"#,
            &screen,
            1,
        )
    };
    let main = tab("Main", r#", "openedFrom": [{ "path": "/apps/app/Task" }]"#);
    let own = tab(
        "Own",
        r#", "openedFrom": [{ "path": "/apps/app/Task", "conditional": true }]"#,
    );
    let files = tab("Files", "");
    let header = r#"{"v":1,"screen":{"path":"/apps/app/Task","pathList":["apps","app","Task"]},"c":[]}"#;
    // where the screen is after a save there that is answered with the record's own screen, and what is left of the draft
    let after = |at: &str, answer: &str| {
        let (mut session, link) = started(at, &[header, &main, &own, &files]);
        let mut saved = TransitionOutcome::saved("Task saved");
        saved.screen_url = answer.to_string();
        link.answer_transition("/task/save", saved);
        focus(&mut session, &link, "O.note");
        typed(&mut session, &link, "draft");
        focus(&mut session, &link, "S.size");
        press(&mut session, &link, Key::Enter);
        (session.path().to_string(), session.buffer("O.note").to_string())
    };
    let stays = |path: &str| (path.to_string(), "draft".to_string());
    let (main, own) = ("/apps/app/Task/Main", "/apps/app/Task/Own");
    // the address the shared shell has for it, too
    assert_eq!(after("/apps/app/Task/Main?id=1", "/apps/app/Task?id=1"), stays(main));
    assert_eq!(
        after("/apps/app/Task/Main?id=1&list=2", "/qapps/app/Task?id=1"),
        stays(main)
    );
    assert_eq!(after("/apps/app/Task/Own?id=1", "/apps/app/Task?id=1"), stays(own));
    for (at, answer) in [
        ("/apps/app/Task/Main?id=1", "/apps/app/Task?id=2"),
        ("/apps/app/Task/Own?id=1", "/apps/app/Task?id=1&kind=b"),
        ("/apps/app/Task/Own?id=1&kind=b", "/apps/app/Task?id=1"),
        ("/apps/app/Task/Files?id=1", "/apps/app/Task?id=1"),
    ] {
        assert_ne!(after(at, answer).1, "draft", "{at} answered with {answer}");
    }
}
