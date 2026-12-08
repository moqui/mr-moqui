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

//! The drivers on T3 transcripts, without the database: each test plays one transcript through the real driver.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::{Protocol, Replay};
use crate::driver::claude::ClaudeDriver;
use crate::driver::codex::CodexDriver;
use crate::driver::{HarnessDriver, HarnessEvent, OpenSession, SessionRuntime, TurnEnd};
use crate::host::ProcessHost;

const WAIT: Duration = Duration::from_secs(10);

/// The fixture directory of the T3 transcripts.
pub(crate) fn fixture(scenario: &str, protocol: Protocol) -> PathBuf {
    let file = match protocol {
        Protocol::Codex => "codex_transcript.ndjson",
        Protocol::Claude => "claude_transcript.ndjson",
    };
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/t3")
        .join(scenario)
        .join(file)
}

fn session(replay: &Arc<Replay>, name: &str) -> Box<dyn SessionRuntime> {
    let dir = std::env::temp_dir().join(format!("agent-code-replay-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let host = ProcessHost::new(dir.join("logs"), 4).with_launcher(replay.launcher());
    let open = OpenSession {
        session_id: name.into(),
        program: Some(PathBuf::from("/nonexistent/replayed")),
        cwd: dir,
        ..OpenSession::default()
    };
    let driver: Box<dyn HarnessDriver> = match replay.protocol {
        Protocol::Codex => Box::new(CodexDriver),
        Protocol::Claude => Box::new(ClaudeDriver),
    };
    driver.open_session(open, &host).unwrap()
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

fn end(events: &[HarnessEvent]) -> Option<TurnEnd> {
    events.iter().rev().find_map(|event| match event {
        HarnessEvent::TurnDone { reason, .. } => Some(*reason),
        _ => None,
    })
}

fn finish(replay: &Arc<Replay>, session: Box<dyn SessionRuntime>) {
    session.stop();
    assert!(
        replay.wait_until(WAIT, |state| state.exits == replay.part_count),
        "{:?}",
        replay.state()
    );
    assert!(replay.state().diffs.is_empty(), "{:#?}", replay.state().diffs);
}

#[test]
fn a_transcript_reads_its_parts() {
    let replay = Replay::load(&fixture("simple", Protocol::Codex)).unwrap();
    assert_eq!(replay.protocol, Protocol::Codex);
    assert_eq!(replay.scenario, "simple");
    assert_eq!(replay.part_count, 1);
    assert!(Replay::parse(r#"{"type":"transcript_start","provider":"other"}"#).is_err());
}

#[test]
fn codex_simple_turn_matches_t3() {
    let replay = Replay::load(&fixture("simple", Protocol::Codex)).unwrap();
    let mut session = session(&replay, "codex-simple");
    session.start_turn("Reply with exactly: replay fixture ok").unwrap();
    let events = until_done(session.as_mut());
    assert_eq!(end(&events), Some(TurnEnd::Completed), "{events:#?}");
    assert!(events
        .iter()
        .any(|event| matches!(event, HarnessEvent::MessageDone { .. })));
    finish(&replay, session);
}

#[test]
fn codex_interrupt_mid_tool_stops_the_terminal() {
    let replay = Replay::load(&fixture("turn_interrupt_mid_tool", Protocol::Codex)).unwrap();
    let mut session = session(&replay, "codex-mid-tool");
    session.start_turn("run the command").unwrap();
    let mut started = false;
    while let Some(event) = session.next_event(WAIT) {
        if matches!(event, HarnessEvent::ToolCall { .. }) {
            started = true;
            break;
        }
    }
    assert!(started, "no tool started: {:?}", replay.state());
    session.interrupt_turn().unwrap();
    let events = until_done(session.as_mut());
    assert_eq!(end(&events), Some(TurnEnd::Interrupted), "{events:#?}");
    finish(&replay, session);
}

/// What a test does after it starts the first turn.
#[derive(Clone, Copy)]
enum Step {
    /// Read to the turn's end; it must end so.
    Done(TurnEnd),
    /// Start the next prompt as a new turn.
    Start,
    /// Steer the running turn with the next prompt.
    Steer,
    /// Wait until the replay waits for an outbound frame whose label starts so.
    Await(&'static str),
    /// Interrupt the turn.
    Interrupt,
    /// Read to an approval and allow it.
    Allow,
}

fn play(scenario: &str, protocol: Protocol, steps: &[Step]) {
    let replay = Replay::load(&fixture(scenario, protocol)).unwrap();
    let mut prompts = replay.prompts.clone().into_iter();
    let name = format!("{scenario}-{protocol:?}");
    let mut session = session(&replay, &name);
    session.start_turn(&prompts.next().unwrap()).unwrap();
    for step in steps {
        match *step {
            Step::Done(want) => {
                let events = until_done(session.as_mut());
                assert_eq!(end(&events), Some(want), "{name}: {events:#?} {:?}", replay.state());
            }
            Step::Start => session.start_turn(&prompts.next().unwrap()).unwrap(),
            Step::Steer => session.steer_turn(&prompts.next().unwrap()).unwrap(),
            Step::Await(label) => assert!(
                replay.wait_until(WAIT, |state| state
                    .waiting
                    .as_deref()
                    .is_some_and(|w| w.starts_with(label))),
                "{name}: {:?}",
                replay.state()
            ),
            Step::Interrupt => session.interrupt_turn().unwrap(),
            Step::Allow => {
                let mut request = None;
                while let Some(event) = session.next_event(WAIT) {
                    if let HarnessEvent::Approval { request_ref, .. } = event {
                        request = Some(request_ref);
                        break;
                    }
                }
                let request = request.unwrap_or_else(|| panic!("{name}: no approval {:?}", replay.state()));
                session.respond(&request, &crate::driver::Decision::Allow).unwrap();
            }
        }
    }
    finish(&replay, session);
}

#[test]
fn every_t3_scenario_plays_on_both_drivers() {
    use Step::{Allow, Await, Done, Interrupt, Start, Steer};
    let ok = Done(TurnEnd::Completed);
    let stopped = Done(TurnEnd::Interrupted);
    for protocol in [Protocol::Codex, Protocol::Claude] {
        let interrupt = match protocol {
            Protocol::Codex => "turn/interrupt",
            Protocol::Claude => "query.interrupt",
        };
        play("simple", protocol, &[ok]);
        play("multi_turn", protocol, &[ok, Start, ok]);
        play("queued_turn", protocol, &[ok, Start, ok]);
        play("message_steering", protocol, &[Steer, ok]);
        play("turn_interrupt", protocol, &[Await(interrupt), Interrupt, stopped]);
        play(
            "turn_interrupt_mid_tool",
            protocol,
            &[Await(interrupt), Interrupt, stopped],
        );
        play("tool_call_read_only_on_request", protocol, &[Allow, ok]);
    }
}
