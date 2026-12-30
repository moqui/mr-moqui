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

//! Speech on the device (plans/archive/Machine-Learning.md §2.10, M9; feature `speech`): speech to text for dictation
//! and text to speech for reading aloud, run by the built-in engine (`moqui_ml::session::Engine`) in the app's own
//! process, with no node and no server. The desktop app in client mode holds one [`DeviceSpeech`] for its life;
//! moqui-client-tauri's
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
//! - **On the phone** ([`DeviceSpeech::phone`], the Android app's build with speech, [`phone_config`]): the CPU alone,
//!   one model loaded at a time within [`PHONE_MEMORY_PERCENT`] of the phone's memory, unloaded after
//!   [`PHONE_IDLE_UNLOAD_MINUTES`], and only while the app is in front ([`DeviceSpeech::set_foreground`]: in the
//!   background the engine shuts down, a load or call under way interrupted, the allocator's free memory given back to
//!   the system, and calls are refused). A download the person keeps to unmetered networks waits, and pauses with what
//!   arrived kept, while the phone's [`Network`] says the network is metered (the map packages' choice,
//!   docs/ui/Mobile-Client.md); "now" switches one waiting or under way to any network.
//! - **Downloads** that fail on the network (a cut, a timeout, a server error) go on from where they stopped, by range,
//!   up to [`DOWNLOAD_RETRIES`] times with a growing wait; a refusal (a 4xx answer) or a file that does not match ends
//!   one as failed.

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
use moqui_ml::store::need::held_on;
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

/// How many times a download that failed on the network goes on from where it stopped before it is failed.
pub const DOWNLOAD_RETRIES: usize = 4;
/// The wait before each retry; an attempt that got bytes starts the count again.
const RETRY_WAITS: [Duration; DOWNLOAD_RETRIES] = if cfg!(test) {
    [Duration::from_millis(20); DOWNLOAD_RETRIES]
} else {
    [
        Duration::from_secs(5),
        Duration::from_secs(20),
        Duration::from_secs(60),
        Duration::from_secs(120),
    ]
};

/// On the phone a model is unloaded this soon after its last use (the desktop keeps one [`IDLE_UNLOAD_MINUTES`]).
pub const PHONE_IDLE_UNLOAD_MINUTES: u64 = 2;
/// The share of the phone's memory the models may hold: admission refuses a model over it, as the free memory a phone
/// reports does not count what Android's low-memory killer would take back. Qwen3-TTS at q8_0 asks about 3.2 GB (its
/// 1.7 GB of weights and the catalog's 1.5 GB of working memory; about 2.6 GB resident at its peak), so 60% lets a 6 GB
/// phone read aloud, where 40% would refuse it below 10 GB.
pub const PHONE_MEMORY_PERCENT: u64 = 60;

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
    /// Kept to unmetered networks: the person's latest choice, which a download under way reads as it goes.
    unmetered_only: Arc<AtomicBool>,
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
    /// The engine a move to the background shut down, still ending its sessions' threads: the next engine waits for it.
    stopping: Mutex<Option<std::thread::JoinHandle<()>>>,
    shut: AtomicBool,
    /// The app is in the background (the phone's): calls are refused and no engine runs.
    background: AtomicBool,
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

/// The engine's settings on a phone (plans/archive/Machine-Learning.md §2.10): [`device_config`] on the CPU alone,
/// whatever a GPU the build might find; one session (a dictation's model unloads for a reading's, never both in
/// memory); the models held to [`phone_memory_mb`] of the phone's memory; unloaded after [`PHONE_IDLE_UNLOAD_MINUTES`].
pub fn phone_config(models: &Path) -> EngineConfig {
    EngineConfig {
        device: DeviceKind::Cpu,
        max_concurrent: 1,
        max_memory_mb: phone_memory_mb(moqui_ml::hardware::memory().total_bytes),
        idle_unload_minutes: PHONE_IDLE_UNLOAD_MINUTES,
        ..device_config(models)
    }
}

