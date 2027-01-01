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

//! The built-in engine behind the `local` protocol (plans/archive/Machine-Learning.md §2.2, §2.3, §2.6; phase M5a):
//! [`BuiltIn`] is the [`LocalEngine`] on the engine in its helper process ([`super::remote::RemoteEngine`],
//! plans/archive/ML-Helper.md H-4), and [`install`] registers it when the server starts. Reference:
//! docs/ai/Built-In-Models.md, "The engine in the facade".
//!
//! - **A model on the local endpoint names a catalog id** (`LlmModel.providerModel`, conf `model@name`), such as
//!   `qwen3-embedding-0.6b`: the entry of that id in the components' catalogs ([`super::models::Sources::catalog`]).
//!   Its script is the component file its `script` names, its script libraries every component's `ml/`, and its files
//!   those in the store's directory of the id ([`ModelSpec::from_catalog`]). A name in no catalog answers
//!   [`LocalError::NotBuiltIn`]; a mode the entry does not have, [`LocalError::Invalid`].
//! - **Not downloaded** (a file missing or of the wrong size in the store) answers [`LocalError::NotDownloaded`], which
//!   callers see as not configured. With `ml@download` `auto` that first starts a fetch in the background, and the answer
//!   says how far it is; a failed fetch is tried again a minute later at the earliest, the wait doubling up to six
//!   hours, and one that would fail the same way again (a hash mismatch, a refused file, no disk space) not until a
//!   restart or [`BuiltIn::retry_fetch`]. A shutdown stops a fetch in flight. `ask` and `never` only say how the files
//!   arrive (`moqui models fetch`, or copied in).
//! - **Each call** opens a session of the model for the caller (the user, else `system`: the key of the engine's fair
//!   share), with the model's `api-config` as its options under the call's own, makes one request and lets the session
//!   go; the engine keeps the model loaded for the next caller. The [`Call`]'s deadline bounds the wait for a session
//!   thread and is the session's timeout; a cancel ends the wait or stops the request (a watcher polls the token, and is
//!   woken when the call ends). A first load once started runs to its end, so the model is there for the next call. A
//!   speech frame the callback refuses stops the request and ends the call with `Ok`. A restart or shutdown during a
//!   call answers `notBuiltIn`, and so does a call in flight when the helper ends (its next call opens a session in the
//!   helper started again).
//! - **A model added by hand or with settings of its own** has an `LlmLocalModel` row ([`super::rows`]), which the
//!   engine reads by the name through [`Rows`] (the entity cache) at each call. A row with a location is a model added
//!   from disk (D13): its directory or weight file held to `ml@models-location` and `ml@model-roots` (symbolic links
//!   resolved), its files the safetensors, GGUF and data files there, and its script a component's model script or a
//!   `.js` file directly in its directory, which runs only once confirmed and pinned to the SHA-256 it was confirmed
//!   with (the session checks it again at every open). Any row's settings apply over the catalog entry's: its
//!   `settingsJson`, `contextLength` as the script's `max_tokens`, `device`, `dtype` (the memory need measured again at
//!   it), and `idleUnloadMinutes`, which unloads an idle model sooner than `ml@idle-unload-minutes` ([`install`]'s
//!   reaper looks every 30 s).
//! - **A catalog model's own files location** (its row's `filesLocation`, [`BuiltIn::apply_files_location`]): its files
//!   are read from that directory in place of its directory in the store, once [`files_location_for`] passes it. A
//!   refused one (a disk not mounted yet) leaves the model with no files, answering why, never the store's, and is
//!   checked again at each use. The engine takes every catalog model's at [`install`], and a row changed since at the
//!   model's next use (or at once from the Built-in page). The helper reads only the directories it was configured
//!   with, so a change of the set restarts it ([`super::remote::RemoteEngine::set_files_locations`]).
//! - **A family** (plans/archive/ML-Helper.md §2.2, H-6): a model on the local endpoint may name a catalog family
//!   (`qwen3-asr`) in place of a model's id. Each session resolves it from the helper's GPUs ([`family_order`]): with
//!   a GPU, the variants meant for one (those for a GPU alone first) on it, each passed over when it does not fit the
//!   GPU's memory and, when it does not open there ([`fallback_of`]: not fitting, the device failing, its load out of
//!   the GPU's memory), given up for the next; then the variants for a CPU on the CPU; a variant's row that names a
//!   device decides its own ([`family_plan`]). A fallback is logged once per model; the last failure answers when none
//!   opens. What it resolved to last is kept ([`BuiltIn::resolution`]) for the Built-in page and `moqui models list`;
//!   each call tells its caller the variant it opened ([`super::Opened`]), which its `LlmCall` row names. A family's
//!   other uses (its status, mode, voices, chat) take that variant, or before any the first for a CPU.
//! - **System's Built-in page** ([`super::admin`]) asks the engine for a model's fit mark ([`BuiltIn::fit_of`]), starts
//!   a download with progress ([`BuiltIn::start_download`], [`BuiltIn::fetch_state`]), loads and unloads a model
//!   ([`BuiltIn::warm`], [`BuiltIn::unload`]) and forgets a cached spec when a row changes ([`BuiltIn::forget`]).
//! - **One per process.** [`install`] registers a dispatcher with [`super::set_engine`] once, and points it at the
//!   engine made from the factory's conf; a later start (a restart in the same process) shuts the old engine down and
//!   takes its place. An engine that does not start, or `ml@enabled` false, is logged, and local models answer
//!   [`LocalError::NotBuiltIn`] with why.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

use moqui_lib::sync::{lock, read, wait_timeout, write};
use serde_json::Value as Json;

use moqui_helper::process::Spawn;
use moqui_ml_meta::catalog::FileLoad;
use moqui_ml_meta::catalog::{Catalog, CatalogEntry, Mode};
use moqui_ml_meta::device::DeviceKind;
use moqui_ml_meta::hardware;
use moqui_ml_meta::store::checked::{CheckedFile, Checks};
use moqui_ml_meta::store::need::{device_class, need_of_files_with, HeldOn, Need};
use moqui_ml_meta::store::{mib, Fetch, Progress, Status, Store, StoreError};
use moqui_ml_proto::types::{
    self as ml, quantizes, weight_files, Chunk, DownloadPolicy, ErrorKind, ModelSpec, Pcm, Request, Response,
    SessionError,
};

use moqui_core::context::ExecutionContextFactory;

use super::live::{give_sound, Listed, LiveEvent, LiveNote, LiveOptions, LiveSession, LiveTraits, Pace};
use super::models::{files_location_for, mount_point, HttpFetch, MlSettings, Sources};
use super::remote::{Event, HelperConf, OpenBounds, RemoteEngine as Engine, RemoteSession as Session};
use super::rows::LocalModelRow;
use super::{
    Call, ChatReply, ChatRequest, Classified, EmbedKind, ImageOptions, LocalEngine, LocalError, MadeImage, MadeVideo,
    ModelStatus, Opened, Segment, SpeakOptions, Timing, TranscribeOptions, TranscribeStream, Transcript, VideoLimits,
    VideoOptions, VideoPart, Voice,
};
use crate::conf::ModelConf;
use crate::provider::CancelToken;

/// How soon a failed automatic fetch is tried again the first time; each failure after doubles it, up to
/// [`FETCH_RETRY_MAX`].
const FETCH_RETRY: Duration = Duration::from_secs(60);
/// The longest wait before an automatic fetch is tried again.
const FETCH_RETRY_MAX: Duration = Duration::from_secs(6 * 3600);
/// How often a call's cancel token is looked at while the engine works.
const CANCEL_POLL: Duration = Duration::from_millis(20);
/// How often the reaper looks for models idle past their own `idleUnloadMinutes`.
const REAP_EVERY: Duration = Duration::from_secs(30);
/// How long a chat model whose info could not be had (its session did not open or answer) is not asked again: its chat
/// tries the model itself and answers why.
const INFO_RETRY: Duration = Duration::from_secs(30);
/// The working memory of a model added by hand whose settings name none (`working_memory_mb`), as a catalog entry's.
const HAND_WORKING_BYTES: u64 = 256 * 1024 * 1024;

/// The most of a failure's detail kept for the Built-in page ([`last_failure`]).
const FAILURE_CHARS: usize = 1000;

/// How long `calls/agent@local-legs` `auto` waits for the helper to say what GPU it has.
const AUTO_WAIT: Duration = Duration::from_secs(10);

/// `calls/agent@local-legs` `auto` on the running engine ([`BuiltIn::auto_legs`]), with the call agent's chat model
/// when it is on the built-in engine (its local name); 1 with none.
pub fn auto_legs(chat: Option<&str>) -> usize {
    active().map_or(1, |engine| engine.auto_legs(chat))
}

/// How the engine reads the `LlmLocalModel` row of a model's name ([`super::rows`]); `None` when there is none.
pub type Rows = Arc<dyn Fn(&str) -> Option<LocalModelRow> + Send + Sync>;

/// The engine of this process, or why there is none.
static ACTIVE: RwLock<Result<Arc<BuiltIn>, String>> = RwLock::new(Err(String::new()));

/// Registers the built-in engine for `factory` (from `moqui_llm::start`): the dispatcher once per process, then an
/// engine from the factory's `ml` conf and components in place of any earlier one. Never fails: an engine that cannot
/// start is logged, and local models answer `notBuiltIn` with why.
pub fn install(factory: &ExecutionContextFactory) {
    // registered once per process: a second start finds it there (or a test's own engine, which stays)
    let _ = super::set_engine(Box::new(Dispatch));
    // the engine of an earlier start goes first, its sessions and any fetch with it (a fetch's locks are let go)
    let old = std::mem::replace(
        &mut *write(&ACTIVE),
        Err("the built-in engine is starting again".to_string()),
    );
    if let Ok(old) = old {
        old.shutdown();
    }
    let settings = MlSettings::of_factory(factory);
    let next = if let Some(why) = settings.refusal.clone() {
        Err(why)
    } else if settings.enabled {
        let sources = Sources::of_factory(factory);
        let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            BuiltIn::new(&settings, sources, |stop| Arc::new(HttpFetch::stopped_by(stop)), None)
                .with_rows(rows_of(factory))
        }));
        match started {
            Ok(engine) => {
                engine.apply_files_locations();
                tracing::info!(
                    models = engine.catalog.models.len(),
                    store = %settings.models_location.display(),
                    download = settings.download_name(),
                    "the built-in engine is ready"
                );
                let engine = Arc::new(engine);
                reap_in_background(&engine);
                Ok(engine)
            }
            Err(_) => {
                tracing::error!("the built-in engine did not start (it panicked); local models answer notBuiltIn");
                Err("the built-in engine failed to start; the server log says why".to_string())
            }
        }
    } else {
        tracing::info!("the built-in engine is off (ml@enabled false)");
        Err("the built-in engine is off (ml@enabled false)".to_string())
    };
    *write(&ACTIVE) = next;
}

/// The rows of the factory's database, through the entity cache; a row that does not read is logged and left out.
fn rows_of(factory: &ExecutionContextFactory) -> Rows {
    let entity = factory.entity();
    Arc::new(move |name| {
        let facade = entity.as_ref()?;
        super::rows::read(facade, name).unwrap_or_else(|error| {
            tracing::error!(
                model = name,
                "the LlmLocalModel row of a built-in model was not read: {error}"
            );
            None
        })
    })
}

/// Unloads, every [`REAP_EVERY`], the models idle past their own `idleUnloadMinutes`, until the engine is let go or
/// stops.
fn reap_in_background(engine: &Arc<BuiltIn>) {
    let weak = Arc::downgrade(engine);
    let started = std::thread::Builder::new()
        .name("ml-idle-reaper".to_string())
        .spawn(move || loop {
            std::thread::sleep(REAP_EVERY);
            let Some(engine) = weak.upgrade() else {
                return;
            };
            if engine.stopping.load(Ordering::SeqCst) {
                return;
            }
            engine.unload_idle_models();
        });
    if let Err(error) = started {
        tracing::error!("the reaper of the built-in models' own idle times did not start: {error}");
    }
}

/// Sets the process's engine state, for a test of what callers see without one.
#[cfg(test)]
pub(crate) fn set_inactive(why: &str) {
    *write(&ACTIVE) = Err(why.to_string());
}

/// The engine of this process ([`install`]), or why there is none.
///
/// # Errors
///
/// Why there is no engine: not installed, off, or it did not start.
pub fn active() -> Result<Arc<BuiltIn>, String> {
    match &*read(&ACTIVE) {
        Ok(engine) => Ok(Arc::clone(engine)),
        Err(why) if why.is_empty() => Err("the built-in engine has not started in this process".to_string()),
        Err(why) => Err(why.clone()),
    }
}

/// Shuts the engine of this process down as the server stops: its helper told to shut down (its sessions closed and
/// their threads waited for) and ended, a bounded wait, so none is still on a GPU when the process exits.
pub fn stop() {
    let active = read(&ACTIVE).as_ref().ok().cloned();
    if let Some(engine) = active {
        engine.shutdown();
    }
}

/// The registered engine: the process's [`BuiltIn`], whichever factory made it last.
struct Dispatch;

impl Dispatch {
    fn engine(model: &ModelConf) -> Result<Arc<BuiltIn>, LocalError> {
        active().map_err(|why| LocalError::NotBuiltIn(format!("model {} is on the built-in engine: {why}", model.id)))
    }
}

impl LocalEngine for Dispatch {
    fn status(&self, model: &ModelConf) -> ModelStatus {
        Self::engine(model).map_or_else(|_| ModelStatus::default(), |engine| engine.status(model))
    }

    fn revision(&self, model: &ModelConf) -> Option<String> {
        Self::engine(model).ok().and_then(|engine| engine.revision(model))
    }

    fn in_memory(&self, model: &ModelConf) -> bool {
        Self::engine(model).is_ok_and(|engine| engine.in_memory(model))
    }

    fn load(&self, model: &ModelConf, call: &Call<'_>) -> Result<(), LocalError> {
        Self::engine(model)?.load(model, call)
    }

    fn fits_beside(&self, model: &ModelConf) -> bool {
        Self::engine(model).is_ok_and(|engine| engine.fits_beside(model))
    }

    fn embed(
        &self,
        model: &ModelConf,
        texts: &[String],
        kind: EmbedKind,
        call: &Call<'_>,
    ) -> Result<Vec<Vec<f32>>, LocalError> {
        Self::engine(model)?.embed(model, texts, kind, call)
    }

    fn classify(
        &self,
        model: &ModelConf,
        text: &str,
        labels: &[String],
        instruction: Option<&str>,
        schema: Option<&Json>,
        call: &Call<'_>,
    ) -> Result<Classified, LocalError> {
        Self::engine(model)?.classify(model, text, labels, instruction, schema, call)
    }

    fn transcribe(
        &self,
        model: &ModelConf,
        pcm16k: &[f32],
        options: &TranscribeOptions,
        call: &Call<'_>,
    ) -> Result<Transcript, LocalError> {
        Self::engine(model)?.transcribe(model, pcm16k, options, call)
    }

    fn open_transcribe(
        &self,
        model: &ModelConf,
        options: &TranscribeOptions,
        call: &Call<'_>,
    ) -> Result<Box<dyn TranscribeStream>, LocalError> {
        Self::engine(model)?.open_transcribe(model, options, call)
    }

    fn open_live(
        &self,
        model: &ModelConf,
        options: &LiveOptions,
        call: &Call<'_>,
    ) -> Result<Box<dyn LiveSession>, LocalError> {
        Self::engine(model)?.open_live(model, options, call)
    }

    fn voices(&self, model: &ModelConf, call: &Call<'_>) -> Result<Vec<Voice>, LocalError> {
        Self::engine(model)?.voices(model, call)
    }

    fn speak(
        &self,
        model: &ModelConf,
        text: &str,
        options: &SpeakOptions,
        on_frame: &mut dyn FnMut(&[f32], &[Timing]) -> bool,
        call: &Call<'_>,
    ) -> Result<(), LocalError> {
        Self::engine(model)?.speak(model, text, options, on_frame, call)
    }

    fn edits_at_once(&self, model: &ModelConf) -> usize {
        Self::engine(model).map_or(0, |engine| engine.edits_at_once(model))
    }

    fn generate_image(
        &self,
        model: &ModelConf,
        prompt: &str,
        options: &ImageOptions,
        on_step: &mut dyn FnMut(u32, u32) -> bool,
        call: &Call<'_>,
    ) -> Result<Option<MadeImage>, LocalError> {
        Self::engine(model)?.generate_image(model, prompt, options, on_step, call)
    }

