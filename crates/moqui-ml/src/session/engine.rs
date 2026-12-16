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

//! The engine around sessions (plans/archive/Machine-Learning.md §2.1.4): how many session threads run, who waits and
//! who is served next, whether a model fits before it loads, and how long a loaded model stays.
//!
//! - **Threads.** At most `max_concurrent` session threads, busy or idle. A session counts as busy while a caller
//!   holds it, while it loads, and after its caller let it go until its thread has finished what it was running and
//!   given the model a fresh state (`reset(model)`, or `load` again); then it stays loaded, idle, for the next caller
//!   of the same model and script, and is unloaded after `idle_unload_minutes` (0: at once), or sooner when its
//!   thread or memory is wanted for another model.
//! - **Shared models.** A model whose settings say `batches` (Qwen4, whose script steps its calls together) is held by
//!   up to its `contexts` sessions at once on one thread: a caller joins its slot without a thread of its own, and past
//!   them waits for a place (the queue's timeout) rather than loading another copy. A session's stops reach its own
//!   calls alone, and the model is given a fresh state when the last session leaves (`session/batched.rs`).
//! - **Queues.** When every thread is busy, or the caller holds its share of them (`caller_session_share`), a caller
//!   waits in its mode's queue, of at most `queue_depth`, holding at most `caller_queue_share` places in it; past
//!   either, or after `queue_timeout`, it is refused as busy. When a thread frees, the modes take turns, and within a
//!   mode the caller holding the fewest sessions is served, then the one served longest ago, then the earliest.
//! - **Admission**, before a load: the model's need (its weights at the dtype it runs in and its working memory; only
//!   the working memory when a session of the same weights, dtype and device already holds them, which the weight
//!   cache shares: each session's runtime holds its loads until it is dropped, so a slot's weights are there for as
//!   long as the slot is, and go a moment after it with its thread) against the free memory less what loads under way
//!   will take, and `max_memory_mb` less what loaded models hold on the host. Idle sessions are unloaded to make room
//!   when that makes it fit; if it would not fit with them gone, none is unloaded and it is refused with the numbers.
//!   The free memory is read at admission, after any wait for a thread.
//! - **On a GPU** (plans/archive/ML-Helper.md H-6, closing plans/archive/ML-Burn-Engine.md §7's open item) the
//!   weights and the working memory are the GPU's: the need is measured at the dtype the script loads at there (the
//!   files' dtype rules, f32 for bf16 on a GPU without it: [`crate::store::need::LoadOn`]) and checked against the
//!   GPU's free memory ([`crate::device::gpu_memory`]) less what loads under way on it will take, while the host still
//!   covers the session's working memory (its script's heap, staging). An idle session on the same GPU unloaded for
//!   room counts as freed there. A GPU's weights do not count against `max_memory_mb`, which bounds the host.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::reply;
use super::worker::{self, Control, Start, ToWorker};
use super::{ErrorKind, Event, Mode, Request, Response, SessionError};
use crate::catalog::{extension, CatalogEntry, FileLoad};
use crate::device::{self, DeviceKind};
use crate::hardware::{self, Memory};
use crate::js::LogLevel;
use crate::store::need::{device_class, held_on, held_on_device, need_of_files_on, HeldOn, LoadOn, Need};
use crate::store::{mib, Store, StoreError};
use crate::tensor::Device;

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
/// max-concurrent max-memory-mb idle-unload-minutes device isolation/>` onto it; the rest have no conf attribute
/// yet.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub enabled: bool,
    /// `ml@models-location`, resolved by the caller (the runtime's `models/` by default).
    pub models_location: PathBuf,
    pub model_roots: Vec<PathBuf>,
    pub download: DownloadPolicy,
    /// Compute threads: rayon's global pool, which candle's matmul and the tokenizers run on; 0 is
    /// [`super::pool::default_threads`]. candle's element-wise operations run on candle's own threads instead, sized by
    /// `CANDLE_NUM_THREADS` (else `RAYON_NUM_THREADS`, else the physical cores), which only the environment sets.
    pub threads: usize,
    /// Session threads, busy or idle; 0 is `auto` ([`auto_concurrent`]: on a GPU two live legs' sessions per 16 GB of
    /// it and two more, at least 4; 4 on a CPU).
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
    /// Sessions one caller may hold at once; 0 is all but one of `max_concurrent` (all of one), so another caller
    /// always has a thread to wait for.
    pub caller_session_share: usize,
    /// How long a caller waits in a queue before it is refused as busy.
    pub queue_timeout: Duration,
    /// A call's deadline unless the session is given another.
    pub call_timeout: Duration,
    /// The deadline of `load` (the first read of the weights is in it), and of a release's reset.
    pub load_timeout: Duration,
    /// How long a stopped call has to return before it is interrupted.
    pub stop_grace: Duration,
    /// A session's script heap before its working memory: see [`script_heap_bytes`].
    pub heap_floor_mb: u64,
    /// `ml@map-weights`: a GGUF's CPU tensors mapped from the file rather than copied (weights/gguf.rs; on Unix only).
    pub map_weights: bool,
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
            caller_session_share: 0,
            queue_timeout: Duration::from_secs(60),
            call_timeout: Duration::from_secs(120),
            load_timeout: Duration::from_secs(600),
            stop_grace: Duration::from_secs(2),
            heap_floor_mb: 256,
            map_weights: true,
        }
    }
}

/// Logs a session's `ec.logger` lines with its model's id.
pub type ModelLogger = Arc<dyn Fn(&str, LogLevel, &str) + Send + Sync>;

/// What the engine asks of its host: where scripts log, and how much memory there is, on the host and on a GPU.
#[derive(Clone)]
pub struct EngineHooks {
    pub logger: ModelLogger,
    /// The host's memory now, with the bytes loaded models hold as mapped file pages ([`State::mapped_held`]) taken
    /// out of an available figure that counts the page cache as free ([`hardware::memory_less_mapped`]).
    pub memory: HostMemory,
    /// A GPU's memory now ([`device::gpu_memory`]; a test's own); `None` where it is not known.
    pub device_memory: DeviceMemory,
}

/// How the engine reads the host's memory ([`EngineHooks::memory`]), given the mapped bytes loaded models hold.
pub type HostMemory = Arc<dyn Fn(u64) -> Memory + Send + Sync>;

/// How the engine reads a GPU's memory ([`EngineHooks::device_memory`]).
pub type DeviceMemory = Arc<dyn Fn(&Device) -> Option<Memory> + Send + Sync>;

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
            memory: Arc::new(hardware::memory_less_mapped),
            device_memory: Arc::new(device::gpu_memory),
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
    /// For a script confirmed by an admin (a model added by hand, §2.3): the SHA-256 it was confirmed with. A script
    /// that differs is refused at every open, a warm session's included.
    pub script_sha256: Option<String>,
    /// The `conf` of its `load(weights, conf)`.
    pub settings: serde_json::Value,
    /// The model's directory; its files must stay inside it.
    pub dir: PathBuf,
    /// Its files relative to `dir`, as `load` gets them.
    pub files: Vec<String>,
    /// The catalog's SHA-256 of its files (relative path, hash), checked before the first load of each file's
    /// identity: a file copied in by hand is checked before it is used.
    pub file_sha256: Vec<(String, String)>,
    /// How the script loads the weight files the catalog says something of (`only`, `quantize: false`), for the need
    /// measured again after a download; the others take the entry's settings.
    pub file_loads: Vec<(String, FileLoad)>,
    pub need: Need,
    /// What the weights run at (`f32`, `f16`, `bf16`); part of what sessions share weights by.
    pub dtype: Option<String>,
    /// `None` is the engine's `device`.
    pub device: Option<DeviceKind>,
    /// Directories `ec.ml.require(name)` loads shared libraries from: the components' `ml/` (plans §2.1.3).
    pub lib_roots: Vec<PathBuf>,
}

impl ModelSpec {
    /// A catalog model in `store`, run by `script` (its `script` location resolved), its weights held `on`.
    pub fn from_catalog(
        entry: &CatalogEntry,
        store: &Store,
        script: PathBuf,
        on: HeldOn,
    ) -> Result<ModelSpec, StoreError> {
        moqui_ml_proto::types::ModelSpec::from_catalog(entry, store, script, on).map(ModelSpec::from)
    }

    /// Sessions are reused only for the same model, script, settings, device, dtype and files (a vision tower that came
    /// since).
    fn key(&self) -> String {
        format!(
            "{}\u{1}{}\u{1}{}\u{1}{:?}\u{1}{:?}\u{1}{:?}",
            self.id,
            self.script.display(),
            self.settings,
            self.device,
            self.dtype,
            self.files
        )
    }
}

/// How long an open with an affinity waits for its session to finish its last release.
const AFFINITY_WAIT: Duration = Duration::from_secs(2);

