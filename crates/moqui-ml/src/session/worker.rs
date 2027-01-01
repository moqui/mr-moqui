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

//! A session's thread and runtime (plans/archive/Machine-Learning.md §2.1.3, §2.1.4): the runtime is made on the
//! thread, as crates/moqui-core/src/script/standalone.rs makes one (a heap cap, a host whose `interrupt` answers the
//! call's deadline and an unheeded stop), `ec` is installed, the model script evaluated to its object of functions and
//! its
//! `load(weights, conf)` called once. Then each message is a contract call under `catch_unwind`.

use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use quickjs_oxide::engine::api::core::{
    CallableRef, Context, FunctionOptions, HeapLimits, Host, Js, ObjectRef, PromiseState, Runtime, RuntimeError,
    RuntimeOptions, Scope, Value,
};

use super::convert::{
    bytes_to_js, exception_text, f32s_to_js, get, i16s_to_js, js_array, js_f32s, js_frames, js_image, js_to_json,
    json_to_js, kind_of, set_files, string, texts_to_js, type_error, Scale,
};
use super::reply::{Reply, Sent};
use super::{
    Aside, Chunk, Classification, ErrorKind, Event, GpuHeld, Mode, Pcm, Request, Response, SessionError, SpeechEvent,
    Transcript,
};
use crate::js::{self, LogLevel, MlEnv};
use crate::store::checked::CheckedFile;

/// The stack each session thread is spawned with, declared to the script engine.
pub(super) const STACK: usize = 8 * 1024 * 1024;

const NONE: u64 = u64::MAX;

/// A session thread's calls and its life, shared by the engine, the session's handle (any thread) and its runtime's
/// interrupt. Each call has a sequence number, so a stop meant for one call never reaches a later one, and `closed` is
/// sticky: once the engine closes a session, every call and every load on it is interrupted.
pub(super) struct Control {
    base: Instant,
    deadline_ms: AtomicU64,
    /// The running call's sequence number; 0 when none runs.
    current: AtomicU64,
    /// Calls up to this sequence number are to stop (their callbacks answer `false`).
    stop_upto: AtomicU64,
    /// Calls up to this sequence number are interrupted if they run past the grace after the latest stop (a stop, not
    /// an ask: [`Control::ask_upto`]).
    interrupt_upto: AtomicU64,
    /// When the latest stop was asked for.
    stop_ms: AtomicU64,
    next: AtomicU64,
    grace: Duration,
    /// The session thread has ended (a failed load, a panic, a poisoned runtime): its slot is not reused.
    dead: AtomicBool,
    /// The engine closed the session (shutdown, a load that ran out of time).
    closed: AtomicBool,
    /// Calls stopped one by one, on a model sessions share (their stops reach no other session's calls); a call's
    /// number goes when it is answered.
    stopped: std::sync::Mutex<std::collections::HashSet<u64>>,
}

impl Control {
    pub(super) fn new(grace: Duration) -> Control {
        Control {
            base: Instant::now(),
            deadline_ms: AtomicU64::new(NONE),
            current: AtomicU64::new(0),
            stop_upto: AtomicU64::new(0),
            interrupt_upto: AtomicU64::new(0),
            stop_ms: AtomicU64::new(NONE),
            next: AtomicU64::new(0),
            grace,
            dead: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            stopped: std::sync::Mutex::new(std::collections::HashSet::new()),
        }
    }

    fn stopped_set(&self) -> std::sync::MutexGuard<'_, std::collections::HashSet<u64>> {
        self.stopped.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Stops call `seq` alone (a session sharing its model): its callback answers `false` from now on, and it is not
    /// started if it has not been. No call is interrupted: the script ends it at its next step.
    pub(super) fn stop_one(&self, seq: u64) {
        self.stopped_set().insert(seq);
    }

    /// Call `seq` was answered: a stop of it is no longer kept.
    fn forget(&self, seq: u64) {
        self.stopped_set().remove(&seq);
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.base.elapsed().as_millis()).unwrap_or(NONE - 1)
    }

    /// A new sequence number for a call (or a load).
    pub(super) fn next_seq(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Call `seq` starts with `limit` to run.
    fn start(&self, seq: u64, limit: Duration) {
        let limit = u64::try_from(limit.as_millis()).unwrap_or(NONE - 1);
        self.current.store(seq, Ordering::SeqCst);
        self.deadline_ms
            .store(self.now_ms().saturating_add(limit).min(NONE - 1), Ordering::SeqCst);
    }

    fn finish(&self) {
        self.current.store(0, Ordering::SeqCst);
        self.deadline_ms.store(NONE, Ordering::SeqCst);
    }

    /// Asks the calls up to `seq` to stop: their callbacks answer `false` at once, a call not started yet is not run,
    /// and a running one is interrupted if it has not returned within the grace. A later call is not touched.
    pub(super) fn stop_upto(&self, seq: u64) {
        self.stop_ms.store(self.now_ms(), Ordering::SeqCst);
        self.stop_upto.fetch_max(seq, Ordering::SeqCst);
        self.interrupt_upto.fetch_max(seq, Ordering::SeqCst);
    }

    /// Asks the calls up to `seq` to stop, as [`Control::stop_upto`] does, but interrupts none: a script that honours
    /// its callback's `false` ends its call itself and answers it (a chat's reply and its usage).
    pub(super) fn ask_upto(&self, seq: u64) {
        self.stop_upto.fetch_max(seq, Ordering::SeqCst);
    }

    /// Closes the session for good: the running call or load is interrupted now, and every later one refused.
    pub(super) fn kill(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    pub(super) fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(super) fn dead(&self) -> bool {
        self.dead.load(Ordering::SeqCst)
    }

    fn mark_dead(&self) {
        self.dead.store(true, Ordering::SeqCst);
    }

    fn stopped_seq(&self, seq: u64) -> bool {
        seq != 0 && (seq <= self.stop_upto.load(Ordering::SeqCst) || self.stopped_set().contains(&seq))
    }

    /// Whether the running call was asked to stop.
    pub(super) fn stopped(&self) -> bool {
        self.stopped_seq(self.current.load(Ordering::SeqCst))
    }

    /// Why the script should be interrupted now, if it should.
    fn reason(&self) -> Option<&'static str> {
        if self.closed() {
            return Some("the session was closed");
        }
        let now = self.now_ms();
        if now >= self.deadline_ms.load(Ordering::SeqCst) {
            return Some("the call's deadline passed");
        }
        let grace = u64::try_from(self.grace.as_millis()).unwrap_or(0);
        let since = self.stop_ms.load(Ordering::SeqCst);
        let current = self.current.load(Ordering::SeqCst);
        let interrupting = current != 0 && current <= self.interrupt_upto.load(Ordering::SeqCst);
        (interrupting && since != NONE && now >= since.saturating_add(grace))
            .then_some("it was stopped and did not return")
    }
}

