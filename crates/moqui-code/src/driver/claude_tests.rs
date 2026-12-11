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

use serde_json::{json, Value};

use super::{decision_line, launch_args, user_line, ClaudeDriver, Parser};
use crate::driver::{Decision, HarnessDriver, HarnessEvent, OpenSession, RuntimeMode, TurnEnd};
use crate::host::ProcessHost;

const WAIT: Duration = Duration::from_secs(5);

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agent-code-claude-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A fake `claude` CLI: a shell script that answers each input line with canned output.
fn fake(dir: &std::path::Path, body: &str) -> PathBuf {
    let path = dir.join("claude");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    path
}

fn open(dir: &std::path::Path, program: PathBuf) -> OpenSession {
    OpenSession {
        session_id: "s1".into(),
        program: Some(program),
        cwd: dir.to_path_buf(),
        ..OpenSession::default()
    }
}

fn events_until_done(session: &mut dyn crate::driver::SessionRuntime) -> Vec<HarnessEvent> {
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
fn launch_arguments_follow_the_mode_model_and_resume() {
    let mut session = OpenSession {
        mode: RuntimeMode::FullAccess,
        model: Some("default".into()),
        ..OpenSession::default()
    };
    let args = launch_args(&session);
    assert!(args.windows(2).any(|w| w == ["--permission-mode", "bypassPermissions"]));
    assert!(
        !args.contains(&"--model".to_string()),
        "the default sentinel lets the CLI choose"
    );
    session.model = Some("claude-opus-5-5".into());
    session.resume = Some("abc".into());
    session.launch_args = vec!["--add-dir".into(), "/x".into()];
    let args = launch_args(&session);
    assert!(args.windows(2).any(|w| w == ["--model", "claude-opus-5-5"]));
    assert!(args.windows(2).any(|w| w == ["--resume", "abc"]));
    assert_eq!(args[args.len() - 2..], ["--add-dir".to_string(), "/x".to_string()]);
}

#[test]
fn input_lines_are_stream_json() {
    let line: Value = serde_json::from_str(&user_line("hi")).unwrap();
    assert_eq!(line["type"], "user");
    assert_eq!(line["message"]["content"][0]["text"], "hi");
    let allow: Value = serde_json::from_str(&decision_line("r1", &json!({"command": "ls"}), &Decision::Allow)).unwrap();
    assert_eq!(allow["response"]["request_id"], "r1");
    assert_eq!(allow["response"]["response"]["behavior"], "allow");
    assert_eq!(allow["response"]["response"]["updatedInput"]["command"], "ls");
    let deny: Value = serde_json::from_str(&decision_line("r2", &Value::Null, &Decision::Deny("no".into()))).unwrap();
    assert_eq!(
        deny["response"]["response"],
        json!({"behavior": "deny", "message": "no"})
    );
}

#[test]
fn the_parser_maps_each_output_kind() {
    let mut parser = Parser::default();
    parser.user_sent();
    assert!(parser.parse(ECHO).is_empty(), "the echo of our own line is no event");
    assert_eq!(
        parser.parse(r#"{"type":"system","subtype":"init","session_id":"S","model":"m"}"#),
        vec![
            HarnessEvent::SessionState {
                state: "ready".into(),
                model: Some("m".into())
            },
            HarnessEvent::ThreadState { native_ref: "S".into() },
        ]
    );
    assert!(parser
        .parse(r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"M"}}}"#)
        .is_empty());
    assert_eq!(
        parser.parse(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"He"}}}"#
        ),
        vec![HarnessEvent::MessageDelta { item_ref: "M:0".into(), text: "He".into() }]
    );
    assert_eq!(
        parser.parse(
            r#"{"type":"assistant","message":{"id":"M","content":[{"type":"thinking","thinking":"t"},{"type":"text","text":"Hello"},{"type":"tool_use","id":"T","name":"Bash","input":{"command":"ls"}}]}}"#
        ),
        vec![
            HarnessEvent::ReasoningDone { item_ref: "M:0".into(), text: "t".into() },
            HarnessEvent::MessageDone { item_ref: "M:1".into(), text: "Hello".into() },
            HarnessEvent::ToolCall { item_ref: "T".into(), name: "Bash".into(), input: json!({"command": "ls"}) },
        ]
    );
    assert_eq!(
        parser.parse(r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"T","content":"a\n","is_error":false}]}}"#),
        vec![HarnessEvent::ToolResult { item_ref: "T".into(), output: json!("a\n"), is_error: false }]
    );
    assert_eq!(
        parser.parse(
            r#"{"type":"control_request","request_id":"R","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"rm x"}}}"#
        ),
        vec![HarnessEvent::Approval { request_ref: "R".into(), tool: "Bash".into(), input: json!({"command": "rm x"}) }]
    );
    assert!(parser.waiting.contains_key("R"));
    assert_eq!(
        parser.parse(
            r#"{"type":"result","subtype":"success","is_error":false,"result":"Hello","total_cost_usd":0.5,"usage":{"input_tokens":3,"cache_read_input_tokens":4,"output_tokens":5}}"#
        ),
        vec![
            HarnessEvent::Usage { input_tokens: 7, output_tokens: 5, cost_usd: Some(0.5) },
            HarnessEvent::TurnDone { reason: TurnEnd::Completed, detail: Some("Hello".into()) },
        ]
    );
    assert!(parser.waiting.is_empty(), "a turn's end drops its approvals");
    assert!(parser.parse(r#"{"type":"keep_alive"}"#).is_empty());
    assert!(matches!(parser.parse("not json")[..], [HarnessEvent::Protocol { .. }]));
}

const ECHO: &str =
    r#"{"type":"user","isReplay":true,"message":{"role":"user","content":[{"type":"text","text":"x"}]}}"#;
const DONE: &str = r#"{"type":"result","subtype":"success","is_error":false,"result":"steered"}"#;

fn ends(events: &[HarnessEvent]) -> bool {
    events
        .iter()
        .any(|event| matches!(event, HarnessEvent::TurnDone { .. }))
}

#[test]
fn a_steer_the_cli_took_ends_with_the_turns_one_result() {
    // Claude CLI 2.1.326: a steer echoed before the result joins the turn; the CLI sends one result for both lines
    let mut parser = Parser::default();
    parser.user_sent();
    parser.parse(ECHO);
    parser.user_sent();
    parser.parse(ECHO);
    assert!(ends(&parser.parse(DONE)));
}

#[test]
fn a_steer_not_taken_at_the_result_runs_on_in_the_same_turn() {
    let mut parser = Parser::default();
    parser.user_sent();
    parser.parse(ECHO);
    parser.user_sent();
    assert!(!ends(&parser.parse(DONE)), "the steer waits in the CLI and runs next");
    parser.parse(ECHO);
    assert!(ends(&parser.parse(DONE)));
}

#[test]
fn result_subtypes_map_to_turn_ends() {
    let end = |line: &str, interrupted: bool| {
        let mut parser = Parser {
            interrupt: interrupted.then(|| "I".to_string()),
            open: true,
            ..Parser::default()
        };
        match parser.parse(line).pop() {
            Some(HarnessEvent::TurnDone { reason, .. }) => reason,
            other => panic!("no turn end: {other:?}"),
        }
    };
    assert_eq!(
        end(
            r#"{"type":"result","subtype":"error_max_turns","is_error":true}"#,
            false
        ),
        TurnEnd::MaxTurns
    );
    assert_eq!(
        end(
            r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#,
            false
        ),
        TurnEnd::Failed
    );
    assert_eq!(
        end(
            r#"{"type":"result","subtype":"success","is_error":true,"result":"Claude AI usage limit reached|1700000000"}"#,
            false
        ),
        TurnEnd::UsageLimit
    );
    assert_eq!(
        end(
            r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#,
            true
        ),
        TurnEnd::Interrupted
    );
}

/// The fake answers a user line with a full turn, and an approval answer with its echo.
const TURN: &str = r#"
echo '{"type":"system","subtype":"init","session_id":"S1","model":"fake"}'
while read -r line; do
  # the CLI echoes a user line when it takes it; a steer of a hanging turn waits and is not echoed
  case "$line" in
    *'"more"'*) ;;
    *'"type":"user"'*) echo '{"type":"user","isReplay":true,"message":{"role":"user","content":[{"type":"text","text":"x"}]}}' ;;
  esac
  case "$line" in
    *'"control_response"'*)
      case "$line" in
        *'"allow"'*) echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"T","content":"allowed"}]}}' ;;
        *) echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"T","content":"denied","is_error":true}]}}' ;;
      esac
      echo '{"type":"result","subtype":"success","is_error":false,"result":"done","usage":{"input_tokens":1,"output_tokens":2}}' ;;
    *'"interrupt"'*)
      echo '{"type":"result","subtype":"error_during_execution","is_error":true}' ;;
    *'"ask"'*)
      echo '{"type":"assistant","message":{"id":"M","content":[{"type":"tool_use","id":"T","name":"Bash","input":{"command":"ls"}}]}}'
      echo '{"type":"control_request","request_id":"R1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}' ;;
    *'"hang"'*) ;;
    *'"user"'*)
      echo '{"type":"stream_event","event":{"type":"message_start","message":{"id":"M"}}}'
      echo '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi"}}}'
      echo '{"type":"assistant","message":{"id":"M","content":[{"type":"text","text":"Hi"}]}}'
      echo '{"type":"result","subtype":"success","is_error":false,"result":"Hi","usage":{"input_tokens":1,"output_tokens":1}}' ;;
  esac
