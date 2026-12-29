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

//! The helper's life (plans/archive/ML-Helper.md §2.1; docs/interfaces/Ml-Helper.md): the hello and its answer, the
//! configure, then the server's messages until its input ends.
//!
//! - **Threads.** One thread reads the server's messages, and the calling thread serves them and never waits on a call.
//!   An open runs on a thread of its own (it may wait in the engine's queue, or load a model); each open session has a
//!   thread that runs its calls one at a time, in the order they came, forwarding each chunk as it comes and then the
//!   answer; one writer thread writes every message, from two queues ([`Out`]). A session's or an open's thread with a
//!   message waits for room in the data queue (the server reading slowly holds a stream back); the reader's own answers
//!   (a fit, the status, an unload's, an error) go in the control queue, which the writer takes first and which never
//!   makes the reader wait: it holds [`CONTROL_QUEUE`] answers, far more than the server has asks in flight, and only
//!   past that is one dropped and said in the log. A script's log lines never wait either: past the data queue's room
//!   they are dropped.
//! - **Cancel.** A cancel of an open's call gives up its wait (`OpenBounds::give_up`); of a session's call, stops that
//!   call and every call of the session before it (or with `ask` asks them to stop), as `Session::stop` does: the one
//!   running and those queued behind it; one that has not started stops as it starts.
//! - **Close** lets the session go: what it runs is stopped, a call it has not started is answered closed, and the
//!   engine keeps the model loaded for the next caller.
//! - **The log.** A model script's `ec.logger` lines go to the server as [`Body::Log`] messages; the engine's own log
//!   is the process's standard error ([`crate::log`]).
//! - **The end.** The input ending, or a [`Body::Shutdown`], shuts the engine down (its sessions stopped, their threads
//!   waited for, bounded) and the helper exits; a stream out of step ends it too. So does a GPU that takes no more work
//!   ([`EXIT_GPU`]), which is looked at after each call that failed: only another process can use that GPU again, and
//!   the server starts one.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use moqui_ml::catalog::Mode;
use moqui_ml::session::{Engine, EngineHooks, ErrorKind, Event, Session, SessionError};
use moqui_ml::wire;
use moqui_ml_proto::message::{
    check_welcome, paces_chunks, read_message, says_ready_status, write_message, Body, Configure, DeviceInfo, Envelope,
    LogRecord, Queued, Status, CHUNKS_AHEAD, CHUNK_BYTES_AHEAD,
};
use moqui_ml_proto::types as w;
use moqui_ml_proto::{ProtoError, EXIT_VERSION};

/// The exit code of a helper with a GPU that takes no more work (2 and 3 are [`EXIT_VERSION`]'s and the serve mode's).
pub const EXIT_GPU: i32 = 4;

/// The messages that wait for the writer: a few seconds of speech frames and tokens of every session.
const OUT_QUEUE: usize = 256;
/// The reader's own answers that wait for the writer, ahead of the data: each answers one of the server's asks, and
/// the server has a few in flight at most.
const CONTROL_QUEUE: usize = 1024;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How [`serve`] runs.
pub struct Options {
    /// The version its hello says.
    pub version: String,
    /// The source revision its hello says ([`crate::REVISION`] for the binary).
    pub revision: String,
    /// Holds itself to the configure's directories (Landlock) and makes no new socket (seccomp) before its first
    /// session: the binary does; a test, which runs the loop in its own process, does not.
    pub confine: bool,
    /// The engine's hooks: a test's; `None` for the helper's own (a script's log lines to the server, the host's
    /// memory).
    pub hooks: Option<EngineHooks>,
    /// The devices its hello and status say: detected (opening each GPU this build has) when `None`; a test's own
    /// list opens none.
    pub devices: Option<Vec<DeviceInfo>>,
    /// The opened GPU that takes no more work and why, asked after a call that failed.
    pub lost_gpu: fn() -> Option<String>,
}

impl Options {
    /// The binary's: detected, confined, its own hooks.
    pub fn helper() -> Options {
        Options {
            version: crate::VERSION.to_string(),
            revision: crate::REVISION.to_string(),
            confine: true,
            hooks: None,
            devices: None,
            lost_gpu: moqui_ml::device::lost_gpu,
        }
    }
}

