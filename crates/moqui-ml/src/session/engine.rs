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

//! The engine around sessions (plans/Machine-Learning.md §2.1.4): how many session threads run, who waits and who is
//! served next, whether a model fits before it loads, and how long a loaded model stays.
//!
//! - **Threads.** At most `max_concurrent` session threads, busy or idle. A session of a model whose last caller let
//!   it go stays loaded, idle, for the next caller of the same model and script, and is unloaded after
//!   `idle_unload_minutes` (0: at once), or sooner when its thread or memory is wanted for another model.
//! - **Queues.** When every thread is busy a caller waits in its mode's queue, of at most `queue_depth`, holding at
//!   most `caller_queue_share` places in it; past either, or after `queue_timeout`, it is refused as busy. When a
//!   thread frees, the modes take turns, and within a mode the caller holding the fewest sessions is served, then the
//!   one served longest ago, then the earliest to arrive.
//! - **Admission**, before a load: the model's need (its weights at the dtype it runs in and its working memory; only
//!   the working memory when another session of the model already holds the weights, which the weight cache shares)
//!   against the free memory and `max_memory_mb` less what loaded models hold. Idle sessions are unloaded to make room;
//!   if it still does not fit, it is refused with the numbers.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::worker::{self, Control, Start, ToWorker};
use super::{ErrorKind, Event, Mode, Request, Response, SessionError};
use crate::catalog::CatalogEntry;
use crate::device::{self, DeviceKind};
use crate::hardware::{self, Memory};
use crate::js::LogLevel;
use crate::store::need::Need;
use crate::store::{mib, Store, StoreError};

const MIB: u64 = 1024 * 1024;

/// `ml@download`: how catalog models arrive (the facade's; the engine only carries it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadPolicy {
    /// An admin presses Download in System.
    #[default]
    Ask,
    /// At first use.
    Auto,
    /// Air-gapped: files are copied in.
    Never,
}

/// `ml@isolation`: where sessions run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Isolation {
    /// Threads of this process (the only one built).
    #[default]
    InProcess,
    /// A child process of the same binary (`moqui ml-worker`), later (D14).
    Worker,
}

/// The engine's configuration: the facade maps the conf's `<ml enabled models-location model-roots download threads
/// max-concurrent max-memory-mb idle-unload-minutes device isolation/>` onto it; the rest have no conf attribute yet.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub enabled: bool,
    /// `ml@models-location`, resolved by the caller (the runtime's `models/` by default).
    pub models_location: PathBuf,
    pub model_roots: Vec<PathBuf>,
    pub download: DownloadPolicy,
    /// Compute threads, rayon's global pool; 0 is half the logical cores.
    pub threads: usize,
    /// Session threads, busy or idle.
    pub max_concurrent: usize,
    /// 0 is no limit beyond the free memory.
    pub max_memory_mb: u64,
    /// 0 unloads a session as soon as its caller lets it go.
    pub idle_unload_minutes: u64,
    pub device: DeviceKind,
    pub isolation: Isolation,
    /// Waiting places in each mode's queue.
    pub queue_depth: usize,
    /// Places one caller may hold in one mode's queue.
    pub caller_queue_share: usize,
    /// How long a caller waits in a queue before it is refused as busy.
    pub queue_timeout: Duration,
    /// A call's deadline unless the session is given another.
    pub call_timeout: Duration,
    /// The deadline of `load` (the first read of the weights is in it).
    pub load_timeout: Duration,
    /// How long a stopped call has to return before it is interrupted.
    pub stop_grace: Duration,
    /// A session's script heap beyond twice its model's need (tensors count toward the heap's cap as external bytes).
    pub heap_floor_mb: u64,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            enabled: true,
            models_location: PathBuf::from("models"),
            model_roots: Vec::new(),
            download: DownloadPolicy::Ask,
            threads: 0,
            max_concurrent: 4,
            max_memory_mb: 0,
            idle_unload_minutes: 15,
            device: DeviceKind::Auto,
            isolation: Isolation::InProcess,
            queue_depth: 32,
            caller_queue_share: 4,
            queue_timeout: Duration::from_secs(60),
            call_timeout: Duration::from_secs(120),
            load_timeout: Duration::from_secs(600),
            stop_grace: Duration::from_secs(2),
            heap_floor_mb: 256,
        }
    }
}

