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

//! The process host (plans/agent-code/03-Providers.md section 4): it starts a harness CLI (Codex, Claude, ...) with
//! piped stdio, a clean environment and its stderr in a log file, and stops it in steps: close stdin, wait, SIGTERM,
//! wait, SIGKILL. The JavaScript host cannot start processes, so this is all here.
//!
//! | Item | Rule |
//! |---|---|
//! | Environment | [`moqui_lib::env::limit_child_env`] (`PATH`, `HOME`, the locale), the names the driver passes, then the launch's own variables (the account home, the instance's env rows). Ambient credentials are not passed |
//! | Stdout | Read by a thread as lines of at most [`MAX_LINE`] bytes; a longer line is dropped and reported |
//! | Stderr | Appended to `<log_dir>/<session>.log`, at most [`MAX_LOG`] bytes a session |
//! | Limit | At most `max_sessions` processes at once (`agent-code@max-sessions`, 16); the next start is refused |
//! | Stop | Close stdin, wait `stop_grace` (5 s), SIGTERM, wait `stop_grace`, SIGKILL |
//! | Launcher | A host made [`ProcessHost::with_launcher`] starts no process: the launcher gives the pipes (the replay tests) |

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

/// The longest stdout line a harness may send (a stream-JSON line carries whole tool outputs).
pub const MAX_LINE: usize = 16 * 1024 * 1024;
/// The most stderr bytes kept in a session's log file.
pub const MAX_LOG: u64 = 4 * 1024 * 1024;
/// The default `agent-code@max-sessions`.
pub const DEFAULT_MAX_SESSIONS: usize = 16;
/// Each wait of the stop steps.
pub const STOP_GRACE: Duration = Duration::from_secs(5);
/// How many times a spawn tries again on `ETXTBSY`.
const SPAWN_BUSY_TRIES: u32 = 5;
/// How long a stop waits for the stderr copy after the exit.
pub const LOG_FLUSH_WAIT: Duration = Duration::from_secs(1);

/// What to start.
#[derive(Debug, Clone, Default)]
pub struct LaunchSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Variables set on the child after the clean environment, such as `HOME` or `CODEX_HOME`.
    pub env: Vec<(String, String)>,
    /// Names of the server's environment the child also gets (a trailing `*` passes a prefix).
    pub pass_env: Vec<&'static str>,
}

/// Why a process did not start.
#[derive(Debug)]
pub enum HostError {
    /// `max_sessions` processes run already.
    Full(usize),
    /// The limit catalog refused the session (plan 34 section 1): no row, a zero row or a full one.
    Limit(String),
    /// The program could not be started.
    Spawn(String),
    /// The launch carries a subscription sign-in (plan 18 §1): a harness runs on an API key only.
    Account(String),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Full(max) => write!(f, "{max} harness sessions run already on this server"),
            Self::Limit(text) => write!(f, "the harness did not start: {text}"),
            Self::Spawn(text) | Self::Account(text) => write!(f, "the harness did not start: {text}"),
        }
    }
}

impl std::error::Error for HostError {}

/// The ends of a harness that is not a child process: what the driver writes, the lines it reads and the exit.
pub struct Pipes {
    pub stdin: Box<dyn Write + Send>,
    pub lines: Receiver<Line>,
    pub exited: Receiver<ExitStatus>,
}

/// Gives the pipes of a launch in place of a process (see [`ProcessHost::with_launcher`]).
pub type Launcher = Arc<dyn Fn(&LaunchSpec) -> Result<Pipes, HostError> + Send + Sync>;

/// Starts harness processes and counts them.
#[derive(Clone)]
pub struct ProcessHost {
    log_dir: PathBuf,
    max_sessions: usize,
    stop_grace: Duration,
    open: Arc<AtomicUsize>,
    launcher: Option<Launcher>,
    limits: Option<Arc<crate::limits::Ledger>>,
}