/// [`PHONE_MEMORY_PERCENT`] of a phone's `total_bytes` of memory in MiB (Android's `totalMem`, the kernel's
/// `MemTotal`); 0, no limit beyond the free memory, when it is not known.
pub fn phone_memory_mb(total_bytes: Option<u64>) -> u64 {
    total_bytes.map_or(0, |total| total / 100 * PHONE_MEMORY_PERCENT / (1024 * 1024))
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
            stopping: Mutex::new(None),
            shut: AtomicBool::new(false),
            background: AtomicBool::new(false),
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
        let millis = elapsed_ms(started);
        let text = transcript.full_text().trim().to_string();
        // the time of each, for how a device keeps up (the first after a load includes loading the model)
        tracing::info!(
            "Speech on this device: {} transcribed {audio_ms} ms of audio in {millis} ms (RTF {:.2}), {} characters",
            entry.id,
            ratio(millis, audio_ms),
            text.chars().count()
        );
        Ok(Transcribed {
            model: entry.id.clone(),
            text,
            language: transcript.language,
            audio_ms,
            millis,
        })
    }

    /// `text` spoken by the device's text to speech model, in `voice` when given (one of the model's).
    ///
    /// # Errors
    ///
    /// No model is downloaded, the text is empty or too long, the voice is not the model's, or the model failed.
    pub fn speak(&self, text: &str, voice: Option<&str>) -> Result<Spoken, String> {
        let mut pcm = Vec::new();
        let mut spoken = self.speak_frames(text, voice, &mut |frame| {
            pcm.extend_from_slice(frame);
            true
        })?;
        spoken.pcm = pcm;
        Ok(spoken)
    }

    /// `text` spoken as [`Self::speak`] speaks it, each frame of 24 kHz samples given to `on_frame` as the model makes
    /// it (the first within a fraction of a second, so a reading plays as it is made); `on_frame` returning false stops
    /// the model, the reading ending with what was made. The answer's `pcm` is empty.
    ///
    /// # Errors
    ///
    /// As [`Self::speak`].
    pub fn speak_frames(
        &self,
        text: &str,
        voice: Option<&str>,
        on_frame: &mut dyn FnMut(&[f32]) -> bool,
    ) -> Result<Spoken, String> {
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
        let mut samples = 0_u64;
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
                    samples += frame.len() as u64;
                    return on_frame(&frame);
                }
                true
            },
        )?;
        if !matches!(response, Response::Spoken { .. }) {
            return Err(format!("The model {} did not answer speech", entry.id));
        }
        let millis = elapsed_ms(started);
        let audio_ms = (samples * 1000) / u64::from(SPEAK_RATE);
        tracing::info!(
            "Speech on this device: {} read {} characters as {audio_ms} ms of audio in {millis} ms (RTF {:.2}), the first audio at {} ms",
            entry.id,
            text.chars().count(),
            ratio(millis, audio_ms),
            first_millis.map_or_else(|| "none".to_string(), |first| first.to_string())
        );
        Ok(Spoken {
            model: entry.id.clone(),
            pcm: Vec::new(),
            millis,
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
        let opened = engine.open(&spec, CALLER, serde_json::Value::Null);
        // the app went to the background while the model loaded: the move shut this engine down (the load interrupted),
        // or the load ended just before; either way the call goes no further
        if self.background.load(Ordering::SeqCst) {
            return Err(IN_BACKGROUND.to_string());
        }
        let session = opened.map_err(|error| said(&error))?;
        let pending = session.send(request);
        let mut result = None;
        // once the caller says stop, the chunks the model made before the stop reached it are dropped, not given
        let mut stopped = false;
        for event in pending {
            match event {
                Event::Chunk(_) if stopped => {}
                Event::Chunk(chunk) => {
                    if !on_chunk(chunk) {
                        stopped = true;
                        session.stop();
                    }
                }
                Event::Done(done) => result = Some(done),
            }
        }
        drop(session);
        // a call the move to the background interrupted (its engine shut down) says so, not the engine's words
        if self.background.load(Ordering::SeqCst) && !matches!(result, Some(Ok(_))) {
            return Err(IN_BACKGROUND.to_string());
        }
        match result {
            Some(done) => done.map_err(|error| said(&error)),
            None => Err(format!("The model {} ended without an answer", entry.id)),
        }
    }

    /// The engine, made at the first call in front. `shut` and `background` are read under the engine's lock, which
    /// [`Self::shutdown`] and [`Self::set_foreground`] take after setting them, so no engine is made after either took
    /// the last one. A new engine first waits for one a move to the background is still shutting down, so two never
    /// hold models at once.
    fn engine(&self) -> Result<Engine, String> {
        let mut engine = moqui_lib::sync::lock(&self.engine);
        if self.shut.load(Ordering::SeqCst) {
            return Err("Speech on this device has stopped".to_string());
        }
        if self.background.load(Ordering::SeqCst) {
            return Err(IN_BACKGROUND.to_string());
        }
        if engine.is_none() {
            if let Some(stopping) = moqui_lib::sync::lock(&self.stopping).take() {
                let _ = stopping.join();
            }
        }
        Ok(engine
            .get_or_insert_with(|| Engine::new(self.config.clone(), self.hooks.clone()))
            .clone())
    }

    /// How the engine runs `entry`: its script in the framework's `ml/`, its files in the store.
    fn spec(&self, entry: &CatalogEntry, engine: &Engine) -> Result<ModelSpec, String> {
        let script = script_of(&self.scripts, &entry.script)?;
        let on = held_on(engine.config().device);
        let mut spec = ModelSpec::from_catalog(entry, &self.store, script, on).map_err(|error| error.to_string())?;
        spec.lib_roots = vec![self.scripts.clone()];
        // a model that keeps up only on some devices (the catalog's keeps_up_on: Qwen3-TTS on the CPU on a Mac, at q8_0)
        // runs on the CPU where `auto` would pick a GPU it does not keep up on, as a family binding on a server does
        if engine.config().device == DeviceKind::Auto && !entry.keeps_up_on(auto_class()) {
            spec.device = Some(DeviceKind::Cpu);
        }
        Ok(spec)
    }

    /// Download model `id`'s files on a thread of their own: asked for by the person, never at first use. Its state
    /// is in [`Self::models`]; a download of it already under way goes on, taking this `unmetered_only` (so "now"
    /// starts one that was waiting for an unmetered network). With `unmetered_only` (the phone's choice), while the
    /// [`Network`] says the network is metered it waits, and one under way pauses with what arrived kept.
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
        let network = moqui_lib::sync::lock(&self.network).clone();
        let (stop, only) = {
            let mut downloads = moqui_lib::sync::lock(&self.downloads);
            if let Some(download) = downloads.get(id) {
                if download.state.under_way() {
                    if download.stop.load(Ordering::SeqCst) {
                        return Err(
                            "The model's last download is still stopping; download it again in a moment".to_string(),
                        );
                    }
                    download.unmetered_only.store(unmetered_only, Ordering::SeqCst);
                    return Ok(());
                }
            }
            let stop = Arc::new(AtomicBool::new(false));
            let only = Arc::new(AtomicBool::new(unmetered_only));
            downloads.insert(
                id.to_string(),
                Download {
                    state: DownloadState::Downloading {
                        done: 0,
                        total: entry.download_bytes(),
                    },
                    stop: Arc::clone(&stop),
                    unmetered_only: Arc::clone(&only),
                },
            );
            (stop, only)
        };
        let speech = Arc::clone(self);
        let started = std::thread::Builder::new()
            .name("speech-model-download".to_string())
            .spawn(move || {
                let kept = network.as_deref().map(|network| Kept { network, only: &only });
                speech.run_download(&entry, &stop, kept.as_ref());
            });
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

    /// Wait while the download is kept to unmetered networks and `kept`'s network says it is metered, as `waiting`,
    /// asking it every [`NETWORK_CHECK`] (and the person's choice more often): whether the download may go on (false:
    /// it was cancelled or the speech shut down meanwhile).
    fn wait_unmetered(&self, entry: &CatalogEntry, stop: &AtomicBool, kept: &Kept<'_>) -> bool {
        let mut told = false;
        while kept.metered() {
            if !told {
                tracing::info!(
                    "The speech model {}'s download waits for an unmetered network",
                    entry.id
                );
                self.set_waiting(&entry.id, true);
                told = true;
            }
            let until = Instant::now() + NETWORK_CHECK;
            while Instant::now() < until && kept.only() {
                if self.stopping(stop) {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        self.set_waiting(&entry.id, false);
        !self.stopping(stop)
    }

    /// Wait `wait` before a retry, unless the download is stopped meanwhile: whether it may go on.
    fn wait_retry(&self, stop: &AtomicBool, wait: Duration) -> bool {
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if self.stopping(stop) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10).min(wait));
        }
        !self.stopping(stop)
    }

    fn run_download(&self, entry: &CatalogEntry, stop: &AtomicBool, kept: Option<&Kept<'_>>) {
        let mut retries = 0;
        let fetched = loop {
            if let Some(kept) = kept {
                if !self.wait_unmetered(entry, stop, kept) {
                    break Ok(Err(moqui_ml::store::StoreError::Cancelled { id: entry.id.clone() }));
                }
            }
            // a metered network seen while it runs pauses it (the store keeps what arrived) and it waits again
            let mut metered = false;
            let mut got = false;
            let mut checked = Instant::now();
            let mut progress = |progress: &moqui_ml::store::Progress| {
                got |= progress.file_done > 0;
                if let Some(download) = moqui_lib::sync::lock(&self.downloads).get_mut(&entry.id) {
                    if let DownloadState::Downloading { done, total } = &mut download.state {
                        // the bytes already there count as done: the progress is of what this fetch gets
                        *total = entry.download_bytes();
                        *done = entry.download_bytes().saturating_sub(progress.total) + progress.done;
                    }
                }
                if let Some(kept) = kept {
                    if checked.elapsed() >= NETWORK_CHECK {
                        checked = Instant::now();
                        metered = kept.metered();
                    }
                }
                !metered && !self.stopping(stop)
            };
            let fetched = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.store.fetch(entry, self.fetch.as_ref(), &mut progress)
            }));
            if self.stopping(stop) {
                break fetched;
            }
            let Ok(Err(error)) = &fetched else {
                break fetched;
            };
            // paused for a metered network, or cut as Wi-Fi went (a failed request, a metered network now): it waits
            let cut = kept.is_some_and(|kept| match error {
                moqui_ml::store::StoreError::Cancelled { .. } => metered,
                moqui_ml::store::StoreError::Fetch { .. } => kept.metered(),
                _ => false,
            });
            if cut {
                continue;
            }
            // failed on the network: again from where it stopped, a few times, waiting longer each time (a frozen app's
            // download comes back to a dead connection)
            if let moqui_ml::store::StoreError::Fetch { message, .. } = error {
                if got {
                    retries = 0;
                }
                if retries < DOWNLOAD_RETRIES && !fetch::refused(message) {
                    tracing::info!(
                        "The speech model {}'s download goes on after a failure ({}): {message}",
                        entry.id,
                        retries + 1
                    );
                    if self.wait_retry(stop, RETRY_WAITS[retries]) {
                        retries += 1;
                        continue;
                    }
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
        let engine = moqui_lib::sync::lock(&self.engine).clone();
        if let Some(engine) = engine {
            // a session its call just let go is still resetting its model: a short wait for it, not a refusal
            let busy = || engine.loaded().iter().any(|model| model.id == id && model.busy > 0);
            let until = Instant::now() + RELEASE_WAIT;
            while busy() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            if busy() {
                return Err("The model is in use; remove it again when its dictation or reading ends".to_string());
            }
            engine.unload(id);
            release_memory();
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

    /// The app came to the front (`true`) or went to the background (the phone's lifecycle,
    /// plans/archive/Machine-Learning.md §2.10: its models run while it is in front). In the background the engine
    /// shuts down on a thread of its own (the lifecycle runs on the app's main thread): a model loading, a dictation
    /// and a reading under way are interrupted, every model unloads, and the allocator gives the freed memory back to
    /// the system ([`release_memory`]); later calls are refused until the app is in front again, when the next call
    /// makes a new engine. Downloads go on.
    pub fn set_foreground(&self, foreground: bool) {
        self.background.store(!foreground, Ordering::SeqCst);
        if foreground {
            return;
        }
        let Some(engine) = moqui_lib::sync::lock(&self.engine).take() else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("speech-background".to_string())
            .spawn(move || {
                engine.shutdown();
                drop(engine);
                release_memory();
            });
        match spawned {
            Ok(handle) => {
                let earlier = moqui_lib::sync::lock(&self.stopping).replace(handle);
                // one an earlier move started has ended or ends by itself; it is not waited for here
                drop(earlier);
            }
            Err(error) => tracing::warn!("The speech engine was not shut down in the background: {error}"),
        }
    }

    /// Wait for the engine a move to the background is shutting down (tests).
    #[cfg(test)]
    fn wait_stopped(&self) {
        if let Some(stopping) = moqui_lib::sync::lock(&self.stopping).take() {
            let _ = stopping.join();
        }
    }
}

/// Give the memory the allocator holds free back to the system, after the models unloaded (Android's Scudo keeps freed
/// pages and large blocks cached, so an app's resident memory need not drop when its models go): `mallopt(M_PURGE_ALL)`
/// from Android 14, else `M_PURGE`. Elsewhere nothing: glibc and macOS give large blocks back as they are freed.
pub fn release_memory() {
    #[cfg(target_os = "android")]
    {
        // bionic's <malloc.h>
        const M_PURGE: std::ffi::c_int = -101;
        const M_PURGE_ALL: std::ffi::c_int = -104;
        extern "C" {
            fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
        }
        // SAFETY: mallopt takes plain integers; an option the platform does not know answers 0 and changes nothing
        let purged = unsafe { mallopt(M_PURGE_ALL, 0) == 1 || mallopt(M_PURGE, 0) == 1 };
        if !purged {
            tracing::info!("The allocator did not give the speech models' memory back to the system");
        }
    }
}

/// A download kept to unmetered networks: the device's network and the person's choice, which "now" changes.
struct Kept<'a> {
    network: &'a dyn Network,
    only: &'a AtomicBool,
}

impl Kept<'_> {
    fn only(&self) -> bool {
        self.only.load(Ordering::SeqCst)
    }

    /// Whether the download is to wait: kept to unmetered networks, on a metered one.
    fn metered(&self) -> bool {
        self.only() && self.network.metered()
    }
}

