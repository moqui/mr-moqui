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

//! The built-in engine in a helper process (plans/archive/ML-Helper.md §2.1, H1, H-4; docs/interfaces/Ml-Helper.md):
//! [`RemoteEngine`] has the surface [`super::engine::BuiltIn`] used of moqui-ml's engine (open a session within its
//! bounds, a session's calls streamed and stopped, a model's fit, what is loaded and waiting, unload, shut down), and
//! runs the engine in `moqui-ml-helper`, over moqui-ml-proto's frames, supervised as the media helper is
//! (moqui-helper's [`Supervisor`]). The server links no candle or Burn.
//!
//! - **Which helper** (`ml@helper`, [`choose`]): `auto` takes the CUDA helper (`moqui-ml-helper-cuda`; with
//!   `ml@engine` `candle` or `burn` only one of that engine) when it is installed (beside the server's binary, else on
//!   the `PATH`) and its hello reports a working CUDA GPU, else `moqui-ml-helper`, the default helper (Metal on macOS,
//!   candle's Vulkan where it was built with `glslc`); a name is looked for in the same places, a path used as it is. The choice is made once for the engine (a conf change makes
//!   another engine), on a thread of its own, so its probes (a GPU driver starting) hold up nothing but the opens that
//!   wait for it, each no longer than its own wait.
//! - **Started at need.** The helper starts at the first open (not at boot), and its hello is agreed (a helper of
//!   another protocol version is refused with [`moqui_ml_proto::message::refusal`], said in the log, and not used),
//!   then configured: the engine's settings, the directories it may reach (its sandbox) and the spill directory.
//!   What it may read is fixed at its configure (Landlock only tightens), so a change of the catalog models' own files
//!   locations ([`RemoteEngine::set_files_locations`]) stops the helper that runs, said in the log, and the next open
//!   starts one configured with them.
//!   `ml@helper-idle-exit-minutes` after the last session is let go and the last call answered it is stopped, giving
//!   its memory back, and started again at the next need; a status, a fit or an unload asked meanwhile holds the stop
//!   off while it waits but does not start the idle time again. A program that is not found is not started again by
//!   itself: each open answers why at once, and looks again at most once every [`MISSING_RECHECK`].
//! - **Supervised** ([`link`]): its standard error is the log (the last lines said with an error when it ends); a
//!   status is asked every [`HEARTBEAT`] and a helper that leaves [`HEARTBEATS_MISSED`] in a row unanswered is taken
//!   as hung, killed and started again; one that ends is started again with backoff. Its end fails every call in
//!   flight (closed, with its last log lines) and every session it held: a session's next call answers closed, and
//!   the next open opens one in the new helper.
//! - **Calls** never block on the helper: a message is queued for the supervisor's writer, the answer comes on the
//!   call's own channel; an open's `give_up` and a session's stop are a cancel of the call.

mod choose;
mod link;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use moqui_helper::process::{Backoff, CommandSpawn, Spawn, Supervisor};
use moqui_lib::sync::lock;
use moqui_ml_meta::catalog::{extension, FileLoad};
use moqui_ml_meta::device::BuiltWith;
use moqui_ml_meta::hardware::{self, Gpu, GpuVendor, Hardware};
use moqui_ml_meta::store::need::{device_class, need_of_files_on, HeldOn, LoadOn, Need};
use moqui_ml_proto::message::{runs_per_device, Body, Configure, DeviceInfo, Envelope, Hello, Status};
use moqui_ml_proto::types::{
    burn_gpu_note, runs_gpu, session_engine, Chunk, DeviceKind, EngineConfig, ErrorKind, Fit, FitReport, LoadedModel,
    Mode, ModelSpec, Request, Response, SessionError, TensorEngine,
};
use serde_json::Value as Json;

pub use choose::{built_helper, choose, installed, probe, Chosen, CPU_HELPER, CUDA_HELPER};
use link::{NotReady, Reply, Unready, Wire};

/// How long a helper has to say hello (a GPU's driver starting, its probe's kernels compiled).
pub const HELLO_WAIT: Duration = Duration::from_secs(60);
/// The longest an open waits for the helper to start.
const START_WAIT: Duration = Duration::from_secs(90);
/// How often a running helper is asked its status.
pub const HEARTBEAT: Duration = Duration::from_secs(10);
/// The statuses in a row a helper may leave unanswered before it is taken as hung.
pub const HEARTBEATS_MISSED: u32 = 3;
/// How long a status, a fit or an unload waits for its answer before the server says what it knows without it.
const ASK_WAIT: Duration = Duration::from_secs(5);
/// How old a status may be and still answer what is loaded.
const STATUS_FRESH: Duration = Duration::from_millis(500);
/// How often a waiting open asks its `give_up`.
const GIVE_UP_POLL: Duration = Duration::from_millis(25);
/// What a call waits past its own deadline for the helper's answer (its interrupt, its stop's grace) before it is
/// answered without it.
const ANSWER_SLACK: Duration = Duration::from_secs(30);
/// How seldom the helper is started again for a files location it was not given as it started (left out then, passing
/// its check now): a restart ends every session it holds.
const TAKE_BACK_EVERY: Duration = Duration::from_secs(60);
/// How long a helper program that was not found is answered as missing before an open looks for it again.
pub const MISSING_RECHECK: Duration = Duration::from_secs(60);

/// The helper's side of the settings: which program, when it exits idle, and what it may reach.
#[derive(Clone, Debug)]
pub struct HelperConf {
    /// `ml@helper`: `auto`, or a program's name or path.
    pub helper: String,
    /// `ml@helper-idle-exit-minutes` as a time; `None` (0) never.
    pub idle_exit: Option<Duration>,
    /// The components' `ml/` directories (`ec.ml.require`'s), which the helper reads.
    pub lib_roots: Vec<PathBuf>,
    /// The directories of the catalog's model scripts, which the helper reads.
    pub script_roots: Vec<PathBuf>,
    /// The directory samples past a frame's payload limit cross through (the runtime's `tmp/ml-helper`).
    pub spill: PathBuf,
    /// The catalog models' own files locations, resolved, which the helper reads ([`RemoteEngine::set_files_locations`]
    /// changes them).
    pub files_locations: Vec<PathBuf>,
    /// The runtime directory, which a files location is checked to be out of again as a helper starts.
    pub runtime: PathBuf,
}

/// The bounds of one open: how long it may wait in the helper's queue, when it gives up, the conversation it is for
/// (`moqui_ml::session::OpenBounds`, whose `give_up` is a cancel of the open's call here).
#[derive(Clone, Copy, Default)]
pub struct OpenBounds<'a> {
    pub wait: Option<Duration>,
    pub give_up: Option<&'a (dyn Fn() -> bool + Sync)>,
    pub affinity: Option<&'a str>,
}

/// What came back on a call: a chunk, then its answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Chunk(Chunk),
    Done(Result<Response, SessionError>),
}

