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

//! The built-in engine behind the `local` protocol (plans/archive/Machine-Learning.md §2.2, §2.1.3, §2.6, D12): a model
//! on an endpoint of protocol `local` is answered in this process, by the [`LocalEngine`] registered with
//! [`set_engine`], through the facade's bindings like any other model (quotas and the `LlmCall` log apply, with no
//! price).
//!
//! [`LocalEngine`] is the mode contract of §2.1.3 as Rust calls: `embed`, `classify`, `transcribe` (whole, or a stream
//! of pushes and a finish), `speak` with 24 kHz frames that a callback can stop, `voices`, `chat` with its text as it
//! is made (§2.11: the `local` protocol's chat, [`chat`], reads its tool calls), `open_live` ([`live`]), `context`, and
//! `status`. The engine is
//! registered once per process ([`set_engine`]): under the `ml` feature, `engine` registers moqui-ml's when the server
//! starts, on the catalogs, store and settings of `models` (`ml` in the conf). With none registered, and always without
//! the `ml` feature, a model on the local endpoint answers [`LocalError::NotBuiltIn`]. [`readiness`] names, under
//! "Needs attention", a feature bound to a local model that cannot answer (not built in, not in a catalog, not
//! downloaded).
//!
//! **The fake engine** ([`fake`], §2.6) is always compiled: a model whose provider model name is `fake`, or starts with
//! `fake:` (the rest of the name is free, a label such as `fake:stt`), is answered by it with no model files, whatever
//! engine is registered. Its answers are deterministic; [`fake`] says what each mode gives and which `api-config` keys
//! change it. It is how the regression tests reach captions, voicemail, embeddings, classification and the gateway
//! routes through a local binding.
//!
//! **Bounds.** Every engine call has a [`Call`]: a deadline and a cancel token, which the engine checks between its
//! steps (a frame, a push) and answers [`LocalError::Timeout`] or [`LocalError::Canceled`] past. The facade's calls run
//! under [`with_permit`], a process-wide count of engine calls at once (half the available parallelism, at least
//! one), so a burst of requests queues instead of holding every decoded recording at once; images have a line of their
//! own for each model ([`in_line`]). A recording is decoded to
//! 16 kHz floats once ([`pcm16k`]), Ogg Opus at 16 kHz directly, at most the seconds its caller allows. A model's name
//! is an id ([`valid_name`]), never a path.
//!
//! **System's Built-in page** ([`admin`], §2.4) shows the hardware, the installed and catalog models with their fit
//! marks, downloads, removes, loads and unloads them, adds a model from disk with its confirmed script, keeps each
//! model's settings ([`rows`], `LlmLocalModel`), tries a model and binds it to a feature.

pub mod admin;
pub mod chat;
#[cfg(feature = "ml")]
pub mod engine;
pub mod fake;
pub mod live;
#[cfg(feature = "ml")]
pub mod models;
pub mod readiness;
#[cfg(feature = "ml")]
pub mod remote;
pub mod rows;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_lib::sync::{lock, wait_timeout};

use serde_json::Value as Json;

use self::live::{LiveOptions, LiveSession, LiveTraits};
use crate::conf::{ModelConf, ProtocolId};
use crate::provider::CancelToken;
use crate::registry::Target;

/// The rate of the audio [`LocalEngine::transcribe`] hears.
pub const STT_RATE: u32 = 16_000;
/// The rate of the audio [`LocalEngine::speak`] gives.
pub const TTS_RATE: u32 = 24_000;
/// The longest recording decoded for the engine, in seconds, whatever its caller allows.
pub const MAX_AUDIO_SECONDS: u32 = 30 * 60;
/// The longest recording decoded when the caller names no limit: `voicemail@max-seconds`' own upper bound.
pub const DEFAULT_AUDIO_SECONDS: u32 = 600;

/// The bounds of one engine call: when it must end, and a token the caller cancels it by; and where the engine says
/// what model it opened ([`Opened`]), for the call's `LlmCall` row.
#[derive(Clone, Copy, Debug, Default)]
pub struct Call<'a> {
    pub deadline: Option<Instant>,
    pub cancel: Option<&'a CancelToken>,
    pub opened: Option<&'a Opened>,
}