/// Logs a session's `ec.logger` lines with its model's id.
pub type ModelLogger = Arc<dyn Fn(&str, LogLevel, &str) + Send + Sync>;

/// What the engine asks of its host: where scripts log, and how much memory there is.
#[derive(Clone)]
pub struct EngineHooks {
    pub logger: ModelLogger,
    pub memory: Arc<dyn Fn() -> Memory + Send + Sync>,
}

impl Default for EngineHooks {
    fn default() -> Self {
        EngineHooks {
            logger: Arc::new(|model, level, text| match level {
                LogLevel::Trace => tracing::trace!(model, "{text}"),
                LogLevel::Debug => tracing::debug!(model, "{text}"),
                LogLevel::Info => tracing::info!(model, "{text}"),
                LogLevel::Warn => tracing::warn!(model, "{text}"),
                LogLevel::Error => tracing::error!(model, "{text}"),
            }),
            memory: Arc::new(hardware::memory),
        }
    }
}

/// A model as the engine runs it: what its session thread needs to start, and what it needs in memory.
#[derive(Debug, Clone)]
pub struct ModelSpec {
    pub id: String,
    pub mode: Mode,
    /// The model script, resolved to a file by the caller (`component://` is the framework's to resolve).
    pub script: PathBuf,
    /// The `conf` of its `load(weights, conf)`.
    pub settings: serde_json::Value,
    /// The model's directory; its files must stay inside it.
    pub dir: PathBuf,
    /// Its files relative to `dir`, as `load` gets them.
    pub files: Vec<String>,
    pub need: Need,
    /// `None` is the engine's `device`.
    pub device: Option<DeviceKind>,
}

impl ModelSpec {
    /// A catalog model in `store`, run by `script` (its `script` location resolved).
    pub fn from_catalog(
        entry: &CatalogEntry,
        store: &Store,
        script: PathBuf,
        cpu: bool,
    ) -> Result<ModelSpec, StoreError> {
        Ok(ModelSpec {
            id: entry.id.clone(),
            mode: entry.mode,
            script,
            settings: entry.settings.clone(),
            dir: store.model_dir(&entry.id)?,
            files: entry.files.iter().map(|f| f.path.clone()).collect(),
            need: store.need(entry, cpu),
            device: None,
        })
    }

    /// Sessions are reused only for the same model, script, settings and device.
    fn key(&self) -> String {
        format!(
            "{}\u{1}{}\u{1}{}\u{1}{:?}",
            self.id,
            self.script.display(),
            self.settings,
            self.device
        )
    }
}

/// Why a model was not admitted: the numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub need: Need,
    /// What it needed now: its working memory alone when its weights were already loaded.
    pub need_now: u64,
    pub available: Option<u64>,
    /// `ml@max-memory-mb` in bytes.
    pub limit: Option<u64>,
    /// What loaded models hold.
    pub held: u64,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "does not fit in memory: it needs {} ({} of weights and {} of working memory)",
            mib(self.need.total()),
            mib(self.need.weights_bytes),
            mib(self.need.working_bytes)
        )?;
        if self.need_now != self.need.total() {
            write!(f, ", {} now as its weights are loaded", mib(self.need_now))?;
        }
        if let Some(available) = self.available {
            write!(f, "; {} is available", mib(available))?;
        }
        if let Some(limit) = self.limit {
            write!(
                f,
                "; ml@max-memory-mb allows {} and loaded models hold {}",
                mib(limit),
                mib(self.held)
            )?;
        }
        Ok(())
    }
}

/// How a model would fit on this machine now (System's mark).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fit {
    Fits,
    /// It would take most of what is free, or only fit once other models are unloaded.
    Tight,
    /// More than the machine (or `ml@max-memory-mb`) has at all.
    TooLarge,
}

/// A model with sessions, for System.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoadedModel {
    pub id: String,
    pub mode: Mode,
    pub busy: usize,
    pub idle: usize,
    /// Its weights once and each session's working memory.
    pub bytes: u64,
}

/// The session thread's channel and control.
#[derive(Clone)]
struct Link {
    tx: Sender<ToWorker>,
    control: Arc<Control>,
}

