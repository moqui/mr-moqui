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

//! `org.moqui.call.SpeechServices` (plans/archive/Comms-Framework.md §6.4, §10.1; plans/archive/Machine-Learning.md §2.6): speech
//! to text for server code, through [`crate::llm_hooks::transcribe`] (the model bound to the `transcribe` feature, or
//! `transcribe-live` for captions, on an OpenAI-compatible endpoint or the built-in engine), and text to speech through
//! [`crate::llm_hooks::speak`] (the model bound to `speak`).
//! Call captions, voicemail (V2) and recordings (W5) use the first; `speak#Text` ([`speak_text`]), the screens'
//! streaming transition (`stream#Speech`) and the phone's prompts from text ([`text_prompt`], cached under
//! [`PROMPT_DIR`]) the second. The services are internal (`allow-remote="false"`): the audio location they read is the
//! caller's to check. A call that does not work is an answer, not a failed service: `reasonCode` (the
//! [`crate::llm_hooks::SpeechError`] code) and `errorText`, so a job keeps its audio and records the state.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;
use crate::llm_hooks::{SpeakRequest, SpeechError, SpeechFormat, SpeechRequest, Spoken};

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, transcribe_audio)?;
    rust_service!(map, get_speech_provider)?;
    rust_service!(map, speak_text_service)?;
    rust_service!(map, stream_speech)?;
    rust_service!(map, get_text_prompt)?;
    Ok(())
}

fn factory() -> Result<Arc<ExecutionContextFactory>, LibError> {
    ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| LibError::new("speech to text needs an execution context"))
}

fn text(parameters: &BTreeMap<String, Value>, name: &str) -> Option<String> {
    parameters
        .get(name)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
}

fn refused(error: &SpeechError) -> BTreeMap<String, Value> {
    BTreeMap::from([
        ("reasonCode".to_string(), Value::string(error.code)),
        ("errorText".to_string(), Value::string(&error.message)),
    ])
}

/// `calls/transcript@max-file-mb` when it is empty or not a number: the most of a whole recording read at once.
const DEFAULT_TURNS_MAX_MB: u64 = 256;

/// The most bytes a whole recording (`turns`) may have: `calls/transcript@max-file-mb`, at least 1 MiB.
fn turns_max_bytes() -> u64 {
    crate::context::conf_env::setting("calls/transcript@max-file-mb")
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|mb| *mb > 0)
        .unwrap_or(DEFAULT_TURNS_MAX_MB)
        .saturating_mul(1024 * 1024)
}