    fn video_limits(&self, model: &ModelConf) -> Option<VideoLimits> {
        Self::engine(model).ok()?.video_limits(model)
    }

    fn generate_video(
        &self,
        model: &ModelConf,
        prompt: &str,
        options: &VideoOptions,
        on_part: &mut dyn FnMut(VideoPart) -> bool,
        call: &Call<'_>,
    ) -> Result<Option<MadeVideo>, LocalError> {
        Self::engine(model)?.generate_video(model, prompt, options, on_part, call)
    }

    fn chat(
        &self,
        model: &ModelConf,
        request: &ChatRequest,
        on_text: &mut dyn FnMut(&str) -> bool,
        call: &Call<'_>,
    ) -> Result<ChatReply, LocalError> {
        Self::engine(model)?.chat(model, request, on_text, call)
    }

    fn context(&self, model: &ModelConf, call: &Call<'_>) -> Option<u64> {
        Self::engine(model).ok()?.context(model, call)
    }

    fn known_context(&self, model: &ModelConf) -> Option<u64> {
        Self::engine(model).ok()?.known_context(model)
    }

    fn tool_format(&self, model: &ModelConf, request: &ChatRequest, call: &Call<'_>) -> Option<String> {
        Self::engine(model).ok()?.tool_format(model, request, call)
    }

    fn blind(&self, model: &ModelConf) -> Option<String> {
        match Self::engine(model) {
            Ok(engine) => engine.blind(model),
            Err(error) => Some(error.message().to_string()),
        }
    }

    fn resolved(&self, name: &str) -> Option<String> {
        active().ok()?.resolution(name).map(|resolved| resolved.model)
    }

    fn live(&self, model: &ModelConf) -> Option<LiveTraits> {
        Self::engine(model).ok()?.live(model)
    }

    fn hears(&self, model: &ModelConf) -> bool {
        Self::engine(model).is_ok_and(|engine| engine.hears(model))
    }

    fn mode(&self, model: &ModelConf) -> Option<String> {
        Self::engine(model).ok()?.mode(model)
    }
}

/// A fetch the engine started for `ml@download` `auto`.
enum Fetching {
    Running(Option<Progress>),
    /// The last try failed: tried again `retry` after it (doubling with each failure), or with `retry` `None` not
    /// until a restart or an administrator's fetch (a file that does not match its hash, a refused file, no disk space).
    Failed {
        message: String,
        at: Instant,
        failures: u32,
        retry: Option<Duration>,
    },
}

/// How the download of a catalog model stands, for System ([`BuiltIn::fetch_state`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchState {
    /// Running: its progress once the first bytes arrived.
    Running(Option<Progress>),
    /// The last try failed: why, and when it is tried again by itself (`None`: not until an administrator fetches it).
    Failed {
        message: String,
        retry_in: Option<Duration>,
    },
}

/// What a model's name resolves to: a catalog entry (with the row of its settings, when there is one), or a model
/// added by hand.
enum Named<'a> {
    Catalog(&'a CatalogEntry, Option<LocalModelRow>),
    Hand(LocalModelRow),
}

/// Why a model has no session here: in full, for the log and the Built-in page, and as the user of a call is told, who
/// is not told where the server's files are.
struct Told {
    full: LocalError,
    said: String,
}

impl Told {
    fn of(full: LocalError, said: String) -> Told {
        Told { full, said }
    }

    /// The error for the user of a call of the model `id`, the rest of it noted ([`note_failure`]).
    fn noted(self, id: &str) -> LocalError {
        if self.said == self.full.message() {
            return self.full;
        }
        note_failure(id, self.full.message());
        match self.full {
            LocalError::NotBuiltIn(_) => LocalError::NotBuiltIn(self.said),
            LocalError::NotDownloaded(_) => LocalError::NotDownloaded(self.said),
            LocalError::Invalid(_) => LocalError::Invalid(self.said),
            LocalError::Timeout(_) => LocalError::Timeout(self.said),
            LocalError::Canceled(_) => LocalError::Canceled(self.said),
            LocalError::Failed(_) => LocalError::Failed(self.said),
        }
    }
}

impl From<LocalError> for Told {
    fn from(full: LocalError) -> Told {
        let said = full.message().to_string();
        Told { full, said }
    }
}

/// The wait before the next try after `failures` failed ones: [`FETCH_RETRY`] doubling, at most [`FETCH_RETRY_MAX`].
fn retry_after(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(16);
    FETCH_RETRY.saturating_mul(1 << doublings).min(FETCH_RETRY_MAX)
}

/// Whether a failed fetch is tried again by itself: not when trying again would fetch the same wrong bytes or fail the
/// same way until someone acts.
fn retried(error: &StoreError) -> bool {
    !matches!(
        error,
        StoreError::Mismatch { .. }
            | StoreError::Refused { .. }
            | StoreError::DiskSpace { .. }
            | StoreError::Outside { .. }
    )
}

/// The record of the checked files, in the runtime's `db/`: the server's own, which the helper may not write.
const CHECKED_FILES: &str = "ml-checked.json";
/// How often one that waits for a load looks at its own bounds.
const LOAD_POLL: Duration = Duration::from_millis(50);
/// The longest a load waits for its model to be free for the next call.
const FRESH_WAIT: Duration = Duration::from_secs(5);
/// How long after a session opened its model is in memory, whatever the helper said last.
const JUST_OPENED: Duration = Duration::from_secs(1);

/// The built-in engine: the components' catalogs, the store and the engine in its helper ([`Engine`]).
pub struct BuiltIn {
    engine: Engine,
    catalog: Catalog,
    store: Store,
    sources: Sources,
    lib_roots: Vec<PathBuf>,
    download: DownloadPolicy,
    fetch: Arc<dyn Fetch + Send + Sync>,
    /// The spec of each catalog model that was ready once, with the fingerprint of the row it was made with.
    specs: Mutex<HashMap<String, (String, ModelSpec)>>,
    /// The `LlmLocalModel` row of a name; none once the engine is shut down (its factory's database let go).
    rows: RwLock<Rows>,
    /// When each model was last opened, for its own idle unload.
    used: Mutex<HashMap<String, Instant>>,
    /// A chat model's tool format and context (its script's info) by what its session is made of ([`format_key`]).
    infos: Mutex<HashMap<String, ChatInfo>>,
    /// When a chat model's info last could not be had, by [`format_key`] ([`INFO_RETRY`]).
    info_failed: Mutex<HashMap<String, Instant>>,
    fetches: Arc<Mutex<HashMap<String, Fetching>>>,
    stopping: Arc<AtomicBool>,
    /// What each family resolved to when a session of it last opened.
    resolved: Mutex<HashMap<String, Resolved>>,
    /// `auto` legs as last worked out, for the GPU (its name and memory) and the chat model they were for.
    auto: Mutex<Option<(AutoKey, usize)>>,
    /// The variants whose fallback has been logged (once per model).
    fell_back: Mutex<HashSet<String>>,
    /// The runtime directory, which a model's files location is held out of ([`check_files_location`]).
    runtime: PathBuf,
    /// Each catalog model's `filesLocation` (and whether it was a mount point) as its row said it when last taken
    /// ([`BuiltIn::apply_files_location`]).
    files_taken: Mutex<HashMap<String, Option<FilesWanted>>>,
    /// The files locations (model and resolved directory) found to be mount points in this run, for rows that record
    /// none.
    files_mounts: Mutex<HashSet<(String, PathBuf)>>,
    /// Each model's last load that was refused or failed, when and why (with an admission refusal's numbers, or its
    /// script's own, as Qwen4's plan says them), until it next opens ([`BuiltIn::refusal`]).
    refusals: Mutex<HashMap<String, Refused>>,
    /// How each model's sessions open: which are opening, and when one last did ([`BuiltIn::place_of`]).
    opens: Mutex<HashMap<String, Opens>>,
    /// The models (by the name asked for) that [`LocalEngine::load`] loads now.
    loads: Mutex<HashSet<String>>,
    /// A load of `loads` ended.
    load_ended: Condvar,
    /// The models' files found to be the catalog's, so a load reads only those that changed whole.
    checks: Arc<Checks>,
}

/// The sessions of a model as they open.
#[derive(Debug, Default)]
struct Opens {
    /// Opening now: the model loads, or they wait for a place.
    opening: usize,
    /// When one last opened, while the model is in memory since.
    opened: Option<Instant>,
    /// Settings of the latest successful open, for the setup screen.
    settings: Option<(Option<DeviceKind>, Json)>,
}

/// Where a model is for its next call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    InMemory,
    /// A call that came before loads it.
    Opening,
    Out,
}

/// A load in [`BuiltIn::loads`], until it is dropped.
struct Loading<'a> {
    engine: &'a BuiltIn,
    name: String,
}

impl Drop for Loading<'_> {
    fn drop(&mut self) {
        lock(&self.engine.loads).remove(&self.name);
        self.engine.load_ended.notify_all();
    }
}

/// A model's load that was refused or failed: when, and the engine's words with their numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub at: Instant,
    pub message: String,
}

/// A catalog model's `filesLocation` and `filesMounted` as its row has them.
type FilesWanted = (String, Option<bool>, bool);

/// What `auto` legs were worked out for: the GPU's name and memory, and the agent's chat model.
type AutoKey = (String, Option<u64>, Option<String>);

/// What a family resolved to when a session of it last opened (plans/archive/ML-Helper.md §2.2, H-6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// The variant's catalog id.
    pub model: String,
    /// The device it opened on.
    pub device: DeviceKind,
    /// Why it is not the first choice, when it is not (a GPU variant that did not fit or open).
    pub fallback: Option<String>,
}

/// Why a family's GPU variant `id` is passed over for not fitting `device` ([`BuiltIn::family_session`]): a variant
/// that places itself, its own plan's refusal at its settings (with the plan's numbers: its need on the host is not its
/// need on the GPU); any other, its need and the GPU's free memory.
pub(crate) fn too_large(id: &str, device: DeviceKind, report: &ml::FitReport) -> String {
    match report.plan.as_ref().and_then(|plan| plan.refused.as_ref()) {
        Some(refused) => format!("{id} does not fit {} at its settings: {refused}", device.name()),
        None => format!(
            "{id} does not fit {}'s memory ({} needed, {} free)",
            device.name(),
            mib(report.need.total()),
            report.free.map_or_else(|| "unknown".to_string(), mib)
        ),
    }
}

/// A family's variants in the order a session tries them, each with the device it opens on: with a GPU, the variants
/// meant for a GPU, those for a GPU alone first, on it; then the variants meant for a CPU on the CPU (every variant
/// when none is, so a family always has one there). A variant whose `keeps_up_on` leaves out a device's class is passed
/// over on it (plans/archive/ML-Helper.md H3, H7). When that leaves the family nothing, the variants for a GPU alone
/// are passed over and the rest kept in their order (the smaller on the GPU, then on the CPU, as before `keeps_up_on`),
/// said once in the log. `integrated` says the GPU is an integrated one (its hello's `integrated`), whose class is
/// `vulkan-integrated`.
pub fn family_order<'a>(
    members: &[&'a CatalogEntry],
    gpu: Option<DeviceKind>,
    integrated: bool,
) -> Vec<(&'a CatalogEntry, DeviceKind)> {
    let mut order = Vec::new();
    if let Some(gpu) = gpu {
        let alone = members.iter().filter(|m| m.gpu_only());
        let shared = members.iter().filter(|m| m.for_gpu() && !m.gpu_only());
        order.extend(alone.chain(shared).map(|m| (*m, gpu)));
    }
    let cpu: Vec<&&CatalogEntry> = members.iter().filter(|m| m.for_cpu()).collect();
    let cpu = if cpu.is_empty() && gpu.is_none() {
        members.iter().collect()
    } else {
        cpu
    };
    order.extend(cpu.into_iter().map(|m| (*m, DeviceKind::Cpu)));
    let class = |device: DeviceKind| device_class(device, integrated && device != DeviceKind::Cpu);
    let kept: Vec<(&CatalogEntry, DeviceKind)> = order
        .iter()
        .filter(|(entry, device)| entry.keeps_up_on(class(*device)))
        .copied()
        .collect();
    if !kept.is_empty() || order.is_empty() {
        return kept;
    }
    // nothing keeps up live here: not the biggest and slowest first, but the smaller variants
    // (plans/archive/ML-Helper.md H3)
    let mut classes: Vec<&str> = order.iter().filter_map(|(_, device)| class(*device)).collect();
    classes.dedup();
    let family = order[0].0.family.as_deref().unwrap_or(&order[0].0.id);
    said_once(&format!("keeps-up {family} {}", classes.join(",")), || {
        tracing::warn!(
            "no variant of the model family {family} keeps up live on {} here; its variants for a GPU alone are passed \
             over, and the rest tried (said once)",
            classes.join(" or ")
        );
    });
    let smaller: Vec<(&CatalogEntry, DeviceKind)> =
        order.iter().filter(|(entry, _)| !entry.gpu_only()).copied().collect();
    if smaller.is_empty() {
        order
    } else {
        smaller
    }
}

/// Runs `log` the first time `key` is seen in this process.
fn said_once(key: &str, log: impl FnOnce()) {
    static SAID: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    if lock(&SAID).get_or_insert_with(HashSet::new).insert(key.to_string()) {
        log();
    }
}

/// What family `members` would resolve to with nothing loaded, on a helper whose GPU is `gpu` (its hello's; none on a
/// CPU helper): the first variant in [`family_order`] whose files are all here and, on the GPU, whose need there does not
/// pass the GPU's memory. `moqui models list` says it without a server.
pub fn family_choice<'a>(
    members: &[&'a CatalogEntry],
    store: &Store,
    gpu: Option<&moqui_ml_proto::message::DeviceInfo>,
) -> Option<(&'a CatalogEntry, DeviceKind)> {
    let kind = gpu.and_then(|gpu| gpu.kind.known());
    let integrated = gpu.is_some_and(|gpu| gpu.integrated == Some(true));
    family_order(members, kind, integrated)
        .into_iter()
        .find(|(entry, device)| {
            store.status(entry) == Status::Present
                && match gpu.filter(|_| *device != DeviceKind::Cpu) {
                    Some(gpu) => {
                        let need = super::remote::gpu_need_of(store, entry, gpu);
                        !gpu.total_bytes.is_some_and(|total| need.total() > total)
                    }
                    None => true,
                }
        })
}

impl std::fmt::Debug for BuiltIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuiltIn")
            .field("store", &self.store)
            .field("models", &self.catalog.models.len())
            .finish_non_exhaustive()
    }
}

impl BuiltIn {
    /// An engine with `settings`, the models of `sources`' catalogs, downloads by the fetch `fetch` makes from the
    /// engine's stop flag (set at [`BuiltIn::shutdown`]: a download in flight stops), run in the helper `ml@helper`
    /// names, or in the one `spawn` starts (a test's).
    pub fn new(
        settings: &MlSettings,
        sources: Sources,
        fetch: impl FnOnce(Arc<AtomicBool>) -> Arc<dyn Fetch + Send + Sync>,
        spawn: Option<Arc<dyn Spawn>>,
    ) -> BuiltIn {
        let config = settings.engine_config();
        let catalog = sources.catalog(settings);
        let lib_roots = sources.lib_roots();
        let conf = HelperConf {
            helper: settings.helper.clone(),
            idle_exit: settings.helper_idle_exit(),
            lib_roots: lib_roots.clone(),
            script_roots: script_roots(&sources, &catalog),
            spill: settings.spill.clone(),
            files_locations: Vec::new(),
            runtime: settings.runtime.clone(),
        };
        let engine = match spawn {
            Some(spawn) => Engine::with_spawn(config, conf, spawn),
            None => Engine::new(config, conf),
        };
        let stopping = Arc::new(AtomicBool::new(false));
        BuiltIn {
            catalog,
            lib_roots,
            store: settings.store(),
            download: settings.download,
            engine,
            sources,
            fetch: fetch(Arc::clone(&stopping)),
            specs: Mutex::new(HashMap::new()),
            rows: RwLock::new(Arc::new(|_| None)),
            used: Mutex::new(HashMap::new()),
            infos: Mutex::new(HashMap::new()),
            info_failed: Mutex::new(HashMap::new()),
            fetches: Arc::new(Mutex::new(HashMap::new())),
            stopping,
            resolved: Mutex::new(HashMap::new()),
            auto: Mutex::new(None),
            fell_back: Mutex::new(HashSet::new()),
            runtime: settings.runtime.clone(),
            files_taken: Mutex::new(HashMap::new()),
            files_mounts: Mutex::new(HashSet::new()),
            refusals: Mutex::new(HashMap::new()),
            opens: Mutex::new(HashMap::new()),
            loads: Mutex::new(HashSet::new()),
            load_ended: Condvar::new(),
            checks: Checks::open(settings.runtime.join("db").join(CHECKED_FILES)),
        }
    }

