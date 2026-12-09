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

//! Speech on the device (plans/Machine-Learning.md §2.10, M9; feature `speech`): speech to text for dictation and text
//! to speech for reading aloud, run by the built-in engine (`moqui_ml::session::Engine`) in the app's own process, with
//! no node and no server. The desktop app in client mode holds one [`DeviceSpeech`] for its life; moqui-client-tauri's
//! `speech` commands are its callers.
//!
//! - **Scripts** are the framework's model scripts the app carries (`ml/` with `catalog.json`, its scripts and `lib/`,
//!   staged with the shell's files and versioned with the app; a development run reads the repository's). Only the
//!   catalog's speech models (`stt`, `tts`) whose script is the framework's are offered; `ec.ml.require` loads from the
//!   same directory.
//! - **Models** are kept in the directory the app gives (the desktop's: its node's own store, `runtime/models`, so a
//!   model serves both modes), in `hf download`'s layout as `ml@models-location`, fetched only when the person asks
//!   ([`DeviceSpeech::download`], on a thread, resumed and hash-checked by the store; [`HttpFetch`] over this crate's
//!   client, https only), removed by [`DeviceSpeech::remove`]. Never a script: only the weight files the catalog lists.
//! - **The engine** is made at the first call and runs a model in its own session thread, kept loaded for
//!   [`IDLE_UNLOAD_MINUTES`] after its last use; [`DeviceSpeech::shutdown`] stops it with the app. The models run as the
//!   catalog sets them (Qwen3-ASR and Qwen3-TTS at `q8_0` on candle's CPU; on macOS Metal where `auto` picks it).
//! - **Calls**: [`DeviceSpeech::transcribe`] takes 16 kHz mono samples and answers the text; [`DeviceSpeech::speak`]
//!   answers 24 kHz mono samples, which [`wav16`] makes a WAV for the page. The first present model of the mode is used.
//! - **On the phone** ([`DeviceSpeech::phone`], the Android app's build with speech): the CPU alone, and only while the
//!   app is in front ([`DeviceSpeech::set_foreground`]: in the background its models unload and calls are refused). A
//!   download the person keeps to unmetered networks waits, and pauses with what arrived kept, while the phone's
//!   [`Network`] says the network is metered (the map packages' choice, docs/ui/Mobile-Client.md).

mod fetch;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_ml::catalog::{Catalog, CatalogEntry, Licence, Mode, Voice};
use moqui_ml::device::DeviceKind;
use moqui_ml::session::{
    Chunk, Engine, EngineConfig, EngineHooks, Event, ModelSpec, Pcm, Request, Response, SessionError,
};
use moqui_ml::store::{Fetch, Status, Store};
use serde::Serialize;

pub use fetch::HttpFetch;

/// The scripts' location prefix the device runs: the framework's `ml/`, which the app carries.
const FRAMEWORK_ML: &str = "component://framework/ml/";
/// How long a model stays loaded after its last use.
pub const IDLE_UNLOAD_MINUTES: u64 = 10;
/// The longest recording [`DeviceSpeech::transcribe`] takes: the scripts cut it into pieces of their own.
pub const MAX_TRANSCRIBE_SECONDS: usize = 300;
/// The longest text one [`DeviceSpeech::speak`] takes; the page speaks a long text a sentence or so at a time.
pub const MAX_SPEAK_CHARS: usize = 2000;
/// The sample rates of the contracts: 16 kHz in, 24 kHz out.
pub const TRANSCRIBE_RATE: u32 = 16_000;
pub const SPEAK_RATE: u32 = 24_000;
/// The caller every session is opened for: the person on this device.
const CALLER: &str = "device";

/// How often a download kept to unmetered networks asks the [`Network`] again: while it waits, and while it runs.
const NETWORK_CHECK: Duration = if cfg!(test) {
    Duration::from_millis(200)
} else {
    Duration::from_secs(2)
};

/// A download under way or ended, by model id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase", tag = "state")]
pub enum DownloadState {
    Downloading {
        done: u64,
        total: u64,
    },
    /// Kept to unmetered networks, on a metered one: it goes on when the network is not.
    Waiting {
        done: u64,
        total: u64,
    },
    Failed {
        message: String,
    },
    Cancelled,
}