/// The runtime's host: the session's control as its interrupt.
struct SessionHost(Arc<Control>);

impl Host for SessionHost {
    fn interrupt(&mut self) -> bool {
        self.0.reason().is_some()
    }
}

/// What a session thread is told.
pub(super) enum ToWorker {
    Call {
        /// The number of its session, whose stream it is about.
        session: u64,
        seq: u64,
        request: Request,
        options: serde_json::Value,
        timeout: Duration,
        reply: Reply,
    },
    /// The caller let the session go: drop its stream, give the model a fresh state (`reset(model)` when the script
    /// has one, `load` again otherwise), then tell the engine through `Start::released`.
    Release,
    /// A session of several that share the model has ended: its stream ends.
    Left { session: u64 },
    /// Have the model free `bytes` of the GPU `device` for another's load (the script's `make_room`), then answer. A
    /// running call waits for it, between two of its steps.
    MakeRoom {
        device: String,
        bytes: u64,
        done: Sender<Result<(), String>>,
    },
    /// Have the model take back what it gave of `device` (the script's `move_back`, a part at a time, running calls' steps
    /// between them), as long as the engine lets each part go ([`Start::may_go_back`]).
    MoveBack { device: String },
}

/// The speech calls running on each GPU. A GPU runs the work of all its models in turn, so a prompt's pieces, each a
/// large part of a second, would hold up every one of a speech model's many small steps: a model that steps several
/// calls holds its prompts back meanwhile ([`batched`]).
#[derive(Default)]
pub(super) struct Speech {
    running: std::sync::Mutex<std::collections::HashMap<String, usize>>,
    ended: std::sync::Condvar,
}