    /// Model `id`'s last load that was refused (it did not fit: the admission's numbers) or failed (its script's
    /// error, which for a model that places itself has its plan's numbers), when it has not opened since.
    pub fn refusal(&self, id: &str) -> Option<Refused> {
        lock(&self.refusals).get(id).cloned()
    }

    /// Takes every catalog model's files location from its row ([`BuiltIn::apply_files_location`]), as the engine
    /// starts, so the helper's first configure has them.
    pub fn apply_files_locations(&self) {
        for entry in &self.catalog.models {
            let row = self.row(&entry.id).filter(|row| !row.is_hand());
            self.apply_files_location(&entry.id, row.as_ref());
        }
    }

    /// Takes catalog model `id`'s files location as its row `row` has it (none: its directory in the store), when it is
    /// not the one taken last, the last was refused, or it was a mount point and nothing is mounted on it now: checked
    /// ([`files_location_for`]) and set on the store (a refused one leaves the model with no files, logged when its
    /// reason changes, and is checked again at the next use), and on a change the helper given the store's set of
    /// locations, which takes a running one off when the set changed (stopped once the lock is let go), and the
    /// model's spec forgotten and its sessions unloaded. Whether the model's directory changed.
    pub fn apply_files_location(&self, id: &str, row: Option<&LocalModelRow>) -> bool {
        let Some(entry) = self.catalog.get(id) else {
            return false;
        };
        let wanted = row.and_then(|row| {
            row.files_location
                .clone()
                .map(|text| (text, row.files_mounted, row.files_in_place))
        });
        let (changed, restart) = {
            // held until the helper has the set, so two changes reach it in the order they were taken; its stop waits
            // until the lock is let go
            let mut taken = lock(&self.files_taken);
            let refused = self.store.files_refused(id);
            // taken again when its disk went away, or (a row that records nothing) when it became a mount point
            let unset = matches!(wanted, Some((_, None, _)));
            let disk_changed = self.store.own_location(id).is_some_and(|own| {
                let mount = mount_point(&own.dir);
                (own.mount && !mount) || (unset && !own.mount && mount)
            });
            if refused.is_none() && !disk_changed && taken.get(id).is_some_and(|last| *last == wanted) {
                return false;
            }
            let checked = wanted.as_ref().map(|(text, mounted, _)| {
                let checked = files_location_for(id, text, *mounted, &self.runtime, &self.store, &self.catalog);
                match checked {
                    // a row that records nothing (a data load): a mount point found there is kept, by the directory
                    // it resolves to, for the run
                    Ok(own) if mounted.is_none() => {
                        let key = (id.to_string(), own.dir.clone());
                        let mut mounts = lock(&self.files_mounts);
                        if own.mount {
                            mounts.insert(key);
                            Ok(own)
                        } else if mounts.contains(&key) {
                            Err(format!(
                                "the files location {} was a mount point earlier in this run, and nothing is mounted \
                                 on it now",
                                own.dir.display()
                            ))
                        } else {
                            Ok(own)
                        }
                    }
                    other => other,
                }
            });
            match &checked {
                Some(Err(why)) => {
                    taken.remove(id);
                    if refused.as_ref() != Some(why) {
                        tracing::error!(
                            model = id,
                            "built-in model {id} has no files to read until its files location is put right or \
                             cleared: {why}"
                        );
                    }
                }
                _ => {
                    taken.insert(id.to_string(), wanted.clone());
                }
            }
            let changed = if row.is_some_and(|row| row.files_in_place) {
                self.store.set_files_in_place(entry, checked.clone())
            } else {
                self.store.set_files_location(entry, checked.clone())
            };
            let mut restart = None;
            if changed {
                let reads = match &checked {
                    None => Some(format!("the store ({})", self.store.location().join(id).display())),
                    Some(Ok(own)) => Some(own.dir.display().to_string()),
                    Some(Err(_)) => None,
                };
                if let Some(reads) = reads {
                    tracing::info!(model = id, "built-in model {id} reads its files from {reads}");
                }
                restart = Some(self.engine.set_files_locations(self.store.files_locations()));
            }
            (changed, restart)
        };
        // a helper taken off stops here, the lock let go
        drop(restart);
        if changed {
            self.forget(id);
            self.unload(id);
        }
        changed
    }

    /// `calls/agent@local-legs` `auto` (plans/archive/ML-Helper.md §2.2, H-6): on the helper's GPU, two legs per 16 GB
    /// of it (`legs_per_gpu`), and no more than the GPU holds at the speech families' GPU variants and the call agent's
    /// `chat` model when it is on that GPU (their weights once and each leg's working memory, within 90% of it); 1 on a
    /// CPU helper, or when no helper has said what it has within [`AUTO_WAIT`] (it is started for it when none has).
    /// Kept for the GPU and the chat model it was worked out for: a leg's start after the first does not wait for the
    /// helper or read the files again.
    pub fn auto_legs(&self, chat: Option<&str>) -> usize {
        let Some(gpu) = self
            .engine
            .hello_within(AUTO_WAIT, None)
            .and_then(|_| self.engine.gpu(None))
        else {
            return 1;
        };
        let key = (gpu.kind.name(), gpu.total_bytes, chat.map(str::to_string));
        if let Some((kept, legs)) = &*lock(&self.auto) {
            if *kept == key {
                return *legs;
            }
        }
        let legs = self.legs_on(&gpu, chat);
        *lock(&self.auto) = Some((key, legs));
        legs
    }

    /// [`BuiltIn::auto_legs`] on the GPU `gpu`, worked out.
    fn legs_on(&self, gpu: &moqui_ml_proto::message::DeviceInfo, chat: Option<&str>) -> usize {
        let Some(total) = gpu.total_bytes else {
            return 1;
        };
        let by_compute = moqui_ml_meta::hardware::legs_per_gpu(total);
        let (mut weights, mut working) = (0u64, 0u64);
        for mode in [Mode::Stt, Mode::Tts] {
            let family = self
                .catalog
                .models
                .iter()
                .filter(|m| m.mode == mode)
                .find_map(|m| m.family.as_deref());
            let Some(family) = family else { continue };
            let members = self.catalog.family(family);
            // the family's first choice here; one that keeps to the CPU (plans/archive/ML-Helper.md H7) serves one leg
            // in real time, as a CPU helper does
            let integrated = gpu.integrated == Some(true);
            match family_order(&members, gpu.kind.known(), integrated).into_iter().next() {
                Some((_, DeviceKind::Cpu)) => return 1,
                Some((entry, _)) => {
                    let need = super::remote::gpu_need_of(&self.store, entry, gpu);
                    weights = weights.saturating_add(need.weights_bytes);
                    working = working.saturating_add(need.working_bytes);
                }
                None => {}
            }
        }
        // the agent's chat model, when it loads on this GPU: its weights once, a conversation's cache per leg
        let chat = chat.and_then(|name| self.spec_named(name)).filter(|spec| {
            self.engine
                .gpu(spec.device)
                .is_some_and(|on| on.kind.known() == gpu.kind.known())
        });
        if let Some(spec) = chat {
            let need = super::remote::gpu_need(&spec, gpu);
            weights = weights.saturating_add(need.weights_bytes);
            working = working.saturating_add(need.working_bytes);
        }
        let by_memory = match working {
            0 => by_compute,
            working => usize::try_from((total / 10 * 9).saturating_sub(weights) / working).unwrap_or(usize::MAX),
        };
        by_compute.min(by_memory).max(1)
    }

    /// What family `name` resolved to when a session of it last opened; `None` for a model's id, or a family no session
    /// has opened yet.
    pub fn resolution(&self, name: &str) -> Option<Resolved> {
        lock(&self.resolved).get(name).cloned()
    }

    /// The variant of family `name` its other uses take (its status, mode, voices, chat): the last it resolved to, else
    /// the first meant for a CPU, else the first.
    fn variant_of(&self, name: &str) -> Option<&CatalogEntry> {
        let members = self.catalog.family(name);
        let last = self.resolution(name).map(|resolved| resolved.model);
        let last = last.and_then(|id| members.iter().find(|m| m.id == id).copied());
        last.or_else(|| members.iter().find(|m| m.for_cpu()).copied())
            .or_else(|| members.first().copied())
    }