/// What a call tells back for its `LlmCall` row: the model an engine call opened its session of (a family's variant,
/// plans/archive/ML-Helper.md H-6), so that the row names the model that answered it, not the family; and whether a call
/// to an endpoint was sent.
#[derive(Debug, Default)]
pub struct Opened {
    model: Mutex<Option<String>>,
    pub(crate) sent: crate::provider::pump::Sent,
}

impl Opened {
    /// The model the call opened, the last when it opened more than one; `None` before one opened.
    pub fn model(&self) -> Option<String> {
        lock(&self.model).clone()
    }
}

impl<'a> Call<'a> {
    /// A call that ends by `deadline` (when there is one) or when `cancel` is set.
    pub fn new(deadline: Option<Instant>, cancel: Option<&'a CancelToken>) -> Self {
        Self {
            deadline,
            cancel,
            opened: None,
        }
    }

    /// The same call, the model it opens told to `opened`.
    #[must_use]
    pub fn noting(self, opened: &'a Opened) -> Self {
        Self {
            opened: Some(opened),
            ..self
        }
    }

    /// Tells the caller the call opened a session of `model` (the built-in engine's).
    #[cfg(feature = "ml")]
    pub(crate) fn note_opened(&self, model: &str) {
        if let Some(opened) = self.opened {
            *lock(&opened.model) = Some(model.to_string());
        }
    }

    /// A call that ends `timeout` from now.
    pub fn within(timeout: Duration) -> Self {
        Self::new(Some(Instant::now() + timeout), None)
    }

    /// Whether the call may go on: [`LocalError::Canceled`] once canceled, [`LocalError::Timeout`] past the deadline.
    ///
    /// # Errors
    ///
    /// As said.
    pub fn check(&self) -> Result<(), LocalError> {
        if self.cancel.is_some_and(CancelToken::is_canceled) {
            return Err(LocalError::Canceled(
                "the built-in engine's call was canceled".to_string(),
            ));
        }
        if self.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(LocalError::Timeout(
                "the built-in engine's call ran out of time".to_string(),
            ));
        }
        Ok(())
    }
}

/// What a text is embedded as: a search query or a stored document (models with prefixes or instructions per kind).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmbedKind {
    Query,
    #[default]
    Document,
}

/// A classification: the label chosen (one of the caller's), and a score in 0..=1 for each label, in the caller's order.
#[derive(Clone, Debug, PartialEq)]
pub struct Classified {
    pub label: String,
    pub scores: Vec<(String, f32)>,
}

/// The options of a transcription.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscribeOptions {
    /// An ISO 639-1 code; `None` lets the model tell.
    pub language: Option<String>,
    /// Word timings in the segments.
    pub timestamps: bool,
}

/// A word or a phoneme of a transcript or of spoken audio, with its times in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Timing {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

/// A stretch of a transcript, its times in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub start: f32,
    pub end: f32,
    pub text: String,
    /// With [`TranscribeOptions::timestamps`], where the model has them.
    pub words: Vec<Timing>,
}

/// What [`LocalEngine::transcribe`] heard.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    pub language: Option<String>,
    pub segments: Vec<Segment>,
}