/// The helper's whole life over `input` and `output` (its standard input and output); its exit code: 0 at the end of
/// its input or a shutdown, [`EXIT_VERSION`] when the server refused its hello or welcomed it to a version it does not
/// speak, [`EXIT_GPU`] when a GPU takes no more work, 1 when the stream broke.
pub fn serve(input: impl Read + Send + 'static, output: impl Write + Send + 'static, options: Options) -> i32 {
    let mut input = input;
    let mut output = output;
    let mut hello = crate::hello::hello(&options.version, options.devices.clone());
    hello.revision = Some(options.revision.clone());
    let mut devices = hello.devices.clone();
    // the hello and the handshake on this thread, before the writer: Landlock, applied below, holds only the threads
    // started after it
    if let Err(error) = write_message(&mut output, &Envelope::new(Body::Hello(hello)), None) {
        tracing::error!("the hello was not written: {error}");
        return 1;
    }
    let welcomed = match read_message(&mut input, None) {
        Ok(Some(Envelope {
            body: Body::Welcome { protocol },
            ..
        })) => match check_welcome(protocol) {
            Ok(agreed) => agreed,
            Err(error) => {
                tracing::error!("welcomed to a version this helper does not speak: {error}");
                return EXIT_VERSION;
            }
        },
        Ok(Some(Envelope {
            body: Body::Refused { reason },
            ..
        })) => {
            tracing::error!("the server refused this helper: {reason}");
            return EXIT_VERSION;
        }
        Ok(None) => return 0,
        Ok(Some(other)) => {
            tracing::error!("the server's first message is not a welcome: {:?}", other.body);
            return 1;
        }
        Err(error) => {
            tracing::error!("the server's welcome did not read: {error}");
            return 1;
        }
    };
    let configure = match read_message(&mut input, None) {
        Ok(Some(Envelope {
            body: Body::Configure(configure),
            ..
        })) => configure,
        Ok(
            None
            | Some(Envelope {
                body: Body::Shutdown, ..
            }),
        ) => return 0,
        Ok(Some(other)) => {
            tracing::error!("the server's second message is not a configure: {:?}", other.body);
            return 1;
        }
        Err(error) => {
            tracing::error!("the server's configure did not read: {error}");
            return 1;
        }
    };
    let spill = configure.spill.clone();
    let held = options.confine.then(|| confine(&configure));
    let (out, writer) = Out::start(output, spill.clone());
    let hooks = options.hooks.unwrap_or_else(|| own_hooks(&out));
    // a probe of a GPU against the CPU is kept for this build's revision (plans/archive/Candle-Vulkan.md VK4)
    moqui_ml::device::set_build_revision(&options.revision);
    let engine = Engine::new(wire::engine_config(&configure), hooks);
    tracing::info!(
        device = %configure.engine.device.name(),
        "the engine is ready"
    );
    // an integrated GPU's probe against the CPU, which the engine ran as it started with ml@device auto
    crate::hello::weighed(&mut devices);
    // the reader hands each message over as it is taken, and reads the next meanwhile
    let (steps, next) = mpsc::sync_channel(0);
    let served = Arc::new(Served {
        engine,
        out,
        devices,
        held,
        lost_gpu: options.lost_gpu,
        steps: steps.clone(),
        sessions: Mutex::new(HashMap::new()),
        calls: Mutex::new(HashMap::new()),
        paced: paces_chunks(welcomed),
        room: Condvar::new(),
        opens: Mutex::new(HashMap::new()),
        next_session: AtomicU64::new(1),
    });
    if says_ready_status(welcomed) {
        // the status unasked, once ready: the server takes the helper as ready when it comes (READY_STATUS)
        served.reply(None, Body::Status(served.status()));
    }
    let reader = std::thread::Builder::new()
        .name("ml-reader".to_string())
        .spawn(move || loop {
            let read = read_message(&mut input, spill.as_deref()).map(|message| message.map(Box::new));
            let last = !matches!(
                read,
                Ok(Some(_)) | Err(ProtoError::Message { .. } | ProtoError::File { .. })
            );
            if steps.send(Step::Read(read)).is_err() || last {
                return;
            }
        });
    if let Err(error) = reader {
        tracing::error!("the thread that reads the server's messages did not start: {error}");
        return 1;
    }
    let code = loop {
        match next.recv() {
            Ok(Step::Read(Ok(Some(message)))) => {
                if served.dispatch(*message) {
                    break 0;
                }
            }
            Ok(Step::Read(Ok(None))) => break 0,
            Ok(Step::Read(Err(error @ (ProtoError::Message { .. } | ProtoError::File { .. })))) => {
                served.reply(
                    error.call(),
                    Body::Error {
                        message: error.to_string(),
                    },
                );
            }
            Ok(Step::Read(Err(error))) => {
                tracing::error!("the server's stream broke: {error}");
                break 1;
            }
            Ok(Step::Lost(why)) => {
                tracing::error!("a GPU takes no more work until another helper opens it, so this one ends: {why}");
                break EXIT_GPU;
            }
            Err(_) => break 1,
        }
    };
    drop(next);
    served.close_all();
    served.engine.shutdown();
    // what the GPU backends built and hold only in memory (candle's Vulkan pipelines), for the next start
    moqui_ml::device::save_kernel_caches();
    let Served { out, .. } = match Arc::try_unwrap(served) {
        Ok(served) => served,
        // a thread of an open or a session still holds it: the writer ends when the last of them lets it go
        Err(_) => return code,
    };
    drop(out);
    let _ = writer.join();
    code
}

