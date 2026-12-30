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

//! P7s browser runtime, HTML renders and MCP Apps (plan 08 §5, §12): the eight actions with mixed fields, unknown
//! actions and a stale generation; tab limits; render inputs; recording replay and interruption; MCP App context.

use std::path::PathBuf;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use serde_json::json;

use crate::preview::{
    admit_tab, app_context_for, check_action, check_render, idle, interrupt_recordings, start_recording,
    stop_recording, update_app_context, Action, ActionFault, AppBinding, AppRefusal, AppUpdate, RecordingRefusal,
    RenderFault, RenderInput, TabRefusal, APP_CONTEXT_MAX, IDLE_MS, TAB,
};
use crate::support::{int_of, millis_of};

const T0: i64 = 1_765_270_800_000;

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn tab(f: &EntityFacade, id: &str, env: &str, thread: &str, user: &str) {
    let mut t = f.make_value(TAB).unwrap();
    t.set("tabId", Value::string(id));
    t.set("environmentId", Value::string(env));
    t.set("conversationId", Value::string(thread));
    t.set("controlUserId", Value::string(user));
    t.set("controlGeneration", Value::I64(1));
    t.create(f).unwrap();
}

#[test]
fn preview_actions_checked() {
    let ok = [
        (
            json!({"tabId":"t","action":"click","generation":3,"selector":"#a","clickCount":2}),
            Action::Click,
        ),
        (
            json!({"tabId":"t","action":"hover","generation":3,"x":1.0,"y":2.0}),
            Action::Hover,
        ),
        (
            json!({"tabId":"t","action":"type","generation":3,"text":"hi","clear":true}),
            Action::Type,
        ),
        (
            json!({"tabId":"t","action":"select","generation":3,"locator":"l","values":["a","b"]}),
            Action::Select,
        ),
        (
            json!({"tabId":"t","action":"drag","generation":3,"source":"a","target":"b"}),
            Action::Drag,
        ),
        (
            json!({"tabId":"t","action":"upload","generation":3,"paths":[]}),
            Action::Upload,
        ),
        (
            json!({"tabId":"t","action":"press","generation":3,"key":"Enter","modifiers":["Shift"]}),
            Action::Press,
        ),
        (
            json!({"tabId":"t","action":"scroll","generation":3,"deltaY":120}),
            Action::Scroll,
        ),
    ];
    for (input, action) in ok {
        assert_eq!(check_action(&input, 3), Ok(action), "{input}");
    }
    let bad = [
        (json!({"tabId":"t","generation":3}), ActionFault::Action),
        (
            json!({"tabId":"t","action":"evaluate","generation":3}),
            ActionFault::Action,
        ),
        (
            json!({"tabId":"t","action":"click","generation":3,"selector":"#a","text":"x"}),
            ActionFault::Field("text".into()),
        ),
        (
            json!({"tabId":"t","action":"click","generation":3,"selector":"#a","x":1,"y":2}),
            ActionFault::Target,
        ),
        (
            json!({"tabId":"t","action":"click","generation":3,"x":1}),
            ActionFault::Target,
        ),
        (
            json!({"tabId":"t","action":"click","generation":3,"selector":"#a","clickCount":4}),
            ActionFault::Bound("clickCount"),
        ),
        (
            json!({"tabId":"t","action":"click","generation":2,"selector":"#a"}),
            ActionFault::StaleGeneration,
        ),
        (
            json!({"tabId":"t","action":"upload","generation":3,"paths":vec!["p"; 21]}),
            ActionFault::Bound("paths"),
        ),
        (
            json!({"tabId":"t","action":"press","generation":3,"key":"w","modifiers":["Hyper"]}),
            ActionFault::Bound("modifiers"),
        ),
        (
            json!({"tabId":"t","action":"scroll","generation":3}),
            ActionFault::Bound("delta"),
        ),
        (
            json!({"tabId":"t","action":"select","generation":3,"selector":"s","values":vec!["v"; 101]}),
            ActionFault::Bound("values"),
        ),
    ];
    for (input, fault) in bad {
        assert_eq!(check_action(&input, 3), Err(fault), "{input}");
    }
}