impl Transcript {
    /// The text of the segments, joined by a space.
    pub fn text(&self) -> String {
        self.segments
            .iter()
            .map(|segment| segment.text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A transcription that hears its audio as it comes ([`LocalEngine::open_transcribe`]).
pub trait TranscribeStream: Send {
    /// More 16 kHz audio (about 100 ms a call); the text so far when the model has a partial one.
    ///
    /// # Errors
    ///
    /// The engine's error, or `call`'s bound; the stream is not usable after one.
    fn push(&mut self, pcm16k: &[f32], call: &Call<'_>) -> Result<Option<String>, LocalError>;

    /// The text of the audio pushed so far, worked out now: the speaker has paused, so a `finish` with no more audio
    /// has nothing left to do. By default a push of no audio, which a model script takes as this.
    ///
    /// # Errors
    ///
    /// As [`TranscribeStream::push`].
    fn partial(&mut self, call: &Call<'_>) -> Result<Option<String>, LocalError> {
        self.push(&[], call)
    }

    /// The end of the audio: the final transcript.
    ///
    /// # Errors
    ///
    /// The engine's error, or `call`'s bound.
    fn finish(self: Box<Self>, call: &Call<'_>) -> Result<Transcript, LocalError>;
}

/// The options of [`LocalEngine::speak`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpeakOptions {
    /// One of [`LocalEngine::voices`]; `None` is the model's default (its `api-config` may name one).
    pub voice: Option<String>,
    /// The speed, 1.0 the model's own.
    pub rate: Option<f32>,
    /// An ISO 639-1 code; `None` lets the model tell (given to the script as its session's `language`).
    pub language: Option<String>,
}

/// The options of [`LocalEngine::generate_image`]; what is `None` is the model's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageOptions {
    /// Pixels, a multiple of 16.
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub steps: Option<u32>,
    /// The same seed gives the same image on the same device; `None` is one of the model's choosing, told in
    /// [`MadeImage::seed`].
    pub seed: Option<u32>,
    /// The files of the images to edit; none makes a new image.
    pub images: Vec<Vec<u8>>,
}

/// An image a model made: its RGB bytes, row by row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MadeImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
    pub seed: Option<u32>,
    pub steps: Option<u32>,
    /// The prompt's tokens.
    pub tokens: u64,
    /// The prompt was longer than the model reads, and its end was left out.
    pub truncated: bool,
}

/// The options of [`LocalEngine::generate_video`]; what is `None` is the model's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoOptions {
    /// Pixels, a multiple of 32.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// One more than a multiple of four.
    pub frames: Option<u32>,
    /// As [`ImageOptions::seed`].
    pub seed: Option<u32>,
}

/// What a video model tells as it works: all of its steps, and then the frames, a few at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoPart {
    /// The steps done, of how many.
    Step { step: u32, steps: u32 },
    /// The next `frames` frames: their RGB bytes frame by frame and row by row.
    Frames {
        frames: u32,
        width: u32,
        height: u32,
        rgb: Vec<u8>,
    },
}

/// A video a model made, whose frames went before it as [`VideoPart::Frames`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MadeVideo {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    /// Frames a second.
    pub fps: u32,
    pub seed: Option<u32>,
    pub steps: Option<u32>,
    /// The prompt's tokens.
    pub tokens: u64,
    /// The prompt was longer than the model reads, and its end was left out.
    pub truncated: bool,
}

/// The largest video a model makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoLimits {
    /// Of one frame.
    pub max_pixels: u64,
    pub max_frames: u32,
}

/// A voice of a text to speech model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    pub id: String,
    pub name: String,
    pub language: Option<String>,
}

/// A chat request to a model on the engine (plans/archive/Machine-Learning.md §2.11): the messages as Hugging Face's
/// chat messages (`role`, `content`, an assistant's `tool_calls`, a tool result's `tool_call_id`), and the options a
/// chat script takes (`max_tokens`, `enable_thinking`, `tools`, `schema`, `cache`, the sampling settings).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatRequest {
    pub messages: Json,
    pub options: Json,
    /// The files of the images the messages name, each by its place here.
    pub images: Vec<Vec<u8>>,
    /// The session this conversation last used is taken first, where its key/value cache is kept.
    pub affinity: Option<String>,
    /// The key of the engine's fair share (the user), when the call is made off the user's thread.
    pub caller: Option<String>,
}

/// What a chat model answered: its text (tool calls in it as the model wrote them), why it ended (`stop`, `length`,
/// `context_overflow`) and the tokens of the prompt, of those its kept cache already had, of the reply and of its
/// reasoning (part of the reply); `estimated` when the script did not report them (a call interrupted after its caller
/// stopped it) and they were counted from the text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatReply {
    pub text: String,
    pub finish: String,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub reasoning: u64,
    pub estimated: bool,
    pub first_token_ms: Option<u64>,
}

