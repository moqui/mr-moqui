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

use std::path::PathBuf;
use std::time::Duration;

use serde_json::json;

use super::{policy, CodexDriver, Message, Parser};
use crate::driver::{
    Decision, DriverError, HarnessDriver, HarnessEvent, OpenSession, RuntimeMode, SessionRuntime, TurnEnd,
};
use crate::host::ProcessHost;

const WAIT: Duration = Duration::from_secs(5);

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agent-code-codex-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A fake `codex app-server`: a shell script that answers requests by method and the turn's text.
pub(crate) const SERVER: &str = r#"#!/bin/sh
[ "$1" = app-server ] || exit 64
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) echo "{\"id\":$id,\"result\":{\"userAgent\":\"fake\"}}" ;;
    *'"method":"initialized"'*) ;;
    *'"method":"thread/start"'*)
      echo '{"method":"thread/started","params":{"thread":{"id":"T1"}}}'
      echo "{\"id\":$id,\"result\":{\"thread\":{\"id\":\"T1\"}}}" ;;
    *'"method":"thread/resume"'*) echo "{\"id\":$id,\"result\":{\"thread\":{\"id\":\"T9\"}}}" ;;
    *'"method":"turn/start"'*'"ask"'*)
      echo "{\"id\":$id,\"result\":{\"turn\":{\"id\":\"U3\"}}}"
      echo '{"id":100,"method":"item/commandExecution/requestApproval","params":{"itemId":"C1","command":"rm x"}}' ;;
    *'"method":"turn/start"'*'"hang"'*)
      echo "{\"id\":$id,\"result\":{\"turn\":{\"id\":\"U2\"}}}"
      echo '{"method":"turn/started","params":{"turn":{"id":"U2"}}}' ;;
    *'"method":"turn/start"'*)
      echo "{\"id\":$id,\"result\":{\"turn\":{\"id\":\"U1\"}}}"
      echo '{"method":"turn/started","params":{"turn":{"id":"U1"}}}'
      echo '{"method":"item/agentMessage/delta","params":{"itemId":"A1","delta":"Hi"}}'
      echo '{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"A1","text":"Hi"}}}'
      echo '{"method":"thread/tokenUsage/updated","params":{"tokenUsage":{"last":{"inputTokens":4,"outputTokens":2}}}}'
      echo '{"method":"turn/completed","params":{"turn":{"id":"U1","status":"completed"}}}' ;;
    *'"method":"turn/steer"'*) echo "{\"id\":$id,\"result\":{\"turnId\":\"U2\"}}" ;;
    *'"method":"turn/interrupt"'*)
      echo "{\"id\":$id,\"result\":{}}"
      echo '{"method":"turn/completed","params":{"turn":{"id":"U2","status":"interrupted"}}}' ;;
    '{"id":100,'*)
      echo '{"method":"item/completed","params":{"item":{"type":"commandExecution","id":"C1","command":"rm x","status":"declined"}}}'
      echo '{"method":"turn/completed","params":{"turn":{"id":"U3","status":"completed"}}}' ;;
    *'"method"'*) echo "{\"id\":$id,\"error\":{\"code\":-32601,\"message\":\"unknown method\"}}" ;;
  esac
done
"#;

fn open(dir: &std::path::Path, resume: Option<&str>) -> OpenSession {
    let path = dir.join("codex");
    std::fs::write(&path, SERVER).unwrap();
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    OpenSession {
        session_id: "c1".into(),
        program: Some(path),
        cwd: dir.to_path_buf(),
        resume: resume.map(str::to_string),
        ..OpenSession::default()
    }
}

fn until_done(session: &mut dyn SessionRuntime) -> Vec<HarnessEvent> {
    let mut events = Vec::new();
    while let Some(event) = session.next_event(WAIT) {
        let done = matches!(event, HarnessEvent::TurnDone { .. } | HarnessEvent::Exited { .. });
        events.push(event);
        if done {
            break;
        }
    }
    events
}

#[test]
fn modes_map_to_policy_and_sandbox() {
    assert_eq!(policy(RuntimeMode::Supervised), ("untrusted", "workspace-write"));
    assert_eq!(policy(RuntimeMode::FullAccess), ("never", "danger-full-access"));
    assert_eq!(policy(RuntimeMode::Plan).1, "read-only");
}