/// `transcribe#Audio`: the audio at `audioLocation`, or in `audio` (bytes, or base64 text), as `text`.
fn transcribe_audio(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    use base64::Engine;
    let factory = factory()?;
    let turns = parameters
        .get("turns")
        .is_some_and(|value| to_plain_string(value) == "true");
    // a whole recording is read into memory and decoded there: its size is checked first, by its stat
    if let (true, Some(location)) = (turns, text(parameters, "audioLocation")) {
        let max = turns_max_bytes();
        if let Some(stat) = factory.resource().stat(&location)? {
            if stat.size > max {
                return Ok(refused(&SpeechError::new(
                    "tooLarge",
                    format!(
                        "the audio is {} MB, over calls/transcript@max-file-mb ({} MB)",
                        stat.size / (1024 * 1024),
                        max / (1024 * 1024)
                    ),
                )));
            }
        }
    }
    let audio: Vec<u8> = match (text(parameters, "audioLocation"), parameters.get("audio")) {
        (Some(location), _) => match factory.resource().location_bytes(&location)? {
            Some(bytes) => bytes,
            None => return Ok(refused(&SpeechError::new("invalid", format!("no audio at {location}")))),
        },
        (None, Some(Value::Bytes(bytes))) => bytes.clone(),
        (None, Some(value)) if !is_empty(value) => {
            match base64::engine::general_purpose::STANDARD.decode(to_plain_string(value).trim()) {
                Ok(bytes) => bytes,
                Err(_) => return Ok(refused(&SpeechError::new("invalid", "audio is not base64"))),
            }
        }
        _ => {
            return Ok(refused(&SpeechError::new(
                "invalid",
                "audioLocation or audio is required",
            )))
        }
    };
    let media_type = text(parameters, "mediaType").unwrap_or_default();
    let language = text(parameters, "language");
    let prompt = text(parameters, "prompt");
    let user_id = text(parameters, "userId").or_else(|| crate::user::session::current_user_id().ok().flatten());
    let purpose = text(parameters, "purpose").unwrap_or_else(|| "transcribe#Audio".to_string());
    let feature = text(parameters, "feature").unwrap_or_default();
    let timeout = parameters
        .get("timeoutSeconds")
        .map(to_plain_string)
        .and_then(|seconds| seconds.trim().parse::<u64>().ok())
        .filter(|seconds| *seconds > 0)
        .map(|seconds| std::time::Duration::from_secs(seconds.min(600)));
    let max_seconds = parameters
        .get("maxSeconds")
        .map(to_plain_string)
        .and_then(|seconds| seconds.trim().parse::<u32>().ok())
        .filter(|seconds| *seconds > 0);
    // a whole recording's progress: progressService told {progressId, fraction}, which stops it by answering cancel
    let progress_service = text(parameters, "progressService");
    let progress_id = text(parameters, "progressId").unwrap_or_default();
    let tell = |fraction: f64| {
        progress_service
            .as_deref()
            .is_none_or(|service| tell_progress(service, &progress_id, fraction))
    };
    let request = SpeechRequest {
        audio: &audio,
        media_type: &media_type,
        language: language.as_deref(),
        prompt: prompt.as_deref(),
        user_id: user_id.as_deref(),
        purpose: &purpose,
        feature: &feature,
        timeout,
        max_seconds,
        progress: (turns && progress_service.is_some()).then_some(crate::llm_hooks::SpeechProgress(&tell)),
    };
    // a whole recording, stretch by stretch with the time of each (plans/archive/Machine-Learning.md §2.9)
    if turns {
        return Ok(match crate::llm_hooks::transcribe_turns(&factory, &request) {
            Ok(made) => {
                let turns: Vec<Value> = made
                    .turns
                    .iter()
                    .map(|turn| {
                        let mut map = moqui_lib::object::ValueMap::default();
                        map.insert(
                            "startMs".to_string(),
                            Value::I64(i64::try_from(turn.start_ms).unwrap_or(i64::MAX)),
                        );
                        map.insert(
                            "endMs".to_string(),
                            Value::I64(i64::try_from(turn.end_ms).unwrap_or(i64::MAX)),
                        );
                        map.insert("text".to_string(), Value::string(&turn.text));
                        Value::Map(map)
                    })
                    .collect();
                let text = made
                    .turns
                    .iter()
                    .map(|turn| turn.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                BTreeMap::from([
                    ("text".to_string(), Value::string(text)),
                    ("turnList".to_string(), Value::List(turns)),
                    (
                        "failedCount".to_string(),
                        Value::I64(i64::try_from(made.failed).unwrap_or(i64::MAX)),
                    ),
                    (
                        "durationMs".to_string(),
                        Value::I64(i64::try_from(made.duration_ms).unwrap_or(i64::MAX)),
                    ),
                ])
            }
            Err(error) => refused(&error),
        });
    }
    Ok(match crate::llm_hooks::transcribe(&factory, &request) {
        Ok(text) => BTreeMap::from([("text".to_string(), Value::string(text))]),
        Err(error) => refused(&error),
    })
}

/// A whole recording's progress told to `service` (transcribe#Audio's `progressService`, an internal one) as
/// `{progressId, fraction}`: false when it answers `cancel` true. One that fails is logged, and the transcription goes on.
fn tell_progress(service: &str, progress_id: &str, fraction: f64) -> bool {
    let parameters = BTreeMap::from([
        ("progressId".to_string(), Value::string(progress_id)),
        ("fraction".to_string(), Value::F64(fraction.clamp(0.0, 1.0))),
    ]);
    let options = crate::service::call::CallOptions {
        disable_authz: true,
        ignore_previous_error: true,
        ..crate::service::call::CallOptions::default()
    };
    match crate::service::call::sync_with_owned(service, parameters, &options) {
        Ok(answer) => !matches!(answer.get("cancel"), Some(Value::Bool(true))),
        Err(error) => {
            tracing::warn!("{service} was not told the progress of {progress_id}: {error}");
            true
        }
    }
}

/// `get#SpeechProvider`: whether speech to text works now for `feature` (`transcribe` by default; captions ask about
/// `transcribe-live`; `speak` is text to speech), and what a consent notice names (`providerLabel`, and `local` when
/// the endpoint is on this deployment's own network).
fn get_speech_provider(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = factory()?;
    let feature = text(parameters, "feature").unwrap_or_default();
    Ok(match crate::llm_hooks::speech_provider(&factory, &feature) {
        Ok(provider) => BTreeMap::from([
            ("available".to_string(), Value::Bool(true)),
            ("providerLabel".to_string(), Value::string(provider.label)),
            ("local".to_string(), Value::Bool(provider.local)),
        ]),
        Err(error) => {
            let mut out = refused(&error);
            out.insert("available".to_string(), Value::Bool(false));
            out
        }
    })
}

// ---------------------------------------------------------------------------------------------------------------------
// Text to speech

/// The longest a call to speak may take: a caller's `timeoutSeconds` is held to it.
pub const MAX_SPEAK_SECONDS: u64 = 600;
/// How long a stream waits for the model's next audio before it ends abnormally.
const STREAM_WAIT: Duration = Duration::from_secs(MAX_SPEAK_SECONDS);
/// The chunks of a stream held between the model and a slow client.
const STREAM_CHUNKS: usize = 32;
/// How long a stream waits for a client that takes nothing before it stops the model.
const STREAM_STALL: Duration = Duration::from_secs(30);
/// The streams of spoken audio at once, process-wide; more answer 503.
const MAX_STREAMS: usize = 4;

/// Spoken audio, whole ([`speak_text`]).
#[derive(Debug, Clone)]
pub struct SpokenAudio {
    pub audio: Vec<u8>,
    pub spoken: Spoken,
}

/// `request` spoken whole ([`crate::llm_hooks::speak`] with `streaming` off): the encoded audio and what made it.
///
/// # Errors
///
/// As [`crate::llm_hooks::speak`].
pub fn speak_text(factory: &ExecutionContextFactory, request: &SpeakRequest<'_>) -> Result<SpokenAudio, SpeechError> {
    let mut audio = Vec::new();
    let request = SpeakRequest {
        streaming: false,
        ..request.clone()
    };
    let spoken = crate::llm_hooks::speak(factory, &request, &mut |bytes| {
        audio.extend_from_slice(bytes);
        true
    })?;
    Ok(SpokenAudio { audio, spoken })
}

/// The parameters `speak#Text` and `stream#Speech` share, as owned text.
struct SpeakParameters {
    text: String,
    voice: Option<String>,
    language: Option<String>,
    speed: Option<f32>,
    format: SpeechFormat,
    rate: Option<u32>,
    user_id: Option<String>,
    purpose: String,
    feature: String,
    timeout: Option<Duration>,
    allow_in_transaction: bool,
}

impl SpeakParameters {
    fn read(parameters: &BTreeMap<String, Value>, purpose: &str) -> Result<SpeakParameters, SpeechError> {
        let format_name = text(parameters, "format").unwrap_or_default();
        let format = SpeechFormat::parse(&format_name).ok_or_else(|| {
            SpeechError::new(
                "invalid",
                format!("{format_name} is not a speech format: ogg-opus, wav or pcm"),
            )
        })?;
        let number = |name: &str| {
            parameters
                .get(name)
                .map(to_plain_string)
                .and_then(|value| value.trim().parse::<f64>().ok())
        };
        let rate = match text(parameters, "rate") {
            None => None,
            Some(given) => Some(
                given
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|rate| rate.fract() == 0.0 && (8_000.0..=48_000.0).contains(rate))
                    .map(|rate| rate as u32)
                    .ok_or_else(|| SpeechError::new("invalid", format!("the rate {given} is not 8000 to 48000")))?,
            ),
        };
        Ok(SpeakParameters {
            text: text(parameters, "text").unwrap_or_default(),
            voice: text(parameters, "voice"),
            language: text(parameters, "language"),
            speed: number("speed").map(|speed| speed as f32),
            format,
            rate,
            user_id: text(parameters, "userId").or_else(|| crate::user::session::current_user_id().ok().flatten()),
            purpose: text(parameters, "purpose").unwrap_or_else(|| purpose.to_string()),
            feature: text(parameters, "feature").unwrap_or_default(),
            timeout: number("timeoutSeconds")
                .filter(|seconds| *seconds > 0.0)
                .map(|seconds| Duration::from_secs((seconds as u64).clamp(1, MAX_SPEAK_SECONDS))),
            allow_in_transaction: matches!(text(parameters, "allowInTransaction").as_deref(), Some("true" | "Y")),
        })
    }

    fn request(&self, streaming: bool) -> SpeakRequest<'_> {
        SpeakRequest {
            text: &self.text,
            voice: self.voice.as_deref(),
            language: self.language.as_deref(),
            speed: self.speed,
            format: self.format,
            rate: self.rate,
            streaming,
            user_id: self.user_id.as_deref(),
            purpose: &self.purpose,
            feature: &self.feature,
            timeout: self.timeout,
            allow_in_transaction: self.allow_in_transaction,
            max_seconds: None,
        }
    }
}

