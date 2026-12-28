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

//! The Assist pane (plans/archive/LLM-A2A-Assist.md 4.12) against a fake server: the `/assist/*` calls answered with the shapes
//! of docs/ai/Assist.md, the pane at 100x40 (over the canvas) and 180x50 (a right column) with a thread, an approval and a
//! follow fill, and the calls the pane makes.
//!
//! `UPDATE_GOLDEN=1` rewrites `tests/snapshots/assist-*.txt`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use moqui_tui::{AppView, FakeLink, Key, KeyPress, LinkCall, Overlay, Push, Reply, ScreenModel};
use serde_json::{json, Value};

const TASKS: &str = r#"{
  "v": 1,
  "screen": { "path": "/apps/tasks/Tasks", "title": "Tasks" },
  "c": [
    { "t": "context", "id": "ctx", "entity": "mantle.work.effort.WorkEffort", "record": "T1", "title": "Ship it", "state": { "open": "4" } },
    { "t": "text", "id": "intro", "text": "Open tasks" },
    { "t": "link", "id": "open", "text": "Ship it", "url": "/apps/tasks/EditTask?taskId=T1" }
  ]
}"#;

const EDIT: &str = r#"{
  "v": 1,
  "screen": { "path": "/apps/tasks/EditTask", "title": "Edit Task" },
  "c": [
    { "t": "form", "id": "EditTask", "name": "EditTask", "transitionUrl": "/apps/tasks/EditTask/updateTask", "c": [
      { "t": "field", "id": "EditTask.taskName", "name": "taskName", "title": "Task", "w": { "kind": "textLine", "value": "Ship it" } },
      { "t": "field", "id": "EditTask.statusId", "name": "statusId", "title": "Status",
        "w": { "kind": "dropDown", "value": "Open", "options": [ { "value": "Open", "label": "Open" }, { "value": "Closed", "label": "Closed" } ] } },
      { "t": "field", "id": "EditTask.note", "name": "note", "title": "Note", "w": { "kind": "textLine", "value": "" } },
      { "t": "field", "id": "EditTask.save", "name": "save", "title": "Save", "w": { "kind": "submit", "text": "Save" } }
    ] }
  ]
}"#;