/// The engine in its helper process, as the server holds it.
#[derive(Clone)]
pub struct RemoteEngine {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for RemoteEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteEngine")
            .field("helper", &self.inner.conf.helper)
            .finish_non_exhaustive()
    }
}

/// Chooses the program for `ml@helper`'s value and `ml@engine` ([`choose`]; a test's).
type Chooser = Arc<dyn Fn(&str, EngineChoice) -> Chosen + Send + Sync>;

struct Inner {
    config: EngineConfig,
    conf: HelperConf,
    /// A test's helper, in place of the program `ml@helper` names.
    spawn: Option<Arc<dyn Spawn>>,
    chooser: Chooser,
    /// The program, chosen once (its hello, when it was probed), on a thread of its own.
    choice: Mutex<Choice>,
    chose: Condvar,
    /// The helper while it runs.
    run: Mutex<Option<Run>>,
    /// The sessions open and the calls in flight: none, for `idle_exit`, and the helper is stopped.
    busy: AtomicUsize,
    /// The asks in flight (a status, a fit, an unload): they hold the idle stop off, but do not start its time again.
    asking: AtomicUsize,
    /// When `busy` last fell to none.
    idle_since: Mutex<Instant>,
    stopping: AtomicBool,
    /// The program was not found: why, and when, until an open looks for it again ([`MISSING_RECHECK`]).
    missing: Mutex<Option<(String, Instant)>>,
    /// How long a helper has for its hello, and again for its ready status ([`HELLO_WAIT`]; a test's shorter).
    hello_wait: Duration,
    /// The catalog models' own files locations the next helper is configured with.
    files_locations: Mutex<Vec<PathBuf>>,
    /// When the helper was last started again for each files location it had not been given ([`TAKE_BACK_EVERY`]).
    taken_back: Mutex<std::collections::HashMap<PathBuf, Instant>>,
}

/// Where the choice of the program is.
enum Choice {
    NotYet,
    Choosing,
    Chosen(Chosen),
}

/// A helper under its supervisor.
struct Run {
    supervisor: Supervisor,
    wire: Arc<Wire>,
}

/// Holds the engine busy while it lives (a session, a call); the last one let go starts the idle time.
struct Busy(Arc<Inner>);

impl Busy {
    fn new(inner: &Arc<Inner>) -> Busy {
        inner.busy.fetch_add(1, Ordering::SeqCst);
        Busy(Arc::clone(inner))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        if self.0.busy.fetch_sub(1, Ordering::SeqCst) == 1 {
            *lock(&self.0.idle_since) = Instant::now();
        }
    }
}

/// Holds the idle stop off while an ask waits for its answer, leaving the idle time as it is: a page that asks the
/// status every few seconds does not keep an idle helper.
struct Asking(Arc<Inner>);