impl Speech {
    fn lock(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, usize>> {
        self.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A call of `mode` on `gpu`, until the last of its guard goes; none for one that is not speech or not on a GPU.
    pub(super) fn begin(self: &Arc<Self>, mode: Mode, gpu: Option<&str>) -> Option<Rc<Speaking>> {
        let gpu = gpu.filter(|_| matches!(mode, Mode::Stt | Mode::Tts | Mode::Vad | Mode::Live))?;
        self.count(gpu, true);
        Some(Rc::new(Speaking(Arc::clone(self), gpu.to_string())))
    }

    /// A call on `gpu` runs, or it ended.
    fn count(&self, gpu: &str, runs: bool) {
        let mut running = self.lock();
        let calls = running.entry(gpu.to_string()).or_default();
        *calls = if runs { *calls + 1 } else { calls.saturating_sub(1) };
        if *calls == 0 {
            running.remove(gpu);
            self.ended.notify_all();
        }
    }

    /// Whether a speech call runs on one of `gpus`.
    pub(super) fn running(&self, gpus: &[String]) -> bool {
        let running = self.lock();
        gpus.iter().any(|gpu| running.contains_key(gpu))
    }

    /// Waits while a speech call runs on one of `gpus`, for at most `limit`.
    pub(super) fn give_way(&self, gpus: &[String], limit: Duration) {
        let until = Instant::now() + limit;
        let mut running = self.lock();
        while gpus.iter().any(|gpu| running.contains_key(gpu)) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            running = self
                .ended
                .wait_timeout(running, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }
}

/// A speech call that runs ([`Speech::begin`]).
pub(super) struct Speaking(Arc<Speech>, String);

impl Speaking {
    /// The call waits for its caller to take what it made (`true`), and nothing of it runs; or it goes on.
    pub(super) fn waits(&self, waits: bool) {
        self.0.count(&self.1, !waits);
    }
}

impl Drop for Speaking {
    fn drop(&mut self) {
        self.0.count(&self.1, false);
    }
}

/// What a session thread needs to start.
pub(super) struct Start {
    pub model: String,
    pub mode: Mode,
    pub script: PathBuf,
    /// The SHA-256 its script was confirmed with (a model added by hand): a script that differs is not run.
    pub script_sha256: Option<String>,
    pub settings: serde_json::Value,
    pub dir: PathBuf,
    pub files: Vec<String>,
    /// The catalog's SHA-256 of files, checked (memoized by file identity) before the first load.
    pub file_sha256: Vec<(String, String)>,
    /// Those of them the server found to have that hash.
    pub checked: Vec<CheckedFile>,
    /// Where `ec.ml.require` finds shared libraries.
    pub lib_roots: Vec<PathBuf>,
    pub device: crate::tensor::Device,
    pub heap_bytes: usize,
    /// The working memory its admission counted (the heap past the floor), which `load` sees as
    /// `weights.working_bytes`.
    pub working_bytes: u64,
    pub load_timeout: Duration,
    /// For a model sessions share, the calls its script steps together at once (`start` and `step`); 0 for one
    /// session's calls one at a time.
    pub batch: usize,
    pub logger: ScriptLogger,
    /// Its engine's `ml@map-weights` ([`MlEnv::map_weights`]).
    pub map_weights: bool,
    /// The engine's speech calls, this session's among them where it is one of speech on the GPU `gpu`.
    pub speech: Arc<Speech>,
    pub gpu: Option<String>,
    /// Called after a release with whether the session can serve again.
    pub released: Released,
    /// Called with what the model holds now, after a release and after it gave or took back room.
    pub holds: Holds,
    /// Asked before a part goes back to a GPU: the bytes that are to stay free there beside it, or `None` where it is to
    /// stay in RAM now (another model loads there, or the room went). The part's place is taken until [`Start::holds`].
    pub may_go_back: MayGoBack,
    /// What the other models will take of each GPU's free memory, for a model that places itself ([`MlEnv::others`]).
    pub others: Vec<(String, i64)>,
}

/// Where a session's `ec.logger` writes.
pub(super) type ScriptLogger = Arc<dyn Fn(LogLevel, &str) + Send + Sync>;

/// The engine's hook for a finished release.
pub(super) type Released = Box<dyn Fn(bool) + Send>;

/// The engine's hook for what a loaded model holds now.
pub(super) type Holds = Box<dyn Fn(Held) + Send>;

/// The engine's answer to a part that would go back to a GPU.
pub(super) type MayGoBack = Box<dyn Fn(&str) -> Option<u64> + Send>;

/// A session's runtime and the script's objects; the runtime drops last.
struct Loaded {
    context: Context,
    script: ObjectRef,
    model: Value,
    /// The open streams by their sessions: one at most where the model is not shared.
    streams: std::collections::HashMap<u64, ObjectRef>,
    /// The files its load left out ([`checked_source`]).
    left_out: Vec<String>,
    runtime: Runtime,
}

/// The session thread's body: start, report the load on `loaded` (with the sessions a shared model holds at once,
/// [`places_of`]), then serve messages until the channel closes or the session ends (a panic, a poisoned runtime, a
/// failed reset).
pub(super) fn run(
    mut start: Start,
    control: Arc<Control>,
    loaded: Sender<Result<LoadedAs, SessionError>>,
    inbox: Receiver<ToWorker>,
) {
    quickjs_oxide::engine::api::core::declare_thread_stack(STACK);
    super::pool::lower_priority();
    let model = start.model.clone();
    let mode = start.mode;
    let fail = |kind| SessionError::new(&model, mode, kind);
    control.start(control.next_seq(), start.load_timeout);
    let made = catch_unwind(AssertUnwindSafe(|| load(&start, &control)));
    control.finish();
    let mut session = match made {
        Ok(Ok(session)) if !control.closed() => {
            if start.batch > 0 {
                start.batch = places_of(&session, start.batch);
            }
            let _ = loaded.send(Ok(LoadedAs {
                places: start.batch,
                held: held_of(&session),
            }));
            session
        }
        Ok(Ok(_)) => {
            control.mark_dead();
            let closed = ErrorKind::Closed("the session was closed while loading".to_string());
            let _ = loaded.send(Err(fail(closed)));
            return;
        }
        Ok(Err(kind)) => {
            control.mark_dead();
            let _ = loaded.send(Err(fail(kind)));
            return;
        }
        Err(panic) => {
            control.mark_dead();
            let _ = loaded.send(Err(fail(ErrorKind::Panic(panic_text(&panic)))));
            return;
        }
    };
    drop(loaded);
    if start.batch > 0 {
        let mut cx = session.context.clone();
        if function(&mut cx, &session.script, "start").is_ok() && function(&mut cx, &session.script, "step").is_ok() {
            return batched::run(session, &start, &control, &inbox);
        }
    }
    while let Ok(message) = inbox.recv() {
        match message {
            // the only session's end is its release
            ToWorker::Left { .. } => {}
            ToWorker::Release => {
                session.streams.clear();
                control.start(control.next_seq(), start.load_timeout);
                let fresh = !control.closed()
                    && matches!(
                        catch_unwind(AssertUnwindSafe(|| reset(&mut session, &start, &control))),
                        Ok(Ok(()))
                    );
                control.finish();
                let _ = session.runtime.run_gc();
                if !fresh {
                    control.mark_dead();
                }
                (start.holds)(held_of(&session));
                (start.released)(fresh);
                if !fresh {
                    return;
                }
            }
            ToWorker::MakeRoom { device, bytes, done } => {
                let _ = done.send(make_room(&session, &start, &control, &device, bytes));
                if control.dead() {
                    return;
                }
            }
            ToWorker::MoveBack { device } => {
                while move_back(&session, &start, &control, &device) {}
                if control.dead() {
                    return;
                }
            }
            ToWorker::Call {
                session: from,
                seq,
                request,
                options,
                timeout,
                reply,
            } => {
                if control.closed() {
                    let closed = ErrorKind::Closed("the session was closed".to_string());
                    reply.done(Event::Done(Err(fail(closed))));
                    continue;
                }
                if control.stopped_seq(seq) {
                    let text = "it was stopped before it started".to_string();
                    reply.done(Event::Done(Err(fail(ErrorKind::Interrupted(text)))));
                    continue;
                }
                control.start(seq, timeout);
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    call(&mut session, from, &start, &control, request, &options, &reply)
                }));
                control.finish();
                match outcome {
                    Ok(result) => {
                        reply.done(Event::Done(result.map_err(fail)));
                        if control.dead() {
                            return;
                        }
                    }
                    Err(panic) => {
                        let text = panic_text(&panic);
                        control.mark_dead();
                        (start.logger)(LogLevel::Error, &format!("model '{model}' ({mode}) panicked: {text}"));
                        reply.done(Event::Done(Err(fail(ErrorKind::Panic(text)))));
                        // The runtime is poisoned: this session is over.
                        return;
                    }
                }
            }
        }
    }
}

#[path = "batched.rs"]
mod batched;

fn panic_text(panic: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = panic.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = panic.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic in native code".to_string()
    }
}

/// An engine error as a session error's kind: an interrupt as such, a thrown error with its message and stack. A
/// poisoned runtime ends the session.
fn script_error(js: &mut impl Js, control: &Control, err: RuntimeError) -> ErrorKind {
    match err {
        RuntimeError::Interrupted => ErrorKind::Interrupted(control.reason().unwrap_or("interrupted").to_string()),
        RuntimeError::Poisoned => {
            control.mark_dead();
            ErrorKind::Closed("the runtime is poisoned".to_string())
        }
        RuntimeError::OutOfMemory => ErrorKind::Script("out of memory: the session's heap cap was reached".to_string()),
        other => ErrorKind::Script(exception_text(js, other)),
    }
}

