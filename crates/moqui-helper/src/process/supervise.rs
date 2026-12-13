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

//! The supervisor of a helper process: a thread that starts it, has the protocol's [`Layer`] say hello and watch it,
//! and starts it again with backoff when it ends or the layer's watchdog takes it as hung (see the module notes in
//! `process`).

use std::collections::VecDeque;
use std::io::{self, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::spawn::{HelperChild, HelperProcess, Spawn};
use crate::proto::{read_line, write_line, ReadLine, EXIT_VERSION};

/// What a helper's row says when its program is not installed.
pub const NOT_INSTALLED: &str = "needs moqui-gpl-helper installed";
/// How long a helper has to end after its standard input closes, before it is killed.
pub const STOP_GRACE: Duration = Duration::from_secs(3);
/// The helper's log lines kept.
pub const LOG_LINES: usize = 50;
/// The bytes of a log line kept (the helper writes at most 400).
pub const LOG_LINE_MAX: usize = 400;
/// The log lines a second passed on to `tracing`; past them they are only kept.
pub const LOG_RATE: u32 = 50;
/// The lines waiting for the writer thread; past them the helper is not reading its input.
pub const WRITE_QUEUE: usize = 64;
/// A run of the helper this long sets the backoff back to its least.
pub const RUN_LASTED: Duration = Duration::from_secs(60);
/// The longest the watch waits between the layer's ticks and watchdog checks, unless nudged.
const WATCH_TICK: Duration = Duration::from_millis(200);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The waits between runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Backoff {
    /// The first wait, and the wait after a run that lasted.
    pub min: Duration,
    /// The longest, doubling up to it; a helper refused at its hello always waits this.
    pub max: Duration,
    /// A run this long sets the wait back to `min`.
    pub lasted: Duration,
}

impl Backoff {
    pub fn new(min: Duration, max: Duration) -> Backoff {
        Backoff {
            min,
            max: max.max(min),
            lasted: RUN_LASTED,
        }
    }
}

/// How a helper's hello went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handshake {
    /// Agreed: the link is watched.
    Ready,
    /// Refused (another protocol version, another network): stopped, and started again only after the longest wait,
    /// since starting it again changes nothing until it is replaced. The reason is said.
    Refused(String),
    /// No answer in its time (or the helper ended first): killed and started again.
    NoAnswer,
}

/// Why a run of the helper ended, as the layer is told ([`Layer::ended`]). [`Ended::reason`] is the text a row says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Its arguments could not be made (the layer's reason).
    NotStarted(String),
    /// The program was not found.
    NotInstalled { program: String },
    /// It did not start, for another reason.
    NotSpawned(String),
    /// Refused at its hello (the layer's reason).
    Refused(String),
    /// This side ended it: taken as hung by the layer's watchdog, or no answer to its hello (why).
    Killed(String),
    /// It ended by itself (its output closed): its exit code when it had one.
    Exited(Option<i32>),
}

impl Ended {
    /// What a row says of it.
    pub fn reason(&self) -> String {
        match self {
            Ended::NotStarted(reason) | Ended::Refused(reason) => reason.clone(),
            Ended::NotInstalled { program } => format!("{NOT_INSTALLED}: {program} was not found"),
            Ended::NotSpawned(error) => format!("the helper did not start: {error}"),
            Ended::Killed(why) => format!("{why}: killed and started again"),
            Ended::Exited(Some(EXIT_VERSION)) => {
                format!("the helper ended: it speaks another protocol version (exit {EXIT_VERSION})")
            }
            Ended::Exited(Some(code)) => format!("the helper ended (exit {code})"),
            Ended::Exited(None) => "the helper ended".to_string(),
        }
    }

    /// The program was not found.
    pub fn not_installed(&self) -> bool {
        matches!(self, Ended::NotInstalled { .. })
    }
}