done
"#;

#[test]
fn a_turn_runs_on_the_fake_cli() {
    let dir = dir("turn");
    let host = ProcessHost::new(dir.join("logs"), 2);
    let mut session = ClaudeDriver.open_session(open(&dir, fake(&dir, TURN)), &host).unwrap();
    session.start_turn("hello").unwrap();
    assert!(matches!(
        session.start_turn("again"),
        Err(crate::driver::DriverError::TurnActive)
    ));
    let events = events_until_done(session.as_mut());
    assert_eq!(session.native_thread_ref(), Some("S1"));
    assert!(events.contains(&HarnessEvent::MessageDelta {
        item_ref: "M:0".into(),
        text: "Hi".into()
    }));
    assert!(events.contains(&HarnessEvent::MessageDone {
        item_ref: "M:0".into(),
        text: "Hi".into()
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
fn an_approval_is_answered_over_stdio() {
    let dir = dir("approval");
    let host = ProcessHost::new(dir.join("logs"), 2);
    let mut session = ClaudeDriver.open_session(open(&dir, fake(&dir, TURN)), &host).unwrap();
    session.start_turn("ask").unwrap();
    let mut request = None;
    while let Some(event) = session.next_event(WAIT) {
        if let HarnessEvent::Approval { request_ref, tool, .. } = event {
            assert_eq!(tool, "Bash");
            request = Some(request_ref);
            break;
        }
    }
    let request = request.expect("an approval");
    assert!(matches!(
        session.respond("nope", &Decision::Allow),
        Err(crate::driver::DriverError::UnknownRequest(_))
    ));
    session.respond(&request, &Decision::Deny("not now".into())).unwrap();
    let events = events_until_done(session.as_mut());
    assert!(events.contains(&HarnessEvent::ToolResult {
        item_ref: "T".into(),
        output: json!("denied"),
        is_error: true
    }));
    session.stop();
}

#[test]
fn an_interrupt_ends_the_turn_as_interrupted() {
    let dir = dir("interrupt");
    let host = ProcessHost::new(dir.join("logs"), 2);
    let mut session = ClaudeDriver.open_session(open(&dir, fake(&dir, TURN)), &host).unwrap();
    assert!(matches!(
        session.interrupt_turn(),
        Err(crate::driver::DriverError::NoTurn)
    ));
    session.start_turn("hang").unwrap();
    session.steer_turn("more").unwrap();
    // the fake answers the steer line with a result; the turn still owes the result of its first line
    session.interrupt_turn().unwrap();
    let events = events_until_done(session.as_mut());
    assert!(matches!(
        events.last(),
        Some(HarnessEvent::TurnDone {
            reason: TurnEnd::Interrupted,
            ..
        })
    ));
    session.stop();
}

#[test]
fn an_exit_during_a_turn_settles_it() {
    let dir = dir("exit");
    let host = ProcessHost::new(dir.join("logs"), 2);
    let script = r#"read -r line; echo '{"type":"system","subtype":"init","session_id":"S2"}'; exit 3"#;
    let mut session = ClaudeDriver
        .open_session(open(&dir, fake(&dir, script)), &host)
        .unwrap();
    session.start_turn("hello").unwrap();
    let mut events = Vec::new();
    while let Some(event) = session.next_event(WAIT) {
        events.push(event);
    }
    let n = events.len();
    assert!(
        matches!(
            events[n - 2],
            HarnessEvent::TurnDone {
                reason: TurnEnd::Failed,
                ..
            }
        ),
        "{events:?}"
    );
    assert_eq!(events[n - 1], HarnessEvent::Exited { code: Some(3) });
    assert!(session.next_event(WAIT).is_none());
    session.stop();
    assert_eq!(host.running(), 0);
}
