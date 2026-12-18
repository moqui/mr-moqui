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

//! `code-exec`, the command server of the `work` container, and the client that `moqui-sh` uses (plan 02 §5.2,
//! plan 11 §5.6 H4).
//!
//! 1. The harness runs in the `agent` container as UID 1001. `moqui-sh` is first on its PATH as `bash`, `sh` and `zsh`.
//! 2. `moqui-sh` sends one `spawn` request over the exec socket. `code-exec` runs as UID 1002 in `work`.
//! 3. `code-exec` reads the peer UID with `SO_PEERCRED`. Only a task UID can spawn. Only a control UID can set the
//!    active attempt or revoke it.
//! 4. A spawn names its `runId`. `code-exec` refuses a spawn for another attempt.
//! 5. `code-exec` resolves `cwd` inside the workspace root, builds the environment fresh from an allow-list, and starts
//!    the command in its own process group with `oom_score_adj` 1000.
//! 6. A timeout, an idle limit, an output cap, a lost client or a revoke kills the whole process group.
//!
//! The protocol is JSON lines. Each line is one [`Request`] or one [`Event`]. Byte data is base64.

use std::collections::{BTreeMap, HashMap};
#[cfg(unix)]
use std::io::{self, BufRead, BufReader, Read, Write};
#[cfg(not(unix))]
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(unix)]
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Component, Path, PathBuf};
#[cfg(unix)]
use std::process::{Command, Stdio};
#[cfg(unix)]
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
#[cfg(unix)]
use std::time::{Duration, Instant};
#[cfg(not(unix))]
use std::time::Duration;

#[cfg(unix)]
use base64::Engine as _;
use serde::{Deserialize, Serialize};

/// `exec::MAX_SPAWNS`: the spawns that run at the same time in one pod (seed `execution/spawns`).
pub const MAX_SPAWNS: usize = 16;
/// `exec::MAX_OUTPUT`: the stdout and stderr bytes of one spawn (seed `execution/spawn-output-bytes`).
pub const MAX_OUTPUT: u64 = 64 * 1024 * 1024;
/// The largest request line. A longer line closes the connection.
pub const MAX_LINE: usize = 1024 * 1024;
/// The argv and env bytes of one spawn.
pub const MAX_ARGV_BYTES: usize = 256 * 1024;
/// The bytes of one output frame.
#[cfg(unix)]
const CHUNK: usize = 32 * 1024;
/// The time that `code-exec` waits for the pipes to close after the group is killed.
#[cfg(unix)]
const DRAIN: Duration = Duration::from_secs(2);

#[cfg(unix)]
fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

/// One spawn request. The fields follow plan 02 §5.2.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spawn {
    pub spawn_id: String,
    pub run_id: String,
    pub argv: Vec<String>,
    /// Relative to the workspace root, or absolute inside it.
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub tty: bool,
    #[serde(default)]
    pub timeout_seconds: u64,
    #[serde(default)]
    pub idle_seconds: u64,
}

/// A line from a client.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Request {
    Spawn(Spawn),
    /// Bytes for the stdin of the running spawn.
    Stdin {
        data: String,
    },
    /// Close the stdin of the running spawn.
    Eof,
    /// Control: make `run_id` the active attempt. Spawns of an earlier attempt are killed.
    #[serde(rename_all = "camelCase")]
    Attempt {
        run_id: String,
    },
    /// Control: kill every spawn and clear the active attempt.
    Revoke,
}

/// Why a spawn ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EndReason {
    Exited,
    Timeout,
    Idle,
    Output,
    Revoked,
    /// The client closed the connection.
    Lost,
}

/// A line from `code-exec`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ev", rename_all = "camelCase")]
pub enum Event {
    #[serde(rename_all = "camelCase")]
    Accepted {
        spawn_id: String,
    },
    Refused {
        reason: Refusal,
    },
    Out {
        data: String,
    },
    Err {
        data: String,
    },
    Exit {
        code: Option<i32>,
        signal: Option<i32>,
        reason: EndReason,
    },
    /// A control request is done.
    Ok,
}