impl DownloadState {
    /// Downloading, or waiting to go on: not ended.
    fn under_way(&self) -> bool {
        matches!(self, Self::Downloading { .. } | Self::Waiting { .. })
    }
}

struct Download {
    state: DownloadState,
    stop: Arc<AtomicBool>,
}

/// What the device says of its network, for a download kept to unmetered networks (the phone's: Android's
/// `ConnectivityManager`).
pub trait Network: Send + Sync {
    /// Whether the network now is metered, or there is none: a large download should wait.
    fn metered(&self) -> bool;
}

/// A speech model of the catalog as the page sees it: never a path.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    /// `stt` or `tts`.
    pub mode: Mode,
    pub name: String,
    pub description: Option<String>,
    /// The bytes of its files.
    pub bytes: u64,
    /// `missing`, `partial`, `present`, `downloading`, `waiting` (for an unmetered network), `failed` or `cancelled`.
    pub state: &'static str,
    /// Bytes on the device of a partial model, or fetched by a download under way.
    pub done: u64,
    /// A failed download's reason.
    pub message: Option<String>,
    pub licence: Licence,
    pub attribution: String,
    pub notice: Option<String>,
    pub languages: Vec<String>,
    pub voices: Vec<Voice>,
    /// Whether the engine holds it loaded now.
    pub loaded: bool,
}

/// A recording's text.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcribed {
    pub model: String,
    pub text: String,
    pub language: Option<String>,
    /// The recording's length and the time it took, for the page and the measurements.
    pub audio_ms: u64,
    pub millis: u64,
}

/// A text spoken: 24 kHz mono samples.
#[derive(Debug, Clone, PartialEq)]
pub struct Spoken {
    pub model: String,
    pub pcm: Vec<f32>,
    pub millis: u64,
    /// When the first frame came, from the call's start.
    pub first_millis: Option<u64>,
}

/// Speech to text and text to speech on this device.
pub struct DeviceSpeech {
    /// The framework's `ml/` the app carries.
    scripts: PathBuf,
    catalog: Catalog,
    store: Store,
    config: EngineConfig,
    hooks: EngineHooks,
    fetch: Arc<dyn Fetch + Send + Sync>,
    engine: Mutex<Option<Engine>>,
    shut: AtomicBool,
    /// The app is in the background (the phone's): calls are refused and no model stays loaded.
    background: Arc<AtomicBool>,
    downloads: Mutex<HashMap<String, Download>>,
    /// The phone's network, for a download kept to unmetered networks; none on the desktop.
    network: Mutex<Option<Arc<dyn Network>>>,
}

impl std::fmt::Debug for DeviceSpeech {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceSpeech")
            .field("scripts", &self.scripts)
            .field("store", &self.store)
            .finish_non_exhaustive()
    }
}

/// The engine's settings on a device: two sessions (one model of each mode), its models in `models`, unloaded after
/// [`IDLE_UNLOAD_MINUTES`], the device `auto` picks.
pub fn device_config(models: &Path) -> EngineConfig {
    EngineConfig {
        models_location: models.to_path_buf(),
        max_concurrent: 2,
        idle_unload_minutes: IDLE_UNLOAD_MINUTES,
        device: DeviceKind::Auto,
        call_timeout: Duration::from_secs(300),
        queue_timeout: Duration::from_secs(30),
        ..EngineConfig::default()
    }
}

/// The engine's settings on a phone: [`device_config`] on the CPU alone (plans/Machine-Learning.md §2.10), whatever a
/// GPU the build might find.
pub fn phone_config(models: &Path) -> EngineConfig {
    EngineConfig {
        device: DeviceKind::Cpu,
        ..device_config(models)
    }
}

impl DeviceSpeech {
    /// The device's speech: the scripts and catalog in `scripts` (the framework's `ml/`), the models in `models`,
    /// downloads over this crate's HTTP client. A catalog that does not read is logged, and no model is offered.
    pub fn open(scripts: &Path, models: &Path) -> DeviceSpeech {
        DeviceSpeech::with(
            scripts,
            device_config(models),
            EngineHooks::default(),
            Arc::new(HttpFetch::default()),
        )
    }