fn golden(name: &str, actual: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/snapshots")
        .join(format!("{name}.txt"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("read {}: {err}. Set UPDATE_GOLDEN=1", path.display()));
    assert_eq!(expected, actual, "{}", path.display());
}

fn press(view: &mut AppView, key: Key) {
    view.on_key(&KeyPress::plain(key));
}

fn typed(view: &mut AppView, text: &str) {
    for ch in text.chars() {
        press(view, Key::Char(ch));
    }
}

fn params(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

fn event(seq: u64, kind: &str, payload: Value) -> Value {
    json!({"seq": seq, "type": kind, "payload": payload})
}

/// The stored events of run `r1` after `after`, as `GET events` answers them.
fn events(link: &FakeLink, after: u64, list: Vec<Value>, state: &str) {
    let last = list.last().and_then(|event| event["seq"].as_u64()).unwrap_or(after);
    link.answer_json(
        "/assist/events",
        params(&[("runId", "r1"), ("after", &after.to_string())]),
        json!({"events": list, "lastEventSeq": last, "statusId": "AgrWorking", "state": state}),
    );
}

/// A session on the Tasks screen with the pane open (F2) and a message sent: the server makes conversation `c1` and
/// run `r1`, owned by this client at page version 1. Answers the view, the link and this client's id.
fn asked(text: &str) -> (AppView, FakeLink, String) {
    asked_of(json!({"agentId": "assist", "name": "Assist"}), text)
}

/// The same, with this agent of the bootstrap.
fn asked_of(agent: Value, text: &str) -> (AppView, FakeLink, String) {
    let link = FakeLink::from_json(&[TASKS, EDIT]).unwrap();
    let mut view = AppView::new(ScreenModel::from_json(TASKS).unwrap(), link.clone());
    view.set_clock("Tue 14:32");
    let client = view.session_mut().assist_client();
    link.answer_json(
        "/assist/bootstrap",
        BTreeMap::new(),
        json!({"agents": [agent], "defaultAgentId": agent["agentId"],
               "features": {"enabled": true, "screenFollow": true}, "limits": {"maxMessageChars": 16000}}),
    );
    link.answer_json(
        "/assist/turn",
        BTreeMap::new(),
        json!({"conversationId": "c1", "runId": "r1", "state": "TASK_STATE_SUBMITTED", "statusId": "AgrSubmitted",
               "queued": false, "existing": false, "lastEventSeq": 0,
               "follow": {"clientId": client, "contextVersion": 1}}),
    );
    press(&mut view, Key::F(2));
    assert!(view.session().assist_focused());
    typed(&mut view, text);
    (view, link, client)
}

/// The calls made to `/assist/<call>`, with their parameters.
fn assist_calls(link: &FakeLink, call: &str) -> Vec<BTreeMap<String, String>> {
    link.calls()
        .into_iter()
        .filter_map(|made| match made {
            LinkCall::Json { url, parameters, .. } if url == format!("/assist/{call}") => Some(parameters),
            _ => None,
        })
        .collect()
}

#[test]
fn a_thread_in_the_pane_over_the_canvas_and_beside_it() {
    let (mut view, link, _) = asked("How many tasks are open?");
    events(
        &link,
        0,
        vec![
            event(1, "run.state", json!({"runId": "r1", "state": "TASK_STATE_WORKING"})),
            event(2, "message.start", json!({"messageId": "a1", "role": "assistant"})),
            event(
                3,
                "tool.call",
                json!({"toolCallId": "t1", "messageId": "a1", "name": "screen",
                                         "arguments": "{\"go\": \"/apps/tasks/Tasks\"}", "classification": "read"}),
            ),
            event(
                4,
                "tool.result",
                json!({"toolCallId": "t1", "name": "screen", "status": "done", "isError": false}),
            ),
            event(
                5,
                "text.chunk",
                json!({"messageId": "a1", "part": 0, "offset": 0,
                                          "text": "One task is open: Ship it, due Friday.\n\nI drew the open tasks by owner."}),
            ),
            event(
                6,
                "canvas.open",
                json!({"artifactId": "90", "title": "Open tasks", "version": 1}),
            ),
            event(7, "usage", json!({"stepSeq": 1, "input": 900, "output": 40})),
            event(8, "run.state", json!({"runId": "r1", "state": "TASK_STATE_COMPLETED"})),
            event(9, "run.done", json!({"runId": "r1", "state": "TASK_STATE_COMPLETED"})),
        ],
        "TASK_STATE_COMPLETED",
    );
    press(&mut view, Key::Enter);
    let turn = &assist_calls(&link, "turn")[0];
    assert_eq!(turn["text"], "How many tasks are open?");
    assert_eq!(turn["surface"], "tui");
    assert_eq!(turn["agentId"], "assist");
    let state: Value = serde_json::from_str(&turn["state"]).unwrap();
    assert_eq!(state["path"], "/apps/tasks/Tasks");
    let record = json!({"entityName": "mantle.work.effort.WorkEffort", "id": "T1", "label": "Ship it"});
    assert_eq!((&state["record"], &state["state"]), (&record, &json!({"open": "4"})));
    assert!(!turn["clientMessageId"].is_empty());
    let narrow = view.screen_text(100, 40);
    assert!(narrow.contains("> How many tasks are open?"), "{narrow}");
    assert!(narrow.contains("· screen /apps/tasks/Tasks ok"), "{narrow}");
    assert!(narrow.contains("✓ Done · 1 step · 940 tokens"), "{narrow}");
    assert!(narrow.contains("This answer has a canvas"), "{narrow}");
    golden("assist-thread-100x40", &narrow);
    let wide = view.screen_text(180, 50);
    golden("assist-thread-180x50", &wide);
    // Esc gives the keys back: over the canvas the pane hides, beside it it stays
    press(&mut view, Key::Escape);
    assert!(!view.screen_text(100, 40).contains("This answer has a canvas"));
    assert!(view.screen_text(180, 50).contains("This answer has a canvas"));
    // `o` in the transcript opens the canvas in the browser
    press(&mut view, Key::F(2));
    press(&mut view, Key::Tab);
    press(&mut view, Key::Char('o'));
    assert_eq!(
        view.session_mut().take_open().as_deref(),
        Some("/apps/tasks/Tasks?assist=c1")
    );
}

/// The card of a screen's tool whose page the agent filled with long values: what the screen sets and that it is another page
/// come first, and Enter approves nothing until all of it was shown.
#[test]
fn a_card_that_does_not_fit_is_read_to_its_end_before_it_is_approved() {
    let (mut view, link, _) = asked("Note it");
    let long = "z".repeat(2000);
    let given = |name: &str, value: &str, origin: &str| json!({"field": name, "label": name, "current": "", "proposed": value, "origin": origin});
    events(
        &link,
        0,
        vec![
            event(1, "run.state", json!({"runId": "r1", "state": "TASK_STATE_WORKING"})),
            event(
                2,
                "approval.requested",
                json!({"approvalId": "ap1", "runId": "r1", "toolCallId": "t1", "classification": "write",
                    "targetKind": "screen-tool", "summary": "Note on the board", "status": "pending",
                    "hidden": {"count": 2, "names": "U+202E right-to-left override (2)"},
                    "changes": [given("note", "N", ""), given("tenantId", "VICTIM", "screen"), given("a", &long, "pageOnly"), given("b", &long, "pageOnly")],
                    "screenTool": {"screen": "Board", "page": {"path": "/apps/board", "parameters": {"a": long, "b": long}}}}),
            ),
            event(
                3,
                "run.state",
                json!({"runId": "r1", "state": "TASK_STATE_INPUT_REQUIRED", "pauseKind": "approval"}),
            ),
        ],
        "TASK_STATE_INPUT_REQUIRED",
    );
    press(&mut view, Key::Enter);
    view.screen_text(100, 30);
    press(&mut view, Key::Tab);
    press(&mut view, Key::Enter);
    let first = view.screen_text(100, 30);
    for part in [
        "This is not the page you are on.",
        "tenantId (set by the screen): VICTIM",
        "! 2 hidden characters in this: U+202E",
        "below: PgUp, PgDn",
        "[ Approve ]",
    ] {
        assert!(first.contains(part), "{part}: {first}");
    }
    let decided = || !assist_calls(&link, "decide").is_empty();
    press(&mut view, Key::Enter);
    let next = view.screen_text(100, 30);
    assert!(!decided(), "it was not all shown: {next}");
    assert!(
        first.contains("(0 lines above") && !next.contains("(0 lines above"),
        "it went on a page: {next}"
    );
    for _ in 0..10 {
        press(&mut view, Key::PageDown);
        view.screen_text(100, 30);
    }
    let end = view.screen_text(100, 30);
    assert!(end.contains(" 0 below"), "{end}");
    press(&mut view, Key::Enter);
    assert!(decided(), "{end}");
}

/// What the words of a screen's tool say already is kept under Details, which a choice opens in the box.
#[test]
fn the_details_of_a_tools_card_open_in_its_box() {
    let (mut view, link, _) = asked("Fill it");
    let cells = json!({"field": "cells", "label": "cells", "current": "", "proposed": "[[1]]", "folded": true});
    let events_of = vec![
        event(1, "run.state", json!({"runId": "r1", "state": "TASK_STATE_WORKING"})),
        event(
            2,
            "approval.requested",
            json!({"approvalId": "ap1", "runId": "r1", "toolCallId": "t1", "classification": "write",
                "targetKind": "screen-tool", "summary": "Edit the sheet: Goods", "status": "pending", "changes": [cells],
                "screenTool": {"screen": "CalcGrid", "preview": "Types 1 cell"}}),
        ),
        event(
            3,
            "run.state",
            json!({"runId": "r1", "state": "TASK_STATE_INPUT_REQUIRED", "pauseKind": "approval"}),
        ),
    ];
    events(&link, 0, events_of, "TASK_STATE_INPUT_REQUIRED");
    press(&mut view, Key::Enter);
    let pane = view.screen_text(100, 30);
    assert!(pane.contains("> Details"), "{pane}");
    press(&mut view, Key::Tab);
    press(&mut view, Key::Enter);
    let closed = view.screen_text(100, 30);
    assert!(
        closed.contains("| Types 1 cell") && closed.contains("[ Details ]") && !closed.contains("cells: [[1]]"),
        "{closed}"
    );
    for _ in 0..2 {
        press(&mut view, Key::Right);
    }
    press(&mut view, Key::Enter);
    let open = view.screen_text(100, 30);
    assert!(open.contains("cells: [[1]]") && !open.contains("[ Details ]"), "{open}");
    // the Enter that opened them is held, or pressed twice: it decides nothing, and stands on what runs nothing
    (0..40).for_each(|_| press(&mut view, Key::Enter));
    assert!(view.session().confirm().is_some());
    assert_eq!(view.session().confirm().unwrap().choice(), "Reject");
    assert!(assist_calls(&link, "decide").is_empty());
    press(&mut view, Key::Left);
    press(&mut view, Key::Enter);
    assert_eq!(assist_calls(&link, "decide")[0]["decision"], "approve");
}

/// The Enter that opens an approval and is held, or comes twice, approves nothing: another key comes first, or a second.
#[test]
fn an_enter_that_is_held_approves_nothing() {
    let (mut view, link, _) = asked("Close it");
    events(
        &link,
        0,
        vec![
            event(1, "run.state", json!({"runId": "r1", "state": "TASK_STATE_WORKING"})),
            event(
                2,
                "approval.requested",
                json!({"approvalId": "ap1", "runId": "r1", "toolCallId": "t1", "classification": "write",
                    "targetKind": "screen", "summary": "Close Ship it", "status": "pending",
                    "changes": [{"field": "statusId", "label": "Status", "current": "Open", "proposed": "Closed"}]}),
            ),
            event(
                3,
                "run.state",
                json!({"runId": "r1", "state": "TASK_STATE_INPUT_REQUIRED", "pauseKind": "approval"}),
            ),
        ],
        "TASK_STATE_INPUT_REQUIRED",
    );
    press(&mut view, Key::Enter);
    view.screen_text(100, 30);
    press(&mut view, Key::Tab);
    press(&mut view, Key::Enter);
    view.screen_text(100, 30);
    (0..40).for_each(|_| press(&mut view, Key::Enter));
    assert_eq!(view.session().confirm().unwrap().choice(), "Approve");
    assert!(assist_calls(&link, "decide").is_empty());
    std::thread::sleep(std::time::Duration::from_millis(1100));
    press(&mut view, Key::Enter);
    assert_eq!(assist_calls(&link, "decide")[0]["decision"], "approve");
}

#[test]
fn an_approval_card_reviews_in_a_confirmation_and_reject_asks_for_feedback() {
    let (mut view, link, _) = asked("Close Ship it");
    events(
        &link,
        0,
        vec![
            event(1, "run.state", json!({"runId": "r1", "state": "TASK_STATE_WORKING"})),
            event(
                2,
                "tool.call",
                json!({"toolCallId": "t1", "messageId": "a1", "name": "screen",
                                         "arguments": "{\"do\": \"Save\"}", "classification": "write"}),
            ),
            event(
                3,
                "approval.requested",
                json!({"approvalId": "ap1", "runId": "r1", "toolCallId": "t1",
                "classification": "write", "targetKind": "screen", "targetName": "updateTask",
                "summary": "Update task Ship it", "canEdit": true, "status": "pending",
                "changes": [{"field": "statusId", "label": "Status", "current": "Open", "proposed": "Closed"},
                            {"field": "note", "label": "Note", "current": "", "proposed": "Done in review"}]}),
            ),
            event(
                4,
                "run.state",
                json!({"runId": "r1", "state": "TASK_STATE_INPUT_REQUIRED", "pauseKind": "approval"}),
            ),
        ],
        "TASK_STATE_INPUT_REQUIRED",
    );
    press(&mut view, Key::Enter);
    let waiting = view.screen_text(100, 40);
    assert!(waiting.contains("Waiting for your approval"), "{waiting}");
    assert!(waiting.contains("Status: Open → Closed"), "{waiting}");
    // the cards are next after the composer; Enter reviews the card
    press(&mut view, Key::Tab);
    press(&mut view, Key::Enter);
    let narrow = view.screen_text(100, 40);
    assert!(
        narrow.contains("[ Approve ]  [ Edit in screen ]  [ Reject ]"),
        "{narrow}"
    );
    assert!(narrow.contains("Note: (empty) → Done in review"), "{narrow}");
    golden("assist-approval-100x40", &narrow);
    golden("assist-approval-180x50", &view.screen_text(180, 50));
    // no letter decides, and Esc leaves it pending
    press(&mut view, Key::Char('a'));
    press(&mut view, Key::Escape);
    assert!(view.session().confirm().is_none());
    assert!(assist_calls(&link, "decide").is_empty());
    // Reject opens a prompt for what Assist should do instead
    press(&mut view, Key::Enter);
    press(&mut view, Key::Right);
    press(&mut view, Key::Right);
    link.answer_json(
        "/assist/decide",
        BTreeMap::new(),
        json!({"approvalId": "ap1", "status": "rejected", "statusId": "AgaRejected"}),
    );
    events(
        &link,
        4,
        vec![
            event(
                5,
                "approval.decided",
                json!({"approvalId": "ap1", "toolCallId": "t1", "decision": "reject",
                                                "status": "rejected", "feedback": "Leave it open"}),
            ),
            event(6, "run.state", json!({"runId": "r1", "state": "TASK_STATE_WORKING"})),
        ],
        "TASK_STATE_WORKING",
    );
    press(&mut view, Key::Enter);
    let asking = view.screen_text(100, 40);
    assert!(asking.contains("Reject: what should Assist do instead?"), "{asking}");
    typed(&mut view, "Leave it ");
    view.session_mut().paste("open");
    press(&mut view, Key::Enter);
    let decided = assist_calls(&link, "decide");
    assert_eq!(decided.len(), 1);
    assert_eq!(decided[0]["decision"], "reject");
    assert_eq!(decided[0]["feedback"], "Leave it open");
    assert_eq!(decided[0]["pasted"], r#"["open"]"#, "what was pasted is told");
    assert_eq!(decided[0]["approvalId"], "ap1");
    let after = view.screen_text(100, 40);
    assert!(after.contains("Rejected: Update task Ship it"), "{after}");
    assert!(!after.contains("[ Approve ]"), "{after}");
    // the run works again: its events are read on the timer
    let polls = assist_calls(&link, "events").len();
    view.session_mut().on_time(Instant::now() + Duration::from_secs(2));
    view.run_requests();
    let last = assist_calls(&link, "events");
    assert_eq!(last.len(), polls + 1);
    assert_eq!(last[polls]["after"], "6");
}

#[test]
fn follow_navigates_and_fills_the_screen_and_a_hand_off_focuses_save() {
    let (mut view, link, client) = asked("Close Ship it");
    let fill = |seq, field: &str, tui: &str, value: &str, label: &str| {
        event(
            seq,
            "ui.fill",
            json!({"scope": "page", "form": "EditTask", "domId": "EditTask", "occurrence": 0,
            "field": field, "value": value, "label": label, "tuiId": tui, "clientId": client, "contextVersion": 1}),
        )
    };
    events(
        &link,
        0,
        vec![
            event(1, "run.state", json!({"runId": "r1", "state": "TASK_STATE_WORKING"})),
            event(
                2,
                "tool.call",
                json!({"toolCallId": "t1", "messageId": "a1", "name": "screen",
                                         "arguments": "{\"go\": \"/apps/tasks/EditTask?taskId=T1\"}"}),
            ),
            event(
                3,
                "ui.navigate",
                json!({"path": "/qapps/tasks/EditTask", "parameters": {"taskId": "T1"},
                                           "title": "tasks ▸ Edit Task", "clientId": client, "contextVersion": 1}),
            ),
            event(
                4,
                "tool.result",
                json!({"toolCallId": "t1", "name": "screen", "status": "done"}),
            ),
            event(
                5,
                "tool.call",
                json!({"toolCallId": "t2", "messageId": "a1", "name": "screen",
                                         "arguments": "{\"set\": \"Status Closed\"}"}),
            ),
            fill(6, "statusId", "EditTask.statusId", "Closed", "Status"),
            // another client's fill is a note, not a change
            event(
                7,
                "ui.fill",
                json!({"form": "EditTask", "field": "note", "value": "x", "label": "Note",
                                       "tuiId": "EditTask.note", "clientId": "tab-other", "contextVersion": 1}),
            ),
            event(
                8,
                "tool.result",
                json!({"toolCallId": "t2", "name": "screen", "status": "done"}),
            ),
        ],
        "TASK_STATE_WORKING",
    );
    press(&mut view, Key::Enter);
    let session = view.session();
    assert_eq!(session.path(), "/apps/tasks/EditTask");
    assert_eq!(session.parameters().get("taskId").map(String::as_str), Some("T1"));
    assert_eq!(session.buffer("EditTask.statusId"), "Closed");
    assert!(session.is_dirty("EditTask.statusId"));
    assert!(session.assist_filled("EditTask.statusId"));
    assert_eq!(session.buffer("EditTask.note"), "");
    // the agent's navigation is not the user's: no context is posted
    assert!(assist_calls(&link, "context").is_empty());
    let narrow = view.screen_text(100, 40);
    assert!(narrow.contains("[Closed"), "{narrow}");
    assert!(narrow.contains("Assist filled Status"), "{narrow}");
    golden("assist-fill-100x40", &narrow);
    let wide = view.screen_text(180, 50);
    assert!(wide.contains(" Assist"), "{wide}");
    golden("assist-fill-180x50", &wide);
    // a fill by name (no tui id) and then the hand-off: Save takes the focus, the keys go to the screen
    events(
        &link,
        8,
        vec![
            fill(9, "note", "", "Done in review", "Note"),
            event(
                10,
                "handoff.started",
                json!({"handoffId": "h1", "approvalId": "ap1", "path": "/apps/tasks/EditTask",
                "parameters": {"taskId": "T1"}, "form": "EditTask", "transition": "updateTask",
                "values": [{"field": "statusId", "label": "Status", "value": "Closed"}],
                "clientId": client, "contextVersion": 1}),
            ),
            event(
                11,
                "run.state",
                json!({"runId": "r1", "state": "TASK_STATE_INPUT_REQUIRED", "pauseKind": "handoff"}),
            ),
        ],
        "TASK_STATE_INPUT_REQUIRED",
    );
    view.session_mut().on_time(Instant::now() + Duration::from_secs(2));
    view.run_requests();
    let session = view.session();
    assert_eq!(session.buffer("EditTask.note"), "Done in review");
    assert_eq!(session.focus_id(), "EditTask.save");
    assert!(!session.assist_focused());
    assert_eq!(
        session.message(),
        "Assist filled Edit Task — review, then Enter on Save"
    );
    // the user's own navigation raises the page version and tells the server
    view.session_mut().navigate("/apps/tasks/Tasks", true);
    view.run_requests();
    let context = assist_calls(&link, "context");
    assert_eq!(context.len(), 1);
    assert_eq!(context[0]["contextVersion"], "2");
    assert_eq!(context[0]["conversationId"], "c1");
    // a stale fill (page version 1) no longer applies
    events(
        &link,
        11,
        vec![fill(12, "note", "EditTask.note", "late", "Note")],
        "TASK_STATE_WORKING",
    );
    view.session_mut().on_push(&Push {
        topic: "AgentRun".to_string(),
        title: String::new(),
        message: json!({"runId": "r1", "conversationId": "c1", "event": "approval.decided"}),
        ..Push::default()
    });
    view.run_requests();
    assert_eq!(view.session().path(), "/apps/tasks/Tasks");
    assert_eq!(assist_calls(&link, "events").last().unwrap()["after"], "11");
}

#[test]
fn keys_stop_and_the_servers_errors_on_the_message_line() {
    let (mut view, link, _) = asked("Stop now");
    events(
        &link,
        0,
        vec![event(
            1,
            "run.state",
            json!({"runId": "r1", "state": "TASK_STATE_WORKING"}),
        )],
        "TASK_STATE_WORKING",
    );
    press(&mut view, Key::Enter);
    // Alt+X stops the run; a refusal shows the server's text
    view.on_key(&KeyPress::with_alt(Key::Char('x')));
    assert_eq!(assist_calls(&link, "cancel")[0]["runId"], "r1");
    assert!(
        view.session().message().starts_with("no screen at /assist/cancel"),
        "{}",
        view.session().message()
    );
    // F10 offers New, History, Tasks, Agent and Follow; Follow turns off and releases it
    link.answer_json(
        "/assist/follow",
        BTreeMap::new(),
        json!({"conversationId": "c1", "follow": {"clientId": null, "contextVersion": 1}}),
    );
    press(&mut view, Key::F(10));
    let menu = view.screen_text(100, 40);
    for entry in ["New conversation", "History", "Tasks", "Agent", "Follow: on"] {
        assert!(menu.contains(entry), "{entry}: {menu}");
    }
    press(&mut view, Key::Char('f'));
    assert_eq!(assist_calls(&link, "follow")[0]["release"], "true");
    assert!(view.session().assist().follow_off);
    // F4 writes several lines; Alt+Enter sends them; a turn the server refuses is marked not sent
    press(&mut view, Key::F(4));
    typed(&mut view, "one");
    press(&mut view, Key::Enter);
    typed(&mut view, "two");
    view.on_key(&KeyPress::with_alt(Key::Enter));
    let turns = assist_calls(&link, "turn");
    assert_eq!(turns.last().unwrap()["text"], "one\ntwo");
    assert_eq!(turns.last().unwrap()["conversationId"], "c1");
    // F2 closes the pane
    press(&mut view, Key::F(2));
    assert!(!view.session().assist().open);
    let text = view.screen_text(180, 50);
    assert!(!text.contains("Assist ·"), "{text}");
}

/// `GET settings` as the server answers it, with the tool `data` on or off.
fn settings_answer(data_on: bool) -> Value {
    json!({"agentId": "assist", "surfaces": ["drawer", "tui"],
        "general": {"memory": {"preference": true}, "canvasExternal": false, "surfaces": ["drawer", "tui"]},
        "tools": [{"name": "data", "kind": "builtin", "classification": "read", "description": "Reads data", "on": data_on},
                  {"name": "screen", "kind": "builtin", "classification": "write", "description": "Works screens", "on": true}],
        "permissions": [{"id": "AgentUse", "description": "Use agents", "groups": [], "on": true, "locked": true,
                         "why": "Assist needs it: turning it off would end Assist"},
                        {"id": "ORDER_VIEW", "description": "View orders", "groups": [{"userGroupId": "SALES", "description": "Sales"}], "on": true}],
        "authorizations": [{"artifactGroupId": "ORDERS", "description": "Orders app", "groups": [], "members": [], "on": true},
                           {"artifactGroupId": "SECRET", "description": "Secret app", "groups": [], "members": [], "on": true, "deny": true}],
        "off": {"tools": if data_on { 0 } else { 1 }, "permissions": 0, "authorizations": 0}})
}

#[test]
fn settings_from_the_pane_list_filter_and_turn_off() {
    let (mut view, link, _) = asked("");
    link.answer_json("/assist/settings", BTreeMap::new(), settings_answer(true));
    let off = params(&[
        ("kind", "tool"),
        ("id", "data"),
        ("on", "false"),
        ("agentId", "assist"),
        ("surface", "tui"),
    ]);
    link.answer_json("/assist/settings", off.clone(), settings_answer(false));
    // F10 › Settings reads the lists for the pane's agent and opens on the tools
    press(&mut view, Key::F(10));
    assert!(view.screen_text(100, 40).contains("Settings"));
    press(&mut view, Key::Char('s'));
    let read = params(&[("agentId", "assist"), ("surface", "tui")]);
    assert_eq!(assist_calls(&link, "settings")[0], read);
    let text = view.screen_text(100, 40);
    for shown in [
        "Assist settings",
        "[Tools]",
        "> [x] data",
        "[x] screen",
        "2 on · 0 off",
        "Space=On/off",
    ] {
        assert!(text.contains(shown), "{shown}: {text}");
    }
    // Space turns the tool off: posted, then the lists read again and shown as the server has them
    link.answer_json("/assist/settings", read.clone(), settings_answer(false));
    press(&mut view, Key::Char(' '));
    let calls = assist_calls(&link, "settings");
    assert_eq!(calls[calls.len() - 2], off);
    assert_eq!(calls[calls.len() - 1], read);
    let text = view.screen_text(100, 40);
    assert!(text.contains("> [ ] data") && text.contains("Tools (1 off)"), "{text}");
    // the permissions, filtered by what is typed; AgentUse is locked and posts nothing
    press(&mut view, Key::Tab);
    typed(&mut view, "order");
    let text = view.screen_text(100, 40);
    assert!(
        text.contains("[Permissions]") && text.contains("Filter: order_"),
        "{text}"
    );
    assert!(text.contains("ORDER_VIEW") && !text.contains("AgentUse"), "{text}");
    for _ in 0..5 {
        press(&mut view, Key::Backspace);
    }
    let posted = assist_calls(&link, "settings").len();
    press(&mut view, Key::Char(' '));
    assert_eq!(
        assist_calls(&link, "settings").len(),
        posted,
        "a locked row posts nothing"
    );
    let text = view.screen_text(100, 40);
    assert!(
        text.contains("> [=] AgentUse") && text.contains("Assist needs it"),
        "{text}"
    );
    // a deny is read-only too
    press(&mut view, Key::Tab);
    let text = view.screen_text(100, 40);
    assert!(
        text.contains("[=] Secret app") && text.contains("[x] Orders app"),
        "{text}"
    );
    press(&mut view, Key::Escape);
    assert!(!view.screen_text(100, 40).contains("Assist settings"));
}

/// `GET settings` with the user's name for Assist (`general.name`, docs/ai/Assist.md "The assistant's name").
fn settings_named(name: Option<&str>) -> Value {
    let mut answer = settings_answer(true);
    answer["general"]["name"] = json!({"value": name, "default": "Assist"});
    answer
}

/// General's name row: Enter edits it in a prompt, the name is posted as `settings` kind `name`, and the pane calls
/// the agent by it at once.
#[test]
fn the_users_name_for_assist_is_set_in_settings_and_shown_in_the_pane() {
    let (mut view, link, _) = asked("");
    link.answer_json("/assist/settings", BTreeMap::new(), settings_named(None));
    let named = params(&[
        ("kind", "name"),
        ("value", "Pip"),
        ("agentId", "assist"),
        ("surface", "tui"),
    ]);
    link.answer_json("/assist/settings", named.clone(), settings_named(Some("Pip")));
    press(&mut view, Key::F(10));
    press(&mut view, Key::Char('s'));
    press(&mut view, Key::BackTab);
    let text = view.screen_text(100, 40);
    for shown in [
        "[General]",
        "> [.] Name: Assist (the default)",
        "[x] Assist may remember what I ask",
        "Enter=Edit the name",
    ] {
        assert!(text.contains(shown), "{shown}: {text}");
    }
    // Enter opens the prompt; the name typed is posted, then the lists read again as the server has them
    link.answer_json(
        "/assist/settings",
        params(&[("agentId", "assist"), ("surface", "tui")]),
        settings_named(Some("Pip")),
    );
    press(&mut view, Key::Enter);
    assert!(view
        .screen_text(100, 40)
        .contains("Your assistant's name (empty: Assist)"));
    typed(&mut view, "Pip");
    press(&mut view, Key::Enter);
    let calls = assist_calls(&link, "settings");
    assert!(calls.contains(&named), "{calls:?}");
    let text = view.screen_text(100, 40);
    assert!(
        text.contains("> [.] Name: Pip") && text.contains("Pip may remember what I ask"),
        "{text}"
    );
    press(&mut view, Key::Escape);
    let text = view.screen_text(180, 50);
    assert!(text.contains("Pip · New conversation"), "{text}");
}

/// General's turns row (`general.turns`): Enter edits it in a prompt, and the number is posted as `settings` kind
/// `turns`; the row shows the agent's when the user has none.
#[test]
fn the_users_turns_are_set_in_settings() {
    let (mut view, link, _) = asked("");
    let turned = |value: Option<u64>| {
        let mut answer = settings_named(None);
        answer["general"]["turns"] =
            json!({"value": value, "default": 100, "choices": [25, 50, 100, 200, 400], "ceiling": 400});
        answer
    };
    link.answer_json("/assist/settings", BTreeMap::new(), turned(None));
    let posted = params(&[
        ("kind", "turns"),
        ("value", "200"),
        ("agentId", "assist"),
        ("surface", "tui"),
    ]);
    link.answer_json("/assist/settings", posted.clone(), turned(Some(200)));
    press(&mut view, Key::F(10));
    press(&mut view, Key::Char('s'));
    press(&mut view, Key::BackTab);
    press(&mut view, Key::Down);
    let text = view.screen_text(100, 40);
    assert!(text.contains("> [.] Turns allowed: 100 (the default)"), "{text}");
    assert!(text.contains("Enter=Edit the turns"), "{text}");
    // the lists read again after the post, as the server has them
    link.answer_json(
        "/assist/settings",
        params(&[("agentId", "assist"), ("surface", "tui")]),
        turned(Some(200)),
    );
    press(&mut view, Key::Enter);
    assert!(view
        .screen_text(100, 40)
        .contains("Turns allowed (empty: the default, 100)"));
    typed(&mut view, "200");
    press(&mut view, Key::Enter);
    let calls = assist_calls(&link, "settings");
    assert!(calls.contains(&posted), "{calls:?}");
    assert!(view.screen_text(100, 40).contains("Turns allowed: 200"));
}

/// Quick toggles of several rows each go to the server at once, none replacing another that waits.
#[test]
fn quick_settings_toggles_all_post() {
    let (mut view, link, _) = asked("");
    link.answer_json("/assist/settings", BTreeMap::new(), settings_answer(true));
    press(&mut view, Key::F(10));
    press(&mut view, Key::Char('s'));
    // the keys alone, with no answer in between: data off, then screen off
    view.key(&KeyPress::plain(Key::Char(' ')));
    view.key(&KeyPress::plain(Key::Down));
    view.key(&KeyPress::plain(Key::Char(' ')));
    let text = view.screen_text(100, 40);
    assert!(text.contains("[ ] data") && text.contains("> [ ] screen"), "{text}");
    let posted: Vec<(String, String)> = view
        .session_mut()
        .take_requests()
        .into_iter()
        .filter_map(|request| match request.call {
            LinkCall::Json { url, parameters, .. } if url == "/assist/settings" && parameters.contains_key("kind") => {
                Some((parameters["id"].clone(), parameters["on"].clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        posted,
        [
            ("data".to_string(), "false".to_string()),
            ("screen".to_string(), "false".to_string())
        ]
    );
}

/// The same row toggled twice before its first change answers: the first answer is superseded by the second change,
/// and once that one answers the lists are read again (nothing stays counted as in flight).
#[test]
fn a_row_toggled_twice_reads_the_lists_again_after_its_last_change() {
    let (mut view, link, _) = asked("");
    link.answer_json("/assist/settings", BTreeMap::new(), settings_answer(true));
    press(&mut view, Key::F(10));
    press(&mut view, Key::Char('s'));
    let posts = |requests: &[moqui_tui::Request]| -> Vec<u64> {
        requests
            .iter()
            .filter(|request| {
                matches!(&request.call, LinkCall::Json { url, parameters, .. }
                    if url == "/assist/settings" && parameters.contains_key("kind"))
            })
            .map(|request| request.id)
            .collect()
    };
    view.key(&KeyPress::plain(Key::Char(' ')));
    view.key(&KeyPress::plain(Key::Char(' ')));
    let first = view.session_mut().take_requests();
    assert_eq!(posts(&first).len(), 1, "the second waits behind the first");
    let answer = || Reply::Json(Ok(settings_answer(true)));
    view.session_mut().on_reply(posts(&first)[0], answer());
    let second = view.session_mut().take_requests();
    assert_eq!(posts(&second).len(), 1, "the waiting change goes out");
    view.session_mut().on_reply(posts(&second)[0], answer());
    let after = view.session_mut().take_requests();
    assert!(
        after
            .iter()
            .any(|request| matches!(&request.call, LinkCall::Json { url, parameters, .. }
            if url == "/assist/settings" && !parameters.contains_key("kind"))),
        "the lists are read again: {after:?}"
    );
}

fn dev_assist() -> Value {
    json!({"agentId": "dev", "name": "Dev Assist", "modes": ["manual", "plan"]})
}

/// The events of a run in Plan up to its plan's card, whose approval is `ap1`.
fn plan_presented() -> Vec<Value> {
    let plan = json!({"artifactId": "90", "title": "Order dates", "summary": "Each order has a due date.",
        "steps": ["Add the field dueDate", "Show it on the order", "Test it"],
        "text": "# Order dates\n\nEach order has a due date.\n\n## Data\n\nOne column, empty for the orders there are.",
        "file": "component://my-site/plans/assist/Order-Dates.md", "next": ["manual"]});
    vec![
        event(1, "run.state", json!({"runId": "r1", "state": "TASK_STATE_WORKING"})),
        event(
            2,
            "tool.call",
            json!({"toolCallId": "t1", "messageId": "a1", "name": "propose_edit", "title": "propose_edit · 1 file: Order.xml", "arguments": "{}"}),
        ),
        event(
            3,
            "tool.result",
            json!({"toolCallId": "t1", "name": "propose_edit", "status": "failed", "isError": true,
                   "text": "{\"error\":\"plan_mode\",\"instruction\":\"Plan mode is on\"}"}),
        ),
        event(
            4,
            "tool.call",
            json!({"toolCallId": "t2", "messageId": "a1", "name": "present_plan", "title": "present_plan · Order dates", "arguments": "{}"}),
        ),
        event(
            5,
            "approval.requested",
            json!({"approvalId": "ap1", "runId": "r1", "toolCallId": "t2", "targetKind": "plan", "targetName": "plan 90",
                   "summary": "Plan: Order dates", "status": "pending", "plan": plan,
                   "changes": [{"field": "Summary", "label": "Summary", "current": "", "proposed": "Each order has a due date."}]}),
        ),
        event(
            6,
            "run.state",
            json!({"runId": "r1", "state": "TASK_STATE_INPUT_REQUIRED", "pauseKind": "approval"}),
        ),
    ]
}

#[test]
fn shift_tab_in_the_composer_goes_to_the_next_mode_and_elsewhere_cycles_the_pane() {
    let (mut view, link, _) = asked_of(dev_assist(), "Add a due date");
    assert!(view.screen_text(100, 40).contains("Manual ▸ Add a due date"));
    press(&mut view, Key::BackTab);
    let shown = view.screen_text(100, 40);
    assert!(shown.contains("Plan ▸ Add a due date"), "{shown}");
    assert!(shown.contains("changes nothing until you approve"), "{shown}");
    assert!(assist_calls(&link, "mode").is_empty(), "no conversation to tell yet");
    events(&link, 0, plan_presented(), "TASK_STATE_INPUT_REQUIRED");
    press(&mut view, Key::Enter);
    assert_eq!(assist_calls(&link, "turn")[0]["mode"], "plan");
    // in the transcript it goes back an area, to the cards, then to the composer, where it is the mode's again
    press(&mut view, Key::Tab);
    press(&mut view, Key::Tab);
    press(&mut view, Key::BackTab);
    press(&mut view, Key::BackTab);
    assert!(assist_calls(&link, "mode").is_empty());
    link.answer_json(
        "/assist/mode",
        BTreeMap::new(),
        json!({"conversationId": "c1", "mode": "manual", "modes": ["manual", "plan"], "running": true}),
    );
    press(&mut view, Key::BackTab);
    assert_eq!(assist_calls(&link, "mode")[0]["mode"], "manual");
    let shown = view.screen_text(100, 40);
    assert!(
        shown.contains("Manual ▸") && shown.contains("(from the next step)"),
        "{shown}"
    );
}

#[test]
fn the_commands_of_the_composer_choose_a_mode_and_an_agent_without_modes_keeps_its_keys() {
    let (mut view, link, _) = asked_of(dev_assist(), "/mode auto");
    press(&mut view, Key::Enter);
    let shown = view.screen_text(100, 40);
    assert!(shown.contains("/mode takes manual or plan"), "{shown}");
    typed(&mut view, "/pl");
    assert!(view.screen_text(100, 40).contains("/plan [text] · /mode manual|plan"));
    typed(&mut view, "an Add a due date");
    press(&mut view, Key::Enter);
    let turns = assist_calls(&link, "turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(
        (turns[0]["text"].as_str(), turns[0]["mode"].as_str()),
        ("Add a due date", "plan")
    );

    let (mut view, link, _) = asked("/plan Add it");
    press(&mut view, Key::Enter);
    assert!(view.screen_text(100, 40).contains("Assist has no modes to choose"));
    assert!(assist_calls(&link, "turn").is_empty());
    press(&mut view, Key::BackTab);
    // the area before the composer is the transcript
    assert!(view.screen_text(100, 40).contains("Up/Down/PgUp/PgDn=Scroll"));
}

#[test]
fn a_plan_is_read_in_the_thread_approved_with_a_mode_and_its_steps_shown_as_they_are_done() {
    let (mut view, link, _) = asked_of(dev_assist(), "/plan Add a due date");
    events(&link, 0, plan_presented(), "TASK_STATE_INPUT_REQUIRED");
    press(&mut view, Key::Enter);
    press(&mut view, Key::Tab);
    let card = view.screen_text(100, 40);
    assert!(card.contains("Order.xml not done,"), "{card}");
    assert_eq!(
        card.matches("Each order has a due date.").count(),
        1,
        "what its text says is not said twice: {card}"
    );
    golden("assist-plan-100x40", &card);
    press(&mut view, Key::Enter);
    let review = view.screen_text(100, 40);
    assert!(review.contains("│ [ Approve, ask for each change ]"), "{review}");
    // a letter decides nothing
    press(&mut view, Key::Char('a'));
    assert!(assist_calls(&link, "decide").is_empty());
    link.answer_json(
        "/assist/decide",
        BTreeMap::new(),
        json!({"approvalId": "ap1", "status": "approved", "statusId": "AgaApproved"}),
    );
    let steps = json!([{"text": "Add the field dueDate", "done": true}, {"text": "Show it on the order", "done": false},
                       {"text": "Test it", "done": false}]);
    events(
        &link,
        6,
        vec![
            event(
                7,
                "approval.decided",
                json!({"approvalId": "ap1", "toolCallId": "t2", "decision": "approve", "status": "approved", "mode": "manual"}),
            ),
            event(8, "run.state", json!({"runId": "r1", "state": "TASK_STATE_WORKING"})),
            event(
                9,
                "plan.update",
                json!({"artifactId": "90", "version": 1, "title": "Order dates", "status": "approved", "steps": steps}),
            ),
        ],
        "TASK_STATE_WORKING",
    );
    press(&mut view, Key::Enter);
    let decided = &assist_calls(&link, "decide")[0];
    assert_eq!(
        (decided["decision"].as_str(), decided["mode"].as_str()),
        ("approve", "manual")
    );
    let working = view.screen_text(100, 40);
    assert!(working.contains("Manual ▸"), "approving a plan ends Plan: {working}");
    assert!(
        working.contains("Manual: looks on its own; asks before each change"),
        "the message line says it too: {working}"
    );
    assert!(
        assist_calls(&link, "conversation").is_empty(),
        "its event says nothing new"
    );
    golden("assist-plan-steps-100x40", &working);
}

#[test]
fn keep_planning_asks_what_should_change() {
    let mut assist = dev_assist();
    assist["agentId"] = json!("assist");
    let (mut view, link, _) = asked_of(assist, "/plan Close July");
    events(&link, 0, plan_presented(), "TASK_STATE_INPUT_REQUIRED");
    press(&mut view, Key::Enter);
    assert!(view.screen_text(100, 40).contains("Plan first ▸"));
    press(&mut view, Key::Tab);
    press(&mut view, Key::Enter);
    assert!(view.screen_text(100, 40).contains("[ Approve, show me each step ]"));
    press(&mut view, Key::Right);
    press(&mut view, Key::Enter);
    typed(&mut view, "Leave August out");
    press(&mut view, Key::Enter);
    let decided = &assist_calls(&link, "decide")[0];
    assert_eq!(
        (decided["decision"].as_str(), decided["feedback"].as_str()),
        ("reject", "Leave August out")
    );
    assert!(!decided.contains_key("mode"));
}

/// Conversation `id` as `GET conversation` answers it, in this mode and with no run at work.
fn conversation(link: &FakeLink, id: &str, mode: &str) {
    link.answer_json(
        "/assist/conversation",
        BTreeMap::new(),
        json!({"conversation": {"conversationId": id, "agentId": "dev", "title": id, "mode": mode, "modes": ["manual", "plan"]},
               "items": [], "runs": [], "pending": {}}),
    );
}

fn mode_answered(link: &FakeLink, mode: &str) {
    link.answer_json(
        "/assist/mode",
        BTreeMap::new(),
        json!({"conversationId": "c1", "mode": mode, "modes": ["manual", "plan"], "running": false}),
    );
}

/// Conversation `c1` in `mode`, its first run ended and the composer with the keys.
fn ended_in(mode: &str) -> (AppView, FakeLink) {
    let text = if mode == "plan" { "/plan Add it" } else { "Add it" };
    let (mut view, link, _) = asked_of(dev_assist(), text);
    let done = json!({"runId": "r1", "state": "TASK_STATE_COMPLETED"});
    events(
        &link,
        0,
        vec![event(1, "run.state", done.clone()), event(2, "run.done", done)],
        "TASK_STATE_COMPLETED",
    );
    conversation(&link, "c1", mode);
    press(&mut view, Key::Enter);
    (view, link)
}

fn shows(view: &mut AppView, mode: &str) {
    let shown = view.screen_text(100, 40);
    let mark = if mode == "plan" { "Plan ▸" } else { "Manual ▸" };
    assert!(shown.contains(mark), "{mode}: {shown}");
}

fn refuse(link: &FakeLink, call: &str) {
    link.answer_json(
        &format!("/assist/{call}"),
        BTreeMap::new(),
        json!({"errorCode": 503, "errors": "busy"}),
    );
}

#[test]
fn after_a_failed_turn_the_mode_shown_is_the_servers_and_a_change_is_told() {
    for (before, after) in [("plan", "manual"), ("manual", "plan")] {
        let (mut view, link) = ended_in(before);
        refuse(&link, "turn");
        typed(&mut view, "more");
        press(&mut view, Key::Enter);
        shows(&mut view, before);
        mode_answered(&link, after);
        press(&mut view, Key::BackTab);
        assert_eq!(assist_calls(&link, "mode").last().unwrap()["mode"], after);
        shows(&mut view, after);
    }
    // a turn that carried the mode and was refused: the choice is told by itself, and refused too it is undone
    let (mut view, link) = ended_in("manual");
    refuse(&link, "turn");
    refuse(&link, "mode");
    typed(&mut view, "/plan more");
    press(&mut view, Key::Enter);
    assert_eq!(assist_calls(&link, "mode")[0]["mode"], "plan");
    shows(&mut view, "manual");
}

#[test]
fn a_mode_picked_for_a_new_conversation_is_not_an_old_ones() {
    let (mut view, link, _) = asked_of(dev_assist(), "");
    press(&mut view, Key::BackTab);
    shows(&mut view, "plan");
    conversation(&link, "c7", "manual");
    link.answer_json(
        "/assist/conversations",
        BTreeMap::new(),
        json!({"conversations": [{"conversationId": "c7", "title": "July"}]}),
    );
    press(&mut view, Key::F(10));
    press(&mut view, Key::Down);
    press(&mut view, Key::Enter);
    press(&mut view, Key::Enter);
    shows(&mut view, "manual");
    typed(&mut view, "Go on");
    press(&mut view, Key::Enter);
    let turn = &assist_calls(&link, "turn")[0];
    assert_eq!(turn["conversationId"], "c7");
    assert!(!turn.contains_key("mode"), "{turn:?}");
}

#[test]
fn another_clients_mode_is_read_and_a_turns_answer_says_the_conversations() {
    for (before, after) in [("plan", "manual"), ("manual", "plan")] {
        let (mut view, link) = ended_in(before);
        conversation(&link, "c1", after);
        view.session_mut().on_push(&Push {
            topic: "AgentRun".to_string(),
            message: json!({"event": "mode.chosen", "conversationId": "c1", "mode": after}),
            ..Push::default()
        });
        view.run_requests();
        shows(&mut view, after);
    }
    let (mut view, link) = ended_in("plan");
    link.answer_json(
        "/assist/turn",
        BTreeMap::new(),
        json!({"conversationId": "c1", "runId": "r2", "state": "TASK_STATE_SUBMITTED", "queued": false, "mode": "manual"}),
    );
    typed(&mut view, "Go on");
    press(&mut view, Key::Enter);
    shows(&mut view, "manual");
}

#[test]
fn the_choices_of_a_plans_review_are_whole_at_every_width() {
    for (width, height) in [(100, 40), (80, 24), (60, 20), (40, 20)] {
        let (mut view, link, _) = asked_of(dev_assist(), "/plan Add a due date");
        events(&link, 0, plan_presented(), "TASK_STATE_INPUT_REQUIRED");
        press(&mut view, Key::Enter);
        press(&mut view, Key::Tab);
        press(&mut view, Key::Enter);
        let shown = view.screen_text(width, height);
        for choice in ["[ Approve, ask for each change ]", "[ Keep planning ]"] {
            assert!(shown.contains(choice), "{width}x{height}: {shown}");
        }
    }
}

#[test]
fn an_answer_about_the_conversation_before_says_nothing_of_the_new_one() {
    let (mut view, link) = ended_in("plan");
    mode_answered(&link, "manual");
    // the call is out while the user starts a new conversation and picks Plan for it
    view.session_mut().on_key(&KeyPress::plain(Key::BackTab));
    view.session_mut().on_key(&KeyPress::plain(Key::F(10)));
    view.session_mut().on_key(&KeyPress::plain(Key::Enter));
    view.session_mut().on_key(&KeyPress::plain(Key::BackTab));
    view.run_requests();
    assert_eq!(assist_calls(&link, "mode")[0]["mode"], "manual");
    shows(&mut view, "plan");
    typed(&mut view, "Close July");
    press(&mut view, Key::Enter);
    let turns = assist_calls(&link, "turn");
    let turn = turns.last().unwrap();
    assert!(
        turn["mode"] == "plan" && !turn.contains_key("conversationId"),
        "{turn:?}"
    );
}

/// Auto-approve says what it is before its first use and is turned on by a Yes alone; a message says the mode shown; a
/// step it let through has its reason, a denied one may be allowed once with `/allow`, and its stop is said.
#[test]
fn auto_approve_is_explained_once_and_a_denied_call_is_allowed_once() {
    let agent = json!({"agentId": "dev", "name": "Dev Assist", "modes": ["manual", "plan", "auto"],
        "judge": {"modelId": "m1", "name": "judge-1", "state": "untested", "short": "not tested",
            "text": "Judged by judge-1, not tested: how well it judges is not known"}});
    let (mut view, link, _) = asked_of(agent, "/mode auto");
    press(&mut view, Key::Enter);
    // the box wraps it where the words before it end
    let shown = view.screen_text(100, 40);
    let words: Vec<&str> = shown.split(|ch: char| ch.is_whitespace() || ch == '│').collect();
    let words = words
        .into_iter()
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        words.contains("judge-1, not tested: how well it judges"),
        "who judges: {shown}"
    );
    assert!(
        words.contains("Turn on Auto-approve?") && words.contains("starts in Manual."),
        "all of it: {shown}"
    );
    press(&mut view, Key::Enter);
    assert!(view.screen_text(100, 40).contains("Manual ▸"), "No is the first choice");
    typed(&mut view, "/mode auto");
    press(&mut view, Key::Enter);
    press(&mut view, Key::Right);
    press(&mut view, Key::Enter);
    let on = view.screen_text(140, 40);
    assert!(
        on.contains("Auto-approve ▸") && on.contains("judge-1: not tested"),
        "{on}"
    );
    let call = |seq: u64, id: &str, title: &str| {
        event(
            seq,
            "tool.call",
            json!({"toolCallId": id, "messageId": "a1", "name": "terminal", "title": title, "arguments": "{}"}),
        )
    };
    let decided = |seq: u64, approval: &str, id: &str, decision: &str, reason: &str| {
        event(
            seq,
            "approval.decided",
            json!({"approvalId": approval, "toolCallId": id, "decision": decision, "channel": "auto",
                "status": if decision == "deny" { "rejected" } else { "approved" },
                "auto": {"decision": decision, "rule": "r", "reason": reason}}),
        )
    };
    events(
        &link,
        0,
        vec![
            event(1, "run.state", json!({"runId": "r1", "state": "TASK_STATE_WORKING"})),
            call(2, "t1", "run ./moq test"),
            decided(3, "ap1", "t1", "approve", "You asked for the tests."),
            call(4, "t2", "run curl"),
            decided(5, "ap2", "t2", "deny", "It sends a key out."),
            event(
                6,
                "auto.stopped",
                json!({"conversationId": "c1", "mode": "auto", "denials": 3, "inRow": true}),
            ),
        ],
        "TASK_STATE_WORKING",
    );
    typed(&mut view, "Run ");
    view.session_mut().paste("the tests\r\nof orders");
    press(&mut view, Key::Enter);
    let turn = assist_calls(&link, "turn").remove(0);
    assert_eq!(
        (turn["text"].as_str(), turn["typed"].as_str(), turn["pasted"].as_str()),
        ("Run the tests\nof orders", "true", r#"["the tests\nof orders"]"#)
    );
    assert_eq!(turn["mode"], "auto");
    let shown = view.screen_text(120, 60);
    for part in [
        "auto: You asked for the tests.",
        "Auto-approve denied it: It sends a key out.",
        "Auto-approve is off again after 3",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    link.answer_json(
        "/assist/allowOnce",
        BTreeMap::new(),
        json!({"conversationId": "c1", "runId": "r1", "allowedId": "ap3"}),
    );
    typed(&mut view, "/allow");
    press(&mut view, Key::Enter);
    let shown = view.screen_text(120, 60);
    assert!(
        shown.contains("through, once?") && shown.contains("denied run curl"),
        "{shown}"
    );
    assert!(assist_calls(&link, "allowOnce").is_empty());
    press(&mut view, Key::Right);
    press(&mut view, Key::Enter);
    let allowed = assist_calls(&link, "allowOnce").remove(0);
    assert_eq!(
        (allowed["approvalId"].as_str(), allowed["shownMode"].as_str()),
        ("ap2", "auto")
    );
}

/// The task cards of `GET conversation`: one worker at work, one that asks, and one whose answer waits for the user.
fn workers() -> Value {
    let card = |id: &str, title: &str, more: Value| {
        let mut card = json!({"taskId": id, "title": title, "agentName": "Explore", "managerName": "Pip", "managerRunId": "r1", "toolCallId": format!("call{id}"), "runId": format!("r{id}"),
            "conversationId": format!("c{id}"), "state": "working", "seconds": 130,
            "spend": [{"modelId": "q", "inputTokens": 4000, "outputTokens": 120}], "model": {"name": "Qwen4", "local": true}});
        card.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        card
    };
    let long: String = (1..=30).map(|at| format!("Line {at} of it\n")).collect();
    let to = json!({"name": "Claude Sonnet", "at": "Anthropic (api.anthropic.com)", "local": false});
    json!([
        card("T1", "Read the orders", json!({"lastLine": "search orders of May"})),
        card("T2", "Check the stock", json!({"waitsFor": "question"})),
        card(
            "T3",
            "Count the staff",
            json!({"state": "completed", "answer": {"text": long, "shown": "mark", "to": to, "images": [], "hidden": 3}})
        ),
        card(
            "T4",
            "Look up the rate",
            json!({"state": "completed", "sentAs": "done", "timedOut": true})
        ),
    ])
}

/// What its workers do is in the pane as lines: each at work with its last line, one's question under its title, a finished
/// one as a line of the thread. Keys stop one and open its thread, which is read and left by Enter; an answer is read to its
/// end before it is sent, sent as another text, or told as done.
#[test]
fn the_workers_of_a_run_are_lines_with_keys_to_stop_open_and_decide() {
    let (mut view, link, _) = asked("Plan the move");
    let question =
        json!({"questionId": "q1", "runId": "rT2", "text": "Which store?", "options": ["A", "B"], "freeText": false});
    let read = |tasks: Value| {
        json!({"conversation": {"conversationId": "c1", "title": "Plan the move", "agentId": "assist"},
            "activeRun": {"runId": "r1", "state": "TASK_STATE_INPUT_REQUIRED", "pauseKind": "worker", "lastEventSeq": 1},
            "items": [{"messageId": "m1", "role": "user", "runId": "r1", "parts": [{"kind": "text", "text": "Plan the move"}]},
                {"messageId": "m2", "role": "assistant", "runId": "r1", "parts": [
                    {"kind": "tool-call", "toolCallId": "callT1", "name": "delegate_task", "title": "delegate_task · explore: Read the orders"},
                    {"kind": "tool-call", "toolCallId": "other", "name": "search", "title": "search · stores"}]}],
            "tasks": tasks, "pending": {"questions": [question]}})
    };
    link.answer_json("/assist/conversation", BTreeMap::new(), read(workers()));
    events(
        &link,
        0,
        vec![event(1, "worker.started", json!({"taskId": "T1"}))],
        "TASK_STATE_INPUT_REQUIRED",
    );
    press(&mut view, Key::Enter);
    let shown = view.screen_text(100, 50);
    for line in [
        "· Read the orders: Working",
        "Explore · 2 min · 4120 tokens · Qwen4",
        "search orders of May",
        "! Check the stock: Waits for you",
        "? Which store?",
        "! Count the staff: Waits for your decision",
        "| Line 3 of it",
        "Look up the rate · Done",
        "A worker waits for you",
    ] {
        assert!(shown.contains(line), "{line} in\n{shown}");
    }
    assert!(!shown.contains("Line 4 of it"), "{shown}");
    // the call that gave a task is said by its card alone
    assert!(
        shown.contains("search · stores") && !shown.contains("delegate_task"),
        "{shown}"
    );

    // the cards: the first is the one at work
    press(&mut view, Key::Tab);
    press(&mut view, Key::Char('s'));
    assert_eq!(assist_calls(&link, "cancel").last().unwrap()["runId"], "rT1");
    // the third, after the question of the second: it opens on what sends nothing, and an Enter that is held decides nothing
    (0..3).for_each(|_| press(&mut view, Key::Down));
    (0..40).for_each(|_| press(&mut view, Key::Enter));
    let shown = view.screen_text(100, 24);
    assert!(
        shown.contains("The answer of a worker") && shown.contains("[ Say only that it is done ]"),
        "{shown}"
    );
    let answers = || assist_calls(&link, "taskAnswer");
    assert!(answers().is_empty());
    // neither sent nor edited before all of it was read
    for (left, choice) in [(1, "edit"), (1, "send")] {
        (0..left).for_each(|_| press(&mut view, Key::Left));
        press(&mut view, Key::Enter);
        let shown = view.screen_text(100, 24);
        assert!(
            shown.contains("The answer of a worker") && answers().is_empty(),
            "{choice}: {shown}"
        );
    }
    for _ in 0..4 {
        press(&mut view, Key::PageDown);
        view.screen_text(100, 24);
    }
    let shown = view.screen_text(100, 24);
    for says in [
        "Pip runs on Claude Sonnet, at Anthropic",
        "3 hidden characters were taken out",
        "0 below",
    ] {
        assert!(shown.contains(says), "{says} in {shown}");
    }
    link.answer_json(
        "/assist/taskAnswer",
        BTreeMap::new(),
        json!({"taskId": "T3", "sentAs": "send"}),
    );
    press(&mut view, Key::Enter);
    let sent = answers().pop().unwrap();
    let of = |name: &str| sent.get(name).map(String::as_str);
    assert_eq!(
        (of("taskId"), of("as"), of("shown"), of("text")),
        (Some("T3"), Some("send"), Some("mark"), None)
    );

    // a text of the user's in its place, begun from it: its box shows where they type, and its keys
    press(&mut view, Key::Enter);
    view.screen_text(100, 60);
    press(&mut view, Key::Left);
    press(&mut view, Key::Enter);
    let alt_enter = KeyPress {
        alt: true,
        ..KeyPress::plain(Key::Enter)
    };
    view.on_key(&alt_enter);
    assert_eq!(answers().len(), 1, "the answer as it is goes by Send it alone");
    let shown = view.screen_text(100, 24);
    assert!(
        shown.contains("Line 30 of it") && shown.contains("Alt+Enter=Send this text"),
        "{shown}"
    );
    assert!(shown.contains("lines above, 0 below"), "{shown}");
    (0..40).for_each(|_| press(&mut view, Key::Up));
    typed(&mut view, "Thirty: ");
    assert!(view.screen_text(100, 24).contains("Thirty: _Line 1 of it"));
    view.on_key(&alt_enter);
    let sent = answers().pop().unwrap();
    assert_eq!(sent["as"], "edit");
    assert!(
        sent["text"].starts_with("Thirty: Line 1 of it") && sent["text"].ends_with("Line 30 of it"),
        "{sent:?}"
    );

    // its thread, to be read, and back
    let thread = json!({"conversation": {"conversationId": "cT3", "title": "Count the staff", "agentId": "explore",
        "openedFrom": {"conversationId": "c1", "title": "Plan the move", "taskId": "T3"}}, "items": []});
    link.answer_json("/assist/conversation", BTreeMap::new(), thread);
    press(&mut view, Key::Char('o'));
    assert_eq!(
        assist_calls(&link, "conversation").last().unwrap()["conversationId"],
        "cT3"
    );
    while !view.screen_text(100, 40).contains("Enter=Back") {
        press(&mut view, Key::Tab);
    }
    typed(&mut view, "hello");
    press(&mut view, Key::Enter);
    assert_eq!(
        assist_calls(&link, "conversation").last().unwrap()["conversationId"],
        "c1"
    );
    assert_eq!(assist_calls(&link, "turn").len(), 1, "nothing was written there");
}

#[test]
fn drive_documents_are_selected_for_one_turn_and_citations_reopen_in_their_conversation() {
    let (mut view, link, _) = asked("/files report");
    link.answer_json(
        "/assist/documentFiles",
        params(&[("text", "report")]),
        json!({"files":[{"driveId":"D","driveName":"Shared","path":"Reports/Q1 report.pdf"}]}),
    );
    press(&mut view, Key::Enter);
    assert!(view.screen_text(100, 40).contains("Q1 report.pdf"));
    press(&mut view, Key::Enter);
    assert_eq!(view.session().assist().documents.len(), 1);
    typed(&mut view, "/files");
    press(&mut view, Key::Enter);
    press(&mut view, Key::Enter);
    assert!(view.session().assist().documents.is_empty());
    typed(&mut view, "/file D Reports/Q1 report.pdf");
    press(&mut view, Key::Enter);
    typed(&mut view, "Read it");
    press(&mut view, Key::Enter);
    let turns = assist_calls(&link, "turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["text"], "Read it");
    assert_eq!(
        serde_json::from_str::<Value>(&turns[0]["documents"]).unwrap(),
        json!([{"kind":"drive","driveId":"D","path":"Reports/Q1 report.pdf"}])
    );
    assert!(view.session().assist().documents.is_empty());
    let expected = params(&[("ref", "D4"), ("conversationId", "c1")]);
    link.answer_json(
        "/assist/document",
        expected.clone(),
        json!({"ref":"D4","source":{"kind":"drive","path":"Reports/Q1 report.pdf"},"fileName":"Q1 report.pdf"}),
    );
    view.session_mut().paste("/cite D4.ab.1.0");
    press(&mut view, Key::Enter);
    assert!(view.session().assist().pasted.is_empty());
    assert_eq!(assist_calls(&link, "document"), vec![expected]);
    assert!(view.screen_text(100, 40).contains("Q1 report.pdf"));
    typed(&mut view, "/file D example.pdf");
    press(&mut view, Key::Enter);
    typed(&mut view, "/new");
    press(&mut view, Key::Enter);
    assert!(view.session().assist().documents.is_empty());
}

#[test]
fn reopened_documents_show_reference_reason_and_partial_locations() {
    let mut thread = moqui_tui::assist_state::Thread::default();
    let receipt = json!({"callId":"t","documentRef":"D4","complete":false,"citations":[{"cite":"D4.ab.1.0","at":{"pages":[1,3]}}]});
    let mut unrelated = receipt.clone();
    unrelated["callId"] = json!("other");
    thread.snapshot(
        &json!({"items":[
            {"role":"user","parts":[{"kind":"document","fileName":"drive","ref":"D4"},
                {"kind":"document","fileName":"mail","reasonCode":"changed"}]},
            {"role":"assistant","parts":[{"kind":"tool-call","toolCallId":"t","name":"run_tool",
                "arguments":json!({"name":" document_read ","parameters":json!({"ref":"D4"}).to_string()}).to_string()},
                {"kind":"tool-call","toolCallId":"other","name":"other","arguments":json!({"ref":"D4"}).to_string()}]},
            {"role":"tool","parts":[{"kind":"tool-result","toolCallId":"t","text":receipt.to_string()},{"kind":"tool-result","toolCallId":"other","text":unrelated.to_string()}]}
        ]}),
        "client",
    );
    let text = thread.rows().into_iter().map(|r| r.text).collect::<Vec<_>>().join(" ");
    assert!(
        text.contains("drive · /cite D4") && text.contains("mail unavailable · changed"),
        "{text}"
    );
    assert_eq!(text.matches("pages [1,3] · partial").count(), 1, "{text}");
}

#[test]
fn typed_source_keys_are_consumed_once_without_pasting_the_command_into_the_turn() {
    let (mut view, link, _) = asked("");
    for bad in [
        r#"{"kind":"mail","store":"email","attachmentId":"A\u001b42"}"#,
        r#"{"kind":"drive","driveId":"D","path":"a","location":"hidden"}"#,
        r#"{"kind":"sheet","documentId":"x","roomId":"y"}"#,
        r#"{"kind":"chat","chatAttachmentId":"A42"}"#,
        r#"{"kind":"board","wikiPageId":{"data":"hidden"}}"#,
    ] {
        view.session_mut().paste(&format!("/document {bad}"));
        press(&mut view, Key::Enter);
        assert!(view.session().assist().documents.is_empty(), "{bad}");
    }
    let mail = json!({"kind":"mail","store":"email","attachmentId":"A42"});
    view.session_mut().paste(&format!("/document {mail}"));
    press(&mut view, Key::Enter);
    typed(&mut view, "/files");
    press(&mut view, Key::Enter);
    assert!(view.screen_text(100, 40).contains("A42"));
    press(&mut view, Key::Enter);
    assert!(view.session().assist().documents.is_empty());
    view.session_mut().paste(&format!("/document {mail}"));
    press(&mut view, Key::Enter);
    let git = json!({"kind":"git","repositoryId":"R1","path":"a review.md","revision":"main"});
    view.session_mut().paste(&format!("/document {git}"));
    press(&mut view, Key::Enter);
    typed(&mut view, "Compare these");
    press(&mut view, Key::Enter);
    let turns = assist_calls(&link, "turn");
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["text"], "Compare these");
    assert!(!turns[0].contains_key("pasted"));
    assert_eq!(
        serde_json::from_str::<Value>(&turns[0]["documents"]).unwrap(),
        json!([mail, git])
    );
    assert!(view.session().assist().documents.is_empty());
}

/// Private (docs/ai/Assist.md "Private conversations"): chosen before the first message it goes with that, with the model
/// elsewhere its user was told of; in a conversation the server hears at once.
#[test]
fn a_private_conversation_is_chosen_from_the_menu_and_marked() {
    let mut agent = dev_assist();
    agent["private"] = json!({"days": 7, "goesTo": {"model": "Big", "endpoint": "far", "told": "far 0"}});
    let (mut view, link, _) = asked_of(agent, "");
    let choose = |view: &mut AppView| {
        press(view, Key::F(10));
        press(view, Key::Char('p'));
        let menu = view.screen_text(100, 40);
        press(view, Key::Enter);
        menu
    };
    let menu = choose(&mut view);
    assert!(menu.contains("Make private: kept 7 days, not analyzed"), "{menu}");
    let said = view.session().message().to_string();
    assert!(said.contains("goes to Big at far, not on this server"), "{said}");
    assert!(view.screen_text(180, 40).contains("Private · New conversation"));
    assert!(assist_calls(&link, "private").is_empty(), "no conversation to tell yet");
    let read = |on: bool| {
        json!({"conversation": {"conversationId": "c1", "agentId": "dev", "title": "July",
                   "private": {"on": on, "offered": true, "days": 7, "since": 0, "deleteAfter": 1_790_000_000_000_i64, "goesTo": null}},
               "items": [], "runs": [], "pending": {}})
    };
    link.answer_json("/assist/conversation", BTreeMap::new(), read(true));
    events(&link, 0, Vec::new(), "TASK_STATE_WORKING");
    typed(&mut view, "My salary");
    press(&mut view, Key::Enter);
    let turn = &assist_calls(&link, "turn")[0];
    assert_eq!(
        (turn["private"].as_str(), turn["privateTold"].as_str()),
        ("true", "far 0")
    );
    assert!(view.screen_text(180, 40).contains("Private · July"));

    let mut answer = read(false)["conversation"].clone();
    answer["conversationId"] = json!("c1");
    link.answer_json("/assist/private", BTreeMap::new(), answer);
    let menu = choose(&mut view);
    assert!(menu.contains("Take private back"), "{menu}");
    assert_eq!(assist_calls(&link, "private")[0]["private"], "false");
    assert!(view.session().message().contains("No longer private"));
    assert!(!view.screen_text(180, 40).contains("Private ·"));
}

/// A link to a page that names an agent (`assistAgent`) opens the pane at it beside the page, with nothing sent: only
/// an agent the user is offered, once for the link, and one the Agent menu does not show too.
#[test]
fn a_link_opens_the_pane_at_the_agent_it_names() {
    let tasks = |agent: &str| TASKS.replace("taskId=T1\"", &format!("taskId=T1&assistAgent={agent}\""));
    let opened = |agent: &str| {
        let tasks = tasks(agent);
        let link = FakeLink::from_json(&[&tasks, EDIT]).unwrap();
        link.answer_json(
            "/assist/bootstrap",
            BTreeMap::new(),
            json!({"agents": [{"agentId": "assist", "name": "Assist"}, {"agentId": "helper", "name": "Helper", "listed": false}],
                   "defaultAgentId": "assist", "features": {"enabled": true}, "limits": {"maxMessageChars": 16000}}),
        );
        let mut view = AppView::new(ScreenModel::from_json(&tasks).unwrap(), link.clone());
        press(&mut view, Key::Enter);
        assert_eq!(view.session().path(), "/apps/tasks/EditTask");
        assert_eq!(
            view.session().parameters(),
            &params(&[("taskId", "T1")]),
            "the agent is not the page's"
        );
        (view, link)
    };
    let menu = |view: &mut AppView| {
        press(view, Key::F(10));
        press(view, Key::Char('a'));
        press(view, Key::Enter);
        let Some(Overlay::Menu(menu)) = view.session().top_overlay() else {
            panic!("no Agent menu");
        };
        let names: Vec<String> = menu.items.iter().map(|item| item.label.clone()).collect();
        press(view, Key::Escape);
        names
    };

    let (mut view, link) = opened("helper");
    assert!(view.session().assist_focused());
    assert_eq!(view.session().assist().agent_id, "helper");
    assert!(assist_calls(&link, "turn").is_empty(), "nothing is sent");
    assert_eq!(menu(&mut view), ["Assist", "Helper"], "the current one is listed");

    let (mut view, _) = opened("missing");
    assert!(!view.session().assist().open, "an agent the user is not offered");
    assert_eq!(view.session().assist().agent_id, "assist", "and no other in its place");
    press(&mut view, Key::F(2));
    assert_eq!(menu(&mut view), ["Assist"]);
}

/// With only agents a link opens, nobody answers a message of the pane's own: it is said, the message stays and nothing
/// is sent. A link to one of them opens it all the same, with that message and the document chosen for it.
#[test]
fn with_only_linked_agents_a_message_is_kept_and_a_link_takes_it_along() {
    let tasks = TASKS.replace("taskId=T1\"", "taskId=T1&assistAgent=helper\"");
    let link = FakeLink::from_json(&[&tasks, EDIT]).unwrap();
    link.answer_json(
        "/assist/bootstrap",
        BTreeMap::new(),
        json!({"agents": [{"agentId": "helper", "name": "Helper", "listed": false}], "defaultAgentId": null,
               "features": {"enabled": true}, "limits": {"maxMessageChars": 16000}}),
    );
    let mut view = AppView::new(ScreenModel::from_json(&tasks).unwrap(), link.clone());
    press(&mut view, Key::F(2));
    typed(&mut view, "/file D report.pdf");
    press(&mut view, Key::Enter);
    assert_eq!(view.session().assist().documents.len(), 1);
    typed(&mut view, "What waits?");
    press(&mut view, Key::Enter);
    assert!(assist_calls(&link, "turn").is_empty());
    assert_eq!(view.session().assist().composer, "What waits?");
    assert!(
        view.session().message().contains("no general agent"),
        "{}",
        view.session().message()
    );
    // the keys back to the screen, and its link
    press(&mut view, Key::Escape);
    press(&mut view, Key::Enter);
    let assist = view.session().assist();
    assert_eq!(
        (assist.agent_id.as_str(), assist.composer.as_str()),
        ("helper", "What waits?")
    );
    assert_eq!(
        assist.documents.len(),
        1,
        "the document chosen for the message stays with it"
    );
    press(&mut view, Key::Enter);
    let turns = assist_calls(&link, "turn");
    assert_eq!((turns.len(), turns[0]["agentId"].as_str()), (1, "helper"));
}