/// Why `code-exec` refuses a request. Nothing runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Refusal {
    /// The peer UID may not make this request.
    Peer,
    /// No attempt is active, or the spawn names another one.
    Attempt,
    /// [`MAX_SPAWNS`] spawns run.
    Busy,
    /// A spawn with this ID runs.
    Duplicate,
    /// The argv is empty, too long, or holds a NUL byte.
    Argv,
    /// The cwd is outside the workspace root, or is not a directory.
    Cwd,
    /// The PoC has no pseudo-terminal.
    Tty,
    /// The first line is not a spawn or a control request.
    Protocol,
    /// The command did not start.
    Start,
}

/// What `code-exec` allows.
#[derive(Clone, Debug)]
pub struct Policy {
    /// The workspace root. Every cwd resolves inside it.
    pub root: PathBuf,
    /// Peers that may spawn (the harness, UID 1001).
    pub task_uids: Vec<u32>,
    /// Peers that may set the attempt and revoke (the runner).
    pub control_uids: Vec<u32>,
    /// Variables that every spawn gets, such as `PATH`, `HOME` and `LANG`.
    pub base_env: BTreeMap<String, String>,
    /// Names that a spawn request may set. Every other name is dropped.
    pub env_allow: Vec<String>,
    pub max_spawns: usize,
    pub max_output: u64,
    /// The longest run. A request asks for less, or gets this.
    pub max_timeout: Duration,
    /// The idle limit when a request names none.
    pub default_idle: Duration,
    /// Write `oom_score_adj` 1000 for each spawn.
    pub oom_adjust: bool,
}

impl Policy {
    /// A policy with the default limits for `root`.
    #[must_use]
    pub fn new(root: PathBuf, task_uids: Vec<u32>, control_uids: Vec<u32>) -> Self {
        let mut base_env = BTreeMap::new();
        base_env.insert("PATH".to_owned(), "/usr/local/bin:/usr/bin:/bin".to_owned());
        base_env.insert("LANG".to_owned(), "C.UTF-8".to_owned());
        Self {
            root,
            task_uids,
            control_uids,
            base_env,
            env_allow: ["TERM", "COLUMNS", "LINES", "TZ", "CI", "NO_COLOR", "GIT_PAGER", "PAGER"]
                .iter()
                .map(|&s| s.to_owned())
                .collect(),
            max_spawns: MAX_SPAWNS,
            max_output: MAX_OUTPUT,
            max_timeout: Duration::from_secs(4 * 3600),
            default_idle: Duration::from_secs(10 * 60),
            oom_adjust: true,
        }
    }
}

/// A checked spawn, ready to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
    pub spawn_id: String,
    pub run_id: String,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub timeout: Duration,
    pub idle: Duration,
}

#[derive(Default)]
struct State {
    attempt: Option<String>,
    /// spawnId to (runId, process group).
    running: HashMap<String, (String, u32)>,
}

/// Resolve `cwd` inside `root`. Symlinks resolve first, so a link out of the root is refused.
///
/// # Errors
///
/// [`Refusal::Cwd`] when the path leaves the root, does not exist, or is not a directory.
pub fn resolve_cwd(root: &Path, cwd: &str) -> Result<PathBuf, Refusal> {
    let root = root.canonicalize().map_err(|_| Refusal::Cwd)?;
    let asked = Path::new(cwd);
    if asked.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(Refusal::Cwd);
    }
    let joined = if asked.is_absolute() {
        asked.to_path_buf()
    } else {
        root.join(asked)
    };
    let real = joined.canonicalize().map_err(|_| Refusal::Cwd)?;
    if !real.starts_with(&root) || !real.is_dir() {
        return Err(Refusal::Cwd);
    }
    Ok(real)
}

