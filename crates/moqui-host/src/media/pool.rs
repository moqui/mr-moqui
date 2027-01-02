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

//! The pool of media helpers (plans/archive/Media.md §2.2 "Processes", §2.3): `media@workers` long-running helpers, each a
//! [`Layer`] over moqui-helper's [`Supervisor`] speaking [`moqui_media::proto`], one job at a time each; a bounded queue
//! of callers waiting for one (`media@queue`; past it a job is refused [`JobError::Busy`]); and per job a time limit, a
//! progress watchdog ([`ProgressWatch`], armed before the request is written) and a memory limit, any of which, or a
//! crash, ends that helper and fails its job, and the supervisor starts it again.
//!
//! - **The hello** carries the hardware accelerations allowed, the memory limit (which the helper sets on itself where
//!   the system allows: `setrlimit` on Linux), the thread count and the admin's presets; the helper's answer (its
//!   versions, codecs, accelerations and presets) is kept for the status and the services' checks.
//! - **Disk.** Each second while a job runs its layer looks at the files in its work directory and at the disk's free
//!   space ([`Worker::disk_over`]): past the job's most, or with [`jobs::DISK_FLOOR`] left, the helper is ended.
//! - **Memory.** A progress event whose `memory_bytes` is over the limit ends the helper; where the helper cannot hold
//!   itself to the limit (macOS) the layer also reads the helper's resident memory each second while a job runs
//!   ([`ResidentMemory`]) and ends it past the limit.
//! - **Windows.** A job whose source its helper reads in windows ([`super::window`]) is served by the caller's own thread as
//!   it waits for the answer ([`Worker::execute`]): the layer passes the helper's `read` on and never reads a source
//!   itself, so progress, a cancel and the limits go on however slow the source is. One window is asked for at a time.
//! - **Not available.** A helper that is not installed, refused at its hello (another protocol version) or that ended
//!   before it said hello (a helper built without the `media` subcommand) makes the pool unavailable until one says
//!   hello: a caller waiting is answered [`JobError::NotAvailable`], never left waiting.
//! - **State.** [`Pool::status`]: whether a helper answered, its versions and codecs, the jobs running and waiting, and
//!   the last failures ([`FAILURES_KEPT`]).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use moqui_helper::process::{Backoff, Ended, Handshake, HangPolicy, Layer, Link, ProgressWatch, Spawn, Supervisor};
use moqui_media::proto::{
    ClientHello, Command, ErrorCode, FromHelper, HelperHello, Progress, ReadWindow, Request, Window,
};

pub(crate) use super::types::JobError;

use super::jobdir::{JobFiles, OutputWatch};
use super::jobs;
use super::memory::ResidentMemory;
use super::window::Windows;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The failures the status keeps, newest last.
pub(crate) const FAILURES_KEPT: usize = 20;
/// How often a running job's files are looked at, and its helper's resident memory read, where the layer reads it.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// What a caller waits for its job's end past its time limit, for the watchdog's kill to answer it.
pub(crate) const ANSWER_SLACK: Duration = Duration::from_secs(30);
/// The longest a waiting caller sleeps between looks at the pool, unless woken.
const WAIT_TICK: Duration = Duration::from_millis(250);

/// How the pool runs.
#[derive(Clone, Debug)]
pub(crate) struct PoolConfig {
    /// The helpers, each one job at a time.
    pub workers: usize,
    /// The callers that may wait for a helper; past them a job is refused `busy`.
    pub queue: usize,
    /// A job's time limit, and the longest a caller may ask to wait in the queue.
    pub job_timeout: Duration,
    /// What a caller waits for its job's end past its time limit, for the watchdog's kill to answer it.
    pub answer_slack: Duration,
    /// A job with no event for this long is stuck.
    pub quiet: Duration,
    /// The memory limit, bytes.
    pub memory_limit: Option<u64>,
    /// Read the helper's resident memory (where the helper cannot hold itself to the limit).
    pub watch_memory: bool,
    /// The hello written to each helper (its job is set at each start).
    pub hello: ClientHello,
    pub backoff: Backoff,
    /// How long a helper has to answer its hello.
    pub hello_wait: Duration,
    /// The supervisor threads' name.
    pub thread: String,
    /// Where the helpers' roots are: each worker's helper may read and write only `<base>/w<N>` (`--root`, held by
    /// Landlock on Linux), and that worker's job directories are made under it, so no helper reaches another worker's
    /// jobs. None (a test's fake): no root is passed, and the job directories go under the caller's base.
    pub root_base: Option<PathBuf>,
    /// Each helper is told to take no job unless the kernel holds it (`--require-sandbox`): one that is not held refuses
    /// its hello with the reason, which is why the pool is unavailable. A helper that does not know the option ends before
    /// its hello, so it converts nothing either.
    pub require_sandbox: bool,
}