    /// The phone's speech ([`DeviceSpeech::open`] with [`phone_config`]): the CPU alone, and the downloads kept to
    /// unmetered networks asking `network`.
    pub fn phone(scripts: &Path, models: &Path, network: Arc<dyn Network>) -> DeviceSpeech {
        let speech = DeviceSpeech::with(
            scripts,
            phone_config(models),
            EngineHooks::default(),
            Arc::new(HttpFetch::default()),
        );
        speech.set_network(network);
        speech
    }

    /// The network a download kept to unmetered networks asks (the phone's).
    pub fn set_network(&self, network: Arc<dyn Network>) {
        *moqui_lib::sync::lock(&self.network) = Some(network);
    }

    /// [`DeviceSpeech::open`] with the engine's settings and hooks and the downloads' fetch given (tests).
    pub fn with(
        scripts: &Path,
        config: EngineConfig,
        hooks: EngineHooks,
        fetch: Arc<dyn Fetch + Send + Sync>,
    ) -> DeviceSpeech {
        let catalog = read_catalog(scripts);
        sweep_removed(&config.models_location);
        let store = Store::new(config.models_location.clone(), Vec::new());
        DeviceSpeech {
            scripts: scripts.to_path_buf(),
            catalog,
            store,
            config,
            hooks,
            fetch,
            engine: Mutex::new(None),
            shut: AtomicBool::new(false),
            background: Arc::new(AtomicBool::new(false)),
            downloads: Mutex::new(HashMap::new()),
            network: Mutex::new(None),
        }
    }

    /// The speech models of the catalog, each with how it stands on this device.
    pub fn models(&self) -> Vec<ModelInfo> {
        let loaded: Vec<String> = moqui_lib::sync::lock(&self.engine)
            .as_ref()
            .map(|engine| engine.loaded().into_iter().map(|model| model.id).collect())
            .unwrap_or_default();
        let downloads = moqui_lib::sync::lock(&self.downloads);
        self.catalog
            .models
            .iter()
            .map(|entry| {
                let (mut state, mut done) = match self.store.status(entry) {
                    Status::Missing => ("missing", 0),
                    Status::Partial { have, .. } => ("partial", have),
                    Status::Present => ("present", entry.download_bytes()),
                };
                let mut message = None;
                match downloads.get(&entry.id).map(|download| &download.state) {
                    Some(DownloadState::Downloading { done: fetched, .. }) => {
                        state = "downloading";
                        done = (*fetched).max(done);
                    }
                    Some(DownloadState::Waiting { done: fetched, .. }) => {
                        state = "waiting";
                        done = (*fetched).max(done);
                    }
                    Some(DownloadState::Failed { message: why }) if state != "present" => {
                        state = "failed";
                        message = Some(why.clone());
                    }
                    Some(DownloadState::Cancelled) if state != "present" => state = "cancelled",
                    _ => {}
                }
                ModelInfo {
                    id: entry.id.clone(),
                    mode: entry.mode,
                    name: entry.name.clone(),
                    description: entry.description.clone(),
                    bytes: entry.download_bytes(),
                    state,
                    done,
                    message,
                    licence: entry.licence.clone(),
                    attribution: entry.attribution.clone(),
                    notice: entry.notice.clone(),
                    languages: entry.languages.clone(),
                    voices: entry.voices.clone(),
                    loaded: loaded.contains(&entry.id),
                }
            })
            .collect()
    }

    /// The model of `mode` the device would use: the first of the catalog whose files are all here, none downloading.
    pub fn ready(&self, mode: Mode) -> Option<&CatalogEntry> {
        let downloads = moqui_lib::sync::lock(&self.downloads);
        self.catalog.models.iter().find(|entry| {
            entry.mode == mode
                && !downloads
                    .get(&entry.id)
                    .is_some_and(|download| download.state.under_way())
                && self.store.status(entry) == Status::Present
        })
    }

