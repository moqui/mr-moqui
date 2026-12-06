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

//! The built-in engine behind the `local` protocol (plans/Machine-Learning.md §2.2, §2.3, §2.6; phase M5a):
//! [`BuiltIn`] is the [`LocalEngine`] on moqui-ml's [`Engine`], and [`install`] registers it when the server starts.
//! Reference: docs/ai/Built-In-Models.md, "The engine in the facade".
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
//!   call answers `notBuiltIn`.
//! - **One per process.** [`install`] registers a dispatcher with [`super::set_engine`] once, and points it at the
//!   engine made from the factory's conf; a later start (a restart in the same process) shuts the old engine down and
//!   takes its place. An engine that does not start, or `ml@enabled` false, is logged, and local models answer
//!   [`LocalError::NotBuiltIn`] with why.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use moqui_lib::sync::{lock, read, write};
use serde_json::Value as Json;

use moqui_ml::catalog::{Catalog, CatalogEntry, Mode};
use moqui_ml::session::{
    self as ml, Chunk, DownloadPolicy, Engine, EngineHooks, ErrorKind, Event, ModelSpec, OpenBounds, Pcm, Request,
    Response, Session, SessionError,
};
use moqui_ml::store::{mib, Fetch, Progress, Status, Store, StoreError};

use moqui_core::context::ExecutionContextFactory;