/// The callers of one user who wait outside the queue at most, each with its request's thread; the next is refused
/// [`JobError::Busy`].
pub(crate) const MOST_OUTSIDE_OF_USER: usize = 16;

/// A caller's turn in the queue: how long it waits at most, and whom it is for (a user, or an empty id where no one is
/// signed in), whose callers together take at most half of the queue, so others are let in beside them: the rest of
/// theirs, up to [`MOST_OUTSIDE_OF_USER`], wait outside it, in their order. None is the server's own, which has no such
/// share.
#[derive(Clone, Debug, Default)]
pub(crate) struct Turn {
    pub wait: Duration,
    pub who: Option<String>,
}

impl From<Duration> for Turn {
    fn from(wait: Duration) -> Self {
        Turn { wait, who: None }
    }
}

/// The helper a caller holds, as the caller makes its job's files.
pub(crate) struct Held<'a> {
    /// Where the job's directory goes: the helper's root, or the caller's base with none.
    pub root: &'a Path,
    /// It reads a source in windows; else the source is copied in.
    pub reads_windows: bool,
}

/// What a caller waiting for its job is told.
enum Event {
    /// The helper asks for a part of the job's source.
    Read(ReadWindow),
    Ended(Result<FromHelper, JobError>),
}

/// A job's progress, to whoever asked.
pub(crate) type ProgressFn = Arc<dyn Fn(&Progress) + Send + Sync>;

/// A failure the status keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Failure {
    /// Milliseconds since the epoch.
    pub at: i64,
    /// What failed: a job's reason code, or `helper` for a helper that did not start.
    pub kind: String,
    pub message: String,
}

/// What the pool says of itself (System › Monitor › Media).
#[derive(Clone, Debug, Default)]
pub(crate) struct PoolStatus {
    /// `ready` (a helper said hello), `starting`, or `unavailable` (with why).
    pub state: String,
    pub reason: Option<String>,
    /// The first helper's hello, once one answered.
    pub hello: Option<HelperHello>,
    pub workers: usize,
    pub ready_workers: usize,
    pub running: usize,
    pub queued: usize,
    pub completed: u64,
    pub failed: u64,
    pub failures: Vec<Failure>,
    /// The helper's log tail, of the first worker.
    pub log: Vec<String>,
}

/// Whether a job can be given to a helper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Availability {
    Ready,
    Starting,
    Unavailable(String),
}

#[derive(Default)]
struct Queue {
    /// Tickets of the callers waiting, first first, each with the user it is for.
    waiting: VecDeque<(u64, Option<String>)>,
    /// The callers past their user's share, first first, who go into the queue as the user's others leave it.
    outside: VecDeque<(u64, String)>,
    next_ticket: u64,
    closed: bool,
}

impl Queue {
    /// Whether a caller for `who` has a place in a queue of `most`: with those of theirs in it fewer than half.
    fn in_share(&self, who: &str, most: usize) -> bool {
        let theirs = |whose: &Option<String>| whose.as_deref() == Some(who);
        self.waiting.iter().filter(|(_, whose)| theirs(whose)).count() < most.div_ceil(2).max(1)
    }

    /// Take the callers outside into the queue, each when it is the first of its user's and has a place.
    fn admit(&mut self, most: usize) {
        let mut at = 0;
        while at < self.outside.len() && self.waiting.len() < most {
            let who = &self.outside[at].1;
            if !self.in_share(who, most) {
                at += 1;
            } else if let Some((ticket, who)) = self.outside.remove(at) {
                self.waiting.push_back((ticket, Some(who)));
            }
        }
    }

    fn leave(&mut self, ticket: u64) {
        self.waiting.retain(|(waiting, _)| *waiting != ticket);
        self.outside.retain(|(waiting, _)| *waiting != ticket);
    }
}

#[derive(Default)]
struct Counts {
    completed: u64,
    failed: u64,
    failures: VecDeque<Failure>,
}

/// What the workers and the callers share: the queue and its signal, the job ids, the counts.
struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
    next_job: AtomicU64,
    counts: Mutex<Counts>,
}

impl Shared {
    /// Wakes the waiting callers. The queue's lock is taken first, so a caller between its look and its wait does not
    /// miss it.
    fn notify(&self) {
        drop(lock(&self.queue));
        self.changed.notify_all();
    }

    fn job_id(&self) -> u64 {
        self.next_job.fetch_add(1, Ordering::SeqCst)
    }