/// A helper protocol's side of the supervisor: what the protocol decides (its arguments, its hello, what a line means,
/// when it is hung), the supervisor the rest. The layer writes through its [`Link`].
pub trait Layer: Send + Sync {
    /// The helper's arguments, made at each start (a host resolved and checked again); an error is said and tried
    /// again with the backoff.
    fn args(&self) -> Result<Vec<String>, String>;
    /// How its messages cross: JSON lines unless the protocol frames a byte stream itself.
    fn framing(&self) -> Framing {
        Framing::Lines
    }
    /// What the log says of a program that is not installed: where it comes from (the packages carry it beside moqui;
    /// a server without it installs it so).
    fn install_hint(&self) -> String {
        "cargo install --git https://github.com/moqui/mr-gpl-helper".to_string()
    }
    /// A new process started, before its hello: the layer's state of the last one cleared, its watchdog reset.
    fn started(&self) {}
    /// A line of its standard output (bounded, UTF-8): the layer decodes and dispatches it, and logs one it cannot
    /// read.
    fn line(&self, line: &str);
    /// Bytes of its standard output as they are read, with [`Framing::Bytes`]: the layer frames and dispatches them.
    fn bytes(&self, bytes: &[u8]) {
        let _ = bytes;
    }
    /// Its hello, written and answered (or refused) on the layer's terms.
    fn handshake(&self) -> Handshake;
    /// Why it is taken as hung, when it is (the layer's [`super::HangPolicy`]): it is killed and started again.
    fn hung(&self) -> Option<String> {
        None
    }
    /// The layer's own work while the link is watched (a status read, a keepalive), at most each 200 ms and at
    /// once after a [`Link::nudge`].
    fn tick(&self) {}
    /// The link is lost (the run ends): what waited for an answer is failed.
    fn lost(&self) {}
    /// Why the run ended, to be said ([`Ended::reason`]); a refusal is said here too.
    fn ended(&self, ended: &Ended);
}

/// How a protocol's messages cross the helper's pipes ([`Layer::framing`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Framing {
    /// JSON lines: each line of its output to [`Layer::line`], written with [`Link::send`] (the mesh and media
    /// helpers).
    #[default]
    Lines,
    /// A byte stream the protocol frames itself: its output as it is read to [`Layer::bytes`], written with
    /// [`Link::send_bytes`] (the machine learning helper's length-prefixed frames, moqui-ml-proto).
    Bytes,
}

/// What the writer thread writes.
enum Outgoing {
    Line(String),
    Bytes(Vec<u8>),
}

/// Why a line was not written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    /// The writer's queue is full: the helper is not reading its input (as no answer).
    Full,
    /// No helper runs, or its input closed.
    Closed,
}

#[derive(Default)]
struct LinkState {
    child: Option<Box<dyn HelperChild>>,
    /// The run whose output is read (its count of spawns): a reader of an earlier one does not end the current.
    run: u32,
    /// The current process's output closed.
    ended: bool,
    nudged: bool,
    spawns: u32,
    log: VecDeque<String>,
    log_second: Option<(Instant, u32)>,
}

/// The helper as its layer and its owner see it: lines written to it, whether its output closed, its log. Shared by
/// the supervisor's threads, the layer and the owner.
pub struct Link {
    label: String,
    state: Mutex<LinkState>,
    /// The queue of the writer thread that owns the helper's standard input: a write that blocks holds no lock.
    writer: Mutex<Option<SyncSender<Outgoing>>>,
    changed: Condvar,
    stop: AtomicBool,
}

impl Link {
    /// A link whose log lines and messages are said as `label` (`Mesh helper (serial /dev/ttyACM0)`).
    pub fn new(label: impl Into<String>) -> Arc<Link> {
        Arc::new(Link {
            label: label.into(),
            state: Mutex::new(LinkState::default()),
            writer: Mutex::new(None),
            changed: Condvar::new(),
            stop: AtomicBool::new(false),
        })
    }

    /// What its log lines are said as.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Writes `line` (without its newline) to the helper, through the writer's queue: never blocks.
    ///
    /// # Errors
    ///
    /// The queue is full (the helper does not read), or no helper runs.
    pub fn send(&self, line: String) -> Result<(), SendError> {
        self.queue(Outgoing::Line(line))
    }

    /// Writes `bytes` to the helper as they are (a protocol's own frame, [`Framing::Bytes`]), through the writer's
    /// queue: never blocks.
    ///
    /// # Errors
    ///
    /// The queue is full (the helper does not read), or no helper runs.
    pub fn send_bytes(&self, bytes: Vec<u8>) -> Result<(), SendError> {
        self.queue(Outgoing::Bytes(bytes))
    }