/// The affinities a session remembers, the most recent kept (a chat script keeps at most 16 conversations' caches).
const AFFINITIES_KEPT: usize = 64;

/// How often a waiting caller's [`OpenBounds::give_up`] is asked.
const GIVE_UP_POLL: Duration = Duration::from_millis(25);

/// The bounds of one [`Engine::open_bounded`]: how long the caller may wait in the queue, and when it stops waiting.
#[derive(Clone, Copy, Default)]
pub struct OpenBounds<'a> {
    /// At most this long in the queue, and never past `queue_timeout`; `None` is `queue_timeout`.
    pub wait: Option<Duration>,
    /// Asked while the caller waits; true stops the wait, refused as busy (a canceled call).
    pub give_up: Option<&'a (dyn Fn() -> bool + Sync)>,
    /// An idle session that last served this affinity is taken before another (a conversation's next turn goes where
    /// its key/value cache is kept, plans/archive/Machine-Learning.md §2.11). A session remembers the affinities of the
    /// opens it served (each only in the session that served it last), since one session keeps several conversations.
    pub affinity: Option<&'a str>,
}

impl fmt::Debug for OpenBounds<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenBounds")
            .field("wait", &self.wait)
            .field("give_up", &self.give_up.is_some())
            .field("affinity", &self.affinity)
            .finish()
    }
}

/// Why a model was not admitted: the numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub need: Need,
    /// What it needed now: its working memory alone when its weights were already loaded.
    pub need_now: u64,
    /// The free memory, less what loads under way will take.
    pub available: Option<u64>,
    /// `ml@max-memory-mb` in bytes.
    pub limit: Option<u64>,
    /// What loaded models hold.
    pub held: u64,
    /// The GPU it would load on, whose memory `need` is of; `None` on a CPU.
    pub gpu: Option<Box<OnGpu>>,
}

/// The GPU a load would be on (`cuda:0`), and its free memory less what loads under way there will take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OnGpu {
    pub device: String,
    pub available: Option<u64>,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.gpu {
            Some(gpu) => write!(f, "does not fit on {}", gpu.device)?,
            None => write!(f, "does not fit in memory")?,
        }
        write!(
            f,
            ": it needs {} ({} of weights and {} of working memory)",
            mib(self.need.total()),
            mib(self.need.weights_bytes),
            mib(self.need.working_bytes)
        )?;
        if self.need_now != self.need.total() {
            write!(f, ", {} now as its weights are loaded", mib(self.need_now))?;
        }
        if let Some(OnGpu {
            device,
            available: Some(available),
        }) = self.gpu.as_deref()
        {
            write!(f, "; {} of {device}'s memory is free", mib(*available))?;
        }
        if let Some(available) = self.available {
            match self.gpu {
                Some(_) => write!(f, "; {} of the host's memory is available", mib(available))?,
                None => write!(f, "; {} is available", mib(available))?,
            }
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

/// How a model would fit on this machine now (System's mark), from best to worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fit {
    Fits,
    /// It would take most of what is free, or only fit once other models are unloaded.
    Tight,
    /// More than the machine (or `ml@max-memory-mb`) has at all.
    TooLarge,
}

/// How a model would fit now, and where: the fit, the GPU it would load on (none for the CPU), its need there (at the
/// dtype it loads at), and that memory's free and total bytes; and what the figures do not see, when something
/// (`note`, none on candle's); for a model that places itself, its own plan at its
/// settings (`plan`, [`self_plan`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FitReport {
    pub fit: Fit,
    pub device: Option<String>,
    pub need: Need,
    pub free: Option<u64>,
    pub total: Option<u64>,
    pub note: Option<String>,
    pub plan: Option<moqui_ml_proto::types::PlanReport>,
}

/// A model with sessions, for System.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LoadedModel {
    pub id: String,
    pub mode: Mode,
    /// Held by a caller, loading, or finishing a release.
    pub busy: usize,
    pub idle: usize,
    /// Its weights once (per dtype and device) and each session's working memory.
    pub bytes: u64,
}

struct Slot {
    id: u64,
    key: String,
    /// The weights it shares: model, dtype and device.
    weights_key: String,
    model: String,
    mode: Mode,
    /// Held by a caller, loading, or releasing.
    busy: bool,
    loading: bool,
    releasing: bool,
    caller: Option<String>,
    last_used: Instant,
    need: Need,
    /// What its admission counted on the host (its working memory alone when its weights were already held, or when
    /// they are a GPU's).
    charged: u64,
    /// The GPU it holds its weights on (`cuda:0`), and what its admission counted there.
    gpu: Option<String>,
    gpu_charged: u64,
    /// What of its weights on the host are a file's pages ([`Placement::mapped`]).
    mapped: u64,
    control: Arc<Control>,
    /// `None` while it loads.
    tx: Option<Sender<ToWorker>>,
    /// The affinities of the opens it served (OpenBounds::affinity), the most recent last, at most
    /// [`AFFINITIES_KEPT`].
    affinities: VecDeque<String>,
    /// The sessions that may hold it at once, for a model whose script steps their calls together ([`batches`]); 0
    /// for one.
    capacity: usize,
    /// The sessions holding it.
    holders: usize,
}

impl Slot {
    fn reusable(&self, key: &str) -> bool {
        !self.busy && self.key == key && self.tx.is_some() && !self.control.dead() && !self.control.closed()
    }

    /// A slot of `key` that sessions share, alive and not giving its model a fresh state.
    fn shared(&self, key: &str) -> bool {
        self.capacity > 0 && self.key == key && !self.releasing && !self.control.dead() && !self.control.closed()
    }

    fn serves(&self, affinity: &str) -> bool {
        self.affinities.iter().any(|a| a == affinity)
    }
}

impl State {
    /// Slot `index` now serves `affinity` (the most recent), and no other slot does: the conversation's newest cache
    /// is the one this session will keep.
    fn serve(&mut self, index: usize, affinity: Option<&str>) {
        let Some(affinity) = affinity else { return };
        for (i, slot) in self.slots.iter_mut().enumerate() {
            slot.affinities.retain(|a| a != affinity);
            if i == index {
                slot.affinities.push_back(affinity.to_string());
                while slot.affinities.len() > AFFINITIES_KEPT {
                    slot.affinities.pop_front();
                }
            }
        }
    }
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

    fn holding(&self, caller: &str) -> usize {
        self.held.get(caller).copied().unwrap_or(0)
    }

    /// What the loaded models hold on the host, the slots `gone` left out: each set of weights on the CPU once, and
    /// every session's working memory (a GPU session's host part); and on the GPU `gpu`, each set of weights there
    /// once and its sessions' working memory.
    fn held(&self, gpu: Option<&str>, gone: &[usize]) -> (u64, u64) {
        let mut host_weights: HashMap<&str, u64> = HashMap::new();
        let mut gpu_weights: HashMap<&str, u64> = HashMap::new();
        let (mut host, mut on_gpu) = (0u64, 0u64);
        for (_, slot) in self.slots.iter().enumerate().filter(|(i, _)| !gone.contains(i)) {
            host = host.saturating_add(slot.need.working_bytes);
            let weights = match slot.gpu.as_deref() {
                None => &mut host_weights,
                Some(on) if Some(on) == gpu => {
                    on_gpu = on_gpu.saturating_add(slot.need.working_bytes);
                    &mut gpu_weights
                }
                Some(_) => continue,
            };
            let w = weights.entry(slot.weights_key.as_str()).or_default();
            *w = (*w).max(slot.need.weights_bytes);
        }
        let sum =
            |weights: HashMap<&str, u64>, start: u64| weights.values().fold(start, |sum, w| sum.saturating_add(*w));
        (sum(host_weights, host), sum(gpu_weights, on_gpu))
    }

    /// What loaded models hold on the host (what `max_memory_mb` bounds).
    fn host_held(&self) -> u64 {
        self.held(None, &[]).0
    }

    /// What loaded models hold on the host as a file's pages (a GGUF mapped on the CPU), each set of weights once.
    /// The system counts these pages available while they are in its page cache, and reclaims them under pressure, so
    /// a model loaded on that figure would push them out and leave the loaded model reading its weights from disk at
    /// each token: they are taken out of it, as weights in the process's own memory are by the system itself. A load
    /// under way is not in it: it is charged whole ([`Inner::admit`]'s `loading`).
    fn mapped_held(&self) -> u64 {
        let mut mapped: HashMap<&str, u64> = HashMap::new();
        for slot in self.slots.iter().filter(|s| !s.loading && s.mapped > 0) {
            let m = mapped.entry(slot.weights_key.as_str()).or_default();
            *m = (*m).max(slot.mapped);
        }
        mapped.values().fold(0u64, |sum, m| sum.saturating_add(*m))
    }