/// The SHA-256 of bytes, lower case hex.
pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The checks before anything runs: the catalog's hashes of the model's files (memoized by file identity, so a file
/// copied in by hand is checked once before its first use), and the script's confirmed hash.
///
/// A vision tower that is not the catalog's is logged and named, for the load to leave out: the model answers text
/// without it.
fn checked_source(start: &Start) -> Result<(String, Vec<String>), ErrorKind> {
    let mut left_out = Vec::new();
    for (file, expected) in &start.file_sha256 {
        let path = start.dir.join(file);
        if start
            .checked
            .iter()
            .any(|known| known.file == *file && known.holds(&path, expected))
        {
            continue;
        }
        let why = match crate::store::sha256_memo(&path) {
            Ok(actual) if actual.eq_ignore_ascii_case(expected) => continue,
            Ok(actual) => format!("{file}: SHA-256 {actual} is not the catalog's {expected}; verify the model"),
            Err(error) => error.to_string(),
        };
        if !moqui_ml_proto::types::is_tower(file) {
            return Err(ErrorKind::Load(why));
        }
        (start.logger)(
            LogLevel::Error,
            &format!("the vision tower is left out, so the model sees no images: {why}"),
        );
        left_out.push(file.clone());
    }
    let shown = start.script.display();
    let bytes = std::fs::read(&start.script).map_err(|e| ErrorKind::Load(format!("{shown}: {e}")))?;
    if let Some(expected) = &start.script_sha256 {
        let actual = sha256_hex(&bytes);
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(ErrorKind::Load(format!(
                "{shown}: the script changed since it was confirmed (SHA-256 {actual}, confirmed {expected}); \
                 confirm it again"
            )));
        }
    }
    let source = String::from_utf8(bytes).map_err(|e| ErrorKind::Load(format!("{shown}: {e}")))?;
    Ok((source, left_out))
}

fn load(start: &Start, control: &Arc<Control>) -> Result<Loaded, ErrorKind> {
    let (source, left_out) = checked_source(start)?;
    let options = RuntimeOptions {
        heap: HeapLimits {
            max_bytes: start.heap_bytes,
        },
        ..RuntimeOptions::default()
    };
    let runtime = Runtime::with_host(SessionHost(Arc::clone(control)), options);
    let mut context = runtime.context();
    let env = MlEnv {
        root: Some(start.dir.clone()),
        device: start.device.clone(),
        logger: Arc::clone(&start.logger),
        lib_roots: start.lib_roots.clone(),
        map_weights: start.map_weights,
        others: start.others.clone(),
    };
    js::install(&mut context, env).map_err(|e| ErrorKind::Load(format!("installing ec: {e}")))?;
    let filename = start.script.display().to_string();
    let value = context
        .eval_with_filename(&source, &filename)
        .map_err(|e| ErrorKind::Load(error_text(&mut context.clone(), control, e)))?;
    let Some(script) = value.as_object().cloned() else {
        return Err(ErrorKind::Load(format!(
            "{filename}: its value is a {}, not an object of functions",
            kind_of(&mut context.clone(), &value)
        )));
    };
    let model = call_load(&runtime, &context, &script, start, &left_out, control)?;
    Ok(Loaded {
        context,
        script,
        model,
        streams: std::collections::HashMap::new(),
        left_out,
        runtime,
    })
}

/// The script's `load(weights, conf)`.
fn call_load(
    runtime: &Runtime,
    context: &Context,
    script: &ObjectRef,
    start: &Start,
    left_out: &[String],
    control: &Control,
) -> Result<Value, ErrorKind> {
    let filename = start.script.display().to_string();
    let mut cx = context.clone();
    let load = function(&mut cx, script, "load").map_err(|e| ErrorKind::Load(format!("{filename}: {e}")))?;
    let weights = weights_value(&mut cx, start, left_out).map_err(ErrorKind::Load)?;
    let conf = json_to_js(&mut cx, &start.settings).map_err(ErrorKind::Load)?;
    let model = cx
        .call(&load, Value::Object(script.clone()), &[weights, conf])
        .map_err(|e| ErrorKind::Load(error_text(&mut context.clone(), control, e)))?;
    settle(runtime, &mut cx, model).map_err(|e| ErrorKind::Load(error_text(&mut context.clone(), control, e)))
}

/// The sessions a model sessions share holds at once, as its loaded model says them (its `contexts`: Qwen4's are its
/// plan's when its settings set none), else `asked`, what its settings said.
fn places_of(session: &Loaded, asked: usize) -> usize {
    let mut cx = session.context.clone();
    get(&mut cx, &session.model, "contexts")
        .ok()
        .and_then(|value| match value {
            Value::Int(n) => Some(f64::from(n)),
            Value::Float(f) => Some(f),
            _ => None,
        })
        .filter(|n| n.is_finite() && *n >= 1.0)
        .map_or(asked, |n| n as usize)
}

/// What a loaded model says of itself to the engine ([`run`]'s first answer).
pub(super) struct LoadedAs {
    /// The sessions it holds at once ([`places_of`]).
    pub places: usize,
    pub held: Held,
}

/// What a loaded model holds now, as its script's `held(model)` says it (Qwen4's); nothing from a script without one.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Held {
    /// What it keeps of its files as mapped pages; `None` keeps the engine's figure from the files' headers.
    pub mapped_bytes: Option<u64>,
    /// What it holds on each GPU, for a model that places itself.
    pub gpus: Vec<GpuHeld>,
    /// What it moved to RAM for want of room on its GPUs.
    pub aside: Option<Aside>,
    /// What its conversations kept in RAM take.
    pub parked: u64,
}

/// The script's `held(model)`: `{mapped_bytes, parked, gpus: [{device, bytes, movable, steps, back}], aside: {layers, of,
/// rate, rate_before}}`, each where it is so.
fn held_of(session: &Loaded) -> Held {
    let mut cx = session.context.clone();
    let Ok(held) = function(&mut cx, &session.script, "held") else {
        return Held::default();
    };
    let value = cx
        .call(
            &held,
            Value::Object(session.script.clone()),
            std::slice::from_ref(&session.model),
        )
        .ok()
        .and_then(|value| js_to_json(&mut cx, &value).ok())
        .unwrap_or_default();
    let bytes = |value: &serde_json::Value, key: &str| {
        let n = value.get(key)?.as_f64()?;
        (n >= 0.0).then_some(n as u64)
    };
    let gpu = |value: &serde_json::Value| {
        Some(GpuHeld {
            device: value.get("device")?.as_str()?.to_string(),
            bytes: bytes(value, "bytes")?,
            movable: bytes(value, "movable").unwrap_or(0),
            steps: bytes(value, "steps").unwrap_or(0),
            back: bytes(value, "back").unwrap_or(0),
        })
    };
    let aside = value.get("aside").and_then(|aside| {
        Some(Aside {
            layers: bytes(aside, "layers").filter(|&n| n > 0)? as usize,
            of: bytes(aside, "of").unwrap_or(0) as usize,
            rate: bytes(aside, "rate"),
            rate_before: bytes(aside, "rate_before"),
            model: None,
        })
    });
    Held {
        mapped_bytes: bytes(&value, "mapped_bytes"),
        parked: bytes(&value, "parked").unwrap_or(0),
        gpus: value
            .get("gpus")
            .and_then(serde_json::Value::as_array)
            .map(|gpus| gpus.iter().filter_map(gpu).collect())
            .unwrap_or_default(),
        aside,
    }
}