/// Holds the process to the configure's directories and to the sockets it has; how, logged and for the status.
fn confine(configure: &Configure) -> String {
    let directories = match crate::sandbox::confine(configure) {
        Ok((true, how)) => {
            let said = format!("held to its directories by Landlock: {how}");
            tracing::info!("{said}");
            said
        }
        Ok((false, how)) => not_held(format!("not held to its directories by Landlock: {how}")),
        Err(error) => not_held(format!("not held to its directories by Landlock: {error}")),
    };
    let sockets = match crate::sandbox::no_new_sockets() {
        Ok(()) => {
            tracing::info!("no new socket (seccomp)");
            "no new socket (seccomp)".to_string()
        }
        Err(error) => not_held(format!("new sockets are not refused (seccomp): {error}")),
    };
    format!("{directories}; {sockets}")
}

fn not_held(said: String) -> String {
    tracing::warn!("{said}");
    said
}

/// The helper's own hooks: a script's log lines to the server; the host's memory.
fn own_hooks(out: &Out) -> EngineHooks {
    let out = out.clone();
    EngineHooks {
        logger: Arc::new(move |model, level, text| {
            out.try_send(Envelope::new(Body::Log(LogRecord {
                level: level.into(),
                model: Some(model.to_string()),
                message: text.to_string(),
            })));
        }),
        ..EngineHooks::default()
    }
}

/// The writer's two queues: the reader's control answers, written first, and the data (chunks, answers, log lines).
#[derive(Default)]
struct Lanes {
    control: VecDeque<Envelope>,
    data: VecDeque<Envelope>,
    /// The [`Out`]s that may still queue: none, and the writer ends once it has written the rest.
    senders: usize,
    /// The writer ended (the stream broke): nothing more is queued.
    ended: bool,
}

struct Queues {
    lanes: Mutex<Lanes>,
    /// Something was queued, taken, or the senders or the writer ended.
    changed: Condvar,
}

/// A sender to the writer thread, which writes the messages to the server one at a time.
struct Out {
    queues: Arc<Queues>,
}

impl Clone for Out {
    fn clone(&self) -> Out {
        lock(&self.queues.lanes).senders += 1;
        Out {
            queues: Arc::clone(&self.queues),
        }
    }
}

impl Drop for Out {
    fn drop(&mut self) {
        lock(&self.queues.lanes).senders -= 1;
        self.queues.changed.notify_all();
    }
}