/// `speak#Text`: `text` spoken by the model bound to `speak`, as `audio` (bytes) in `format` (Ogg Opus by default),
/// with `mediaType`, `rate`, `durationMs`, `providerLabel` and `local`; a refusal is `reasonCode` and `errorText`.
fn speak_text_service(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = factory()?;
    let asked = match SpeakParameters::read(parameters, "speak#Text") {
        Ok(asked) => asked,
        Err(error) => return Ok(refused(&error)),
    };
    Ok(match speak_text(&factory, &asked.request(false)) {
        Ok(SpokenAudio { audio, spoken }) => BTreeMap::from([
            ("audio".to_string(), Value::Bytes(audio)),
            ("mediaType".to_string(), Value::string(spoken.media_type)),
            ("rate".to_string(), Value::I64(i64::from(spoken.rate))),
            (
                "durationMs".to_string(),
                Value::I64(i64::try_from(spoken.duration_ms).unwrap_or(i64::MAX)),
            ),
            ("providerLabel".to_string(), Value::string(spoken.provider.label)),
            ("local".to_string(), Value::Bool(spoken.provider.local)),
        ]),
        Err(error) => refused(&error),
    })
}

/// The HTTP status of a refusal to speak.
fn refusal_status(code: &str) -> u16 {
    match code {
        "invalid" => 400,
        "refused" => 403,
        "quota" => 429,
        "notConfigured" | "notBuiltIn" | "busy" => 503,
        "timeout" => 504,
        _ => 502,
    }
}