impl std::fmt::Debug for ProcessHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessHost")
            .field("log_dir", &self.log_dir)
            .field("max_sessions", &self.max_sessions)
            .field("launcher", &self.launcher.is_some())
            .field("limits", &self.limits.is_some())
            .finish_non_exhaustive()
    }
}

/// One running harness process.
pub struct HarnessProcess {
    pid: u32,
    stdin: Option<Box<dyn Write + Send>>,
    lines: Receiver<Line>,
    exited: Receiver<ExitStatus>,
    /// Closed when the stderr copy has written its last bytes.
    log_done: Receiver<()>,
    exit: Option<ExitStatus>,
    stop_grace: Duration,
    _slot: Slot,
}

/// One read from the harness's stdout.
#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    Text(String),
    /// A line over [`MAX_LINE`] bytes, dropped.
    TooLong,
}

/// The answer of [`HarnessProcess::recv`].
#[derive(Debug, PartialEq, Eq)]
pub enum Recv {
    Line(Line),
    Timeout,
    /// Stdout closed: the process ended or closed it.
    Closed,
}

struct Slot(Arc<AtomicUsize>, Option<(Arc<crate::limits::Ledger>, String)>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
        if let Some((ledger, booking)) = &self.1 {
            ledger.release(booking);
        }
    }
}

impl ProcessHost {
    #[must_use]
    pub fn new(log_dir: impl Into<PathBuf>, max_sessions: usize) -> Self {
        Self {
            log_dir: log_dir.into(),
            max_sessions,
            stop_grace: STOP_GRACE,
            open: Arc::new(AtomicUsize::new(0)),
            launcher: None,
            limits: None,
        }
    }

    /// The same host, but each spawn also reserves a session in `ledger` ([`crate::limits::HOST_SPAWN`]). With no
    /// catalog row the spawn is refused.
    #[must_use]
    pub fn with_limits(mut self, ledger: Arc<crate::limits::Ledger>) -> Self {
        self.limits = Some(ledger);
        self
    }

    /// The same host, but each spawn calls `launcher` for the pipes and starts no process (pid 0, no log). The
    /// session limit still counts.
    #[must_use]
    pub fn with_launcher(mut self, launcher: Launcher) -> Self {
        self.launcher = Some(launcher);
        self
    }

    /// The same host with another wait for each stop step (tests).
    #[must_use]
    pub fn with_stop_grace(mut self, grace: Duration) -> Self {
        self.stop_grace = grace;
        self
    }

    /// The processes running now.
    #[must_use]
    pub fn running(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }

    /// Start `spec` for `session_id`, whose stderr goes to `<log_dir>/<session_id>.log`.
    ///
    /// # Errors
    ///
    /// [`HostError::Account`] when the launch carries a subscription sign-in, [`HostError::Full`] at the session
    /// limit, [`HostError::Spawn`] when the program does not start.
    pub fn spawn(&self, spec: &LaunchSpec, session_id: &str) -> Result<HarnessProcess, HostError> {
        crate::account::check_launch(spec).map_err(HostError::Account)?;
        let taken = self.open.try_update(Ordering::SeqCst, Ordering::SeqCst, |open| {
            (open < self.max_sessions).then_some(open + 1)
        });
        if taken.is_err() {
            return Err(HostError::Full(self.max_sessions));
        }
        let booking = match &self.limits {
            None => None,
            Some(ledger) => {
                let ask = [crate::limits::Ask::work("sessions", 1)];
                let chain = [crate::limits::Scope::cell()];
                match ledger.reserve(&crate::limits::HOST_SPAWN, &chain, &ask, "", 0) {
                    Ok(booking) => Some((Arc::clone(ledger), booking.id)),
                    Err(refusal) => {
                        self.open.fetch_sub(1, Ordering::SeqCst);
                        return Err(HostError::Limit(refusal.to_string()));
                    }
                }
            }
        };
        let slot = Slot(Arc::clone(&self.open), booking);
        if let Some(launcher) = &self.launcher {
            let pipes = launcher(spec)?;
            // a closed channel: there is no stderr copy to wait for
            let (_, log_done) = mpsc::channel();
            return Ok(HarnessProcess {
                pid: 0,
                stdin: Some(pipes.stdin),
                lines: pipes.lines,
                exited: pipes.exited,
                log_done,
                exit: None,
                stop_grace: self.stop_grace,
                _slot: slot,
            });
        }
        // limit: host.spawn
        let mut command = Command::new(&spec.program);
        command.args(&spec.args).current_dir(&spec.cwd);
        moqui_lib::env::limit_child_env(&mut command, &spec.pass_env);
        for (name, value) in &spec.env {
            command.env(name, value);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = spawn_retrying(&mut command)
            .map_err(|err| HostError::Spawn(format!("{}: {err}", spec.program.display())))?;
        let pid = child.id();
        let stdin = child.stdin.take().map(|stdin| Box::new(stdin) as Box<dyn Write + Send>);
        let lines = read_lines(child.stdout.take());
        let log_done = copy_log(child.stderr.take(), &log_path(&self.log_dir, session_id));
        let exited = wait_for(child);
        Ok(HarnessProcess {
            pid,
            stdin,
            lines,
            exited,
            log_done,
            exit: None,
            stop_grace: self.stop_grace,
            _slot: slot,
        })
    }
}

/// Spawn, and spawn again a few times while exec fails with `ETXTBSY`: the binary is open for writing, by a CLI
/// self-update or by another thread's fork that still holds a just-written file before its own exec.
pub(crate) fn spawn_retrying(command: &mut Command) -> std::io::Result<Child> {
    #[cfg(unix)]
    let busy = Some(rustix::io::Errno::TXTBSY.raw_os_error());
    #[cfg(not(unix))]
    let busy: Option<i32> = None;
    let mut tries = 0;
    loop {
        match command.spawn() {
            Err(err) if err.raw_os_error() == busy && tries < SPAWN_BUSY_TRIES => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20 * u64::from(tries)));
            }
            other => return other,
        }
    }
}

/// The log file of a session: its id with every character other than a letter, digit, `-` or `_` as `_`.
#[must_use]
pub fn log_path(log_dir: &Path, session_id: &str) -> PathBuf {
    let name: String = session_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    log_dir.join(format!("{name}.log"))
}

fn read_lines(stdout: Option<std::process::ChildStdout>) -> Receiver<Line> {
    let (send, lines) = mpsc::channel();
    if let Some(stdout) = stdout {
        // limit: host.spawn, host.output (MAX_LINE)
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                let limit = u64::try_from(MAX_LINE).unwrap_or(u64::MAX) + 1;
                match (&mut reader).take(limit).read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                let line = if buf.len() > MAX_LINE && buf.last() != Some(&b'\n') {
                    // skip the rest of the long line
                    let mut rest = Vec::new();
                    if reader.read_until(b'\n', &mut rest).is_err() {
                        return;
                    }
                    Line::TooLong
                } else {
                    let text = String::from_utf8_lossy(&buf);
                    Line::Text(text.trim_end_matches(['\n', '\r']).to_string())
                };
                if send.send(line).is_err() {
                    return;
                }
            }
        });
    }
    lines
}

fn copy_log(stderr: Option<std::process::ChildStderr>, path: &Path) -> Receiver<()> {
    let (done, log_done) = mpsc::channel::<()>();
    let Some(mut stderr) = stderr else { return log_done };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // limit: host.spawn, host.output (MAX_LOG)
    let file = std::fs::OpenOptions::new().create(true).append(true).open(path);
    std::thread::spawn(move || {
        // dropped on return, which closes the channel
        let _done = done;
        let mut file = file.ok();
        let mut written = file.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
        let mut buf = [0u8; 8192];
        loop {
            let n = match stderr.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => n,
            };
            // past the cap the bytes are read and dropped, so the child never blocks on a full pipe
            if let Some(f) = file.as_mut() {
                let room = usize::try_from(MAX_LOG.saturating_sub(written)).unwrap_or(usize::MAX);
                let keep = n.min(room);
                if keep > 0 && f.write_all(&buf[..keep]).is_ok() {
                    written += keep as u64;
                }
            }
        }
    });
    log_done
}

