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
//!   them waits for a place (the queue's timeout) rather than loading another copy. With three places or more one caller
//!   holds all but one of them at most. A session's stops reach its own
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
use super::worker::{self, Control, Held, Start, ToWorker};
use super::{Aside, ErrorKind, Event, GpuHeld, Mode, Request, Response, SessionError};
use crate::catalog::{extension, CatalogEntry, FileLoad};
use crate::device::{self, DeviceKind};
use crate::hardware::{self, Memory};
use crate::js::LogLevel;
use crate::store::checked::CheckedFile;
use crate::store::need::{device_class, held_on, held_on_device, need_of_files_on, HeldOn, LoadOn, Need, Quantized};
use crate::store::{mib, Store, StoreError};
use crate::tensor::Device;
use crate::weights::repack::{self, Repacked};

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
    /// Where the GPU backends keep what they compile, resolved by the caller (`moqui_ml_meta::kernels::dir`): the models
    /// location's `.kernels` when none is given.
    pub kernel_cache: Option<PathBuf>,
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
            kernel_cache: None,
            model_roots: Vec::new(),
            download: DownloadPolicy::Ask,
            threads: 0,
            max_concurrent: 4,
            max_memory_mb: 0,
            idle_unload_minutes: 120,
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
    /// A GPU's memory now, by its name ([`device::gpu_memory`]; a test's own); `None` where it is not known.
    pub device_memory: DeviceMemory,
}

/// How the engine reads the host's memory ([`EngineHooks::memory`]), given the mapped bytes loaded models hold.
pub type HostMemory = Arc<dyn Fn(u64) -> Memory + Send + Sync>;

/// How the engine reads a GPU's memory ([`EngineHooks::device_memory`]).
pub type DeviceMemory = Arc<dyn Fn(&str, &Device) -> Option<Memory> + Send + Sync>;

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
            device_memory: Arc::new(|_, device| device::gpu_memory(device)),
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

/// The places of a shared model from which on the last one is kept for other callers ([`Slot::has_place_for`]).
const PLACES_SHARED: usize = 3;

/// How often a waiting caller's [`OpenBounds::give_up`] is asked.
const GIVE_UP_POLL: Duration = Duration::from_millis(25);

/// How long a model asked to make room for another has to do it: a running call's step ends first, which may be an
/// image's turn on a CPU.
const ROOM_WAIT: Duration = Duration::from_secs(30);

/// How long a GPU has room before a model that moved a part to RAM takes it back, so that others in turn do not move it
/// each time.
const BACK_AFTER: Duration = Duration::from_secs(60);

/// GPU memory left free beside what goes back while other models are loaded there: as much as stepping aside left beside
/// their calls (Qwen4's reserve and the run's own), so that nothing goes back to the room just made for them.
const BACK_MARGIN_SHARED: u64 = 768 * MIB;

/// What a loaded model does when another needs its GPU's memory: its `make_room` setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum MakeRoom {
    /// Unloaded when it is idle (the default).
    #[default]
    Unload,
    /// Moves a part to RAM for a model other than a chat's, running or idle, and is unloaded when that is not enough.
    StepAside,
    /// Neither: it goes at its idle time alone.
    Stay,
}

impl MakeRoom {
    /// `spec`'s; a name that is none is logged and unloads.
    fn of(spec: &ModelSpec) -> MakeRoom {
        match spec.settings.get("make_room").and_then(serde_json::Value::as_str) {
            None | Some("" | "unload") => MakeRoom::Unload,
            Some("step-aside") => MakeRoom::StepAside,
            Some("stay") => MakeRoom::Stay,
            Some(other) => {
                tracing::warn!(model = %spec.id, "make_room {other:?} is not unload, step-aside or stay: unload is used");
                MakeRoom::Unload
            }
        }
    }
}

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
    /// The files whose hash the caller knows: a load checks the others.
    pub checked: &'a [CheckedFile],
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
    /// Its weights once (per dtype and device) and each session's working memory; for a model that places itself what it
    /// holds on its GPUs.
    pub bytes: u64,
    /// What of them is on which GPU.
    pub gpus: Vec<GpuHeld>,
    /// What it keeps in RAM for want of room on its GPUs.
    pub aside: Option<Aside>,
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
    /// The mapped blocks the CPU repacked ([`Inner::repacked`]), which its script counts in what it says is mapped and
    /// which may go.
    repacked: u64,
    /// For a model that places itself, what it holds on each GPU as it says ([`Held::gpus`]), while it loads what its plan
    /// takes; empty for another, which `gpu` and `need` say.
    placed: Vec<GpuHeld>,
    /// What it moved to RAM ([`Held::aside`]).
    aside: Option<Aside>,
    /// The layers among it that its load had no room for.
    aside_at_load: usize,
    make_room: MakeRoom,
    /// Since when its GPU has had room for what is aside.
    room_since: Option<Instant>,
    /// The part on its way back to a GPU, which is not free for another's load ([`Inner::may_go_back`]).
    returning: Option<(String, u64)>,
    /// What its conversations kept in RAM take, as it says ([`Held::parked`]).
    parked: u64,
    control: Arc<Control>,
    /// `None` while it loads.
    tx: Option<Sender<ToWorker>>,
    /// The affinities of the opens it served (OpenBounds::affinity), the most recent last, at most
    /// [`AFFINITIES_KEPT`].
    affinities: VecDeque<String>,
    /// The sessions that may hold it at once where another caller joins or waits for it ([`places_of`]); 0 for one that
    /// is loaded again for another caller.
    capacity: usize,
    /// The caller of each session holding it.
    holders: Vec<String>,
}

impl Slot {
    fn reusable(&self, key: &str) -> bool {
        !self.busy && self.key == key && self.tx.is_some() && !self.control.dead() && !self.control.closed()
    }

    /// A slot of `key` that sessions share, alive and not giving its model a fresh state.
    fn shared(&self, key: &str) -> bool {
        self.capacity > 0 && self.key == key && !self.releasing && !self.control.dead() && !self.control.closed()
    }

    /// Whether `caller` may hold one more of its places: one is free, and with three or more the last is kept for others
    /// while the caller holds all the rest. Of two a caller may hold both, its conversation and its chat say.
    fn has_place_for(&self, caller: &str) -> bool {
        let mine = self.holders.iter().filter(|holder| *holder == caller).count();
        self.holders.len() < self.capacity && (self.capacity < PLACES_SHARED || mine + 1 < self.capacity)
    }

    fn serves(&self, affinity: &str) -> bool {
        self.affinities.iter().any(|a| a == affinity)
    }

    /// What it holds, or a load of it takes, on `gpu` by its own placement.
    fn placed_on(&self, gpu: &str) -> Option<&GpuHeld> {
        self.placed.iter().find(|held| held.device == gpu)
    }

    /// Whether it has anything on `gpu`.
    fn is_on(&self, gpu: &str) -> bool {
        self.gpu.as_deref() == Some(gpu) || self.placed_on(gpu).is_some_and(|held| held.bytes > 0)
    }

    /// What it says it holds now; its mapped bytes where they are the host's (`maps_on_host`).
    fn holds(&mut self, held: Held, maps_on_host: bool) {
        if let Some(mapped) = held.mapped_bytes.filter(|_| maps_on_host) {
            self.mapped = mapped.saturating_sub(self.repacked);
        }
        // until what its load had no room for is all that is left
        let for_model = self.aside.take().and_then(|aside| aside.model);
        self.aside = held.aside.map(|aside| Aside {
            model: for_model.filter(|_| aside.layers > self.aside_at_load),
            ..aside
        });
        self.placed = held.gpus;
        self.parked = held.parked;
        self.returning = None;
    }

    /// Whether another model's load may unload it.
    fn may_go(&self) -> bool {
        !self.busy && self.make_room != MakeRoom::Stay
    }