    /// What loads under way on the GPU `gpu` will take there.
    fn gpu_loading(&self, gpu: &str) -> u64 {
        self.slots
            .iter()
            .filter(|s| s.loading && s.gpu.as_deref() == Some(gpu))
            .fold(0, |sum, s| sum.saturating_add(s.gpu_charged))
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
    /// The engine has shut down (read without the lock by a session's send).
    shut: AtomicBool,
    workers: Arc<Workers>,
    /// The [`Engine`] handles: the last one dropped shuts the engine down. Counted apart from `Arc<Inner>`, which a
    /// session, a session thread and the idle unloader hold too.
    handles: AtomicUsize,
    /// What a spec needs on a GPU, by its key, the GPU and the need it came with ([`Inner::placement`]).
    gpu_needs: Mutex<HashMap<String, Need>>,
    /// What a model keeps on the host as its files' mapped pages, by its key and device ([`Inner::mapped_bytes`]).
    mapped_bytes: Mutex<HashMap<String, u64>>,
}

fn lock_map<T>(map: &Mutex<T>) -> MutexGuard<'_, T> {
    map.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The session threads still running, by their slots' ids, each until it has dropped its runtime and tensors and given
/// their memory back, so that a shutdown can wait for them: a thread still on a GPU when the process exits crashes it
/// on NVIDIA's Vulkan driver, and an engine opened next would load its weights beside the ones not yet freed
/// (plans/archive/ML-Burn-Engine.md §7). An unload waits for the threads it ended, and a load for those whose slots
/// went to make room for it: a free memory read before they are through (admission's, Qwen4's plan) counts their
/// models in.
#[derive(Default)]
struct Workers {
    live: Mutex<HashSet<u64>>,
    ended: Condvar,
}

impl Workers {
    fn live(&self) -> MutexGuard<'_, HashSet<u64>> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until no session thread runs, for at most `limit`; the threads still running.
    fn wait(&self, limit: Duration) -> usize {
        self.wait_while(limit, |live| !live.is_empty())
    }

    /// Waits until the threads of `slots` have ended, for at most `limit`.
    fn wait_for(&self, slots: &[u64], limit: Duration) {
        self.wait_while(limit, |live| slots.iter().any(|id| live.contains(id)));
    }

