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

//! The built-in engine in a helper process (plans/ML-Helper.md §2.1, H1, H-4; docs/interfaces/Ml-Helper.md):
//! [`RemoteEngine`] has the surface [`super::engine::BuiltIn`] used of moqui-ml's engine (open a session within its
//! bounds, a session's calls streamed and stopped, a model's fit, what is loaded and waiting, unload, shut down), and
//! runs the engine in `moqui-ml-helper`, over moqui-ml-proto's frames, supervised as the media helper is
//! (moqui-helper's [`Supervisor`]). The server links no candle or Burn.
//!
//! - **Which helper** (`ml@helper`, [`choose`]): `auto` takes `moqui-ml-helper-cuda`, then `moqui-ml-helper-vulkan`,
//!   when one is installed (beside the server's binary, else on the `PATH`) and its hello reports a working GPU of its
//!   kind, else `moqui-ml-helper`; any other value is a program's name or path.
//! - **Started at need.** The helper starts at the first open (not at boot), and its hello is agreed (a helper of
//!   another protocol version is refused with [`moqui_ml_proto::message::refusal`], said in the log, and not used),
//!   then configured: the engine's settings, the directories it may reach (its sandbox) and the spill directory.
//!   `ml@helper-idle-exit-minutes` after the last session is let go and the last call answered it is stopped, giving
//!   its memory back, and started again at the next need.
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
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use moqui_helper::process::{Backoff, CommandSpawn, Spawn, Supervisor};
use moqui_lib::sync::lock;
use moqui_ml_meta::hardware::{self, Gpu, GpuVendor, Hardware};
use moqui_ml_meta::store::need::{HeldOn, Need};
use moqui_ml_proto::message::{Body, Configure, Envelope, Hello, Status};
use moqui_ml_proto::types::{
    Chunk, DeviceKind, EngineConfig, ErrorKind, Fit, LoadedModel, Mode, ModelSpec, Request, Response, SessionError,
    TensorEngine,
};
use serde_json::Value as Json;

pub use choose::{built_helper, choose, probe, Chosen, CPU_HELPER, CUDA_HELPER, VULKAN_HELPER};
use link::{Reply, Wire};

/// How long a helper has to say hello (a GPU's driver starting, its probe's kernels compiled).
const HELLO_WAIT: Duration = Duration::from_secs(60);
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

struct Inner {
    config: EngineConfig,
    conf: HelperConf,
    /// A test's helper, in place of the program `ml@helper` names.
    spawn: Option<Arc<dyn Spawn>>,
    /// The program chosen, once (its hello, when it was probed).
    chosen: Mutex<Option<Chosen>>,
    /// The helper while it runs.
    run: Mutex<Option<Run>>,
    /// The sessions open and the calls in flight: none, for `idle_exit`, and the helper is stopped.
    busy: AtomicUsize,
    /// When `busy` last fell to none.
    idle_since: Mutex<Instant>,
    stopping: AtomicBool,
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

impl RemoteEngine {
    /// The engine of `config`, in the helper `conf` names, started at the first open.
    pub fn new(config: EngineConfig, conf: HelperConf) -> RemoteEngine {
        RemoteEngine::start(config, conf, None)
    }

    /// The engine in the helper `spawn` starts (a test's, or a program found by the caller).
    pub fn with_spawn(config: EngineConfig, conf: HelperConf, spawn: Arc<dyn Spawn>) -> RemoteEngine {
        RemoteEngine::start(config, conf, Some(spawn))
    }

    fn start(config: EngineConfig, conf: HelperConf, spawn: Option<Arc<dyn Spawn>>) -> RemoteEngine {
        let idle_exit = conf.idle_exit;
        let inner = Arc::new(Inner {
            config,
            conf,
            spawn,
            chosen: Mutex::new(None),
            run: Mutex::new(None),
            busy: AtomicUsize::new(0),
            idle_since: Mutex::new(Instant::now()),
            stopping: AtomicBool::new(false),
        });
        if let Some(idle) = idle_exit {
            idle_in_background(&inner, idle);
        }
        RemoteEngine { inner }
    }