    /// The same engine with the record of checked files `checks`, for a test.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_checks(mut self, checks: Arc<Checks>) -> BuiltIn {
        self.checks = checks;
        self
    }

    /// The same engine reading the `LlmLocalModel` rows through `rows` (the server's database; a test's own).
    #[must_use]
    pub fn with_rows(self, rows: Rows) -> BuiltIn {
        *write(&self.rows) = rows;
        self
    }

    /// The `LlmLocalModel` row of `name`.
    pub fn row(&self, name: &str) -> Option<LocalModelRow> {
        let rows = Arc::clone(&*read(&self.rows));
        rows(name)
    }

    /// The components' model files: catalogs, scripts and script libraries.
    pub fn sources(&self) -> &Sources {
        &self.sources
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn download(&self) -> DownloadPolicy {
        self.download
    }

    /// The progress of the automatic fetch of `id`, while one runs.
    pub fn fetching(&self, id: &str) -> Option<Progress> {
        match lock(&self.fetches).get(id) {
            Some(Fetching::Running(progress)) => progress.clone(),
            _ => None,
        }
    }

    /// How the download of `id` stands: running (with its progress), or failed; `None` when there is none.
    pub fn fetch_state(&self, id: &str) -> Option<FetchState> {
        match lock(&self.fetches).get(id)? {
            Fetching::Running(progress) => Some(FetchState::Running(progress.clone())),
            Fetching::Failed { message, at, retry, .. } => Some(FetchState::Failed {
                message: message.clone(),
                retry_in: retry.map(|retry| retry.saturating_sub(at.elapsed())),
            }),
        }
    }

    /// An administrator's Download of catalog model `id` (System, whatever `ml@download` but `never`): a failed fetch
    /// is forgotten and a fetch started in the background, whose progress [`BuiltIn::fetch_state`] gives. Answers how
    /// it stands.
    ///
    /// # Errors
    ///
    /// A model in no catalog, or `ml@download` `never`.
    pub fn start_download(&self, id: &str) -> Result<String, String> {
        self.download_asked(id, false)
    }

    /// [`Self::start_download`] of the model's vision tower alone, which no other download takes along: its progress
    /// under [`vision_key`].
    ///
    /// # Errors
    ///
    /// As the model's; or it has no tower.
    pub fn start_vision_download(&self, id: &str) -> Result<String, String> {
        self.download_asked(id, true)
    }

    fn download_asked(&self, id: &str, vision: bool) -> Result<String, String> {
        let model = self.catalog.get(id).ok_or_else(|| {
            format!("{id} is in no model catalog (a component's ml/catalog.json), so there is nothing to download")
        })?;
        let tower = if vision {
            Some(
                model
                    .of_vision()
                    .ok_or_else(|| format!("{id} has no vision file: it reads text only"))?,
            )
        } else {
            None
        };
        let entry = tower.as_ref().unwrap_or(model);
        let key = if vision { vision_key(id) } else { id.to_string() };
        // its row's files location taken (checked again when it was refused)
        let row = self.row(id).filter(|row| !row.is_hand());
        self.apply_files_location(id, row.as_ref());
        if let Some(why) = self.store.files_refused(id) {
            return Err(format!(
                "{id} is not downloaded, since its files location is refused: {why}"
            ));
        }
        if self.store.is_in_place(id) {
            return Err(format!(
                "{id} uses its files in place, read-only. Detach them before downloading"
            ));
        }
        if self.download == DownloadPolicy::Never {
            return Err(format!(
                "ml@download is never on this server: copy the files of {id} into {}",
                self.store.model_dir(id).map_err(|error| error.to_string())?.display()
            ));
        }
        if self.store.status(entry) == Status::Present {
            return Ok(format!("{} is downloaded", entry.name));
        }
        self.retry_fetch(&key);
        Ok(self.fetch_in_background(entry, &key))
    }

    /// The mode of the model `name` names: its catalog entry's, or its row's for a model added by hand.
    pub fn mode_of(&self, name: &str) -> Option<Mode> {
        match self.named(name)? {
            Named::Catalog(entry, _) => Some(entry.mode),
            Named::Hand(row) => row.mode.as_deref().and_then(Mode::parse),
        }
    }

    /// What a live conversation with the model `name` names has; `None` for one that holds none. One with a vision tower sees
    /// where it is here and on.
    pub fn live_of(&self, name: &str) -> Option<LiveTraits> {
        match self.named(name)? {
            Named::Catalog(entry, row) => {
                let mut traits = entry.live()?;
                if entry.mode == Mode::Chat {
                    let settings =
                        row.map_or_else(|| entry.settings.clone(), |row| merged_settings(&entry.settings, &row));
                    let off = settings.get("vision").and_then(Json::as_bool) == Some(false);
                    traits.sees &= !off && self.store.has_vision(entry);
                }
                Some(traits)
            }
            Named::Hand(row) => (row.mode.as_deref() == Some("live")).then(LiveTraits::default),
        }
    }

    /// What model `name` needs in memory here: a catalog model's files as they are in the store (their catalog sizes
    /// for those not fetched), a model added by hand's files, each at the dtype and on the device its row names.
    pub fn need_of(&self, name: &str) -> Option<Need> {
        need_for(&self.store, &self.catalog, name, self.row(name).as_ref(), &|device| {
            self.engine.held_on(device)
        })
    }

    /// The fit mark of model `name` on this machine now (§2.1.4's admission check), when its need is known.
    pub fn fit_of(&self, name: &str) -> Option<ml::Fit> {
        self.fit_report(name).map(|report| report.fit)
    }

    /// The fit of model `name` now and where (plans/archive/ML-Helper.md H-6): on the device it would load on, its need
    /// there and that memory's free and total bytes. A family's is its variant's ([`BuiltIn::variant_of`]).
    pub fn fit_report(&self, name: &str) -> Option<ml::FitReport> {
        self.fit_report_with(name, hardware::memory)
    }

    pub(super) fn fit_report_with(
        &self,
        name: &str,
        memory: impl FnOnce() -> hardware::Memory,
    ) -> Option<ml::FitReport> {
        let spec = self.spec_named(name)?;
        Some(self.engine.fit_report_with(&spec, memory))
    }

    pub(super) fn opened_settings(&self, name: &str) -> Option<(Option<DeviceKind>, Json)> {
        lock(&self.opens).get(name)?.settings.clone()
    }

    /// Ask for a preview at a common context, without saving a row or loading the model.
    pub(super) fn preview_fit(
        &self,
        entry: &CatalogEntry,
        row: &LocalModelRow,
        memory: impl FnOnce() -> hardware::Memory,
    ) -> Option<ml::FitReport> {
        let spec = self.catalog_spec(entry, Some(row)).ok()?;
        Some(self.engine.fit_report_with(&spec, memory))
    }

    /// What a session of model `name` would run (a family's on the device it last resolved to), whether or not its
    /// files are here.
    fn spec_named(&self, name: &str) -> Option<ModelSpec> {
        match self.named(name)? {
            Named::Catalog(entry, row) => {
                let mut spec = self.catalog_spec(entry, row.as_ref()).ok()?;
                if let Some(resolved) = self.resolution(name).filter(|resolved| resolved.model == entry.id) {
                    try_on(&mut spec, self.engine.config().device, resolved.device);
                }
                Some(spec)
            }
            Named::Hand(row) => {
                let model = ModelConf::new(&row.id, "", &row.id);
                self.hand_spec(&model, &row, None).ok()
            }
        }
    }

    /// Opens a session of model `name` and lets it go, so it is loaded for the next caller (System's Load).
    ///
    /// # Errors
    ///
    /// As a call's: not built in, not downloaded, a script not confirmed, does not fit, the call's bound.
    pub fn warm(&self, model: &ModelConf, call: &Call<'_>) -> Result<(), LocalError> {
        let mode = self.mode_of(&model.name).ok_or_else(|| self.unknown(model))?;
        self.session(model, mode, Json::Null, call).map(drop)
    }

    /// Unloads the idle sessions of model `name` (System's Unload); answers how many were unloaded.
    pub fn unload(&self, name: &str) -> usize {
        lock(&self.used).remove(name);
        self.engine.unload(name)
    }

    /// Forgets the spec kept for model `name`, so the next call makes it again from its row (a row changed).
    pub fn forget(&self, name: &str) {
        lock(&self.specs).remove(name);
    }

    /// Unloads the models idle past their own `idleUnloadMinutes` (the reaper's tick).
    pub fn unload_idle_models(&self) {
        // copied out, so no row is read while the lock every call takes is held
        let used: Vec<(String, Instant)> = lock(&self.used).iter().map(|(id, last)| (id.clone(), *last)).collect();
        let due: Vec<String> = used
            .into_iter()
            .filter(|(id, last)| {
                self.row(id)
                    .and_then(|row| row.idle_unload_minutes)
                    .is_some_and(|minutes| last.elapsed() >= Duration::from_secs(minutes.saturating_mul(60)))
            })
            .map(|(id, _)| id)
            .collect();
        for id in due {
            if self.engine.unload(&id) > 0 {
                tracing::info!(model = %id, "unloaded a built-in model idle past its own idleUnloadMinutes");
            }
            if !self.engine.loaded().iter().any(|loaded| loaded.id == id) {
                lock(&self.used).remove(&id);
            }
        }
    }

    /// Forgets a failed automatic fetch of `id`, so the next call tries again at once (an administrator's action).
    pub fn retry_fetch(&self, id: &str) {
        let mut fetches = lock(&self.fetches);
        if matches!(fetches.get(id), Some(Fetching::Failed { .. })) {
            fetches.remove(id);
        }
    }

    /// Stops the sessions and any automatic fetch (what arrived is kept for a resume).
    pub fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.checks.shutdown();
        self.engine.shutdown();
        // the rows reader holds the factory's database: a replaced engine reads it no more
        *write(&self.rows) = Arc::new(|_| None);
    }

    /// What `name` resolves to: a catalog entry first, else a family's variant ([`BuiltIn::variant_of`]), else a model
    /// added by hand.
    fn named(&self, name: &str) -> Option<Named<'_>> {
        if let Some(entry) = self.catalog.get(name).or_else(|| self.variant_of(name)) {
            let row = self.row(&entry.id).filter(|row| !row.is_hand());
            self.apply_files_location(&entry.id, row.as_ref());
            return Some(Named::Catalog(entry, row));
        }
        self.row(name).filter(LocalModelRow::is_hand).map(Named::Hand)
    }

    /// The answer for a name that is neither a catalog model nor one added here.
    fn unknown(&self, model: &ModelConf) -> LocalError {
        LocalError::NotBuiltIn(format!(
            "model {} names {}, which is in no model catalog (a component's ml/catalog.json) and was not added from \
             disk",
            model.id, model.name
        ))
    }

    /// Where the weights are held on `device` (`None`: the engine's own), as the helper's devices are.
    fn held_on_for(&self, device: Option<DeviceKind>) -> HeldOn {
        self.engine.held_on(device)
    }

    /// What a session of `model` in `mode` runs: its catalog entry checked for the mode and its files, with its row's
    /// settings; or a model added by hand.
    fn spec(&self, model: &ModelConf, mode: Mode) -> Result<ModelSpec, LocalError> {
        let (entry, row) = match self.named(&model.name) {
            None => return Err(self.unknown(model)),
            Some(Named::Hand(row)) => return self.cached_hand_spec(model, &row, mode),
            Some(Named::Catalog(entry, row)) => (entry, row),
        };
        if !entry.takes(mode) {
            return Err(LocalError::Invalid(format!(
                "model {} ({}) is a {} model, not {mode}",
                model.id, entry.id, entry.mode
            )));
        }
        if let Some(why) = self.store.files_refused(&entry.id) {
            // never the store's in its place, nor a download there
            let what = format!("model {} ({}) has no files to read", model.id, entry.id);
            let full = LocalError::NotDownloaded(format!("{what}: {why}"));
            return Err(Told::of(full, format!("{what} on this server now")).noted(&entry.id));
        }
        match self.store.status(entry) {
            Status::Present => {}
            status => return Err(self.not_downloaded(model, entry, status)),
        }
        let mut fingerprint = row.as_ref().map(LocalModelRow::fingerprint).unwrap_or_default();
        if entry.vision.is_some() && self.store.has_vision(entry) {
            // its tower came, or went, since
            fingerprint.push_str(TOWER_HERE);
        }
        let made = lock(&self.specs).get(&entry.id).cloned();
        if let Some((made_with, spec)) = made {
            // its tower came while calls run on the loaded model: they and those that join them go on without it, and
            // the first call that finds the model free loads it again with it
            let only_the_tower = made_with != fingerprint
                && made_with.trim_end_matches(TOWER_HERE) == fingerprint.trim_end_matches(TOWER_HERE);
            let in_use = || {
                self.engine.unload(&entry.id) == 0 && self.engine.loaded().iter().any(|loaded| loaded.id == entry.id)
            };
            if made_with == fingerprint || (only_the_tower && in_use()) {
                return Ok(spec);
            }
        }
        let mut specs = lock(&self.specs);
        let spec = self.catalog_spec(entry, row.as_ref()).map_err(|why| {
            note_failure(&entry.id, &format!("model {} ({}): {why}", model.id, entry.id));
            LocalError::Failed(format!(
                "model {} is not set up as it should be on this server",
                entry.id
            ))
        })?;
        specs.insert(entry.id.clone(), (fingerprint, spec.clone()));
        Ok(spec)
    }

    /// What a session of catalog model `entry` runs, with its row's settings, whether or not its files are here (the
    /// need then estimated from their catalog sizes).
    fn catalog_spec(&self, entry: &CatalogEntry, row: Option<&LocalModelRow>) -> Result<ModelSpec, String> {
        let script = self.sources.script(&entry.script)?;
        let own = row.map(LocalModelRow::own_settings);
        // the standalone helper builds its specs from its settings file the same way (moqui-ml-proto)
        ModelSpec::from_catalog_own(
            entry,
            &self.store,
            script,
            self.lib_roots.clone(),
            own.as_ref(),
            &|device| self.held_on_for(device),
        )
    }

    /// [`BuiltIn::hand_spec`], kept while the row and the file metadata of its location, directory and script are
    /// those it was made with ([`hand_key`]), so a call does not inspect, hash and read headers again; the session
    /// still checks the hash of the exact script bytes it runs.
    fn cached_hand_spec(&self, model: &ModelConf, row: &LocalModelRow, mode: Mode) -> Result<ModelSpec, LocalError> {
        let key = hand_key(row);
        if let Some((made_with, spec)) = lock(&self.specs).get(&row.id) {
            if *made_with == key {
                if spec.mode != mode {
                    return Err(LocalError::Invalid(format!(
                        "model {} ({}, added from disk) is a {} model, not {mode}",
                        model.id, row.id, spec.mode
                    )));
                }
                return Ok(spec.clone());
            }
        }
        let spec = self
            .hand_spec(model, row, Some(mode))
            .map_err(|told| told.noted(&row.id))?;
        lock(&self.specs).insert(row.id.clone(), (key, spec.clone()));
        Ok(spec)
    }

    /// What a session of a model added by hand runs (D13): its directory or file held to the store's roots, its files
    /// found there, and its script, a component's or a confirmed one of its own directory pinned to its hash. With
    /// `mode`, the row's mode must be it.
    fn hand_spec(&self, model: &ModelConf, row: &LocalModelRow, mode: Option<Mode>) -> Result<ModelSpec, Told> {
        let what = format!("model {} ({}, added from disk)", model.id, row.id);
        let row_mode = row
            .mode
            .as_deref()
            .and_then(Mode::parse)
            .ok_or_else(|| LocalError::NotBuiltIn(format!("{what} has no mode")))?;
        if let Some(mode) = mode.filter(|mode| *mode != row_mode) {
            return Err(LocalError::Invalid(format!("{what} is a {row_mode} model, not {mode}")).into());
        }
        let location = row.location.as_deref().unwrap_or_default();
        let found = self.store.inspect_hand_model(Path::new(location)).map_err(|error| {
            let full = LocalError::NotDownloaded(format!("{what}: {error}"));
            Told::of(full, format!("{what} has no files to read on this server now"))
        })?;
        let (script, script_sha256) = self.hand_script(&what, row, &found.dir)?;
        let device = device_of(row).map_err(|why| LocalError::Failed(format!("{what}: {why}")))?;
        let settings = merged_settings(&Json::Object(serde_json::Map::new()), row);
        let need = need_of_files_with(
            &dense_loads(&found.weights),
            row.dtype.as_deref(),
            self.held_on_for(device),
            quantizes(&settings),
            working_bytes(row, &found.weights),
        )
        .map_err(|error| {
            let full = LocalError::Failed(format!("{what}: {error}"));
            Told::of(full, format!("the files of {what} could not be measured"))
        })?;
        let given_file = (found.path != found.dir).then_some(found.path.as_path());
        Ok(ModelSpec {
            id: row.id.clone(),
            mode: row_mode,
            script,
            script_sha256,
            settings,
            files: hand_files(&found.dir, given_file),
            dir: found.dir,
            file_sha256: Vec::new(),
            file_loads: Vec::new(),
            need,
            dtype: row.dtype.clone(),
            device,
            lib_roots: self.lib_roots.clone(),
        })
    }

    /// The script of a model added by hand: a component's, or a `.js` file directly in its directory, confirmed, and
    /// still the file it was confirmed as.
    fn hand_script(&self, what: &str, row: &LocalModelRow, dir: &Path) -> Result<(PathBuf, Option<String>), Told> {
        let location = row
            .script_location
            .as_deref()
            .ok_or_else(|| LocalError::NotBuiltIn(format!("{what} has no script")))?;
        if location.starts_with("component://") {
            let script = self.sources.script(location).map_err(|why| {
                Told::of(
                    LocalError::Failed(format!("{what}: {why}")),
                    format!("{what} has no script here"),
                )
            })?;
            return Ok((script, None));
        }
        let unread = format!("the script of {what} may not run or cannot be read");
        let path = own_script_path(&self.store, dir, location)
            .map_err(|why| Told::of(LocalError::NotBuiltIn(format!("{what}: {why}")), unread.clone()))?;
        let (true, Some(sha256)) = (row.confirmed(), row.script_sha256.as_deref()) else {
            let confirms =
                "is not confirmed; a holder of ML_MODEL_ADMIN confirms it in System › LLM and Agents › Models › \
                            Built-in";
            let full = LocalError::NotBuiltIn(format!("{what}: its script {} {confirms}", path.display()));
            return Err(Told::of(full, format!("{what}: its script {confirms}")));
        };
        match self.store.check_confirmed(&path, sha256) {
            Ok(()) => Ok((path, Some(sha256.to_string()))),
            Err(StoreError::Unconfirmed { actual, .. }) => {
                let again = "it does not run until it is confirmed again";
                let full = LocalError::NotBuiltIn(format!(
                    "{what}: its script {} changed since it was confirmed (SHA-256 {actual}, confirmed as {sha256}); {again}",
                    path.display()
                ));
                Err(Told::of(
                    full,
                    format!("{what}: its script changed since it was confirmed; {again}"),
                ))
            }
            Err(error) => Err(Told::of(LocalError::NotBuiltIn(format!("{what}: {error}")), unread)),
        }
    }

    /// The answer for a model whose files are not all here, starting a fetch first with `ml@download` `auto`.
    fn not_downloaded(&self, model: &ModelConf, entry: &CatalogEntry, status: Status) -> LocalError {
        let here = match status {
            Status::Partial { have, need } => format!(" ({} of {} is here)", mib(have), mib(need)),
            _ => String::new(),
        };
        let what = format!("model {} ({}) is not downloaded{here}", model.id, entry.id);
        if self.store.is_in_place(&entry.id) {
            return LocalError::NotDownloaded(format!(
                "{what}. Check the files in its read-only location or detach it"
            ));
        }
        LocalError::NotDownloaded(match self.download {
            // `moqui models fetch` reads no database, so it writes the store, not a files location of the model's own
            DownloadPolicy::Ask => match self.store.files_location(&entry.id) {
                Some(_) => format!(
                    "{what}: an administrator downloads it ({}, its licence {} / {}) into its files location with \
                     Download on System's Built-in page",
                    mib(entry.download_bytes()),
                    entry.licence.code,
                    entry.licence.weights
                ),
                None => format!(
                    "{what}: an administrator downloads it ({}, its licence {} / {}) with `moqui models fetch {}`",
                    mib(entry.download_bytes()),
                    entry.licence.code,
                    entry.licence.weights,
                    entry.id
                ),
            },
            DownloadPolicy::Never => {
                format!("{what}, and ml@download is never: an administrator copies its files into its files location")
            }
            DownloadPolicy::Auto => format!("{what}: {}", self.fetch_in_background(entry, &entry.id)),
        })
    }

    /// Starts fetching `entry` unless a fetch runs, or failed and is not due again ([`retry_after`], [`retried`]);
    /// answers how it stands. `key` is what its state is kept under.
    fn fetch_in_background(&self, entry: &CatalogEntry, key: &str) -> String {
        let mut fetches = lock(&self.fetches);
        let mut failures = 0;
        match fetches.get(key) {
            Some(Fetching::Running(progress)) => return describe(progress.as_ref(), entry),
            Some(Fetching::Failed { retry: None, .. }) => {
                return format!(
                    "its download failed (the Built-in page says why); it is not tried again until the server starts again or an \
                     administrator fetches it (`moqui models fetch {}`)",
                    entry.id
                );
            }
            Some(Fetching::Failed {
                at,
                failures: before,
                retry: Some(retry),
                ..
            }) => {
                if at.elapsed() < *retry {
                    return format!(
                        "its download failed (the Built-in page says why); it is tried again in {} s",
                        retry.saturating_sub(at.elapsed()).as_secs().max(1)
                    );
                }
                failures = *before;
            }
            None => {}
        }
        fetches.insert(key.to_string(), Fetching::Running(None));
        drop(fetches);
        let (store, fetch, fetches, stopping) = (
            self.store.clone(),
            Arc::clone(&self.fetch),
            Arc::clone(&self.fetches),
            Arc::clone(&self.stopping),
        );
        let (job, job_key) = (entry.clone(), key.to_string());
        let started = std::thread::Builder::new()
            .name(format!("ml-fetch-{}", entry.id))
            .spawn(move || {
                tracing::info!(model = %job.id, bytes = job.download_bytes(), "downloading a built-in model (ml@download auto)");
                let fetched = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    store.fetch(&job, &*fetch, &mut |progress: &Progress| {
                        lock(&fetches).insert(job_key.clone(), Fetching::Running(Some(progress.clone())));
                        !stopping.load(Ordering::SeqCst)
                    })
                }));
                let failed = |message: String, again: bool| {
                    let failures = failures.saturating_add(1);
                    Fetching::Failed {
                        message,
                        at: Instant::now(),
                        failures,
                        retry: again.then(|| retry_after(failures)),
                    }
                };
                let mut fetches = lock(&fetches);
                match fetched {
                    Ok(Ok(())) => {
                        tracing::info!(model = %job.id, "the built-in model is downloaded");
                        fetches.remove(&job_key);
                    }
                    Ok(Err(error)) => {
                        tracing::error!(model = %job.id, "the built-in model's download failed: {error}");
                        fetches.insert(job_key.clone(), failed(error.to_string(), retried(&error)));
                    }
                    Err(_) => {
                        tracing::error!(model = %job.id, "the built-in model's download panicked");
                        fetches.insert(job_key.clone(), failed("the download panicked".to_string(), true));
                    }
                }
            });
        match started {
            Ok(_) => format!(
                "it is being downloaded ({}, ml@download auto)",
                mib(entry.download_bytes())
            ),
            Err(error) => {
                let message = format!("the download thread did not start: {error}");
                lock(&self.fetches).insert(
                    key.to_string(),
                    Fetching::Failed {
                        message: message.clone(),
                        at: Instant::now(),
                        failures: failures.saturating_add(1),
                        retry: Some(retry_after(failures.saturating_add(1))),
                    },
                );
                message
            }
        }
    }

    /// A session of `model` in `mode` for this call's caller, its options the model's `api-config` under `extra`.
    fn session(&self, model: &ModelConf, mode: Mode, extra: Json, call: &Call<'_>) -> Result<Session, LocalError> {
        self.session_for(model, mode, extra, call, None, None)
    }

    /// [`BuiltIn::session`] for `caller` (else the current user's) and with an affinity (a conversation's key: the
    /// session that last served it is taken first, where its key/value cache is).
    fn session_for(
        &self,
        model: &ModelConf,
        mode: Mode,
        extra: Json,
        call: &Call<'_>,
        caller_key: Option<&str>,
        affinity: Option<&str>,
    ) -> Result<Session, LocalError> {
        // one that is being loaded is waited for, never loaded a second time beside it
        while self.load_runs(&model.name) {
            call.check()?;
        }
        self.session_now(model, mode, extra, call, caller_key, affinity)
    }

    /// A session of model `id` begins to open: what was opened before counts no more when the model went since.
    fn begins_to_open(&self, id: &str) {
        let old = |opens: &Opens| opens.opening == 0 && opens.opened.is_some_and(|at| at.elapsed() >= JUST_OPENED);
        let asks = lock(&self.opens).get(id).is_some_and(old);
        let gone = asks && !self.engine.loaded().iter().any(|loaded| loaded.id == id);
        let mut opens = lock(&self.opens);
        let opens = opens.entry(id.to_string()).or_default();
        if gone && old(opens) {
            opens.opened = None;
        }
        opens.opening += 1;
    }

    /// The files of `spec` that are as they were when they were found to have their hash.
    fn checked_files(&self, spec: &ModelSpec) -> Vec<CheckedFile> {
        let known = |(file, sha256): &(String, String)| {
            let identity = self.checks.unchanged(&spec.dir.join(file), sha256)?;
            Some(CheckedFile {
                file: file.clone(),
                sha256: sha256.clone(),
                identity,
            })
        };
        spec.file_sha256.iter().filter_map(known).collect()
    }

    /// Reads the files of catalog model `id` whole, whatever is known of them, within `call`: those that are not the catalog's,
    /// with why. A file that changed just now, or on a file system that does not tell, is left to its next load's check.
    ///
    /// # Errors
    ///
    /// It is in no catalog, is not here, or the call's bound.
    pub fn check_files(&self, id: &str, call: &Call<'_>) -> Result<Vec<String>, LocalError> {
        let files = self.files_of(id)?;
        let paths: Vec<PathBuf> = files.iter().map(|(path, _)| path.clone()).collect();
        self.checks.check(&paths, true, &|| call.check().is_ok());
        call.check()?;
        let wrong = files.iter().filter(|(path, sha256)| {
            let has = self.checks.has(path);
            has.is_some_and(|has| !has.eq_ignore_ascii_case(sha256))
        });
        Ok(wrong
            .map(|(path, _)| path.file_name().unwrap_or_default().to_string_lossy().into_owned())
            .collect())
    }

    /// When the files of catalog model `id` were last all found to be the catalog's, in milliseconds since 1970; `None`
    /// when one of them changed since, or was not checked here.
    pub fn files_checked(&self, id: &str) -> Option<i64> {
        let files = self.files_of(id).ok()?;
        let each = files.iter().map(|(path, sha256)| self.checks.checked_at(path, sha256));
        each.collect::<Option<Vec<i64>>>()?.into_iter().min()
    }

    /// The files of catalog model `id` that are here, with the catalog's hashes.
    fn files_of(&self, id: &str) -> Result<Vec<(PathBuf, String)>, LocalError> {
        let unknown = || LocalError::NotBuiltIn(format!("{id} is in no model catalog"));
        let entry = self.catalog.get(id).ok_or_else(unknown)?;
        if self.store.status(entry) != Status::Present {
            return Err(LocalError::NotDownloaded(format!("{id} is not downloaded")));
        }
        let dir = self
            .store
            .model_dir(id)
            .map_err(|error| LocalError::Failed(error.to_string()))?;
        let vision = entry.vision.iter().filter(|_| self.store.has_vision(entry));
        Ok(entry
            .files
            .iter()
            .chain(vision)
            .map(|file| (dir.join(&file.path), file.sha256.clone()))
            .collect())
    }

    /// Whether a session of model `id` is free for the next call.
    fn idle(&self, id: &str) -> bool {
        let loaded = self.engine.loaded();
        loaded.iter().any(|loaded| loaded.id == id && loaded.idle > 0)
    }

    /// Where `model` is, by what the helper says of its sessions and what opens here.
    fn place_of(&self, model: &ModelConf) -> Place {
        let id = match self.named(&model.name) {
            None => return Place::Out,
            Some(Named::Catalog(entry, _)) => entry.id.clone(),
            Some(Named::Hand(row)) => row.id,
        };
        self.place(&id)
    }

    /// [`BuiltIn::place_of`] the model of id `id`.
    fn place(&self, id: &str) -> Place {
        let loaded = self.engine.loaded().into_iter().find(|loaded| loaded.id == id);
        let mut opens = lock(&self.opens);
        let opens = opens.entry(id.to_string()).or_default();
        // what the helper says may be a moment old
        if opens.opened.is_some_and(|at| at.elapsed() < JUST_OPENED) {
            return Place::InMemory;
        }
        let Some(loaded) = loaded else {
            opens.opened = None;
            return if opens.opening > 0 { Place::Opening } else { Place::Out };
        };
        // one that loads counts as busy there, as one at work does
        if loaded.idle > 0 || opens.opened.is_some() || opens.opening == 0 {
            Place::InMemory
        } else {
            Place::Opening
        }
    }

    /// Whether [`LocalEngine::load`] loads `name` now, after a short wait for the end of that.
    fn load_runs(&self, name: &str) -> bool {
        let loads = lock(&self.loads);
        if !loads.contains(name) {
            return false;
        }
        wait_timeout(&self.load_ended, loads, LOAD_POLL).0.contains(name)
    }

    /// [`BuiltIn::session_for`] with no regard to a load that runs, which is this one.
    fn session_now(
        &self,
        model: &ModelConf,
        mode: Mode,
        extra: Json,
        call: &Call<'_>,
        caller_key: Option<&str>,
        affinity: Option<&str>,
    ) -> Result<Session, LocalError> {
        call.check()?;
        if self.catalog.get(&model.name).is_none() && self.catalog.is_family(&model.name) {
            return self.family_session(model, mode, extra, call, caller_key, affinity);
        }
        let spec = self.spec(model, mode)?;
        let mut session = self
            .open_spec(&spec, model, extra, call, caller_key, affinity)
            .map_err(|error| local_error(&error, call, self.stopping.load(Ordering::SeqCst)))?;
        call.check()?;
        deadline_on(&mut session, call);
        Ok(session)
    }

    /// A session of family `model.name` (plans/archive/ML-Helper.md §2.2, H-6): its variants tried in [`family_order`]
    /// on the GPU the helper says it has, each on its row's own device when it names one ([`family_plan`]), each GPU
    /// variant passed over when it would not fit the GPU's memory or does not open there ([`fallback_of`]: it does not
    /// fit, the device fails to open, its load runs out of the GPU's memory), logged once per model; what it resolved
    /// to is kept ([`BuiltIn::resolution`]). The last failure answers when none opens.
    fn family_session(
        &self,
        model: &ModelConf,
        mode: Mode,
        extra: Json,
        call: &Call<'_>,
        caller_key: Option<&str>,
        affinity: Option<&str>,
    ) -> Result<Session, LocalError> {
        let family = model.name.as_str();
        let members = self.catalog.family(family);
        // the helper's GPUs, from its hello (started for it when none said one yet, within the call's bound)
        let canceled = || call.cancel.is_some_and(CancelToken::is_canceled);
        let wait = call.deadline.map_or(super::remote::HELLO_WAIT, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        let gpu_info = self
            .engine
            .hello_within(
                wait,
                call.cancel.is_some().then_some(&canceled as &(dyn Fn() -> bool + Sync)),
            )
            .and_then(|_| self.engine.gpu(None));
        let gpu = gpu_info.as_ref().and_then(|info| info.kind.known());
        let integrated = gpu_info.as_ref().is_some_and(|info| info.integrated == Some(true));
        let plan = family_plan(&family_order(&members, gpu, integrated), |entry| {
            self.row(&entry.id).and_then(|row| device_of(&row).ok().flatten())
        });
        let stopping = || self.stopping.load(Ordering::SeqCst);
        let mut fallback: Option<String> = None;
        // the GPUs that did not open, or were lost: the family's other variants are not tried there
        let mut failed: Vec<DeviceKind> = Vec::new();
        let mut last: Option<LocalError> = None;
        for (index, (entry, device)) in plan.iter().enumerate() {
            let on_gpu = *device != DeviceKind::Cpu;
            if failed.contains(device) {
                continue;
            }
            let variant = ModelConf {
                name: entry.id.clone(),
                ..model.clone()
            };
            let more = index + 1 < plan.len();
            let mut spec = match self.spec(&variant, mode) {
                Ok(spec) => spec,
                Err(error) => {
                    // not downloaded (a fetch started with ml@download auto) or not readable: the next variant
                    last = Some(error);
                    continue;
                }
            };
            try_on(&mut spec, self.engine.config().device, *device);
            if on_gpu && more {
                let report = self.engine.fit_report(&spec);
                if report.fit == ml::Fit::TooLarge {
                    let why = too_large(&entry.id, *device, &report);
                    self.said_fallback(family, &entry.id, &why);
                    fallback.get_or_insert(why);
                    continue;
                }
            }
            match self.open_spec(&spec, model, extra.clone(), call, caller_key, affinity) {
                Ok(mut session) => {
                    lock(&self.resolved).insert(
                        family.to_string(),
                        Resolved {
                            model: entry.id.clone(),
                            device: *device,
                            fallback,
                        },
                    );
                    call.check()?;
                    deadline_on(&mut session, call);
                    return Ok(session);
                }
                Err(error) => {
                    let next = if on_gpu && more {
                        fallback_of(&error.kind)
                    } else {
                        Fallback::Answer
                    };
                    match next {
                        Fallback::Answer => return Err(local_error(&error, call, stopping())),
                        Fallback::Next | Fallback::DeviceOut => {
                            if next == Fallback::DeviceOut {
                                failed.push(*device);
                            }
                            let why = format!("{} on {}: {error}", entry.id, device.name());
                            self.said_fallback(family, &entry.id, &why);
                            fallback.get_or_insert(why);
                            last = Some(local_error(&error, call, stopping()));
                        }
                    }
                }
            }
        }
        Err(last.unwrap_or_else(|| {
            LocalError::NotBuiltIn(format!(
                "model {} names the family {family}, which has no variant to open",
                model.id
            ))
        }))
    }

    /// Logs once per model that family `family`'s variant `model` was passed over, and why.
    fn said_fallback(&self, family: &str, model: &str, why: &str) {
        if lock(&self.fell_back).insert(model.to_string()) {
            tracing::warn!("the model family {family} passed over {why}; the next variant is used (said once)");
        }
    }

    /// Opens a session of `spec` for this call's caller (or `caller_key`), its options the model's `api-config` under
    /// `extra`, within the call's bounds.
    fn open_spec(
        &self,
        spec: &ModelSpec,
        model: &ModelConf,
        extra: Json,
        call: &Call<'_>,
        caller_key: Option<&str>,
        affinity: Option<&str>,
    ) -> Result<Session, SessionError> {
        lock(&self.used).insert(spec.id.clone(), Instant::now());
        let mut options = match &model.api_config {
            Some(Json::Object(config)) => config.clone(),
            _ => serde_json::Map::new(),
        };
        if let Json::Object(extra) = extra {
            options.extend(extra.into_iter().filter(|(_, value)| !value.is_null()));
        }
        let mut checked = self.checked_files(spec);
        let checks = checked.len() < spec.file_sha256.len() && self.place(&spec.id) != Place::InMemory;
        self.begins_to_open(&spec.id);
        if checks {
            // read here, as the record is the server's; the helper checks what has none
            let paths: Vec<PathBuf> = spec.file_sha256.iter().map(|(file, _)| spec.dir.join(file)).collect();
            let go_on = || call.check().is_ok() && !self.stopping.load(Ordering::SeqCst);
            self.checks.check(&paths, false, &go_on);
            checked = self.checked_files(spec);
        }
        // the wait for a thread ends at the call's deadline, or when it is canceled
        let canceled = || call.cancel.is_some_and(CancelToken::is_canceled);
        let bounds = OpenBounds {
            wait: call
                .deadline
                .map(|deadline| deadline.saturating_duration_since(Instant::now())),
            give_up: call.cancel.is_some().then_some(&canceled as &(dyn Fn() -> bool + Sync)),
            affinity,
            checked: &checked,
        };
        let who = caller_key.map_or_else(caller, str::to_string);
        let opened = if call.check().is_ok() {
            self.engine.open_bounded(spec, &who, Json::Object(options), bounds)
        } else {
            let why = "its files are still being checked".to_string();
            Err(SessionError {
                model: spec.id.clone(),
                mode: spec.mode,
                kind: ErrorKind::Busy(why),
            })
        };
        if let Some(opens) = lock(&self.opens).get_mut(&spec.id) {
            opens.opening -= 1;
            if opened.is_ok() {
                opens.opened = Some(Instant::now());
                opens.settings = Some((spec.device, spec.settings.clone()));
            }
        }
        match &opened {
            Ok(_) => {
                lock(&self.refusals).remove(&spec.id);
            }
            Err(error)
                if matches!(
                    error.kind,
                    ErrorKind::Admission(_) | ErrorKind::Load(_) | ErrorKind::Script(_)
                ) =>
            {
                let refused = Refused {
                    at: Instant::now(),
                    message: error.to_string(),
                };
                lock(&self.refusals).insert(spec.id.clone(), refused);
            }
            Err(_) => {}
        }
        let session = opened?;
        call.note_opened(&spec.id);
        Ok(session)
    }

    /// The model's voices from its catalog entry (a family's variant's), when its script gives none.
    fn catalog_voices(&self, model: &ModelConf) -> Vec<Voice> {
        let entry = self.catalog.get(&model.name).or_else(|| self.variant_of(&model.name));
        entry.map_or_else(Vec::new, |entry| {
            entry
                .voices
                .iter()
                .map(|voice| Voice {
                    id: voice.id.clone(),
                    name: voice.name.clone().unwrap_or_else(|| voice.id.clone()),
                    language: voice.language.clone(),
                })
                .collect()
        })
    }
}