/// The script's `name(model, device, bytes)`, its value as JSON; then the engine is told what the model holds.
fn about_room(
    session: &Loaded,
    start: &Start,
    control: &Control,
    name: &str,
    device: &str,
    bytes: u64,
) -> Result<serde_json::Value, String> {
    let mut cx = session.context.clone();
    let callable = function(&mut cx, &session.script, name)?;
    control.start(control.next_seq(), start.load_timeout);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let device = string(&mut cx, device)?;
        let args = [session.model.clone(), device, Value::from(bytes as f64)];
        let value = cx
            .call(&callable, Value::Object(session.script.clone()), &args)
            .map_err(|e| error_text(&mut cx, control, e))?;
        js_to_json(&mut cx, &value)
    }));
    control.finish();
    let value = outcome.unwrap_or_else(|panic| {
        control.mark_dead();
        Err(panic_text(&panic))
    });
    if !control.dead() {
        (start.holds)(held_of(session));
    }
    value
}

/// [`ToWorker::MakeRoom`], its failure logged too.
fn make_room(session: &Loaded, start: &Start, control: &Control, device: &str, bytes: u64) -> Result<(), String> {
    match about_room(session, start, control, "make_room", device, bytes) {
        Ok(_) => Ok(()),
        Err(error) => {
            let text = format!("'{}' made no room on {device} for another model: {error}", start.model);
            (start.logger)(LogLevel::Warn, &text);
            Err(error)
        }
    }
}

/// A part of [`ToWorker::MoveBack`]; whether something moved, so more may.
fn move_back(session: &Loaded, start: &Start, control: &Control, device: &str) -> bool {
    let Some(keep) = (start.may_go_back)(device) else {
        return false;
    };
    match about_room(session, start, control, "move_back", device, keep) {
        Ok(moved) => moved == serde_json::Value::Bool(true),
        Err(error) => {
            let text = format!("'{}' did not go back to {device}: {error}", start.model);
            (start.logger)(LogLevel::Warn, &text);
            false
        }
    }
}

/// A fresh model state for the next caller: `reset(model)` when the script has it, else `load` again (cheap by the
/// contract: the weights are the process's already).
fn reset(session: &mut Loaded, start: &Start, control: &Control) -> Result<(), ErrorKind> {
    let mut cx = session.context.clone();
    if let Ok(reset) = function(&mut cx, &session.script, "reset") {
        let value = cx
            .call(
                &reset,
                Value::Object(session.script.clone()),
                std::slice::from_ref(&session.model),
            )
            .and_then(|v| settle(&session.runtime, &mut cx, v))
            .map_err(|e| script_error(&mut cx, control, e))?;
        // A reset may give the model back, or a new one; anything else keeps the one it reset.
        if value.as_object().is_some() {
            session.model = value;
        }
        return Ok(());
    }
    session.model = call_load(
        &session.runtime,
        &session.context,
        &session.script,
        start,
        &session.left_out,
        control,
    )?;
    Ok(())
}

fn error_text(js: &mut impl Js, control: &Control, err: RuntimeError) -> String {
    match script_error(js, control, err) {
        ErrorKind::Script(text) | ErrorKind::Interrupted(text) | ErrorKind::Closed(text) => text,
        other => format!("{other:?}"),
    }
}

/// `{dir, files: {"<relative path>": "<absolute path>"}, working_bytes}`: the model's directory and its files by the
/// catalog's names, which `ec.ml.load` and `ec.ml.tokenizer` open (only inside `dir`), and the working memory its
/// admission counted (what a chat script keeps its conversations' caches within).
fn weights_value(js: &mut impl Js, start: &Start, left_out: &[String]) -> Result<Value, String> {
    let mut files = serde_json::Map::new();
    for file in start.files.iter().filter(|file| !left_out.contains(file)) {
        files.insert(
            file.clone(),
            serde_json::Value::String(start.dir.join(file).display().to_string()),
        );
    }
    let value = serde_json::json!({
        "dir": start.dir.display().to_string(),
        "files": files,
        "working_bytes": start.working_bytes,
    });
    json_to_js(js, &value)
}

/// A function of the script object.
fn function(js: &mut impl Js, object: &ObjectRef, name: &str) -> Result<CallableRef, String> {
    let value = get(js, &Value::Object(object.clone()), name)?;
    value
        .as_object()
        .and_then(|o| js.as_callable(o).ok().flatten())
        .ok_or_else(|| format!("the script has no function '{name}'"))
}

/// A promise's value once the jobs ran (a contract function written `async`); any other value as it is.
fn settle(runtime: &Runtime, js: &mut impl Js, value: Value) -> Result<Value, RuntimeError> {
    let Some(object) = value.as_object().cloned() else {
        return Ok(value);
    };
    if js.promise_snapshot(&object)?.is_none() {
        return Ok(value);
    }
    runtime.run_jobs()?;
    let snapshot = js
        .promise_snapshot(&object)?
        .ok_or(RuntimeError::Invariant("a promise stopped being one"))?;
    match snapshot.state() {
        PromiseState::Fulfilled => Ok(snapshot.result().clone()),
        PromiseState::Rejected => Err(RuntimeError::Exception(snapshot.result().clone())),
        PromiseState::Pending => Err(RuntimeError::Exception(js.new_native_error(
            quickjs_oxide::engine::api::core::NativeErrorKind::Type,
            "the promise did not settle",
        )?)),
    }
}

/// The session's open options under a call's own: a shallow merge into an object.
fn merged(options: &serde_json::Value, own: serde_json::Value) -> serde_json::Value {
    let mut out = match options {
        serde_json::Value::Object(map) => map.clone(),
        _ => serde_json::Map::new(),
    };
    if let serde_json::Value::Object(own) = own {
        for (name, value) in own {
            if !value.is_null() {
                out.insert(name, value);
            }
        }
    }
    serde_json::Value::Object(out)
}

