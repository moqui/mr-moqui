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

//! Where the framework reaches the agent runtime (crates/moqui-llm, plans/archive/LLM-A2A-Assist.md). That crate sits on top
//! of this one and submits one [`LlmHooks`]. A host built without it has none, and each place below acts as a build
//! without the agents: its services report the feature missing, `ec.llm` is not there, a skill file is not synced,
//! and speech to text ([`transcribe`], for call captions, voicemail and recordings) and text to speech ([`speak`],
//! for `speak#Text` and the phone's prompts from text) report `notBuiltIn`.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use moqui_lib::error::Error as LibError;

use crate::context::ExecutionContextFactory;
use crate::entity::EntityFacade;
use crate::screen::overlay::Overlay;
pub use crate::service::rust_services::RustServiceFn;

/// Submit the agent runtime's [`LlmHooks`]; moqui-llm does, once.
pub use inventory::submit;

/// What the framework calls in the agent runtime.
pub struct LlmHooks {
    /// Add the runtime's Rust services (`moqui_llm::…` locations) to the registry.
    pub register_services: fn(&mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String>,
    /// The overlay of a `canvas:<artifactId>` preview token (crate::screen::overlay::for_token).
    pub canvas_overlay: fn(&Arc<ExecutionContextFactory>, &str) -> Option<Overlay>,
    /// Sync the skill files into the database, on a dev instance's reload (crate::devtools::reload).
    pub sync_skills: fn(&ExecutionContextFactory, &EntityFacade) -> Result<SkillsSynced, LibError>,
    /// The `ec.llm` paths of the host table (`crate::script::host`), bound on every script engine.
    pub script_paths: &'static [crate::script::host::Path],
    /// Speech to text through the model bound to the request's feature ([`transcribe`]).
    pub transcribe: fn(&ExecutionContextFactory, &SpeechRequest<'_>) -> Result<String, SpeechError>,
    /// Speech to text of a whole recording, stretch by stretch, each with its time ([`transcribe_turns`]).
    pub transcribe_turns: fn(&ExecutionContextFactory, &SpeechRequest<'_>) -> Result<Turns, SpeechError>,
    /// The provider [`transcribe`] would use now for a feature ([`speech_provider`]); `speak` names the text to speech
    /// binding.
    pub speech_provider: fn(&ExecutionContextFactory, &str) -> Result<SpeechProvider, SpeechError>,
    /// Text to speech through the model bound to `speak` ([`speak`]).
    pub speak: SpeakFn,
}
inventory::collect!(LlmHooks);

/// The agent runtime's text to speech ([`speak`]): the request, and a callback that takes each chunk of encoded audio
/// and returns false to stop.
pub type SpeakFn =
    fn(&ExecutionContextFactory, &SpeakRequest<'_>, &mut dyn FnMut(&[u8]) -> bool) -> Result<Spoken, SpeechError>;

/// The counts of a skill sync, and one line for each file left out or row not written.
pub struct SkillsSynced {
    pub added: usize,
    pub changed: usize,
    pub retired: usize,
    pub problems: Vec<String>,
}

/// Audio to transcribe, for [`transcribe`]: the bytes of one file (WAV, Ogg, WebM, MP3 and the like) with its media
/// type, and what the caller knows of it. Live captions (plans/archive/Comms-Framework.md §6.4), voicemail and recordings use
/// this one seam.
#[derive(Debug, Clone, Default)]
pub struct SpeechRequest<'a> {
    pub audio: &'a [u8],
    /// `audio/wav`, `audio/ogg`, `audio/webm`, ...
    pub media_type: &'a str,
    /// An ISO 639-1 code; `None` lets the model tell.
    pub language: Option<&'a str>,
    /// Words to expect (names, terms), passed to the model as its prompt.
    pub prompt: Option<&'a str>,
    /// The user the call counts against (quotas, the `LlmCall` row): for a server job, the user who turned it on.
    pub user_id: Option<&'a str>,
    /// What asked, kept on the `LlmCall` row as its client (`captions:<callSessionId>`, `voicemail:<id>`).
    pub purpose: &'a str,
    /// The feature whose model transcribes: `transcribe` (empty is that), or `transcribe-live` for captions, which falls
    /// back to `transcribe` when unbound (plans/archive/Machine-Learning.md §2.2).
    pub feature: &'a str,
    /// The longest the provider may take; `None` is the provider's own limit.
    pub timeout: Option<std::time::Duration>,
    /// The longest the audio may be, in seconds, for a model that decodes it in this process (the built-in engine):
    /// the caller's own bound (a caption chunk's, `voicemail@max-seconds`); `None` is 600.
    pub max_seconds: Option<u32>,
    /// A whole recording's progress ([`transcribe_turns`]): told how far it is now and then, and answering false to
    /// stop it (a file's transcript job discarded meanwhile). `None` for one piece of audio.
    pub progress: Option<SpeechProgress<'a>>,
}

/// Told the fraction of a whole recording transcribed so far, 0 to 1 ([`SpeechRequest::progress`]); answers false to
/// stop the transcription, which then ends `canceled`.
#[derive(Clone, Copy)]
pub struct SpeechProgress<'a>(pub &'a (dyn Fn(f64) -> bool + Sync));

impl std::fmt::Debug for SpeechProgress<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SpeechProgress")
    }
}