impl LocalEngine for BuiltIn {
    /// A catalog model's pinned revision (else its files' hashes) with its settings row; a hand model's location,
    /// script hash and settings.
    fn revision(&self, model: &ModelConf) -> Option<String> {
        let settings = |row: Option<&LocalModelRow>| {
            row.and_then(|row| row.settings.as_ref())
                .map(ToString::to_string)
                .unwrap_or_default()
        };
        match self.named(&model.name)? {
            Named::Catalog(entry, row) => {
                let files = entry.revision.clone().unwrap_or_else(|| {
                    entry
                        .files
                        .iter()
                        .map(|file| file.sha256.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                });
                Some(format!("{}@{files}|{}", entry.id, settings(row.as_ref())))
            }
            Named::Hand(row) => Some(format!(
                "{}|{}|{}",
                row.location.as_deref().unwrap_or_default(),
                row.script_sha256.as_deref().unwrap_or_default(),
                settings(Some(&row))
            )),
        }
    }

    fn in_memory(&self, model: &ModelConf) -> bool {
        !lock(&self.loads).contains(&model.name) && self.place_of(model) == Place::InMemory
    }

    fn load(&self, model: &ModelConf, call: &Call<'_>) -> Result<(), LocalError> {
        let mode = self.mode_of(&model.name).ok_or_else(|| self.unknown(model))?;
        loop {
            call.check()?;
            if self.load_runs(&model.name) {
                continue;
            }
            match self.place_of(model) {
                Place::InMemory => return Ok(()),
                // a call loads it
                Place::Opening => {
                    std::thread::sleep(LOAD_POLL);
                    continue;
                }
                Place::Out => {}
            }
            // a place among the engine's calls first, as one that waits for this load may hold one
            let led = super::with_permit(call, || {
                if !lock(&self.loads).insert(model.name.clone()) {
                    return Ok(false);
                }
                let _loading = Loading {
                    engine: self,
                    name: model.name.clone(),
                };
                let opened = Opened::default();
                drop(self.session_now(model, mode, Json::Null, &call.noting(&opened), None, None)?);
                // let go, its model is made fresh for the next call, which would load a second one until then
                let until = Instant::now() + FRESH_WAIT;
                while opened.model().is_some_and(|id| !self.idle(&id)) && Instant::now() < until {
                    std::thread::sleep(LOAD_POLL);
                }
                Ok(true)
            });
            match led {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                // the load ran to its end all the same
                Err(LocalError::Timeout(_)) if self.in_memory(model) => return Ok(()),
                Err(error) => return Err(error),
            }
        }
    }

    fn fits_beside(&self, model: &ModelConf) -> bool {
        self.fit_of(&model.name) == Some(ml::Fit::Fits)
    }

    fn status(&self, model: &ModelConf) -> ModelStatus {
        let loaded = |id: &str| self.engine.loaded().iter().any(|loaded| loaded.id == id);
        match self.named(&model.name) {
            None => ModelStatus::default(),
            Some(Named::Catalog(entry, _)) => ModelStatus {
                built_in: true,
                downloaded: self.store.status(entry) == Status::Present,
                loaded: loaded(&entry.id),
            },
            Some(Named::Hand(row)) => ModelStatus {
                built_in: true,
                downloaded: row
                    .location
                    .as_deref()
                    .is_some_and(|location| self.store.inspect_hand_model(Path::new(location)).is_ok()),
                loaded: loaded(&row.id),
            },
        }
    }

    fn embed(
        &self,
        model: &ModelConf,
        texts: &[String],
        kind: EmbedKind,
        call: &Call<'_>,
    ) -> Result<Vec<Vec<f32>>, LocalError> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let session = self.session(model, Mode::Embed, Json::Null, call)?;
        let kind = match kind {
            EmbedKind::Query => ml::EmbedKind::Query,
            EmbedKind::Document => ml::EmbedKind::Document,
        };
        let request = Request::Embed {
            texts: texts.to_vec(),
            kind,
        };
        match run(&session, &self.stopping, request, call, &mut |_| true)? {
            Response::Embeddings { vectors } => Ok(vectors),
            other => Err(unexpected(model, &other)),
        }
    }