struct Slot {
    id: u64,
    key: String,
    model: String,
    mode: Mode,
    busy: bool,
    caller: Option<String>,
    last_used: Instant,
    need: Need,
    /// `None` while it loads.
    link: Option<Link>,
}

struct Waiter {
    id: u64,
    caller: String,
}

#[derive(Default)]
struct State {
    next: u64,
    slots: Vec<Slot>,
    queues: BTreeMap<Mode, VecDeque<Waiter>>,
    granted: HashSet<u64>,
    /// Threads granted to waiters that have not taken them yet.
    reserved: usize,
    /// Sessions each caller holds.
    held: HashMap<String, usize>,
    /// When each caller was last given a session (a sequence number).
    served: HashMap<String, u64>,
    /// The mode whose queue is served first next.
    turn: usize,
    shutdown: bool,
}

impl State {
    fn next_id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn busy(&self) -> usize {
        self.slots.iter().filter(|s| s.busy).count()
    }

    fn queued(&self) -> usize {
        self.queues.values().map(VecDeque::len).sum()
    }

    /// What loaded models hold: each model's weights once, and each session's working memory.
    fn held_bytes(&self) -> u64 {
        let mut weights: HashMap<&str, u64> = HashMap::new();
        let mut working = 0;
        for slot in &self.slots {
            let w = weights.entry(slot.model.as_str()).or_default();
            *w = (*w).max(slot.need.weights_bytes);
            working += slot.need.working_bytes;
        }
        weights.values().sum::<u64>() + working
    }

    /// What dropping slot `index` frees: its working memory, and its weights if it is its model's last session.
    fn frees(&self, index: usize) -> u64 {
        let slot = &self.slots[index];
        let last = !self
            .slots
            .iter()
            .enumerate()
            .any(|(i, s)| i != index && s.model == slot.model);
        slot.need.working_bytes + if last { slot.need.weights_bytes } else { 0 }
    }

    fn take(&mut self, caller: &str) {
        *self.held.entry(caller.to_string()).or_default() += 1;
        let seq = self.next_id();
        self.served.insert(caller.to_string(), seq);
    }

    fn give_back(&mut self, caller: &str) {
        if let Some(n) = self.held.get_mut(caller) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.held.remove(caller);
            }
        }
    }
}

struct Inner {
    config: EngineConfig,
    hooks: EngineHooks,
    state: Mutex<State>,
    changed: Condvar,
    compute_threads: usize,
}

/// The engine: opens sessions and keeps their threads, queues and memory in bounds. Cloning shares it.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine")
            .field("config", &self.inner.config)
            .finish_non_exhaustive()
    }
}

impl Engine {
    /// An engine with `config`; sizes the compute pool (once per process) and starts the idle unloader.
    pub fn new(config: EngineConfig, hooks: EngineHooks) -> Engine {
        let compute_threads = super::pool::init_compute_pool(config.threads);
        let inner = Arc::new(Inner {
            config,
            hooks,
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            compute_threads,
        });
        if inner.config.idle_unload_minutes > 0 {
            let weak = Arc::downgrade(&inner);
            let period = Duration::from_secs((inner.config.idle_unload_minutes * 60 / 4).clamp(1, 30));
            let _ = std::thread::Builder::new()
                .name("ml-idle-unload".to_string())
                .spawn(move || reaper(&weak, period));
        }
        Engine { inner }
    }

    pub fn config(&self) -> &EngineConfig {
        &self.inner.config
    }

    /// The compute threads in effect.
    pub fn compute_threads(&self) -> usize {
        self.inner.compute_threads
    }