impl Asking {
    fn new(inner: &Arc<Inner>) -> Asking {
        inner.asking.fetch_add(1, Ordering::SeqCst);
        Asking(Arc::clone(inner))
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        self.0.asking.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Inner {
    /// Whether a session, a call or an ask holds the helper.
    fn held(&self) -> bool {
        self.busy.load(Ordering::SeqCst) > 0 || self.asking.load(Ordering::SeqCst) > 0
    }
}

impl RemoteEngine {
    /// The engine of `config`, in the helper `conf` names, started at the first open.
    pub fn new(config: EngineConfig, conf: HelperConf) -> RemoteEngine {
        RemoteEngine::start(config, conf, None, Arc::new(choose), HELLO_WAIT)
    }

    /// The engine in the helper `spawn` starts (a test's, or a program found by the caller).
    pub fn with_spawn(config: EngineConfig, conf: HelperConf, spawn: Arc<dyn Spawn>) -> RemoteEngine {
        RemoteEngine::start(config, conf, Some(spawn), Arc::new(choose), HELLO_WAIT)
    }

    /// [`RemoteEngine::with_spawn`] waiting `hello_wait` for the helper's hello and its ready status (a test's).
    #[cfg(test)]
    fn with_spawn_waiting(
        config: EngineConfig,
        conf: HelperConf,
        spawn: Arc<dyn Spawn>,
        hello_wait: Duration,
    ) -> RemoteEngine {
        RemoteEngine::start(config, conf, Some(spawn), Arc::new(choose), hello_wait)
    }

    fn start(
        config: EngineConfig,
        conf: HelperConf,
        spawn: Option<Arc<dyn Spawn>>,
        chooser: Chooser,
        hello_wait: Duration,
    ) -> RemoteEngine {
        let idle_exit = conf.idle_exit;
        let files_locations = Mutex::new(conf.files_locations.clone());
        let inner = Arc::new(Inner {
            config,
            conf,
            files_locations,
            taken_back: Mutex::new(std::collections::HashMap::new()),
            spawn,
            chooser,
            choice: Mutex::new(Choice::NotYet),
            chose: Condvar::new(),
            run: Mutex::new(None),
            busy: AtomicUsize::new(0),
            asking: AtomicUsize::new(0),
            idle_since: Mutex::new(Instant::now()),
            stopping: AtomicBool::new(false),
            missing: Mutex::new(None),
            hello_wait,
        });
        if let Some(idle) = idle_exit {
            idle_in_background(&inner, idle);
        }
        RemoteEngine { inner }
    }

    pub fn config(&self) -> &EngineConfig {
        &self.inner.config
    }

    /// How the helper that runs (or the one chosen) is of another build than this server, its version or source
    /// revision, as the log warns once: none when they agree or there was no hello yet.
    pub fn build_difference(&self) -> Option<String> {
        self.hello().and_then(|hello| {
            link::build_difference(&hello, link::SERVER_VERSION, moqui_core::build_info::GIT_REVISION)
        })
    }

    /// The hello of the helper that runs, or of the one chosen, once there was one.
    pub fn hello(&self) -> Option<Hello> {
        if let Some(hello) = lock(&self.inner.run).as_ref().and_then(|run| run.wire.hello()) {
            return Some(hello);
        }
        match &*lock(&self.inner.choice) {
            Choice::Chosen(chosen) => chosen.hello.clone(),
            Choice::NotYet | Choice::Choosing => None,
        }
    }

    /// The program of the helper (once chosen) and whether one runs now.
    pub fn helper(&self) -> (Option<String>, bool) {
        let program = match &*lock(&self.inner.choice) {
            Choice::Chosen(chosen) => Some(chosen.program.clone()),
            Choice::NotYet | Choice::Choosing => None,
        };
        let running = lock(&self.inner.run).as_ref().is_some_and(|run| run.wire.is_ready());
        (program, running)
    }

    /// Where the weights of a model are held on `device` (`None`: `ml@device`), its row asking for the engine `asked`,
    /// as the helper's hello says its devices are ([`held_on`]). Before a helper said hello, on the CPU.
    pub fn held_on(&self, device: Option<DeviceKind>, asked: Option<TensorEngine>) -> HeldOn {
        let hello = self.hello();
        held_on(
            &self.inner.config,
            asked,
            device.unwrap_or(self.inner.config.device),
            hello.as_ref(),
        )
    }

    /// The engine a session on `kind` runs on in this helper (plans/archive/ML-Helper.md H7; [`engine_on`]).
    pub fn engine_on(&self, asked: Option<TensorEngine>, kind: DeviceKind) -> TensorEngine {
        engine_on(&self.inner.config, asked, kind, self.hello().as_ref())
    }

    /// Opens a session of `spec` for `caller`, as `moqui_ml::session::Engine::open_bounded` does, in the helper
    /// (started first when none runs).
    ///
    /// # Errors
    ///
    /// The engine's own (off, busy, does not fit, does not load); a configuration error when the helper is not found
    /// or cannot be used as it is installed (refused at its hello, not started); closed when it is not there now
    /// (starting, still being chosen, ended).
    pub fn open_bounded(
        &self,
        spec: &ModelSpec,
        caller: &str,
        options: Json,
        bounds: OpenBounds<'_>,
    ) -> Result<RemoteSession, SessionError> {
        let fail = |kind| SessionError {
            model: spec.id.clone(),
            mode: spec.mode,
            kind,
        };
        if !self.inner.config.enabled {
            return Err(fail(ErrorKind::Config("the engine is off (ml@enabled)".to_string())));
        }
        let busy = Busy::new(&self.inner);
        let start_wait = bounds.wait.map_or(START_WAIT, |wait| wait.min(START_WAIT));
        let wire = self.ready(start_wait, bounds.give_up).map_err(|not_ready| {
            fail(match not_ready.kind {
                Unready::NotFound | Unready::Unusable => ErrorKind::Config(not_ready.why),
                Unready::ForNow => ErrorKind::Closed(not_ready.why),
            })
        })?;
        // a files location left out as the helper started (refused then, a link changed): taken back once it passes
        // again, by starting the helper again; else the open is refused saying why, not left to the sandbox's denial
        let wire = match self.reads_files_of(&wire, spec) {
            Ok(()) => wire,
            Err(Ok(why)) => return Err(fail(ErrorKind::Config(why))),
            Err(Err(location)) => {
                // the helper this open saw is started again, at most once a [`TAKE_BACK_EVERY`] for a location, so a
                // location that flaps does not end every other model's sessions again and again; one another open
                // started again meanwhile is not damped: it is waited for and checked again
                let taken = {
                    let mut run = lock(&self.inner.run);
                    if run.as_ref().is_some_and(|running| Arc::ptr_eq(&running.wire, &wire)) {
                        let recent = lock(&self.inner.taken_back)
                            .get(&location)
                            .is_some_and(|at| at.elapsed() < TAKE_BACK_EVERY);
                        if recent {
                            return Err(fail(ErrorKind::Config(format!(
                                "model {} is in the files location {}, which the ML helper was not given as it \
                                 started; it was started again for it less than {} s ago, so it is not again yet",
                                spec.id,
                                location.display(),
                                TAKE_BACK_EVERY.as_secs()
                            ))));
                        }
                        run.take()
                    } else {
                        None
                    }
                };
                let restarted = taken.is_some();
                if let Some(run) = taken {
                    tracing::info!(
                        "the ML helper starts again to read the files location of {}, which it was not given as it \
                         started: its sessions end, as at any restart",
                        spec.id
                    );
                    stop_run(run);
                }
                let wire = self.ready(start_wait, bounds.give_up).map_err(|not_ready| {
                    fail(match not_ready.kind {
                        Unready::NotFound | Unready::Unusable => ErrorKind::Config(not_ready.why),
                        Unready::ForNow => ErrorKind::Closed(not_ready.why),
                    })
                })?;
                if restarted {
                    let mut taken_back = lock(&self.inner.taken_back);
                    taken_back.retain(|_, at| at.elapsed() < TAKE_BACK_EVERY);
                    taken_back.insert(location, Instant::now());
                }
                if let Err(why) = self.reads_files_of(&wire, spec) {
                    return Err(fail(ErrorKind::Config(why.unwrap_or_else(|_| {
                        format!(
                            "the ML helper started again was not given the files location of {}",
                            spec.id
                        )
                    }))));
                }
                wire
            }
        };
        if let Some(why) = wire
            .hello()
            .and_then(|hello| stale_for_files(&hello, wire.configure_files_locations(), spec))
        {
            return Err(fail(ErrorKind::Config(why)));
        }
        let call = wire.next_call();
        let open = Envelope::of_call(
            call,
            Body::Open {
                spec: spec.clone(),
                caller: caller.to_string(),
                options,
                bounds: moqui_ml_proto::types::OpenBounds {
                    wait: bounds.wait,
                    affinity: bounds.affinity.map(str::to_string),
                },
            },
        );
        let (generation, answers) = wire.request(&open, None).map_err(|why| fail(ErrorKind::Closed(why)))?;
        let mut gave_up = false;
        loop {
            match answers.recv_timeout(GIVE_UP_POLL) {
                Ok(Reply::Message(answer)) => {
                    return match *answer {
                        Envelope {
                            body: Body::Opened,
                            session: Some(id),
                            ..
                        } => Ok(RemoteSession {
                            wire,
                            generation,
                            id,
                            model: spec.id.clone(),
                            mode: spec.mode,
                            timeout: self.inner.config.call_timeout,
                            last_call: AtomicU64::new(0),
                            _busy: busy,
                        }),
                        Envelope {
                            body: Body::Failed(error),
                            ..
                        } => Err(error),
                        other => Err(fail(ErrorKind::Closed(unexpected(&other.body)))),
                    }
                }
                Ok(Reply::Lost(why)) => return Err(fail(ErrorKind::Closed(why))),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(fail(ErrorKind::Closed("the ML helper's link ended".to_string())))
                }
                Err(RecvTimeoutError::Timeout) => {
                    if !gave_up && bounds.give_up.is_some_and(|give_up| give_up()) {
                        gave_up = true;
                        wire.cancel(call, false);
                    }
                }
            }
        }
    }

    /// How a model with `need` would fit now: the helper's answer while one runs (it knows what is loaded), else the
    /// engine's check with nothing loaded, against this machine's memory and `ml@max-memory-mb`. Never starts one.
    pub fn fit(&self, model: &str, need: &Need) -> Fit {
        let ask = Body::AskFit {
            model: model.to_string(),
            need: *need,
        };
        if let Some(Body::Fit(fit)) = self.ask(ask) {
            return fit;
        }
        fit_unloaded(&self.inner.config, need, hardware::memory())
    }

    /// How `spec` would fit now and where, with its budget (plans/archive/ML-Helper.md H-6): the running helper's
    /// answer (on the device it would load on, at the dtype it loads at there); a helper before `AskPlace` answers its
    /// fit alone; with no helper running, the same check with nothing loaded against the GPU its last hello named (its
    /// free memory then), else this machine's memory. Never starts one.
    pub fn fit_report(&self, spec: &ModelSpec) -> FitReport {
        if let Some(Body::Placed(report)) = self.ask(Body::AskPlace {
            spec: Box::new(spec.clone()),
        }) {
            return report;
        }
        let memory = hardware::memory();
        if let Some(Body::Fit(fit)) = self.ask(Body::AskFit {
            model: spec.id.clone(),
            need: spec.need,
        }) {
            return FitReport {
                fit,
                device: None,
                need: spec.need,
                free: memory.available_bytes,
                total: memory.total_bytes,
                note: None,
                plan: None,
            };
        }
        let hello = self.hello();
        let kind = spec.device.unwrap_or(self.inner.config.device);
        match hello
            .as_ref()
            .and_then(|hello| gpu_of(hello, &self.inner.config, spec.engine, kind))
        {
            Some(gpu) => {
                let engine = self.engine_on(spec.engine, gpu.kind.known().unwrap_or(kind));
                fit_on_gpu(&self.inner.config, engine, spec, gpu, memory)
            }
            None => FitReport {
                fit: fit_unloaded(&self.inner.config, &spec.need, memory),
                device: None,
                need: spec.need,
                free: memory.available_bytes,
                total: memory.total_bytes,
                note: None,
                plan: None,
            },
        }
    }

    /// The GPU a session on `device` (`None`: `ml@device`) would load on, as the helper's hello names its devices; none
    /// before a hello, or on the CPU.
    pub fn gpu(&self, device: Option<DeviceKind>) -> Option<DeviceInfo> {
        let hello = self.hello()?;
        gpu_of(
            &hello,
            &self.inner.config,
            None,
            device.unwrap_or(self.inner.config.device),
        )
        .cloned()
    }

    /// The helper's hello, starting it when none said one yet (within `wait`): what a family's resolution and the
    /// legs' `auto` need to know of its GPUs. `None` when it is not there in time, or not found.
    pub fn hello_within(&self, wait: Duration, give_up: Option<&(dyn Fn() -> bool + Sync)>) -> Option<Hello> {
        if let Some(hello) = self.hello() {
            return Some(hello);
        }
        if !self.inner.config.enabled {
            return None;
        }
        let _busy = Busy::new(&self.inner);
        self.ready(wait, give_up).ok()?.hello()
    }

    /// The models with sessions now: none when no helper runs.
    pub fn loaded(&self) -> Vec<LoadedModel> {
        self.status().map(|status| status.loaded).unwrap_or_default()
    }

    /// Callers waiting in `mode`'s queue.
    pub fn queued(&self, mode: Mode) -> usize {
        self.status()
            .and_then(|status| status.queued.into_iter().find(|queued| queued.mode == mode))
            .map_or(0, |queued| queued.waiting)
    }

    /// The running helper's status, or the last it gave when it does not answer in time.
    /// One less than [`STATUS_FRESH`] old is used as it is, so a list of models asks once.
    pub fn status(&self) -> Option<Status> {
        let last = lock(&self.inner.run).as_ref().and_then(|run| run.wire.last_status());
        if let Some((age, status)) = &last {
            if *age < STATUS_FRESH {
                return Some(status.clone());
            }
        }
        match self.ask(Body::AskStatus) {
            Some(Body::Status(status)) => Some(status),
            _ => last.map(|(_, status)| status),
        }
    }

    /// Unloads the idle sessions of `model` in the running helper; how many.
    pub fn unload(&self, model: &str) -> usize {
        match self.ask(Body::Unload {
            model: model.to_string(),
        }) {
            Some(Body::Unloaded { sessions }) => sessions,
            _ => 0,
        }
    }

    /// The helper unloads its own idle sessions (`ml@idle-unload-minutes` is in its configure): nothing to do here.
    pub fn unload_idle(&self, _now: Instant) -> usize {
        0
    }

    /// Stops the helper (told to shut down, its input closed, killed past the supervisor's grace) and every later
    /// open: a call in flight answers closed. It does not wait for a choice of the program being made.
    pub fn shutdown(&self) {
        self.inner.stopping.store(true, Ordering::SeqCst);
        // an open waiting for the choice sees the stop
        drop(lock(&self.inner.choice));
        self.inner.chose.notify_all();
        let run = lock(&self.inner.run).take();
        if let Some(run) = run {
            stop_run(run);
        }
    }

    /// The catalog models' own files locations a helper is configured with to read.
    pub fn files_locations(&self) -> Vec<PathBuf> {
        lock(&self.inner.files_locations).clone()
    }

    /// Sets the catalog models' own files locations (resolved) the helper reads. Its sandbox is fixed at its configure,
    /// so when they change the helper that runs is taken off (the next open starts one configured with them) and
    /// stopped when the answer is dropped (its sessions and calls in flight end, as at any restart): a caller holding
    /// a lock drops it after, so the stop's grace does not hold the lock.
    pub fn set_files_locations(&self, locations: Vec<PathBuf>) -> FilesChange {
        {
            let mut held = lock(&self.inner.files_locations);
            if *held == locations {
                return FilesChange {
                    changed: false,
                    run: None,
                };
            }
            *held = locations;
        }
        FilesChange {
            changed: true,
            run: lock(&self.inner.run).take(),
        }
    }

    /// Whether the helper of `wire` reads the files location `spec` is in, when it is in one: `Ok` when it does (or
    /// the spec is in none); `Err(Err(location))` when the location, left out as that helper started, passes its check
    /// now (the helper is to start again with it); `Err(Ok(why))` when it is still refused.
    fn reads_files_of(&self, wire: &Wire, spec: &ModelSpec) -> Result<(), Result<String, PathBuf>> {
        let wanted = lock(&self.inner.files_locations)
            .iter()
            .find(|location| spec.dir.starts_with(location))
            .cloned();
        let Some(location) = wanted else {
            return Ok(());
        };
        if wire.configure_files_locations().contains(&location) {
            return Ok(());
        }
        let again = super::models::check_files_location(
            &location.to_string_lossy(),
            &self.inner.conf.runtime,
            &self.inner.config.models_location,
        );
        match again {
            Ok(real) if real == location => Err(Err(location)),
            Ok(real) => Err(Ok(format!(
                "model {} is in the files location {}, which resolves to {} now, not what was checked: the ML helper \
                 was not given it",
                spec.id,
                location.display(),
                real.display()
            ))),
            Err(why) => Err(Ok(format!(
                "model {} is in a files location the ML helper was not given: {why}",
                spec.id
            ))),
        }
    }

    /// The running helper's process id, while one runs (a test kills it).
    pub fn helper_pid(&self) -> Option<u32> {
        lock(&self.inner.run).as_ref().and_then(|run| run.wire.child_id())
    }

    /// How many times a helper was started for this engine's current run.
    pub fn spawns(&self) -> u32 {
        lock(&self.inner.run).as_ref().map_or(0, |run| run.wire.spawns())
    }

    /// The running helper's answer to `body` (a session-less call), when one runs and answers within [`ASK_WAIT`].
    /// It holds the idle stop off while it waits, but is not a use that starts the idle time again ([`Asking`]).
    fn ask(&self, body: Body) -> Option<Body> {
        let _asking = Asking::new(&self.inner);
        let wire = lock(&self.inner.run).as_ref().map(|run| Arc::clone(&run.wire))?;
        let call = wire.next_call();
        // refused unless the helper is ready: never a frame before a new run's welcome
        let (_, answers) = wire.request(&Envelope::of_call(call, body), None).ok()?;
        match answers.recv_timeout(ASK_WAIT) {
            Ok(Reply::Message(envelope)) => Some(envelope.body),
            _ => {
                wire.forget(call);
                None
            }
        }
    }

    /// The helper, started when none runs, once it is ready; or why it is not, within `wait` (sooner when `give_up`).
    /// The program is chosen first, outside the lock of the run, so a probe holds up only the opens that wait for it.
    fn ready(&self, wait: Duration, give_up: Option<&(dyn Fn() -> bool + Sync)>) -> Result<Arc<Wire>, NotReady> {
        let until = Instant::now() + wait;
        let shut_down = || NotReady::for_now("the built-in engine has shut down");
        if self.inner.stopping.load(Ordering::SeqCst) {
            return Err(shut_down());
        }
        if let Some(why) = self.still_missing() {
            return Err(NotReady {
                why,
                kind: Unready::NotFound,
            });
        }
        let running = lock(&self.inner.run).as_ref().map(|run| Arc::clone(&run.wire));
        let wire = match running {
            Some(wire) => wire,
            None => {
                let spawn = self.spawn_for(until, give_up)?;
                let mut run = lock(&self.inner.run);
                // looked at again under the lock the shutdown takes the run under: none is started after it
                if self.inner.stopping.load(Ordering::SeqCst) {
                    return Err(shut_down());
                }
                match run.as_ref() {
                    Some(running) => Arc::clone(&running.wire),
                    None => {
                        let started = self.start_run(spawn);
                        let wire = Arc::clone(&started.wire);
                        *run = Some(started);
                        wire
                    }
                }
            }
        };
        match wire.wait_ready(until, give_up) {
            Ok(()) => Ok(wire),
            Err(not_ready) => {
                if not_ready.kind == Unready::NotFound {
                    self.missing(&wire, &not_ready.why);
                }
                Err(not_ready)
            }
        }
    }

    /// Why the program is missing, while it was not found less than [`MISSING_RECHECK`] ago.
    fn still_missing(&self) -> Option<String> {
        let mut missing = lock(&self.inner.missing);
        match &*missing {
            Some((why, at)) if at.elapsed() < MISSING_RECHECK => Some(why.clone()),
            Some(_) => {
                *missing = None;
                None
            }
            None => None,
        }
    }

    /// The program of `wire`'s run was not found: that run is stopped rather than started again with backoff for
    /// ever, said once, and each open answers why at once until it looks again.
    fn missing(&self, wire: &Arc<Wire>, why: &str) {
        *lock(&self.inner.missing) = Some((why.to_string(), Instant::now()));
        let run = {
            let mut run = lock(&self.inner.run);
            match run.as_ref() {
                Some(running) if Arc::ptr_eq(&running.wire, wire) => run.take(),
                _ => None,
            }
        };
        if let Some(run) = run {
            tracing::warn!(
                "{why}; the built-in engine's opens answer this at once, and it is looked for again at the first open \
                 after {} s",
                MISSING_RECHECK.as_secs()
            );
            stop_run(run);
        }
    }

    /// The spawn of the helper: a test's, or the program chosen. The choice is made once, on a thread of its own (a
    /// GPU helper's probe may take a minute); this waits for it until `until`, `give_up` or the engine's shutdown.
    fn spawn_for(
        &self,
        until: Instant,
        give_up: Option<&(dyn Fn() -> bool + Sync)>,
    ) -> Result<Arc<dyn Spawn>, NotReady> {
        let inner = &self.inner;
        if let Some(spawn) = &inner.spawn {
            return Ok(Arc::clone(spawn));
        }
        let mut choice = lock(&inner.choice);
        loop {
            match &*choice {
                Choice::Chosen(chosen) => {
                    return Ok(Arc::new(CommandSpawn {
                        program: chosen.program.clone(),
                    }))
                }
                Choice::NotYet => {
                    *choice = choose_in_background(inner);
                    continue;
                }
                Choice::Choosing => {}
            }
            if inner.stopping.load(Ordering::SeqCst) {
                return Err(NotReady::for_now("the built-in engine has shut down"));
            }
            let now = Instant::now();
            if now >= until || give_up.is_some_and(|give_up| give_up()) {
                return Err(NotReady::for_now(
                    "the ML helper is still being chosen (ml@helper auto probes the GPU helpers installed)",
                ));
            }
            choice = inner
                .chose
                .wait_timeout(choice, (until - now).min(GIVE_UP_POLL))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    /// A helper started under its supervisor with `spawn`, its configure made.
    fn start_run(&self, spawn: Arc<dyn Spawn>) -> Run {
        let inner = &self.inner;
        if let Err(error) = make_private_dir(&inner.conf.spill) {
            tracing::warn!(
                "the ML helper's spill directory {} was not made: {error}",
                inner.conf.spill.display()
            );
        }
        let configure = Configure {
            engine: inner.config.clone(),
            lib_roots: inner.conf.lib_roots.clone(),
            script_roots: inner.conf.script_roots.clone(),
            kernel_cache: inner
                .config
                .models_location
                .is_absolute()
                .then(|| inner.config.models_location.join(".kernels")),
            spill: Some(inner.conf.spill.clone()),
            files_locations: checked_again(
                &lock(&inner.files_locations),
                &inner.conf.runtime,
                &inner.config.models_location,
            ),
        };
        let program = spawn.program();
        let wire = Wire::new(&program, configure, inner.hello_wait);
        let supervisor = Supervisor::start(
            Arc::clone(wire.link()),
            Arc::clone(&wire) as Arc<dyn moqui_helper::process::Layer>,
            spawn,
            Backoff::new(Duration::from_millis(500), Duration::from_secs(30)),
            "moqui-ml-helper",
        );
        tracing::info!("starting the ML helper {program}");
        Run { supervisor, wire }
    }
}

/// What [`RemoteEngine::set_files_locations`] did: whether the locations changed, and the helper it took off, stopped
/// when this is dropped.
#[must_use = "dropping it stops the helper taken off"]
pub struct FilesChange {
    changed: bool,
    run: Option<Run>,
}

impl FilesChange {
    /// Whether the locations changed.
    pub fn changed(&self) -> bool {
        self.changed
    }
}

impl Drop for FilesChange {
    fn drop(&mut self) {
        if let Some(run) = self.run.take() {
            tracing::info!(
                "the ML helper is stopped and starts again at the next use: a model's files location changed, and it \
                 reads only the directories it was given when it started; its sessions end, as at any restart"
            );
            stop_run(run);
        }
    }
}

/// Why a helper that said `hello`, configured to read `configured`, cannot open `spec`: one of an older build ignores
/// the files locations, so a model kept in one would not open, or not say why. `None` when it can.
fn stale_for_files(hello: &Hello, configured: &[PathBuf], spec: &ModelSpec) -> Option<String> {
    if moqui_ml_proto::message::reads_files_locations(hello) {
        return None;
    }
    let location = configured.iter().find(|location| spec.dir.starts_with(location))?;
    Some(format!(
        "the ML helper (version {}, revision {}) is of an older build that does not read a model's own files location, \
         and {} is in {}: build it again with this server (./moq build)",
        hello.version,
        hello.revision.as_deref().unwrap_or("unknown"),
        spec.id,
        location.display()
    ))
}

/// `locations` checked again as a helper starts ([`super::models::check_files_location`]): one refused now, or whose
/// resolved path is no longer the one checked (a link changed), is left out and said in the log.
fn checked_again(locations: &[PathBuf], runtime: &std::path::Path, models: &std::path::Path) -> Vec<PathBuf> {
    locations
        .iter()
        .filter(|location| {
            let again = super::models::check_files_location(&location.to_string_lossy(), runtime, models);
            match again {
                Ok(real) if real == **location => true,
                Ok(real) => {
                    tracing::error!(
                        "the files location {} resolves to {} now, not what was checked, so the ML helper is not given \
                         it",
                        location.display(),
                        real.display()
                    );
                    false
                }
                Err(why) => {
                    tracing::error!("the ML helper is not given a files location: {why}");
                    false
                }
            }
        })
        .cloned()
        .collect()
}

/// Chooses the program on a thread of its own, which says it to the opens waiting: [`Choice::Choosing`] meanwhile, or
/// the CPU helper when no thread starts.
fn choose_in_background(inner: &Arc<Inner>) -> Choice {
    let chooser = Arc::clone(&inner.chooser);
    let (helper, engine) = (
        inner.conf.helper.clone(),
        EngineChoice {
            engine: inner.config.engine,
            per_device: inner.config.per_device,
        },
    );
    let done = Arc::clone(inner);
    let started = std::thread::Builder::new()
        .name("ml-helper-choose".to_string())
        .spawn(move || {
            let chosen = chooser(&helper, engine);
            *lock(&done.choice) = Choice::Chosen(chosen);
            done.chose.notify_all();
        });
    match started {
        Ok(_) => Choice::Choosing,
        Err(error) => {
            tracing::warn!("the ML helper's choice did not start ({error}): the CPU helper is taken");
            Choice::Chosen(Chosen {
                program: moqui_helper::lookup::helper_command("", CPU_HELPER),
                hello: None,
            })
        }
    }
}

/// Stops a run: told to shut down, then its input closed and the supervisor's grace.
fn stop_run(run: Run) {
    // a helper not ready yet ends when its input closes
    let _ = run.wire.send_ready(&Envelope::new(Body::Shutdown), None);
    run.wire.link().begin_stop();
    run.supervisor.close();
}

/// Stops the helper `ml@helper-idle-exit-minutes` after the engine was last busy, until the engine is let go.
fn idle_in_background(inner: &Arc<Inner>, idle: Duration) {
    let weak: Weak<Inner> = Arc::downgrade(inner);
    let tick = (idle / 4).clamp(Duration::from_millis(20), Duration::from_secs(30));
    let started = std::thread::Builder::new()
        .name("ml-helper-idle".to_string())
        .spawn(move || loop {
            std::thread::sleep(tick);
            let Some(inner) = weak.upgrade() else {
                return;
            };
            if inner.stopping.load(Ordering::SeqCst) {
                return;
            }
            let idle_for = lock(&inner.idle_since).elapsed();
            if inner.held() || idle_for < idle {
                continue;
            }
            let run = {
                let mut run = lock(&inner.run);
                // looked at again under the lock an open takes to start one
                if inner.held() {
                    continue;
                }
                run.take()
            };
            if let Some(run) = run {
                tracing::info!(
                    "the ML helper is stopped after {} minute(s) with no session or call (ml@helper-idle-exit-minutes)",
                    idle.as_secs() / 60
                );
                stop_run(run);
            }
        });
    if let Err(error) = started {
        tracing::error!("the ML helper's idle exit did not start: {error}");
    }
}

/// A private directory (0700 on Unix), made with its parents.
fn make_private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// What an answer of the wrong kind says.
fn unexpected(body: &Body) -> String {
    match body {
        Body::Error { message } => format!("the ML helper: {message}"),
        other => format!("the ML helper answered {other:?}"),
    }
}

/// `ml@engine` as the helper's choice sees it: the engine, and whether each session takes its device's (`auto`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineChoice {
    pub engine: TensorEngine,
    pub per_device: bool,
}

/// The engine a session on `kind` runs on, its model asking `asked` (a row's `burn-cpu`), with `config`'s `ml@engine`,
/// in the helper whose hello is `hello` (none yet: as a build of no GPU): `moqui_ml_proto::types::session_engine`
/// (plans/archive/ML-Helper.md H7).
pub fn engine_on(
    config: &EngineConfig,
    asked: Option<TensorEngine>,
    kind: DeviceKind,
    hello: Option<&Hello>,
) -> TensorEngine {
    let built = hello.map_or_else(
        || BuiltWith::from_names::<&str>(&[]),
        |hello| BuiltWith::from_names(&hello.built_with),
    );
    session_engine(config.engine, per_device(config, hello), asked, kind, &built)
}

/// Whether sessions run each on its device's engine: `ml@engine` `auto`, in a helper that does (its protocol version
/// [`moqui_ml_proto::PER_DEVICE`] or later; one from before runs every session on `config`'s engine). Before a hello,
/// as `config` says.
pub fn per_device(config: &EngineConfig, hello: Option<&Hello>) -> bool {
    config.per_device && hello.is_none_or(runs_per_device)
}

/// Where a session on `kind` holds its weights (its model asking `asked`), as `config` runs sessions in the helper
/// whose hello is `hello`: on a GPU it has and the session's engine runs, else the CPU of the engine a CPU session
/// runs on (candle's quantizes; as a session then runs). Before a hello, on the CPU.
pub fn held_on(config: &EngineConfig, asked: Option<TensorEngine>, kind: DeviceKind, hello: Option<&Hello>) -> HeldOn {
    let on_gpu = kind != DeviceKind::Cpu && hello.is_some_and(|hello| gpu_of(hello, config, asked, kind).is_some());
    if on_gpu {
        return HeldOn::Gpu;
    }
    match engine_on(config, asked, DeviceKind::Cpu, hello) {
        TensorEngine::Candle => HeldOn::CandleCpu,
        TensorEngine::Burn => HeldOn::Cpu,
    }
}

/// The GPU of `hello` a session on `kind` loads on (its model asking `asked`): the one named, or for `auto` the first
/// GPU there whose session engine runs it ([`engine_on`]) as the helper's `auto` takes it (its hello lists CUDA's GPUs,
/// then Vulkan's, discrete first, then Metal's): an integrated one only when it won its probe against the CPU
/// (`DeviceInfo::beats_cpu`, plans/Candle-Vulkan.md VK4), as it can be slower than the CPU; none for the CPU or a GPU
/// the hello does not name.
fn gpu_of<'h>(
    hello: &'h Hello,
    config: &EngineConfig,
    asked: Option<TensorEngine>,
    kind: DeviceKind,
) -> Option<&'h DeviceInfo> {
    let built = BuiltWith::from_names(&hello.built_with);
    // the GPU's kind and the engine its session runs on, where that engine runs it
    let on = |info: &DeviceInfo| {
        let known = info.kind.known()?;
        let engine = engine_on(config, asked, known, Some(hello));
        runs_gpu(engine, known, &built).then_some((known, engine))
    };
    let runs = |info: &&DeviceInfo| on(info).is_some();
    match kind {
        DeviceKind::Cpu => None,
        DeviceKind::Auto => hello
            .devices
            .iter()
            .filter(runs)
            .find(|info| info.integrated != Some(true) || info.beats_cpu == Some(true)),
        kind => hello
            .devices
            .iter()
            .filter(runs)
            .find(|info| info.kind.known() == Some(kind)),
    }
}