    fn queue(&self, outgoing: Outgoing) -> Result<(), SendError> {
        match lock(&self.writer).as_ref() {
            Some(queue) => queue.try_send(outgoing).map_err(|error| match error {
                TrySendError::Full(_) => SendError::Full,
                TrySendError::Disconnected(_) => SendError::Closed,
            }),
            None => Err(SendError::Closed),
        }
    }

    /// The current process's output closed.
    pub fn is_ended(&self) -> bool {
        lock(&self.state).ended
    }

    /// The owner closes it: nothing starts it again.
    pub fn is_stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Wakes the watch: the layer has work for its tick, or its watchdog took the helper as hung.
    pub fn nudge(&self) {
        lock(&self.state).nudged = true;
        self.changed.notify_all();
    }

    /// The helper's last log lines, oldest first.
    pub fn log_tail(&self) -> Vec<String> {
        lock(&self.state).log.iter().cloned().collect()
    }

    /// The running helper's process id, while one runs and its spawn knows it ([`HelperChild::id`]).
    pub fn child_id(&self) -> Option<u32> {
        lock(&self.state).child.as_ref().and_then(|child| child.id())
    }

    /// How many times the helper was started.
    pub fn spawns(&self) -> u32 {
        lock(&self.state).spawns
    }

    /// Marks it closing; the owner wakes its own waiters, then [`Supervisor::close`].
    pub fn begin_stop(&self) {
        // set under the state lock that `wait` and `pause` check it under, so a waiter between its check and its
        // wait cannot miss the notify (it would sit out its whole wait, and `close` with it)
        let state = lock(&self.state);
        self.stop.store(true, Ordering::SeqCst);
        drop(state);
        self.changed.notify_all();
    }

    /// A log line of the helper's standard error: kept, and to `tracing` within [`LOG_RATE`] a second.
    fn log_line(&self, line: &str) {
        let mut cut = line.trim_end().to_string();
        if cut.len() > LOG_LINE_MAX {
            let mut at = LOG_LINE_MAX;
            while !cut.is_char_boundary(at) {
                at -= 1;
            }
            cut.truncate(at);
        }
        let mut state = lock(&self.state);
        let now = Instant::now();
        let second = match state.log_second {
            Some((since, count)) if now.duration_since(since) < Duration::from_secs(1) => (since, count + 1),
            _ => (now, 1),
        };
        state.log_second = Some(second);
        if second.1 <= LOG_RATE {
            tracing::info!("{}: {cut}", self.label);
        }
        if state.log.len() >= LOG_LINES {
            state.log.pop_front();
        }
        state.log.push_back(cut);
    }

    /// Waits up to `timeout` for a nudge, the output's end or the stop.
    fn wait(&self, timeout: Duration) {
        let state = lock(&self.state);
        let (mut state, _) = self
            .changed
            .wait_timeout_while(state, timeout, |state| {
                !state.nudged && !state.ended && !self.stop.load(Ordering::SeqCst)
            })
            .unwrap_or_else(PoisonError::into_inner);
        state.nudged = false;
    }