fn pcm_to_js(js: &mut impl Js, pcm: &Pcm) -> Result<Value, String> {
    match pcm {
        Pcm::F32(samples) => f32s_to_js(js, samples),
        Pcm::I16(samples) => i16s_to_js(js, samples),
    }
}

/// One contract call.
fn call(
    session: &mut Loaded,
    from: u64,
    start: &Start,
    control: &Arc<Control>,
    request: Request,
    options: &serde_json::Value,
    reply: &Reply,
) -> Result<Response, ErrorKind> {
    if !request.is_for(start.mode, &start.settings) {
        return Err(ErrorKind::Contract(format!(
            "'{}' is not a request of a {} model",
            request.function(),
            start.mode
        )));
    }
    if let Request::GenerateImage {
        options: own, images, ..
    } = &request
    {
        let asked = merged(options, own.clone());
        moqui_ml_proto::image::check_making(&start.settings, &asked, images.len()).map_err(ErrorKind::Script)?;
    }
    if let Request::GenerateVideo { options: own, .. } = &request {
        let asked = merged(options, own.clone());
        moqui_ml_proto::image::check_video(&start.settings, &asked).map_err(ErrorKind::Script)?;
    }
    let mut cx = session.context.clone();
    let contract = |text: String| ErrorKind::Contract(text);
    let model = session.model.clone();
    let script = session.script.clone();
    // The call itself: the function, `this`, and its arguments made here; the result read below.
    let (callable, this, args): (CallableRef, Value, Vec<Value>) = match &request {
        Request::Push { .. } | Request::Hear { .. } | Request::See { .. } | Request::Finish => {
            let Some(stream) = session.streams.get(&from).cloned() else {
                return Err(contract(format!(
                    "'{}' with no stream open: send OpenStream first",
                    request.function()
                )));
            };
            let callable = function(&mut cx, &stream, request.function()).map_err(contract)?;
            let args = match &request {
                Request::Push { pcm } => vec![pcm_to_js(&mut cx, pcm).map_err(contract)?],
                Request::Hear { pcm, notes } => vec![
                    pcm_to_js(&mut cx, pcm).map_err(contract)?,
                    json_to_js(&mut cx, notes).map_err(contract)?,
                ],
                Request::See { picture } => vec![bytes_to_js(&mut cx, picture).map_err(contract)?],
                _ => Vec::new(),
            };
            (callable, Value::Object(stream), args)
        }
        _ => {
            let callable = function(&mut cx, &script, request.function()).map_err(contract)?;
            let args = arguments(&mut cx, &script, &request, options, model, None).map_err(contract)?;
            (callable, Value::Object(script), args)
        }
    };
    let frames = Rc::new(Cell::new(0usize));
    let stopped = Rc::new(Cell::new(false));
    // until this returns, less the time it waits for a caller slow to take its frames
    let speaking = start.speech.begin(start.mode, start.gpu.as_deref());
    // The callback's way to the caller, taken away when the call returns: a callback the script kept is inert.
    let channel = Rc::new(RefCell::new(Some(reply.clone())));
    let mut args = args;
    if matches!(
        request,
        Request::Speak { .. }
            | Request::Generate { .. }
            | Request::GenerateImage { .. }
            | Request::GenerateVideo { .. }
    ) {
        let beside = Beside {
            // the speech call itself holds it: a script may keep the callback
            speaking: speaking.as_ref().map(Rc::downgrade),
            gives_way: start
                .gpu
                .clone()
                .filter(|_| matches!(request, Request::GenerateImage { .. } | Request::GenerateVideo { .. }))
                .map(|gpu| (Arc::clone(&start.speech), [gpu])),
        };
        let callback =
            stream_callback(&mut cx, &request, &channel, control, &frames, &stopped, beside).map_err(contract)?;
        args.push(callback);
    }
    let result = cx
        .call(&callable, this, &args)
        .and_then(|value| settle(&session.runtime, &mut cx, value));
    channel.borrow_mut().take();
    let result = result.map_err(|e| script_error(&mut cx, control, e))?;
    let name = request.function();
    let shape = |text: String| ErrorKind::Contract(format!("'{name}' returned {text}"));
    Ok(match request {
        Request::Embed { texts, .. } => {
            let items = js_array(&mut cx, &result).map_err(shape)?;
            if items.len() != texts.len() {
                return Err(shape(format!("{} vectors for {} texts", items.len(), texts.len())));
            }
            let mut vectors = Vec::with_capacity(items.len());
            for item in &items {
                vectors.push(js_f32s(&mut cx, item, Scale::Numeric).map_err(shape)?);
            }
            Response::Embeddings(vectors)
        }
        Request::Classify { labels, .. } => {
            let json = js_to_json(&mut cx, &result).map_err(shape)?;
            Response::Classification(classification(json, &labels).map_err(shape)?)
        }
        Request::Labels => {
            let json = js_to_json(&mut cx, &result).map_err(shape)?;
            let labels = json
                .as_array()
                .map(|items| items.iter().filter_map(|i| i.as_str().map(str::to_string)).collect())
                .ok_or_else(|| shape("no array of labels".to_string()))?;
            Response::Labels(labels)
        }
        Request::Hear { .. } | Request::See { .. } => heard(&mut cx, &result).map_err(shape)?,
        Request::Finish if matches!(start.mode, Mode::Live | Mode::Chat) => {
            session.streams.remove(&from);
            heard(&mut cx, &result).map_err(shape)?
        }
        Request::Transcribe { .. } | Request::Finish => {
            if matches!(request, Request::Finish) {
                session.streams.remove(&from);
            }
            Response::Transcript(transcript(&mut cx, &result).map_err(shape)?)
        }
        Request::OpenStream { .. } => {
            let stream = result
                .as_object()
                .cloned()
                .ok_or_else(|| shape("no stream object".to_string()))?;
            let takes = if matches!(start.mode, Mode::Live | Mode::Chat) {
                "hear"
            } else {
                "push"
            };
            function(&mut cx, &stream, takes).map_err(shape)?;
            session.streams.insert(from, stream);
            Response::StreamOpened
        }
        Request::Push { .. } if start.mode == Mode::Vad => {
            let json = js_to_json(&mut cx, &result).map_err(shape)?;
            let events: Vec<SpeechEvent> =
                serde_json::from_value(if json.is_null() { serde_json::json!([]) } else { json })
                    .map_err(|e| shape(format!("no list of speech spans: {e}")))?;
            Response::Speech(events)
        }
        Request::Push { .. } => Response::Transcript(transcript(&mut cx, &result).map_err(shape)?),
        Request::Voices => {
            let json = js_to_json(&mut cx, &result).map_err(shape)?;
            let voices = json
                .as_array()
                .cloned()
                .ok_or_else(|| shape("no array of voices".to_string()))?;
            Response::Voices(voices)
        }
        Request::Speak { .. } => Response::Spoken {
            frames: frames.get(),
            stopped: stopped.get(),
        },
        Request::Info => Response::Info(js_to_json(&mut cx, &result).map_err(shape)?),
        Request::Generate { .. } => Response::Generated {
            tokens: frames.get(),
            stopped: stopped.get(),
            result: js_to_json(&mut cx, &result).map_err(shape)?,
        },
        Request::GenerateVideo { .. } => {
            let result = js_to_json(&mut cx, &result).map_err(shape)?;
            Response::Video {
                // a script that says `stopped: false` had its last frame out before the stop came
                stopped: result
                    .get("stopped")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(stopped.get()),
                result,
            }
        }
        Request::GenerateImage { .. } => {
            let (pixels, width, height, result) = js_image(&mut cx, &result).map_err(shape)?;
            if pixels.is_empty() && !stopped.get() {
                return Err(shape("no pixels".to_string()));
            }
            Response::Image {
                stopped: pixels.is_empty(),
                pixels,
                width,
                height,
                result,
            }
        }
    })
}