    fn record(&self, kind: &str, message: &str) {
        let mut counts = lock(&self.counts);
        if counts.failures.len() >= FAILURES_KEPT {
            counts.failures.pop_front();
        }
        let at = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX));
        counts.failures.push_back(Failure {
            at,
            kind: kind.to_string(),
            message: message.to_string(),
        });
    }
}

/// The job a helper runs.
struct Running {
    job: u64,
    started: Instant,
    /// The caller's: room for a window asked for (one at a time) and the job's end, so neither waits or is lost.
    events: SyncSender<Event>,
    /// A window was asked for and the caller has not given it: what is waited for is the source, not the helper.
    reading: bool,
    progress: Option<ProgressFn>,
    /// Why the layer ends the helper, once it does.
    kill: Option<JobError>,
    /// Set by the caller to cancel the job: a `cancel` is sent at the job's next progress line, once.
    cancel: Option<Arc<AtomicBool>>,
    cancel_sent: bool,
    /// Its time limit: the pool's, or the caller's (a long compose).
    limit: Duration,
    /// Where it writes, and the most it may.
    output: Option<OutputWatch>,
}

#[derive(Default)]
struct WorkerState {
    /// The answer to this run's hello, as the handshake waits for it.
    hello_answer: Option<FromHelper>,
    /// The hello of the helper that runs, once it agreed.
    hello: Option<HelperHello>,
    ready: bool,
    /// A caller holds this helper.
    busy: bool,
    /// This run said hello.
    ready_this_run: bool,
    /// Why the helper did not start, until one says hello: not installed, refused, or ended before its hello.
    not_started: Option<String>,
    running: Option<Running>,
    /// When the running job's files and memory were last looked at.
    looked_at: Option<Instant>,
}

/// One helper of the pool: the media protocol's layer over its supervisor.
pub(crate) struct Worker {
    index: usize,
    /// This helper's root (`--root`), its jobs' directories under it; none for a test's fake.
    root: Option<PathBuf>,
    link: Arc<Link>,
    config: Arc<PoolConfig>,
    shared: Arc<Shared>,
    memory: Arc<dyn ResidentMemory>,
    watch: ProgressWatch,
    state: Mutex<WorkerState>,
}

impl Worker {
    /// Runs `command` as job `job`, its answer or why it failed, giving the helper the parts of `files`' source it asks
    /// for. A source that could not be read, or changed, fails the job whatever the helper answered.
    fn execute(
        &self,
        job: u64,
        command: Command,
        progress: Option<ProgressFn>,
        cancel: Option<Arc<AtomicBool>>,
        limit: Duration,
        files: &mut dyn JobFiles,
    ) -> Result<FromHelper, JobError> {
        let line = Request::new(job, command)
            .encode()
            .map_err(|error| JobError::Refused(format!("the job's request is not valid: {error}")))?;
        let (events, told) = sync_channel(2);
        lock(&self.state).running = Some(Running {
            job,
            started: Instant::now(),
            events,
            reading: false,
            progress,
            kill: None,
            cancel,
            cancel_sent: false,
            limit,
            output: files.output_watch(),
        });
        let mut windows = files.windows();
        // armed before the write: the answer may come before the write returns
        self.watch.job_started(job);
        if self.link.send(line).is_err() {
            lock(&self.state).running = None;
            self.watch.job_ended(job);
            return Err(JobError::Crashed(
                "the media helper is not reading its input".to_string(),
            ));
        }
        let until = Instant::now() + limit + self.config.answer_slack;
        loop {
            match told.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Event::Read(read)) => self.give(job, &read, windows.as_deref_mut()),
                Ok(Event::Ended(outcome)) => return windows.and_then(Windows::failed).map_or(outcome, Err),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                    // the watchdog should have ended it: end it now. Not ready until the run ends (lost) and a new helper
                    // says hello, so no caller is given this one, still running the job marked to be killed.
                    let why = JobError::Timeout(format!("the job passed its time limit ({} seconds)", limit.as_secs()));
                    let mut state = lock(&self.state);
                    state.ready = false;
                    if let Some(running) = state.running.as_mut() {
                        running.kill.get_or_insert(why.clone());
                    }
                    drop(state);
                    self.link.nudge();
                    return Err(why);
                }
            }
        }
    }

    /// Gives job `job` the window it asked for, or tells it there is none.
    fn give(&self, job: u64, read: &ReadWindow, windows: Option<&mut Windows>) {
        let none = Window {
            read: read.read,
            bytes: None,
        };
        let window = windows.map_or(none, |windows| windows.answer(read));
        let mut state = lock(&self.state);
        match state.running.as_mut().filter(|running| running.job == job) {
            Some(running) => running.reading = false,
            // it ended while the source was read
            None => return,
        }
        drop(state);
        // the helper's turn again: its quiet time counts from here
        self.watch.heard(job);
        let sent = Request::new(job, Command::Window(window)).encode();
        if !sent.is_ok_and(|line| self.link.send(line).is_ok()) {
            self.kill_running(JobError::Crashed(
                "the media helper is not reading its input".to_string(),
            ));
            self.link.nudge();
        }
    }

    /// Passes the window the running job asked for to its caller; a second before the first was given breaks the
    /// protocol, and ends the helper.
    fn pass_read(&self, read: ReadWindow) {
        let mut state = lock(&self.state);
        let Some(running) = state.running.as_mut().filter(|running| running.job == read.job) else {
            return;
        };
        if !running.reading {
            running.reading = true;
            let _ = running.events.try_send(Event::Read(read));
            return;
        }
        drop(state);
        self.kill_running(JobError::Failed(
            "the media helper asked for a window before it had the last".to_string(),
        ));
        self.link.nudge();
    }

    /// Marks the running job to be ended for `why`, once; true when this call marked it.
    fn kill_running(&self, why: JobError) -> bool {
        let mut state = lock(&self.state);
        match state.running.as_mut() {
            Some(running) if running.kill.is_none() => {
                running.kill = Some(why);
                true
            }
            _ => false,
        }
    }

    /// Why a job that writes to `output` is to end: it wrote more than its most, or the disk is nearly full.
    fn disk_over(output: &OutputWatch) -> Option<JobError> {
        output.over().or_else(|| {
            jobs::free_bytes(&output.work)
                .is_some_and(|free| free < jobs::DISK_FLOOR)
                .then_some(JobError::NoSpace)
        })
    }

    fn memory_over(&self, bytes: u64) -> Option<JobError> {
        let limit = self.config.memory_limit?;
        (bytes > limit).then(|| {
            JobError::Memory(format!(
                "the media helper went over its memory limit ({} MiB, it used {} MiB)",
                limit / (1024 * 1024),
                bytes / (1024 * 1024)
            ))
        })
    }
}