    /// The text of `pcm` (16 kHz mono samples in [-1, 1]), in `language` when given (else the model finds it).
    ///
    /// # Errors
    ///
    /// No model is downloaded, the recording is empty or too long, or the model failed (its error).
    pub fn transcribe(&self, pcm: Vec<f32>, language: Option<String>) -> Result<Transcribed, String> {
        if pcm.is_empty() {
            return Err("The recording is empty".to_string());
        }
        if pcm.len() > MAX_TRANSCRIBE_SECONDS * TRANSCRIBE_RATE as usize {
            return Err(format!(
                "The recording is longer than {} minutes",
                MAX_TRANSCRIBE_SECONDS / 60
            ));
        }
        let entry = self
            .ready(Mode::Stt)
            .ok_or("No speech to text model is downloaded on this device")?;
        let audio_ms = (pcm.len() as u64 * 1000) / u64::from(TRANSCRIBE_RATE);
        let started = Instant::now();
        let response = self.call(
            entry,
            Request::Transcribe {
                pcm: Pcm::F32(pcm),
                language: language.filter(|language| !language.trim().is_empty()),
                timestamps: false,
            },
            &mut |_| true,
        )?;
        let Response::Transcript(transcript) = response else {
            return Err(format!("The model {} did not answer a transcript", entry.id));
        };
        Ok(Transcribed {
            model: entry.id.clone(),
            text: transcript.full_text().trim().to_string(),
            language: transcript.language,
            audio_ms,
            millis: elapsed_ms(started),
        })
    }