impl Out {
    /// The writer thread over `output`, samples past the payload's limit spilled to `spill`.
    fn start(output: impl Write + Send + 'static, spill: Option<PathBuf>) -> (Out, std::thread::JoinHandle<()>) {
        let queues = Arc::new(Queues {
            lanes: Mutex::new(Lanes {
                senders: 1,
                ..Lanes::default()
            }),
            changed: Condvar::new(),
        });
        let taken = Arc::clone(&queues);
        let writer = std::thread::Builder::new()
            .name("ml-helper-out".to_string())
            .spawn(move || write_all(output, &taken, spill))
            .expect("the writer thread starts (no thread, no helper)");
        (Out { queues }, writer)
    }

    /// Queues `message` with the data, waiting for room; false when the writer has ended.
    fn send(&self, message: Envelope) -> bool {
        let mut lanes = lock(&self.queues.lanes);
        loop {
            if lanes.ended {
                return false;
            }
            if lanes.data.len() < OUT_QUEUE {
                lanes.data.push_back(message);
                drop(lanes);
                self.queues.changed.notify_all();
                return true;
            }
            lanes = self.queues.changed.wait(lanes).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Queues `message` with the data unless the data queue is full (a log line: said in the log and dropped) or the
    /// writer has ended. Never waits.
    fn try_send(&self, message: Envelope) {
        let mut lanes = lock(&self.queues.lanes);
        if lanes.ended {
            return;
        }
        if lanes.data.len() >= OUT_QUEUE {
            drop(lanes);
            tracing::warn!("the server is not reading: a {} was dropped", body_name(&message.body));
            return;
        }
        lanes.data.push_back(message);
        drop(lanes);
        self.queues.changed.notify_all();
    }

    /// Queues the reader's own answer ahead of the data. Never waits: past [`CONTROL_QUEUE`] answers it is dropped
    /// and said in the log.
    fn control(&self, message: Envelope) {
        let mut lanes = lock(&self.queues.lanes);
        if lanes.ended {
            return;
        }
        if lanes.control.len() >= CONTROL_QUEUE {
            drop(lanes);
            tracing::warn!("the server is not reading: a {} was dropped", body_name(&message.body));
            return;
        }
        lanes.control.push_back(message);
        drop(lanes);
        self.queues.changed.notify_all();
    }
}

/// The next message for the writer, the control answers first; `None` once every sender is gone and both queues are
/// empty.
fn next_message(queues: &Queues) -> Option<Envelope> {
    let mut lanes = lock(&queues.lanes);
    loop {
        if let Some(message) = lanes.control.pop_front() {
            return Some(message);
        }
        if let Some(message) = lanes.data.pop_front() {
            drop(lanes);
            // room for a sender waiting on a full data queue
            queues.changed.notify_all();
            return Some(message);
        }
        if lanes.senders == 0 {
            return None;
        }
        lanes = queues.changed.wait(lanes).unwrap_or_else(PoisonError::into_inner);
    }
}

/// The writer thread: each message as a frame; a message that cannot be one is answered an error on its call, and a
/// stream that will not take a write ends the thread (and every sender's wait).
fn write_all(output: impl Write, queues: &Queues, spill: Option<PathBuf>) {
    write_until_broken(output, queues, spill.as_deref());
    let mut lanes = lock(&queues.lanes);
    lanes.ended = true;
    lanes.control.clear();
    lanes.data.clear();
    drop(lanes);
    queues.changed.notify_all();
}

fn write_until_broken(mut output: impl Write, queues: &Queues, spill: Option<&std::path::Path>) {
    while let Some(message) = next_message(queues) {
        match write_message(&mut output, &message, spill) {
            Ok(()) => {}
            Err(error @ (ProtoError::Message { .. } | ProtoError::File { .. } | ProtoError::TooLarge { .. })) => {
                tracing::error!("a {} was not sent: {error}", body_name(&message.body));
                let answer = Envelope {
                    call: message.call,
                    session: message.session,
                    body: Body::Error {
                        message: format!("the helper could not send its answer: {error}"),
                    },
                };
                if write_message(&mut output, &answer, None).is_err() {
                    return;
                }
            }
            Err(error) => {
                tracing::error!("the server's stream broke: {error}");
                return;
            }
        }
    }
}

fn body_name(body: &Body) -> &'static str {
    match body {
        Body::Chunk(_) => "chunk",
        Body::Done(_) => "answer",
        Body::Failed(_) => "failure",
        Body::Log(_) => "log line",
        Body::Status(_) => "status",
        Body::Fit(_) | Body::Placed(_) => "fit",
        Body::Unloaded { .. } => "unload's answer",
        Body::Opened => "open's answer",
        _ => "message",
    }
}

/// A call of a session, from its message until its answer is sent.
#[derive(Default)]
struct CallState {
    session: u64,
    /// Its number in the session, once it was sent to it.
    seq: Option<u64>,
    /// A cancel that came before it was sent (`ask` or not).
    cancel: Option<bool>,
    /// A cancel came: its chunks wait for no one.
    canceled: bool,
    /// Its chunks sent, and those the server says its caller took.
    sent: u64,
    taken: u64,
    /// The bytes of the chunks sent and not taken, the oldest first.
    ahead: VecDeque<u64>,
}

impl CallState {
    /// Whether another chunk may go: the caller is not too far behind ([`CHUNKS_AHEAD`], [`CHUNK_BYTES_AHEAD`]).
    fn has_room(&self) -> bool {
        self.canceled
            || ((self.ahead.len() as u64) < CHUNKS_AHEAD && self.ahead.iter().sum::<u64>() < CHUNK_BYTES_AHEAD)
    }