use super::models::{HttpFetch, MlSettings, Sources};
use super::{
    Call, Classified, EmbedKind, LocalEngine, LocalError, ModelStatus, Segment, SpeakOptions, Timing,
    TranscribeOptions, TranscribeStream, Transcript, Voice,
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
            BuiltIn::new(
                &settings,
                sources,
                |stop| Arc::new(HttpFetch::stopped_by(stop)),
                EngineHooks::default(),
            )
        }));
        match started {
            Ok(engine) => {
                tracing::info!(
                    models = engine.catalog.models.len(),
                    store = %settings.models_location.display(),
                    download = settings.download_name(),
                    "the built-in engine is ready"
                );
                Ok(Arc::new(engine))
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

/// The built-in engine: the components' catalogs, the store and moqui-ml's [`Engine`].
pub struct BuiltIn {
    engine: Engine,
    catalog: Catalog,
    store: Store,
    sources: Sources,
    lib_roots: Vec<PathBuf>,
    download: DownloadPolicy,
    fetch: Arc<dyn Fetch + Send + Sync>,
    /// Whether the weights run on the CPU (the memory estimate's dtype).
    cpu: bool,
    /// The spec of each model that was ready once.
    specs: Mutex<HashMap<String, ModelSpec>>,
    fetches: Arc<Mutex<HashMap<String, Fetching>>>,
    stopping: Arc<AtomicBool>,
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
    /// engine's stop flag (set at [`BuiltIn::shutdown`]: a download in flight stops).
    pub fn new(
        settings: &MlSettings,
        sources: Sources,
        fetch: impl FnOnce(Arc<AtomicBool>) -> Arc<dyn Fetch + Send + Sync>,
        hooks: EngineHooks,
    ) -> BuiltIn {
        let config = settings.engine_config();
        let cpu = moqui_ml::device::device(config.device).map_or(true, |device| device.is_cpu());
        let stopping = Arc::new(AtomicBool::new(false));
        BuiltIn {
            catalog: sources.catalog(),
            lib_roots: sources.lib_roots(),
            store: settings.store(),
            download: settings.download,
            engine: Engine::new(config, hooks),
            sources,
            fetch: fetch(Arc::clone(&stopping)),
            cpu,
            specs: Mutex::new(HashMap::new()),
            fetches: Arc::new(Mutex::new(HashMap::new())),
            stopping,
        }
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
        self.engine.shutdown();
    }

    /// The catalog entry `model` names.
    fn entry(&self, model: &ModelConf) -> Result<&CatalogEntry, LocalError> {
        self.catalog.get(&model.name).ok_or_else(|| {
            LocalError::NotBuiltIn(format!(
                "model {} names {}, which is in no model catalog (a component's ml/catalog.json)",
                model.id, model.name
            ))
        })
    }

    /// What a session of `model` in `mode` runs: its entry, checked for the mode and its files.
    fn spec(&self, model: &ModelConf, mode: Mode) -> Result<ModelSpec, LocalError> {
        let entry = self.entry(model)?;
        if entry.mode != mode {
            return Err(LocalError::Invalid(format!(
                "model {} ({}) is a {} model, not {mode}",
                model.id, entry.id, entry.mode
            )));
        }
        match self.store.status(entry) {
            Status::Present => {}
            status => return Err(self.not_downloaded(model, entry, status)),
        }
        let mut specs = lock(&self.specs);
        if let Some(spec) = specs.get(&entry.id) {
            return Ok(spec.clone());
        }
        let failed = |why: String| LocalError::Failed(format!("model {} ({}): {why}", model.id, entry.id));
        let script = self.sources.script(&entry.script).map_err(failed)?;
        let mut spec =
            ModelSpec::from_catalog(entry, &self.store, script, self.cpu).map_err(|error| failed(error.to_string()))?;
        spec.lib_roots.clone_from(&self.lib_roots);
        specs.insert(entry.id.clone(), spec.clone());
        Ok(spec)
    }

    /// The answer for a model whose files are not all here, starting a fetch first with `ml@download` `auto`.
    fn not_downloaded(&self, model: &ModelConf, entry: &CatalogEntry, status: Status) -> LocalError {
        let here = match status {
            Status::Partial { have, need } => format!(" ({} of {} is here)", mib(have), mib(need)),
            _ => String::new(),
        };
        let what = format!("model {} ({}) is not downloaded{here}", model.id, entry.id);
        LocalError::NotDownloaded(match self.download {
            DownloadPolicy::Ask => format!(
                "{what}: an administrator downloads it ({}, its licence {} / {}) with `moqui models fetch {}`",
                mib(entry.download_bytes()),
                entry.licence.code,
                entry.licence.weights,
                entry.id
            ),
            DownloadPolicy::Never => format!(
                "{what}, and ml@download is never: copy its files into {}",
                self.store.location().join(&entry.id).display()
            ),
            DownloadPolicy::Auto => format!("{what}: {}", self.fetch_in_background(entry)),
        })
    }

    /// Starts fetching `entry` unless a fetch runs, or failed and is not due again ([`retry_after`], [`retried`]);
    /// answers how it stands.
    fn fetch_in_background(&self, entry: &CatalogEntry) -> String {
        let mut fetches = lock(&self.fetches);
        let mut failures = 0;
        match fetches.get(&entry.id) {
            Some(Fetching::Running(progress)) => return describe(progress.as_ref(), entry),
            Some(Fetching::Failed {
                message, retry: None, ..
            }) => {
                return format!(
                    "its download failed ({message}); it is not tried again until the server starts again or an \
                     administrator fetches it (`moqui models fetch {}`)",
                    entry.id
                );
            }
            Some(Fetching::Failed {
                message,
                at,
                failures: before,
                retry: Some(retry),
            }) => {
                if at.elapsed() < *retry {
                    return format!(
                        "its download failed ({message}); it is tried again in {} s",
                        retry.saturating_sub(at.elapsed()).as_secs().max(1)
                    );
                }
                failures = *before;
            }
            None => {}
        }
        fetches.insert(entry.id.clone(), Fetching::Running(None));
        drop(fetches);
        let (store, fetch, fetches, stopping) = (
            self.store.clone(),
            Arc::clone(&self.fetch),
            Arc::clone(&self.fetches),
            Arc::clone(&self.stopping),
        );
        let job = entry.clone();
        let started = std::thread::Builder::new()
            .name(format!("ml-fetch-{}", entry.id))
            .spawn(move || {
                tracing::info!(model = %job.id, bytes = job.download_bytes(), "downloading a built-in model (ml@download auto)");
                let fetched = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    store.fetch(&job, &*fetch, &mut |progress: &Progress| {
                        lock(&fetches).insert(job.id.clone(), Fetching::Running(Some(progress.clone())));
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
                        fetches.remove(&job.id);
                    }
                    Ok(Err(error)) => {
                        tracing::error!(model = %job.id, "the built-in model's download failed: {error}");
                        fetches.insert(job.id.clone(), failed(error.to_string(), retried(&error)));
                    }
                    Err(_) => {
                        tracing::error!(model = %job.id, "the built-in model's download panicked");
                        fetches.insert(job.id.clone(), failed("the download panicked".to_string(), true));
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
                    entry.id.clone(),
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
        call.check()?;
        let spec = self.spec(model, mode)?;
        let mut options = match &model.api_config {
            Some(Json::Object(config)) => config.clone(),
            _ => serde_json::Map::new(),
        };
        if let Json::Object(extra) = extra {
            options.extend(extra.into_iter().filter(|(_, value)| !value.is_null()));
        }
        // the wait for a thread ends at the call's deadline, or when it is canceled
        let canceled = || call.cancel.is_some_and(CancelToken::is_canceled);
        let bounds = OpenBounds {
            wait: call
                .deadline
                .map(|deadline| deadline.saturating_duration_since(Instant::now())),
            give_up: call.cancel.is_some().then_some(&canceled as &(dyn Fn() -> bool + Sync)),
        };
        let mut session = self
            .engine
            .open_bounded(&spec, &caller(), Json::Object(options), bounds)
            .map_err(|error| local_error(&error, call, self.stopping.load(Ordering::SeqCst)))?;
        call.check()?;
        deadline_on(&mut session, call);
        Ok(session)
    }

    /// The model's voices from its catalog entry, when its script gives none.
    fn catalog_voices(&self, model: &ModelConf) -> Vec<Voice> {
        self.catalog.get(&model.name).map_or_else(Vec::new, |entry| {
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
    fn status(&self, model: &ModelConf) -> ModelStatus {
        let Some(entry) = self.catalog.get(&model.name) else {
            return ModelStatus::default();
        };
        ModelStatus {
            built_in: true,
            downloaded: self.store.status(entry) == Status::Present,
            loaded: self.engine.loaded().iter().any(|loaded| loaded.id == entry.id),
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
            Response::Embeddings(vectors) => Ok(vectors),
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
        let session = self.session(model, Mode::Tts, Json::Null, call)?;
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
                "model {}'s stream answered {other:?} to a push",
                self.model
            ))),
        }
    }

    fn finish(mut self: Box<Self>, call: &Call<'_>) -> Result<Transcript, LocalError> {
        call.check()?;
        deadline_on(&mut self.session, call);
        match run(&self.session, &self.stopping, Request::Finish, call, &mut |_| true)? {
            Response::Transcript(transcript) => Ok(local_transcript(transcript)),
            other => Err(LocalError::Failed(format!(
                "model {}'s stream answered {other:?} to its finish",
                self.model
            ))),
        }
    }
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
        for event in session.send(request) {
            match event {
                Event::Chunk(chunk) => {
                    if !on_chunk(chunk) {
                        session.stop();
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

/// A session's error as the facade's: the engine stopping (a restart or shutdown) is not built in now; an interrupt
/// is the call's timeout or cancel, and so is a wait for a thread past the call's deadline; the rest are the engine's
/// failures.
fn local_error(error: &SessionError, call: &Call<'_>, stopping: bool) -> LocalError {
    if call.cancel.is_some_and(CancelToken::is_canceled) {
        return LocalError::Canceled(format!("the built-in engine's call was canceled: {error}"));
    }
    if stopping || matches!(error.kind, ErrorKind::Closed(_)) {
        return LocalError::NotBuiltIn(format!(
            "the built-in engine stopped (a restart or shutdown) during the call: {error}"
        ));
    }
    match &error.kind {
        ErrorKind::Interrupted(_) => LocalError::Timeout(error.to_string()),
        _ if call.deadline.is_some_and(|deadline| Instant::now() >= deadline) => {
            LocalError::Timeout(format!("the built-in engine's call ran out of time: {error}"))
        }
        _ => LocalError::Failed(error.to_string()),
    }
}

fn unexpected(model: &ModelConf, response: &Response) -> LocalError {
    LocalError::Failed(format!("model {} answered {response:?}", model.id))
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