    /// `text` spoken by the device's text to speech model, in `voice` when given (one of the model's).
    ///
    /// # Errors
    ///
    /// No model is downloaded, the text is empty or too long, the voice is not the model's, or the model failed.
    pub fn speak(&self, text: &str, voice: Option<&str>) -> Result<Spoken, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("There is no text to read".to_string());
        }
        if text.chars().count() > MAX_SPEAK_CHARS {
            return Err(format!("The text is longer than {MAX_SPEAK_CHARS} characters"));
        }
        let entry = self
            .ready(Mode::Tts)
            .ok_or("No text to speech model is downloaded on this device")?;
        let voice = voice.map(str::trim).filter(|voice| !voice.is_empty());
        if let Some(voice) = voice {
            if !entry.voices.is_empty() && !entry.voices.iter().any(|known| known.id == voice) {
                return Err(format!("The model {} has no voice {voice}", entry.id));
            }
        }
        let started = Instant::now();
        let mut pcm = Vec::new();
        let mut first_millis = None;
        let response = self.call(
            entry,
            Request::Speak {
                text: text.to_string(),
                voice: voice.map(str::to_string),
                rate: None,
            },
            &mut |chunk| {
                if let Chunk::Frame { pcm: frame, .. } = chunk {
                    first_millis.get_or_insert_with(|| elapsed_ms(started));
                    pcm.extend_from_slice(&frame);
                }
                true
            },
        )?;
        if !matches!(response, Response::Spoken { .. }) {
            return Err(format!("The model {} did not answer speech", entry.id));
        }
        Ok(Spoken {
            model: entry.id.clone(),
            pcm,
            millis: elapsed_ms(started),
            first_millis,
        })
    }

    /// One request to a session of `entry`, its chunks to `on_chunk`.
    fn call(
        &self,
        entry: &CatalogEntry,
        request: Request,
        on_chunk: &mut dyn FnMut(Chunk) -> bool,
    ) -> Result<Response, String> {
        if self.background.load(Ordering::SeqCst) {
            return Err(IN_BACKGROUND.to_string());
        }
        let engine = self.engine()?;
        let spec = self.spec(entry, &engine)?;
        let session = engine
            .open(&spec, CALLER, serde_json::Value::Null)
            .map_err(|error| said(&error))?;
        let pending = session.send(request);
        let mut result = None;
        for event in pending {
            match event {
                Event::Chunk(chunk) => {
                    // a reading stops when the app goes to the background, as when the page stops it
                    if !on_chunk(chunk) || self.background.load(Ordering::SeqCst) {
                        session.stop();
                    }
                }
                Event::Done(done) => result = Some(done),
            }
        }
        drop(session);
        // a call that ended after the app went to the background leaves no model loaded: its session thread resets
        // the model before the slot is idle, so it is unloaded once it is (waiting a short while at most)
        if self.background.load(Ordering::SeqCst) {
            let until = Instant::now() + RELEASE_WAIT;
            while Instant::now() < until
                && engine
                    .loaded()
                    .iter()
                    .any(|model| model.id == entry.id && model.busy > 0)
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            engine.unload(&entry.id);
        }
        match result {
            Some(done) => done.map_err(|error| said(&error)),
            None => Err(format!("The model {} ended without an answer", entry.id)),
        }
    }

    /// The engine, made at the first call. `shut` is read under the engine's lock, which [`Self::shutdown`] takes after
    /// setting it, so no engine is made after the shutdown took the last one.
    fn engine(&self) -> Result<Engine, String> {
        let mut engine = moqui_lib::sync::lock(&self.engine);
        if self.shut.load(Ordering::SeqCst) {
            return Err("Speech on this device has stopped".to_string());
        }
        Ok(engine
            .get_or_insert_with(|| Engine::new(self.config.clone(), self.hooks.clone()))
            .clone())
    }

    /// How the engine runs `entry`: its script in the framework's `ml/`, its files in the store.
    fn spec(&self, entry: &CatalogEntry, engine: &Engine) -> Result<ModelSpec, String> {
        let script = script_of(&self.scripts, &entry.script)?;
        let cpu = moqui_ml::device::device(engine.config().engine, engine.config().device)
            .map_or(true, |device| device.is_cpu());
        let mut spec = ModelSpec::from_catalog(entry, &self.store, script, cpu).map_err(|error| error.to_string())?;
        spec.lib_roots = vec![self.scripts.clone()];
        Ok(spec)
    }

    /// Download model `id`'s files on a thread of their own: asked for by the person, never at first use. Its state
    /// is in [`Self::models`]; a download of it already under way goes on. With `unmetered_only` (the phone's choice),
    /// while the [`Network`] says the network is metered it waits, and one under way pauses with what arrived kept.
    ///
    /// # Errors
    ///
    /// No speech model `id`, a cancelled download of it still stopping, or the thread did not start.
    pub fn download(self: &Arc<Self>, id: &str, unmetered_only: bool) -> Result<(), String> {
        let entry = self
            .catalog
            .get(id)
            .cloned()
            .ok_or_else(|| format!("No speech model {id}"))?;
        // only where the device can tell: the desktop has no Network, and its download never waits
        let network = if unmetered_only {
            moqui_lib::sync::lock(&self.network).clone()
        } else {
            None
        };
        let stop = {
            let mut downloads = moqui_lib::sync::lock(&self.downloads);
            if let Some(download) = downloads.get(id) {
                if download.state.under_way() {
                    if download.stop.load(Ordering::SeqCst) {
                        return Err(
                            "The model's last download is still stopping; download it again in a moment".to_string(),
                        );
                    }
                    return Ok(());
                }
            }
            let stop = Arc::new(AtomicBool::new(false));
            downloads.insert(
                id.to_string(),
                Download {
                    state: DownloadState::Downloading {
                        done: 0,
                        total: entry.download_bytes(),
                    },
                    stop: Arc::clone(&stop),
                },
            );
            stop
        };
        let speech = Arc::clone(self);
        let started = std::thread::Builder::new()
            .name("speech-model-download".to_string())
            .spawn(move || speech.run_download(&entry, &stop, network.as_deref()));
        if let Err(error) = started {
            moqui_lib::sync::lock(&self.downloads).remove(id);
            return Err(format!("The download did not start: {error}"));
        }
        Ok(())
    }

    /// Whether the download by `stop` is to end: cancelled, or the speech shut down.
    fn stopping(&self, stop: &AtomicBool) -> bool {
        stop.load(Ordering::SeqCst) || self.shut.load(Ordering::SeqCst)
    }

    /// Set the download of `id` to `waiting` (true) or `downloading`, its bytes kept.
    fn set_waiting(&self, id: &str, waiting: bool) {
        if let Some(download) = moqui_lib::sync::lock(&self.downloads).get_mut(id) {
            let (DownloadState::Downloading { done, total } | DownloadState::Waiting { done, total }) = download.state
            else {
                return;
            };
            download.state = if waiting {
                DownloadState::Waiting { done, total }
            } else {
                DownloadState::Downloading { done, total }
            };
        }
    }

    /// Wait while `network` says it is metered, as `waiting`, asking it every [`NETWORK_CHECK`]: whether the download
    /// may go on (false: it was cancelled or the speech shut down meanwhile).
    fn wait_unmetered(&self, entry: &CatalogEntry, stop: &AtomicBool, network: &dyn Network) -> bool {
        let mut told = false;
        while network.metered() {
            if !told {
                tracing::info!(
                    "The speech model {}'s download waits for an unmetered network",
                    entry.id
                );
                self.set_waiting(&entry.id, true);
                told = true;
            }
            let until = Instant::now() + NETWORK_CHECK;
            while Instant::now() < until {
                if self.stopping(stop) {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        self.set_waiting(&entry.id, false);
        !self.stopping(stop)
    }

    fn run_download(&self, entry: &CatalogEntry, stop: &AtomicBool, network: Option<&dyn Network>) {
        let fetched = loop {
            if let Some(network) = network {
                if !self.wait_unmetered(entry, stop, network) {
                    break Ok(Err(moqui_ml::store::StoreError::Cancelled { id: entry.id.clone() }));
                }
            }
            // a metered network seen while it runs pauses it (the store keeps what arrived) and it waits again
            let mut metered = false;
            let mut checked = Instant::now();
            let mut progress = |progress: &moqui_ml::store::Progress| {
                if let Some(download) = moqui_lib::sync::lock(&self.downloads).get_mut(&entry.id) {
                    if let DownloadState::Downloading { done, total } = &mut download.state {
                        // the bytes already there count as done: the progress is of what this fetch gets
                        *total = entry.download_bytes();
                        *done = entry.download_bytes().saturating_sub(progress.total) + progress.done;
                    }
                }
                if let Some(network) = network {
                    if checked.elapsed() >= NETWORK_CHECK {
                        checked = Instant::now();
                        metered = network.metered();
                    }
                }
                !metered && !self.stopping(stop)
            };
            let fetched = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.store.fetch(entry, self.fetch.as_ref(), &mut progress)
            }));
            // paused for a metered network, or cut as Wi-Fi went (a failed request, a metered network now): it waits
            if let (Some(network), Ok(Err(error))) = (network, &fetched) {
                let cut = match error {
                    moqui_ml::store::StoreError::Cancelled { .. } => metered,
                    moqui_ml::store::StoreError::Fetch { .. } => network.metered(),
                    _ => false,
                };
                if cut && !self.stopping(stop) {
                    continue;
                }
            }
            break fetched;
        };
        let state = match fetched {
            Ok(Ok(())) => None,
            Ok(Err(moqui_ml::store::StoreError::Cancelled { .. })) => Some(DownloadState::Cancelled),
            Ok(Err(error)) => {
                tracing::error!("The speech model {} was not downloaded: {error}", entry.id);
                Some(DownloadState::Failed {
                    message: error.to_string(),
                })
            }
            Err(_) => {
                tracing::error!("The download of the speech model {} panicked", entry.id);
                Some(DownloadState::Failed {
                    message: "The download failed".to_string(),
                })
            }
        };
        let mut downloads = moqui_lib::sync::lock(&self.downloads);
        match state {
            Some(state) => {
                if let Some(download) = downloads.get_mut(&entry.id) {
                    download.state = state;
                }
            }
            None => {
                downloads.remove(&entry.id);
            }
        }
    }

    /// Stop a download of model `id`: whether one was under way. What arrived is kept for the next download.
    pub fn cancel(&self, id: &str) -> bool {
        moqui_lib::sync::lock(&self.downloads)
            .get(id)
            .filter(|download| download.state.under_way())
            .is_some_and(|download| {
                download.stop.store(true, Ordering::SeqCst);
                true
            })
    }

    /// Remove model `id` from this device: a download of it stopped, its idle sessions unloaded, its files deleted.
    /// The model's directory is first moved aside (a hidden `.removed-` directory beside the models, which no store
    /// reads), so the model is either whole or gone; a file the OS will not delete yet (Windows keeps a file mapped by
    /// a session still running, or open in another program) is left in that directory, logged, and deleted at the next
    /// start ([`Self::open`]).
    ///
    /// # Errors
    ///
    /// No speech model `id`, a download of it still stopping, a dictation or reading by it under way, or the model's
    /// directory could not be moved aside (in use by another program): the model is then kept whole.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        if self.catalog.get(id).is_none() {
            return Err(format!("No speech model {id}"));
        }
        if self.cancel(id) {
            return Err("The model's download is stopping; remove it again in a moment".to_string());
        }
        if let Some(engine) = moqui_lib::sync::lock(&self.engine).as_ref() {
            if engine.loaded().iter().any(|model| model.id == id && model.busy > 0) {
                return Err("The model is in use; remove it again when its dictation or reading ends".to_string());
            }
            engine.unload(id);
        }
        moqui_lib::sync::lock(&self.downloads).remove(id);
        let dir = self.store.model_dir(id).map_err(|error| error.to_string())?;
        if !dir.exists() {
            return Ok(());
        }
        let aside = self.config.models_location.join(format!(
            "{REMOVED_PREFIX}{id}-{}",
            jiff::Timestamp::now().as_millisecond()
        ));
        std::fs::rename(&dir, &aside).map_err(|error| {
            tracing::warn!(
                "The speech model {id} was not removed: {} not moved aside: {error}",
                dir.display()
            );
            "The model's files are in use (by a program using this computer's models); close it and remove again"
                .to_string()
        })?;
        if let Err(error) = std::fs::remove_dir_all(&aside) {
            tracing::warn!(
                "The speech model {id} is removed, but some of its files ({}) could not be deleted yet; they are deleted \
                 at the next start: {error}",
                aside.display()
            );
        }
        Ok(())
    }

    /// Stop with the app: downloads stop where they are (kept for a resume) and the engine shuts down, its sessions'
    /// threads ended. Later calls are refused.
    pub fn shutdown(&self) {
        self.shut.store(true, Ordering::SeqCst);
        for download in moqui_lib::sync::lock(&self.downloads).values() {
            download.stop.store(true, Ordering::SeqCst);
        }
        let engine = moqui_lib::sync::lock(&self.engine).take();
        if let Some(engine) = engine {
            engine.shutdown();
        }
    }

    /// The app came to the front (`true`) or went to the background (the phone's lifecycle, plans/Machine-Learning.md
    /// §2.10: its models run while it is in front). In the background every idle model unloads, one in use as its call
    /// ends (a reading stops at its next frame), and later calls are refused until it is in front again; downloads go on.
    pub fn set_foreground(&self, foreground: bool) {
        self.background.store(!foreground, Ordering::SeqCst);
        if foreground {
            return;
        }
        let Some(engine) = moqui_lib::sync::lock(&self.engine).clone() else {
            return;
        };
        for model in engine.loaded() {
            engine.unload(&model.id);
        }
        // a session just let go is still resetting its model (busy until its thread says it is done): unloaded on a
        // thread of its own once it is idle, not on the caller's (the app's lifecycle runs on its main thread)
        if engine.loaded().is_empty() {
            return;
        }
        let background = Arc::clone(&self.background);
        let spawned = std::thread::Builder::new()
            .name("speech-unload".to_string())
            .spawn(move || {
                let until = Instant::now() + RELEASE_WAIT;
                while Instant::now() < until && background.load(Ordering::SeqCst) {
                    let loaded = engine.loaded();
                    if loaded.is_empty() {
                        return;
                    }
                    for model in loaded.iter().filter(|model| model.busy == 0) {
                        engine.unload(&model.id);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            });
        if let Err(error) = spawned {
            tracing::warn!("The speech models in use were not unloaded in the background: {error}");
        }
    }
}

/// The longest a call that ended in the background waits for its session to be idle, to unload it.
const RELEASE_WAIT: Duration = Duration::from_secs(5);

/// A call while the app is in the background ([`DeviceSpeech::set_foreground`]).
const IN_BACKGROUND: &str = "Speech on this device runs only while the app is open";

/// The speech models of the framework's `ml/catalog.json` in `scripts`; an entry of another mode or script is left out.
fn read_catalog(scripts: &Path) -> Catalog {
    let file = scripts.join("catalog.json");
    let mut catalog = match std::fs::read_to_string(&file)
        .map_err(|error| error.to_string())
        .and_then(|text| Catalog::parse(&text, FRAMEWORK_CATALOG).map_err(|error| error.message))
    {
        Ok(catalog) => catalog,
        Err(message) => {
            tracing::error!(
                "The speech models' catalog {} was not read, and no model is offered: {message}",
                file.display()
            );
            Catalog::default()
        }
    };
    catalog
        .models
        .retain(|entry| matches!(entry.mode, Mode::Stt | Mode::Tts) && script_of(scripts, &entry.script).is_ok());
    catalog
}

/// The start of a removed model's directory name, moved aside until it is deleted ([`DeviceSpeech::remove`]); hidden,
/// so no store lists it.
const REMOVED_PREFIX: &str = ".removed-";

/// Delete what an earlier [`DeviceSpeech::remove`] could not (a file Windows kept mapped): each removed directory in
/// `models` on its own, one still held logged and left for the next start.
fn sweep_removed(models: &Path) {
    let Ok(entries) = std::fs::read_dir(models) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let removed = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(REMOVED_PREFIX));
        if !removed || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        if let Err(error) = std::fs::remove_dir_all(entry.path()) {
            tracing::warn!(
                "A removed speech model's files ({}) could not be deleted yet: {error}",
                entry.path().display()
            );
        }
    }
}