/// How `spec` fits the GPU `gpu` (which `engine` runs) with nothing loaded: its files measured at the dtype each loads
/// at there (the engine's own measure, `moqui_ml::session::Engine::fit_spec`), against the GPU's memory as the hello
/// said it, and its working memory against the host's.
fn fit_on_gpu(
    config: &EngineConfig,
    engine: TensorEngine,
    spec: &ModelSpec,
    gpu: &DeviceInfo,
    memory: hardware::Memory,
) -> FitReport {
    let name = gpu.kind.name();
    let need = gpu_need(engine, spec, gpu);
    let on_gpu = if gpu.total_bytes.is_some_and(|total| need.total() > total) {
        Fit::TooLarge
    } else if gpu
        .free_bytes
        .is_some_and(|free| need.total().saturating_mul(10) > free.saturating_mul(8))
    {
        Fit::Tight
    } else {
        Fit::Fits
    };
    let on_host = fit_unloaded(
        config,
        &Need {
            weights_bytes: 0,
            ..need
        },
        memory,
    );
    FitReport {
        fit: on_gpu.max(on_host),
        device: Some(name),
        need,
        free: gpu.free_bytes,
        total: gpu.total_bytes,
        note: (engine == TensorEngine::Burn).then(|| burn_gpu_note(gpu.free_bytes.is_some())),
        plan: None,
    }
}