/// Whether a model can take a call here: the engine knows it, its files are here, and it is in memory now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelStatus {
    pub built_in: bool,
    pub downloaded: bool,
    pub loaded: bool,
}

/// Why the engine did not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalError {
    /// No engine in this binary or process for the model (§2.2: without `ml`, a local model answers this).
    NotBuiltIn(String),
    /// The model is bound but its files are not here yet (§2.6).
    NotDownloaded(String),
    /// The input: audio that does not decode, a mode the model does not have, no labels.
    Invalid(String),
    /// The engine failed.
    Failed(String),
    /// The call's deadline passed ([`Call`]).
    Timeout(String),
    /// The caller canceled the call ([`Call`]).
    Canceled(String),
}

impl LocalError {
    /// `notBuiltIn`, `notDownloaded`, `invalid` or `failed`.
    pub fn code(&self) -> &'static str {
        match self {
            LocalError::NotBuiltIn(_) => "notBuiltIn",
            LocalError::NotDownloaded(_) => "notDownloaded",
            LocalError::Invalid(_) => "invalid",
            LocalError::Failed(_) => "failed",
            LocalError::Timeout(_) => "timeout",
            LocalError::Canceled(_) => "canceled",
        }
    }

    pub fn message(&self) -> &str {
        match self {
            LocalError::NotBuiltIn(message)
            | LocalError::NotDownloaded(message)
            | LocalError::Invalid(message)
            | LocalError::Failed(message)
            | LocalError::Timeout(message)
            | LocalError::Canceled(message) => message,
        }
    }

    /// As a provider error: the input's and the configuration's are refusals (not retried, no breaker), the engine's a
    /// server error; the code is [`Self::code`].
    pub fn to_provider(&self) -> crate::provider::ProviderError {
        use crate::provider::{ErrorClass, ProviderError};
        let class = match self {
            LocalError::Failed(_) => ErrorClass::Server,
            LocalError::Timeout(_) | LocalError::Canceled(_) => ErrorClass::Timeout,
            _ => ErrorClass::BadRequest,
        };
        let mut error = ProviderError::new(class, self.message());
        error.code = Some(self.code().to_string());
        error
    }
}

impl std::fmt::Display for LocalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message(), self.code())
    }
}

/// The built-in engine: the mode contract of a model script (plans/archive/Machine-Learning.md §2.1.3) as Rust calls. `model` is
/// the model on the local endpoint: its `name` is the installed model's id, its `api_config` the model's settings (a text
/// to speech model's voice, an embedder's dimensions). A model without a mode answers [`LocalError::Invalid`]. Every
/// call but `status` has its [`Call`], whose bounds the engine checks between its steps.
pub trait LocalEngine: Send + Sync {
    /// Whether `model` is known, downloaded and loaded.
    fn status(&self, model: &ModelConf) -> ModelStatus;

    /// What names the installed files of `model`, so audio made by it is made again when they change (its catalog
    /// revision, or a hand model's hash); `None` when the engine cannot tell.
    fn revision(&self, _model: &ModelConf) -> Option<String> {
        None
    }

    /// Whether `model` is in memory and takes a call at once: not while it still loads.
    fn in_memory(&self, _model: &ModelConf) -> bool {
        true
    }

    /// Loads `model` where it is not [`Self::in_memory`], by the rules of room a call of it has, or waits for the load
    /// that runs: there is one for all who ask, and a call that comes meanwhile waits for it too.
    ///
    /// # Errors
    ///
    /// As [`LocalError`] says; past `call`'s bound the load goes on for the next.
    fn load(&self, _model: &ModelConf, _call: &Call<'_>) -> Result<(), LocalError> {
        Ok(())
    }

    /// Whether `model` fits beside what is loaded, with nothing unloaded for it, as far as the engine can tell.
    fn fits_beside(&self, _model: &ModelConf) -> bool {
        true
    }