    /// Waits `wait` unless stopped.
    fn pause(&self, wait: Duration) {
        let until = Instant::now() + wait;
        let mut state = lock(&self.state);
        while !self.stop.load(Ordering::SeqCst) {
            let now = Instant::now();
            if now >= until {
                return;
            }
            state = self
                .changed
                .wait_timeout(state, until - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Stops the current process: its input closed (the writer's queue dropped), killed after `grace` (a hung one at
    /// once). A writer blocked on a full pipe ends when the kill closes it, so this does not wait past `grace` but for
    /// the kill's own reaping: a helper stuck in uninterruptible sleep (D state, a wedged USB driver) is reaped only
    /// once the kernel lets it go, and a descendant that left its process group (`setsid`) is not killed with it.
    fn stop_process(&self, grace: Duration) {
        *lock(&self.writer) = None;
        let mut child = lock(&self.state).child.take();
        let Some(child) = child.as_mut() else { return };
        let until = Instant::now() + grace;
        while Instant::now() < until {
            if child.try_exit().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if !grace.is_zero() {
            tracing::warn!(
                "{}: it did not end {} seconds after its input closed; killing it",
                self.label,
                grace.as_secs()
            );
        }
        child.kill();
    }
}

/// A helper started and watched for a layer, again after each end, until closed.
pub struct Supervisor {
    link: Arc<Link>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Supervisor {
    /// Starts the helper `spawn` makes, in the background, for `layer` over `link`. `thread` names the supervisor's
    /// thread (`moqui-mesh-helper`); its reader, writer and log threads add `-out`, `-in` and `-log`.
    pub fn start(
        link: Arc<Link>,
        layer: Arc<dyn Layer>,
        spawn: Arc<dyn Spawn>,
        backoff: Backoff,
        thread: &str,
    ) -> Supervisor {
        let running = Arc::clone(&link);
        let name = thread.to_string();
        let handle = std::thread::Builder::new()
            .name(name.clone())
            .spawn(move || supervise(&running, &layer, spawn.as_ref(), backoff, &name))
            .map_err(|error| tracing::error!("{}: its supervisor did not start: {error}", link.label))
            .ok();
        Supervisor {
            link,
            thread: Mutex::new(handle),
        }
    }

    pub fn link(&self) -> &Arc<Link> {
        &self.link
    }

    /// Stops the helper: its input closed, killed after [`STOP_GRACE`]; nothing starts it again. The owner wakes its
    /// own waiters first ([`Link::begin_stop`]).
    pub fn close(&self) {
        self.link.begin_stop();
        self.link.stop_process(STOP_GRACE);
        let handle = lock(&self.thread).take();
        if let Some(handle) = handle {
            if handle.thread().id() != std::thread::current().id() {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.close();
    }
}

/// Starts the helper, and again with backoff after each end, until stopped.
fn supervise(link: &Arc<Link>, layer: &Arc<dyn Layer>, spawn: &dyn Spawn, backoff: Backoff, name: &str) {
    let mut wait = backoff.min;
    while !link.is_stopping() {
        let started = Instant::now();
        let refused = run_once(link, layer, spawn, name);
        if link.is_stopping() {
            break;
        }
        if started.elapsed() >= backoff.lasted {
            wait = backoff.min;
        }
        // a helper refused at its hello waits the longest: starting it again changes nothing until it is replaced
        link.pause(if refused { backoff.max } else { wait });
        wait = (wait * 2).min(backoff.max);
    }
    link.stop_process(STOP_GRACE);
}

/// One run of the helper: started, its hello, then its link watched until its output closes. True when it was
/// refused at its hello.
fn run_once(link: &Arc<Link>, layer: &Arc<dyn Layer>, spawn: &dyn Spawn, name: &str) -> bool {
    let label = link.label();
    // made again at each start: a host resolved and checked again
    let args = match layer.args() {
        Ok(args) => args,
        Err(reason) => {
            tracing::warn!("{label}: not started: {reason}");
            layer.ended(&Ended::NotStarted(reason));
            return false;
        }
    };
    let process = match spawn.spawn(&args) {
        Ok(process) => process,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let program = spawn.program();
            tracing::warn!("{label}: {program} was not found ({})", layer.install_hint());
            layer.ended(&Ended::NotInstalled { program });
            return false;
        }
        Err(error) => {
            tracing::warn!("{label}: it did not start: {error}");
            layer.ended(&Ended::NotSpawned(error.to_string()));
            return false;
        }
    };
    let HelperProcess {
        stdin,
        stdout,
        stderr,
        child,
    } = process;
    let run = {
        let mut state = lock(&link.state);
        state.spawns += 1;
        state.run = state.spawns;
        state.child = Some(child);
        state.ended = false;
        state.nudged = false;
        state.run
    };
    layer.started();
    // the writer thread owns the helper's input: it ends when its queue is dropped, or the pipe is closed by a kill
    let (queue, lines) = sync_channel::<Outgoing>(WRITE_QUEUE);
    let writer = {
        let label = label.to_string();
        std::thread::Builder::new().name(format!("{name}-in")).spawn(move || {
            let mut stdin = stdin;
            for outgoing in lines {
                let written = match outgoing {
                    Outgoing::Line(line) => write_line(&mut stdin, &line),
                    Outgoing::Bytes(bytes) => stdin.write_all(&bytes).and_then(|()| stdin.flush()),
                };
                if let Err(error) = written {
                    tracing::debug!("{label}: its input closed: {error}");
                    return;
                }
            }
        })
    };
    if let Err(error) = writer {
        tracing::error!("{label}: its writer did not start: {error}");
        link.stop_process(Duration::ZERO);
        return false;
    }
    *lock(&link.writer) = Some(queue);
    let reader = {
        let (link, layer) = (Arc::clone(link), Arc::clone(layer));
        std::thread::Builder::new()
            .name(format!("{name}-out"))
            .spawn(move || match layer.framing() {
                Framing::Lines => read_output(&link, layer.as_ref(), stdout, run),
                Framing::Bytes => read_bytes(&link, layer.as_ref(), stdout, run),
            })
    };
    if let Err(error) = reader {
        tracing::error!("{label}: its reader did not start: {error}");
        link.stop_process(Duration::ZERO);
        return false;
    }
    if let Some(stderr) = stderr {
        let link = Arc::clone(link);
        let _ = std::thread::Builder::new()
            .name(format!("{name}-log"))
            .spawn(move || read_log(&link, stderr));
    }
    // why it ended, when this side ended it
    let mut killed: Option<String> = None;
    let refused = match layer.handshake() {
        Handshake::Ready => {
            killed = watch(link, layer.as_ref());
            false
        }
        Handshake::Refused(reason) => {
            tracing::error!("{label}: refused: {reason}");
            layer.ended(&Ended::Refused(reason));
            link.stop_process(STOP_GRACE);
            true
        }
        Handshake::NoAnswer => {
            if !link.is_ended() {
                killed = Some("the helper did not answer its hello".to_string());
            }
            false
        }
    };
    // a helper that stopped answering is killed at once, not given the grace to end by itself
    let grace = if killed.is_some() { Duration::ZERO } else { STOP_GRACE };
    // its output closed (or it was refused, or taken as hung): the link is lost
    *lock(&link.writer) = None;
    let exit = lock(&link.state).child.as_mut().and_then(|child| child.try_exit());
    layer.lost();
    link.stop_process(grace);
    if !refused && !link.is_stopping() {
        let ended = match killed {
            Some(why) => Ended::Killed(why),
            None => Ended::Exited(exit.flatten()),
        };
        tracing::warn!("{label}: {}; started again with backoff", ended.reason());
        layer.ended(&ended);
    }
    refused
}

/// The link watched until the helper's output closes, or the layer's watchdog takes it as hung (why, then); the
/// layer's tick between.
fn watch(link: &Link, layer: &dyn Layer) -> Option<String> {
    loop {
        if link.is_ended() || link.is_stopping() {
            return None;
        }
        if let Some(why) = layer.hung() {
            tracing::warn!("{}: {why}; it is taken as hung", link.label);
            return Some(why);
        }
        layer.tick();
        link.wait(WATCH_TICK);
    }
}

/// The helper's output, a bounded line at a time, each to the layer; its end marks the process ended.
fn read_output(link: &Link, layer: &dyn Layer, stdout: Box<dyn Read + Send>, run: u32) {
    let mut reader = BufReader::new(stdout);
    loop {
        match read_line(&mut reader) {
            Ok(ReadLine::Line(line)) => layer.line(&line),
            Ok(ReadLine::TooLong(len)) => tracing::warn!("{}: a line of {len} bytes dropped", link.label),
            Ok(ReadLine::NotUtf8) => tracing::warn!("{}: a line not UTF-8 dropped", link.label),
            Ok(ReadLine::Eof) | Err(_) => break,
        }
    }
    output_ended(link, run);
}

/// The helper's output as bytes, each read to the layer ([`Framing::Bytes`]); its end marks the process ended.
fn read_bytes(link: &Link, layer: &dyn Layer, mut stdout: Box<dyn Read + Send>, run: u32) {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => layer.bytes(&buf[..n]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    output_ended(link, run);
}

/// The output of run `run` closed: the process is ended, unless a later run's is read now.
fn output_ended(link: &Link, run: u32) {
    let mut state = lock(&link.state);
    if state.run == run {
        state.ended = true;
    }
    drop(state);
    link.changed.notify_all();
}

/// The helper's standard error, its log.
fn read_log(link: &Link, stderr: Box<dyn Read + Send>) {
    let mut reader = BufReader::new(stderr);
    loop {
        match read_line(&mut reader) {
            Ok(ReadLine::Line(line)) => link.log_line(&line),
            Ok(ReadLine::TooLong(_) | ReadLine::NotUtf8) => link.log_line("(a log line not read)"),
            Ok(ReadLine::Eof) | Err(_) => return,
        }
    }
}