    pub fn config(&self) -> &EngineConfig {
        &self.inner.config
    }

    /// The hello of the helper that runs, or of the one chosen, once there was one.
    pub fn hello(&self) -> Option<Hello> {
        if let Some(hello) = lock(&self.inner.run).as_ref().and_then(|run| run.wire.hello()) {
            return Some(hello);
        }
        lock(&self.inner.chosen)
            .as_ref()
            .and_then(|chosen| chosen.hello.clone())
    }

    /// The program of the helper (once chosen) and whether one runs now.
    pub fn helper(&self) -> (Option<String>, bool) {
        let program = lock(&self.inner.chosen).as_ref().map(|chosen| chosen.program.clone());
        let running = lock(&self.inner.run).as_ref().is_some_and(|run| run.wire.is_ready());
        (program, running)
    }

    /// Where the weights of a model are held on `device` (`None`: `ml@device`), as the helper's hello says its devices
    /// are: on a GPU it has and the engine runs on, else that engine's CPU (as a session then runs). Before a helper
    /// said hello, on the CPU.
    pub fn held_on(&self, device: Option<DeviceKind>) -> HeldOn {
        let devices = self.hello().map(|hello| hello.devices).unwrap_or_default();
        let kinds: Vec<DeviceKind> = devices.iter().filter_map(|device| device.kind.known()).collect();
        held_on(
            self.inner.config.engine,
            device.unwrap_or(self.inner.config.device),
            &kinds,
        )
    }