    fn classify(
        &self,
        model: &ModelConf,
        text: &str,
        labels: &[String],
        instruction: Option<&str>,
        schema: Option<&Json>,
        call: &Call<'_>,
    ) -> Result<Classified, LocalError> {
        let extra = serde_json::json!({"instruction": instruction});
        let session = self.session(model, Mode::Classify, extra, call)?;
        let request = Request::Classify {
            text: text.to_string(),
            labels: labels.to_vec(),
            schema: schema.cloned(),
        };
        let classification = match run(&session, &self.stopping, request, call, &mut |_| true)? {
            Response::Classification(classification) => classification,
            other => return Err(unexpected(model, &other)),
        };
        let label = match &classification.label {
            Json::String(label) => label.clone(),
            Json::Bool(true) => "yes".to_string(),
            Json::Bool(false) => "no".to_string(),
            other => other.to_string(),
        };
        let scores = if labels.is_empty() {
            classification
                .scores
                .iter()
                .map(|(label, score)| (label.clone(), *score as f32))
                .collect()
        } else {
            labels
                .iter()
                .map(|label| {
                    (
                        label.clone(),
                        classification.scores.get(label).copied().unwrap_or(0.0) as f32,
                    )
                })
                .collect()
        };
        Ok(Classified { label, scores })
    }

    fn transcribe(
        &self,
        model: &ModelConf,
        pcm16k: &[f32],
        options: &TranscribeOptions,
        call: &Call<'_>,
    ) -> Result<Transcript, LocalError> {
        let session = self.session(model, Mode::Stt, Json::Null, call)?;
        let request = Request::Transcribe {
            pcm: Pcm::F32(pcm16k.to_vec()),
            language: options.language.clone(),
            timestamps: options.timestamps,
        };
        match run(&session, &self.stopping, request, call, &mut |_| true)? {
            Response::Transcript(transcript) => Ok(local_transcript(transcript)),
            other => Err(unexpected(model, &other)),
        }
    }

    fn open_transcribe(
        &self,
        model: &ModelConf,
        options: &TranscribeOptions,
        call: &Call<'_>,
    ) -> Result<Box<dyn TranscribeStream>, LocalError> {
        let own = serde_json::json!({"language": options.language, "timestamps": options.timestamps});
        let session = self.session(model, Mode::Stt, own.clone(), call)?;
        match run(
            &session,
            &self.stopping,
            Request::OpenStream { options: own },
            call,
            &mut |_| true,
        )? {
            Response::StreamOpened => Ok(Box::new(Stream {
                session,
                stopping: Arc::clone(&self.stopping),
                model: model.id.clone(),
            })),
            other => Err(unexpected(model, &other)),
        }
    }

    fn open_live(
        &self,
        model: &ModelConf,
        options: &LiveOptions,
        call: &Call<'_>,
    ) -> Result<Box<dyn LiveSession>, LocalError> {
        // an older helper cannot read a message that names the mode; one not started yet says so once it is
        let too_old = || {
            let why = self.engine.hello().as_ref().and_then(holds_no_conversation)?;
            Some(LocalError::NotBuiltIn(format!("model {}: {why}", model.id)))
        };
        if let Some(error) = too_old() {
            return Err(error);
        }
        let own =
            serde_json::json!({"instructions": options.instructions, "tools": options.tools, "silent": options.silent});
        let session = match self.session(model, Mode::Live, Json::Null, call) {
            Ok(session) => session,
            Err(error) => return Err(too_old().unwrap_or(error)),
        };
        let request = Request::OpenStream { options: own };
        match run(&session, &self.stopping, request, call, &mut |_| true)? {
            Response::StreamOpened => Ok(Box::new(Conversation {
                listed: Listed::new(session.model()),
                session,
                stopping: Arc::clone(&self.stopping),
                model: model.id.clone(),
                pace: Pace::default(),
            })),
            other => Err(unexpected(model, &other)),
        }
    }

    fn voices(&self, model: &ModelConf, call: &Call<'_>) -> Result<Vec<Voice>, LocalError> {
        let session = self.session(model, Mode::Tts, Json::Null, call)?;
        let voices = match run(&session, &self.stopping, Request::Voices, call, &mut |_| true)? {
            Response::Voices(voices) => voices,
            other => return Err(unexpected(model, &other)),
        };
        let voices: Vec<Voice> = voices.iter().filter_map(voice_of).collect();
        Ok(if voices.is_empty() {
            self.catalog_voices(model)
        } else {
            voices
        })
    }

    fn speak(
        &self,
        model: &ModelConf,
        text: &str,
        options: &SpeakOptions,
        on_frame: &mut dyn FnMut(&[f32], &[Timing]) -> bool,
        call: &Call<'_>,
    ) -> Result<(), LocalError> {
        // the language as a session option, as the stream's is: the script reads it under each call's own
        let extra = serde_json::json!({"language": options.language});
        let session = self.session(model, Mode::Tts, extra, call)?;
        let request = Request::Speak {
            text: text.to_string(),
            voice: options.voice.clone(),
            rate: options.rate.map(f64::from),
        };
        let mut refused = false;
        let mut bound: Option<LocalError> = None;
        let result = run(&session, &self.stopping, request, call, &mut |chunk| {
            let Chunk::Frame { pcm, timings } = chunk else {
                return true;
            };
            if refused || bound.is_some() {
                return false;
            }
            if let Err(error) = call.check() {
                bound = Some(error);
                return false;
            }
            if !on_frame(&pcm, &timings_of(&timings)) {
                refused = true;
                return false;
            }
            true
        });
        if let Some(error) = bound {
            return Err(error);
        }
        if refused {
            // the caller stopped it (barge-in): whatever the script did after that is not an error of the call
            return Ok(());
        }
        match result? {
            Response::Spoken { .. } => Ok(()),
            other => Err(unexpected(model, &other)),
        }
    }

    fn chat(
        &self,
        model: &ModelConf,
        request: &ChatRequest,
        on_text: &mut dyn FnMut(&str) -> bool,
        call: &Call<'_>,
    ) -> Result<ChatReply, LocalError> {
        self.chat_on(model, request, on_text, call)
    }

    fn blind(&self, model: &ModelConf) -> Option<String> {
        self.blind_to_images(model)
    }

    /// As its settings say (`hears`), a catalog model's or those of one added by hand.
    fn hears(&self, model: &ModelConf) -> bool {
        let settings = match self.named(&model.name) {
            Some(Named::Catalog(entry, row)) if entry.mode == Mode::Chat => {
                row.map_or_else(|| entry.settings.clone(), |row| merged_settings(&entry.settings, &row))
            }
            Some(Named::Hand(row)) => match self.cached_hand_spec(model, &row, Mode::Chat) {
                Ok(spec) => spec.settings,
                Err(_) => return false,
            },
            _ => return false,
        };
        settings.get("hears").and_then(Json::as_bool) == Some(true)
    }

    fn edits_at_once(&self, model: &ModelConf) -> usize {
        let settings = self.spec(model, Mode::Image).map(|spec| spec.settings);
        let most = settings.ok().and_then(|settings| settings.get("max_images")?.as_u64());
        most.and_then(|most| usize::try_from(most).ok()).unwrap_or(0)
    }

    fn generate_image(
        &self,
        model: &ModelConf,
        prompt: &str,
        options: &ImageOptions,
        on_step: &mut dyn FnMut(u32, u32) -> bool,
        call: &Call<'_>,
    ) -> Result<Option<MadeImage>, LocalError> {
        // what the model refuses, said before it is loaded
        if !options.images.is_empty() {
            let settings = self.spec(model, Mode::Image)?.settings;
            moqui_ml_proto::image::check_making(&settings, &Json::Null, options.images.len())
                .map_err(|error| refused_making(&error).unwrap_or(LocalError::Invalid(error)))?;
        }
        let own = given([
            ("width", options.width),
            ("height", options.height),
            ("steps", options.steps),
            ("seed", options.seed),
        ]);
        let request = Request::GenerateImage {
            prompt: prompt.to_string(),
            options: own,
            images: options.images.clone(),
        };
        let made = self.making(model, Mode::Image, request, call, &mut |chunk| match chunk {
            Chunk::Step { step } => on_step(small(&step, "step").unwrap_or(0), small(&step, "steps").unwrap_or(0)),
            _ => true,
        })?;
        let Some(response) = made else {
            return Ok(None);
        };
        match response {
            Response::Image { stopped: true, .. } => Ok(None),
            Response::Image {
                pixels,
                width,
                height,
                result,
                ..
            } if Some(pixels.len() as u64) == (u64::from(width) * u64::from(height)).checked_mul(3) => {
                Ok(Some(MadeImage {
                    width,
                    height,
                    rgb: pixels,
                    seed: small(&result, "seed"),
                    steps: small(&result, "steps"),
                    tokens: result.get("tokens").and_then(Json::as_u64).unwrap_or(0),
                    truncated: result.get("truncated").and_then(Json::as_bool) == Some(true),
                }))
            }
            Response::Image {
                pixels, width, height, ..
            } => Err(LocalError::Failed(format!(
                "model {} gave {} bytes for an image of {width} by {height}",
                model.id,
                pixels.len()
            ))),
            other => Err(unexpected(model, &other)),
        }
    }

    fn video_limits(&self, model: &ModelConf) -> Option<VideoLimits> {
        if self.mode_of(&model.name) != Some(Mode::Video) {
            return None;
        }
        let settings = self.spec(model, Mode::Video).ok()?.settings;
        let most = |name: &str| settings.get(name).and_then(Json::as_u64);
        Some(VideoLimits {
            max_pixels: most("max_pixels").unwrap_or(u64::MAX),
            max_frames: most("max_frames")
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(u32::MAX),
        })
    }

    fn generate_video(
        &self,
        model: &ModelConf,
        prompt: &str,
        options: &VideoOptions,
        on_part: &mut dyn FnMut(VideoPart) -> bool,
        call: &Call<'_>,
    ) -> Result<Option<MadeVideo>, LocalError> {
        let own = given([
            ("width", options.width),
            ("height", options.height),
            ("frames", options.frames),
            ("seed", options.seed),
        ]);
        // what the model refuses, said before it is loaded
        let settings = self.spec(model, Mode::Video)?.settings;
        moqui_ml_proto::image::check_video(&settings, &own)
            .map_err(|error| refused_making(&error).unwrap_or(LocalError::Invalid(error)))?;
        let request = Request::GenerateVideo {
            prompt: prompt.to_string(),
            options: own,
        };
        let made = self.making(model, Mode::Video, request, call, &mut |chunk| match chunk {
            Chunk::Step { step } => on_part(VideoPart::Step {
                step: small(&step, "step").unwrap_or(0),
                steps: small(&step, "steps").unwrap_or(0),
            }),
            Chunk::Pictures {
                frames,
                width,
                height,
                pixels,
            } => on_part(VideoPart::Frames {
                frames,
                width,
                height,
                rgb: pixels,
            }),
            _ => true,
        })?;
        match made {
            None | Some(Response::Video { stopped: true, .. }) => Ok(None),
            Some(Response::Video { result, .. }) => Ok(Some(MadeVideo {
                width: small(&result, "width").unwrap_or(0),
                height: small(&result, "height").unwrap_or(0),
                frames: small(&result, "frames").unwrap_or(0),
                fps: small(&result, "fps").unwrap_or(24),
                seed: small(&result, "seed"),
                steps: small(&result, "steps"),
                tokens: result.get("tokens").and_then(Json::as_u64).unwrap_or(0),
                truncated: result.get("truncated").and_then(Json::as_bool) == Some(true),
            })),
            Some(other) => Err(unexpected(model, &other)),
        }
    }

    fn live(&self, model: &ModelConf) -> Option<LiveTraits> {
        self.live_of(&model.name)
    }

    fn mode(&self, model: &ModelConf) -> Option<String> {
        self.mode_of(&model.name).map(|mode| mode.name().to_string())
    }

    /// The script's `info(model).context`: the row's `contextLength` (the `max_tokens` setting) held to the file's
    /// context length, else the file's. Opens (and so loads) the model, unless its info is known.
    fn context(&self, model: &ModelConf, call: &Call<'_>) -> Option<u64> {
        self.chat_info(model, &ChatRequest::default(), call)?.context
    }

    /// The context of the model's info once a session told it ([`BuiltIn::chat_info`]), while its spec is the same.
    fn known_context(&self, model: &ModelConf) -> Option<u64> {
        let key = format_key(&self.spec(model, Mode::Chat).ok()?);
        lock(&self.infos).get(&key)?.context
    }

    /// The script's `info(model).tool_format` ([`BuiltIn::chat_info`]).
    fn tool_format(&self, model: &ModelConf, request: &ChatRequest, call: &Call<'_>) -> Option<String> {
        self.chat_info(model, request, call)?.tool_format
    }

    fn resolved(&self, name: &str) -> Option<String> {
        self.resolution(name).map(|resolved| resolved.model)
    }
}

impl BuiltIn {
    /// What `request` of a model that makes images or videos answers, `on_chunk` given each part; `None` once that
    /// returned false: whatever the script did after it is not an error of the call. Within `call`'s deadline and
    /// [`moqui_ml_proto::IMAGE_TIMEOUT`].
    fn making(
        &self,
        model: &ModelConf,
        mode: Mode,
        request: Request,
        call: &Call<'_>,
        on_chunk: &mut dyn FnMut(Chunk) -> bool,
    ) -> Result<Option<Response>, LocalError> {
        // an older helper cannot read a message that names the mode; one not started yet says so once it is
        let too_old = || {
            let why = self.engine.hello().as_ref().and_then(makes_no_images)?;
            Some(LocalError::NotBuiltIn(format!("model {}: {why}", model.id)))
        };
        if let Some(error) = too_old() {
            return Err(error);
        }
        let mut session = self
            .session(model, mode, Json::Null, call)
            .map_err(|error| too_old().unwrap_or(error))?;
        let left = call.deadline.map(|at| at.saturating_duration_since(Instant::now()));
        session.set_timeout(left.map_or(moqui_ml_proto::IMAGE_TIMEOUT, |left| {
            left.min(moqui_ml_proto::IMAGE_TIMEOUT)
        }));
        let mut refused = false;
        let mut bound: Option<LocalError> = None;
        let result = run(&session, &self.stopping, request, call, &mut |chunk| {
            if refused || bound.is_some() {
                return false;
            }
            if let Err(error) = call.check() {
                bound = Some(error);
                return false;
            }
            refused = !on_chunk(chunk);
            !refused
        });
        if let Some(error) = bound {
            return Err(error);
        }
        if refused {
            // the caller stopped it: whatever the script did after that is not an error of the call
            return Ok(None);
        }
        result
            .map(Some)
            .map_err(|error| refused_making(error.message()).unwrap_or(error))
    }
}