/// Why audio was not transcribed, or text not spoken. `code` is one of `notBuiltIn` (no agent runtime in this binary,
/// or a model on the built-in engine with no engine here), `notConfigured` (no model bound to the feature, or the
/// runtime is off),
/// `invalid` (the audio, or the text and voice to speak), `refused` (text to speech for an external user, or with a
/// transaction open), `quota`, `failed` (the provider), `timeout`, and `canceled` (a whole recording its
/// [`SpeechProgress`] stopped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeechError {
    pub code: &'static str,
    pub message: String,
}

impl SpeechError {
    #[must_use]
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        SpeechError {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for SpeechError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

/// Who transcribes: what a consent notice names (`label`: the endpoint and model), and whether the audio stays on
/// this deployment's own network (`local`: an endpoint marked local).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeechProvider {
    pub label: String,
    pub local: bool,
    /// Whether a model that talks takes pictures while it does.
    pub sees: bool,
    /// What the model's output depends on besides the request: the endpoint, the model's provider name, its default
    /// voice and, on the built-in engine, the model's revision. A cache of spoken audio is kept by it, so a changed
    /// model or voice makes the audio again (plans/archive/Machine-Learning.md §2.6, "Prompts from text").
    pub version: String,
}

/// The encoding of spoken audio ([`speak`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SpeechFormat {
    /// Ogg Opus at 48 kHz (`audio/ogg`), the default.
    #[default]
    OggOpus,
    /// A mono 16-bit PCM WAV file (`audio/wav`) at the request's rate.
    Wav,
    /// Raw mono 16-bit little-endian PCM (`audio/pcm`) at the request's rate.
    Pcm,
}

impl SpeechFormat {
    /// `ogg-opus` (or `ogg`, `opus`), `wav` or `pcm`; empty is Ogg Opus.
    #[must_use]
    pub fn parse(name: &str) -> Option<SpeechFormat> {
        match name.trim().to_ascii_lowercase().as_str() {
            "" | "ogg-opus" | "ogg" | "opus" => Some(SpeechFormat::OggOpus),
            "wav" => Some(SpeechFormat::Wav),
            "pcm" => Some(SpeechFormat::Pcm),
            _ => None,
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            SpeechFormat::OggOpus => "ogg-opus",
            SpeechFormat::Wav => "wav",
            SpeechFormat::Pcm => "pcm",
        }
    }

    /// The media type of the encoded audio; PCM's names its rate (`audio/pcm;rate=24000`).
    #[must_use]
    pub fn media_type(self, rate: u32) -> String {
        match self {
            SpeechFormat::OggOpus => "audio/ogg".to_string(),
            SpeechFormat::Wav => "audio/wav".to_string(),
            SpeechFormat::Pcm => format!("audio/pcm;rate={rate}"),
        }
    }
}

/// Text to speak, for [`speak`] (plans/archive/Machine-Learning.md §2.6): `speak#Text`, the screens' streaming
/// transition and the phone's prompts from text use this one seam.
#[derive(Debug, Clone, Default)]
pub struct SpeakRequest<'a> {
    pub text: &'a str,
    /// One of the model's voices; `None` is the model's default (its `api-config` `voice`).
    pub voice: Option<&'a str>,
    /// An ISO 639-1 code, for a model that takes one; `None` lets the model tell.
    pub language: Option<&'a str>,
    /// The speed, 1.0 the model's own (0.25 to 4).
    pub speed: Option<f32>,
    pub format: SpeechFormat,
    /// The rate of WAV and PCM output, 8000 to 48000; `None` is the model's 24 kHz. Ogg Opus is always 48 kHz.
    pub rate: Option<u32>,
    /// Whether the output goes out as it is made: a WAV's header then names no length (a whole WAV is written with
    /// its lengths, so it is held until the end).
    pub streaming: bool,
    /// The user the call counts against (quotas, the `LlmCall` row).
    pub user_id: Option<&'a str>,
    /// What asked, kept on the `LlmCall` row as its client (`speak#Text`, `prompt:ivr`).
    pub purpose: &'a str,
    /// The feature whose model speaks: `speak` (empty is that).
    pub feature: &'a str,
    /// The longest the call may take; `None` is 120 seconds.
    pub timeout: Option<std::time::Duration>,
    /// Make the call with a transaction open on this thread, suspended while the model speaks (else refused).
    pub allow_in_transaction: bool,
    /// Stop once this many seconds of audio are made, keeping them (a prompt's bound); `None` is the model's whole
    /// answer, up to ten minutes.
    pub max_seconds: Option<u32>,
}