#[test]
fn preview_tab_limits_and_render_inputs() {
    let f = facade();
    for i in 0..6 {
        tab(&f, &format!("a{i}"), "env", "th1", "ana");
    }
    assert_eq!(admit_tab(&f, "env", "th1").unwrap(), Err(TabRefusal::Thread));
    assert_eq!(admit_tab(&f, "env", "th2").unwrap(), Ok(()));
    for i in 0..10 {
        tab(&f, &format!("b{i}"), "env", &format!("th{}", 10 + i), "ana");
    }
    assert_eq!(admit_tab(&f, "env", "th2").unwrap(), Err(TabRefusal::Environment));
    assert_eq!(admit_tab(&f, "env2", "th2").unwrap(), Ok(()));
    assert!(!idle(T0, T0 + IDLE_MS - 1));
    assert!(idle(T0, T0 + IDLE_MS));

    let r = |path, html, height| RenderInput { path, html, height };
    assert_eq!(check_render(&r(Some("a.html"), None, None)), Ok(()));
    assert_eq!(check_render(&r(None, Some("<p>"), Some(80))), Ok(()));
    assert_eq!(check_render(&r(None, Some("<p>"), Some(2000))), Ok(()));
    assert_eq!(check_render(&r(Some("a"), Some("<p>"), None)), Err(RenderFault::Source));
    assert_eq!(check_render(&r(None, None, None)), Err(RenderFault::Source));
    assert_eq!(check_render(&r(None, Some("<p>"), Some(79))), Err(RenderFault::Height));
    assert_eq!(
        check_render(&r(None, Some("<p>"), Some(2001))),
        Err(RenderFault::Height)
    );
}

#[test]
fn preview_recording_replay_and_interrupt() {
    let f = facade();
    tab(&f, "t1", "env", "th1", "ana");
    let a = start_recording(&f, "t1", "ana", "q1", "run1", T0).unwrap().unwrap();
    assert_eq!(
        start_recording(&f, "t1", "ana", "q1", "run1", T0 + 1).unwrap().unwrap(),
        a
    );
    assert_eq!(
        start_recording(&f, "t1", "bo", "q2", "run2", T0).unwrap(),
        Err(RecordingRefusal::NotController)
    );
    assert_eq!(
        start_recording(&f, "t1", "ana", "q2", "run1", T0).unwrap(),
        Err(RecordingRefusal::Taken(a.recording_id.clone()))
    );
    let s = stop_recording(&f, &a.recording_id, "ana", "blob://v1", T0 + 2)
        .unwrap()
        .unwrap();
    assert_eq!(s.status, "succeeded");
    assert_eq!(
        stop_recording(&f, &a.recording_id, "ana", "blob://v2", T0 + 3)
            .unwrap()
            .unwrap(),
        s
    );

    let b = start_recording(&f, "t1", "ana", "q3", "run1", T0 + 4).unwrap().unwrap();
    assert_eq!(interrupt_recordings(&f, &["t1"], T0 + 5).unwrap(), 1);
    let b2 = stop_recording(&f, &b.recording_id, "ana", "blob://v3", T0 + 6)
        .unwrap()
        .unwrap();
    assert_eq!(b2.status, "interrupted");
    assert_eq!(b2.location, None);
    let t = f
        .find(TAB)
        .unwrap()
        .eq("tabId", Value::string("t1"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(int_of(&t, "controlGeneration"), Some(2));
    assert_eq!(millis_of(&t, "closedDate"), Some(T0 + 5));
}

#[test]
fn preview_mcp_app_context() {
    let f = facade();
    let binding = AppBinding {
        tool_call_id: "call1".into(),
        thread_id: "th1".into(),
        server_id: "srv".into(),
        resource_uri: "ui://srv/widget".into(),
        granted: true,
    };
    let up = |server, uri, text, approval| AppUpdate {
        server_id: server,
        resource_uri: uri,
        text,
        approval_id: approval,
    };
    let big = "x".repeat(APP_CONTEXT_MAX + 1);
    let cases = [
        (up("other", "ui://srv/widget", "t", Some("ap")), AppRefusal::Server),
        (up("srv", "ui://srv/other", "t", Some("ap")), AppRefusal::Resource),
        (up("srv", "https://srv/widget", "t", Some("ap")), AppRefusal::Resource),
        (up("srv", "ui://srv/widget", &big, Some("ap")), AppRefusal::TooLarge),
        (up("srv", "ui://srv/widget", "t", None), AppRefusal::NoApproval),
    ];
    for (u, refusal) in cases {
        assert_eq!(update_app_context(&f, &binding, &u, T0).unwrap(), Err(refusal));
    }
    let mut revoked = binding.clone();
    revoked.granted = false;
    assert_eq!(
        update_app_context(&f, &revoked, &up("srv", "ui://srv/widget", "t", Some("ap")), T0).unwrap(),
        Err(AppRefusal::NotGranted)
    );
    assert_eq!(
        update_app_context(&f, &binding, &up("srv", "ui://srv/widget", "one", Some("ap")), T0).unwrap(),
        Ok(true)
    );
    assert_eq!(
        update_app_context(&f, &binding, &up("srv", "ui://srv/widget", "two", Some("ap")), T0).unwrap(),
        Ok(true)
    );
    assert_eq!(
        app_context_for(&f, "th1").unwrap(),
        vec![("call1".to_owned(), "two".to_owned())]
    );
    assert!(app_context_for(&f, "th2").unwrap().is_empty());
    assert_eq!(
        update_app_context(&f, &binding, &up("srv", "ui://srv/widget", "", Some("ap")), T0).unwrap(),
        Ok(false)
    );
    assert!(app_context_for(&f, "th1").unwrap().is_empty());
}