/// What `spec` needs on `gpu`: its weight files at the dtype each loads at there, when they are all here, else its
/// own figure.
pub fn gpu_need(engine: TensorEngine, spec: &ModelSpec, gpu: &DeviceInfo) -> Need {
    let Some(kind) = gpu.kind.known() else {
        return spec.need;
    };
    let files: Vec<(PathBuf, FileLoad)> = spec
        .files
        .iter()
        .filter(|f| matches!(extension(f).as_str(), "safetensors" | "gguf"))
        .map(|f| {
            let load = spec.file_loads.iter().find(|(path, _)| path == f);
            (spec.dir.join(f), load.map(|(_, load)| load.clone()).unwrap_or_default())
        })
        .collect();
    if files.is_empty() || !files.iter().all(|(f, _)| f.is_file()) {
        return spec.need;
    }
    let on = LoadOn {
        held: HeldOn::Gpu,
        class: device_class(engine.name(), kind, gpu.integrated == Some(true)),
        bf16: gpu.bf16.unwrap_or(true),
    };
    let quantize = spec.settings.get("quantize").is_some_and(Json::is_string);
    need_of_files_on(&files, spec.dtype.as_deref(), on, quantize, spec.need.working_bytes).unwrap_or(spec.need)
}

/// What catalog model `entry` needs on `gpu` (a hello's device) as the store has its files: each at the dtype it loads
/// at there.
pub fn gpu_need_of(
    store: &moqui_ml_meta::store::Store,
    entry: &moqui_ml_meta::catalog::CatalogEntry,
    engine: TensorEngine,
    gpu: &DeviceInfo,
) -> Need {
    let class = gpu
        .kind
        .known()
        .and_then(|kind| device_class(engine.name(), kind, gpu.integrated == Some(true)));
    store.need_on(
        entry,
        LoadOn {
            held: HeldOn::Gpu,
            class,
            bf16: gpu.bf16.unwrap_or(true),
        },
    )
}

