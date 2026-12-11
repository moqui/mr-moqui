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

//! H4 checks on one host (plan 11 §6.3 SEC-EXEC): the spawn contract, the peer and attempt gates, the cwd and env
//! rules, the limits, and the process-group kill. The cluster run is in deploy/poc.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

const RUN: &str = "run-1";

fn uid() -> u32 {
    rustix::process::getuid().as_raw()
}

struct Lab {
    root: PathBuf,
    socket: PathBuf,
    server: Server,
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.server.revoke();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn lab(name: &str, tune: impl FnOnce(&mut Policy)) -> Lab {
    let root = std::env::temp_dir().join(format!("moqui-exec-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("ws/sub")).unwrap();
    let mut policy = Policy::new(root.join("ws"), vec![uid()], vec![uid()]);
    policy.oom_adjust = true;
    tune(&mut policy);
    let server = Server::new(policy);
    server.set_attempt(RUN);
    let socket = root.join("exec.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let accept = server.clone();
    std::thread::spawn(move || accept.serve(&listener));
    Lab { root, socket, server }
}

fn spawn(argv: &[&str]) -> Spawn {
    Spawn {
        spawn_id: format!("s-{}", argv.join(" ").len()),
        run_id: RUN.to_owned(),
        argv: argv.iter().map(|&s| s.to_owned()).collect(),
        timeout_seconds: 30,
        ..Spawn::default()
    }
}

fn sh(script: &str) -> Spawn {
    spawn(&["/bin/sh", "-c", script])
}

fn run(lab: &Lab, request: &Spawn, stdin: &'static [u8]) -> (Outcome, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let outcome = call(&lab.socket, request, stdin, &mut out, &mut err).unwrap();
    (
        outcome,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

fn exited(code: i32) -> Outcome {
    Outcome::Exited {
        code: Some(code),
        signal: None,
        reason: EndReason::Exited,
    }
}

fn killed(reason: EndReason) -> Outcome {
    Outcome::Exited {
        code: None,
        signal: Some(9),
        reason,
    }
}

#[test]
fn exec_runs_a_command_and_relays_stdin_stdout_and_stderr() {
    let lab = lab("echo", |_| {});
    let (outcome, out, err) = run(&lab, &sh("echo hi; echo oops >&2; exit 3"), b"");
    assert_eq!((outcome, out.as_str(), err.as_str()), (exited(3), "hi\n", "oops\n"));
    let (outcome, out, _) = run(&lab, &spawn(&["cat"]), b"line one\nline two\n");
    assert_eq!((outcome, out.as_str()), (exited(0), "line one\nline two\n"));
    assert_eq!(exited(3).shell_code(), 3);
    assert_eq!(killed(EndReason::Timeout).shell_code(), 137);
    assert_eq!(Outcome::Refused(Refusal::Cwd).shell_code(), 126);
    assert_eq!(lab.server.running(), 0);
}

#[test]
fn exec_resolves_cwd_inside_the_root_and_refuses_an_escape() {
    let lab = lab("cwd", |_| {});
    let ws = lab.root.join("ws").canonicalize().unwrap();
    let mut request = spawn(&["pwd"]);
    request.cwd = "sub".to_owned();
    let (outcome, out, _) = run(&lab, &request, b"");
    assert_eq!((outcome, out.trim()), (exited(0), ws.join("sub").to_str().unwrap()));
    request.cwd = ws.join("sub").to_string_lossy().into_owned();
    assert_eq!(
        run(&lab, &request, b"").0,
        exited(0),
        "an absolute path inside the root"
    );
    std::os::unix::fs::symlink(&lab.root, ws.join("out")).unwrap();
    for cwd in ["../", "sub/../..", "/", "out", "missing"] {
        request.cwd = cwd.to_owned();
        assert_eq!(run(&lab, &request, b"").0, Outcome::Refused(Refusal::Cwd), "cwd {cwd}");
    }
    request.cwd = lab.root.to_string_lossy().into_owned();
    assert_eq!(
        run(&lab, &request, b"").0,
        Outcome::Refused(Refusal::Cwd),
        "the parent of the root"
    );
}

#[test]
fn exec_builds_env_fresh_from_the_allow_list() {
    let lab = lab("env", |_| {});
    let mut request = spawn(&["env"]);
    request.env.insert("TERM".to_owned(), "xterm".to_owned());
    request
        .env
        .insert("AWS_SECRET_ACCESS_KEY".to_owned(), "nope".to_owned());
    request.env.insert("PATH".to_owned(), "/evil".to_owned());
    request.env.insert("LD_PRELOAD".to_owned(), "/evil.so".to_owned());
    let (outcome, out, _) = run(&lab, &request, b"");
    assert_eq!(outcome, exited(0));
    let mut names: Vec<&str> = out.lines().filter_map(|l| l.split('=').next()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["LANG", "PATH", "TERM"],
        "nothing from the server process or the request leaks: {out}"
    );
    assert!(out.contains("PATH=/usr/local/bin:/usr/bin:/bin") && out.contains("TERM=xterm"));
}

#[test]
fn exec_refuses_another_attempt_a_wrong_peer_and_bad_requests() {
    let lab = lab("gate", |_| {});
    let mut request = spawn(&["true"]);
    request.run_id = "run-0".to_owned();
    assert_eq!(run(&lab, &request, b"").0, Outcome::Refused(Refusal::Attempt));
    control(
        &lab.socket,
        &Request::Attempt {
            run_id: "run-0".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(run(&lab, &request, b"").0, exited(0), "the new attempt spawns");
    assert_eq!(
        run(&lab, &spawn(&["true"]), b"").0,
        Outcome::Refused(Refusal::Attempt),
        "the old one does not"
    );
    control(&lab.socket, &Request::Revoke).unwrap();
    assert_eq!(
        run(&lab, &request, b"").0,
        Outcome::Refused(Refusal::Attempt),
        "no attempt after revoke"
    );
    control(&lab.socket, &Request::Attempt { run_id: RUN.to_owned() }).unwrap();

    let mut tty = spawn(&["true"]);
    tty.tty = true;
    assert_eq!(run(&lab, &tty, b"").0, Outcome::Refused(Refusal::Tty));
    assert_eq!(run(&lab, &spawn(&[]), b"").0, Outcome::Refused(Refusal::Argv));
    assert_eq!(
        run(&lab, &spawn(&["echo", "a\0b"]), b"").0,
        Outcome::Refused(Refusal::Argv)
    );
    let long = "x".repeat(MAX_ARGV_BYTES + 1);
    assert_eq!(
        run(&lab, &spawn(&["echo", &long]), b"").0,
        Outcome::Refused(Refusal::Argv)
    );
    assert_eq!(
        run(&lab, &spawn(&["/no/such/binary"]), b"").0,
        Outcome::Refused(Refusal::Start)
    );

    // A bad first line.
    let mut raw = UnixStream::connect(&lab.socket).unwrap();
    raw.write_all(b"{\"op\":\"stdin\",\"data\":\"\"}\n").unwrap();
    let mut line = String::new();
    BufReader::new(raw).read_line(&mut line).unwrap();
    assert!(line.contains("\"protocol\""), "{line}");

    // Peers: the task UID is not a control UID, and a stranger can do nothing.
    let other = uid() + 1;
    let strict = self::lab("peer", |p| {
        p.task_uids = vec![other];
        p.control_uids = vec![other];
    });
    assert_eq!(run(&strict, &spawn(&["true"]), b"").0, Outcome::Refused(Refusal::Peer));
    assert!(control(&strict.socket, &Request::Revoke).is_err());
    assert!(control(&strict.socket, &Request::Attempt { run_id: "x".to_owned() }).is_err());
    let policy = Policy::new(PathBuf::from("/"), vec![1], vec![]);
    assert_eq!(
        check(&policy, Some(RUN), MAX_SPAWNS, false, 1, &spawn(&["true"])),
        Err(Refusal::Busy)
    );
    assert_eq!(
        check(&policy, Some(RUN), 0, true, 1, &spawn(&["true"])),
        Err(Refusal::Duplicate)
    );
}

#[test]
fn exec_kills_the_process_group_on_timeout_idle_and_output_cap() {
    let lab = lab("limits", |p| p.max_output = 64 * 1024);
    let start = Instant::now();
    let mut request = sh("sleep 30 & echo $!; wait");
    request.timeout_seconds = 1;
    let (outcome, out, _) = run(&lab, &request, b"");
    assert_eq!(outcome, killed(EndReason::Timeout));
    let child: i32 = out.trim().parse().unwrap();
    assert!(gone(child), "the background child {child} dies with the group");

    let mut request = sh("echo start; sleep 30");
    request.idle_seconds = 1;
    let (outcome, out, _) = run(&lab, &request, b"");
    assert_eq!((outcome, out.as_str()), (killed(EndReason::Idle), "start\n"));

    let (outcome, out, _) = run(&lab, &spawn(&["yes"]), b"");
    assert_eq!(outcome, killed(EndReason::Output));
    assert!(out.len() <= 64 * 1024, "{} bytes", out.len());

    // A detached job holds the pipes after the leader exits. The group kill ends it.
    let (outcome, out, _) = run(&lab, &sh("(sleep 30 & echo $!); echo done"), b"");
    assert_eq!(outcome, exited(0));
    let child: i32 = out.lines().next().unwrap().parse().unwrap();
    assert!(gone(child), "the detached child {child} is gone");
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
    assert_eq!(lab.server.running(), 0);
}

/// Whether `pid` has exited, or exits within 5 seconds. The pidfd wakes the poll on exit, so no timer polls.
fn gone(pid: i32) -> bool {
    let Some(pid) = rustix::process::Pid::from_raw(pid) else {
        return true;
    };
    let Ok(fd) = rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty()) else {
        return true;
    };
    let mut fds = [rustix::event::PollFd::new(&fd, rustix::event::PollFlags::IN)];
    let limit = rustix::event::Timespec { tv_sec: 5, tv_nsec: 0 };
    rustix::event::poll(&mut fds, Some(&limit)).is_ok_and(|ready| ready == 1)
}

/// A writer that reports its first write, so a test waits on output, not on a timer.
struct Signal(Option<mpsc::Sender<()>>);

impl Write for Signal {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(());
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn exec_revoke_and_a_new_attempt_kill_running_spawns() {
    let lab = lab("revoke", |_| {});
    for end in [
        Request::Revoke,
        Request::Attempt {
            run_id: "run-2".to_owned(),
        },
    ] {
        control(&lab.socket, &Request::Attempt { run_id: RUN.to_owned() }).unwrap();
        let (tx, ready) = mpsc::channel();
        let socket = lab.socket.clone();
        let waiter = std::thread::spawn(move || {
            let mut out = Signal(Some(tx));
            call(
                &socket,
                &sh("echo ready; sleep 30"),
                &b""[..],
                &mut out,
                &mut std::io::sink(),
            )
            .unwrap()
        });
        ready.recv().unwrap();
        assert_eq!(lab.server.running(), 1);
        control(&lab.socket, &end).unwrap();
        assert_eq!(waiter.join().unwrap(), killed(EndReason::Revoked), "{end:?}");
        assert_eq!(lab.server.running(), 0);
    }
}

#[test]
fn exec_kills_the_group_when_the_client_goes_away() {
    let lab = lab("lost", |_| {});
    let (client, server_side) = UnixStream::pair().unwrap();
    let server = lab.server.clone();
    let handler = std::thread::spawn(move || server.handle(server_side));
    let mut writer = client.try_clone().unwrap();
    let request = Request::Spawn(sh("echo $$; sleep 30"));
    writer
        .write_all(format!("{}\n", serde_json::to_string(&request).unwrap()).as_bytes())
        .unwrap();
    let mut reader = BufReader::new(client);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.contains("accepted"), "{line}");
    line.clear();
    reader.read_line(&mut line).unwrap();
    let Event::Out { data } = serde_json::from_str(&line).unwrap() else {
        panic!("{line}")
    };
    let pid: i32 = String::from_utf8(b64().decode(data).unwrap())
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    drop(reader);
    drop(writer);
    handler.join().unwrap();
    assert!(gone(pid), "the shell {pid} dies with the client");
    assert_eq!(lab.server.running(), 0);
    assert_eq!(parse_uids("1001, 1002,x,"), [1001, 1002]);
    assert!(resolve_cwd(Path::new("/no/such/root"), "").is_err());
}