    fn took(&mut self, chunks: u64) {
        self.taken = self.taken.max(chunks);
        while self.sent - (self.ahead.len() as u64) < self.taken && self.ahead.pop_front().is_some() {}
    }
}

/// A session the server holds.
struct Held {
    id: u64,
    session: Session,
    /// Its calls, to its thread; none once it is closed.
    calls: Mutex<Option<Sender<Job>>>,
    closed: AtomicBool,
}

/// A call for a session's thread.
struct Job {
    call: u64,
    request: w::Request,
    timeout: Option<Duration>,
}

/// What the calling thread takes next.
enum Step {
    /// The server's next message, or how its stream ended or failed.
    Read(Result<Option<Box<Envelope>>, ProtoError>),
    /// A GPU that takes no more work, and why.
    Lost(String),
}

/// What the calling thread, the opens' threads and the sessions' threads share.
struct Served {
    engine: Engine,
    out: Out,
    devices: Vec<DeviceInfo>,
    /// How the process holds itself ([`confine`]); none where it was told not to.
    held: Option<String>,
    /// [`Options::lost_gpu`].
    lost_gpu: fn() -> Option<String>,
    steps: SyncSender<Step>,
    sessions: Mutex<HashMap<u64, Arc<Held>>>,
    calls: Mutex<HashMap<u64, CallState>>,
    /// Whether the server says what its callers took ([`moqui_ml_proto::PACES_CHUNKS`]).
    paced: bool,
    /// A call's chunks were taken, or it or its session is not to be waited for.
    room: Condvar,
    /// The opens waiting, by call: set when the server gives one up.
    opens: Mutex<HashMap<u64, Arc<AtomicBool>>>,
    next_session: AtomicU64,
}

impl Served {
    /// After a call answered with `error`: ends the helper when a GPU takes no more work. A call that ran nothing (the
    /// queue full, the model too large) says nothing of a GPU.
    fn look_at_gpus(&self, error: &SessionError) {
        if !matches!(
            error.kind,
            ErrorKind::Load(_) | ErrorKind::Script(_) | ErrorKind::Panic(_)
        ) {
            return;
        }
        if let Some(why) = (self.lost_gpu)() {
            // refused once the helper is ending
            let _ = self.steps.send(Step::Lost(why));
        }
    }

    /// The calling thread's answer to call `call`, never waiting, ahead of the data.
    fn reply(&self, call: Option<u64>, body: Body) {
        self.out.control(Envelope {
            call,
            session: None,
            body,
        });
    }