fn wait_for(mut child: Child) -> Receiver<ExitStatus> {
    let (send, exited) = mpsc::channel();
    // limit: host.spawn
    std::thread::spawn(move || {
        if let Ok(status) = child.wait() {
            let _ = send.send(status);
        }
    });
    exited
}

impl HarnessProcess {
    /// The process id.
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Write one line (a newline is added) to the harness's stdin.
    ///
    /// # Errors
    ///
    /// When stdin is closed or the write fails.
    pub fn send_line(&mut self, line: &str) -> std::io::Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "stdin is closed"))?;
        stdin.write_all(line.as_bytes())?;
        stdin.write_all(b"\n")?;
        stdin.flush()
    }

    /// The next stdout line, waiting at most `timeout`.
    pub fn recv(&self, timeout: Duration) -> Recv {
        match self.lines.recv_timeout(timeout) {
            Ok(line) => Recv::Line(line),
            Err(RecvTimeoutError::Timeout) => Recv::Timeout,
            Err(RecvTimeoutError::Disconnected) => Recv::Closed,
        }
    }

    /// The exit status, when the process has ended.
    pub fn try_exit(&mut self) -> Option<ExitStatus> {
        if self.exit.is_none() {
            self.exit = self.exited.try_recv().ok();
        }
        self.exit
    }

    pub(crate) fn wait_exit(&mut self, timeout: Duration) -> Option<ExitStatus> {
        if self.exit.is_none() {
            self.exit = self.exited.recv_timeout(timeout).ok();
        }
        self.exit
    }

    #[cfg(unix)]
    fn signal(&self, signal: rustix::process::Signal) {
        // pid 0 is a launcher's harness: there is no process to signal (`Pid::from_raw(0)` is `None`)
        // the waiter thread has not reported an exit, so the pid is still this child's
        if let Some(pid) = i32::try_from(self.pid).ok().and_then(rustix::process::Pid::from_raw) {
            let _ = rustix::process::kill_process(pid, signal);
        }
    }

    fn signal_term(&self) {
        #[cfg(unix)]
        self.signal(rustix::process::Signal::TERM);
    }

    fn signal_kill(&self) {
        #[cfg(unix)]
        self.signal(rustix::process::Signal::KILL);
    }

    /// Stop the process in steps and wait for it: close stdin, wait, SIGTERM, wait, SIGKILL.
    pub fn stop(mut self) -> Option<ExitStatus> {
        let status = self.stop_steps();
        // the log has the last stderr bytes once stop returns; a grandchild that keeps stderr open delays it 1 s at most
        let _ = self.log_done.recv_timeout(LOG_FLUSH_WAIT);
        status
    }

    fn stop_steps(&mut self) -> Option<ExitStatus> {
        self.stdin = None;
        let grace = self.stop_grace;
        if let Some(status) = self.wait_exit(grace) {
            return Some(status);
        }
        tracing::warn!(
            "agent code: harness {} did not stop after its stdin closed; SIGTERM",
            self.pid
        );
        self.signal_term();
        if let Some(status) = self.wait_exit(grace) {
            return Some(status);
        }
        tracing::warn!("agent code: harness {} did not stop on SIGTERM; SIGKILL", self.pid);
        self.signal_kill();
        self.wait_exit(grace)
    }
}

impl Drop for HarnessProcess {
    /// A process dropped without [`HarnessProcess::stop`] is not left running: its stdin closes and it gets SIGTERM.
    fn drop(&mut self) {
        self.stdin = None;
        if self.try_exit().is_none() {
            self.signal_term();
        }
    }
}

#[cfg(all(test, unix))]
#[path = "host_tests.rs"]
mod tests;