    /// Opens a session of `spec` for `caller` (a call, a user: the key the fair share is by), waiting in the mode's
    /// queue when every thread is busy, and loading the model if no idle session of it is there. `options` are every
    /// call's defaults.
    pub fn open(&self, spec: &ModelSpec, caller: &str, options: serde_json::Value) -> Result<Session, SessionError> {
        let inner = &self.inner;
        let fail = |kind| SessionError::new(&spec.id, spec.mode, kind);
        if !inner.config.enabled {
            return Err(fail(ErrorKind::Config("the engine is off (ml@enabled)".to_string())));
        }
        if inner.config.isolation == Isolation::Worker {
            return Err(fail(ErrorKind::Config(
                "ml@isolation worker is not built yet; use in-process".to_string(),
            )));
        }
        let max = inner.config.max_concurrent.max(1);
        let mut st = inner.lock();
        if st.shutdown {
            return Err(fail(ErrorKind::Closed("the engine has shut down".to_string())));
        }
        if st.queued() > 0 || st.busy() + st.reserved >= max {
            st = inner.wait_turn(st, spec, caller).map_err(fail)?;
        }
        // A thread is ours from here: take a slot before the lock goes, or give the thread back.
        st.take(caller);
        let key = spec.key();
        if let Some(slot) = st
            .slots
            .iter_mut()
            .find(|s| !s.busy && s.key == key && s.link.as_ref().is_some_and(|l| !l.control.dead()))
        {
            slot.busy = true;
            slot.caller = Some(caller.to_string());
            let (id, link) = (slot.id, slot.link.clone().expect("an idle slot has a link"));
            return Ok(self.session(id, link, spec, caller, options));
        }
        if let Err(refusal) = inner.admit(&mut st, spec) {
            st.give_back(caller);
            inner.dispatch(&mut st);
            return Err(fail(ErrorKind::Admission(refusal)));
        }
        let id = st.next_id();
        st.slots.push(Slot {
            id,
            key,
            model: spec.id.clone(),
            mode: spec.mode,
            busy: true,
            caller: Some(caller.to_string()),
            last_used: Instant::now(),
            need: spec.need,
            link: None,
        });
        drop(st);
        let started = inner.spawn(spec);
        let mut st = inner.lock();
        match started {
            Ok(link) => {
                if let Some(slot) = st.slots.iter_mut().find(|s| s.id == id) {
                    slot.link = Some(link.clone());
                }
                drop(st);
                Ok(self.session(id, link, spec, caller, options))
            }
            Err(err) => {
                st.slots.retain(|s| s.id != id);
                st.give_back(caller);
                inner.dispatch(&mut st);
                Err(err)
            }
        }
    }

    fn session(&self, slot: u64, link: Link, spec: &ModelSpec, caller: &str, options: serde_json::Value) -> Session {
        Session {
            inner: Arc::clone(&self.inner),
            slot,
            link,
            model: spec.id.clone(),
            mode: spec.mode,
            caller: caller.to_string(),
            options,
            timeout: self.inner.config.call_timeout,
        }
    }

    /// Opens a session, makes one request and lets the session go (a gateway request, an embedding batch).
    pub fn run(&self, spec: &ModelSpec, caller: &str, request: Request) -> Result<Response, SessionError> {
        let session = self.open(spec, caller, serde_json::json!({}))?;
        session.call(request)
    }

    /// How a model with `need` would fit now (System's mark); `model` is its id, whose loaded weights are shared.
    pub fn fit(&self, model: &str, need: &Need) -> Fit {
        let st = self.inner.lock();
        let memory = (self.inner.hooks.memory)();
        let limit = self.inner.limit();
        let shared = st.slots.iter().any(|s| s.model == model);
        let need_now = if shared { need.working_bytes } else { need.total() };
        let ceiling = match (limit, memory.total_bytes) {
            (Some(l), Some(t)) => Some(l.min(t)),
            (l, t) => l.or(t),
        };
        if ceiling.is_some_and(|c| need.total() > c) {
            return Fit::TooLarge;
        }
        let free = match (memory.available_bytes, limit.map(|l| l.saturating_sub(st.held_bytes()))) {
            (Some(a), Some(l)) => Some(a.min(l)),
            (a, l) => a.or(l),
        };
        match free {
            Some(free) if need_now.saturating_mul(10) > free.saturating_mul(8) => Fit::Tight,
            _ => Fit::Fits,
        }
    }

    /// The models with sessions now.
    pub fn loaded(&self) -> Vec<LoadedModel> {
        let st = self.inner.lock();
        let mut models: BTreeMap<String, LoadedModel> = BTreeMap::new();
        for slot in &st.slots {
            let model = models.entry(slot.model.clone()).or_insert_with(|| LoadedModel {
                id: slot.model.clone(),
                mode: slot.mode,
                busy: 0,
                idle: 0,
                bytes: slot.need.weights_bytes,
            });
            if slot.busy {
                model.busy += 1;
            } else {
                model.idle += 1;
            }
            model.bytes = model.bytes.max(slot.need.weights_bytes);
            model.bytes += slot.need.working_bytes;
        }
        models.into_values().collect()
    }