/// Check one spawn against the policy and the active attempt. Pure, apart from the cwd lookup.
///
/// # Errors
///
/// The first [`Refusal`] that applies.
pub fn check(
    policy: &Policy,
    attempt: Option<&str>,
    running: usize,
    duplicate: bool,
    peer_uid: u32,
    spawn: &Spawn,
) -> Result<Prepared, Refusal> {
    if !policy.task_uids.contains(&peer_uid) {
        return Err(Refusal::Peer);
    }
    if attempt != Some(spawn.run_id.as_str()) {
        return Err(Refusal::Attempt);
    }
    if spawn.tty {
        return Err(Refusal::Tty);
    }
    if duplicate {
        return Err(Refusal::Duplicate);
    }
    if running >= policy.max_spawns {
        return Err(Refusal::Busy);
    }
    let size: usize = spawn.argv.iter().map(String::len).sum::<usize>()
        + spawn.env.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>();
    if spawn.argv.is_empty()
        || spawn.argv[0].is_empty()
        || size > MAX_ARGV_BYTES
        || spawn.argv.iter().chain(spawn.env.values()).any(|a| a.contains('\0'))
    {
        return Err(Refusal::Argv);
    }
    let cwd = resolve_cwd(&policy.root, &spawn.cwd)?;
    let mut env = policy.base_env.clone();
    for (name, value) in &spawn.env {
        if policy.env_allow.iter().any(|allowed| allowed == name) {
            env.insert(name.clone(), value.clone());
        }
    }
    let timeout = match spawn.timeout_seconds {
        0 => policy.max_timeout,
        secs => Duration::from_secs(secs).min(policy.max_timeout),
    };
    let idle = match spawn.idle_seconds {
        0 => policy.default_idle,
        secs => Duration::from_secs(secs),
    };
    Ok(Prepared {
        spawn_id: spawn.spawn_id.clone(),
        run_id: spawn.run_id.clone(),
        argv: spawn.argv.clone(),
        cwd,
        env,
        timeout,
        idle,
    })
}

#[cfg(unix)]
fn kill_group(pgid: u32) {
    if let Some(pid) = i32::try_from(pgid).ok().and_then(rustix::process::Pid::from_raw) {
        // ESRCH: the group is gone already.
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
}

#[cfg(not(unix))]
fn kill_group(_pgid: u32) {}

#[cfg(unix)]
fn send(writer: &mut UnixStream, event: &Event) -> io::Result<()> {
    let mut line = serde_json::to_vec(event).map_err(io::Error::other)?;
    line.push(b'\n');
    writer.write_all(&line)
}

/// Read one line of at most [`MAX_LINE`] bytes. `None` at end of stream or on a longer line.
#[cfg(unix)]
fn read_line<R: BufRead>(reader: &mut R) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let limit = u64::try_from(MAX_LINE).unwrap_or(u64::MAX) + 1;
    match reader.take(limit).read_until(b'\n', &mut buf) {
        Ok(0) | Err(_) => None,
        Ok(_) if buf.len() > MAX_LINE => None,
        Ok(_) => Some(buf),
    }
}

/// One line on stderr for the container log. No request data goes here.
#[cfg(unix)]
fn log(message: &str) {
    eprintln!("code-exec: {message}");
}

impl Request {
    /// The request kind, for the log.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Spawn(_) => "spawn",
            Self::Stdin { .. } => "stdin",
            Self::Eof => "eof",
            Self::Attempt { .. } => "attempt",
            Self::Revoke => "revoke",
        }
    }
}

