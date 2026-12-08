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

use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::time::Duration;

use super::{log_path, HostError, LaunchSpec, Line, ProcessHost, Recv};

const WAIT: Duration = Duration::from_secs(5);

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agent-code-host-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn sh(script: &str, cwd: &std::path::Path) -> LaunchSpec {
    LaunchSpec {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: cwd.to_path_buf(),
        env: vec![("AGENT_CODE_TEST".into(), "set".into())],
        pass_env: vec![],
    }
}

#[test]
fn a_harness_reads_its_stdin_and_writes_lines_with_a_clean_environment_and_its_stderr_in_the_log() {
    let dir = dir("echo");
    // a name the server has that the launch does not pass must not reach the child
    let host = ProcessHost::new(dir.join("logs"), 4);
    let script =
        "read line; echo \"got $line\"; echo \"env ${AGENT_CODE_TEST:-none} ${CARGO_PKG_NAME:-none}\"; echo oops >&2";
    let mut process = host.spawn(&sh(script, &dir), "session/1").unwrap();
    assert_eq!(host.running(), 1);
    process.send_line("hello").unwrap();
    assert_eq!(process.recv(WAIT), Recv::Line(Line::Text("got hello".into())));
    assert_eq!(process.recv(WAIT), Recv::Line(Line::Text("env set none".into())));
    assert_eq!(process.recv(WAIT), Recv::Closed);
    let status = process.stop().unwrap();
    assert!(status.success());
    assert_eq!(host.running(), 0);
    let log = log_path(&dir.join("logs"), "session/1");
    assert!(log.ends_with("session_1.log"));
    assert_eq!(std::fs::read_to_string(log).unwrap(), "oops\n");
}

#[test]
fn the_host_refuses_past_its_session_limit_and_a_stop_gives_the_place_back() {
    let dir = dir("limit");
    let host = ProcessHost::new(dir.join("logs"), 1);
    let first = host.spawn(&sh("cat", &dir), "a").unwrap();
    assert!(matches!(host.spawn(&sh("cat", &dir), "b"), Err(HostError::Full(1))));
    // cat ends when its stdin closes, the first stop step
    assert!(first.stop().unwrap().success());
    let again = host.spawn(&sh("cat", &dir), "c").unwrap();
    again.stop();
    assert!(matches!(
        host.spawn(
            &LaunchSpec {
                program: dir.join("missing"),
                cwd: dir.clone(),
                ..LaunchSpec::default()
            },
            "d"
        ),
        Err(HostError::Spawn(_))
    ));
    assert_eq!(host.running(), 0);
}

#[test]
fn a_harness_that_ignores_stdin_and_sigterm_is_killed() {
    let dir = dir("stubborn");
    let host = ProcessHost::new(dir.join("logs"), 2).with_stop_grace(Duration::from_millis(300));
    // ignores TERM; `exec sleep` would lose the trap, so the shell waits on a child it re-runs
    let script = "trap '' TERM; echo ready; while :; do sleep 1; done";
    let process = host.spawn(&sh(script, &dir), "stubborn").unwrap();
    assert_eq!(process.recv(WAIT), Recv::Line(Line::Text("ready".into())));
    let status = process.stop().unwrap();
    assert_eq!(status.signal(), Some(9));
}

#[test]
fn a_harness_that_ends_on_sigterm_stops_at_the_second_step() {
    let dir = dir("term");
    let host = ProcessHost::new(dir.join("logs"), 2).with_stop_grace(Duration::from_millis(300));
    let process = host.spawn(&sh("echo ready; exec sleep 30", &dir), "term").unwrap();
    assert_eq!(process.recv(WAIT), Recv::Line(Line::Text("ready".into())));
    assert_eq!(process.stop().unwrap().signal(), Some(15));
}