/// How a model with `need` fits with nothing loaded: the engine's check (`moqui_ml::session::Engine::fit`) against
/// `memory` and `ml@max-memory-mb`.
pub fn fit_unloaded(config: &EngineConfig, need: &Need, memory: hardware::Memory) -> Fit {
    let limit = (config.max_memory_mb > 0).then(|| config.max_memory_mb.saturating_mul(1024 * 1024));
    let ceiling = match (limit, memory.total_bytes) {
        (Some(l), Some(t)) => Some(l.min(t)),
        (l, t) => l.or(t),
    };
    if ceiling.is_some_and(|c| need.total() > c) {
        return Fit::TooLarge;
    }
    let free = match (memory.available_bytes, limit) {
        (Some(a), Some(l)) => Some(a.min(l)),
        (a, l) => a.or(l),
    };
    match free {
        Some(free) if need.total().saturating_mul(10) > free.saturating_mul(8) => Fit::Tight,
        _ => Fit::Fits,
    }
}

/// The hardware report for the Built-in page and `moqui models hardware`: this machine's (moqui-ml-meta's detection),
/// with what the helper said in `hello`: what it was built with and which GPUs it computes on. Without a hello (no
/// helper found, or none started yet), what a CPU helper would have.
pub fn hardware_of(hello: Option<&Hello>) -> Hardware {
    let built = hello.map_or_else(
        || moqui_ml_meta::device::BuiltWith::from_names(&["cpu"]),
        |hello| moqui_ml_meta::device::BuiltWith::from_names(&hello.built_with),
    );
    let kinds: Vec<DeviceKind> = hello
        .map(|hello| hello.devices.iter().filter_map(|device| device.kind.known()).collect())
        .unwrap_or_default();
    let metal = hello.and_then(|hello| {
        hello
            .devices
            .iter()
            .find(|device| matches!(device.kind.known(), Some(DeviceKind::Metal(_))))
            .map(|device| Gpu {
                name: device.name.clone(),
                vendor: GpuVendor::Apple,
                total_bytes: device.total_bytes,
                free_bytes: device.free_bytes,
                used: true,
                source: "metal".to_string(),
                pci: None,
            })
    });
    let mut found = hardware::detect_with(&built, || metal);
    for gpu in &mut found.gpus {
        // an NVIDIA card through CUDA, or through candle's Vulkan (the hello names it as nvidia-smi does)
        let through_vulkan = hello.is_some_and(|hello| {
            hello
                .devices
                .iter()
                .any(|device| matches!(device.kind.known(), Some(DeviceKind::Vulkan(_))) && device.name == gpu.name)
        });
        gpu.used = match gpu.vendor {
            GpuVendor::Nvidia => through_vulkan || kinds.iter().any(|kind| matches!(kind, DeviceKind::Cuda(_))),
            GpuVendor::Apple => kinds.iter().any(|kind| matches!(kind, DeviceKind::Metal(_))),
            _ => kinds.iter().any(|kind| matches!(kind, DeviceKind::Vulkan(_))),
        };
    }
    found
}