/// The peer UID of a connection, from `SO_PEERCRED`.
///
/// This reads the raw `ucred`. A peer in another container has pid 0, because its PID namespace is not visible.
/// `rustix::net::sockopt::socket_peercred` stores the pid as `NonZero`, so it reports that peer as an error.
///
/// # Errors
///
/// The socket option is not readable.
#[cfg(unix)]
pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    use std::os::fd::AsRawFd as _;
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut len = libc::socklen_t::try_from(std::mem::size_of::<libc::ucred>()).map_err(io::Error::other)?;
    // SAFETY: the fd is open for the life of `stream`, and `cred` and `len` are valid for the size passed.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            std::ptr::from_mut(&mut cred).cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if usize::try_from(len).ok() != Some(std::mem::size_of::<libc::ucred>()) || cred.uid == u32::MAX {
        return Err(io::Error::other("short SO_PEERCRED"));
    }
    Ok(cred.uid)
}

#[cfg(unix)]
enum Msg {
    Out(Vec<u8>),
    Err(Vec<u8>),
    Closed,
    Exited(std::process::ExitStatus),
    /// The client closed the connection, or sent a bad line.
    Lost,
}

#[cfg(unix)]
fn pump(mut pipe: impl Read + Send + 'static, out: bool, send: mpsc::Sender<Msg>) {
    // limit: exec.spawn (one reader per pipe of a counted spawn)
    std::thread::spawn(move || {
        let mut buf = vec![0u8; CHUNK];
        loop {
            match pipe.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let chunk = buf[..n].to_vec();
                    let msg = if out { Msg::Out(chunk) } else { Msg::Err(chunk) };
                    if send.send(msg).is_err() {
                        return;
                    }
                }
            }
        }
        let _ = send.send(Msg::Closed);
    });
}

/// The `code-exec` server. Clone it to share the state with an accept loop.
#[derive(Clone)]
pub struct Server {
    #[cfg_attr(not(unix), allow(dead_code))]
    policy: Arc<Policy>,
    state: Arc<Mutex<State>>,
}