#[test]
fn the_parser_tells_responses_from_events() {
    let mut parser = Parser::default();
    assert_eq!(
        parser.parse(r#"{"id":3,"result":{"a":1}}"#),
        Message::Response {
            id: 3,
            result: Ok(json!({"a": 1}))
        }
    );
    assert_eq!(
        parser.parse(r#"{"id":4,"error":{"code":1,"message":"bad"}}"#),
        Message::Response {
            id: 4,
            result: Err("bad".into())
        }
    );
    assert_eq!(
        parser.parse(r#"{"method":"turn/completed","params":{"turn":{"status":"failed","error":{"message":"You've hit your usage limit."}}}}"#),
        Message::Events(vec![HarnessEvent::TurnDone {
            reason: TurnEnd::UsageLimit,
            detail: Some("You've hit your usage limit.".into())
        }])
    );
    assert_eq!(
        parser.parse(r#"{"method":"item/completed","params":{"item":{"type":"commandExecution","id":"C","aggregatedOutput":"x","exitCode":2}}}"#),
        Message::Events(vec![
            HarnessEvent::ToolCall {
                item_ref: "C".into(),
                name: "commandExecution".into(),
                input: json!({"type": "commandExecution", "id": "C", "aggregatedOutput": "x", "exitCode": 2})
            },
            HarnessEvent::ToolResult { item_ref: "C".into(), output: json!("x"), is_error: true },
        ])
    );
    assert!(matches!(
        parser.parse(r#"{"id":9,"method":"some/new/request","params":{}}"#),
        Message::Events(ref events) if matches!(events[..], [HarnessEvent::Protocol { .. }])
    ));
}

#[test]
fn a_turn_runs_on_the_fake_app_server() {
    let dir = dir("turn");
    let host = ProcessHost::new(dir.join("logs"), 2);
    let mut session = CodexDriver.open_session(open(&dir, None), &host).unwrap();
    assert_eq!(session.native_thread_ref(), Some("T1"));
    session.start_turn("hello").unwrap();
    let events = until_done(session.as_mut());
    assert_eq!(
        events[0],
        HarnessEvent::ThreadState {
            native_ref: "T1".into()
        },
        "queued during the handshake"
    );
    assert!(events.contains(&HarnessEvent::MessageDelta {
        item_ref: "A1".into(),
        text: "Hi".into()
    }));
    assert!(events.contains(&HarnessEvent::MessageDone {
        item_ref: "A1".into(),
        text: "Hi".into()
    }));
    assert!(events.contains(&HarnessEvent::Usage {
        input_tokens: 4,
        output_tokens: 2,
        cost_usd: None
    }));
    assert!(matches!(
        events.last(),
        Some(HarnessEvent::TurnDone {
            reason: TurnEnd::Completed,
            ..
        })
    ));
    assert!(!session.turn_active());
    session.stop();
    assert_eq!(host.running(), 0);
}

#[test]
fn steer_interrupt_and_approval() {
    let dir = dir("steer");
    let host = ProcessHost::new(dir.join("logs"), 2);
    let mut session = CodexDriver.open_session(open(&dir, Some("T9")), &host).unwrap();
    assert_eq!(session.native_thread_ref(), Some("T9"), "a resume keeps the thread");
    assert!(matches!(session.steer_turn("x"), Err(DriverError::NoTurn)));
    session.start_turn("hang").unwrap();
    assert!(matches!(session.start_turn("again"), Err(DriverError::TurnActive)));
    session.steer_turn("more").unwrap();
    session.interrupt_turn().unwrap();
    assert!(matches!(
        until_done(session.as_mut()).last(),
        Some(HarnessEvent::TurnDone {
            reason: TurnEnd::Interrupted,
            ..
        })
    ));

    session.start_turn("ask").unwrap();
    let request = loop {
        match session.next_event(WAIT) {
            Some(HarnessEvent::Approval { request_ref, tool, .. }) => {
                assert_eq!(tool, "commandExecution");
                break request_ref;
            }
            Some(_) => {}
            None => panic!("no approval"),
        }
    };
    assert_eq!(request, "C1");
    session.respond(&request, &Decision::Deny("no".into())).unwrap();
    let events = until_done(session.as_mut());
    assert!(events
        .iter()
        .any(|event| matches!(event, HarnessEvent::ToolResult { is_error: true, .. })));
    session.stop();
}

#[test]
fn a_failed_handshake_is_an_error() {
    let dir = dir("handshake");
    let host = ProcessHost::new(dir.join("logs"), 2);
    let mut open = open(&dir, None);
    open.launch_args = vec![];
    let path = dir.join("bad");
    std::fs::write(&path, "#!/bin/sh\nexit 1\n").unwrap();
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    open.program = Some(path);
    assert!(matches!(CodexDriver.open_session(open, &host), Err(DriverError::Io(_))));
    assert_eq!(host.running(), 0, "the failed process gives its place back");
}