/// The audio of a stream as the model makes it: the chunks the speaking thread sends, read in order by the host as the
/// client takes them. A failure after the first chunk ends the body abnormally (once what came before it is sent); the
/// end of the channel is its end.
struct SpeechSource {
    state: Mutex<StreamState>,
}

/// A chunk of spoken audio, or why the rest did not come.
type Chunk = Result<Vec<u8>, SpeechError>;

struct StreamState {
    receiver: Receiver<Chunk>,
    /// Audio come and not yet read.
    held: Vec<u8>,
    position: u64,
    /// A failure that came after audio still held: the next read once that is sent.
    failed: Option<SpeechError>,
}

impl SpeechSource {
    fn new(receiver: Receiver<Chunk>, first: Vec<u8>) -> Self {
        SpeechSource {
            state: Mutex::new(StreamState {
                receiver,
                held: first,
                position: 0,
                failed: None,
            }),
        }
    }
}

impl crate::resource::source::ByteSource for SpeechSource {
    fn len(&self) -> u64 {
        crate::web::ResponseStream::UNKNOWN_LENGTH
    }

    fn read_at(&self, offset: u64, max: usize) -> Result<Vec<u8>, LibError> {
        let mut guard = moqui_lib::sync::lock(&self.state);
        let state = &mut *guard;
        if offset != state.position {
            return Err(LibError::new(format!(
                "spoken audio is read in order: asked for {offset}, at {}",
                state.position
            )));
        }
        if state.held.is_empty() {
            if let Some(error) = state.failed.take() {
                return Err(LibError::new(error.to_string()));
            }
            match state.receiver.recv_timeout(STREAM_WAIT) {
                Ok(Ok(bytes)) => state.held = bytes,
                Ok(Err(error)) => return Err(LibError::new(error.to_string())),
                Err(RecvTimeoutError::Disconnected) => return Ok(Vec::new()),
                Err(RecvTimeoutError::Timeout) => return Err(LibError::new("the spoken audio stopped coming")),
            }
        }
        // what else is ready now goes in the same window, without waiting for more
        while state.held.len() < max && state.failed.is_none() {
            match state.receiver.try_recv() {
                Ok(Ok(bytes)) => state.held.extend_from_slice(&bytes),
                Ok(Err(error)) => state.failed = Some(error),
                Err(_) => break,
            }
        }
        let count = state.held.len().min(max.max(1));
        let out: Vec<u8> = state.held.drain(..count).collect();
        state.position += out.len() as u64;
        Ok(out)
    }
}