    /// Callers waiting in `mode`'s queue.
    pub fn queued(&self, mode: Mode) -> usize {
        self.inner.lock().queues.get(&mode).map_or(0, VecDeque::len)
    }

    /// Unloads the idle sessions of `model` (System's Unload); a busy one stays until its caller lets it go. Answers
    /// how many were unloaded.
    pub fn unload(&self, model: &str) -> usize {
        let mut st = self.inner.lock();
        let before = st.slots.len();
        st.slots.retain(|s| s.busy || s.model != model);
        let gone = before - st.slots.len();
        self.inner.dispatch(&mut st);
        gone
    }

    /// Unloads the sessions idle since before `now` less `ml@idle-unload-minutes` (the unloader calls it).
    pub fn unload_idle(&self, now: Instant) -> usize {
        self.inner.reap(now)
    }

    /// Stops everything: idle sessions unload, running calls are interrupted, waiters are refused, no session opens.
    pub fn shutdown(&self) {
        let mut st = self.inner.lock();
        st.shutdown = true;
        st.slots.retain(|s| s.busy);
        for slot in &st.slots {
            if let Some(link) = &slot.link {
                link.control.kill();
            }
        }
        self.inner.changed.notify_all();
    }
}

fn reaper(weak: &Weak<Inner>, period: Duration) {
    loop {
        std::thread::sleep(period);
        let Some(inner) = weak.upgrade() else {
            return;
        };
        if inner.lock().shutdown {
            return;
        }
        inner.reap(Instant::now());
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn limit(&self) -> Option<u64> {
        (self.config.max_memory_mb > 0).then(|| self.config.max_memory_mb * MIB)
    }

    /// Waits in the mode's queue until a thread is granted, or refuses.
    fn wait_turn<'a>(
        &'a self,
        mut st: MutexGuard<'a, State>,
        spec: &ModelSpec,
        caller: &str,
    ) -> Result<MutexGuard<'a, State>, ErrorKind> {
        let depth = self.config.queue_depth.max(1);
        let share = self.config.caller_queue_share.max(1);
        let queue = st.queues.entry(spec.mode).or_default();
        let mine = queue.iter().filter(|w| w.caller == caller).count();
        if mine >= share {
            return Err(ErrorKind::Busy(format!(
                "'{caller}' already has {mine} waiting in the {} queue",
                spec.mode
            )));
        }
        if queue.len() >= depth {
            return Err(ErrorKind::Busy(format!(
                "the {} queue is full ({} waiting)",
                spec.mode,
                queue.len()
            )));
        }
        let id = st.next_id();
        st.queues.entry(spec.mode).or_default().push_back(Waiter {
            id,
            caller: caller.to_string(),
        });
        self.dispatch(&mut st);
        let deadline = Instant::now() + self.config.queue_timeout;
        loop {
            if st.granted.remove(&id) {
                st.reserved -= 1;
                return Ok(st);
            }
            let leave = |st: &mut State| {
                if let Some(queue) = st.queues.get_mut(&spec.mode) {
                    queue.retain(|w| w.id != id);
                }
            };
            if st.shutdown {
                leave(&mut st);
                return Err(ErrorKind::Closed("the engine has shut down".to_string()));
            }
            let now = Instant::now();
            if now >= deadline {
                leave(&mut st);
                return Err(ErrorKind::Busy(format!(
                    "waited {:.1} s in the {} queue",
                    self.config.queue_timeout.as_secs_f64(),
                    spec.mode
                )));
            }
            st = self
                .changed
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Grants free threads to waiters: the modes in turn, and in a mode the caller holding the fewest sessions, then
    /// the one served longest ago, then the first to arrive.
    fn dispatch(&self, st: &mut State) {
        let max = self.config.max_concurrent.max(1);
        let mut granted = false;
        while st.busy() + st.reserved < max && st.queued() > 0 {
            let modes: Vec<Mode> = Mode::ALL.to_vec();
            let Some(mode) = (0..modes.len())
                .map(|i| modes[(st.turn + i) % modes.len()])
                .find(|m| st.queues.get(m).is_some_and(|q| !q.is_empty()))
            else {
                break;
            };
            st.turn = (modes.iter().position(|m| *m == mode).unwrap_or(0) + 1) % modes.len();
            let queue = &st.queues[&mode];
            let pick = queue
                .iter()
                .enumerate()
                .min_by_key(|(order, w)| {
                    (
                        st.held.get(&w.caller).copied().unwrap_or(0),
                        st.served.get(&w.caller).copied().unwrap_or(0),
                        *order,
                    )
                })
                .map(|(order, _)| order);
            let Some(order) = pick else {
                break;
            };
            let waiter = st
                .queues
                .get_mut(&mode)
                .and_then(|q| q.remove(order))
                .expect("the waiter picked");
            st.granted.insert(waiter.id);
            st.reserved += 1;
            granted = true;
        }
        if granted {
            self.changed.notify_all();
        }
    }

    /// Admits `spec`, unloading idle sessions (least recently used first) for a thread or memory; refuses with the
    /// numbers when it cannot fit.
    fn admit(&self, st: &mut State, spec: &ModelSpec) -> Result<(), Refusal> {
        let max = self.config.max_concurrent.max(1);
        let limit = self.limit();
        let mut freed = 0u64;
        loop {
            let shared = st.slots.iter().any(|s| s.model == spec.id);
            let need_now = if shared {
                spec.need.working_bytes
            } else {
                spec.need.total()
            };
            let held = st.held_bytes();
            let available = (self.hooks.memory)().available_bytes;
            let threads_full = st.slots.len() >= max;
            let over_limit = limit.is_some_and(|l| held + need_now > l);
            let over_free = available.is_some_and(|a| need_now > a.saturating_add(freed));
            if !threads_full && !over_limit && !over_free {
                return Ok(());
            }
            let idle = st
                .slots
                .iter()
                .enumerate()
                .filter(|(_, s)| !s.busy)
                .min_by_key(|(_, s)| s.last_used)
                .map(|(i, _)| i);
            match idle {
                Some(index) => {
                    freed += st.frees(index);
                    st.slots.remove(index);
                }
                // Every slot is busy, so the thread count is within bounds; only memory can refuse.
                None if !over_limit && !over_free => return Ok(()),
                None => {
                    return Err(Refusal {
                        need: spec.need,
                        need_now,
                        available,
                        limit,
                        held,
                    })
                }
            }
        }
    }

    /// Starts a session thread for `spec` and waits for its load.
    fn spawn(&self, spec: &ModelSpec) -> Result<Link, SessionError> {
        let fail = |kind| SessionError::new(&spec.id, spec.mode, kind);
        let device = device::device(spec.device.unwrap_or(self.config.device))
            .map_err(|e| fail(ErrorKind::Config(e.to_string())))?;
        let heap = (self.config.heap_floor_mb * MIB).saturating_add(spec.need.total().saturating_mul(2));
        let control = Arc::new(Control::new(self.config.stop_grace));
        let (tx, inbox) = mpsc::channel();
        let (loaded_tx, loaded): (Sender<Result<(), SessionError>>, Receiver<_>) = mpsc::channel();
        let hook = Arc::clone(&self.hooks.logger);
        let model = spec.id.clone();
        let start = Start {
            model: spec.id.clone(),
            mode: spec.mode,
            script: spec.script.clone(),
            settings: spec.settings.clone(),
            dir: spec.dir.clone(),
            files: spec.files.clone(),
            device,
            heap_bytes: usize::try_from(heap).unwrap_or(usize::MAX),
            load_timeout: self.config.load_timeout,
            logger: Arc::new(move |level, text| hook(&model, level, text)),
        };
        let thread_control = Arc::clone(&control);
        std::thread::Builder::new()
            .name(format!("ml-{}", spec.id))
            .stack_size(worker::STACK)
            .spawn(move || worker::run(start, thread_control, loaded_tx, inbox))
            .map_err(|e| fail(ErrorKind::Load(format!("the session thread did not start: {e}"))))?;
        match loaded.recv() {
            Ok(Ok(())) => Ok(Link { tx, control }),
            Ok(Err(err)) => Err(err),
            Err(_) => Err(fail(ErrorKind::Load(
                "the session thread ended while loading".to_string(),
            ))),
        }
    }

    /// A session's caller let it go: it stays loaded and idle for the next caller of the model, unless it ended.
    fn release(&self, slot: u64, caller: &str) {
        let mut st = self.lock();
        st.give_back(caller);
        let keep = self.config.idle_unload_minutes > 0 && !st.shutdown;
        if let Some(index) = st.slots.iter().position(|s| s.id == slot) {
            let alive = st.slots[index]
                .link
                .as_ref()
                .is_some_and(|l| !l.control.dead() && l.tx.send(ToWorker::Release).is_ok());
            if alive && keep {
                let slot = &mut st.slots[index];
                slot.busy = false;
                slot.caller = None;
                slot.last_used = Instant::now();
            } else {
                st.slots.remove(index);
            }
        }
        self.dispatch(&mut st);
        self.changed.notify_all();
    }

    fn reap(&self, now: Instant) -> usize {
        let idle = Duration::from_secs(self.config.idle_unload_minutes * 60);
        let mut st = self.lock();
        let before = st.slots.len();
        st.slots
            .retain(|s| s.busy || now.saturating_duration_since(s.last_used) < idle);
        let gone = before - st.slots.len();
        if gone > 0 {
            self.dispatch(&mut st);
        }
        gone
    }
}

/// A model in use by one caller. Requests are served one at a time on its thread; letting it go (drop) keeps the model
/// loaded for the next caller.
pub struct Session {
    inner: Arc<Inner>,
    slot: u64,
    link: Link,
    model: String,
    mode: Mode,
    caller: String,
    options: serde_json::Value,
    timeout: Duration,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("model", &self.model)
            .field("mode", &self.mode)
            .field("caller", &self.caller)
            .finish_non_exhaustive()
    }
}

