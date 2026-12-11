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

use super::{launch_spec, mode_decision, option_for, Flavor, Message, Parser, GROK};
use crate::driver::{
    Decision, DriverError, HarnessDriver, HarnessEvent, OpenSession, RuntimeMode, SessionRuntime, TurnEnd,
};
use crate::host::ProcessHost;

const WAIT: Duration = Duration::from_secs(5);

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agent-code-acp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A fake ACP agent: a shell script that answers by method and the prompt text.
const AGENT: &str = r#"#!/bin/sh
[ "$1 $2" = "agent stdio" ] || exit 64
pid=0
up() { echo "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"$1\",\"update\":$2}}"; }
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"id":100'*'"optionId":"no"'*)
      up S1 '{"sessionUpdate":"tool_call_update","toolCallId":"K1","status":"failed"}'
      echo "{\"jsonrpc\":\"2.0\",\"id\":$pid,\"result\":{\"stopReason\":\"end_turn\"}}" ;;
    *'"id":101'*) ;;
    *'"method":"initialize"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{\"loadSession\":true}}}" ;;
    *'"method":"session/new"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"S1\",\"modes\":{\"availableModes\":[{\"id\":\"plan\"}]}}}" ;;
    *'"method":"session/load"'*)
      up S9 '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"old"}}'
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":null}" ;;
    *'"method":"session/set_mode"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":null}"; echo "mode" >&2 ;;
    *'"method":"session/prompt"'*'"ask"'*)
      pid=$id
      echo '{"jsonrpc":"2.0","id":100,"method":"session/request_permission","params":{"sessionId":"S1","toolCall":{"toolCallId":"K1","kind":"execute","title":"rm x"},"options":[{"optionId":"yes","kind":"allow_once"},{"optionId":"no","kind":"reject_once"}]}}' ;;
    *'"method":"session/prompt"'*'"hang"'*) pid=$id ;;
    *'"method":"session/cancel"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$pid,\"result\":{\"stopReason\":\"cancelled\"}}" ;;
    *'"method":"session/prompt"'*)
      up S1 '{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"hmm"}}'
      up S1 '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hi"}}'
      up S1 '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":" there"}}'
      up S1 '{"sessionUpdate":"tool_call","toolCallId":"K2","kind":"read","title":"read a","status":"pending","rawInput":{"path":"a"}}'
      up S1 '{"sessionUpdate":"tool_call_update","toolCallId":"K2","status":"completed","rawOutput":"ok"}'
      echo '{"jsonrpc":"2.0","id":101,"method":"fs/write_text_file","params":{"sessionId":"S1","path":"x","content":"y"}}'
      up S1 '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Done"}}'
      echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}}" ;;
    *'"method"'*'"id"'*|*'"id"'*'"method"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-32601,\"message\":\"unknown method\"}}" ;;
  esac
done
"#;