/// What a live stream gave: its sound apart, which is far too much for the JSON.
fn heard(cx: &mut Context, result: &Value) -> Result<Response, String> {
    let mut said = serde_json::Map::new();
    let mut pcm = Vec::new();
    if result.as_object().is_some() {
        for name in ["events", "slots", "used"] {
            let value = get(cx, result, name)?;
            if !matches!(value, Value::Undefined | Value::Null) {
                said.insert(name.to_string(), js_to_json(cx, &value)?);
            }
        }
        let sound = get(cx, result, "pcm")?;
        if sound.as_object().is_some() {
            pcm = js_f32s(cx, &sound, Scale::Pcm)?;
        }
    }
    Ok(Response::Heard {
        said: serde_json::Value::Object(said),
        pcm,
    })
}

/// The arguments after which a contract function is called on the script object (the stream callback is added by
/// the caller).
fn arguments(
    cx: &mut Context,
    script: &ObjectRef,
    request: &Request,
    options: &serde_json::Value,
    model: Value,
    time: Option<Duration>,
) -> Result<Vec<Value>, String> {
    let opts = |cx: &mut Context, own: serde_json::Value| json_to_js(cx, &merged(options, own));
    Ok(match request {
        Request::Embed { texts, kind } => vec![
            model,
            texts_to_js(cx, texts)?,
            opts(cx, serde_json::json!({"kind": kind.name()}))?,
        ],
        Request::Classify { text, labels, schema } => vec![
            model,
            string(cx, text)?,
            opts(
                cx,
                serde_json::json!({"labels": labels, "schema": schema.clone().unwrap_or(serde_json::Value::Null)}),
            )?,
        ],
        Request::Transcribe {
            pcm,
            language,
            timestamps,
        } => vec![
            model,
            pcm_to_js(cx, pcm)?,
            opts(cx, serde_json::json!({"language": language, "timestamps": timestamps}))?,
        ],
        Request::OpenStream { options: own } => vec![model, opts(cx, own.clone())?],
        Request::Speak { text, voice, rate } => vec![
            model,
            string(cx, text)?,
            opts(cx, serde_json::json!({"voice": voice, "rate": rate}))?,
        ],
        Request::Generate {
            messages,
            options: own,
            images,
        } => {
            // checked here for every caller: the helper's API, the protocol and this process
            moqui_ml_proto::image::check(images.iter().map(Vec::len))?;
            moqui_ml_proto::image::check_parts(messages, images.len())?;
            // a template would leave out a part it does not know, and the model answer as if it had heard it
            if moqui_ml_proto::image::has_sound(messages) {
                let hears = get(cx, &Value::Object(script.clone()), "hears")?;
                if !matches!(hears, Value::Bool(true)) {
                    let refused = moqui_ml_proto::types::REQUEST_REFUSED;
                    return Err(format!("{refused}this model takes no sound and no video"));
                }
            }
            let mut own = merged(options, own.clone());
            if let Some(own) = own.as_object_mut() {
                // the images are the request's files alone, never what its options say, and the time it has the worker's
                own.remove("images");
                own.remove("time_ms");
                if let Some(time) = time {
                    own.insert("time_ms".to_string(), serde_json::json!(time.as_millis() as u64));
                }
            }
            let options = json_to_js(cx, &own)?;
            if !images.is_empty() {
                set_files(cx, &options, "images", images)?;
            }
            vec![model, json_to_js(cx, messages)?, options]
        }
        Request::GenerateImage {
            prompt,
            options: own,
            images,
        } => {
            moqui_ml_proto::image::check(images.iter().map(Vec::len))?;
            let options = json_to_js(cx, &without_tensors(merged(options, own.clone())))?;
            if !images.is_empty() {
                set_files(cx, &options, "images", images)?;
            }
            vec![model, string(cx, prompt)?, options]
        }
        Request::GenerateVideo { prompt, options: own } => {
            let options = json_to_js(cx, &without_tensors(merged(options, own.clone())))?;
            vec![model, string(cx, prompt)?, options]
        }
        Request::Labels | Request::Voices | Request::Info => vec![model],
        Request::Push { .. } | Request::Hear { .. } | Request::See { .. } | Request::Finish => Vec::new(),
    })
}

/// `options` without the ones a script takes from a test that requires it: no request gives tensors, and the images of one
/// are its files.
fn without_tensors(mut options: serde_json::Value) -> serde_json::Value {
    if let Some(options) = options.as_object_mut() {
        options.retain(|name, _| !["noise", "noises", "text", "on_tensor", "images"].contains(&name.as_str()));
    }
    options
}

/// The longest an image or a video waits at a step for the speech on its GPU to end: it goes on, more slowly, beside a
/// long one.
const IMAGE_GIVES_WAY: Duration = Duration::from_secs(5);