    /// What it can free on `gpu` by moving a part to RAM: for one that may, and can be asked between its steps.
    fn can_free(&self, gpu: &str) -> u64 {
        let asked = self.tx.is_some() && !self.control.dead() && !self.control.closed();
        // the steps of a session that is not shared are its caller's: it would answer once its call ends
        if self.make_room != MakeRoom::StepAside || !asked || (self.busy && self.capacity == 0) {
            return 0;
        }
        self.placed_on(gpu).map_or(0, |held| held.movable)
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
            if let Some(held) = gpu.and_then(|gpu| slot.placed_on(gpu)) {
                on_gpu = on_gpu.saturating_add(held.bytes);
            }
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

    /// What the loaded models' calls take on the GPU `gpu` beside what they hold there, the slots `gone` left out: their
    /// working memory, or for one that placed itself what its steps need. An idle GPU shows it free.
    fn gpu_calls(&self, gpu: &str, gone: &[usize]) -> u64 {
        let loaded = self
            .slots
            .iter()
            .enumerate()
            .filter(|(i, s)| !s.loading && !gone.contains(i));
        loaded.fold(0, |sum, (_, s)| {
            let working = if s.gpu.as_deref() == Some(gpu) {
                s.need.working_bytes
            } else {
                0
            };
            let steps = s.placed_on(gpu).map_or(0, |held| held.steps);
            sum.saturating_add(working).saturating_add(steps)
        })
    }

    /// What loads under way on the GPU `gpu` will take there, with what goes back to it.
    fn gpu_loading(&self, gpu: &str) -> u64 {
        let returning = self.slots.iter().filter(|s| !s.control.dead()).fold(0u64, |sum, s| {
            let here = s.returning.as_ref().filter(|(on, _)| on == gpu);
            sum.saturating_add(here.map_or(0, |(_, bytes)| *bytes))
        });
        self.slots.iter().filter(|s| s.loading).fold(returning, |sum, s| {
            let own = s.placed_on(gpu).map_or(0, |held| held.bytes);
            let charged = if s.gpu.as_deref() == Some(gpu) {
                s.gpu_charged
            } else {
                0
            };
            sum.saturating_add(own).saturating_add(charged)
        })
    }

    /// The slots, but `gone`, that together can free what `gpu` is short of by moving a part to RAM, idle ones first;
    /// `None` where they cannot, or the RAM (and `limit`, `ml@max-memory-mb`, for which the experts in RAM count here) has
    /// no room for what they would move.
    fn stepping_aside(&self, gpu: &str, at: &Check, gone: &[usize], limit: Option<u64>) -> Option<Vec<u64>> {
        let after = at.host_now.saturating_add(at.gpu_short);
        let left = || self.slots.iter().enumerate().filter(|(i, _)| !gone.contains(i));
        let in_ram: u64 = left()
            .filter(|(_, s)| !s.placed.is_empty())
            .map(|(_, s)| s.mapped)
            .sum();
        let held = at.held.saturating_add(in_ram).saturating_add(after);
        if at.available.is_some_and(|available| after > available) || limit.is_some_and(|limit| held > limit) {
            return None;
        }
        let mut can: Vec<(&Slot, u64)> = left()
            .map(|(_, s)| (s, s.can_free(gpu)))
            .filter(|(_, bytes)| *bytes > 0)
            .collect();
        can.sort_by_key(|(s, _)| (s.busy, s.last_used));
        let mut freed = 0u64;
        let mut ids = Vec::new();
        for (slot, bytes) in can {
            ids.push(slot.id);
            freed = freed.saturating_add(bytes);
            if freed >= at.gpu_short {
                return Some(ids);
            }
        }
        None
    }

    /// The GPU that has room, by `free`, for the next of what slot `index` moved to RAM, and the bytes to stay free there
    /// beside it: what the other models' calls take, and a margin. None while a load is under way there.
    fn room_to_go_back(&self, index: usize, free: &dyn Fn(&str) -> Option<u64>) -> Option<(&GpuHeld, u64)> {
        let slot = &self.slots[index];
        if slot.loading {
            return None;
        }
        slot.placed.iter().find_map(|held| {
            if held.back == 0 || self.gpu_loading(&held.device) > 0 {
                return None;
            }
            let others = self.gpu_calls(&held.device, &[index]);
            let margin = if others > 0 { BACK_MARGIN_SHARED } else { 0 };
            let keep = others.saturating_add(margin);
            (free(&held.device)? >= held.back.saturating_add(keep)).then_some((held, keep))
        })
    }

    /// The loaded models with a part in RAM whose GPU, by `free`, has had the room for the next of it since
    /// [`BACK_AFTER`] before `now`, with that GPU; those whose GPU has it first now are noted.
    fn going_back(&mut self, now: Instant, free: &dyn Fn(&str) -> Option<u64>) -> Vec<(Sender<ToWorker>, String)> {
        let mut going = Vec::new();
        for index in 0..self.slots.len() {
            let gpu = self.room_to_go_back(index, free).map(|(held, _)| held.device.clone());
            let slot = &mut self.slots[index];
            let Some(gpu) = gpu else {
                slot.room_since = None;
                continue;
            };
            let since = *slot.room_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= BACK_AFTER {
                going.extend(slot.tx.clone().map(|tx| (tx, gpu)));
            }
        }
        going
    }

    /// By GPU, what the loads under way and the loaded models' calls will take of its free memory, less what unloading
    /// the slots `gone` frees: what a model that places itself leaves out of its plan.
    fn others(&self, gone: &[usize]) -> Vec<(String, i64)> {
        let mut names: Vec<&str> = Vec::new();
        for slot in &self.slots {
            names.extend(slot.gpu.as_deref());
            names.extend(slot.placed.iter().map(|held| held.device.as_str()));
        }
        names.sort_unstable();
        names.dedup();
        let signed = |bytes: u64| i64::try_from(bytes).unwrap_or(i64::MAX);
        let of = |gpu: &str| {
            let freed = self.held(Some(gpu), &[]).1.saturating_sub(self.held(Some(gpu), gone).1);
            let taken = self.gpu_loading(gpu).saturating_add(self.gpu_calls(gpu, gone));
            signed(taken).saturating_sub(signed(freed))
        };
        names.into_iter().map(|gpu| (gpu.to_string(), of(gpu))).collect()
    }

    /// Whether `spec`'s model is loaded on another GPU than `first`.
    fn loaded_elsewhere(&self, spec: &ModelSpec, first: &Candidate) -> bool {
        let there = |s: &Slot| s.model == spec.id && s.gpu.is_some() && s.gpu != first.place.gpu;
        self.slots.iter().any(there)
    }

    /// Whether a load (or a part that goes back) is under way on one of `gpus`, or with none given on any.
    fn loads_on(&self, gpus: Option<&[&str]>) -> bool {
        let on = |s: &Slot| match gpus {
            Some(gpus) => gpus.iter().any(|gpu| s.is_on(gpu)),
            None => s.gpu.is_some() || !s.placed.is_empty(),
        };
        self.slots
            .iter()
            .any(|s| (s.loading || s.returning.is_some()) && !s.control.dead() && on(s))
    }

    /// Unloads the slots at `gone`.
    fn unload(&mut self, mut gone: Vec<usize>) {
        gone.sort_unstable();
        for index in gone.into_iter().rev() {
            self.slots.remove(index);
        }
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
    speech: Arc<worker::Speech>,
    /// The [`Engine`] handles: the last one dropped shuts the engine down. Counted apart from `Arc<Inner>`, which a
    /// session, a session thread and the idle unloader hold too.
    handles: AtomicUsize,
    /// What a spec needs on a GPU, by its key, the GPU and the need it came with ([`Inner::placement`]).
    gpu_needs: Mutex<HashMap<String, Need>>,
    /// What a model keeps on the host as its files' mapped pages, by its key and device ([`Inner::mapped_bytes`]).
    mapped_bytes: Mutex<HashMap<String, u64>>,
    /// What the CPU repacks of a model, by its key and whether its session is there ([`Inner::repacked`]).
    repacked: Mutex<HashMap<String, Repacked>>,
    /// The GPUs a test has its models load on, in name (their tensors on the CPU); none uses the real devices.
    #[cfg(test)]
    pretend_gpus: Mutex<Vec<String>>,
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
        // GPU kernels compiled once per machine (a resolved location: a relative one, the default a test leaves, keeps
        // no cache)
        let models = &config.models_location;
        let beside = || models.is_absolute().then(|| models.join(".kernels"));
        if let Some(kernels) = config.kernel_cache.clone().or_else(beside) {
            crate::device::set_kernel_cache(&kernels);
            // auto meets a GPU that is not discrete alone: its probe against the CPU, on the pool just sized, says
            // whether auto takes it (plans/archive/Candle-Vulkan.md VK4), before the session threads are sized for the device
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
            speech: Arc::default(),
            handles: AtomicUsize::new(1),
            gpu_needs: Mutex::new(HashMap::new()),
            mapped_bytes: Mutex::new(HashMap::new()),
            repacked: Mutex::new(HashMap::new()),
            #[cfg(test)]
            pretend_gpus: Mutex::default(),
        });
        let weak = Arc::downgrade(&inner);
        let period = match inner.config.idle_unload_minutes {
            0 => 30,
            minutes => minutes.saturating_mul(15).clamp(1, 30),
        };
        let _ = std::thread::Builder::new()
            .name("ml-idle-unload".to_string())
            .spawn(move || reaper(&weak, Duration::from_secs(period)));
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
        // where it may load: the device, and for a model set to none the backend's other GPUs, looked for only when the
        // first has no room
        let mut places = vec![inner.place(spec, device)];
        let mut looked = !inner.may_go_elsewhere(spec, &places[0]);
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
        let capacity = places_of(spec);
        let wait = bounds
            .wait
            .map_or(inner.config.queue_timeout, |wait| wait.min(inner.config.queue_timeout));
        // the shared slot checked again after a turn in the queue, or a wait for others' loads: another open may have
        // loaded the model meanwhile
        'place: loop {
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
                        Some(index) if st.slots[index].tx.is_some() && st.slots[index].has_place_for(caller) => {
                            st.take(caller);
                            let slot = &mut st.slots[index];
                            slot.holders.push(caller.to_string());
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
            // A thread is ours from here: take a slot before the lock goes, hold the thread while it does, or give it back.
            st.take(caller);
            let until = Instant::now() + wait;
            let (mut steps_aside, mut waited) = (true, false);
            loop {
                if st.shutdown {
                    st.give_back(caller);
                    return Err(fail(ErrorKind::Closed("the engine has shut down".to_string())));
                }
                let affine = bounds
                    .affinity
                    .and_then(|a| st.slots.iter().position(|s| s.reusable(&key) && s.serves(a)));
                let reuse = affine.or_else(|| st.slots.iter().position(|s| s.reusable(&key)));
                if let Some(index) = reuse {
                    st.serve(index, bounds.affinity);
                    let slot = &mut st.slots[index];
                    slot.busy = true;
                    slot.holders = vec![caller.to_string()];
                    slot.caller = Some(caller.to_string());
                    let (id, tx, control) = (slot.id, slot.tx.clone().expect("reusable"), Arc::clone(&slot.control));
                    return Ok(self.session(id, tx, control, spec, caller, options));
                }
                if capacity > 0 && st.slots.iter().any(|s| s.shared(&key) && s.busy) {
                    st.give_back(caller);
                    inner.dispatch(&mut st);
                    continue 'place;
                }
                // a caller that went while it waited loads nothing
                if waited && bounds.give_up.is_some_and(|give_up| give_up()) {
                    st.give_back(caller);
                    inner.dispatch(&mut st);
                    return Err(fail(ErrorKind::Busy(
                        "the caller stopped waiting for the loads under way".to_string(),
                    )));
                }
                // its weights on another GPU are found there
                let elsewhere = st.loaded_elsewhere(spec, &places[0]);
                let choice = inner.choose(&st, spec, &places, steps_aside);
                let (index, admission) = match choice {
                    Choice::Load(index, admission) if looked || !elsewhere => (index, admission),
                    _ if !looked => {
                        // opened with the lock let go: a GPU's first use takes a while
                        looked = true;
                        st.reserved += 1;
                        drop(st);
                        let others = inner.other_places(spec, &places[0].device);
                        places.extend(others);
                        st = inner.lock();
                        st.reserved -= 1;
                        continue;
                    }
                    Choice::Load(index, admission) => (index, admission),
                    Choice::Wait if Instant::now() < until => {
                        waited = true;
                        st = inner.hold_turn(st, until);
                        continue;
                    }
                    Choice::Wait => {
                        st.give_back(caller);
                        inner.dispatch(&mut st);
                        return Err(fail(ErrorKind::Busy(format!(
                            "waited {:.1} s for the loads under way on the GPU",
                            wait.as_secs_f64()
                        ))));
                    }
                    Choice::Make(index, admission) => (index, admission),
                    Choice::Refuse(refusal) => {
                        st.give_back(caller);
                        inner.dispatch(&mut st);
                        return Err(fail(ErrorKind::Admission(*refusal)));
                    }
                };
                let at = &places[index];
                st.unload(admission.gone);
                let placed = inner.place_itself(&mut st, spec, &at.device);
                // the memory others are to have, which the load's own plan leaves them
                let others = if places_itself(spec) {
                    st.others(&[])
                } else {
                    Vec::new()
                };
                let id = st.next_id();
                let control = Arc::new(Control::new(inner.config.stop_grace));
                st.slots.push(Slot {
                    id,
                    key: key.clone(),
                    weights_key: at.weights_key.clone(),
                    model: spec.id.clone(),
                    mode: spec.mode,
                    busy: true,
                    loading: true,
                    releasing: false,
                    caller: Some(caller.to_string()),
                    last_used: Instant::now(),
                    need: at.place.need,
                    charged: admission.charged.0,
                    gpu: at.place.gpu.clone(),
                    gpu_charged: admission.charged.1,
                    mapped: at.place.mapped,
                    repacked: inner.repacked(spec, &at.device).blocks,
                    placed,
                    aside: None,
                    aside_at_load: 0,
                    make_room: MakeRoom::of(spec),
                    room_since: None,
                    returning: None,
                    parked: 0,
                    control: Arc::clone(&control),
                    tx: None,
                    affinities: VecDeque::new(),
                    capacity,
                    holders: vec![caller.to_string()],
                });
                let index = st.slots.len() - 1;
                st.serve(index, bounds.affinity);
                // the threads of slots that went (idle ones unloaded for this load's room among them)
                let mut leaving: Vec<u64> = inner.workers.live().iter().copied().collect();
                leaving.retain(|live| !st.slots.iter().any(|s| s.id == *live));
                drop(st);
                if let Some(gpu) = at.place.gpu.as_deref().filter(|_| !admission.aside.is_empty()) {
                    // its place is taken above (a load under way), so nothing else is admitted to the room made for it
                    inner.workers.wait_for(&leaving, inner.config.stop_grace);
                    if !inner.step_aside(&admission.aside, &spec.id, id, gpu, &at.device) {
                        // not enough came of it: the idle are unloaded, as for a model nothing steps aside for
                        st = inner.lock();
                        st.slots.retain(|s| s.id != id);
                        steps_aside = false;
                        continue;
                    }
                }
                // on Metal what it maps is the GPU's, whose figure counts it (device::gpu_memory)
                let maps_on_host = !at.device.is_metal();
                let load = Load {
                    id,
                    control: Arc::clone(&control),
                    // its script's heap has the working memory it says, whatever of it a GPU is charged
                    need: match at.place.gpu {
                        Some(_) => spec.need,
                        None => at.place.need,
                    },
                    device: at.device.clone(),
                    leaving,
                    others,
                    checked: bounds.checked.to_vec(),
                };
                let started = Inner::spawn(inner, spec, load);
                let mut st = inner.lock();
                return match started {
                    Ok((tx, made)) => {
                        if let Some(slot) = st.slots.iter_mut().find(|s| s.id == id) {
                            slot.tx = Some(tx.clone());
                            slot.loading = false;
                            // a shared model holds the sessions its script says once loaded (1 until then, with none set)
                            if slot.capacity > 0 {
                                slot.capacity = made.places.max(1);
                            }
                            // what it holds by the plan it loaded with, over the estimate made before the load
                            slot.holds(made.held, maps_on_host);
                            slot.aside_at_load = slot.aside.as_ref().map_or(0, |aside| aside.layers);
                        }
                        // sessions waiting to share it, or for its load to end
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
                };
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
        static SESSIONS: AtomicU64 = AtomicU64::new(0);
        Session {
            inner: Arc::clone(&self.inner),
            slot,
            id: SESSIONS.fetch_add(1, Ordering::Relaxed),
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
        let mut places = vec![inner.place(spec, device.clone())];
        let place = &places[0].place;
        if places_itself(spec) {
            // its own plan, while it is not loaded (loaded, the device's free memory no longer has it in)
            let key = spec.key();
            let loaded = inner.lock().slots.iter().any(|s| s.key == key);
            let mut report = host(place.need);
            let others = inner.lock().others(&[]);
            report.plan = (!loaded).then(|| self_plan(spec, &device, &others)).flatten();
            if report.plan.as_ref().is_some_and(|plan| plan.refused.is_some()) {
                report.fit = Fit::TooLarge;
            }
            return report;
        }
        if place.gpu.is_none() {
            return host(place.need);
        }
        // where an open would load it now
        let choose = |places: &[Candidate]| match inner.choose(&inner.lock(), spec, places, true) {
            Choice::Load(index, _) => (index, true),
            Choice::Make(index, _) => (index, false),
            Choice::Wait | Choice::Refuse(_) => (0, false),
        };
        let (mut index, easy) = choose(&places);
        let elsewhere = inner.lock().loaded_elsewhere(spec, &places[0]);
        if (!easy || elsewhere) && inner.may_go_elsewhere(spec, &places[0]) {
            places.extend(inner.other_places(spec, &device));
            index = choose(&places).0;
        }
        let Candidate {
            device,
            place,
            weights_key,
        } = places.swap_remove(index);
        let gpu = place.gpu.unwrap_or_default();
        let memory = (inner.hooks.device_memory)(&gpu, &device);
        let memory = memory.unwrap_or_default();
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
        (self.inner.hooks.device_memory)(&device::device_name(&device), &device)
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
                gpus: Vec::new(),
                aside: None,
            });
            if slot.busy {
                model.busy += 1;
            } else {
                model.idle += 1;
            }
            let counted = weights.entry(slot.weights_key.as_str()).or_default();
            // one that placed itself says what it holds: on its GPUs, the experts in RAM and the conversations kept there
            let mut bytes = if slot.placed.is_empty() {
                slot.need.working_bytes
            } else {
                slot.mapped + slot.parked
            };
            if *counted < slot.need.weights_bytes {
                bytes += slot.need.weights_bytes - *counted;
                *counted = slot.need.weights_bytes;
            }
            model.bytes += bytes;
            if slot.aside.is_some() {
                model.aside.clone_from(&slot.aside);
            }
            let own = slot.gpu.iter().map(|gpu| GpuHeld {
                device: gpu.clone(),
                bytes,
                ..GpuHeld::default()
            });
            model.bytes += slot.placed.iter().map(|held| held.bytes).sum::<u64>();
            for held in own.chain(slot.placed.iter().cloned()) {
                match model.gpus.iter_mut().find(|gpu| gpu.device == held.device) {
                    Some(gpu) => {
                        gpu.bytes += held.bytes;
                        gpu.movable += held.movable;
                    }
                    None => model.gpus.push(held),
                }
            }
        }
        models.into_values().collect()
    }

    /// Callers waiting in `mode`'s queue.
    pub fn queued(&self, mode: Mode) -> usize {
        self.inner.lock().queues.get(&mode).map_or(0, VecDeque::len)
    }

    /// Unloads idle sessions of `model` (System's Unload). Never interrupts a caller or waits for a call to end.
    /// Allows up to `stop_grace` in total for already returned sessions to finish resetting and free their memory.
    /// Answers how many were unloaded.
    pub fn unload(&self, model: &str) -> usize {
        // Dropping the last session queues Release. An immediate Unload or Remove can beat the worker's
        // acknowledgement even though the caller already has its response. released() wakes this wait.
        let start = Instant::now();
        let grace = self.inner.config.stop_grace;
        let st = self.inner.lock();
        let (mut st, _) = self
            .inner
            .changed
            .wait_timeout_while(st, grace.saturating_sub(start.elapsed()), |st| {
                !st.shutdown && st.slots.iter().any(|s| s.model == model && s.releasing)
            })
            .unwrap_or_else(PoisonError::into_inner);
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
        self.inner
            .workers
            .wait_for(&gone, grace.saturating_sub(start.elapsed()));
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
        .and_then(|device| (hooks.device_memory)(&device::device_name(&device), &device))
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
    /// Of a model on a GPU, the weights its script keeps on the CPU in the process's own memory: the tiles the CPU
    /// repacks them to ([`Inner::repacked`]), and their blocks where the loader does not map them.
    host_weights: u64,
    /// What of the weights the host holds as a file's pages, not the process's own memory: a GGUF's on the CPU, which
    /// the loader maps (weights/gguf.rs), and the experts a model that places itself keeps in RAM (Qwen4's, mapped
    /// from its body). Not the blocks of a matrix the CPU repacks: they are read once, as its tiles are built, and the
    /// tiles are the process's own ([`Inner::repacked`]).
    mapped: u64,
    /// One of the small models (speech, embedding, reranking: every mode but [`Mode::large`]'s), for which a large one steps
    /// aside ([`MakeRoom::StepAside`]).
    small: bool,
}

/// A device a model may load on, and what it takes there.
struct Candidate {
    device: Device,
    place: Placement,
    /// What its sessions there share weights by: the model, the dtype and the device.
    weights_key: String,
}

/// How a load would be admitted ([`Inner::admission`]).
#[derive(Debug, PartialEq, Eq)]
struct Admission {
    /// What it counts on the host and on the GPU.
    charged: (u64, u64),
    /// The slots that are to free a part of the GPU first ([`Inner::step_aside`]).
    aside: Vec<u64>,
    /// The idle slots (their places) to unload for it.
    gone: Vec<usize>,
    /// The bytes that move or go for it.
    moves: u64,
    /// It fits and leaves too little for the loaded models' calls.
    crowded: bool,
}

impl Admission {
    /// Whether it changes nothing of the others.
    fn easy(&self) -> bool {
        self.aside.is_empty() && self.gone.is_empty() && !self.crowded
    }
}

/// Why a load is not admitted.
#[derive(Debug)]
struct Refused {
    refusal: Refusal,
    /// For want of the GPU's memory alone.
    gpu_only: bool,
}

/// Where a load goes of its candidates (their places), and how ([`Inner::choose`]).
enum Choice {
    /// Here, the others left as they are.
    Load(usize, Admission),
    /// Here, where the least has to move or go for it.
    Make(usize, Admission),
    /// Once the loads under way have ended, which changes what there is.
    Wait,
    Refuse(Box<Refusal>),
}

/// A load for a session thread ([`Inner::spawn`]).
struct Load {
    id: u64,
    control: Arc<Control>,
    need: Need,
    device: Device,
    /// The slots whose threads it waits for.
    leaving: Vec<u64>,
    /// What others will take of the GPUs ([`State::others`]).
    others: Vec<(String, i64)>,
    /// [`OpenBounds::checked`].
    checked: Vec<CheckedFile>,
}

impl Placement {
    /// What the host and the GPU take of `need_now` (the whole need, or the working memory alone when the weights are
    /// there already).
    fn split(&self, need_now: u64) -> (u64, u64) {
        match self.gpu {
            Some(_) => {
                let loads = need_now > self.need.working_bytes;
                let weights = if loads { self.host_weights } else { 0 };
                (self.need.working_bytes.min(need_now).saturating_add(weights), need_now)
            }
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
    /// What the GPU lacks for it with the loads under way there and the loaded models' calls ([`State::gpu_calls`]): what
    /// others are to free by stepping aside.
    gpu_short: u64,
    threads_full: bool,
    over_limit: bool,
    over_free: bool,
    over_gpu: bool,
}

impl Check {
    fn fits(&self) -> bool {
        !self.threads_full && !self.over_limit && !self.over_free && !self.over_gpu
    }

    /// Short of the GPU's memory and nothing else.
    fn gpu_only(&self) -> bool {
        self.over_gpu && !self.threads_full && !self.over_limit && !self.over_free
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

/// How `spec`'s file `file` is loaded.
fn file_load(spec: &ModelSpec, file: &str) -> FileLoad {
    let found = spec.file_loads.iter().find(|(path, _)| path == file);
    found.map(|(_, load)| load.clone()).unwrap_or_default()
}

/// The bytes of the quantized tensors of `spec`'s GGUF files, which a load on the CPU maps rather than copies
/// (weights/gguf.rs; its f32, f16 and bf16 tensors are dequantized into memory of its own); `None` when a header does
/// not read (a file not there yet).
fn gguf_quantized_bytes(spec: &ModelSpec, on_cpu: bool) -> Option<u64> {
    let kept = |file: &String| {
        let load = spec.file_loads.iter().find(|(path, _)| path == file);
        load.is_some_and(|(_, load)| load.on_cpu(&spec.settings))
    };
    let mut total = 0u64;
    for file in spec
        .files
        .iter()
        .filter(|f| extension(f) == "gguf" && (on_cpu || kept(f)))
    {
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

/// The sessions that may hold one loaded model of `spec` at once: [`batches`], and one of an image or a video model, whose
/// next caller waits for it: a second copy would only take the GPU's memory from the first, and make neither sooner.
/// 0 for a model that is loaded again for each caller at once.
fn places_of(spec: &ModelSpec) -> usize {
    match batches(spec) {
        0 if matches!(spec.mode, Mode::Image | Mode::Video) => 1,
        places => places,
    }
}

/// The plan of a model that places itself on `device` at its settings, where the engine has its planner: Qwen4's
/// (`ml/qwen4.js`, [`crate::ops::qwen4::preview`]). `None` for another model, or one whose files are not its own.
/// `others` is what the other models will take of each GPU ([`State::others`]).
pub(super) fn self_plan(
    spec: &ModelSpec,
    device: &Device,
    others: &[(String, i64)],
) -> Option<moqui_ml_proto::types::PlanReport> {
    if !places_itself(spec) {
        return None;
    }
    let on = device::device_name(device);
    match spec.script.file_name().and_then(|name| name.to_str()) {
        Some("nemochonk.js") => {
            return Some(
                match crate::ops::nemochonk::placement::plan(&spec.settings, device, others) {
                    Ok((_, report)) => report,
                    Err(e) => moqui_ml_proto::types::PlanReport {
                        device: on,
                        refused: Some(e.to_string()),
                        ..Default::default()
                    },
                },
            );
        }
        Some("glimmer.js") => {
            use crate::ops::glimmer::placement;
            let sizes = placement::Sizes::preview(&spec.dir, &spec.files, &spec.settings, device)?;
            return Some(match placement::plan(&spec.settings, device, others, &sizes) {
                Ok((_, report)) => report,
                Err(e) => moqui_ml_proto::types::PlanReport {
                    device: on,
                    refused: Some(e.to_string()),
                    ..Default::default()
                },
            });
        }
        Some("qwen4.js") => {}
        _ => return None,
    }
    crate::ops::qwen4::preview::report_of(&spec.dir, &spec.files, &spec.settings, &on, others)
}

/// Which `idle` slots (their places, whether a chat model's, in the order they would go) are unloaded for a model that
/// places itself, and its plan then (`plan` with those gone): other chat models while the plan leaves layers in RAM,
/// unless the settings choose that (`in_ram_by_choice`); the small ones too only where it refuses. None where that does
/// not better the plan.
fn unloads_for_plan(
    idle: &[(usize, bool)],
    in_ram_by_choice: bool,
    plan: impl Fn(&[usize]) -> Option<moqui_ml_proto::types::PlanReport>,
) -> (Vec<usize>, Option<moqui_ml_proto::types::PlanReport>) {
    let Some(now) = plan(&[]) else {
        return (Vec::new(), None);
    };
    let in_ram = |plan: &moqui_ml_proto::types::PlanReport| match &plan.refused {
        Some(_) => usize::MAX,
        None if in_ram_by_choice => 0,
        None => plan.cpu_layers,
    };
    let mut gone = Vec::new();
    let (mut kept, mut best) = (0, now);
    for &(index, chat) in idle {
        if in_ram(&best) == 0 || (!chat && best.refused.is_none()) {
            break;
        }
        gone.push(index);
        match plan(&gone) {
            Some(then) if in_ram(&then) < in_ram(&best) => (kept, best) = (gone.len(), then),
            _ => {}
        }
    }
    gone.truncate(kept);
    (gone, Some(best))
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

/// `need` of `spec` on a GPU: its calls' working memory there is its settings' `gpu_working_mb` where that is less than its
/// working memory, which its script's heap is given all the same.
fn gpu_need(spec: &ModelSpec, need: Need) -> Need {
    let working_bytes = match setting_mb(spec, "gpu_working_mb") {
        0 => need.working_bytes,
        said => said.min(need.working_bytes),
    };
    Need { working_bytes, ..need }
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
        // with no idle time a session is unloaded as it is let go
        if inner.config.idle_unload_minutes > 0 {
            inner.reap(Instant::now());
        }
        inner.move_back(Instant::now());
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

    /// `spec` on `device`.
    fn place(&self, spec: &ModelSpec, device: Device) -> Candidate {
        #[cfg(test)]
        if let Some(first) = self.pretended(spec).into_iter().next() {
            return first;
        }
        let on = device::device_name(&device);
        Candidate {
            place: self.placement(spec, &device),
            weights_key: format!("{}\u{1}{:?}\u{1}{on}", spec.id, spec.dtype),
            device,
        }
    }

    /// `spec` on the GPUs besides `first` it may load on ([`device::other_gpus`]).
    fn other_places(&self, spec: &ModelSpec, first: &Device) -> Vec<Candidate> {
        #[cfg(test)]
        if !self.pretended(spec).is_empty() {
            return self.pretended(spec).split_off(1);
        }
        let others = device::other_gpus(first);
        others.into_iter().map(|device| self.place(spec, device)).collect()
    }

    /// Whether `spec` may load on another GPU than `first`: no device is named for it (or the one `auto` takes, with its
    /// `other_gpus` setting: a family's variant, which is not to load on the CPU), and it does not place itself.
    fn may_go_elsewhere(&self, spec: &ModelSpec, first: &Candidate) -> bool {
        let allowed = spec.settings.get("other_gpus").and_then(serde_json::Value::as_bool) == Some(true);
        let unnamed = allowed || self.device_kind(spec) == DeviceKind::Auto;
        unnamed && first.place.gpu.is_some() && !places_itself(spec)
    }

    /// The device a session of `spec` opens.
    fn session_device(&self, spec: &ModelSpec) -> crate::error::Result<Device> {
        device::device(self.device_kind(spec))
    }

    /// Where `spec` is held on `device` and what it needs there: on a GPU measured from its files at the dtype each
    /// loads at there (kept per spec and device, as the files are read only for that), else
    /// [`Inner::effective_need`].
    fn placement(&self, spec: &ModelSpec, device: &Device) -> Placement {
        let small = !spec.mode.large();
        if places_itself(spec) {
            let tiles = self.repacked(spec, device).tiles;
            let mut working = working_of(&spec.need) + parked_bytes(spec) + setting_mb(spec, "engram_cache_mb") + tiles;
            if spec.script.ends_with("nemochonk.js") {
                if let Some(plan) = self_plan(spec, device, &[]) {
                    // Charge the CPU cache even at a larger than default context. When
                    // mapping is disabled the expert matrices are private memory too.
                    if device.is_cpu() {
                        working = working.max(plan.cache + parked_bytes(spec) + 1024 * MIB + tiles);
                    }
                    if !crate::weights::gguf::maps(self.config.map_weights) {
                        working = working
                            .saturating_add(crate::ops::nemochonk::placement::host_weights(&plan, &spec.settings));
                    }
                }
            }
            return Placement {
                gpu: None,
                need: Need {
                    weights_bytes: 0,
                    working_bytes: working,
                    exact: true,
                },
                host_weights: 0,
                mapped: self.mapped_bytes(spec, device),
                small,
            };
        }
        if device.is_cpu() {
            let mut need = self.effective_need(spec, None);
            let repacked = self.repacked(spec, device);
            // a mapped matrix's blocks give way to its tiles; blocks of the process's own stay beside them
            need.weights_bytes = need
                .weights_bytes
                .saturating_sub(self.maps_blocks(repacked.blocks))
                .saturating_add(repacked.tiles);
            return Placement {
                gpu: None,
                need,
                host_weights: 0,
                mapped: self.mapped_bytes(spec, device),
                small,
            };
        }
        let gpu = device::device_name(device);
        let key = format!("{}\u{1}{gpu}\u{1}{:?}", spec.key(), spec.need);
        if let Some(need) = lock_map(&self.gpu_needs).get(&key) {
            return Placement {
                gpu: Some(gpu),
                need: gpu_need(spec, *need),
                host_weights: self.host_weights(spec, device),
                mapped: self.mapped_bytes(spec, device),
                small,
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
            need: gpu_need(spec, need),
            host_weights: self.host_weights(spec, device),
            mapped: self.mapped_bytes(spec, device),
            small,
        }
    }

    /// The bytes of the files `spec`'s script keeps on the CPU though the model is on a GPU (an image model's text
    /// encoder), where they are not mapped.
    fn host_weights(&self, spec: &ModelSpec, device: &Device) -> u64 {
        let tiles = self.repacked(spec, device).tiles;
        if crate::weights::gguf::maps(self.config.map_weights) {
            return tiles;
        }
        let kept = spec.file_loads.iter().filter(|(_, load)| load.on_cpu(&spec.settings));
        kept.filter_map(|(path, _)| std::fs::metadata(spec.dir.join(path)).ok())
            .fold(tiles, |sum, file| sum.saturating_add(file.len()))
    }

    /// `blocks` where the loader maps a GGUF's, else none.
    fn maps_blocks(&self, blocks: u64) -> u64 {
        if crate::weights::gguf::maps(self.config.map_weights) {
            blocks
        } else {
            0
        }
    }

    /// What the CPU repacks of `spec` with its session on `device`: of all its files on the CPU, else of those its script
    /// keeps there. Built at a model's first call, so a load admitted between another's load and its first call does not
    /// see them in the system's figure. Read from the headers once, as [`Inner::mapped_bytes`]'s are.
    fn repacked(&self, spec: &ModelSpec, device: &Device) -> Repacked {
        let loads: Vec<(&String, FileLoad)> = spec
            .files
            .iter()
            .map(|file| (file, file_load(spec, file)))
            .filter(|(_, load)| device.is_cpu() || load.on_cpu(&spec.settings))
            .collect();
        if loads.is_empty() {
            return Repacked::default();
        }
        let key = format!(
            "{}\u{1}{}\u{1}{:?}\u{1}{:?}",
            spec.key(),
            device.is_cpu(),
            spec.need,
            spec.file_sha256
        );
        if let Some(repacked) = lock_map(&self.repacked).get(&key) {
            return *repacked;
        }
        let paths: Vec<PathBuf> = loads.iter().map(|(file, _)| spec.dir.join(file)).collect();
        let is = |path: &std::path::Path, kind: &str| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(kind));
        let ggufs = paths.iter().map(PathBuf::as_path).filter(|path| is(path, "gguf"));
        // the token table is the output head too where the model says a token and has no other head
        let tied = matches!(spec.mode, Mode::Chat | Mode::Classify) && device.is_cpu();
        let mut repacked = repack::of_ggufs(ggufs, tied);
        if device.is_cpu() && spec.settings.get("quantize").is_some_and(|q| q.is_string()) {
            for ((_, load), path) in loads.iter().zip(&paths).filter(|((_, load), _)| load.quantize) {
                if is(path, "safetensors") {
                    let tiles = repack::of_quantized(path, load.only.as_deref());
                    repacked.tiles = repacked.tiles.saturating_add(tiles);
                }
            }
        }
        // files not here yet are read again at the next open
        if paths.iter().all(|path| path.is_file()) {
            lock_map(&self.repacked).insert(key, repacked);
        }
        repacked
    }

    /// What `spec` keeps on the host as its files' mapped pages. Ordinary CPU models map a GGUF's quantized tensors
    /// ([`gguf_quantized_bytes`]). Glimmer also maps its BF16 embedding on the CPU beside a GPU, and expands DFlash
    /// selectors and convolution projections. Qwen4 maps every quantized CPU tensor but `token_embd.weight` (read by row, as the
    /// engram is, not mapped; its MTP block is counted whether its settings load it or not), beside a GPU the experts
    /// its plan leaves in RAM. Nothing where mapping is off (`ml@map-weights`, a system other than Unix). Less the blocks of
    /// the matrices the CPU repacks ([`Inner::repacked`]), read once and evictable; the experts are read from their
    /// blocks on every CPU (moe_swiglu_cpu, indexed_matmul_t), never packed. A loaded model that says what it mapped (Qwen4's `mapped_bytes`, by the plan
    /// it loaded with) sets its slot's figure in place of this estimate.
    ///
    /// Read from the files' headers once for the spec's key, its need (which a file of another size changes) and its
    /// files' hashes, and the device, and kept for the engine's life; a self-placed model's estimate is its first
    /// plan's, which a plan made again at its load (against the GPUs' free memory then) may change.
    fn mapped_bytes(&self, spec: &ModelSpec, device: &Device) -> u64 {
        if !crate::weights::gguf::maps(self.config.map_weights) {
            return 0;
        }
        if !places_itself(spec) && !device.is_cpu() && !spec.file_loads.iter().any(|(_, l)| l.on_cpu(&spec.settings)) {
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
            gguf_quantized_bytes(spec, device.is_cpu())
        } else if spec.script.ends_with("nemochonk.js") {
            self_plan(spec, device, &[])
                .filter(|p| p.refused.is_none())
                .as_ref()
                .map(|plan| crate::ops::nemochonk::placement::mapped(plan, &spec.settings))
        } else if spec.script.ends_with("glimmer.js") {
            crate::ops::glimmer::placement::Sizes::preview(&spec.dir, &spec.files, &spec.settings, device)
                .map(|sizes| sizes.mapped_bytes(true))
        } else if device.is_cpu() {
            crate::ops::qwen4::preview::body_of(&spec.dir, &spec.files, &spec.settings)
                .and_then(|body| moqui_ml_meta::store::gguf::quantized_bytes_except(&body, &["token_embd.weight"]))
        } else {
            self_plan(spec, device, &[])
                .filter(|plan| plan.refused.is_none())
                .map(|plan| plan.host_experts)
        };
        // kept only when the files read: one not there yet is read again at the next open
        let Some(mapped) = mapped else { return 0 };
        let mapped = mapped.saturating_sub(self.repacked(spec, device).blocks);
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
        let files: Vec<(PathBuf, FileLoad)> = spec
            .files
            .iter()
            .filter(|f| matches!(extension(f).as_str(), "safetensors" | "gguf"))
            .map(|f| (spec.dir.join(f), file_load(spec, f)))
            // a file the script keeps on the CPU takes nothing of the GPU
            .filter(|(_, load)| gpu.is_none() || !load.on_cpu(&spec.settings))
            .collect();
        if files.is_empty() || !files.iter().all(|(f, _)| f.is_file()) {
            return None;
        }
        // where the session's device holds them; the CPU when it does not open (as a session then fails)
        let on = gpu.unwrap_or_else(|| held_on(self.device_kind(spec)).into());
        let quantize = Quantized::of(&spec.settings);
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

    /// Waits a little (until `until` at most) for something to change, the caller's thread held meanwhile.
    fn hold_turn<'a>(&'a self, mut st: MutexGuard<'a, State>, until: Instant) -> MutexGuard<'a, State> {
        st.reserved += 1;
        let wait = until.saturating_duration_since(Instant::now()).min(GIVE_UP_POLL);
        let mut st = self
            .changed
            .wait_timeout(st, wait)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
        st.reserved -= 1;
        st
    }

    /// Where `spec` loads of `places`. A GPU that holds its weights, else the first with room, the others left as they are;
    /// else the one where the least moves or is unloaded for it.
    ///
    /// Two wait for loads under way instead, since a load's memory is partly taken and partly not while it runs: a small
    /// model that needs room made (what a large one can free is known once it has loaded: a call's speech and the model
    /// that answers it load together), and a model that places itself, whose plan is made of what is free.
    fn choose(&self, st: &State, spec: &ModelSpec, places: &[Candidate], steps_aside: bool) -> Choice {
        let mut admissions: Vec<_> = places.iter().map(|at| self.admission(st, at, steps_aside)).collect();
        if places_itself(spec) || places[0].place.gpu.is_none() {
            let waits = places_itself(spec) && st.loads_on(None);
            return match admissions.swap_remove(0) {
                Ok(_) if waits => Choice::Wait,
                Ok(admission) => Choice::Load(0, admission),
                Err(no) => Choice::Refuse(Box::new(no.refusal)),
            };
        }
        let easy = |at: usize| admissions[at].as_ref().is_ok_and(Admission::easy);
        let holds = |at: &usize| st.slots.iter().any(|s| s.weights_key == places[*at].weights_key);
        let order = || (0..places.len()).filter(holds).chain(0..places.len());
        if let Some(index) = order().find(|&at| easy(at)) {
            let admission = admissions.swap_remove(index);
            return admission.map_or_else(
                |no| Choice::Refuse(Box::new(no.refusal)),
                |admission| Choice::Load(index, admission),
            );
        }
        let gpus: Vec<&str> = places.iter().filter_map(|at| at.place.gpu.as_deref()).collect();
        let steps = |s: &Slot| s.make_room == MakeRoom::StepAside && gpus.iter().any(|gpu| s.is_on(gpu));
        let room_to_make = st.slots.iter().any(steps)
            || admissions.iter().all(|a| match a {
                Ok(admission) => !admission.gone.is_empty(),
                Err(no) => no.gpu_only,
            });
        let waits = places[0].place.small && room_to_make && st.loads_on(Some(&gpus));
        let least = admissions
            .iter()
            .enumerate()
            .filter_map(|(at, a)| Some((at, a.as_ref().ok()?.moves)));
        let least = least.min_by_key(|(_, moves)| *moves).map(|(at, _)| at);
        if waits {
            return Choice::Wait;
        }
        let index = least.unwrap_or(0);
        match admissions.swap_remove(index) {
            Ok(admission) => Choice::Make(index, admission),
            Err(no) => Choice::Refuse(Box::new(no.refusal)),
        }
    }

    /// How a load at `at` would be admitted: with idle sessions unloaded (least recently used first) for a thread or
    /// memory, and only when unloading them makes it fit; refused with the numbers when it cannot fit. Where only a
    /// GPU's memory is short for a small model, those that step aside are to free it ([`Admission::aside`]), unless
    /// `steps_aside` is false, before any is unloaded. The memory free is read here, under the lock and after any wait for
    /// a thread, so a load that finished meanwhile is seen. Nothing is changed yet.
    fn admission(&self, st: &State, at: &Candidate, steps_aside: bool) -> Result<Admission, Refused> {
        let (place, device, weights_key) = (&at.place, &at.device, at.weights_key.as_str());
        let max = self.config.max_concurrent.max(1);
        let limit = self.limit();
        let need = &place.need;
        let gpu = place.gpu.as_deref();
        let host_free = (self.hooks.memory)(st.mapped_held()).available_bytes;
        let gpu_free = gpu
            .and_then(|gpu| (self.hooks.device_memory)(gpu, device))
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
            let gpu_then = gpu_free.map(|free| free.saturating_add(gpu_held.saturating_sub(gpu_left)));
            let device_available = gpu_then.map(|free| free.saturating_sub(gpu_loading));
            // with every slot left busy, the thread was granted: only memory can refuse; one that stays takes none
            let threads = left().filter(|(_, s)| s.busy || s.may_go()).count();
            let threads_full = threads >= max && left().any(|(_, s)| s.may_go());
            Check {
                need_now,
                host_now,
                gpu_now,
                held: host_left,
                available,
                device_available,
                gpu_short: gpu.zip(gpu_then).map_or(0, |(gpu, free)| {
                    let calls = st.gpu_calls(gpu, gone);
                    gpu_loading
                        .saturating_add(gpu_now)
                        .saturating_add(calls)
                        .saturating_sub(free)
                }),
                threads_full,
                over_limit: limit.is_some_and(|l| host_left.saturating_add(host_now) > l),
                over_free: available.is_some_and(|a| host_now > a),
                over_gpu: device_available.is_some_and(|a| gpu_now > a),
            }
        };
        let now = check(st, &[]);
        let mut gone: Vec<usize> = Vec::new();
        let mut then = now.clone();
        let mut aside = Vec::new();
        loop {
            let gpu_only = then.gpu_only();
            // it may fit in what is free now and leave the others' calls no memory
            if let Some(slots) = gpu
                .filter(|_| steps_aside && place.small && then.gpu_short > 0 && (gpu_only || then.fits()))
                .and_then(|gpu| st.stepping_aside(gpu, &then, &gone, limit))
            {
                aside = slots;
                break;
            }
            if then.fits() {
                break;
            }
            // short only of the GPU's memory: an idle session elsewhere would free none of it
            let next = st
                .slots
                .iter()
                .enumerate()
                .filter(|(i, s)| s.may_go() && !gone.contains(i) && (!gpu_only || gpu.is_some_and(|gpu| s.is_on(gpu))))
                .min_by_key(|(_, s)| s.last_used)
                .map(|(i, _)| i);
            let Some(index) = next else {
                // nothing is unloaded for a load that would not fit after all
                return Err(Refused {
                    refusal: self.refusal(place, &now),
                    gpu_only: now.gpu_only(),
                });
            };
            gone.push(index);
            then = check(st, &gone);
        }
        let unloaded = gpu_held.saturating_sub(st.held(gpu, &gone).1);
        let moved = if aside.is_empty() { 0 } else { then.gpu_short };
        Ok(Admission {
            charged: (then.host_now, then.gpu_now),
            crowded: then.gpu_short > 0 && aside.is_empty(),
            moves: unloaded.saturating_add(moved),
            aside,
            gone,
        })
    }

    /// The refusal of a load placed as `place`, with the numbers it stood at.
    fn refusal(&self, place: &Placement, at: &Check) -> Refusal {
        Refusal {
            need: place.need,
            need_now: at.need_now,
            available: at.available,
            limit: self.limit(),
            held: at.held,
            gpu: place.gpu.clone().map(|device| {
                Box::new(OnGpu {
                    device,
                    available: at.device_available,
                })
            }),
        }
    }

    /// Has the slots `ids` free the GPU `gpu` (`device`) for the load of slot `load`, model `model`, admitted to the room
    /// they will make: each in turn until there is enough; whether there is. Called with no lock held, since each does so
    /// on its own thread between two steps; the load's slot has its place meanwhile.
    fn step_aside(&self, ids: &[u64], model: &str, load: u64, gpu: &str, device: &Device) -> bool {
        let free = || (self.hooks.device_memory)(gpu, device).and_then(|memory| memory.available_bytes);
        let deadline = Instant::now() + ROOM_WAIT;
        for id in ids {
            let (done, answer) = mpsc::channel();
            {
                let st = self.lock();
                // every load under way there, this one among them, and the loaded models' calls; or all it can
                let wanted = st.gpu_loading(gpu).saturating_add(st.gpu_calls(gpu, &[]));
                let Some(slot) = st.slots.iter().find(|s| s.id == *id) else {
                    continue;
                };
                let most = free().unwrap_or(0).saturating_add(slot.can_free(gpu));
                let message = ToWorker::MakeRoom {
                    device: gpu.to_string(),
                    bytes: wanted.min(most),
                    done,
                };
                if !slot.tx.as_ref().is_some_and(|tx| tx.send(message).is_ok()) {
                    continue;
                }
            }
            // its failure is logged there, and seen in what is free below
            let _ = answer.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            let mut st = self.lock();
            if let Some(slot) = st.slots.iter_mut().find(|s| s.id == *id) {
                slot.room_since = None;
                if let Some(aside) = &mut slot.aside {
                    aside.model = Some(model.to_string());
                    tracing::info!(
                        "{} keeps {} of its {} layers' experts in RAM, to make room on {gpu} for {model}",
                        slot.model,
                        aside.layers,
                        aside.of
                    );
                }
            }
            drop(st);
            if self.has_room(load, gpu, free()) {
                return true;
            }
        }
        self.has_room(load, gpu, free())
    }

    /// Whether the GPU `gpu`, with `free` bytes free, has slot `load`'s part. What other loads there take is not in it: a
    /// load that needs room made waits for them first ([`Inner::choose`]), and one that came since fits beside this one's.
    fn has_room(&self, load: u64, gpu: &str, free: Option<u64>) -> bool {
        let st = self.lock();
        let charged = |s: &&Slot| s.id == load && s.gpu.as_deref() == Some(gpu);
        let needed = st.slots.iter().find(charged).map_or(0, |s| s.gpu_charged);
        free.is_none_or(|free| free >= needed)
    }

    /// What a load of `spec` takes on each GPU by its own plan, for a model that places itself (none for another, or one
    /// whose plan refuses). Idle models are unloaded for it as [`unloads_for_plan`] says.
    fn place_itself(&self, st: &mut State, spec: &ModelSpec, device: &Device) -> Vec<GpuHeld> {
        if !places_itself(spec) {
            return Vec::new();
        }
        let plan = |gone: &[usize]| self_plan(spec, device, &st.others(gone));
        let mut idle: Vec<(usize, &Slot)> = st
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.may_go() && (s.gpu.is_some() || !s.placed.is_empty()))
            .collect();
        idle.sort_by_key(|(_, s)| (!s.mode.large(), s.last_used));
        let idle: Vec<(usize, bool)> = idle.iter().map(|(i, s)| (*i, s.mode.large())).collect();
        let in_ram_by_choice = spec.settings.get("cpu_expert_layers").is_some_and(|n| !n.is_null());
        let (gone, plan) = unloads_for_plan(&idle, in_ram_by_choice, plan);
        st.unload(gone);
        let Some(plan) = plan.filter(|plan| plan.refused.is_none() && plan.device != "cpu") else {
            return Vec::new();
        };
        let held = |device: String, bytes: u64| GpuHeld {
            device,
            bytes,
            ..GpuHeld::default()
        };
        let first = held(plan.device, plan.fixed + plan.device_experts);
        let second = plan.second_device.map(|device| held(device, plan.second_used));
        std::iter::once(first).chain(second).collect()
    }

    /// Has the models that moved a part to RAM take it back where their GPU has had the room for [`BACK_AFTER`]
    /// ([`State::going_back`]).
    fn move_back(&self, now: Instant) {
        for (tx, device) in self.lock().going_back(now, &|gpu| self.free_of(gpu)) {
            let _ = tx.send(ToWorker::MoveBack { device });
        }
    }

    /// What the GPU named `gpu` has free.
    fn free_of(&self, gpu: &str) -> Option<u64> {
        #[cfg(test)]
        if lock_map(&self.pretend_gpus).iter().any(|name| name == gpu) {
            return (self.hooks.device_memory)(gpu, &Device::Cpu)?.available_bytes;
        }
        let device = DeviceKind::parse(gpu).ok().and_then(|kind| device::device(kind).ok())?;
        (self.hooks.device_memory)(gpu, &device)?.available_bytes
    }

    /// Slot `id`'s model asks to take its next part back to `gpu`: the bytes to stay free there beside it, and the part's
    /// place is taken until it says what it holds; `None` where another load is under way there or the room went.
    fn may_go_back(&self, id: u64, gpu: &str, free: &dyn Fn(&str) -> Option<u64>) -> Option<u64> {
        let mut st = self.lock();
        let index = st.slots.iter().position(|s| s.id == id)?;
        let (held, keep) = st.room_to_go_back(index, free)?;
        if held.device != gpu {
            return None;
        }
        let part = (gpu.to_string(), held.back);
        st.slots[index].returning = Some(part);
        Some(keep)
    }

    /// Starts slot `id`'s session thread for `spec` and waits for its load (for at most the load's deadline and the
    /// stop grace: a load stuck outside the script is closed and refused). The load begins once the threads of the slots
    /// `leaving` have given their models' memory back (or after the stop grace), which its own plan may read.
    fn spawn(
        self: &Arc<Self>,
        spec: &ModelSpec,
        load: Load,
    ) -> Result<(Sender<ToWorker>, worker::LoadedAs), SessionError> {
        let Load {
            id,
            control,
            need,
            device,
            leaving,
            others,
            checked,
        } = load;
        let need = &need;
        let maps_on_host = !device.is_metal();
        let holder = Arc::downgrade(self);
        let asked = Arc::downgrade(self);
        let fail = |kind| SessionError::new(&spec.id, spec.mode, kind);
        let heap = script_heap_bytes(self.config.heap_floor_mb, need);
        let (tx, inbox) = mpsc::channel();
        let (loaded_tx, loaded): (Sender<Result<worker::LoadedAs, SessionError>>, Receiver<_>) = mpsc::channel();
        let hook = Arc::clone(&self.hooks.logger);
        let model = spec.id.clone();
        let weak = Arc::downgrade(self);
        let start = Start {
            speech: Arc::clone(&self.speech),
            gpu: (!device.is_cpu()).then(|| device::device_name(&device)),
            model: spec.id.clone(),
            mode: spec.mode,
            script: spec.script.clone(),
            script_sha256: spec.script_sha256.clone(),
            settings: spec.settings.clone(),
            dir: spec.dir.clone(),
            files: spec.files.clone(),
            file_sha256: spec.file_sha256.clone(),
            checked,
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
            holds: Box::new(move |held| {
                if let Some(inner) = holder.upgrade() {
                    if let Some(slot) = inner.lock().slots.iter_mut().find(|s| s.id == id) {
                        slot.holds(held, maps_on_host);
                    }
                }
            }),
            may_go_back: Box::new(move |gpu| {
                let inner = asked.upgrade()?;
                inner.may_go_back(id, gpu, &|gpu| inner.free_of(gpu))
            }),
            others,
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
            if s.holders.len() > 1 {
                // another session still holds the shared model: it goes on, and a waiting session may join
                if let Some(at) = s.holders.iter().position(|holder| holder == caller) {
                    s.holders.swap_remove(at);
                }
                self.changed.notify_all();
                return;
            }
            s.holders.clear();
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
    /// Its own number, where several share the slot.
    id: u64,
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
                session: self.id,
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
        if self.shared {
            let _ = self.tx.send(ToWorker::Left { session: self.id });
        }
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
