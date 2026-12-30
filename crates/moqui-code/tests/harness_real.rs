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

//! The drivers against the real `claude` and `codex` CLIs (the Rust half of `AgentCodeHarnessReal`,
//! plans/agent-code/15-Tests.md). Each test is ignored by default because it spends the signed-in account's usage,
//! and it skips when its CLI is not on `PATH` or in `~/.local/bin`.
//!
//! ```sh
//! cargo test -p moqui-code --test harness_real -- --ignored --nocapture --test-threads 1
//! ```

use std::path::PathBuf;
use std::time::{Duration, Instant};

use moqui_code::driver::claude::ClaudeDriver;
use moqui_code::driver::codex::CodexDriver;
use moqui_code::driver::{Decision, HarnessDriver, HarnessEvent, OpenSession, RuntimeMode, SessionRuntime, TurnEnd};
use moqui_code::host::ProcessHost;

const TURN_LIMIT: Duration = Duration::from_secs(180);

fn find(binary: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/bin"));
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .chain(home)
        .map(|dir| dir.join(binary))
        .find(|path| path.is_file())
}

fn work_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agent-code-real-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Run one turn to its end. Every approval is denied. Returns the events.
fn turn(session: &mut dyn SessionRuntime, text: &str) -> Vec<HarnessEvent> {
    session.start_turn(text).unwrap();
    let deadline = Instant::now() + TURN_LIMIT;
    let mut events = Vec::new();
    while Instant::now() < deadline {
        let Some(event) = session.next_event(Duration::from_secs(5)) else {
            continue;
        };
        eprintln!("  {event:?}");
        if let HarnessEvent::Approval { request_ref, .. } = &event {
            session
                .respond(request_ref, &Decision::Deny("the test denies every tool".into()))
                .unwrap();
        }
        let done = matches!(event, HarnessEvent::TurnDone { .. } | HarnessEvent::Exited { .. });
        events.push(event);
        if done {
            return events;
        }
    }
    panic!("the turn did not end in {TURN_LIMIT:?}: {events:?}");
}

fn reply(events: &[HarnessEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            HarnessEvent::MessageDone { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn completed(events: &[HarnessEvent]) {
    assert!(
        matches!(
            events.last(),
            Some(HarnessEvent::TurnDone {
                reason: TurnEnd::Completed,
                ..
            })
        ),
        "the turn did not complete: {events:?}"
    );
}

/// A turn, a denied tool approval, then a resume on a new process that remembers the first turn.
fn run(driver: &dyn HarnessDriver, program: PathBuf, model: Option<&str>, name: &str) {
    let dir = work_dir(name);
    let host = ProcessHost::new(dir.join("logs"), 2);
    let open = OpenSession {
        session_id: format!("{name}-1"),
        program: Some(program.clone()),
        cwd: dir.clone(),
        model: model.map(str::to_string),
        mode: RuntimeMode::Supervised,
        ..OpenSession::default()
    };
    let mut session = driver.open_session(open.clone(), &host).unwrap();

    let first = turn(
        session.as_mut(),
        "Reply with the single word pong and nothing else. Use no tools.",
    );
    completed(&first);
    assert!(
        reply(&first).to_lowercase().contains("pong"),
        "reply: {}",
        reply(&first)
    );
    assert!(
        first
            .iter()
            .any(|event| matches!(event, HarnessEvent::MessageDelta { .. })),
        "no text deltas"
    );
    let thread = session
        .native_thread_ref()
        .expect("the harness named its thread")
        .to_string();

    let second = turn(
        session.as_mut(),
        "Run the shell command `touch denied.txt` in the current directory with your shell tool. If it is refused, reply with the word refused.",
    );
    let approvals = second
        .iter()
        .filter(|event| matches!(event, HarnessEvent::Approval { .. }))
        .count();
    eprintln!("{name}: {approvals} approval(s) asked for and denied");
    assert!(approvals > 0, "supervised mode asked for no approval: {second:?}");
    assert!(!dir.join("denied.txt").exists(), "a denied command ran");
    session.stop();
    assert_eq!(host.running(), 0);

    let mut resumed = driver
        .open_session(
            OpenSession {
                session_id: format!("{name}-2"),
                resume: Some(thread.clone()),
                ..open
            },
            &host,
        )
        .unwrap();
    let third = turn(
        resumed.as_mut(),
        "Which single word did you reply with in your first answer? Reply with only that word.",
    );
    completed(&third);
    assert!(
        reply(&third).to_lowercase().contains("pong"),
        "the resumed thread forgot: {}",
        reply(&third)
    );
    assert_eq!(resumed.native_thread_ref(), Some(thread.as_str()));
    resumed.stop();
}

#[test]
#[ignore = "spends the signed-in Claude account's usage"]
fn claude_real() {
    let Some(program) = find("claude") else {
        eprintln!("skipped: no claude CLI");
        return;
    };
    run(&ClaudeDriver, program, Some("claude-haiku-5-5"), "claude");
}

#[test]
#[ignore = "spends the signed-in Codex account's usage"]
fn codex_real() {
    let Some(program) = find("codex") else {
        eprintln!("skipped: no codex CLI");
        return;
    };
    run(&CodexDriver, program, None, "codex");
}