    /// One vector per text, in order.
    ///
    /// # Errors
    ///
    /// As [`LocalError`] says.
    fn embed(
        &self,
        model: &ModelConf,
        texts: &[String],
        kind: EmbedKind,
        call: &Call<'_>,
    ) -> Result<Vec<Vec<f32>>, LocalError>;

    /// The label of `text` among `labels` (else among the values `schema` allows), with a score for each.
    /// `instruction` is the question asked of the text, when the caller has one (a reranker scores each label against
    /// it).
    ///
    /// # Errors
    ///
    /// As [`LocalError`] says.
    fn classify(
        &self,
        model: &ModelConf,
        text: &str,
        labels: &[String],
        instruction: Option<&str>,
        schema: Option<&Json>,
        call: &Call<'_>,
    ) -> Result<Classified, LocalError>;

    /// The transcript of 16 kHz mono audio.
    ///
    /// # Errors
    ///
    /// As [`LocalError`] says.
    fn transcribe(
        &self,
        model: &ModelConf,
        pcm16k: &[f32],
        options: &TranscribeOptions,
        call: &Call<'_>,
    ) -> Result<Transcript, LocalError>;

    /// A transcription fed as the audio comes.
    ///
    /// # Errors
    ///
    /// As [`LocalError`] says.
    fn open_transcribe(
        &self,
        model: &ModelConf,
        options: &TranscribeOptions,
        call: &Call<'_>,
    ) -> Result<Box<dyn TranscribeStream>, LocalError>;

    /// A live conversation, with a model that holds them ([`LocalEngine::live`]).
    ///
    /// # Errors
    ///
    /// As [`LocalError`] says.
    fn open_live(
        &self,
        model: &ModelConf,
        options: &LiveOptions,
        call: &Call<'_>,
    ) -> Result<Box<dyn LiveSession>, LocalError>;