/// The options of `values` that are given.
fn given<const N: usize>(values: [(&str, Option<u32>); N]) -> Json {
    let given = values
        .into_iter()
        .filter_map(|(name, value)| Some((name.to_string(), value?.into())));
    Json::Object(given.collect())
}

/// The whole number `name` of what a script told.
fn small(told: &Json, name: &str) -> Option<u32> {
    u32::try_from(told.get(name)?.as_u64()?).ok()
}

/// The error of `message` when it is a model's own refusal of what was asked.
fn refused_making(message: &str) -> Option<LocalError> {
    use moqui_ml_proto::image::{making_refusal, refusal};
    let why = making_refusal(message).or_else(|| refusal(message))?;
    Some(LocalError::Invalid(why.to_string()))
}

/// What a chat model's script says of itself (its `info(model)`), kept per spec.
#[derive(Clone, Debug, Default)]
struct ChatInfo {
    tool_format: Option<String>,
    context: Option<u64>,
    /// Whether its vision tower loaded, where the script says.
    vision: Option<bool>,
}

/// What a spec's fingerprint ends in where the model's vision tower is in the store.
const TOWER_HERE: &str = "\nvision";

/// The name a download of model `id`'s vision tower goes by ([`BuiltIn::fetch_state`]).
pub fn vision_key(id: &str) -> String {
    format!("{id} (vision)")
}

/// What a chat session's info depends on: its model, script, settings and files.
fn format_key(spec: &ModelSpec) -> String {
    format!(
        "{}\n{}\n{}\n{:?}\n{:?}",
        spec.id,
        spec.script.display(),
        spec.settings,
        spec.files,
        spec.file_sha256
    )
}

impl BuiltIn {
    /// Why chat model `model` sees no images: it has no vision tower, its tower is not downloaded or is turned off, or
    /// the helper that runs is of a build that takes none. Read from the store and the model's row: nothing loads, and
    /// nothing is downloaded.
    fn blind_to_images(&self, model: &ModelConf) -> Option<String> {
        const OFF: &str = "its vision setting is off";
        let spec = match self.named(&model.name) {
            None => return Some(self.unknown(model).message().to_string()),
            Some(Named::Catalog(entry, row)) => {
                if entry.vision.is_none() {
                    return Some("it reads text only".to_string());
                }
                if !self.store.has_vision(entry) {
                    return Some(format!(
                        "its vision file is not downloaded: an administrator downloads it on System's Built-in page or \
                         with `moqui models fetch {} --vision`",
                        entry.id
                    ));
                }
                let settings = row.map_or_else(|| entry.settings.clone(), |row| merged_settings(&entry.settings, &row));
                if settings.get("vision").and_then(Json::as_bool) == Some(false) {
                    return Some(OFF.to_string());
                }
                lock(&self.specs).get(&entry.id).map(|(_, spec)| spec.clone())
            }
            Some(Named::Hand(row)) => match self.cached_hand_spec(model, &row, Mode::Chat) {
                Err(error) => return Some(error.message().to_string()),
                Ok(spec) if spec.settings.get("vision").and_then(Json::as_bool) == Some(false) => {
                    return Some(OFF.to_string())
                }
                Ok(spec) if !spec.sees() => return Some("it has no vision file (mmproj-*.gguf)".to_string()),
                Ok(spec) => Some(spec),
            },
        };
        if let Some(why) = self.engine.hello().as_ref().and_then(takes_no_images) {
            return Some(why);
        }
        self.loaded_blind(&spec?)
    }

    /// Why the model as it is loaded with `spec` sees no images, though its tower is here and on: the tower came since, or
    /// did not load. `None` where it sees, or is not loaded (or is free to load again with the tower).
    fn loaded_blind(&self, spec: &ModelSpec) -> Option<String> {
        let key = format_key(spec);
        let failed = lock(&self.infos)
            .get(&key)
            .is_some_and(|info| info.vision == Some(false));
        if spec.sees() && !failed {
            return None;
        }
        let loaded = self.engine.loaded().into_iter().find(|loaded| loaded.id == spec.id);
        if !spec.sees() {
            return loaded
                .filter(|loaded| loaded.busy > 0)
                .map(|_| "its vision file came while the model is in use: it is used once no call runs".to_string());
        }
        if loaded.is_none() {
            // asked again of what loads next
            lock(&self.infos).remove(&key);
            return None;
        }
        Some("its vision tower did not load (the log says why): it reads text only until it loads again".to_string())
    }

    /// The script's `info(model)` (its tool format and context), asked once of a session of the model (on the request's
    /// affinity, so the call goes on to the same one) and kept while the model's spec is the same. A session that did not
    /// open (other than for the call's own cancel or deadline) or answer is not tried again for [`INFO_RETRY`].
    fn chat_info(&self, model: &ModelConf, request: &ChatRequest, call: &Call<'_>) -> Option<ChatInfo> {
        let key = format_key(&self.spec(model, Mode::Chat).ok()?);
        if let Some(info) = lock(&self.infos).get(&key) {
            return Some(info.clone());
        }
        if lock(&self.info_failed)
            .get(&key)
            .is_some_and(|at| at.elapsed() < INFO_RETRY)
        {
            return None;
        }
        let opened = self.session_for(
            model,
            Mode::Chat,
            Json::Object(serde_json::Map::new()),
            call,
            request.caller.as_deref(),
            request.affinity.as_deref(),
        );
        let session = match opened {
            Ok(session) => session,
            Err(LocalError::Canceled(_) | LocalError::Timeout(_)) => return None,
            Err(_) => {
                lock(&self.info_failed).insert(key, Instant::now());
                return None;
            }
        };
        let Ok(Response::Info(info)) = session.call(Request::Info) else {
            lock(&self.info_failed).insert(key, Instant::now());
            return None;
        };
        let info = ChatInfo {
            tool_format: info.get("tool_format").and_then(Json::as_str).map(str::to_string),
            context: info.get("context").and_then(Json::as_u64).filter(|tokens| *tokens > 0),
            vision: info.get("vision").map(|place| !place.is_null()),
        };
        lock(&self.info_failed).remove(&key);
        lock(&self.infos).insert(key, info.clone());
        Some(info)
    }

    /// The chat mode (plans/archive/Machine-Learning.md §2.11): one `generate` on a session of the model, its text
    /// streamed.
    fn chat_on(
        &self,
        model: &ModelConf,
        request: &ChatRequest,
        on_text: &mut dyn FnMut(&str) -> bool,
        call: &Call<'_>,
    ) -> Result<ChatReply, LocalError> {
        let session = self.session_for(
            model,
            Mode::Chat,
            Json::Object(serde_json::Map::new()),
            call,
            request.caller.as_deref(),
            request.affinity.as_deref(),
        )?;
        if !request.images.is_empty() {
            // an older helper would drop them unsaid; the session's open had its hello
            if let Some(why) = self.engine.hello().as_ref().and_then(takes_no_images) {
                return Err(LocalError::Invalid(format!("model {} gets no images: {why}", model.id)));
            }
            moqui_ml_proto::image::check(request.images.iter().map(Vec::len)).map_err(LocalError::Invalid)?;
        }
        let generate = Request::Generate {
            messages: request.messages.clone(),
            options: request.options.clone(),
            images: request.images.clone(),
        };
        let mut refused = false;
        let mut bound: Option<LocalError> = None;
        let mut sent = String::new();
        let mut pieces = 0u64;
        let result = run(&session, &self.stopping, generate, call, &mut |chunk| {
            let Chunk::Token { token } = chunk else {
                return true;
            };
            if refused || bound.is_some() {
                return false;
            }
            if let Err(error) = call.check() {
                bound = Some(error);
                return false;
            }
            let text = match &token {
                Json::String(text) => text.clone(),
                other => other.to_string(),
            };
            sent.push_str(&text);
            pieces += 1;
            if !on_text(&text) {
                refused = true;
                return false;
            }
            true
        });
        if let Some(error) = bound {
            return Err(error);
        }
        match result {
            Ok(Response::Generated { result, .. }) => Ok(super::chat::reply_of(&result)),
            Ok(other) => Err(unexpected(model, &other)),
            // the caller stopped it and the script did not answer (it ran to the deadline): not an error of the call, and
            // its use counted here, estimated (the prompt at four characters a token, the reply at least a token a
            // piece streamed), so the quotas see it
            Err(_) if refused => {
                let estimator = crate::tokens::Estimator::for_model(model);
                Ok(ChatReply {
                    finish: "stop".to_string(),
                    input: estimator.tokens(&request.messages.to_string()),
                    output: estimator.tokens(&sent).max(pieces),
                    text: sent,
                    estimated: true,
                    ..ChatReply::default()
                })
            }
            // an image that does not read is the request's fault: no other call is affected, and none is tried again
            Err(error) => Err(match moqui_ml_proto::image::refusal(error.message()) {
                Some(why) if matches!(error, LocalError::Failed(_)) => {
                    LocalError::Invalid(format!("model {} was given an image it cannot read: {why}", model.id))
                }
                _ => error,
            }),
        }
    }
}

/// Why the helper that said `hello` takes no images: it is of a build before they were in the protocol.
fn takes_no_images(hello: &moqui_ml_proto::message::Hello) -> Option<String> {
    (!moqui_ml_proto::message::takes_images(hello.protocol.1)).then(|| {
        format!(
            "the ML helper (version {}, revision {}) is of an older build that takes no images: build it again with this \
             server (./moq build)",
            hello.version,
            hello.revision.as_deref().unwrap_or("unknown")
        )
    })
}

/// Why the helper that said `hello` makes no images and no videos: it is of a build before those modes.
fn makes_no_images(hello: &moqui_ml_proto::message::Hello) -> Option<String> {
    (!moqui_ml_proto::message::makes_images(hello.protocol.1)).then(|| {
        format!(
            "the ML helper (version {}, revision {}) is of an older build that makes no images or videos: build it again with \
             this server (./moq build)",
            hello.version,
            hello.revision.as_deref().unwrap_or("unknown")
        )
    })
}

/// Why the helper that said `hello` holds no live conversation: it is of a build before that mode.
fn holds_no_conversation(hello: &moqui_ml_proto::message::Hello) -> Option<String> {
    (!moqui_ml_proto::message::converses(hello.protocol.1)).then(|| {
        format!(
            "the ML helper (version {}, revision {}) is of an older build that holds no live conversations: build it again \
             with this server (./moq build)",
            hello.version,
            hello.revision.as_deref().unwrap_or("unknown")
        )
    })
}

/// The directories of the catalog's model scripts (which the helper may read), each once.
fn script_roots(sources: &Sources, catalog: &Catalog) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for entry in &catalog.models {
        let Some(dir) = sources
            .script(&entry.script)
            .ok()
            .and_then(|script| script.parent().map(Path::to_path_buf))
        else {
            continue;
        };
        if !roots.iter().any(|root| dir.starts_with(root)) {
            roots.retain(|root| !root.starts_with(&dir));
            roots.push(dir);
        }
    }
    roots
}

/// A transcription stream: its session, kept open until it is finished.
struct Stream {
    session: Session,
    stopping: Arc<AtomicBool>,
    model: String,
}

impl TranscribeStream for Stream {
    fn push(&mut self, pcm16k: &[f32], call: &Call<'_>) -> Result<Option<String>, LocalError> {
        call.check()?;
        deadline_on(&mut self.session, call);
        let request = Request::Push {
            pcm: Pcm::F32(pcm16k.to_vec()),
        };
        match run(&self.session, &self.stopping, request, call, &mut |_| true)? {
            Response::Transcript(partial) => {
                let text = partial.full_text().trim().to_string();
                Ok((!text.is_empty()).then_some(text))
            }
            other => Err(LocalError::Failed(format!(
                "model {}'s stream answered with {} to a push",
                self.model,
                other.kind()
            ))),
        }
    }

    fn finish(mut self: Box<Self>, call: &Call<'_>) -> Result<Transcript, LocalError> {
        call.check()?;
        deadline_on(&mut self.session, call);
        match run(&self.session, &self.stopping, Request::Finish, call, &mut |_| true)? {
            Response::Transcript(transcript) => Ok(local_transcript(transcript)),
            other => Err(LocalError::Failed(format!(
                "model {}'s stream answered with {} to its finish",
                self.model,
                other.kind()
            ))),
        }
    }
}

/// A live conversation: its session, whose thread is its own until it ends.
struct Conversation {
    listed: Listed,
    session: Session,
    stopping: Arc<AtomicBool>,
    model: String,
    pace: Pace,
}

impl LiveSession for Conversation {
    fn hear(&mut self, pcm16k: &[f32], notes: &[LiveNote], call: &Call<'_>) -> Result<Vec<LiveEvent>, LocalError> {
        call.check()?;
        deadline_on(&mut self.session, call);
        let failed = |why: String| LocalError::Failed(format!("model {}'s conversation {why}", self.model));
        let request = Request::Hear {
            pcm: Pcm::F32(pcm16k.to_vec()),
            notes: serde_json::to_value(notes).map_err(|error| failed(error.to_string()))?,
        };
        let started = Instant::now();
        let (mut heard, pcm) = match run(&self.session, &self.stopping, request, call, &mut |_| true)? {
            Response::Heard { said, pcm } => (said, pcm),
            other => return Err(failed(format!("answered with {}", other.kind()))),
        };
        self.pace.count(pcm16k.len(), started.elapsed());
        let count = |name: &str| heard.get(name).and_then(Json::as_f64).unwrap_or(0.0);
        self.pace.full = count("used") / count("slots").max(1.0);
        self.listed.update(self.pace);
        let events = heard.get_mut("events").map(Json::take).unwrap_or_default();
        let mut events: Vec<LiveEvent> =
            serde_json::from_value(events).map_err(|error| failed(format!("gave events that are none: {error}")))?;
        give_sound(&mut events, &pcm).map_err(|why| failed(format!("gave {why}")))?;
        Ok(events)
    }

    fn see(&mut self, picture: &[u8], call: &Call<'_>) -> Result<(), LocalError> {
        call.check()?;
        deadline_on(&mut self.session, call);
        let request = Request::See {
            picture: picture.to_vec(),
        };
        run(&self.session, &self.stopping, request, call, &mut |_| true).map(|_| ())
    }

    fn pace(&self) -> Pace {
        self.pace
    }
}

/// `base` (a catalog entry's settings) with a row's over it: its `settingsJson`, `contextLength` as `max_tokens` and
/// `dtype` ([`ml::OwnSettings::merged`]).
fn merged_settings(base: &Json, row: &LocalModelRow) -> Json {
    row.own_settings().merged(base)
}

/// What model `name` needs in memory with `store` and `catalog`: a catalog model's files as they are in the store
/// (their catalog sizes for those not fetched), a model added by hand's files, each at the dtype and on the device its
/// row names (`held_on`: where a device holds the weights, `None` the engine's own), with a model added by hand's
/// working memory.
pub fn need_for(
    store: &Store,
    catalog: &Catalog,
    name: &str,
    row: Option<&LocalModelRow>,
    held_on: &dyn Fn(Option<DeviceKind>) -> HeldOn,
) -> Option<Need> {
    let held_on_row = |row: &LocalModelRow| held_on(device_of(row).unwrap_or_default());
    if let Some(entry) = catalog.get(name) {
        // one that computes on the CPU alone is held there, whatever its row says
        let on_cpu = entry.cpu_only().then_some(DeviceKind::Cpu);
        let mut need = store.need(entry, held_on(on_cpu));
        if let Some(row) = row.filter(|row| !row.is_hand() && (row.dtype.is_some() || row.device.is_some())) {
            let present = weight_files(store, entry, true);
            let dtype = row.dtype.as_deref().or(entry.dtype.as_deref());
            let on = on_cpu.map_or_else(|| held_on_row(row), |cpu| held_on(Some(cpu)));
            let quantize = quantizes(&merged_settings(&entry.settings, row));
            if need.exact && !present.is_empty() {
                if let Ok(measured) = need_of_files_with(&present, dtype, on, quantize, need.working_bytes) {
                    need = measured;
                }
            }
        }
        return Some(need);
    }
    let row = row.filter(|row| row.is_hand())?;
    let found = store.inspect_hand_model(Path::new(row.location.as_deref()?)).ok()?;
    let on = held_on_row(row);
    let settings = merged_settings(&Json::Object(serde_json::Map::new()), row);
    need_of_files_with(
        &dense_loads(&found.weights),
        row.dtype.as_deref(),
        on,
        quantizes(&settings),
        working_bytes(row, &found.weights),
    )
    .ok()
}