    /// Serves one message; true when the helper is to end.
    fn dispatch(self: &Arc<Self>, message: Envelope) -> bool {
        let Envelope { call, session, body } = message;
        match (body, call, session) {
            (
                Body::Open {
                    spec,
                    caller,
                    options,
                    bounds,
                },
                Some(call),
                _,
            ) => self.open(call, spec, caller, options, bounds),
            (Body::Call { request, timeout }, Some(call), Some(session)) => self.call(call, session, request, timeout),
            (Body::Cancel { ask }, Some(call), _) => self.cancel(call, ask),
            (Body::Taken { chunks }, Some(call), _) => {
                // none waits for a call answered already
                if let Some(state) = lock(&self.calls).get_mut(&call) {
                    state.took(chunks);
                    self.room.notify_all();
                }
            }
            (Body::Close, _, Some(session)) => self.close(session),
            (Body::AskFit { model, need }, Some(call), _) => {
                self.reply(Some(call), Body::Fit(self.engine.fit(&model, &need).into()));
            }
            (Body::AskPlace { spec }, Some(call), _) => {
                let spec: moqui_ml::session::ModelSpec = (*spec).into();
                self.reply(Some(call), Body::Placed(self.engine.fit_spec(&spec).into()));
            }
            (Body::Unload { model }, Some(call), _) => {
                let sessions = self.engine.unload(&model);
                self.reply(Some(call), Body::Unloaded { sessions });
            }
            (Body::AskStatus, call, _) => self.reply(call, Body::Status(self.status())),
            (Body::Shutdown, _, _) => return true,
            (Body::Configure(_), call, _) => self.reply(
                call,
                Body::Error {
                    message: "the helper is configured once; another configure starts another helper".to_string(),
                },
            ),
            (body, call, _) => self.reply(
                call,
                Body::Error {
                    message: format!("a {} message the helper does not serve here", body_kind(&body)),
                },
            ),
        }
        false
    }

    /// An open, on a thread of its own: it may wait in the engine's queue and load the model.
    fn open(
        self: &Arc<Self>,
        call: u64,
        spec: w::ModelSpec,
        caller: String,
        options: serde_json::Value,
        bounds: w::OpenBounds,
    ) {
        let give_up = Arc::new(AtomicBool::new(false));
        lock(&self.opens).insert(call, Arc::clone(&give_up));
        let served = Arc::clone(self);
        let started = std::thread::Builder::new()
            .name(format!("ml-open-{call}"))
            .spawn(move || {
                let stop = || give_up.load(Ordering::SeqCst);
                let bounds = wire::open_bounds(&bounds, Some(&stop));
                let opened = served.engine.open_bounded(&spec.into(), &caller, options, bounds);
                lock(&served.opens).remove(&call);
                match opened {
                    Ok(session) => served.opened(call, session),
                    Err(error) => {
                        let answer = Envelope::of_call(call, Body::Failed(error.clone().into()));
                        served.out.send(answer);
                        served.look_at_gpus(&error);
                    }
                }
            });
        if let Err(error) = started {
            lock(&self.opens).remove(&call);
            self.reply(
                Some(call),
                Body::Error {
                    message: format!("the open's thread did not start: {error}"),
                },
            );
        }
    }

    /// A session opened for `call`: held, its thread started, and its id answered.
    fn opened(self: &Arc<Self>, call: u64, session: Session) {
        let id = self.next_session.fetch_add(1, Ordering::SeqCst);
        let (calls, jobs) = mpsc::channel();
        let held = Arc::new(Held {
            id,
            session,
            calls: Mutex::new(Some(calls)),
            closed: AtomicBool::new(false),
        });
        lock(&self.sessions).insert(id, Arc::clone(&held));
        let served = Arc::clone(self);
        let thread_held = Arc::clone(&held);
        let started = std::thread::Builder::new()
            .name(format!("ml-session-{id}"))
            .spawn(move || served.run_session(&thread_held, &jobs));
        if let Err(error) = started {
            lock(&self.sessions).remove(&id);
            self.out.send(Envelope::of_call(
                call,
                Body::Error {
                    message: format!("the session's thread did not start: {error}"),
                },
            ));
            return;
        }
        self.out.send(Envelope::on_session(Some(call), id, Body::Opened));
    }