    /// Waits while `running` says so of the live threads, for at most `limit`; how many are live then.
    fn wait_while(&self, limit: Duration, running: impl Fn(&HashSet<u64>) -> bool) -> usize {
        let deadline = Instant::now() + limit;
        let mut live = self.live();
        while running(&live) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            live = self
                .ended
                .wait_timeout(live, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        live.len()
    }
}

/// Held by the thread of a slot (its id) for its whole run, the last thing it drops: it says the thread ended.
struct WorkerGuard(Arc<Workers>, u64);

impl WorkerGuard {
    fn new(workers: &Arc<Workers>, slot: u64) -> WorkerGuard {
        workers.live().insert(slot);
        WorkerGuard(Arc::clone(workers), slot)
    }
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        self.0.live().remove(&self.1);
        self.0.ended.notify_all();
    }
}

/// The engine: opens sessions and keeps their threads, queues and memory in bounds. Cloning shares it.
pub struct Engine {
    inner: Arc<Inner>,
}

impl Clone for Engine {
    fn clone(&self) -> Engine {
        self.inner.handles.fetch_add(1, Ordering::SeqCst);
        Engine {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine")
            .field("config", &self.inner.config)
            .finish_non_exhaustive()
    }
}

impl Engine {
    /// An engine with `config`; sizes the compute pool (once per process) and starts the idle unloader. A
    /// `max_concurrent` of 0 is computed from the device ([`auto_concurrent`]).
    pub fn new(config: EngineConfig, hooks: EngineHooks) -> Engine {
        let mut config = config;
        let compute_threads = super::pool::init_compute_pool(config.threads);
        // GPU kernels compiled once per machine, under the models (a resolved location: a relative one, the default a
        // test leaves, keeps no cache)
        if config.models_location.is_absolute() {
            let kernels = config.models_location.join(".kernels");
            crate::device::set_kernel_cache(&kernels);
            // auto meets a GPU that is not discrete alone: its probe against the CPU, on the pool just sized, says
            // whether auto takes it (plans/Candle-Vulkan.md VK4), before the session threads are sized for the device
            // auto takes
            if config.device == DeviceKind::Auto {
                crate::device::weigh_probed_gpu(&kernels);
            }
        }
        if config.max_concurrent == 0 {
            config.max_concurrent = auto_concurrent(&config, &hooks);
            tracing::info!(
                "ml@max-concurrent auto: {} session threads on this device",
                config.max_concurrent
            );
        }
        let inner = Arc::new(Inner {
            config,
            hooks,
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            compute_threads,
            shut: AtomicBool::new(false),
            workers: Arc::default(),
            handles: AtomicUsize::new(1),
            gpu_needs: Mutex::new(HashMap::new()),
            mapped_bytes: Mutex::new(HashMap::new()),
        });
        if inner.config.idle_unload_minutes > 0 {
            let weak = Arc::downgrade(&inner);
            let period = Duration::from_secs((inner.config.idle_unload_minutes.saturating_mul(15)).clamp(1, 30));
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
    /// queue when every thread is busy or the caller holds its share, and loading the model if no idle session of it
    /// is there. `options` are every call's defaults.
    pub fn open(&self, spec: &ModelSpec, caller: &str, options: serde_json::Value) -> Result<Session, SessionError> {
        self.open_bounded(spec, caller, options, OpenBounds::default())
    }

    /// [`Engine::open`] within `bounds`: a caller with a deadline waits in the queue at most until it (and never past
    /// `queue_timeout`), and one that is canceled stops waiting; either is refused as busy. A load once started runs
    /// to its end (within `load_timeout`), so the model is there for the next caller.
    pub fn open_bounded(
        &self,
        spec: &ModelSpec,
        caller: &str,
        options: serde_json::Value,
        bounds: OpenBounds<'_>,
    ) -> Result<Session, SessionError> {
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
        let key = spec.key();
        if let Err(kind) = confirmed(spec) {
            // The idle sessions of a script that changed are not reused either.
            let mut st = inner.lock();
            st.slots.retain(|s| s.busy || s.key != key);
            return Err(fail(kind));
        }
        // the device first (an explicit one that does not open is a configuration error, `auto` falls back to the
        // CPU), so the need is measured at the dtype the weights load at there
        let kind = inner.device_kind(spec);
        let device = inner.session_device(spec).map_err(|e| {
            let set_by = if spec.device.is_some() {
                "its own device setting"
            } else {
                "ml@device"
            };
            fail(ErrorKind::Config(format!(
                "it is set to run on {} ({set_by}), which does not open here, and a model set to a device does not \
                 move to another: {e}",
                kind.name()
            )))
        })?;
        let place = inner.placement(spec, &device);
        let need = place.need;
        let weights_key = inner.weights_key(spec);
        let max = inner.config.max_concurrent.max(1);
        let mut st = inner.lock();
        if st.shutdown {
            return Err(fail(ErrorKind::Closed("the engine has shut down".to_string())));
        }
        // A conversation's session still giving its model a fresh state after the last call is waited for (briefly),
        // not passed over for a new one without its cache.
        if let Some(affinity) = bounds.affinity {
            let until = Instant::now() + AFFINITY_WAIT;
            let releasing = |st: &State| {
                st.slots.iter().any(|s| {
                    s.key == key && s.releasing && s.serves(affinity) && !s.control.dead() && !s.control.closed()
                })
            };
            while releasing(&st) {
                let now = Instant::now();
                if now >= until {
                    break;
                }
                st = inner
                    .changed
                    .wait_timeout(st, until - now)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
        let capacity = batches(spec);
        // the shared slot checked again after a turn in the queue: another open may have loaded the model meanwhile
        loop {
            if capacity > 0 {
                // A model sessions share: join its busy slot (no thread of its own), waiting while it loads, is full or
                // gives its model a fresh state; an idle one is taken as a slot is, and only with none is one loaded.
                let limit = bounds
                    .wait
                    .map_or(inner.config.queue_timeout, |wait| wait.min(inner.config.queue_timeout));
                let until = Instant::now() + limit;
                loop {
                    let busy_one = st.slots.iter().position(|s| s.shared(&key) && s.busy);
                    let releasing = st
                        .slots
                        .iter()
                        .any(|s| s.capacity > 0 && s.key == key && s.releasing && !s.control.dead());
                    match busy_one {
                        // the loaded model's own capacity: its script's, where its plan chose it
                        Some(index)
                            if st.slots[index].tx.is_some() && st.slots[index].holders < st.slots[index].capacity =>
                        {
                            st.take(caller);
                            let slot = &mut st.slots[index];
                            slot.holders += 1;
                            slot.caller = Some(caller.to_string());
                            let (id, tx, control) =
                                (slot.id, slot.tx.clone().expect("loaded"), Arc::clone(&slot.control));
                            return Ok(self.session(id, tx, control, spec, caller, options));
                        }
                        None if !releasing => break,
                        _ => {}
                    }
                    if st.shutdown {
                        return Err(fail(ErrorKind::Closed("the engine has shut down".to_string())));
                    }
                    if bounds.give_up.is_some_and(|give_up| give_up()) {
                        return Err(fail(ErrorKind::Busy(format!(
                            "the caller stopped waiting for a place on {}",
                            spec.id
                        ))));
                    }
                    let now = Instant::now();
                    if now >= until {
                        let shared = st.slots.iter().find(|s| s.shared(&key));
                        let places = shared.map_or(capacity, |s| s.capacity);
                        let loading = if shared.is_some_and(|s| s.tx.is_none()) {
                            " while it loads"
                        } else {
                            ""
                        };
                        return Err(fail(ErrorKind::Busy(format!(
                            "waited {:.1} s for a place among {}'s {places} sessions{loading}",
                            limit.as_secs_f64(),
                            spec.id
                        ))));
                    }
                    st = inner
                        .changed
                        .wait_timeout(st, (until - now).min(GIVE_UP_POLL))
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            }
            if st.queued() > 0 || st.busy() + st.reserved >= max || st.holding(caller) >= inner.session_share() {
                st = inner.wait_turn(st, spec, caller, &bounds).map_err(fail)?;
                let loaded_meanwhile = capacity > 0 && st.slots.iter().any(|s| s.shared(&key) && s.busy);
                if loaded_meanwhile {
                    // join it rather than load a copy: the turn goes to the next waiter
                    inner.dispatch(&mut st);
                    continue;
                }
            }
            break;
        }
        // A thread is ours from here: take a slot before the lock goes, or give the thread back.
        st.take(caller);
        let affine = bounds
            .affinity
            .and_then(|a| st.slots.iter().position(|s| s.reusable(&key) && s.serves(a)));
        let reuse = affine.or_else(|| st.slots.iter().position(|s| s.reusable(&key)));
        if let Some(index) = reuse {
            st.serve(index, bounds.affinity);
            let slot = &mut st.slots[index];
            slot.busy = true;
            slot.holders = 1;
            slot.caller = Some(caller.to_string());
            let (id, tx, control) = (slot.id, slot.tx.clone().expect("reusable"), Arc::clone(&slot.control));
            return Ok(self.session(id, tx, control, spec, caller, options));
        }
        let (charged, gpu_charged) = match inner.admit(&mut st, &place, &device, &weights_key) {
            Ok(charged) => charged,
            Err(refusal) => {
                st.give_back(caller);
                inner.dispatch(&mut st);
                return Err(fail(ErrorKind::Admission(refusal)));
            }
        };
        let id = st.next_id();
        let control = Arc::new(Control::new(inner.config.stop_grace));
        st.slots.push(Slot {
            id,
            key,
            weights_key,
            model: spec.id.clone(),
            mode: spec.mode,
            busy: true,
            loading: true,
            releasing: false,
            caller: Some(caller.to_string()),
            last_used: Instant::now(),
            need,
            charged,
            gpu: place.gpu.clone(),
            gpu_charged,
            mapped: place.mapped,
            control: Arc::clone(&control),
            tx: None,
            affinities: VecDeque::new(),
            capacity,
            holders: 1,
        });
        let index = st.slots.len() - 1;
        st.serve(index, bounds.affinity);
        // the threads of slots that went (idle ones unloaded for this load's room among them)
        let mut leaving: Vec<u64> = inner.workers.live().iter().copied().collect();
        leaving.retain(|live| !st.slots.iter().any(|s| s.id == *live));
        drop(st);
        // on Metal what it maps is the GPU's, whose figure counts it (device::gpu_memory)
        let maps_on_host = !device.is_metal();
        let started = Inner::spawn(inner, spec, id, Arc::clone(&control), &need, device, leaving);
        let mut st = inner.lock();
        match started {
            Ok((tx, made)) => {
                if let Some(slot) = st.slots.iter_mut().find(|s| s.id == id) {
                    slot.tx = Some(tx.clone());
                    slot.loading = false;
                    // a shared model holds the sessions its script says once loaded (1 until then, with none set)
                    if slot.capacity > 0 {
                        slot.capacity = made.places.max(1);
                    }
                    // what it mapped by the plan it loaded with, over the estimate made before the load
                    if let Some(mapped) = made.mapped_bytes.filter(|_| maps_on_host) {
                        slot.mapped = mapped;
                    }
                }
                // sessions waiting to share it
                inner.changed.notify_all();
                drop(st);
                Ok(self.session(id, tx, control, spec, caller, options))
            }
            Err(err) => {
                st.slots.retain(|s| s.id != id);
                st.give_back(caller);
                inner.dispatch(&mut st);
                inner.changed.notify_all();
                Err(err)
            }
        }
    }

    fn session(
        &self,
        slot: u64,
        tx: Sender<ToWorker>,
        control: Arc<Control>,
        spec: &ModelSpec,
        caller: &str,
        options: serde_json::Value,
    ) -> Session {
        Session {
            inner: Arc::clone(&self.inner),
            slot,
            tx,
            control,
            model: spec.id.clone(),
            mode: spec.mode,
            caller: caller.to_string(),
            options,
            timeout: self.inner.config.call_timeout,
            last_seq: AtomicU64::new(0),
            shared: batches(spec) > 0,
            sent: Mutex::new(Vec::new()),
        }
    }

    /// Opens a session, makes one request and lets the session go (a gateway request, an embedding batch).
    pub fn run(&self, spec: &ModelSpec, caller: &str, request: Request) -> Result<Response, SessionError> {
        let session = self.open(spec, caller, serde_json::json!({}))?;
        session.call(request)
    }

    /// The host's memory as admission reads it: its available figure less the mapped weights of loaded models where it
    /// counts them free ([`EngineHooks::memory`]).
    pub fn host_memory(&self) -> Memory {
        let mapped = self.inner.lock().mapped_held();
        (self.inner.hooks.memory)(mapped)
    }

    /// How a model with `need` would fit now (System's mark); `model` is its id, whose loaded weights are shared.
    pub fn fit(&self, model: &str, need: &Need) -> Fit {
        let st = self.inner.lock();
        let memory = (self.inner.hooks.memory)(st.mapped_held());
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
        let free = match (memory.available_bytes, limit.map(|l| l.saturating_sub(st.host_held()))) {
            (Some(a), Some(l)) => Some(a.min(l)),
            (a, l) => a.or(l),
        };
        match free {
            Some(free) if need_now.saturating_mul(10) > free.saturating_mul(8) => Fit::Tight,
            _ => Fit::Fits,
        }
    }

    /// How `spec` would fit now and where (System's mark with its budget): on the GPU it would load on, its need at the
    /// dtype it loads at there against that GPU's free memory less loads under way (and the host's for its working
    /// memory); on the CPU, [`Engine::fit`]. A device that does not open answers as the CPU would, with no device.
    pub fn fit_spec(&self, spec: &ModelSpec) -> FitReport {
        let inner = &self.inner;
        let host = |need: Need| {
            // the figure admission reads: less the mapped weights of loaded models
            let mapped = inner.lock().mapped_held();
            let memory = (inner.hooks.memory)(mapped);
            FitReport {
                fit: self.fit(&spec.id, &need),
                device: None,
                need,
                free: memory.available_bytes,
                total: memory.total_bytes,
                note: None,
                plan: None,
            }
        };
        let Ok(device) = inner.session_device(spec) else {
            return host(spec.need);
        };
        let place = inner.placement(spec, &device);
        if places_itself(spec) {
            // its own plan, while it is not loaded (loaded, the device's free memory no longer has it in)
            let key = spec.key();
            let loaded = inner.lock().slots.iter().any(|s| s.key == key);
            let mut report = host(place.need);
            report.plan = (!loaded).then(|| self_plan(spec, &device)).flatten();
            if report.plan.as_ref().is_some_and(|plan| plan.refused.is_some()) {
                report.fit = Fit::TooLarge;
            }
            return report;
        }
        let Some(gpu) = place.gpu else {
            return host(place.need);
        };
        let memory = (inner.hooks.device_memory)(&device);
        let memory = memory.unwrap_or_default();
        let weights_key = inner.weights_key(spec);
        let st = inner.lock();
        let shared = st.slots.iter().any(|s| s.weights_key == weights_key);
        let need_now = if shared {
            place.need.working_bytes
        } else {
            place.need.total()
        };
        let free = memory
            .available_bytes
            .map(|free| free.saturating_sub(st.gpu_loading(&gpu)));
        drop(st);
        let on_gpu = gpu_fit(place.need.total(), need_now, free, memory.total_bytes);
        let on_host = self.fit(
            &spec.id,
            &Need {
                weights_bytes: 0,
                ..place.need
            },
        );
        FitReport {
            fit: on_gpu.max(on_host),
            device: Some(gpu),
            need: place.need,
            free,
            total: memory.total_bytes,
            note: None,
            plan: None,
        }
    }

    /// The memory of the device `kind` now, as a session there opens it, when it is a GPU that opens (the helper's
    /// status).
    pub fn device_memory(&self, kind: DeviceKind) -> Option<Memory> {
        let device = device::device(kind).ok()?;
        if device.is_cpu() {
            return None;
        }
        (self.inner.hooks.device_memory)(&device)
    }

    /// The models with sessions now.
    pub fn loaded(&self) -> Vec<LoadedModel> {
        let st = self.inner.lock();
        let mut models: BTreeMap<String, LoadedModel> = BTreeMap::new();
        let mut weights: HashMap<&str, u64> = HashMap::new();
        for slot in &st.slots {
            let model = models.entry(slot.model.clone()).or_insert_with(|| LoadedModel {
                id: slot.model.clone(),
                mode: slot.mode,
                busy: 0,
                idle: 0,
                bytes: 0,
            });
            if slot.busy {
                model.busy += 1;
            } else {
                model.idle += 1;
            }
            let counted = weights.entry(slot.weights_key.as_str()).or_default();
            if *counted < slot.need.weights_bytes {
                model.bytes += slot.need.weights_bytes - *counted;
                *counted = slot.need.weights_bytes;
            }
            model.bytes += slot.need.working_bytes;
        }
        models.into_values().collect()
    }

    /// Callers waiting in `mode`'s queue.
    pub fn queued(&self, mode: Mode) -> usize {
        self.inner.lock().queues.get(&mode).map_or(0, VecDeque::len)
    }

    /// Unloads the idle sessions of `model` (System's Unload); a busy one stays until its caller lets it go and its
    /// model has a fresh state. Waits for their memory to be given back (for at most `stop_grace`; a tenth of
    /// a second or so for a model that fills two GPUs). Answers how many were unloaded.
    pub fn unload(&self, model: &str) -> usize {
        let mut st = self.inner.lock();
        let mut gone = Vec::new();
        st.slots.retain(|s| {
            let stays = s.busy || s.model != model;
            if !stays {
                gone.push(s.id);
            }
            stays
        });
        self.inner.dispatch(&mut st);
        drop(st);
        self.inner.workers.wait_for(&gone, self.inner.config.stop_grace);
        gone.len()
    }

    /// Unloads the sessions idle since before `now` less `ml@idle-unload-minutes` (the unloader calls it).
    pub fn unload_idle(&self, now: Instant) -> usize {
        self.inner.reap(now)
    }

    /// Stops everything: idle sessions unload; running calls, loads and every later call on an open session are
    /// interrupted or refused; waiters are refused; no session opens. Then waits, for at most twice `stop_grace`, for
    /// the session threads to end and free what they hold (one a caller still holds a session of ends when it lets
    /// the session go); those still running are logged.
    pub fn shutdown(&self) {
        self.inner.shut.store(true, Ordering::SeqCst);
        {
            let mut st = self.inner.lock();
            st.shutdown = true;
            st.slots.retain(|s| s.busy);
            for slot in &st.slots {
                slot.control.kill();
            }
            self.inner.changed.notify_all();
        }
        let limit = self.inner.config.stop_grace.saturating_mul(2);
        let left = self.inner.workers.wait(limit);
        if left > 0 {
            tracing::warn!(
                "the built-in engine shut down with {left} session thread(s) still running after {:.1} s",
                limit.as_secs_f64()
            );
        }
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;

#[cfg(test)]
impl Engine {
    /// The session threads still running, read through a handle that outlives the engine: waiting at most `limit`
    /// for them to end.
    pub(super) fn live_workers(&self) -> impl Fn(Duration) -> usize {
        let workers = Arc::clone(&self.inner.workers);
        move |limit| workers.wait(limit)
    }
}

impl Drop for Engine {
    /// The last handle shuts the engine down (and waits for its threads) when no caller holds a session; one still
    /// held keeps the engine running for it, and the engine's threads end, unwaited, as their sessions are let go.
    fn drop(&mut self) {
        if self.inner.handles.fetch_sub(1, Ordering::SeqCst) != 1 || self.inner.shut.load(Ordering::SeqCst) {
            return;
        }
        let held = self.inner.lock().slots.iter().any(|s| s.caller.is_some());
        if !held {
            self.shutdown();
        }
    }
}

/// `ml@max-concurrent` `auto`: on a GPU the sessions of its live legs ([`legs_per_gpu`], two each) and two more for
/// other callers, at least the default 4; 4 on a CPU.
fn auto_concurrent(config: &EngineConfig, hooks: &EngineHooks) -> usize {
    const DEFAULT: usize = 4;
    let total = device::device(config.device)
        .ok()
        .filter(|device| !device.is_cpu())
        .and_then(|device| (hooks.device_memory)(&device))
        .and_then(|memory| memory.total_bytes);
    total.map_or(DEFAULT, |total| {
        (hardware::legs_per_gpu(total).saturating_mul(2) + 2).max(DEFAULT)
    })
}

/// How a need of `total` bytes (`need_now` with its weights already there) fits a GPU with `free` of `total_bytes`:
/// past its whole memory too large, past 80% of what is free tight.
fn gpu_fit(total: u64, need_now: u64, free: Option<u64>, total_bytes: Option<u64>) -> Fit {
    if total_bytes.is_some_and(|t| total > t) {
        return Fit::TooLarge;
    }
    match free {
        Some(free) if need_now.saturating_mul(10) > free.saturating_mul(8) => Fit::Tight,
        _ => Fit::Fits,
    }
}

/// Where a session's need is held: on a GPU the weights and working memory are the GPU's, and the host keeps the
/// working memory (the script's heap, staging); on the CPU all of it is the host's.
#[derive(Debug, Clone)]
struct Placement {
    /// The GPU's name (`cuda:0`); `None` for the CPU.
    gpu: Option<String>,
    /// The weights at the dtype they load at there, and the working memory.
    need: Need,
    /// What of the weights the host holds as a file's pages, not the process's own memory: a GGUF's on the CPU, which
    /// the loader maps (weights/gguf.rs), and the experts a model that places itself keeps in RAM (Qwen4's, mapped
    /// from its body). Its quantized blocks are the file's; the repacked tiles built beside them at the first multiply
    /// are not counted, as they were not before the blocks were mapped.
    mapped: u64,
}

impl Placement {
    /// What the host and the GPU take of `need_now` (the whole need, or the working memory alone when the weights are
    /// there already).
    fn split(&self, need_now: u64) -> (u64, u64) {
        match self.gpu {
            Some(_) => (self.need.working_bytes.min(need_now), need_now),
            None => (need_now, 0),
        }
    }
}

/// How a load stands against the threads and the memory ([`Inner::admit`]).
#[derive(Debug, Clone)]
struct Check {
    need_now: u64,
    host_now: u64,
    gpu_now: u64,
    /// What loaded models hold on the host.
    held: u64,
    available: Option<u64>,
    device_available: Option<u64>,
    threads_full: bool,
    over_limit: bool,
    over_free: bool,
    over_gpu: bool,
}

impl Check {
    fn fits(&self) -> bool {
        !self.threads_full && !self.over_limit && !self.over_free && !self.over_gpu
    }
}

/// A session's heap cap: `heap_floor_mb` plus the model's working memory (its catalog entry's, or a quarter of its
/// weights when it has none). The weights are not in it: tensors of a loaded, shared state dict declare no bytes to
/// the collector (admission accounts for them), while the tensors a script makes as it computes do count toward the
/// cap as the runtime's external bytes, and they are what the working memory is.
pub(super) fn script_heap_bytes(heap_floor_mb: u64, need: &Need) -> u64 {
    heap_floor_mb.saturating_mul(MIB).saturating_add(working_of(need))
}

/// A session's working memory: the model's own, or a quarter of its weights when it has none.
fn working_of(need: &Need) -> u64 {
    if need.working_bytes > 0 {
        need.working_bytes
    } else {
        need.weights_bytes / 4
    }
}

/// Whether `spec`'s model places itself (its settings' `places_itself`, the catalog's: Qwen4, over the GPUs and the
/// RAM by its own plan, which reads their free memory and refuses a load that does not fit). Admission then charges the
/// host its working memory alone, the RAM it is given for its experts and caches there, and the RAM it may park
/// conversations in (its `parked_mb`), and leaves the GPUs to it.
fn places_itself(spec: &ModelSpec) -> bool {
    spec.settings.get("places_itself").and_then(serde_json::Value::as_bool) == Some(true)
}

/// The bytes of the quantized tensors of `spec`'s GGUF files, which a load on the CPU maps rather than copies
/// (weights/gguf.rs; its f32, f16 and bf16 tensors are dequantized into memory of its own); `None` when a header does
/// not read (a file not there yet).
fn gguf_quantized_bytes(spec: &ModelSpec) -> Option<u64> {
    let mut total = 0u64;
    for file in spec.files.iter().filter(|f| extension(f) == "gguf") {
        total = total.saturating_add(crate::weights::gguf::quantized_bytes(&spec.dir.join(file))?);
    }
    Some(total)
}

/// The sessions that share one loaded model of `spec` at once, before it loads: its settings' `contexts` (1, a whole
/// number however written) where they say `batches` (Qwen4: the script steps every running call's tokens together,
/// `start` and `step`), else 0, a session each. Once loaded, its slot holds what its model says
/// (`worker::places_of`: with no `contexts` set, the number Qwen4's plan chose at its load).
pub(super) fn batches(spec: &ModelSpec) -> usize {
    if spec.settings.get("batches").and_then(serde_json::Value::as_bool) != Some(true) {
        return 0;
    }
    spec.settings
        .get("contexts")
        .and_then(serde_json::Value::as_f64)
        .filter(|n| n.is_finite() && n.fract() == 0.0 && *n >= 1.0)
        .map_or(1, |n| n as usize)
}

/// The plan of a model that places itself on `device` at its settings, where the engine has its planner: Qwen4's
/// (`ml/qwen4.js`, [`crate::ops::qwen4::preview`]). `None` for another model, or one whose files are not its own.
pub(super) fn self_plan(spec: &ModelSpec, device: &Device) -> Option<moqui_ml_proto::types::PlanReport> {
    if !places_itself(spec) || spec.script.file_name().and_then(|name| name.to_str()) != Some("qwen4.js") {
        return None;
    }
    crate::ops::qwen4::preview::report_of(&spec.dir, &spec.files, &spec.settings, &device::device_name(device))
}

/// The host bytes `spec`'s settings give it for parked conversations (`parked_mb`).
fn parked_bytes(spec: &ModelSpec) -> u64 {
    setting_mb(spec, "parked_mb")
}

/// The host bytes a MiB setting of `spec`'s gives it (`parked_mb`, Qwen4's engram row cache `engram_cache_mb`), 0 when
/// it has none.
fn setting_mb(spec: &ModelSpec, key: &str) -> u64 {
    spec.settings
        .get(key)
        .and_then(serde_json::Value::as_f64)
        .filter(|mb| mb.is_finite())
        .map_or(0, |mb| (mb.max(0.0) as u64) * MIB)
}

/// A confirmed script must still be the one confirmed.
fn confirmed(spec: &ModelSpec) -> Result<(), ErrorKind> {
    let Some(expected) = &spec.script_sha256 else {
        return Ok(());
    };
    let shown = spec.script.display();
    let bytes = std::fs::read(&spec.script).map_err(|e| ErrorKind::Load(format!("{shown}: {e}")))?;
    let actual = worker::sha256_hex(&bytes);
    if actual.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(ErrorKind::Load(format!(
            "{shown}: the script changed since it was confirmed (SHA-256 {actual}, confirmed {expected}); confirm it \
             again"
        )))
    }
}

fn reaper(weak: &Weak<Inner>, period: Duration) {
    loop {
        std::thread::sleep(period);
        let Some(inner) = weak.upgrade() else {
            return;
        };
        if inner.shut.load(Ordering::SeqCst) {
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
        (self.config.max_memory_mb > 0).then(|| self.config.max_memory_mb.saturating_mul(MIB))
    }

    fn session_share(&self) -> usize {
        let max = self.config.max_concurrent.max(1);
        match self.config.caller_session_share {
            0 => (max - 1).max(1),
            n => n,
        }
    }

    fn device_kind(&self, spec: &ModelSpec) -> DeviceKind {
        spec.device.unwrap_or(self.config.device)
    }

    fn weights_key(&self, spec: &ModelSpec) -> String {
        format!("{}\u{1}{:?}\u{1}{:?}", spec.id, spec.dtype, self.device_kind(spec))
    }

    /// The device a session of `spec` opens.
    fn session_device(&self, spec: &ModelSpec) -> crate::error::Result<Device> {
        device::device(self.device_kind(spec))
    }

    /// Where `spec` is held on `device` and what it needs there: on a GPU measured from its files at the dtype each
    /// loads at there (kept per spec and device, as the files are read only for that), else
    /// [`Inner::effective_need`].
    fn placement(&self, spec: &ModelSpec, device: &Device) -> Placement {
        if places_itself(spec) {
            return Placement {
                gpu: None,
                need: Need {
                    weights_bytes: 0,
                    working_bytes: working_of(&spec.need) + parked_bytes(spec) + setting_mb(spec, "engram_cache_mb"),
                    exact: true,
                },
                mapped: self.mapped_bytes(spec, device),
            };
        }
        if device.is_cpu() {
            let need = self.effective_need(spec, None);
            return Placement {
                gpu: None,
                need,
                mapped: self.mapped_bytes(spec, device),
            };
        }
        let gpu = device::device_name(device);
        let key = format!("{}\u{1}{gpu}\u{1}{:?}", spec.key(), spec.need);
        if let Some(need) = lock_map(&self.gpu_needs).get(&key) {
            return Placement {
                gpu: Some(gpu),
                need: *need,
                mapped: 0,
            };
        }
        let class = DeviceKind::parse(&gpu)
            .ok()
            .and_then(|kind| device_class(kind, device::is_integrated_gpu(device)));
        let on = LoadOn {
            held: held_on_device(device),
            class,
            bf16: device.supports_bf16(),
        };
        // kept only when measured: files not here or not read yet are measured again at the next open
        let need = match self.measured_need(spec, Some(on)) {
            Some(need) => {
                lock_map(&self.gpu_needs).insert(key, need);
                need
            }
            None => spec.need,
        };
        Placement {
            gpu: Some(gpu),
            need,
            mapped: 0,
        }
    }

    /// What `spec` keeps on the host as its files' mapped pages when it loads on `device`, the CPU (none on another,
    /// whose tensors are read and uploaded): a GGUF's quantized tensors ([`gguf_quantized_bytes`]); for a model that
    /// places itself (Qwen4) on the CPU every quantized tensor of its body but `token_embd.weight` (read by row, as the
    /// engram is, not mapped; its MTP block is counted whether its settings load it or not), beside a GPU the experts
    /// its plan leaves in RAM. Nothing where mapping is off (`ml@map-weights`, a system other than Unix). The x86 and
    /// arm64 repacks of a 2-D matrix leave its blocks read once and evictable, yet they are counted, as the copied
    /// blocks were before mapping; the experts are read from their blocks on every CPU (moe_swiglu_cpu,
    /// indexed_matmul_t), never packed. A loaded model that says what it mapped (Qwen4's `mapped_bytes`, by the plan
    /// it loaded with) sets its slot's figure in place of this estimate.
    ///
    /// Read from the files' headers once for the spec's key, its need (which a file of another size changes) and its
    /// files' hashes, and the device, and kept for the engine's life; a self-placed model's estimate is its first
    /// plan's, which a plan made again at its load (against the GPUs' free memory then) may change.
    fn mapped_bytes(&self, spec: &ModelSpec, device: &Device) -> u64 {
        if !crate::weights::gguf::maps(self.config.map_weights) {
            return 0;
        }
        if !places_itself(spec) && !device.is_cpu() {
            return 0;
        }
        let key = format!(
            "{}\u{1}{}\u{1}{:?}\u{1}{:?}",
            spec.key(),
            device::device_name(device),
            spec.need,
            spec.file_sha256
        );
        if let Some(mapped) = lock_map(&self.mapped_bytes).get(&key) {
            return *mapped;
        }
        let mapped = if !places_itself(spec) {
            gguf_quantized_bytes(spec)
        } else if device.is_cpu() {
            crate::ops::qwen4::preview::body_of(&spec.dir, &spec.files, &spec.settings)
                .and_then(|body| moqui_ml_meta::store::gguf::quantized_bytes_except(&body, &["token_embd.weight"]))
        } else {
            self_plan(spec, device)
                .filter(|plan| plan.refused.is_none())
                .map(|plan| plan.host_experts)
        };
        // kept only when the files read: one not there yet is read again at the next open
        let Some(mapped) = mapped else { return 0 };
        lock_map(&self.mapped_bytes).insert(key, mapped);
        mapped
    }

    /// The spec's need, measured from the weight files when the spec's was an estimate (made before a fetch) or the
    /// weights load on a GPU (`on`: the server's figure does not know the GPU's class or dtypes); else its own.
    fn effective_need(&self, spec: &ModelSpec, gpu: Option<LoadOn<'_>>) -> Need {
        if spec.need.exact && gpu.is_none() {
            return spec.need;
        }
        self.measured_need(spec, gpu).unwrap_or(spec.need)
    }

    /// The spec's need measured from its weight files (on the GPU `gpu`, else as the engine holds them); `None` when
    /// they are not all here or do not read.
    fn measured_need(&self, spec: &ModelSpec, gpu: Option<LoadOn<'_>>) -> Option<Need> {
        let load = |f: &String| {
            let found = spec.file_loads.iter().find(|(path, _)| path == f);
            found.map(|(_, load)| load.clone()).unwrap_or_default()
        };
        let files: Vec<(PathBuf, FileLoad)> = spec
            .files
            .iter()
            .filter(|f| matches!(extension(f).as_str(), "safetensors" | "gguf"))
            .map(|f| (spec.dir.join(f), load(f)))
            .collect();
        if files.is_empty() || !files.iter().all(|(f, _)| f.is_file()) {
            return None;
        }
        // where the session's device holds them; the CPU when it does not open (as a session then fails)
        let on = gpu.unwrap_or_else(|| held_on(self.device_kind(spec)).into());
        let quantize = spec.settings.get("quantize").is_some_and(|q| q.is_string());
        need_of_files_on(&files, spec.dtype.as_deref(), on, quantize, spec.need.working_bytes).ok()
    }

    /// Waits in the mode's queue until a thread is granted, or refuses.
    fn wait_turn<'a>(
        &'a self,
        mut st: MutexGuard<'a, State>,
        spec: &ModelSpec,
        caller: &str,
        bounds: &OpenBounds<'_>,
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
        let limit = bounds
            .wait
            .map_or(self.config.queue_timeout, |wait| wait.min(self.config.queue_timeout));
        let deadline = Instant::now() + limit;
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
            if bounds.give_up.is_some_and(|give_up| give_up()) {
                leave(&mut st);
                return Err(ErrorKind::Busy(format!(
                    "the caller stopped waiting in the {} queue",
                    spec.mode
                )));
            }
            let now = Instant::now();
            if now >= deadline {
                leave(&mut st);
                return Err(ErrorKind::Busy(format!(
                    "waited {:.1} s in the {} queue",
                    limit.as_secs_f64(),
                    spec.mode
                )));
            }
            let mut wait = deadline - now;
            if bounds.give_up.is_some() {
                wait = wait.min(GIVE_UP_POLL);
            }
            st = self
                .changed
                .wait_timeout(st, wait)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Grants free threads to waiters whose caller is under its share: the modes in turn, and in a mode the caller
    /// holding the fewest sessions, then the one served longest ago, then the first to arrive.
    fn dispatch(&self, st: &mut State) {
        let max = self.config.max_concurrent.max(1);
        let share = self.session_share();
        let mut granted = false;
        while st.busy() + st.reserved < max {
            let eligible = |st: &State, m: &Mode| {
                st.queues
                    .get(m)
                    .is_some_and(|q| q.iter().any(|w| st.holding(&w.caller) < share))
            };
            let Some(mode) = (0..Mode::ALL.len())
                .map(|i| Mode::ALL[(st.turn + i) % Mode::ALL.len()])
                .find(|m| eligible(st, m))
            else {
                break;
            };
            st.turn = (Mode::ALL.iter().position(|m| *m == mode).unwrap_or(0) + 1) % Mode::ALL.len();
            let pick = st.queues[&mode]
                .iter()
                .enumerate()
                .filter(|(_, w)| st.holding(&w.caller) < share)
                .min_by_key(|(order, w)| {
                    (
                        st.holding(&w.caller),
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

    /// Admits a model placed as `place` on `device`, unloading idle sessions (least recently used first) for a thread
    /// or memory, and only when unloading them makes it fit; refuses with the numbers when it cannot fit. The memory
    /// free is read here, under the lock and after any wait for a thread, so a load that finished meanwhile is seen.
    /// Answers what it charged the host and the GPU.
    fn admit(
        &self,
        st: &mut State,
        place: &Placement,
        device: &Device,
        weights_key: &str,
    ) -> Result<(u64, u64), Refusal> {
        let max = self.config.max_concurrent.max(1);
        let limit = self.limit();
        let need = &place.need;
        let gpu = place.gpu.as_deref();
        let host_free = (self.hooks.memory)(st.mapped_held()).available_bytes;
        let gpu_free = gpu
            .and_then(|_| (self.hooks.device_memory)(device))
            .and_then(|memory| memory.available_bytes);
        // What loads under way will take is not free yet, whatever the system says.
        let loading = st
            .slots
            .iter()
            .filter(|s| s.loading)
            .fold(0u64, |sum, s| sum.saturating_add(s.charged));
        let gpu_loading = gpu.map_or(0, |gpu| st.gpu_loading(gpu));
        let (host_held, gpu_held) = st.held(gpu, &[]);
        // how it stands with the idle slots `gone` unloaded (what they free is not free in the system's figures yet)
        let check = |st: &State, gone: &[usize]| {
            let left = || st.slots.iter().enumerate().filter(|(i, _)| !gone.contains(i));
            let shared = left().any(|(_, s)| s.weights_key == weights_key);
            let need_now = if shared { need.working_bytes } else { need.total() };
            let (host_now, gpu_now) = place.split(need_now);
            let (host_left, gpu_left) = st.held(gpu, gone);
            let available = host_free.map(|a| {
                a.saturating_add(host_held.saturating_sub(host_left))
                    .saturating_sub(loading)
            });
            let device_available = gpu.and(gpu_free).map(|free| {
                free.saturating_add(gpu_held.saturating_sub(gpu_left))
                    .saturating_sub(gpu_loading)
            });
            // with every slot left busy, the thread was granted: only memory can refuse
            let threads_full = left().count() >= max && left().any(|(_, s)| !s.busy);
            Check {
                need_now,
                host_now,
                gpu_now,
                held: host_left,
                available,
                device_available,
                threads_full,
                over_limit: limit.is_some_and(|l| host_left.saturating_add(host_now) > l),
                over_free: available.is_some_and(|a| host_now > a),
                over_gpu: device_available.is_some_and(|a| gpu_now > a),
            }
        };
        let now = check(st, &[]);
        let mut gone: Vec<usize> = Vec::new();
        let mut then = now.clone();
        while !then.fits() {
            // short only of the GPU's memory: an idle session elsewhere would free none of it
            let gpu_only = then.over_gpu && !then.threads_full && !then.over_limit && !then.over_free;
            let next = st
                .slots
                .iter()
                .enumerate()
                .filter(|(i, s)| !s.busy && !gone.contains(i) && (!gpu_only || s.gpu.as_deref() == gpu))
                .min_by_key(|(_, s)| s.last_used)
                .map(|(i, _)| i);
            let Some(index) = next else {
                // nothing is unloaded for a load that would not fit after all
                return Err(Refusal {
                    need: *need,
                    need_now: now.need_now,
                    available: now.available,
                    limit,
                    held: now.held,
                    gpu: place.gpu.clone().map(|device| {
                        Box::new(OnGpu {
                            device,
                            available: now.device_available,
                        })
                    }),
                });
            };
            gone.push(index);
            then = check(st, &gone);
        }
        gone.sort_unstable();
        for index in gone.into_iter().rev() {
            st.slots.remove(index);
        }
        Ok((then.host_now, then.gpu_now))
    }

    /// Starts slot `id`'s session thread for `spec` and waits for its load (for at most the load's deadline and the
    /// stop grace: a load stuck outside the script is closed and refused). The load begins once the threads of the slots
    /// `leaving` have given their models' memory back (or after the stop grace), which its own plan may read.
    fn spawn(
        self: &Arc<Self>,
        spec: &ModelSpec,
        id: u64,
        control: Arc<Control>,
        need: &Need,
        device: Device,
        leaving: Vec<u64>,
    ) -> Result<(Sender<ToWorker>, worker::LoadedAs), SessionError> {
        let fail = |kind| SessionError::new(&spec.id, spec.mode, kind);
        let heap = script_heap_bytes(self.config.heap_floor_mb, need);
        let (tx, inbox) = mpsc::channel();
        let (loaded_tx, loaded): (Sender<Result<worker::LoadedAs, SessionError>>, Receiver<_>) = mpsc::channel();
        let hook = Arc::clone(&self.hooks.logger);
        let model = spec.id.clone();
        let weak = Arc::downgrade(self);
        let start = Start {
            model: spec.id.clone(),
            mode: spec.mode,
            script: spec.script.clone(),
            script_sha256: spec.script_sha256.clone(),
            settings: spec.settings.clone(),
            dir: spec.dir.clone(),
            files: spec.files.clone(),
            file_sha256: spec.file_sha256.clone(),
            lib_roots: spec.lib_roots.clone(),
            device,
            heap_bytes: usize::try_from(heap).unwrap_or(usize::MAX),
            working_bytes: working_of(need),
            load_timeout: self.config.load_timeout,
            batch: batches(spec),
            logger: Arc::new(move |level, text| hook(&model, level, text)),
            map_weights: self.config.map_weights,
            released: Box::new(move |fresh| {
                if let Some(inner) = weak.upgrade() {
                    inner.released(id, fresh);
                }
            }),
        };
        let thread_control = Arc::clone(&control);
        let guard = WorkerGuard::new(&self.workers, id);
        let grace = self.config.stop_grace;
        std::thread::Builder::new()
            .name(format!("ml-{}", spec.id))
            .stack_size(worker::STACK)
            .spawn(move || {
                let guard = guard;
                guard.0.wait_for(&leaving, grace);
                // the session's runtime and tensors are dropped in the run
                worker::run(start, thread_control, loaded_tx, inbox);
                crate::device::give_back();
            })
            .map_err(|e| fail(ErrorKind::Load(format!("the session thread did not start: {e}"))))?;
        let limit = self.config.load_timeout.saturating_add(self.config.stop_grace);
        match loaded.recv_timeout(limit) {
            Ok(Ok(made)) => Ok((tx, made)),
            Ok(Err(err)) => Err(err),
            Err(RecvTimeoutError::Timeout) => {
                control.kill();
                Err(fail(ErrorKind::Load(format!(
                    "it did not load within {:.0} s",
                    limit.as_secs_f64()
                ))))
            }
            Err(RecvTimeoutError::Disconnected) => Err(fail(ErrorKind::Load(
                "the session thread ended while loading".to_string(),
            ))),
        }
    }

    /// A session's caller let it go: its thread finishes what it runs and resets the model, and the slot stays busy
    /// until it says so ([`Inner::released`]). A thread that has ended frees its slot now.
    fn release(&self, slot: u64, caller: &str) {
        let mut st = self.lock();
        st.give_back(caller);
        if let Some(index) = st.slots.iter().position(|s| s.id == slot) {
            let s = &mut st.slots[index];
            if s.holders > 1 {
                // another session still holds the shared model: it goes on, and a waiting session may join
                s.holders -= 1;
                self.changed.notify_all();
                return;
            }
            s.holders = 0;
            s.caller = None;
            let alive = !s.control.dead() && s.tx.as_ref().is_some_and(|tx| tx.send(ToWorker::Release).is_ok());
            if alive {
                s.releasing = true;
            } else {
                st.slots.remove(index);
            }
        }
        self.dispatch(&mut st);
        self.changed.notify_all();
    }

    /// A session thread finished a release: idle for the next caller if it can serve and is kept, else unloaded.
    fn released(&self, slot: u64, fresh: bool) {
        let mut st = self.lock();
        let keep = fresh && self.config.idle_unload_minutes > 0 && !st.shutdown;
        if let Some(index) = st.slots.iter().position(|s| s.id == slot && s.releasing) {
            if keep && !st.slots[index].control.closed() {
                let s = &mut st.slots[index];
                s.busy = false;
                s.releasing = false;
                s.last_used = Instant::now();
            } else {
                st.slots.remove(index);
            }
        }
        self.dispatch(&mut st);
        self.changed.notify_all();
    }

    fn reap(&self, now: Instant) -> usize {
        let idle = Duration::from_secs(self.config.idle_unload_minutes.saturating_mul(60));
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

/// A model in use by one caller. Requests are served one at a time on its thread; letting it go (drop) stops what it
/// still runs and keeps the model loaded, with a fresh state, for the next caller.
pub struct Session {
    inner: Arc<Inner>,
    slot: u64,
    tx: Sender<ToWorker>,
    control: Arc<Control>,
    model: String,
    mode: Mode,
    caller: String,
    options: serde_json::Value,
    timeout: Duration,
    /// The sequence number of the last call sent.
    last_seq: AtomicU64,
    /// It shares its model with other sessions ([`batches`]): a stop reaches only its own calls (`sent`), not every
    /// call up to its last.
    shared: bool,
    sent: Mutex<Vec<u64>>,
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

    fn closed(&self, why: &str) -> SessionError {
        SessionError::new(&self.model, self.mode, ErrorKind::Closed(why.to_string()))
    }

    /// Sends a request; chunks and the response come back on the [`Pending`], which cannot outlive the session.
    pub fn send(&self, request: Request) -> Pending<'_> {
        self.send_within(request, self.timeout)
    }

    /// [`Session::send`] with its own deadline: a helper serving many callers' calls on one session (moqui-ml-helper),
    /// each with the deadline its caller sent.
    pub fn send_within(&self, request: Request, timeout: Duration) -> Pending<'_> {
        let (reply, rx) = reply::channel(reply::CHUNKS_QUEUED);
        let seq = self.control.next_seq();
        self.last_seq.store(seq, Ordering::SeqCst);
        if self.shared {
            self.sent.lock().unwrap_or_else(PoisonError::into_inner).push(seq);
        }
        if self.inner.shut.load(Ordering::SeqCst) || self.control.closed() {
            reply.done(Event::Done(Err(self.closed("the engine has shut down"))));
        } else {
            let message = ToWorker::Call {
                seq,
                request,
                options: self.options.clone(),
                timeout,
                reply: reply.clone(),
            };
            if self.tx.send(message).is_err() {
                reply.done(Event::Done(Err(self.closed("its thread has ended"))));
            }
        }
        Pending {
            session: self,
            rx,
            seq,
            done: false,
        }
    }

    /// Sends a request and waits for its response, dropping any chunks.
    pub fn call(&self, request: Request) -> Result<Response, SessionError> {
        self.send(request).wait()
    }

    /// Stops the calls sent so far: their callbacks answer `false` from now on, one not started is not run, and a
    /// running one is interrupted if it does not return within the engine's stop grace. Later calls are not touched.
    pub fn stop(&self) {
        if self.shared {
            for &seq in self.sent.lock().unwrap_or_else(PoisonError::into_inner).iter() {
                self.control.stop_one(seq);
            }
            return;
        }
        self.control.stop_upto(self.last_seq.load(Ordering::SeqCst));
    }

    /// Asks the calls sent so far to stop, as [`Session::stop`] does, but interrupts none: a script that honours its
    /// callback's `false` ends the call itself with its answer (a chat's reply, its usage and its kept cache); one
    /// that does not runs on to the call's deadline.
    pub fn ask_stop(&self) {
        if self.shared {
            return self.stop();
        }
        self.control.ask_upto(self.last_seq.load(Ordering::SeqCst));
    }

    /// [`Pending::stop`] of the call numbered `seq` ([`Pending::seq`]), from a thread that does not hold its
    /// [`Pending`] (a helper's reader, answering a cancel); with `ask`, [`Session::ask_stop`]'s kind of stop.
    pub fn stop_call(&self, seq: u64, ask: bool) {
        if self.shared {
            self.control.stop_one(seq);
        } else if ask {
            self.control.ask_upto(seq);
        } else {
            self.control.stop_upto(seq);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        self.inner.release(self.slot, &self.caller);
    }
}

/// A request in flight: its chunks, then its response.
pub struct Pending<'s> {
    session: &'s Session,
    rx: reply::Events,
    seq: u64,
    done: bool,
}

impl Pending<'_> {
    /// Stops this call (and none sent after it).
    pub fn stop(&self) {
        if self.session.shared {
            self.session.control.stop_one(self.seq);
        } else {
            self.session.control.stop_upto(self.seq);
        }
    }

    /// The call's number in its session, for [`Session::stop_call`].
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// The most chunks that waited for the caller at once.
    #[cfg(test)]
    pub(super) fn peak(&self) -> usize {
        self.rx.peak()
    }

    /// The response, after any chunks (dropped).
    pub fn wait(mut self) -> Result<Response, SessionError> {
        for event in self.by_ref() {
            if let Event::Done(result) = event {
                return result;
            }
        }
        Err(self.session.closed("no response"))
    }
}

impl Iterator for Pending<'_> {
    type Item = Event;

    /// The next chunk, then the response, then `None`.
    fn next(&mut self) -> Option<Event> {
        if self.done {
            return None;
        }
        let event = self
            .rx
            .recv()
            .unwrap_or_else(|_| Event::Done(Err(self.session.closed("its thread ended during the call"))));
        if matches!(event, Event::Done(_)) {
            self.done = true;
            if self.session.shared {
                // answered: a later stop of the session's calls leaves it alone
                let mut sent = self.session.sent.lock().unwrap_or_else(PoisonError::into_inner);
                sent.retain(|&s| s != self.seq);
            }
        }
        Some(event)
    }
}