    /// The voices of a text to speech model.
    ///
    /// # Errors
    ///
    /// As [`LocalError`] says.
    fn voices(&self, model: &ModelConf, call: &Call<'_>) -> Result<Vec<Voice>, LocalError>;

    /// `text` spoken: `on_frame` gets each chunk of 24 kHz mono audio (about 80 ms) with the timings the model has, and
    /// returns false to stop (barge-in), which ends the call with `Ok`. Past `call`'s deadline it ends with
    /// [`LocalError::Timeout`].
    ///
    /// # Errors
    ///
    /// As [`LocalError`] says.
    fn speak(
        &self,
        model: &ModelConf,
        text: &str,
        options: &SpeakOptions,
        on_frame: &mut dyn FnMut(&[f32], &[Timing]) -> bool,
        call: &Call<'_>,
    ) -> Result<(), LocalError>;

    /// A chat model's reply to `request`: `on_text` gets each new piece of text as it is made and returns false to
    /// stop, which ends the call with `Ok` (finish `stop`).
    ///
    /// # Errors
    ///
    /// As [`LocalError`] says; [`LocalError::Invalid`] from an engine with no chat.
    fn chat(
        &self,
        model: &ModelConf,
        _request: &ChatRequest,
        _on_text: &mut dyn FnMut(&str) -> bool,
        _call: &Call<'_>,
    ) -> Result<ChatReply, LocalError> {
        Err(LocalError::Invalid(format!(
            "model {} cannot chat on this engine",
            model.id
        )))
    }

    /// How many images `model` edits together ([`ImageOptions::images`]): 0 when it only makes new ones.
    fn edits_at_once(&self, _model: &ModelConf) -> usize {
        0
    }

    /// An image of `prompt`: `on_step` gets the steps done and their number, and returns false to stop, which ends the call
    /// with `None`. A GPU makes one in seconds and a CPU in many minutes, so the call has its own time
    /// ([`moqui_ml_proto::IMAGE_TIMEOUT`]) within `call`'s deadline.
    ///
    /// # Errors
    ///
    /// As [`LocalError`] says; [`LocalError::Invalid`] from an engine with no images.
    fn generate_image(
        &self,
        model: &ModelConf,
        _prompt: &str,
        _options: &ImageOptions,
        _on_step: &mut dyn FnMut(u32, u32) -> bool,
        _call: &Call<'_>,
    ) -> Result<Option<MadeImage>, LocalError> {
        Err(LocalError::Invalid(format!(
            "model {} makes no images on this engine",
            model.id
        )))
    }

    /// The largest video `model` makes; `None` when it makes none here.
    fn video_limits(&self, _model: &ModelConf) -> Option<VideoLimits> {
        None
    }

    /// A video of `prompt`, silent: `on_part` gets each step and then the frames, and returns false to stop, which ends the
    /// call with `None`. Its time is as an image's ([`LocalEngine::generate_image`]).
    ///
    /// # Errors
    ///
    /// As [`LocalError`] says; [`LocalError::Invalid`] from an engine with no videos.
    fn generate_video(
        &self,
        model: &ModelConf,
        _prompt: &str,
        _options: &VideoOptions,
        _on_part: &mut dyn FnMut(VideoPart) -> bool,
        _call: &Call<'_>,
    ) -> Result<Option<MadeVideo>, LocalError> {
        Err(LocalError::Invalid(format!(
            "model {} makes no videos on this engine",
            model.id
        )))
    }

    /// How chat model `model` writes tool calls here (`hermes`: `<tool_call>` tags; `llama3`: a JSON reply), as its
    /// script's `info(model).tool_format` says, known before its reply streams; `None` when the engine cannot tell.
    /// May load the model (on the session `request`'s affinity would take).
    fn tool_format(&self, _model: &ModelConf, _request: &ChatRequest, _call: &Call<'_>) -> Option<String> {
        None
    }

    /// Why chat model `model` sees no images here now, `None` when it does: whether its vision tower is here and on, and
    /// the engine takes images. Does not load the model. No answer stands for an engine that gives none: one that only
    /// passes calls on would keep every model from seeing.
    fn blind(&self, model: &ModelConf) -> Option<String>;

    /// Whether chat model `model` takes sound in its messages here. Does not load the model.
    fn hears(&self, _model: &ModelConf) -> bool {
        false
    }

    /// What a live conversation with `model` has, `None` when it holds none or the engine does not know it. Does not load it.
    fn live(&self, _model: &ModelConf) -> Option<LiveTraits> {
        None
    }

    /// The mode of `model` here (`embed`, `classify`, `stt`, `tts`, `vad`, `chat`, `image`, `video`), when the engine knows it.
    fn mode(&self, _model: &ModelConf) -> Option<String> {
        None
    }

    /// The context a chat model runs with here (its settings' `contextLength`, else its file's context length), as an
    /// endpoint server reports its own; `None` when the engine cannot tell. May load the model.
    fn context(&self, _model: &ModelConf, _call: &Call<'_>) -> Option<u64> {
        None
    }

    /// The context of chat model `model` when the engine already knows it (a call told it), without loading the model.
    fn known_context(&self, _model: &ModelConf) -> Option<u64> {
        None
    }

    /// The model `name` resolved to when a session of it last opened: a family's variant (plans/archive/ML-Helper.md
    /// §2.2, H-6); `None` for a model's own id or a name no session has opened.
    fn resolved(&self, _name: &str) -> Option<String> {
        None
    }
}

static ENGINE: OnceLock<Box<dyn LocalEngine>> = OnceLock::new();

/// Register the process's engine; the first one stays, and a later one comes back as the error.
///
/// # Errors
///
/// The engine given, when one is registered already.
pub fn set_engine(engine: Box<dyn LocalEngine>) -> Result<(), Box<dyn LocalEngine>> {
    ENGINE.set(engine)
}

/// The registered engine, if any.
pub fn engine() -> Option<&'static dyn LocalEngine> {
    ENGINE.get().map(|engine| &**engine)
}

/// The revision of `model`'s files on its engine ([`LocalEngine::revision`]); empty when there is no engine or it cannot
/// tell.
pub fn revision(model: &ModelConf) -> String {
    engine_for(model)
        .ok()
        .and_then(|engine| engine.revision(model))
        .unwrap_or_default()
}