    /// A session's thread: its calls in order, each forwarded chunk by chunk, until it is closed.
    fn run_session(&self, held: &Held, jobs: &Receiver<Job>) {
        for job in jobs {
            let call = job.call;
            if held.closed.load(Ordering::SeqCst) {
                lock(&self.calls).remove(&call);
                let closed = w::SessionError {
                    model: held.session.model().to_string(),
                    mode: held.session.mode(),
                    kind: w::ErrorKind::Closed("the session was closed before the call ran".to_string()),
                };
                self.out
                    .send(Envelope::on_session(Some(call), held.id, Body::Failed(closed)));
                continue;
            }
            let timeout = job.timeout.unwrap_or(self.engine.config().call_timeout);
            // the cancel is looked at and the call sent under one lock, so a stop that came first is never raced by
            // the call's start: a call stopped before it was sent is not run, as the engine answers one stopped before
            // it starts (an ask still runs it, its callbacks answering false)
            let mut calls = lock(&self.calls);
            if calls.get(&call).and_then(|state| state.cancel) == Some(false) {
                calls.remove(&call);
                drop(calls);
                let stopped = w::SessionError {
                    model: held.session.model().to_string(),
                    mode: held.session.mode(),
                    kind: w::ErrorKind::Interrupted("it was stopped before it started".to_string()),
                };
                self.out
                    .send(Envelope::on_session(Some(call), held.id, Body::Failed(stopped)));
                continue;
            }
            let pending = held.session.send_within(job.request.into(), timeout);
            let seq = pending.seq();
            let cancel = calls.get_mut(&call).and_then(|state| {
                state.seq = Some(seq);
                state.cancel
            });
            drop(calls);
            if let Some(ask) = cancel {
                held.session.stop_call(seq, ask);
            }
            // past the call's own deadline its script has ended, and what it sent before is let go at once
            let until = Instant::now().checked_add(timeout);
            for event in pending {
                if let Event::Chunk(_) = &event {
                    self.wait_for_room(held, call, until);
                }
                let done = matches!(event, Event::Done(_));
                let failed = match &event {
                    Event::Done(Err(error)) => Some(error.clone()),
                    _ => None,
                };
                if done {
                    lock(&self.calls).remove(&call);
                }
                let body = wire::event_body(event);
                if let (Body::Chunk(chunk), true) = (&body, self.paced) {
                    if let Some(state) = lock(&self.calls).get_mut(&call) {
                        state.sent += 1;
                        state.ahead.push_back(chunk.payload_bytes());
                        // the server may have said it wants no more held back
                        state.took(0);
                    }
                }
                if !self.out.send(Envelope::on_session(Some(call), held.id, body)) {
                    // the writer has ended: the server is gone
                    held.session.stop();
                }
                if let Some(error) = failed {
                    self.look_at_gpus(&error);
                }
                if done {
                    break;
                }
            }
        }
    }