    /// Opens a session of `spec` for `caller`, as `moqui_ml::session::Engine::open_bounded` does, in the helper
    /// (started first when none runs).
    ///
    /// # Errors
    ///
    /// The engine's own (off, busy, does not fit, does not load), and closed when the helper is not there or ends.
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
        let wire = self
            .ready(start_wait, bounds.give_up)
            .map_err(|why| fail(ErrorKind::Closed(why)))?;
        let generation = wire.generation();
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
        let answers = wire.request(&open).map_err(|why| fail(ErrorKind::Closed(why)))?;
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
    /// open: a call in flight answers closed.
    pub fn shutdown(&self) {
        self.inner.stopping.store(true, Ordering::SeqCst);
        let run = lock(&self.inner.run).take();
        if let Some(run) = run {
            stop_run(run);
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
    fn ask(&self, body: Body) -> Option<Body> {
        let wire = lock(&self.inner.run).as_ref().map(|run| Arc::clone(&run.wire))?;
        if !wire.is_ready() {
            return None;
        }
        let _busy = Busy::new(&self.inner);
        let call = wire.next_call();
        let answers = wire.request(&Envelope::of_call(call, body)).ok()?;
        match answers.recv_timeout(ASK_WAIT) {
            Ok(Reply::Message(envelope)) => Some(envelope.body),
            _ => {
                wire.forget(call);
                None
            }
        }
    }

    /// The helper, started when none runs, once it is ready; or why it is not, within `wait` (sooner when `give_up`).
    fn ready(&self, wait: Duration, give_up: Option<&(dyn Fn() -> bool + Sync)>) -> Result<Arc<Wire>, String> {
        if self.inner.stopping.load(Ordering::SeqCst) {
            return Err("the built-in engine has shut down".to_string());
        }
        let wire = {
            let mut run = lock(&self.inner.run);
            match run.as_ref() {
                Some(running) => Arc::clone(&running.wire),
                None => {
                    let started = self.start_run()?;
                    let wire = Arc::clone(&started.wire);
                    *run = Some(started);
                    wire
                }
            }
        };
        wire.wait_ready(Instant::now() + wait, give_up)?;
        Ok(wire)
    }

    /// A helper started under its supervisor: the program chosen (once), its configure made.
    fn start_run(&self) -> Result<Run, String> {
        let inner = &self.inner;
        let spawn: Arc<dyn Spawn> = match &inner.spawn {
            Some(spawn) => Arc::clone(spawn),
            None => {
                let mut chosen = lock(&inner.chosen);
                let program = chosen.get_or_insert_with(|| choose(&inner.conf.helper)).program.clone();
                Arc::new(CommandSpawn { program })
            }
        };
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
        };
        let program = spawn.program();
        let wire = Wire::new(&program, configure, HELLO_WAIT);
        let supervisor = Supervisor::start(
            Arc::clone(wire.link()),
            Arc::clone(&wire) as Arc<dyn moqui_helper::process::Layer>,
            spawn,
            Backoff::new(Duration::from_millis(500), Duration::from_secs(30)),
            "moqui-ml-helper",
        );
        tracing::info!("starting the ML helper {program}");
        Ok(Run { supervisor, wire })
    }
}

/// Stops a run: told to shut down, then its input closed and the supervisor's grace.
fn stop_run(run: Run) {
    let _ = run.wire.send(&Envelope::new(Body::Shutdown));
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
            if inner.busy.load(Ordering::SeqCst) > 0 || idle_for < idle {
                continue;
            }
            let run = {
                let mut run = lock(&inner.run);
                // looked at again under the lock an open takes to start one
                if inner.busy.load(Ordering::SeqCst) > 0 {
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

/// Where `engine` holds weights on `kind`, among the GPUs a helper has (`kinds`).
pub fn held_on(engine: TensorEngine, kind: DeviceKind, kinds: &[DeviceKind]) -> HeldOn {
    let cpu = match engine {
        TensorEngine::Candle => HeldOn::CandleCpu,
        TensorEngine::Burn => HeldOn::Cpu,
    };
    let runs = |kind: &DeviceKind| {
        !matches!(
            (engine, kind),
            (_, DeviceKind::Cpu | DeviceKind::Auto) | (TensorEngine::Candle, DeviceKind::Vulkan(_))
        )
    };
    match kind {
        DeviceKind::Cpu => cpu,
        DeviceKind::Auto if kinds.iter().any(runs) => HeldOn::Gpu,
        DeviceKind::Auto => cpu,
        kind if runs(&kind) && kinds.contains(&kind) => HeldOn::Gpu,
        _ => cpu,
    }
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
            })
    });
    let mut found = hardware::detect_with(&built, || metal);
    for gpu in &mut found.gpus {
        gpu.used = match gpu.vendor {
            GpuVendor::Nvidia => kinds.iter().any(|kind| matches!(kind, DeviceKind::Cuda(_))),
            GpuVendor::Apple => kinds.iter().any(|kind| matches!(kind, DeviceKind::Metal(_))),
            _ => kinds.iter().any(|kind| matches!(kind, DeviceKind::Vulkan(_))),
        };
    }
    found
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

    /// Sends a request; its chunks and its answer come back on the [`RemotePending`].
    pub fn send(&self, request: Request) -> RemotePending<'_> {
        let call = self.wire.next_call();
        self.last_call.store(call, Ordering::SeqCst);
        let answers = if self.wire.generation() == self.generation {
            let message = Envelope::on_session(
                Some(call),
                self.id,
                Body::Call {
                    request,
                    timeout: Some(self.timeout),
                },
            );
            self.wire.request(&message).map_err(|why| self.closed(&why))
        } else {
            Err(self.closed("the ML helper was started again since this session opened"))
        };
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

    /// Stops the calls sent so far (`moqui_ml::session::Session::stop`).
    pub fn stop(&self) {
        self.wire.cancel(self.last_call.load(Ordering::SeqCst), false);
    }

    /// Asks the calls sent so far to stop, interrupting none (`moqui_ml::session::Session::ask_stop`).
    pub fn ask_stop(&self) {
        self.wire.cancel(self.last_call.load(Ordering::SeqCst), true);
    }
}

impl Drop for RemoteSession {
    /// Let go: the helper stops what it still runs and keeps the model loaded for the next caller.
    fn drop(&mut self) {
        if self.wire.generation() == self.generation {
            let _ = self.wire.send(&Envelope::on_session(None, self.id, Body::Close));
        }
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
    /// Stops this call (and none sent after it).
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