/// `hello`'s GPUs that are not discrete with their probe against the CPU as the record in `kernel_cache` keeps it for
/// the helper's revision (plans/Candle-Vulkan.md VK4): for a reader that did not configure the helper and so got no
/// ready status (`moqui models`), so it takes the GPU `auto` takes. A GPU the record has no such probe of is left as
/// not weighed.
pub fn take_recorded_probes(hello: &mut Hello, kernel_cache: &std::path::Path) {
    let revision = hello.revision.clone().unwrap_or_else(|| "unknown".to_string());
    for device in &mut hello.devices {
        if device.integrated == Some(true) && device.beats_cpu.is_none() {
            device.beats_cpu = moqui_ml_meta::device_probe::recorded_win(kernel_cache, &device.name, &revision);
        }
    }
}

/// A session in the helper, as a caller holds it: its calls, and its close when it is let go.
pub struct RemoteSession {
    wire: Arc<Wire>,
    /// The run of the helper it was opened in: once the helper is started again its calls answer closed.
    generation: u64,
    id: u64,
    model: String,
    mode: Mode,
    timeout: Duration,
    /// The last call sent, which a stop names.
    last_call: AtomicU64,
    _busy: Busy,
}

impl std::fmt::Debug for RemoteSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteSession")
            .field("model", &self.model)
            .field("mode", &self.mode)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl RemoteSession {
    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Each later call's deadline.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    fn closed(&self, why: &str) -> SessionError {
        SessionError {
            model: self.model.clone(),
            mode: self.mode,
            kind: ErrorKind::Closed(why.to_string()),
        }
    }

    /// Sends a request; its chunks and its answer come back on the [`RemotePending`]. A session of a run of the helper
    /// that ended answers closed: the check and the send are one step under the link's lock, so the call never
    /// reaches a later run's session of the same number.
    pub fn send(&self, request: Request) -> RemotePending<'_> {
        let call = self.wire.next_call();
        self.last_call.store(call, Ordering::SeqCst);
        let message = Envelope::on_session(
            Some(call),
            self.id,
            Body::Call {
                request,
                timeout: Some(self.timeout),
            },
        );
        let answers = self
            .wire
            .request(&message, Some(self.generation))
            .map(|(_, answers)| answers)
            .map_err(|why| self.closed(&why));
        RemotePending {
            session: self,
            call,
            answers,
            done: false,
            until: Instant::now() + self.timeout + ANSWER_SLACK,
        }
    }

    /// Sends a request and waits for its answer, its chunks dropped.
    pub fn call(&self, request: Request) -> Result<Response, SessionError> {
        self.send(request).wait()
    }

    /// Stops the calls sent so far, the one running and those queued behind it
    /// (`moqui_ml::session::Session::stop`): a cancel of the last, which the helper takes for it and every call of the
    /// session before it. Sent whether or not this side still waits for that call's answer.
    pub fn stop(&self) {
        self.stop_calls(false);
    }

    /// Asks the calls sent so far to stop, interrupting none (`moqui_ml::session::Session::ask_stop`).
    pub fn ask_stop(&self) {
        self.stop_calls(true);
    }

    fn stop_calls(&self, ask: bool) {
        let last = self.last_call.load(Ordering::SeqCst);
        if last > 0 {
            let cancel = Envelope::on_session(Some(last), self.id, Body::Cancel { ask });
            let _ = self.wire.send_ready(&cancel, Some(self.generation));
        }
    }
}