/// Why `target`, a model on the built-in engine, sees no images now ([`LocalEngine::blind`]); `None` when it does.
pub fn blind(target: &Target) -> Option<String> {
    match engine_for(&target.model) {
        Ok(engine) => engine.blind(&target.model),
        Err(error) => Some(error.message().to_string()),
    }
}

/// Whether `target`, a model on the built-in engine, takes sound in its messages ([`LocalEngine::hears`]).
pub fn hears(target: &Target) -> bool {
    engine_for(&target.model).is_ok_and(|engine| engine.hears(&target.model))
}

/// Whether `name` (a model's provider name) is the fake engine's: `fake`, or `fake:` and anything.
pub fn is_fake(name: &str) -> bool {
    name == "fake" || name.starts_with("fake:")
}

/// Whether `name` is a model id the engine takes: 1 to 200 of `A-Z a-z 0-9 . _ : -`, with no `..`, so a row's
/// `providerModel` can never name a path.
pub fn valid_name(name: &str) -> bool {
    (1..=200).contains(&name.len())
        && !name.contains("..")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-'))
}

/// Whether `target` is a model on the built-in engine (an endpoint of protocol `local`).
pub fn is_local(target: &Target) -> bool {
    target.endpoint.protocol == ProtocolId::Local
}

/// The engine that answers `model`: the fake for a fake name, else the registered engine.
///
/// # Errors
///
/// [`LocalError::Invalid`] for a name that is not an id ([`valid_name`]); [`LocalError::NotBuiltIn`] when no engine is
/// registered (always without the `ml` feature).
pub fn engine_for(model: &ModelConf) -> Result<&'static dyn LocalEngine, LocalError> {
    if !valid_name(&model.name) {
        return Err(LocalError::Invalid(format!(
            "model {} names {:?}, which is not a model id (letters, digits, '.', '_', ':' and '-', no '..')",
            model.id, model.name
        )));
    }
    if is_fake(&model.name) {
        return Ok(&fake::FakeEngine);
    }
    engine().ok_or_else(|| {
        LocalError::NotBuiltIn(if cfg!(feature = "ml") {
            format!(
                "model {} is on the built-in engine, which is not running in this process",
                model.id
            )
        } else {
            format!(
                "model {} is on the built-in engine, which this binary does not have (the ml feature)",
                model.id
            )
        })
    })
}

/// `bytes` (a WAV or an Ogg Opus file) as 16 kHz mono samples in -1..1, at most `max_seconds` (and
/// [`MAX_AUDIO_SECONDS`]): Ogg Opus decoded at 16 kHz directly, with no 48 kHz copy.
///
/// # Errors
///
/// [`LocalError::Invalid`] for audio that is neither, or does not decode.
pub fn pcm16k(bytes: &[u8], max_seconds: u32) -> Result<Vec<f32>, LocalError> {
    let seconds = usize::try_from(max_seconds.min(MAX_AUDIO_SECONDS)).unwrap_or(0);
    moqui_audio::decode::decode_f32(bytes, STT_RATE, seconds)
        .map_err(|problem| LocalError::Invalid(format!("the built-in engine reads WAV or Ogg Opus audio: {problem}")))
}

/// The engine calls the facade makes at once, process-wide: half the available parallelism, at least one.
pub fn max_concurrent() -> usize {
    static MAX: OnceLock<usize> = OnceLock::new();
    *MAX.get_or_init(|| {
        std::thread::available_parallelism()
            .map_or(1, std::num::NonZeroUsize::get)
            .div_ceil(2)
            .max(1)
    })
}

static RUNNING: Mutex<usize> = Mutex::new(0);
static FREED: Condvar = Condvar::new();

/// The longest wait between two checks of a waiting call's cancel token.
const CANCEL_POLL: Duration = Duration::from_millis(50);