/// Send `chunk` to the stream's reader, waiting while its channel is full; false when the reader is gone (the client
/// went away) or took nothing for `stall` (a client that stopped reading), which stops the model.
fn send_chunk(sender: &SyncSender<Chunk>, chunk: Chunk, stall: Duration) -> bool {
    let started = std::time::Instant::now();
    let mut chunk = chunk;
    loop {
        match sender.try_send(chunk) {
            Ok(()) => return true,
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => return false,
            Err(std::sync::mpsc::TrySendError::Full(back)) => {
                if started.elapsed() >= stall {
                    tracing::warn!("a speech stream's client took nothing for {stall:?}: the model is stopped");
                    return false;
                }
                chunk = back;
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// The streams running now ([`MAX_STREAMS`]); a stream's place is given back when its thread ends.
static STREAMS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A place among [`MAX_STREAMS`], given back when dropped.
struct StreamPlace;

impl StreamPlace {
    fn take() -> Option<StreamPlace> {
        use std::sync::atomic::Ordering;
        STREAMS
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |running| {
                (running < MAX_STREAMS).then_some(running + 1)
            })
            .ok()
            .map(|_| StreamPlace)
    }
}

impl Drop for StreamPlace {
    fn drop(&mut self) {
        STREAMS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Speak `asked` on a thread of its own, in an execution context of `factory`, sending each chunk of encoded audio to
/// `sender` ([`send_chunk`]) and an error at the end when there is one. The thread holds `place` until it ends.
///
/// # Errors
///
/// Why the thread did not start.
fn speak_into(
    factory: Arc<ExecutionContextFactory>,
    asked: SpeakParameters,
    sender: SyncSender<Chunk>,
    place: StreamPlace,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("moqui-speech-stream".to_string())
        .spawn(move || {
            let _place = place;
            let context = factory.new_context();
            let _entered = context.enter();
            let answered = crate::llm_hooks::speak(&factory, &asked.request(true), &mut |bytes| {
                send_chunk(&sender, Ok(bytes.to_vec()), STREAM_STALL)
            });
            if let Err(error) = answered {
                let _ = send_chunk(&sender, Err(error), STREAM_STALL);
            }
        })
        .map(drop)
}

/// `stream#Speech`: for a screen transition (`default-response type="none"`), `text` spoken as the response, streamed
/// as the model makes it (Ogg Opus by default, or WAV with no length in its header, or PCM): a refusal before the first
/// audio is a JSON error with its status (400 invalid, 403 refused, 429 quota, 503 not configured, 504 timeout, else
/// 502); one after it ends the body abnormally. Out: `reasonCode` and `errorText` of a refusal.
fn stream_speech(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = factory()?;
    if crate::web::current_request().is_none() {
        return Ok(refused(&SpeechError::new(
            "invalid",
            "stream#Speech answers a web request: call it from a screen transition",
        )));
    }
    let answer = |error: SpeechError| {
        crate::web::send_json_error(refusal_status(error.code), &error.message);
        refused(&error)
    };
    let asked = match SpeakParameters::read(parameters, "stream#Speech") {
        Ok(asked) => asked,
        Err(error) => return Ok(answer(error)),
    };
    let (format, rate) = (asked.format, asked.rate);
    let Some(place) = StreamPlace::take() else {
        crate::web::send_json_error(
            503,
            "the server is speaking as many streams as it takes: try again shortly",
        );
        return Ok(refused(&SpeechError::new("busy", "too many speech streams at once")));
    };
    let (sender, receiver) = std::sync::mpsc::sync_channel(STREAM_CHUNKS);
    if let Err(error) = speak_into(Arc::clone(&factory), asked, sender, place) {
        tracing::error!("the speech stream's thread did not start: {error}");
        crate::web::send_json_error(503, "the speech stream could not start");
        return Ok(refused(&SpeechError::new(
            "failed",
            format!("the speech stream could not start: {error}"),
        )));
    }
    // the first chunk, or the refusal that came before any audio
    let wait = STREAM_WAIT + Duration::from_secs(5);
    let first = match receiver.recv_timeout(wait) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(error)) => return Ok(answer(error)),
        Err(RecvTimeoutError::Disconnected) => Vec::new(),
        Err(RecvTimeoutError::Timeout) => return Ok(answer(SpeechError::new("timeout", "no audio came in time"))),
    };
    let media_type = format.media_type(match format {
        SpeechFormat::OggOpus => 48_000,
        _ => rate.unwrap_or(24_000),
    });
    let source = SpeechSource::new(receiver, first);
    crate::web::send_stream(
        200,
        vec![
            ("Content-Type".to_string(), media_type),
            ("Cache-Control".to_string(), "no-store".to_string()),
            ("X-Content-Type-Options".to_string(), "nosniff".to_string()),
        ],
        crate::web::ResponseStream {
            source: Arc::new(source),
            offset: 0,
            length: crate::web::ResponseStream::UNKNOWN_LENGTH,
        },
    );
    Ok(BTreeMap::new())
}

// ---------------------------------------------------------------------------------------------------------------------
// Prompts from text

/// The directory of the prompts spoken from text, under the runtime: one 48 kHz WAV per text, voice, language and
/// model version ([`text_prompt`]).
pub const PROMPT_DIR: &str = "tmp/speech-prompts";
/// The rate of a prompt: the phone engine's.
pub const PROMPT_RATE: u32 = 48_000;
/// How long a prompt no call played is kept.
const PROMPT_KEPT: Duration = Duration::from_secs(30 * 24 * 3600);
/// How long a prompt that could not be spoken is not tried again by a live call.
pub const PROMPT_FAILURE_KEPT: Duration = Duration::from_secs(3 * 60);
/// A partial file older than this is a writer that died: removed by the sweep.
const PART_KEPT: Duration = Duration::from_secs(3600);
/// The longest a prompt is when the caller names no bound, in seconds.
const PROMPT_MAX_SECONDS: u32 = 120;

/// A prompt spoken from text ([`text_prompt`]).
#[derive(Debug, Clone)]
pub struct TextPrompt {
    /// A 48 kHz mono 16-bit WAV.
    pub wav: Vec<u8>,
    /// `runtime://tmp/speech-prompts/<key>.wav`.
    pub location: String,
    /// Whether it was spoken now (else it came from the cache).
    pub made: bool,
}

/// What [`text_prompt`] speaks, and how.
#[derive(Debug, Clone, Default)]
pub struct PromptRequest<'a> {
    pub text: &'a str,
    /// Empty is `calls@prompt-voice`, else the model's default.
    pub voice: Option<&'a str>,
    pub language: Option<&'a str>,
    /// Whom the speaking counts against (quota, external-user refusal, the `LlmCall`): the box owner for a greeting,
    /// the admin who saved a text for the background fill; `None` for the framework's own (a menu's prompt in a call).
    pub user_id: Option<&'a str>,
    pub purpose: &'a str,
    /// The longest the speaking may take; `None` is 120 seconds.
    pub timeout: Option<Duration>,
    /// The longest the prompt is, in seconds: the model stops there; `None` is 120.
    pub max_seconds: Option<u32>,
    /// A background fill (a text just saved): wait for another caller speaking the same prompt, and speak even after a
    /// recent failure. A live call does not wait: it is answered `busy` or the remembered failure at once, and plays
    /// its fallback.
    pub wait: bool,
}

/// The file name of a prompt: the first 32 hex digits of the SHA-256 of its text, voice, language and model version.
#[must_use]
pub fn prompt_key(text: &str, voice: &str, language: &str, version: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for part in [text, voice, language, version] {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    hasher
        .finalize()
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The lock of one prompt's file, so two calls that want it at once speak it once.
fn prompt_lock(key: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut locks = moqui_lib::sync::lock(LOCKS.get_or_init(|| Mutex::new(HashMap::new())));
    locks.retain(|_, lock| Arc::strong_count(lock) > 1);
    Arc::clone(locks.entry(key.to_string()).or_default())
}

/// The prompts that could not be spoken lately, by key, with why and when.
fn prompt_failures() -> &'static Mutex<HashMap<String, (std::time::Instant, String)>> {
    static FAILED: OnceLock<Mutex<HashMap<String, (std::time::Instant, String)>>> = OnceLock::new();
    FAILED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The cache's byte limit: `calls@prompt-cache-mb` (256 by default; 0 keeps no limit).
fn prompt_cache_bytes() -> Option<u64> {
    let megabytes = crate::context::conf_env::setting("calls@prompt-cache-mb")
        .trim()
        .parse::<u64>()
        .unwrap_or(256);
    (megabytes > 0).then(|| megabytes.saturating_mul(1024 * 1024))
}

/// A partial file's name, its own for each writer (the process and a count), so two writers never share one.
fn part_name(key: &str) -> String {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{key}.{}-{count}.part", std::process::id())
}

/// Removes the prompts no call played for [`PROMPT_KEPT`] and partial files older than an hour, then the oldest
/// played prompts while the directory is over `max_bytes`.
fn sweep_prompts(dir: &std::path::Path, max_bytes: Option<u64>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut kept: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        let age = modified.elapsed().unwrap_or_default();
        let path = entry.path();
        let part = path.extension().is_some_and(|extension| extension == "part");
        if (part && age > PART_KEPT) || (!part && age > PROMPT_KEPT) {
            let _ = std::fs::remove_file(&path);
        } else if !part {
            kept.push((modified, meta.len(), path));
        }
    }
    let Some(max_bytes) = max_bytes else { return };
    let mut total: u64 = kept.iter().map(|(_, size, _)| size).sum();
    kept.sort_by_key(|(modified, _, _)| *modified);
    for (_, size, path) in kept {
        if total <= max_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= size;
        }
    }
}

/// `request.text` spoken as a phone prompt (plans/archive/Machine-Learning.md §2.6, "Prompts from text"): a 48 kHz WAV
/// under [`PROMPT_DIR`], kept by its text, voice, language and the `speak` model's version (its endpoint, name,
/// `api-config` and revision, [`crate::llm_hooks::SpeechProvider::version`]), so it is spoken again only when one of
/// them changes. No `voice` is `calls@prompt-voice`, else the model's default. A live call (`wait` false) never waits:
/// a prompt another caller is speaking answers `busy`, one that failed in the last [`PROMPT_FAILURE_KEPT`] answers that
/// failure, and the speaking is bound by the request's timeout and `max_seconds`. The quota, the external-user refusal
/// and the
/// `LlmCall` are `user_id`'s; with a transaction open it is suspended. The directory is held to `calls@prompt-cache-mb`
/// (the oldest played go first), and a prompt no call played for 30 days is removed.
///
/// # Errors
///
/// As [`crate::llm_hooks::speak`] (`notConfigured` when nothing is bound to `speak`), `busy`, and `failed` when the
/// file cannot be written. The caller plays its tones or recording instead.
pub fn text_prompt(factory: &ExecutionContextFactory, request: &PromptRequest<'_>) -> Result<TextPrompt, SpeechError> {
    let text = request.text.trim();
    if text.is_empty() {
        return Err(SpeechError::new("invalid", "there is no text to speak"));
    }
    let deployment_voice = crate::context::conf_env::setting("calls@prompt-voice");
    let voice = request
        .voice
        .map(str::trim)
        .filter(|voice| !voice.is_empty())
        .or_else(|| Some(deployment_voice.trim()).filter(|voice| !voice.is_empty()));
    let language = request.language.map(str::trim).filter(|language| !language.is_empty());
    let provider = crate::llm_hooks::speech_provider(factory, "speak")?;
    let key = prompt_key(
        text,
        voice.unwrap_or_default(),
        language.unwrap_or_default(),
        &provider.version,
    );
    let dir: PathBuf = factory.runtime_dir().join(PROMPT_DIR);
    let path = dir.join(format!("{key}.wav"));
    let location = format!("runtime://{PROMPT_DIR}/{key}.wav");
    let read = |path: &std::path::Path| -> Option<Vec<u8>> {
        let wav = std::fs::read(path).ok()?;
        // played now: kept another PROMPT_KEPT
        if let Ok(file) = std::fs::File::options().append(true).open(path) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
        Some(wav)
    };
    if let Some(wav) = read(&path) {
        return Ok(TextPrompt {
            wav,
            location,
            made: false,
        });
    }
    if !request.wait {
        let failures = moqui_lib::sync::lock(prompt_failures());
        if let Some((at, why)) = failures.get(&key).filter(|(at, _)| at.elapsed() < PROMPT_FAILURE_KEPT) {
            return Err(SpeechError::new(
                "failed",
                format!(
                    "the prompt failed {} s ago and is not tried again yet: {why}",
                    at.elapsed().as_secs()
                ),
            ));
        }
    }
    let lock = prompt_lock(&key);
    let _held = if request.wait {
        moqui_lib::sync::lock(&lock)
    } else {
        match lock.try_lock() {
            Ok(held) => held,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                return Err(SpeechError::new("busy", "the prompt is being spoken for another call"))
            }
        }
    };
    // spoken by the one this waited for
    if let Some(wav) = read(&path) {
        return Ok(TextPrompt {
            wav,
            location,
            made: false,
        });
    }
    let spoken = speak_text(
        factory,
        &SpeakRequest {
            text,
            voice,
            language,
            format: SpeechFormat::Wav,
            rate: Some(PROMPT_RATE),
            user_id: request.user_id,
            purpose: request.purpose,
            timeout: request.timeout,
            max_seconds: Some(request.max_seconds.unwrap_or(PROMPT_MAX_SECONDS)),
            allow_in_transaction: true,
            ..SpeakRequest::default()
        },
    )
    .and_then(|spoken| {
        let partial = dir.join(part_name(&key));
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&partial, &spoken.audio))
            .and_then(|()| std::fs::rename(&partial, &path))
            .map_err(|error| {
                let _ = std::fs::remove_file(&partial);
                SpeechError::new(
                    "failed",
                    format!("the prompt was spoken but not kept at {}: {error}", path.display()),
                )
            })
            .map(|()| spoken)
    });
    let mut failures = moqui_lib::sync::lock(prompt_failures());
    failures.retain(|_, (at, _)| at.elapsed() < PROMPT_FAILURE_KEPT);
    match spoken {
        Ok(spoken) => {
            failures.remove(&key);
            drop(failures);
            sweep_prompts(&dir, prompt_cache_bytes());
            Ok(TextPrompt {
                wav: spoken.audio,
                location,
                made: true,
            })
        }
        Err(error) => {
            // the caller's own refusals (an external user, a spent quota) are not the prompt's: another caller may speak it
            if !matches!(error.code, "refused" | "quota" | "invalid") {
                failures.insert(key, (std::time::Instant::now(), error.message.clone()));
            }
            Err(error)
        }
    }
}