/// The weight files of a model added by hand, each loaded whole and quantized as its settings say (no catalog entry
/// says otherwise of a file).
fn dense_loads(files: &[PathBuf]) -> Vec<(PathBuf, FileLoad)> {
    files.iter().map(|file| (file.clone(), FileLoad::default())).collect()
}

/// What a kept spec of a model added by hand depends on besides its row: the size and modification time of its
/// location, of its directory (a file added or removed) and of its own script.
fn hand_key(row: &LocalModelRow) -> String {
    let meta = |path: &Path| {
        std::fs::metadata(path)
            .ok()
            .map(|meta| (meta.len(), meta.modified().ok()))
    };
    let location = Path::new(row.location.as_deref().unwrap_or_default());
    let dir = if location.is_dir() {
        Some(location)
    } else {
        location.parent()
    };
    let script = row
        .script_location
        .as_deref()
        .filter(|_| row.own_script())
        .and_then(|script| {
            let script = Path::new(script);
            if script.is_absolute() {
                Some(script.to_path_buf())
            } else {
                dir.map(|dir| dir.join(script))
            }
        });
    format!(
        "{}\u{1}{:?}\u{1}{:?}\u{1}{:?}",
        row.fingerprint(),
        meta(location),
        dir.and_then(meta),
        script.as_deref().and_then(meta)
    )
}

/// The device a row names, `None` for the engine's.
pub(crate) fn device_of(row: &LocalModelRow) -> Result<Option<DeviceKind>, String> {
    row.own_settings().device()
}

/// The working memory of a model added by hand: its settings' `working_memory_mb`; else for a chat model's GGUF its
/// key/value cache at its `contextLength` (or the chat script's default context) as the file's metadata sizes it
/// (plans/archive/Machine-Learning.md §2.11, "Adding one"); else [`HAND_WORKING_BYTES`].
pub(crate) fn working_bytes(row: &LocalModelRow, weights: &[PathBuf]) -> u64 {
    if let Some(mb) = row
        .settings
        .as_ref()
        .and_then(|settings| settings.get("working_memory_mb"))
        .and_then(Json::as_u64)
    {
        return mb.saturating_mul(1024 * 1024);
    }
    if row.mode.as_deref() == Some("chat") {
        let context = row
            .context_length
            .map_or(moqui_ml_meta::store::gguf::DEFAULT_CHAT_CONTEXT, u64::from);
        let gguf = weights.iter().find(|file| extension(&file.to_string_lossy()) == "gguf");
        if let Some(bytes) = gguf.and_then(|file| moqui_ml_meta::store::gguf::chat_working_bytes(file, context)) {
            return bytes;
        }
    }
    HAND_WORKING_BYTES
}

/// A file name's extension, lower case (`model.SafeTensors` is `safetensors`).
pub(crate) fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

/// The most levels below a model's directory its files are looked for in.
const HAND_DEPTH: usize = 3;

/// The files of a model added by hand that its `load` gets, relative to `dir`: the safetensors and GGUF files (only
/// `given` of them when a file was given), and the JSON and text files beside them (a config, a tokenizer), down to
/// [`HAND_DEPTH`] levels; hidden files and directories, scripts and pickles left out.
fn hand_files(dir: &Path, given: Option<&Path>) -> Vec<String> {
    fn walk(dir: &Path, prefix: &str, depth: usize, given: Option<&Path>, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth > 0 {
                    walk(&entry.path(), &relative, depth - 1, given, out);
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let extension = extension(&name);
            let weight = matches!(extension.as_str(), "safetensors" | "gguf");
            let data = matches!(
                extension.as_str(),
                "json" | "txt" | "model" | "tiktoken" | "jinja" | "md"
            );
            // a file given alone is the only weight file (with an index, its shards are its own)
            let wanted = if weight {
                given.is_none_or(|given| given == entry.path())
            } else {
                data
            };
            if wanted {
                out.push(relative);
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, "", HAND_DEPTH, given, &mut files);
    files.sort();
    files
}

/// The script `location` of a model added by hand whose directory is `dir`: a path (relative to `dir`, or absolute)
/// held to the store's roots with symbolic links resolved, which must be a `.js` file directly in `dir`.
///
/// # Errors
///
/// A path outside the roots, not directly in `dir`, not a `.js` file, or not there.
pub fn own_script_path(store: &Store, dir: &Path, location: &str) -> Result<PathBuf, String> {
    let given = Path::new(location);
    let path = if given.is_absolute() {
        given.to_path_buf()
    } else {
        dir.join(given)
    };
    let real = store.allowed(&path).map_err(|error| error.to_string())?;
    if real.parent() != Some(dir) {
        return Err(format!(
            "the script {} is not directly in the model's directory {}",
            real.display(),
            dir.display()
        ));
    }
    if extension(&real.to_string_lossy()) != "js" || !real.is_file() {
        return Err(format!("the script {} is not a .js file", real.display()));
    }
    Ok(real)
}

/// What a family's session does when a GPU variant does not open ([`fallback_of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fallback {
    /// Answers the call with the error.
    Answer,
    /// Tries the next variant.
    Next,
    /// Tries the next variant, none of the family's others on that GPU (it does not open, or was lost).
    DeviceOut,
}

/// Whether a GPU variant that did not open gives way to a family's next variant: it does not fit (admission), its
/// device does not open (and is not tried for the others), or its load ran out of the GPU's memory (the driver's
/// out-of-memory: CUDA's `CUDA_ERROR_OUT_OF_MEMORY`, wgpu's `OutOfMemory`) or lost the device (wgpu's device lost, which
/// rules the GPU out too). A busy engine answers busy: its session threads are the engine's whatever the device, so a
/// CPU variant would wait in the same queue, and with the call's bound spent; a live call's leg is better told busy at
/// once than made to wait twice past its turn.
pub(crate) fn fallback_of(kind: &ErrorKind) -> Fallback {
    let gpu_failure = |text: &str| {
        let text = text.to_ascii_lowercase();
        let lost = ["device lost", "devicelost", "device_lost", "lost the device"];
        let oom = ["out of memory", "out_of_memory", "outofmemory"];
        if lost.iter().any(|said| text.contains(said)) {
            Fallback::DeviceOut
        } else if oom.iter().any(|said| text.contains(said)) {
            Fallback::Next
        } else {
            Fallback::Answer
        }
    };
    match kind {
        ErrorKind::Admission(_) => Fallback::Next,
        ErrorKind::Config(_) => Fallback::DeviceOut,
        ErrorKind::Load(text) | ErrorKind::Panic(text) => gpu_failure(text),
        _ => Fallback::Answer,
    }
}

/// Has a family's variant opened on `device`, or not at all. Where that is the GPU `ml@device` `auto` takes and the
/// variant's row names none, the engine may take another of its GPUs that has room (the engine's `other_gpus` setting).
fn try_on(spec: &mut ModelSpec, ml_device: DeviceKind, device: DeviceKind) {
    let named = spec.device.is_some_and(|own| own != DeviceKind::Auto);
    if ml_device == DeviceKind::Auto && !named && device != DeviceKind::Cpu {
        if let Some(settings) = spec.settings.as_object_mut() {
            settings.insert("other_gpus".to_string(), Json::Bool(true));
        }
    }
    spec.device = Some(device);
}

/// A family's tries ([`family_order`]) with each variant's own device (`row_device`, its `LlmLocalModel` row's when it
/// names one other than `auto`): on the GPU, a variant whose row says `cpu` is not tried there and one set to a GPU is
/// tried on that GPU; on the CPU, one set to a GPU is tried on it (a model set to a device does not move). Each variant
/// is tried once on a device.
pub fn family_plan<'a>(
    order: &[(&'a CatalogEntry, DeviceKind)],
    row_device: impl Fn(&CatalogEntry) -> Option<DeviceKind>,
) -> Vec<(&'a CatalogEntry, DeviceKind)> {
    let mut plan: Vec<(&CatalogEntry, DeviceKind)> = Vec::new();
    for (entry, device) in order {
        let own = row_device(entry).filter(|own| *own != DeviceKind::Auto);
        let device = match (own, *device) {
            (Some(DeviceKind::Cpu), DeviceKind::Cpu) | (None, _) => *device,
            (Some(DeviceKind::Cpu), _) => continue,
            (Some(own), _) => own,
        };
        if !plan.iter().any(|(e, d)| e.id == entry.id && *d == device) {
            plan.push((entry, device));
        }
    }
    plan
}

/// The key of the engine's fair share: the user making the call, else `system`.
fn caller() -> String {
    moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|user| !user.is_empty())
        .unwrap_or_else(|| "system".to_string())
}

/// The call's deadline as the session's timeout (the engine's own when the call has none).
fn deadline_on(session: &mut Session, call: &Call<'_>) {
    if let Some(deadline) = call.deadline {
        session.set_timeout(
            deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1)),
        );
    }
}

/// Sends `request` and waits for its response, giving each chunk to `on_chunk` (false stops the request); a cancel of
/// the call stops it too: a watcher looks at the token every [`CANCEL_POLL`] and is woken the moment the call ends.
fn run(
    session: &Session,
    stopping: &AtomicBool,
    request: Request,
    call: &Call<'_>,
    on_chunk: &mut dyn FnMut(Chunk) -> bool,
) -> Result<Response, LocalError> {
    // a chat script honours its callback's false and answers with its usage and its kept cache: asked, not interrupted
    let ask = matches!(request, Request::Generate { .. });
    let result = std::thread::scope(|scope| {
        let (done, ended) = std::sync::mpsc::channel::<()>();
        if let Some(cancel) = call.cancel {
            scope.spawn(move || loop {
                match ended.recv_timeout(CANCEL_POLL) {
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        if cancel.is_canceled() {
                            session.stop();
                            return;
                        }
                    }
                    // the call ended (its sender dropped)
                    _ => return,
                }
            });
        }
        let mut result = None;
        let mut asked = false;
        for event in session.send(request) {
            match event {
                Event::Chunk(chunk) => {
                    // said once: one for each piece still coming would fill the queue to the helper
                    if !on_chunk(chunk) && !std::mem::replace(&mut asked, true) {
                        if ask {
                            session.ask_stop();
                        } else {
                            session.stop();
                        }
                    }
                }
                Event::Done(done) => {
                    result = Some(done);
                    break;
                }
            }
        }
        drop(done);
        result
    });
    let stopping = stopping.load(Ordering::SeqCst);
    match result {
        Some(Ok(response)) => Ok(response),
        Some(Err(error)) => Err(local_error(&error, call, stopping)),
        None => Err(LocalError::Failed(format!(
            "model {}: the session ended with no response",
            session.model()
        ))),
    }
}

/// A session's error as the facade's: this engine stopping (a restart or shutdown) and a configuration error (the
/// engine off, its helper not found or refused, a device named that does not open) are not built in, which a caller
/// does not try again; the helper ending, killed as hung or not started in time is a failure, which a caller may try
/// again (the helper is started again for its next open); an interrupt is the call's timeout or cancel, and so is a
/// wait for a thread past the call's deadline; the rest are the engine's failures.
///
/// What it says reaches the caller's user, so it is this server's own sentence: a script's stack, a file's path and the
/// helper's log lines are in the log and on the Built-in page ([`last_failure`]). A model's own refusal of an image
/// (`moqui_ml_proto::image`) or of another thing the request asks for ([`SessionError::refusal_line`]), a full queue and a model that does not fit are said as they are.
fn local_error(error: &SessionError, call: &Call<'_>, stopping: bool) -> LocalError {
    if call.cancel.is_some_and(CancelToken::is_canceled) {
        return LocalError::Canceled("the built-in engine's call was canceled".to_string());
    }
    if stopping {
        return LocalError::NotBuiltIn(
            "the built-in engine stopped (a restart or a shutdown) during the call".to_string(),
        );
    }
    let detail = error.to_string();
    if let Some(why) = error.request_refusal() {
        return LocalError::Invalid(why.to_string());
    }
    if let Some(refused) = error.refusal_line() {
        return LocalError::Failed(refused.to_string());
    }
    let model = &error.model;
    let late = call.deadline.is_some_and(|deadline| Instant::now() >= deadline);
    let said = match &error.kind {
        ErrorKind::Config(_) => {
            LocalError::NotBuiltIn("the built-in engine is not available on this server now".to_string())
        }
        ErrorKind::Closed(_) => LocalError::Failed(
            "the built-in engine's helper ended, or is starting again; try again in a moment".to_string(),
        ),
        ErrorKind::Interrupted(_) => LocalError::Timeout(format!("model {model} did not answer in time")),
        _ if late => LocalError::Timeout("the built-in engine's call ran out of time".to_string()),
        ErrorKind::Busy(_) | ErrorKind::Admission(_) => return LocalError::Failed(detail),
        ErrorKind::Load(_) => LocalError::Failed(format!("model {model} did not load")),
        ErrorKind::Script(_) | ErrorKind::Panic(_) | ErrorKind::Contract(_) => {
            LocalError::Failed(format!("model {model} failed"))
        }
    };
    note_failure(model, &detail);
    said
}

/// The last failure of each model since this server started, with its detail, for the Built-in page.
static FAILURES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// Logs why a call of `model` failed, unless it is what the one before said, and keeps it for the Built-in page.
fn note_failure(model: &str, detail: &str) {
    let at = jiff::Timestamp::now().strftime("%Y-%m-%d %H:%M UTC");
    let why = format!(": {}", detail.chars().take(FAILURE_CHARS).collect::<String>());
    let before = lock(&FAILURES).insert(model.to_string(), format!("{at}{why}"));
    if !before.is_some_and(|before| before.ends_with(&why)) {
        tracing::warn!("the built-in engine: {detail}");
    }
}

/// Why the last failed call of the built-in model `id` failed, and when; `None` when none did since this server started.
pub fn last_failure(id: &str) -> Option<String> {
    lock(&FAILURES).get(id).cloned()
}

fn unexpected(model: &ModelConf, response: &Response) -> LocalError {
    LocalError::Failed(format!("model {} answered with {}", model.id, response.kind()))
}

fn local_transcript(transcript: ml::Transcript) -> Transcript {
    let mut segments: Vec<Segment> = transcript
        .segments
        .into_iter()
        .map(|segment| Segment {
            start: segment.start as f32,
            end: segment.end as f32,
            text: segment.text,
            words: segment
                .words
                .into_iter()
                .map(|word| Timing {
                    start: word.start as f32,
                    end: word.end as f32,
                    text: word.text,
                })
                .collect(),
        })
        .collect();
    if segments.is_empty() {
        if let Some(text) = transcript.text.filter(|text| !text.trim().is_empty()) {
            segments.push(Segment {
                start: 0.0,
                end: 0.0,
                text,
                words: Vec::new(),
            });
        }
    }
    Transcript {
        language: transcript.language,
        segments,
    }
}

/// A frame's timings as the script gave them: `[{start, end, text}]` (or `word`, `phoneme`, `viseme` for the text).
fn timings_of(timings: &Json) -> Vec<Timing> {
    let number = |item: &Json, key: &str| item.get(key).and_then(Json::as_f64).unwrap_or(0.0) as f32;
    timings
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let text = ["text", "word", "phoneme", "viseme"]
                        .iter()
                        .find_map(|key| item.get(*key).and_then(Json::as_str))?;
                    Some(Timing {
                        start: number(item, "start"),
                        end: number(item, "end"),
                        text: text.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A voice a script gave: its id as a string, or `{id, name, language}`.
fn voice_of(voice: &Json) -> Option<Voice> {
    match voice {
        Json::String(id) => Some(Voice {
            id: id.clone(),
            name: id.clone(),
            language: None,
        }),
        Json::Object(fields) => {
            let text = |key: &str| fields.get(key).and_then(Json::as_str).map(str::to_string);
            let id = text("id").or_else(|| text("name"))?;
            Some(Voice {
                name: text("name").unwrap_or_else(|| id.clone()),
                language: text("language"),
                id,
            })
        }
        _ => None,
    }
}

/// How an automatic fetch stands.
fn describe(progress: Option<&Progress>, entry: &CatalogEntry) -> String {
    match progress {
        Some(progress) if progress.total > 0 => format!(
            "it is being downloaded: {}% ({} of {})",
            progress.done.saturating_mul(100) / progress.total,
            mib(progress.done),
            mib(progress.total)
        ),
        _ => format!("it is being downloaded ({})", mib(entry.download_bytes())),
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "real_chat_tests.rs"]
mod real_chat;

#[cfg(test)]
#[path = "real_gateway_tests.rs"]
mod real_gateway;

#[cfg(test)]
#[path = "real_live_tests.rs"]
mod real_live;