fn open(dir: &std::path::Path, resume: Option<&str>, mode: RuntimeMode) -> OpenSession {
    let path = dir.join("grok");
    std::fs::write(&path, AGENT).unwrap();
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    OpenSession {
        session_id: "a1".into(),
        program: Some(path),
        cwd: dir.to_path_buf(),
        resume: resume.map(str::to_string),
        mode,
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
fn launch_rules_and_decisions() {
    let grok = launch_spec(Flavor::Grok, &OpenSession::default()).unwrap();
    assert_eq!(
        (grok.program, grok.args),
        (PathBuf::from("grok"), vec!["agent".to_string(), "stdio".to_string()])
    );
    assert!(matches!(
        launch_spec(Flavor::Local, &OpenSession::default()),
        Err(DriverError::Protocol(_))
    ));
    let kiro = OpenSession {
        program: Some(PathBuf::from("/usr/bin/kiro-cli")),
        ..OpenSession::default()
    };
    assert!(matches!(
        launch_spec(Flavor::Local, &kiro),
        Err(DriverError::Unsupported(_))
    ));
    let via_npx = OpenSession {
        program: Some(PathBuf::from("npx")),
        launch_args: vec!["kiro-cli".into(), "acp".into()],
        ..OpenSession::default()
    };
    assert!(matches!(
        launch_spec(Flavor::Registry, &via_npx),
        Err(DriverError::Unsupported(_))
    ));

    let options = vec![
        json!({"optionId": "a", "kind": "allow_always"}),
        json!({"optionId": "r", "kind": "reject_once"}),
    ];
    assert_eq!(option_for(&options, &Decision::Allow).as_deref(), Some("a"));
    assert_eq!(option_for(&options, &Decision::Deny("no".into())).as_deref(), Some("r"));
    assert_eq!(option_for(&[], &Decision::Allow), None);
    assert_eq!(mode_decision(RuntimeMode::Supervised, "execute"), None);
    assert_eq!(mode_decision(RuntimeMode::FullAccess, "execute"), Some(Decision::Allow));
    assert_eq!(
        mode_decision(RuntimeMode::AutoAcceptEdits, "edit"),
        Some(Decision::Allow)
    );
    assert_eq!(mode_decision(RuntimeMode::AutoAcceptEdits, "execute"), None);
    assert!(matches!(
        mode_decision(RuntimeMode::Plan, "edit"),
        Some(Decision::Deny(_))
    ));
    assert_eq!(mode_decision(RuntimeMode::Plan, "read"), None);
}

#[test]
fn the_parser_ends_the_turn_on_the_prompt_response() {
    let mut parser = Parser {
        session_id: "S".into(),
        prompt_id: Some(7),
        turn: 1,
        ..Parser::default()
    };
    let line = |u: serde_json::Value| {
        json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "S", "update": u}}).to_string()
    };
    let Message::Events(events, _) = parser.parse(&line(
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "a"}}),
    )) else {
        panic!()
    };
    assert_eq!(
        events,
        vec![HarnessEvent::MessageDelta {
            item_ref: "S-1-m1".into(),
            text: "a".into()
        }]
    );
    // another session's update is not ours
    let other = json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "X", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "z"}}}});
    assert_eq!(parser.parse(&other.to_string()), Message::Events(vec![], vec![]));
    assert_eq!(
        parser.parse(r#"{"jsonrpc":"2.0","id":3,"result":{}}"#),
        Message::Response {
            id: 3,
            result: Ok(json!({}))
        }
    );
    assert_eq!(
        parser.parse(r#"{"jsonrpc":"2.0","id":7,"error":{"code":1,"message":"You've hit your usage limit."}}"#),
        Message::Events(
            vec![
                HarnessEvent::MessageDone {
                    item_ref: "S-1-m1".into(),
                    text: "a".into()
                },
                HarnessEvent::TurnDone {
                    reason: TurnEnd::UsageLimit,
                    detail: Some("You've hit your usage limit.".into())
                }
            ],
            vec![]
        )
    );
    assert_eq!(parser.prompt_id, None);
    // a terminal request is refused with method-not-found
    let Message::Events(_, replies) =
        parser.parse(r#"{"jsonrpc":"2.0","id":9,"method":"terminal/create","params":{"command":"ls"}}"#)
    else {
        panic!()
    };
    assert_eq!(replies[0]["error"]["code"], -32601);
}

#[test]
fn a_turn_streams_and_ends() {
    let dir = dir("turn");
    let host = ProcessHost::new(dir.join("logs"), 4);
    let mut session = GROK
        .open_session(open(&dir, None, RuntimeMode::Supervised), &host)
        .unwrap();
    assert_eq!(session.native_thread_ref(), Some("S1"));
    session.start_turn("hello").unwrap();
    assert!(matches!(session.start_turn("again"), Err(DriverError::TurnActive)));
    let events = until_done(session.as_mut());
    let kinds: Vec<String> = events
        .iter()
        .map(|e| match e {
            HarnessEvent::ThreadState { native_ref } => format!("thread {native_ref}"),
            HarnessEvent::ReasoningDone { text, .. } => format!("thought {text}"),
            HarnessEvent::MessageDelta { text, .. } => format!("delta {text}"),
            HarnessEvent::MessageDone { text, .. } => format!("message {text}"),
            HarnessEvent::ToolCall { item_ref, name, .. } => format!("call {item_ref} {name}"),
            HarnessEvent::ToolResult { item_ref, is_error, .. } => format!("result {item_ref} {is_error}"),
            HarnessEvent::Protocol { .. } => "protocol".into(),
            HarnessEvent::TurnDone { reason, .. } => format!("done {reason:?}"),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            "thread S1",
            "thought hmm",
            "delta Hi",
            "delta  there",
            "message Hi there",
            "call K2 read",
            "result K2 false",
            "protocol",
            "delta Done",
            "message Done",
            "done Completed"
        ]
    );
    assert!(matches!(session.steer_turn("x"), Err(DriverError::Unsupported(_))));
    session.stop();
}

#[test]
fn approvals_interrupts_and_resume() {
    let dir = dir("ask");
    let host = ProcessHost::new(dir.join("logs"), 4);
    let mut session = GROK
        .open_session(open(&dir, None, RuntimeMode::Supervised), &host)
        .unwrap();
    session.next_event(WAIT);
    session.start_turn("ask").unwrap();
    let Some(HarnessEvent::Approval { request_ref, tool, .. }) = session.next_event(WAIT) else {
        panic!()
    };
    assert_eq!((request_ref.as_str(), tool.as_str()), ("K1", "rm x"));
    assert!(matches!(
        session.respond("K9", &Decision::Allow),
        Err(DriverError::UnknownRequest(_))
    ));
    session.respond("K1", &Decision::Deny("no".into())).unwrap();
    let events = until_done(session.as_mut());
    assert!(events.contains(&HarnessEvent::ToolResult {
        item_ref: "K1".into(),
        output: serde_json::Value::Null,
        is_error: true
    }));
    assert!(matches!(
        events.last(),
        Some(HarnessEvent::TurnDone {
            reason: TurnEnd::Completed,
            ..
        })
    ));

    session.start_turn("hang").unwrap();
    session.interrupt_turn().unwrap();
    assert!(matches!(
        until_done(session.as_mut()).last(),
        Some(HarnessEvent::TurnDone {
            reason: TurnEnd::Interrupted,
            ..
        })
    ));
    assert!(matches!(session.interrupt_turn(), Err(DriverError::NoTurn)));
    session.stop();

    // resume loads the session and drops the replayed history
    let mut resumed = GROK
        .open_session(open(&dir, Some("S9"), RuntimeMode::Plan), &host)
        .unwrap();
    assert_eq!(resumed.native_thread_ref(), Some("S9"));
    assert_eq!(
        resumed.next_event(WAIT),
        Some(HarnessEvent::ThreadState {
            native_ref: "S9".into()
        })
    );
    assert_eq!(resumed.next_event(Duration::from_millis(200)), None);
    resumed.stop();
}