/// `get#TextPrompt`: `text` as a phone prompt ([`text_prompt`]): `promptLocation` (a 48 kHz WAV under the runtime) and
/// `made` (spoken now, not from the cache); a refusal is `reasonCode` and `errorText`. It waits for another caller
/// speaking the same text and speaks after a recent failure (`wait`), as the services' background fill after a text is
/// saved wants.
fn get_text_prompt(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = factory()?;
    let prompt_text = text(parameters, "text").unwrap_or_default();
    let voice = text(parameters, "voice");
    let language = text(parameters, "language");
    let user_id = text(parameters, "userId");
    let purpose = text(parameters, "purpose").unwrap_or_else(|| "get#TextPrompt".to_string());
    let seconds = |name: &str| {
        text(parameters, name)
            .and_then(|value| value.trim().parse::<u64>().ok())
            .filter(|seconds| *seconds > 0)
    };
    let request = PromptRequest {
        text: &prompt_text,
        voice: voice.as_deref(),
        language: language.as_deref(),
        user_id: user_id.as_deref(),
        purpose: &purpose,
        timeout: seconds("timeoutSeconds").map(|seconds| Duration::from_secs(seconds.min(MAX_SPEAK_SECONDS))),
        max_seconds: seconds("maxSeconds").map(|seconds| u32::try_from(seconds.min(600)).unwrap_or(600)),
        wait: true,
    };
    Ok(match text_prompt(&factory, &request) {
        Ok(prompt) => BTreeMap::from([
            ("promptLocation".to_string(), Value::string(prompt.location)),
            ("made".to_string(), Value::Bool(prompt.made)),
        ]),
        Err(error) => refused(&error),
    })
}

#[cfg(test)]
#[path = "speech_tests.rs"]
mod tests;