/// How a streaming call stands to the speech calls on its GPU.
struct Beside {
    /// The speech call it is.
    speaking: Option<std::rc::Weak<Speaking>>,
    /// An image's or a video's: the GPU whose speech goes before its next step, each a large part of a second.
    gives_way: Option<(Arc<Speech>, [String; 1])>,
}

/// `onFrame(pcm24k, timings)`, `onToken(token)`, `onStep(step)` or `onPart(part)`: each call sends a chunk on the
/// request's channel and answers
/// `false` (stop the loop) once the caller asked to stop or went away, or its call has returned. `onToken()` with no
/// token sends nothing and answers the same (a script asking whether to go on, as one in a long prompt does).
fn stream_callback(
    cx: &mut Context,
    request: &Request,
    channel: &Rc<RefCell<Option<Reply>>>,
    control: &Arc<Control>,
    count: &Rc<Cell<usize>>,
    stopped: &Rc<Cell<bool>>,
    beside: Beside,
) -> Result<Value, String> {
    let speak = matches!(request, Request::Speak { .. });
    let image = matches!(request, Request::GenerateImage { .. });
    let video = matches!(request, Request::GenerateVideo { .. });
    let channel = Rc::clone(channel);
    let count = Rc::clone(count);
    let stopped = Rc::clone(stopped);
    let control = Arc::clone(control);
    let name = match request {
        Request::Speak { .. } => "onFrame",
        Request::GenerateImage { .. } => "onStep",
        Request::GenerateVideo { .. } => "onPart",
        _ => "onToken",
    };
    let callback = cx
        .new_function(
            FunctionOptions::new(name).length(if speak { 2 } else { 1 }),
            move |scope: &mut Scope<'_>| {
                if channel.borrow().is_none() {
                    return Ok(Value::Bool(false));
                }
                if stopped.get() || control.stopped() {
                    stopped.set(true);
                    return Ok(Value::Bool(false));
                }
                let wrong = |scope: &mut Scope<'_>, e: String| type_error(scope, &format!("{name}: {e}"));
                let chunk = if speak {
                    let (pcm, timings) = (scope.arg(0), scope.arg(1));
                    let pcm = js_f32s(scope, &pcm, Scale::Pcm).map_err(|e| wrong(scope, e))?;
                    let timings = js_to_json(scope, &timings).map_err(|e| wrong(scope, e))?;
                    Chunk::Frame { pcm, timings }
                } else {
                    let part = scope.arg(0);
                    if matches!(part, Value::Undefined) {
                        return Ok(Value::Bool(true));
                    }
                    let frames = if video { js_frames(scope, &part) } else { Ok(None) };
                    match frames.map_err(|e| wrong(scope, e))? {
                        Some((pixels, [frames, width, height])) => Chunk::Pictures {
                            pixels,
                            frames,
                            width,
                            height,
                        },
                        None => {
                            let part = js_to_json(scope, &part).map_err(|e| wrong(scope, e))?;
                            if image || video {
                                Chunk::Step { step: part }
                            } else {
                                Chunk::Token { token: part }
                            }
                        }
                    }
                };
                count.set(count.get() + 1);
                // past the chunks the caller has not taken, the script waits here (reply.rs), and a stop, a close or
                // the deadline still ends the wait
                let reply = channel.borrow().clone();
                let sent = reply.map_or(Sent::Gone, |reply| {
                    let waits = |waits| {
                        if let Some(speaking) = beside.speaking.as_ref().and_then(std::rc::Weak::upgrade) {
                            speaking.waits(waits);
                        }
                    };
                    reply.chunk(chunk, || control.stopped() || control.reason().is_some(), waits)
                });
                // a deadline or a close that ended the wait interrupts the script as it goes on
                if sent == Sent::Gone || control.stopped() {
                    stopped.set(true);
                    return Ok(Value::Bool(false));
                }
                if let Some((speech, gpu)) = &beside.gives_way {
                    let until = Instant::now() + IMAGE_GIVES_WAY;
                    let ends = || control.stopped() || control.reason().is_some() || Instant::now() >= until;
                    while speech.running(gpu) && !ends() {
                        speech.give_way(gpu, Duration::from_millis(50));
                    }
                    if control.stopped() {
                        stopped.set(true);
                        return Ok(Value::Bool(false));
                    }
                }
                Ok(Value::Bool(true))
            },
        )
        .map_err(|e| e.to_string())?;
    Ok(Value::Object(callback.into_object()))
}

/// `{label, scores}`: scores as an object by label, an array aligned with the labels, or an array of
/// `{label, score}`.
fn classification(json: serde_json::Value, labels: &[String]) -> Result<Classification, String> {
    let label = json.get("label").cloned().ok_or("no label")?;
    let mut scores = std::collections::BTreeMap::new();
    match json.get("scores") {
        None | Some(serde_json::Value::Null) => {}
        Some(serde_json::Value::Object(map)) => {
            for (name, score) in map {
                scores.insert(name.clone(), score.as_f64().ok_or("a score that is not a number")?);
            }
        }
        Some(serde_json::Value::Array(items)) => {
            for (index, item) in items.iter().enumerate() {
                let (name, score) = match item {
                    serde_json::Value::Number(n) => (
                        labels.get(index).cloned().ok_or("more scores than labels")?,
                        n.as_f64().unwrap_or(f64::NAN),
                    ),
                    other => (
                        other
                            .get("label")
                            .map(|l| l.as_str().map_or_else(|| l.to_string(), str::to_string))
                            .ok_or("a score with no label")?,
                        other
                            .get("score")
                            .and_then(serde_json::Value::as_f64)
                            .ok_or("a score that is not a number")?,
                    ),
                };
                scores.insert(name, score);
            }
        }
        Some(_) => return Err("scores that are neither an object nor an array".to_string()),
    }
    Ok(Classification { label, scores })
}

/// A transcript object, or a bare string as its text.
fn transcript(js: &mut impl Js, value: &Value) -> Result<Transcript, String> {
    let json = js_to_json(js, value)?;
    match json {
        serde_json::Value::String(text) => Ok(Transcript {
            text: Some(text),
            ..Transcript::default()
        }),
        serde_json::Value::Null => Ok(Transcript::default()),
        other => serde_json::from_value(other).map_err(|e| format!("not a transcript: {e}")),
    }
}