    /// Waits until the server's caller has taken enough of `call`'s chunks for another to go, so that a slow caller
    /// slows the script (whose own chunks wait for this thread) and not the server's memory: until then, or a cancel,
    /// the session's close, or `until`. A server from before [`moqui_ml_proto::PACES_CHUNKS`] is not waited for.
    fn wait_for_room(&self, held: &Held, call: u64, until: Option<Instant>) {
        if !self.paced {
            return;
        }
        let mut calls = lock(&self.calls);
        while !held.closed.load(Ordering::SeqCst) && calls.get(&call).is_some_and(|state| !state.has_room()) {
            let left = until.map_or(Duration::from_secs(60), |until| {
                until.saturating_duration_since(Instant::now())
            });
            if left.is_zero() {
                return;
            }
            calls = self
                .room
                .wait_timeout(calls, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// A session's call, to its thread.
    fn call(&self, call: u64, session: u64, request: w::Request, timeout: Option<Duration>) {
        let held = lock(&self.sessions).get(&session).cloned();
        let sent = held.as_ref().is_some_and(|held| {
            lock(&self.calls).insert(
                call,
                CallState {
                    session,
                    ..CallState::default()
                },
            );
            let job = Job { call, request, timeout };
            lock(&held.calls).as_ref().is_some_and(|calls| calls.send(job).is_ok())
        });
        if !sent {
            lock(&self.calls).remove(&call);
            self.out.control(Envelope::on_session(
                Some(call),
                session,
                Body::Error {
                    message: format!("no session {session} is open in the helper"),
                },
            ));
        }
    }

    /// A cancel of `call`: an open's wait given up, or a session's call stopped (asked, with `ask`) with every call of
    /// its session before it, as `Session::stop` stops the calls sent so far: those running stopped now, those queued
    /// as each starts. The server numbers its calls in the order it sends them, and a session runs them in that order.
    fn cancel(&self, call: u64, ask: bool) {
        if let Some(give_up) = lock(&self.opens).get(&call) {
            give_up.store(true, Ordering::SeqCst);
            return;
        }
        let mut calls = lock(&self.calls);
        let Some(session) = calls.get(&call).map(|state| state.session) else {
            // answered already
            return;
        };
        let mut running = None;
        for (_, state) in calls
            .iter_mut()
            .filter(|(number, state)| state.session == session && **number <= call)
        {
            state.canceled = true;
            match state.seq {
                Some(seq) => running = running.max(Some(seq)),
                // stopped as it is sent; a stop is not taken back by a later ask
                None => state.cancel = Some(state.cancel.map_or(ask, |before| before && ask)),
            }
        }
        drop(calls);
        self.room.notify_all();
        if let Some(seq) = running {
            if let Some(held) = lock(&self.sessions).get(&session) {
                held.session.stop_call(seq, ask);
            }
        }
    }

    /// The server lets `session` go: what it runs is stopped, and its thread ends after it.
    fn close(&self, session: u64) {
        let Some(held) = lock(&self.sessions).remove(&session) else {
            return;
        };
        {
            // under the calls' lock, so a thread about to wait for room sees it or is woken
            let _calls = lock(&self.calls);
            held.closed.store(true, Ordering::SeqCst);
        }
        self.room.notify_all();
        held.session.stop();
        lock(&held.calls).take();
    }

    /// Every session let go, as at the end.
    fn close_all(&self) {
        let ids: Vec<u64> = lock(&self.sessions).keys().copied().collect();
        for id in ids {
            self.close(id);
        }
    }

    fn status(&self) -> Status {
        Status {
            loaded: self.engine.loaded().into_iter().map(Into::into).collect(),
            queued: Mode::ALL
                .into_iter()
                .filter_map(|mode| {
                    let waiting = self.engine.queued(mode);
                    (waiting > 0).then_some(Queued { mode, waiting })
                })
                .collect(),
            // as admission reads it: less the mapped weights of loaded models
            memory: self.engine.host_memory(),
            devices: self.devices(),
            held: self.held.clone(),
        }
    }

    /// The hello's devices, each GPU's memory measured again now (as admission measures it).
    fn devices(&self) -> Vec<DeviceInfo> {
        let mut devices = self.devices.clone();
        for device in &mut devices {
            let Some(kind) = device
                .kind
                .known()
                .filter(|kind| *kind != moqui_ml::device::DeviceKind::Cpu)
            else {
                continue;
            };
            if let Some(memory) = self.engine.device_memory(kind) {
                device.total_bytes = memory.total_bytes.or(device.total_bytes);
                device.free_bytes = memory.available_bytes;
            }
        }
        devices
    }
}

fn body_kind(body: &Body) -> &'static str {
    match body {
        Body::Hello(_) => "hello",
        Body::Welcome { .. } => "welcome",
        Body::Refused { .. } => "refused",
        Body::Configure(_) => "configure",
        Body::Open { .. } => "open",
        Body::Opened => "opened",
        Body::Call { .. } => "call",
        Body::Chunk(_) => "chunk",
        Body::Taken { .. } => "taken",
        Body::Done(_) => "done",
        Body::Failed(_) => "failed",
        Body::Cancel { .. } => "cancel",
        Body::Close => "close",
        Body::AskFit { .. } => "ask_fit",
        Body::Fit(_) => "fit",
        Body::AskPlace { .. } => "ask_place",
        Body::Placed(_) => "placed",
        Body::Unload { .. } => "unload",
        Body::Unloaded { .. } => "unloaded",
        Body::AskStatus => "ask_status",
        Body::Status(_) => "status",
        Body::Log(_) => "log",
        Body::Error { .. } => "error",
        Body::Shutdown => "shutdown",
    }
}

#[cfg(test)]
#[path = "serve_tests.rs"]
pub(crate) mod tests;