impl Session {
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

    /// Sends a request; chunks and the response come back on the [`Pending`].
    pub fn send(&self, request: Request) -> Pending {
        let (reply, rx) = mpsc::channel();
        let message = ToWorker::Call {
            request,
            options: self.options.clone(),
            timeout: self.timeout,
            reply: reply.clone(),
        };
        if self.link.tx.send(message).is_err() {
            let _ = reply.send(Event::Done(Err(SessionError::new(
                &self.model,
                self.mode,
                ErrorKind::Closed("its thread has ended".to_string()),
            ))));
        }
        Pending {
            rx,
            control: Arc::clone(&self.link.control),
            model: self.model.clone(),
            mode: self.mode,
            done: false,
        }
    }

    /// Sends a request and waits for its response, dropping any chunks.
    pub fn call(&self, request: Request) -> Result<Response, SessionError> {
        self.send(request).wait()
    }

    /// Stops the running call: its callbacks answer `false` from now on, and it is interrupted if it does not return
    /// within the engine's stop grace.
    pub fn stop(&self) {
        self.link.control.stop();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.inner.release(self.slot, &self.caller);
    }
}

/// A request in flight: its chunks, then its response.
pub struct Pending {
    rx: Receiver<Event>,
    control: Arc<Control>,
    model: String,
    mode: Mode,
    done: bool,
}

impl Pending {
    /// Stops the call (as [`Session::stop`]).
    pub fn stop(&self) {
        self.control.stop();
    }

    /// The response, after any chunks (dropped).
    pub fn wait(self) -> Result<Response, SessionError> {
        let model = self.model.clone();
        let mode = self.mode;
        for event in self {
            if let Event::Done(result) = event {
                return result;
            }
        }
        Err(SessionError::new(
            &model,
            mode,
            ErrorKind::Closed("no response".to_string()),
        ))
    }
}

impl Iterator for Pending {
    type Item = Event;

    /// The next chunk, then the response, then `None`.
    fn next(&mut self) -> Option<Event> {
        if self.done {
            return None;
        }
        let event = self.rx.recv().unwrap_or_else(|_| {
            Event::Done(Err(SessionError::new(
                &self.model,
                self.mode,
                ErrorKind::Closed("its thread ended during the call".to_string()),
            )))
        });
        if matches!(event, Event::Done(_)) {
            self.done = true;
        }
        Some(event)
    }
}