impl Layer for Worker {
    /// `media --root <this worker's root>`: the helper holds itself to it before it reads its hello, and with
    /// `--require-sandbox` answers no hello when the kernel does not hold it.
    fn args(&self) -> Result<Vec<String>, String> {
        let mut args = vec!["media".to_string()];
        if let Some(root) = &self.root {
            std::fs::create_dir_all(root).map_err(|error| format!("its root directory was not made: {error}"))?;
            args.push("--root".to_string());
            args.push(root.to_string_lossy().into_owned());
        }
        if self.config.require_sandbox {
            args.push("--require-sandbox".to_string());
        }
        Ok(args)
    }

    fn started(&self) {
        let mut state = lock(&self.state);
        state.hello_answer = None;
        state.ready = false;
        state.ready_this_run = false;
        state.looked_at = None;
        drop(state);
        self.watch.reset();
    }

    fn line(&self, text: &str) {
        let line = match FromHelper::decode(text) {
            Ok(line) => line,
            Err(error) => {
                tracing::warn!("{}: a line not read: {error}", self.link.label());
                return;
            }
        };
        let job = line.job();
        let mut state = lock(&self.state);
        let running_job = state.running.as_ref().map(|running| running.job);
        if running_job.is_none() || job != running_job {
            // the hello's answer, or a line of a job that already ended (a late cancelled)
            match &line {
                FromHelper::Hello(_) | FromHelper::Error(_) if !state.ready_this_run => {
                    state.hello_answer = Some(line);
                }
                FromHelper::Unknown { type_name, .. } => {
                    tracing::debug!("{}: a line of type {type_name} passed over", self.link.label());
                }
                _ => tracing::debug!(
                    "{}: a {} of no running job passed over",
                    self.link.label(),
                    line.type_name()
                ),
            }
            return;
        }
        let Some(job) = job else { return };
        if matches!(line, FromHelper::Progress(_) | FromHelper::Read(_)) {
            self.watch.heard(job);
            let report = state.running.as_ref().and_then(|running| running.progress.clone());
            // the caller's cancel, sent once at a line of the job that goes on
            let cancel = state.running.as_mut().is_some_and(|running| {
                let asked = !running.cancel_sent
                    && running
                        .cancel
                        .as_ref()
                        .is_some_and(|cancel| cancel.load(Ordering::Relaxed));
                running.cancel_sent |= asked;
                asked
            });
            drop(state);
            if cancel {
                if let Ok(line) = Request::new(job, Command::Cancel).encode() {
                    let _ = self.link.send(line);
                }
            }
            match line {
                FromHelper::Progress(progress) => {
                    let over = progress.memory_bytes.and_then(|bytes| self.memory_over(bytes));
                    if over.is_some_and(|why| self.kill_running(why)) {
                        self.link.nudge();
                    }
                    if let Some(report) = report {
                        report(&progress);
                    }
                }
                FromHelper::Read(read) => self.pass_read(read),
                _ => {}
            }
            return;
        }
        if !line.is_final() {
            return;
        }
        self.watch.job_ended(job);
        let Some(running) = state.running.take() else { return };
        drop(state);
        let outcome = match line {
            FromHelper::Error(error) => Err(JobError::Helper {
                code: error.code.as_str().to_string(),
                message: error.message,
            }),
            other => Ok(other),
        };
        let _ = running.events.try_send(Event::Ended(outcome));
    }