/// What [`speak`] made: the audio's media type and rate, its length, and who spoke it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spoken {
    pub media_type: String,
    pub rate: u32,
    pub duration_ms: u64,
    pub provider: SpeechProvider,
}

/// Speech to text through the agent runtime: the model bound to the request's feature (`transcribe`, or
/// `transcribe-live`) on an OpenAI-compatible endpoint (`/v1/audio/transcriptions`) or the built-in engine, with the
/// user's quota checked and the call kept as an `LlmCall`.
///
/// # Errors
///
/// `notBuiltIn` in a binary without the agent runtime (the `llm` feature); the others as [`SpeechError`] says.
pub fn transcribe(factory: &ExecutionContextFactory, request: &SpeechRequest<'_>) -> Result<String, SpeechError> {
    match get() {
        Some(hooks) => (hooks.transcribe)(factory, request),
        None => Err(not_built_in()),
    }
}

/// A recording's turns ([`transcribe_turns`]): each stretch of speech with its words and when it was said, in
/// milliseconds from the start of the audio on its own timeline (a recorder's gaps counted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpokenTurn {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// What [`transcribe_turns`] made: the turns with words, in order; the stretches the provider failed on (each logged,
/// the others kept); and the audio's length.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Turns {
    pub turns: Vec<SpokenTurn>,
    pub failed: usize,
    pub duration_ms: u64,
}

/// Speech to text of a whole recording (a call recording's track, an audio file; plans/archive/Machine-Learning.md
/// §2.9): the audio (WAV or Ogg Opus only) decoded on its own timeline, cut into stretches of speech by level, and each
/// stretch sent to [`transcribe`] on its own, so its words keep the time they were said and the turns of several tracks
/// merge by time. `request.max_seconds` bounds the whole audio here (two hours when `None`).
///
/// # Errors
///
/// `notBuiltIn` without the agent runtime; `invalid` for audio that is not WAV or Ogg Opus or does not decode; a
/// refusal that holds for every stretch (`notConfigured`, `notBuiltIn`, `quota`) at once; and the last error when no
/// stretch was transcribed.
pub fn transcribe_turns(factory: &ExecutionContextFactory, request: &SpeechRequest<'_>) -> Result<Turns, SpeechError> {
    match get() {
        Some(hooks) => (hooks.transcribe_turns)(factory, request),
        None => Err(not_built_in()),
    }
}

/// The provider [`transcribe`] would use now for `feature` (empty is `transcribe`), for a policy check and a notice
/// before any audio goes out.
///
/// # Errors
///
/// As [`transcribe`], without calling the provider.
pub fn speech_provider(factory: &ExecutionContextFactory, feature: &str) -> Result<SpeechProvider, SpeechError> {
    match get() {
        Some(hooks) => (hooks.speech_provider)(factory, feature),
        None => Err(not_built_in()),
    }
}

/// Text to speech through the agent runtime: `request.text` spoken by the model bound to `speak` (an OpenAI-compatible
/// endpoint's `/v1/audio/speech` or the built-in engine), encoded as `request.format`; `on_chunk` gets the encoded
/// bytes in order as they are made and returns false to stop (the client went away), which ends the call with what was
/// made. The user's quota is checked and the call kept as an `LlmCall`.
///
/// # Errors
///
/// `notBuiltIn` in a binary without the agent runtime (the `llm` feature); `notConfigured` (no `speak` binding, or
/// a built-in model not downloaded), `invalid` (the text, voice or format), `quota`, `failed` and `timeout` as
/// [`SpeechError`] says.
pub fn speak(
    factory: &ExecutionContextFactory,
    request: &SpeakRequest<'_>,
    on_chunk: &mut dyn FnMut(&[u8]) -> bool,
) -> Result<Spoken, SpeechError> {
    match get() {
        Some(hooks) => (hooks.speak)(factory, request, on_chunk),
        None => Err(SpeechError::new(
            "notBuiltIn",
            "text to speech is not built in: this binary has no agent runtime (the llm feature)",
        )),
    }
}

fn not_built_in() -> SpeechError {
    SpeechError::new(
        "notBuiltIn",
        "speech to text is not built in: this binary has no agent runtime (the llm feature)",
    )
}

/// The agent runtime's hooks, when this binary links it.
#[must_use]
pub fn get() -> Option<&'static LlmHooks> {
    static HOOKS: OnceLock<Option<&'static LlmHooks>> = OnceLock::new();
    *HOOKS.get_or_init(|| {
        let mut entries = inventory::iter::<LlmHooks>.into_iter();
        let first = entries.next();
        if entries.next().is_some() {
            tracing::error!("more than one agent runtime submitted LlmHooks; using the first");
        }
        first
    })
}

/// Whether this binary links the agent runtime.
#[must_use]
pub fn linked() -> bool {
    get().is_some()
}