impl Server {
    #[must_use]
    pub fn new(policy: Policy) -> Self {
        Self {
            policy: Arc::new(policy),
            state: Arc::new(Mutex::new(State::default())),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The spawns that run now.
    #[must_use]
    pub fn running(&self) -> usize {
        self.state().running.len()
    }

    /// Set the active attempt, as a control peer does. Spawns of other attempts are killed.
    pub fn set_attempt(&self, run_id: &str) {
        let mut state = self.state();
        state.attempt = Some(run_id.to_owned());
        for (owner, pgid) in state.running.values() {
            if owner != run_id {
                kill_group(*pgid);
            }
        }
    }

    /// Kill every spawn and clear the attempt, as a control peer does.
    pub fn revoke(&self) {
        let mut state = self.state();
        state.attempt = None;
        for (_, pgid) in state.running.values() {
            kill_group(*pgid);
        }
    }

    /// Accept connections until the listener fails. Each connection runs on its own thread.
    ///
    /// # Errors
    ///
    /// The listener fails.
    #[cfg(unix)]
    pub fn serve(&self, listener: &UnixListener) -> io::Result<()> {
        for stream in listener.incoming() {
            let stream = stream?;
            let server = self.clone();
            // limit: exec.spawn (a connection holds at most one spawn; spawns are counted in check)
            std::thread::spawn(move || server.handle(stream));
        }
        Ok(())
    }

    /// Serve one connection: one control request, or one spawn to its end.
    #[cfg(unix)]
    pub fn handle(&self, stream: UnixStream) {
        let mut writer = match stream.try_clone() {
            Ok(writer) => writer,
            Err(err) => return log(&format!("clone: {err}")),
        };
        let mut reader = BufReader::new(stream);
        let uid = match peer_uid(&writer) {
            Ok(uid) => uid,
            Err(err) => return log(&format!("peer credentials: {err}")),
        };
        let line = read_line(&mut reader);
        let request = line
            .as_deref()
            .and_then(|line| serde_json::from_slice::<Request>(line).ok());
        log(&format!(
            "peer {uid}: {}",
            request.as_ref().map_or("bad request", Request::name)
        ));
        let reply = match request {
            Some(Request::Attempt { run_id }) if self.policy.control_uids.contains(&uid) => {
                self.set_attempt(&run_id);
                Event::Ok
            }
            Some(Request::Revoke) if self.policy.control_uids.contains(&uid) => {
                self.revoke();
                Event::Ok
            }
            Some(Request::Attempt { .. } | Request::Revoke) => Event::Refused { reason: Refusal::Peer },
            Some(Request::Spawn(spawn)) => {
                self.spawn(uid, &spawn, reader, writer);
                return;
            }
            _ => Event::Refused {
                reason: Refusal::Protocol,
            },
        };
        let _ = send(&mut writer, &reply);
    }

    #[cfg(unix)]
    fn spawn(&self, uid: u32, spawn: &Spawn, reader: BufReader<UnixStream>, mut writer: UnixStream) {
        let checked = {
            let state = self.state();
            check(
                &self.policy,
                state.attempt.as_deref(),
                state.running.len(),
                state.running.contains_key(&spawn.spawn_id),
                uid,
                spawn,
            )
            .map(|prepared| (prepared, state))
        };
        let (prepared, mut state) = match checked {
            Ok(ok) => ok,
            Err(reason) => {
                log(&format!("refused {reason:?}"));
                let _ = send(&mut writer, &Event::Refused { reason });
                return;
            }
        };
        // limit: exec.spawn (counted against max_spawns in check, under the state lock)
        let mut command = Command::new(&prepared.argv[0]);
        command
            .args(&prepared.argv[1..])
            .current_dir(&prepared.cwd)
            .env_clear()
            .envs(&prepared.env)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = match crate::host::spawn_retrying(&mut command) {
            Ok(child) => child,
            Err(_) => {
                drop(state);
                let _ = send(&mut writer, &Event::Refused { reason: Refusal::Start });
                return;
            }
        };
        let pgid = child.id();
        state
            .running
            .insert(prepared.spawn_id.clone(), (prepared.run_id.clone(), pgid));
        drop(state);
        if self.policy.oom_adjust {
            // limit: exec.spawn (one small /proc write per counted spawn)
            let _ = std::fs::write(format!("/proc/{pgid}/oom_score_adj"), "1000");
        }
        let (tx, rx) = mpsc::channel();
        if let Some(out) = child.stdout.take() {
            pump(out, true, tx.clone());
        }
        if let Some(err) = child.stderr.take() {
            pump(err, false, tx.clone());
        }
        relay_stdin(reader, child.stdin.take(), tx.clone());
        let wait_tx = tx;
        // limit: exec.spawn (one waiter per counted spawn)
        std::thread::spawn(move || {
            if let Ok(status) = child.wait() {
                let _ = wait_tx.send(Msg::Exited(status));
            }
        });
        let ok = send(
            &mut writer,
            &Event::Accepted {
                spawn_id: prepared.spawn_id.clone(),
            },
        )
        .is_ok();
        let (status, mut reason) = self.watch(&prepared, pgid, &rx, &mut writer, ok);
        if reason == EndReason::Exited && self.state().attempt.as_deref() != Some(prepared.run_id.as_str()) {
            reason = EndReason::Revoked;
        }
        self.state().running.remove(&prepared.spawn_id);
        log(&format!("spawn ended {reason:?}"));
        let _ = send(
            &mut writer,
            &Event::Exit {
                code: status.and_then(|s| s.code()),
                signal: status.and_then(|s| s.signal()),
                reason,
            },
        );
    }

    /// Relay output until the command exits and both pipes close. Kill the group on a limit.
    #[cfg(unix)]
    fn watch(
        &self,
        prepared: &Prepared,
        pgid: u32,
        rx: &mpsc::Receiver<Msg>,
        writer: &mut UnixStream,
        mut connected: bool,
    ) -> (Option<std::process::ExitStatus>, EndReason) {
        let deadline = Instant::now() + prepared.timeout;
        let mut idle_until = Instant::now() + prepared.idle;
        let mut reason = EndReason::Exited;
        let mut killed = false;
        let mut status = None;
        let mut open = 2;
        let mut total = 0u64;
        let mut drain_until: Option<Instant> = None;
        if !connected {
            reason = EndReason::Lost;
            kill_group(pgid);
            killed = true;
        }
        while status.is_none() || open > 0 {
            let now = Instant::now();
            let until = drain_until.unwrap_or_else(|| deadline.min(idle_until));
            if now >= until {
                if drain_until.is_some() {
                    break;
                }
                if !killed {
                    reason = if now >= deadline {
                        EndReason::Timeout
                    } else {
                        EndReason::Idle
                    };
                    kill_group(pgid);
                    killed = true;
                }
                drain_until = Some(now + DRAIN);
                continue;
            }
            match rx.recv_timeout(until - now) {
                Ok(Msg::Out(data) | Msg::Err(data)) if killed => drop(data),
                Ok(msg @ (Msg::Out(_) | Msg::Err(_))) => {
                    idle_until = Instant::now() + prepared.idle;
                    let (data, out) = match msg {
                        Msg::Out(data) => (data, true),
                        Msg::Err(data) => (data, false),
                        _ => continue,
                    };
                    total += u64::try_from(data.len()).unwrap_or(u64::MAX);
                    if total > self.policy.max_output {
                        reason = EndReason::Output;
                        kill_group(pgid);
                        killed = true;
                        continue;
                    }
                    let text = b64().encode(&data);
                    let event = if out {
                        Event::Out { data: text }
                    } else {
                        Event::Err { data: text }
                    };
                    if connected && send(writer, &event).is_err() {
                        connected = false;
                        reason = EndReason::Lost;
                        kill_group(pgid);
                        killed = true;
                    }
                }
                Ok(Msg::Closed) => open -= 1,
                Ok(Msg::Exited(exit)) => {
                    status = Some(exit);
                    // A background job keeps the pipes open. The leader is gone, so end the group.
                    kill_group(pgid);
                    if drain_until.is_none() {
                        drain_until = Some(Instant::now() + DRAIN);
                    }
                }
                Ok(Msg::Lost) => {
                    if !killed {
                        reason = EndReason::Lost;
                        kill_group(pgid);
                        killed = true;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        (status, reason)
    }
}

/// Copy `stdin` frames from the client to the command. A closed connection or a bad line sends [`Msg::Lost`].
#[cfg(unix)]
fn relay_stdin(mut reader: BufReader<UnixStream>, stdin: Option<std::process::ChildStdin>, tx: mpsc::Sender<Msg>) {
    // limit: exec.spawn (one stdin relay per counted spawn)
    std::thread::spawn(move || {
        let mut stdin = stdin;
        loop {
            let Some(line) = read_line(&mut reader) else {
                let _ = tx.send(Msg::Lost);
                return;
            };
            match serde_json::from_slice::<Request>(&line) {
                Ok(Request::Stdin { data }) => {
                    let Ok(bytes) = b64().decode(data) else {
                        let _ = tx.send(Msg::Lost);
                        return;
                    };
                    if let Some(pipe) = stdin.as_mut() {
                        if pipe.write_all(&bytes).is_err() {
                            stdin = None;
                        }
                    }
                }
                Ok(Request::Eof) => stdin = None,
                _ => {
                    let _ = tx.send(Msg::Lost);
                    return;
                }
            }
        }
    });
}

/// The end of a spawn, as the client sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Refused(Refusal),
    Exited {
        code: Option<i32>,
        signal: Option<i32>,
        reason: EndReason,
    },
}

impl Outcome {
    /// The exit code of a shell: the code, 128 + the signal, or 126 for a refusal.
    #[must_use]
    pub fn shell_code(&self) -> i32 {
        match self {
            Self::Refused(_) => 126,
            Self::Exited { code: Some(code), .. } => *code,
            Self::Exited {
                signal: Some(signal), ..
            } => 128 + signal,
            Self::Exited { .. } => 1,
        }
    }
}

#[cfg(unix)]
fn write_line(stream: &mut UnixStream, request: &Request) -> io::Result<()> {
    let mut line = serde_json::to_vec(request).map_err(io::Error::other)?;
    line.push(b'\n');
    stream.write_all(&line)
}

#[cfg(unix)]
fn read_event(reader: &mut BufReader<UnixStream>) -> io::Result<Event> {
    let line = read_line(reader).ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "exec socket closed"))?;
    serde_json::from_slice(&line).map_err(io::Error::other)
}

/// Send one control request.
///
/// # Errors
///
/// The socket fails, or `code-exec` refuses the request.
#[cfg(unix)]
pub fn control(socket: &Path, request: &Request) -> io::Result<()> {
    // limit: exec.spawn (one control connection per call)
    let mut stream = UnixStream::connect(socket)?;
    write_line(&mut stream, request)?;
    match read_event(&mut BufReader::new(stream))? {
        Event::Ok => Ok(()),
        other => Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{other:?}"))),
    }
}

/// Send one control request.
///
/// # Errors
///
/// Always returns [`io::ErrorKind::Unsupported`] on non-Unix platforms.
#[cfg(not(unix))]
pub fn control(_socket: &Path, _request: &Request) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "code-exec requires Unix"))
}