    fn handshake(&self) -> Handshake {
        let mut hello = self.config.hello.clone();
        hello.protocol = moqui_media::proto::PROTOCOL_VERSION;
        hello.min_protocol = moqui_media::proto::MIN_PROTOCOL_VERSION;
        let request = Request::new(self.shared.job_id(), Command::Hello(hello));
        let Ok(line) = request.encode() else {
            return Handshake::Refused("the hello is not valid (an admin preset broke a rule)".to_string());
        };
        if self.link.send(line).is_err() {
            return Handshake::NoAnswer;
        }
        let until = Instant::now() + self.config.hello_wait;
        loop {
            let answer = lock(&self.state).hello_answer.take();
            match answer {
                Some(FromHelper::Hello(hello)) if hello.agreed().is_some() => {
                    let mut state = lock(&self.state);
                    state.hello = Some(hello);
                    state.ready = true;
                    state.ready_this_run = true;
                    state.not_started = None;
                    drop(state);
                    tracing::info!("{}: ready", self.link.label());
                    self.shared.notify();
                    return Handshake::Ready;
                }
                Some(FromHelper::Hello(hello)) => {
                    return Handshake::Refused(format!(
                        "the media helper speaks another protocol version ({})",
                        hello.protocol
                    ));
                }
                Some(FromHelper::Error(error)) if error.code == ErrorCode::Version => {
                    return Handshake::Refused("the media helper speaks another protocol version".to_string());
                }
                Some(FromHelper::Error(error)) => {
                    return Handshake::Refused(format!(
                        "the media helper refused its hello ({}): {}",
                        error.code, error.message
                    ));
                }
                Some(_) => return Handshake::NoAnswer,
                None if self.link.is_ended() || self.link.is_stopping() || Instant::now() >= until => {
                    return Handshake::NoAnswer;
                }
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }

    fn hung(&self) -> Option<String> {
        let mut state = lock(&self.state);
        let running = state.running.as_mut()?;
        if let Some(why) = &running.kill {
            return Some(why.message());
        }
        let why = if let Some(stuck) = self.watch.hung() {
            if running.reading {
                JobError::Failed(format!(
                    "the media source gave nothing for {} seconds",
                    self.watch.quiet().as_secs()
                ))
            } else {
                JobError::Stuck(stuck)
            }
        } else if running.started.elapsed() >= running.limit {
            JobError::Timeout(format!(
                "the job passed its time limit ({} seconds)",
                running.limit.as_secs()
            ))
        } else {
            return None;
        };
        let message = why.message();
        running.kill = Some(why);
        Some(message)
    }

    fn tick(&self) {
        let output = {
            let mut state = lock(&self.state);
            let Some(output) = state.running.as_ref().map(|running| running.output.clone()) else {
                return;
            };
            if state.looked_at.is_some_and(|at| at.elapsed() < LOOK_EVERY) {
                return;
            }
            state.looked_at = Some(Instant::now());
            output
        };
        // read with no lock held: a directory's or a process table's read may take a moment
        let over = output.as_ref().and_then(Self::disk_over).or_else(|| {
            let watched = self.config.watch_memory;
            let bytes = watched
                .then(|| self.memory.resident_bytes(self.link.child_id()))
                .flatten();
            bytes.and_then(|bytes| self.memory_over(bytes))
        });
        if let Some(why) = over {
            if self.kill_running(why) {
                self.link.nudge();
            }
        }
    }

    fn lost(&self) {
        let mut state = lock(&self.state);
        state.ready = false;
        let running = state.running.take();
        drop(state);
        if let Some(running) = running {
            self.watch.job_ended(running.job);
            let why = running
                .kill
                .unwrap_or_else(|| JobError::Crashed("the media helper ended while the job ran".to_string()));
            let _ = running.events.try_send(Event::Ended(Err(why)));
        }
        self.watch.reset();
        self.shared.notify();
    }

    fn ended(&self, ended: &Ended) {
        let mut state = lock(&self.state);
        state.ready = false;
        let not_started = match ended {
            Ended::NotInstalled { .. } | Ended::NotSpawned(_) | Ended::NotStarted(_) | Ended::Refused(_) => true,
            Ended::Killed(_) | Ended::Exited(_) => !state.ready_this_run,
        };
        let first = not_started && state.not_started.is_none();
        if not_started {
            state.not_started = Some(match ended {
                Ended::Exited(_) | Ended::Killed(_) => format!(
                    "{} before it said hello (a moqui-gpl-helper without the media subcommand?)",
                    ended.reason()
                ),
                _ => ended.reason(),
            });
        }
        let reason = state.not_started.clone();
        drop(state);
        if first && self.index == 0 {
            if let Some(reason) = reason {
                self.shared.record("helper", &reason);
            }
        }
        self.shared.notify();
    }
}

/// The pool: its helpers, each under its supervisor, and the callers waiting for one.
pub(crate) struct Pool {
    config: Arc<PoolConfig>,
    shared: Arc<Shared>,
    workers: Vec<Arc<Worker>>,
    supervisors: Vec<Supervisor>,
}

impl Pool {
    /// Starts `config.workers` helpers that `spawn` makes, reading their memory with `memory`.
    pub(crate) fn start(config: PoolConfig, spawn: Arc<dyn Spawn>, memory: Arc<dyn ResidentMemory>) -> Pool {
        let config = Arc::new(config);
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            changed: Condvar::new(),
            next_job: AtomicU64::new(1),
            counts: Mutex::new(Counts::default()),
        });
        let mut workers = Vec::new();
        let mut supervisors = Vec::new();
        for index in 0..config.workers.max(1) {
            let link = Link::new(format!("Media helper {}", index + 1));
            let root = config.root_base.as_ref().map(|base| worker_root(base, index));
            let worker = Arc::new(Worker {
                index,
                root,
                link: Arc::clone(&link),
                config: Arc::clone(&config),
                shared: Arc::clone(&shared),
                memory: Arc::clone(&memory),
                watch: ProgressWatch::new(config.quiet),
                state: Mutex::new(WorkerState::default()),
            });
            supervisors.push(Supervisor::start(
                link,
                Arc::clone(&worker) as Arc<dyn Layer>,
                Arc::clone(&spawn),
                config.backoff,
                &format!("{}-{}", config.thread, index + 1),
            ));
            workers.push(worker);
        }
        Pool {
            config,
            shared,
            workers,
            supervisors,
        }
    }