impl Drop for RemoteSession {
    /// Let go: the helper stops what it still runs and keeps the model loaded for the next caller. Nothing is sent
    /// once its run of the helper ended.
    fn drop(&mut self) {
        let close = Envelope::on_session(None, self.id, Body::Close);
        let _ = self.wire.send_ready(&close, Some(self.generation));
    }
}

/// A call in flight: its chunks, then its answer.
pub struct RemotePending<'s> {
    session: &'s RemoteSession,
    call: u64,
    answers: Result<Receiver<Reply>, SessionError>,
    done: bool,
    /// Past the call's deadline and the slack: answered without the helper.
    until: Instant,
}

impl RemotePending<'_> {
    /// Stops this call and those of its session before it (and none sent after it).
    pub fn stop(&self) {
        self.session.wire.cancel(self.call, false);
    }

    /// The answer, after any chunks (dropped).
    pub fn wait(mut self) -> Result<Response, SessionError> {
        for event in self.by_ref() {
            if let Event::Done(result) = event {
                return result;
            }
        }
        Err(self.session.closed("no answer"))
    }
}

impl Iterator for RemotePending<'_> {
    type Item = Event;

    fn next(&mut self) -> Option<Event> {
        if self.done {
            return None;
        }
        let answers = match &self.answers {
            Ok(answers) => answers,
            Err(error) => {
                self.done = true;
                return Some(Event::Done(Err(error.clone())));
            }
        };
        let wait = self.until.saturating_duration_since(Instant::now());
        let event = match answers.recv_timeout(wait) {
            Ok(Reply::Message(envelope)) => match envelope.body {
                Body::Chunk(chunk) => return Some(Event::Chunk(chunk)),
                Body::Done(response) => Event::Done(Ok(response)),
                Body::Failed(error) => Event::Done(Err(error)),
                other => Event::Done(Err(self.session.closed(&unexpected(&other)))),
            },
            Ok(Reply::Lost(why)) => Event::Done(Err(self.session.closed(&why))),
            Err(RecvTimeoutError::Disconnected) => {
                Event::Done(Err(self.session.closed("the ML helper's link ended during the call")))
            }
            Err(RecvTimeoutError::Timeout) => {
                self.session.wire.cancel(self.call, false);
                Event::Done(Err(SessionError {
                    model: self.session.model.clone(),
                    mode: self.session.mode,
                    kind: ErrorKind::Interrupted("the ML helper did not answer the call in its time".to_string()),
                }))
            }
        };
        self.done = true;
        Some(event)
    }
}

impl Drop for RemotePending<'_> {
    fn drop(&mut self) {
        if !self.done {
            self.session.wire.forget(self.call);
        }
    }
}

#[cfg(test)]
pub(crate) mod in_process;

#[cfg(test)]
mod tests;