/// One of the [`max_concurrent`] places, held until it is dropped ([`permit`]).
#[must_use = "the place is let go when the permit is dropped"]
pub struct Permit(());

impl Drop for Permit {
    fn drop(&mut self) {
        *lock(&RUNNING) -= 1;
        FREED.notify_one();
    }
}

/// Waits, within `call`'s bounds, for one of the [`max_concurrent`] places, and holds it until the permit is dropped:
/// for work that spans several engine calls (a live transcription's stream, held for its turn).
///
/// # Errors
///
/// [`LocalError::Timeout`] or [`LocalError::Canceled`] when the call's bound comes first.
pub fn permit(call: &Call<'_>) -> Result<Permit, LocalError> {
    let mut running = lock(&RUNNING);
    while *running >= max_concurrent() {
        call.check()?;
        let wait = call.deadline.map_or(CANCEL_POLL, |deadline| {
            deadline.saturating_duration_since(Instant::now()).min(CANCEL_POLL)
        });
        running = wait_timeout(&FREED, running, wait).0;
    }
    *running += 1;
    Ok(Permit(()))
}

/// The calls that wait at once for one image model: more are refused.
const MOST_WAITING_IMAGES: usize = 16;
/// The calls of each image model: the first runs, and the others wait in the order they came.
static IMAGE_LINES: Mutex<BTreeMap<String, VecDeque<u64>>> = Mutex::new(BTreeMap::new());
static IMAGE_DONE: Condvar = Condvar::new();

/// A call's place in the line of an image model.
struct InLine<'a> {
    model: &'a str,
    id: u64,
}

impl Drop for InLine<'_> {
    fn drop(&mut self) {
        let mut lines = lock(&IMAGE_LINES);
        if let Some(line) = lines.get_mut(self.model) {
            line.retain(|id| *id != self.id);
            if line.is_empty() {
                lines.remove(self.model);
            }
        }
        drop(lines);
        IMAGE_DONE.notify_all();
    }
}

/// Run `work`, a call of image or video model `model`, in turn: the engine makes one of a model at a time, and callers get
/// theirs in the order they came. Not one of the [`max_concurrent`] places, which the other built-in calls need while
/// an image is made: it computes on a GPU, for seconds to minutes.
///
/// # Errors
///
/// [`LocalError::Failed`] with too many waiting, [`LocalError::Timeout`] or [`LocalError::Canceled`] when the call's
/// bound comes first, else `work`'s error.
pub fn in_line<T>(model: &str, call: &Call<'_>, work: impl FnOnce() -> Result<T, LocalError>) -> Result<T, LocalError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut lines = lock(&IMAGE_LINES);
    let line = lines.entry(model.to_string()).or_default();
    if line.len() > MOST_WAITING_IMAGES {
        return Err(LocalError::Failed(format!(
            "{MOST_WAITING_IMAGES} calls wait for model {model} already: try again later"
        )));
    }
    line.push_back(id);
    let first = |lines: &BTreeMap<String, VecDeque<u64>>| lines.get(model).and_then(VecDeque::front) == Some(&id);
    let mut bound = Ok(());
    while !first(&lines) {
        bound = call.check();
        if bound.is_err() {
            break;
        }
        let wait = call.deadline.map_or(CANCEL_POLL, |deadline| {
            deadline.saturating_duration_since(Instant::now()).min(CANCEL_POLL)
        });
        lines = wait_timeout(&IMAGE_DONE, lines, wait).0;
    }
    // its drop takes the lock
    drop(lines);
    let _place = InLine { model, id };
    bound?;
    call.check()?;
    work()
}

/// Run `work` (a decode and an engine call) when one of the [`max_concurrent`] places is free, waiting within `call`'s
/// bounds.
///
/// # Errors
///
/// [`LocalError::Timeout`] or [`LocalError::Canceled`] when the call's bound comes first, else `work`'s error.
pub fn with_permit<T>(call: &Call<'_>, work: impl FnOnce() -> Result<T, LocalError>) -> Result<T, LocalError> {
    let _permit = permit(call)?;
    call.check()?;
    work()
}