/// The longest [`DeviceSpeech::remove`] waits for a session its call just let go to finish resetting its model.
const RELEASE_WAIT: Duration = if cfg!(test) {
    Duration::from_millis(200)
} else {
    Duration::from_secs(2)
};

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
    catalog.models.retain(|entry| {
        matches!(entry.mode, Mode::Stt | Mode::Tts)
            && moqui_ml::speech::provides(&entry.requires)
            && script_of(scripts, &entry.script).is_ok()
    });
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

/// The device class (as the catalog's `keeps_up_on` names them) of what `auto` opens, `None` when it opens nothing.
fn auto_class() -> Option<&'static str> {
    let device = moqui_ml::device::device(DeviceKind::Auto).ok()?;
    let kind = if device.is_cuda() {
        DeviceKind::Cuda(0)
    } else if device.is_metal() {
        DeviceKind::Metal(0)
    } else if device.is_vulkan() {
        DeviceKind::Vulkan(0)
    } else {
        DeviceKind::Cpu
    };
    moqui_ml::store::need::device_class(kind, moqui_ml::device::is_integrated_gpu(&device))
}

/// `millis` of work per millisecond of audio: the real-time factor, under 1 when it keeps up.
#[allow(clippy::cast_precision_loss)]
fn ratio(millis: u64, audio_ms: u64) -> f64 {
    millis as f64 / audio_ms.max(1) as f64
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

/// Speech for the page as it is made: `pcm` as 16-bit little-endian samples (clipped), in base64.
pub fn pcm16_le_base64(pcm: &[f32]) -> String {
    use base64::Engine as _;
    let bytes: Vec<u8> = pcm
        .iter()
        .flat_map(|sample| sample_i16(*sample).to_le_bytes())
        .collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A sample in [-1, 1] as 16 bits, clipped.
#[allow(clippy::cast_possible_truncation)]
fn sample_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16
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