    /// Whether a job can be given to a helper now.
    pub(crate) fn availability(&self) -> Availability {
        let mut why = None;
        let mut starting = false;
        for worker in &self.workers {
            let state = lock(&worker.state);
            if state.ready {
                return Availability::Ready;
            }
            match &state.not_started {
                Some(reason) => {
                    why.get_or_insert_with(|| reason.clone());
                }
                None => starting = true,
            }
        }
        match why {
            Some(why) if !starting => Availability::Unavailable(why),
            _ => Availability::Starting,
        }
    }

    /// Waits up to `wait` for the pool to be ready or unavailable, and says which.
    pub(crate) fn settle(&self, wait: Duration) -> Availability {
        let until = Instant::now() + wait;
        let mut queue = lock(&self.shared.queue);
        loop {
            let availability = self.availability();
            let now = Instant::now();
            if availability != Availability::Starting || now >= until {
                return availability;
            }
            queue = self
                .shared
                .changed
                .wait_timeout(queue, (until - now).min(WAIT_TICK))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The hello of a helper that agreed, once one did.
    pub(crate) fn hello(&self) -> Option<HelperHello> {
        self.workers.iter().find_map(|worker| lock(&worker.state).hello.clone())
    }

    /// Runs a job on a free helper, waiting in the queue for one at most `wait` (held to the job time limit): `prepare`
    /// makes the job's files under the helper's root (or under `base` with no root) and its command, only once a helper
    /// is held, so a caller refused `busy` or waiting copies nothing; then the command runs. What `prepare` made and the
    /// helper's answer, or why it failed. `progress` hears the job's progress events.
    #[cfg(test)]
    pub(crate) fn run<T: JobFiles>(
        &self,
        turn: impl Into<Turn>,
        base: &Path,
        prepare: impl FnOnce(&Held<'_>) -> Result<(T, Command), JobError>,
        progress: Option<ProgressFn>,
    ) -> Result<(T, FromHelper), JobError> {
        self.run_cancellable(turn, base, prepare, progress, None, None)
    }

    /// [`Pool::run`], and the job cancelled once `cancel` is set: in the queue, by `prepare` between its steps, or by
    /// the helper at the job's next progress line (it answers `cancelled`); with `time_limit` in place of the pool's
    /// `job_timeout` (a long compose).
    pub(crate) fn run_cancellable<T: JobFiles>(
        &self,
        turn: impl Into<Turn>,
        base: &Path,
        prepare: impl FnOnce(&Held<'_>) -> Result<(T, Command), JobError>,
        progress: Option<ProgressFn>,
        cancel: Option<Arc<AtomicBool>>,
        time_limit: Option<Duration>,
    ) -> Result<(T, FromHelper), JobError> {
        let limit = time_limit.unwrap_or(self.config.job_timeout);
        let Turn { wait, who } = turn.into();
        let worker = self.take_worker(wait.min(limit), who, cancel.as_deref())?;
        let reads_windows = lock(&worker.state)
            .hello
            .as_ref()
            .is_some_and(HelperHello::reads_windows);
        let held = Held {
            root: worker.root.as_deref().unwrap_or(base),
            reads_windows,
        };
        let outcome = prepare(&held).and_then(|(mut made, command)| {
            if cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
                return Err(JobError::Helper {
                    code: "cancelled".to_string(),
                    message: "the job was cancelled before it started".to_string(),
                });
            }
            let job = self.shared.job_id();
            let answer = worker.execute(job, command, progress, cancel, limit, &mut made)?;
            Ok((made, answer))
        });
        lock(&worker.state).busy = false;
        self.shared.notify();
        let mut counts = lock(&self.shared.counts);
        match &outcome {
            Ok(_) => counts.completed += 1,
            Err(_) => counts.failed += 1,
        }
        drop(counts);
        if let Err(error) = &outcome {
            self.shared.record(error.reason_code(), &error.message());
            tracing::info!("A media job failed ({}): {}", error.reason_code(), error.message());
        }
        outcome
    }

    /// A ready, idle helper, marked busy; the caller waits its turn in the queue for one, at most `wait`, and leaves
    /// the queue once `cancel` is set. A request that waits lends its worker's place meanwhile
    /// ([`moqui_core::service::outside`]), and is refused busy when as many as may do so do. One for a user whose callers
    /// have half of the queue already waits outside it, within the same `wait`, until one of them leaves.
    fn take_worker(
        &self,
        wait: Duration,
        who: Option<String>,
        cancel: Option<&AtomicBool>,
    ) -> Result<Arc<Worker>, JobError> {
        // the caller's server: its stop waits for the thread this waits on, and closes the pool only after that
        let factory = moqui_core::context::ExecutionContext::with_current(|ec| Arc::clone(ec.factory()));
        let stops = || factory.as_ref().is_some_and(|factory| factory.is_shutting_down());
        let until = Instant::now() + wait;
        let mut queue = lock(&self.shared.queue);
        if queue.closed || stops() {
            return Err(JobError::NotAvailable("media processing is stopping".to_string()));
        }
        let most = self.config.queue;
        let past_share = who.as_ref().filter(|who| {
            let before = queue.outside.iter().any(|(_, whose)| whose == *who);
            before || !queue.in_share(who, most)
        });
        let past_share = past_share.cloned();
        let has_most_outside = past_share.as_ref().is_some_and(|who| {
            let theirs = queue.outside.iter().filter(|(_, whose)| whose == who);
            theirs.count() >= MOST_OUTSIDE_OF_USER
        });
        if has_most_outside {
            drop(queue);
            self.shared.record("busy", &JobError::Busy.message());
            return Err(JobError::Busy);
        }
        if past_share.is_none() && queue.waiting.len() >= most {
            // no room to wait: only a helper free now, when no one waits before this caller
            let free = if queue.waiting.is_empty() {
                self.claim_free()
            } else {
                None
            };
            drop(queue);
            if let Some(worker) = free {
                self.shared.notify();
                return Ok(worker);
            }
            self.shared.record("busy", &JobError::Busy.message());
            return Err(JobError::Busy);
        }
        let ticket = queue.next_ticket;
        queue.next_ticket += 1;
        match past_share {
            Some(who) => queue.outside.push_back((ticket, who)),
            None => queue.waiting.push_back((ticket, who)),
        }
        let look = |queue: &mut Queue| self.look(queue, ticket, cancel, &stops);
        let found = look(&mut queue);
        drop(queue);
        if let Some(found) = found {
            self.shared.notify();
            return found;
        }
        // a request's wait lends its worker's place, so waits for a helper do not take the places of other requests
        let waited = moqui_core::service::outside(|| {
            let mut queue = lock(&self.shared.queue);
            loop {
                let now = Instant::now();
                let found = look(&mut queue).or_else(|| {
                    (now >= until).then(|| {
                        queue.leave(ticket);
                        Err(JobError::Busy)
                    })
                });
                if let Some(found) = found {
                    return found;
                }
                queue = self
                    .shared
                    .changed
                    .wait_timeout(queue, (until - now).min(WAIT_TICK))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        });
        let found = waited.unwrap_or_else(|| {
            lock(&self.shared.queue).leave(ticket);
            self.shared.record("busy", &JobError::Busy.message());
            Err(JobError::Busy)
        });
        self.shared.notify();
        found
    }

    /// What the caller with `ticket` in `queue` has now: a helper, or why it gets none, and it has left the queue; or
    /// nothing yet.
    fn look(
        &self,
        queue: &mut Queue,
        ticket: u64,
        cancel: Option<&AtomicBool>,
        stops: &dyn Fn() -> bool,
    ) -> Option<Result<Arc<Worker>, JobError>> {
        queue.admit(self.config.queue);
        let why = if queue.closed || stops() {
            JobError::NotAvailable("media processing is stopping".to_string())
        } else if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            JobError::Helper {
                code: "cancelled".to_string(),
                message: "the job was cancelled while it waited for a helper".to_string(),
            }
        } else if let Availability::Unavailable(why) = self.availability() {
            JobError::NotAvailable(why)
        } else {
            let is_first = queue.waiting.front().is_some_and(|(first, _)| *first == ticket);
            let worker = is_first.then(|| self.claim_free()).flatten()?;
            queue.waiting.pop_front();
            return Some(Ok(worker));
        };
        queue.leave(ticket);
        Some(Err(why))
    }

    /// A ready helper with no job, marked busy. The caller holds the queue's lock.
    fn claim_free(&self) -> Option<Arc<Worker>> {
        self.workers
            .iter()
            .find(|worker| {
                let mut state = lock(&worker.state);
                let free = state.ready && !state.busy;
                if free {
                    state.busy = true;
                }
                free
            })
            .map(Arc::clone)
    }

    /// What the pool says of itself.
    pub(crate) fn status(&self) -> PoolStatus {
        let (state, reason) = match self.availability() {
            Availability::Ready => ("ready", None),
            Availability::Starting => ("starting", None),
            Availability::Unavailable(why) => ("unavailable", Some(why)),
        };
        let mut ready_workers = 0;
        let mut running = 0;
        for worker in &self.workers {
            let state = lock(&worker.state);
            ready_workers += usize::from(state.ready);
            running += usize::from(state.running.is_some());
        }
        let queued = {
            let queue = lock(&self.shared.queue);
            queue.waiting.len() + queue.outside.len()
        };
        let counts = lock(&self.shared.counts);
        PoolStatus {
            state: state.to_string(),
            reason,
            hello: self.hello(),
            workers: self.workers.len(),
            ready_workers,
            running,
            queued,
            completed: counts.completed,
            failed: counts.failed,
            failures: counts.failures.iter().cloned().collect(),
            log: self
                .workers
                .first()
                .map(|worker| worker.link.log_tail())
                .unwrap_or_default(),
        }
    }

    /// How many times its helpers were started, in all.
    #[cfg(test)]
    pub(crate) fn spawns(&self) -> u32 {
        self.workers.iter().map(|worker| worker.link.spawns()).sum()
    }

    /// Stops its helpers; the callers waiting are answered not available.
    pub(crate) fn close(&self) {
        lock(&self.shared.queue).closed = true;
        self.shared.changed.notify_all();
        for supervisor in &self.supervisors {
            supervisor.link().begin_stop();
        }
        for supervisor in &self.supervisors {
            supervisor.close();
        }
    }
}

/// The root of worker `index` (from 0) under `base`: `<base>/w<index + 1>`, made and resolved (no link), as the helper is
/// told it and its jobs' directories are made under it. One that cannot be made is said when the helper starts.
pub(crate) fn worker_root(base: &Path, index: usize) -> PathBuf {
    let root = base.join(format!("w{}", index + 1));
    if let Err(error) = std::fs::create_dir_all(&root) {
        tracing::error!("The media helper root {} was not made: {error}", root.display());
    }
    root.canonicalize().unwrap_or(root)
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.close();
    }
}