/// Run one spawn through `code-exec`: relay `stdin` until its end, and write the output to `out` and `err`.
///
/// # Errors
///
/// The socket fails, or the server breaks the protocol.
#[cfg(unix)]
pub fn call(
    socket: &Path,
    spawn: &Spawn,
    stdin: impl Read + Send + 'static,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> io::Result<Outcome> {
    // limit: exec.spawn (one connection per spawn)
    let mut stream = UnixStream::connect(socket)?;
    write_line(&mut stream, &Request::Spawn(spawn.clone()))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    match read_event(&mut reader)? {
        Event::Accepted { .. } => {}
        Event::Refused { reason } => return Ok(Outcome::Refused(reason)),
        other => return Err(io::Error::other(format!("unexpected {other:?}"))),
    }
    let mut writer = stream;
    // limit: exec.spawn (one stdin relay per call)
    std::thread::spawn(move || {
        let mut stdin = stdin;
        let mut buf = vec![0u8; CHUNK];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let data = b64().encode(&buf[..n]);
                    if write_line(&mut writer, &Request::Stdin { data }).is_err() {
                        return;
                    }
                }
            }
        }
        // Dropping this clone does not close the socket: the reader clone keeps it open.
        let _ = write_line(&mut writer, &Request::Eof);
    });
    loop {
        match read_event(&mut reader)? {
            Event::Out { data } => out.write_all(&b64().decode(data).map_err(io::Error::other)?)?,
            Event::Err { data } => err.write_all(&b64().decode(data).map_err(io::Error::other)?)?,
            Event::Exit { code, signal, reason } => {
                out.flush()?;
                err.flush()?;
                return Ok(Outcome::Exited { code, signal, reason });
            }
            other => return Err(io::Error::other(format!("unexpected {other:?}"))),
        }
    }
}

/// Run one spawn through `code-exec`.
///
/// # Errors
///
/// Always returns [`io::ErrorKind::Unsupported`] on non-Unix platforms.
#[cfg(not(unix))]
pub fn call(
    _socket: &Path,
    _spawn: &Spawn,
    _stdin: impl Read + Send + 'static,
    _out: &mut dyn Write,
    _err: &mut dyn Write,
) -> io::Result<Outcome> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "code-exec requires Unix"))
}

/// Parse a comma-separated UID list, such as `1001,1002`. Bad entries are dropped.
#[must_use]
pub fn parse_uids(text: &str) -> Vec<u32> {
    text.split(',').filter_map(|s| s.trim().parse().ok()).collect()
}

#[cfg(all(test, unix))]
#[path = "exec_tests.rs"]
mod tests;