/// The catalog's name in its entries' `source`.
const FRAMEWORK_CATALOG: &str = "component://framework/ml/catalog.json";

/// The file of a script at `location` in `scripts`: only the framework's (`component://framework/ml/...`), held to
/// that directory.
fn script_of(scripts: &Path, location: &str) -> Result<PathBuf, String> {
    let path = location
        .strip_prefix(FRAMEWORK_ML)
        .ok_or_else(|| format!("The script {location} is not one the app carries"))?;
    moqui_ml::catalog::check_relative_path(path).map_err(|why| format!("The script {location}: {why}"))?;
    let file = scripts.join(path);
    if file.is_file() {
        Ok(file)
    } else {
        Err(format!("The script {location} is not in the app"))
    }
}

/// A session's error for the page: what failed, without the model's internals beyond its message.
fn said(error: &SessionError) -> String {
    error.to_string()
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// A recording the page sends: 16-bit little-endian 16 kHz mono samples in base64, as samples in [-1, 1].
///
/// # Errors
///
/// Not base64.
pub fn pcm16_base64(text: &str) -> Result<Vec<f32>, String> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map(|bytes| pcm16_le(&bytes))
        .map_err(|_| "The recording is not base64".to_string())
}

/// Speech for the page: `pcm` as a 16-bit WAV at `rate`, in base64.
pub fn wav16_base64(pcm: &[f32], rate: u32) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(wav16(pcm, rate))
}

/// 16-bit little-endian samples as samples in [-1, 1]; an odd last byte is dropped.
pub fn pcm16_le(bytes: &[u8]) -> Vec<f32> {
    let (pairs, _) = bytes.as_chunks::<2>();
    pairs
        .iter()
        .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32768.0)
        .collect()
}

/// `pcm` (mono samples in [-1, 1], clipped) as a 16-bit PCM WAV file at `rate`.
pub fn wav16(pcm: &[f32], rate: u32) -> Vec<u8> {
    let data_len = u32::try_from(pcm.len() * 2).unwrap_or(u32::MAX - 36);
    let mut out = Vec::with_capacity(44 + pcm.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in pcm {
        // clipped to the 16-bit range; the cast is exact after the clamp and round
        #[allow(clippy::cast_possible_truncation)]
        let value = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
