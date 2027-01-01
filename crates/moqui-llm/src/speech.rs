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

//! Speech to text (plans/archive/Comms-Framework.md §6.4, §10.1): one audio file to text by the model bound to the `transcribe`
//! feature (or `transcribe-live` for captions, which falls back to `transcribe` when unbound;
//! plans/archive/Machine-Learning.md §2.2), on an OpenAI-compatible endpoint (`POST
//! <endpoint>/v1/audio/transcriptions`, a multipart form) or on the built-in engine (an endpoint of protocol `local`:
//! the audio, WAV or Ogg Opus, decoded to 16 kHz and given to [`crate::local::LocalEngine::transcribe`]). The drawer's
//! dictation ([`crate::assist`]) and the server's jobs (call captions, voicemail, voice notes and recordings) share
//! [`transcribe_with`]; the jobs come through [`moqui_core::llm_hooks::transcribe`] to [`transcribe`], which resolves
//! the binding, checks the user's `api` quota (kept for [`QUOTA_TTL`], since a call's captions ask every few seconds)
//! and keeps each call as an `LlmCall` whose use is estimated (the endpoint reports no tokens). Text to speech
//! ([`crate::speak`]) shares the binding's resolution ([`provider`] takes `speak`) and the quota check. A whole
//! recording ([`transcribe_turns`], a call transcript's, plans/archive/Machine-Learning.md §2.9) is cut into stretches
//! of speech and each goes through [`transcribe`] with its time. [`provider`] also answers for `summarize`, the
//! transcript's summary, whose locality the save dialog tells.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::llm_hooks::{SpeechError, SpeechProvider, SpeechRequest, SpokenTurn, Turns};
use moqui_lib::error::Error;
use moqui_lib::sync::lock;
use serde_json::Value as Json;

use crate::registry::Target;
use crate::run::{self, quietly};
use crate::usage::{CallRecord, CallSource};

/// The feature a transcription model is bound to.
pub const FEATURE: &str = "transcribe";
/// The feature of live speech to text (captions, the call worker); it falls back to [`FEATURE`] when unbound.
pub const LIVE_FEATURE: &str = "transcribe-live";
/// How long a provider may take when the caller sets no limit.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a user's quota answer is kept before it is checked again.
pub const QUOTA_TTL: Duration = Duration::from_secs(30);
/// The longest answer read.
const MAX_ANSWER: u64 = 1_000_000;
/// The feature of a transcript's summary (plans/archive/Machine-Learning.md §2.9): not a speech one, but [`provider`]
/// answers for it, so the save dialog can say where the transcript goes before it is summarized.
pub const SUMMARIZE_FEATURE: &str = "summarize";
/// The rate a recording is transcribed at, stretch by stretch.
const TURN_RATE: u32 = 16_000;
/// The longest stretch sent at once ([`transcribe_turns`]).
const LONGEST_TURN: Duration = Duration::from_secs(30);
/// The longest recording [`transcribe_turns`] takes when the caller does not say.
const DEFAULT_TURNS_SECONDS: u32 = 7_200;
/// The longest a caller may ask for: four hours.
const MAX_TURNS_SECONDS: u32 = 14_400;
/// How often a whole recording's progress is told ([`transcribe_turns`]).
const PROGRESS_EVERY: Duration = Duration::from_secs(2);

/// Whether `language` is a plain language tag (`en`, `pt-BR`); anything else is not sent. The API's rule, which the
/// gateway's transcription route holds to too.
#[must_use]
pub fn plain_language(language: &str) -> bool {
    moqui_ml_api::audio::plain_language(language)
}

/// `request`'s media type, without parameters, when it is audio (or a WebM recording).
fn audio_type(media_type: &str) -> Option<String> {
    let media_type = media_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    (media_type.starts_with("audio/") || media_type == "video/webm").then_some(media_type)
}

/// The speech feature a caller asks for: empty is [`FEATURE`]; only `transcribe` and `transcribe-live` are taken.
///
/// # Errors
///
/// `invalid` for any other name.
pub fn speech_feature(asked: &str) -> Result<&'static str, SpeechError> {
    match asked.trim() {
        "" | FEATURE => Ok(FEATURE),
        LIVE_FEATURE => Ok(LIVE_FEATURE),
        other => Err(SpeechError::new(
            "invalid",
            format!("{other} is not a speech feature: transcribe or transcribe-live"),
        )),
    }
}

/// The feature a request for `asked` goes to, by what is bound: `transcribe-live` falls back to `transcribe` when it is
/// unbound, and `image-edit` to `image`. `None` when neither is.
pub fn bound_feature(asked: &'static str, bound: impl Fn(&str) -> bool) -> Option<&'static str> {
    if bound(asked) {
        Some(asked)
    } else {
        let instead = match asked {
            LIVE_FEATURE => FEATURE,
            crate::imagine::EDIT_FEATURE => crate::imagine::FEATURE,
            _ => return None,
        };
        bound(instead).then_some(instead)
    }
}

/// The name of the model `feature` resolves to (its binding, else the fallback) when it is on the built-in engine, as
/// the call worker's `auto` legs count the agent's chat model; `None` for an endpoint's model, or none.
pub fn local_model_of(factory: &ExecutionContextFactory, feature: &str) -> Option<String> {
    let llm = crate::facade(factory);
    if !llm.enabled() {
        return None;
    }
    let facade = run::facade_of(factory).ok()?;
    let registry = quietly(|| llm.registry(&facade));
    let target = registry.resolve_feature(feature).ok()?;
    crate::local::is_local(&target).then(|| target.model.name.clone())
}

/// The model bound to `feature` (as [`bound_feature`] picks it; `speak` is text to speech's,
/// [`crate::speak::FEATURE`], `image` and `image-edit` those of [`crate::imagine`], and `video` [`crate::video`]'s). Not configured when the facade is off or nothing is bound (a fallback model is a chat
/// model, not a speech one, so it is not used). The call worker (moqui-host `rtc/worker`) resolves its two models here.
///
/// # Errors
///
/// `invalid` for a feature that is not a speech one, `notConfigured` as said.
pub fn target(factory: &ExecutionContextFactory, feature: &str) -> Result<Target, SpeechError> {
    let llm = crate::facade(factory);
    if !llm.enabled() {
        return Err(SpeechError::new("notConfigured", "the llm-facade is disabled"));
    }
    // the summary's model: its binding, else the fallback a summary would use (a chat model)
    if feature.trim() == SUMMARIZE_FEATURE {
        let facade = run::facade_of(factory).map_err(|error| SpeechError::new("notConfigured", error.message()))?;
        return quietly(|| llm.resolve_feature(&facade, SUMMARIZE_FEATURE))
            .map_err(|error| SpeechError::new("notConfigured", error.message()));
    }
    let asked = match feature.trim() {
        crate::speak::FEATURE => crate::speak::FEATURE,
        crate::imagine::FEATURE => crate::imagine::FEATURE,
        crate::imagine::EDIT_FEATURE => crate::imagine::EDIT_FEATURE,
        crate::video::FEATURE => crate::video::FEATURE,
        crate::assist::live::FEATURE => crate::assist::live::FEATURE,
        other => speech_feature(other)?,
    };
    let facade = run::facade_of(factory).map_err(|error| SpeechError::new("notConfigured", error.message()))?;
    let registry = quietly(|| llm.registry(&facade));
    let Some(feature) = bound_feature(asked, |name| registry.bindings.contains_key(name)) else {
        return Err(SpeechError::new(
            "notConfigured",
            format!("no model is bound to the {asked} feature"),
        ));
    };
    quietly(|| llm.resolve_feature(&facade, feature)).map_err(|error| {
        // there may be a model that a private conversation's words do not go to
        let private = run::model::context_run().is_some_and(|run_id| crate::private::run_is_private(&facade, &run_id));
        SpeechError::new(if private { "refused" } else { "notConfigured" }, error.message())
    })
}

/// The provider [`transcribe`] (or, for `speak`, [`crate::speak::speak`]) would use for `feature` (empty is
/// `transcribe`): the endpoint and model, whether the endpoint is marked local, and the model's version
/// ([`provider_of`]).
///
/// # Errors
///
/// `invalid` for a feature that is not a speech one, `notConfigured` as [`transcribe`].
pub fn provider(factory: &ExecutionContextFactory, feature: &str) -> Result<SpeechProvider, SpeechError> {
    Ok(provider_of(&target(factory, feature)?))
}

/// The provider of `target`: what a notice names, whether it is local, and its version: the endpoint (its id and URL),
/// the model's provider name, its `api-config` (a default voice) and, on the built-in engine, the installed model's
/// revision ([`crate::local::revision`]).
pub fn provider_of(target: &Target) -> SpeechProvider {
    let config = target
        .model
        .api_config
        .as_ref()
        .map(ToString::to_string)
        .unwrap_or_default();
    let revision = if crate::local::is_local(target) {
        crate::local::revision(&target.model)
    } else {
        String::new()
    };
    SpeechProvider {
        label: format!("{} ({})", target.endpoint.id, target.model.name),
        local: target.endpoint.local,
        sees: crate::local::is_local(target) && crate::assist::live::traits_of(target).sees,
        version: format!(
            "{}|{}|{}|{config}|{revision}",
            target.endpoint.id, target.endpoint.url, target.model.name
        ),
    }
}

/// One transcription for a server job: the audio checked, the binding resolved, refused to a user the models
/// are refused to (who asks: a staff member may have an outside person's note as text; a caller that knows whose voice it is
/// says so to `transcribe#Audio`, which keeps a guarded account's from the model whoever asks), the user's `api` quota checked,
/// the call made with the caller's timeout and kept as an `LlmCall` (`source` api, `clientId` the request's purpose).
///
/// # Errors
///
/// A [`SpeechError`]: `invalid` audio, `notConfigured`, `notBuiltIn` (a model on the built-in engine with no engine
/// here), `refused` (the user), `quota`, `timeout` or `failed`.
pub fn transcribe(factory: &ExecutionContextFactory, request: &SpeechRequest<'_>) -> Result<String, SpeechError> {
    speech_feature(request.feature)?;
    if request.audio.is_empty() {
        return Err(SpeechError::new("invalid", "there is no audio"));
    }
    let Some(media_type) = audio_type(request.media_type) else {
        return Err(SpeechError::new(
            "invalid",
            format!("{} is not audio", request.media_type),
        ));
    };
    let llm = crate::facade(factory);
    let max = llm.conf().assist.max_audio_bytes;
    if request.audio.len() as u64 > max {
        return Err(SpeechError::new("invalid", format!("the audio is over {max} bytes")));
    }
    let target = target(factory, request.feature)?;
    let facade = run::facade_of(factory).map_err(|error| SpeechError::new("notConfigured", error.message()))?;
    if let Some(user_id) = request.user_id.filter(|id| !id.is_empty()) {
        if moqui_core::user::models_refused(user_id, moqui_core::user::ModelUse::SpeechToText) {
            return Err(SpeechError::new(
                "refused",
                "the audio was not transcribed: the models are not available to this user",
            ));
        }
        if let Some(reason) = quota_exceeded(factory, user_id)? {
            return Err(SpeechError::new(
                "quota",
                format!("the audio was not transcribed: {reason}"),
            ));
        }
    }
    let request = SpeechRequest {
        media_type: &media_type,
        language: request.language.filter(|language| plain_language(language)),
        ..request.clone()
    };
    let timeout = request.timeout.unwrap_or(DEFAULT_TIMEOUT);
    let mut record = CallRecord::new(CallSource::Api, &target);
    record.user_id = request.user_id.map(str::to_string);
    record.client_id = Some(request.purpose.chars().take(60).collect()).filter(|purpose: &String| !purpose.is_empty());
    let started = Instant::now();
    // the built-in engine's refusals keep their code (notBuiltIn, invalid audio); an endpoint's are failures
    let answered = if crate::local::is_local(&target) {
        let opened = crate::local::Opened::default();
        let answered = transcribe_local(&target, &request, &opened).map_err(|error| local_speech_error(&error));
        record.opened(&opened);
        answered
    } else {
        transcribe_with(&target, &request)
            .map_err(|error| SpeechError::new("failed", format!("the audio was not transcribed: {}", error.message())))
    };
    let elapsed = started.elapsed();
    record.duration_ms = i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX);
    // the endpoint reports no tokens: estimated, the audio at about a token a kilobyte and the text at four characters
    record.usage_estimated = true;
    record.usage.input = u64::try_from(request.audio.len() / 1000).unwrap_or(0).max(1);
    let timed_out = answered.is_err() && elapsed + Duration::from_millis(50) >= timeout;
    match &answered {
        Ok(text) => {
            record.http_status = Some(200);
            record.finish = Some("stop".to_string());
            record.usage.output = u64::try_from(text.chars().count() / 4).unwrap_or(0);
        }
        Err(error) => {
            let class = match error.code {
                _ if timed_out => "timeout",
                "failed" => "server",
                _ => "bad_request",
            };
            record.error_class = Some(class.to_string());
            record.error_text = Some(error.message.chars().take(500).collect());
        }
    }
    if let Err(error) =
        quietly(|| crate::usage::record_call(&facade, &llm.conf().content_log, &target.model.prices, &record))
    {
        tracing::error!(
            "the transcription call for {} was not recorded: {error}",
            request.purpose
        );
    }
    answered.map_err(|error| {
        if timed_out && error.code == "failed" {
            SpeechError::new("timeout", error.message)
        } else {
            error
        }
    })
}

/// A whole recording to text, stretch by stretch (moqui-core's `llm_hooks::transcribe_turns`,
/// plans/archive/Machine-Learning.md §2.9): the audio decoded at 16 kHz on its own timeline (a recorder's gaps as
/// silence), cut into stretches of speech by level ([`moqui_audio::stretches`], at most [`LONGEST_TURN`] each), and
/// each stretch sent to [`transcribe`] as a WAV of its own, so its words keep their time and each is an `LlmCall` as a
/// caption is. A stretch the provider fails on is logged and left out (counted in `failed`); a refusal that holds for
/// all (`notConfigured`, `notBuiltIn`, `quota`, `refused`) ends it. The request's `progress` is told the fraction of the audio done before the first
/// stretch and then at most every [`PROGRESS_EVERY`], and ends it when it answers false.
///
/// # Errors
///
/// `invalid` for audio that is not WAV or Ogg Opus or does not decode; the refusal that holds for all; `canceled` when
/// its progress stopped it; and the last error when every stretch failed.
pub fn transcribe_turns(factory: &ExecutionContextFactory, request: &SpeechRequest<'_>) -> Result<Turns, SpeechError> {
    speech_feature(request.feature)?;
    if !(request.audio.starts_with(b"RIFF") || request.audio.starts_with(b"OggS")) {
        return Err(SpeechError::new(
            "invalid",
            "a recording is transcribed from WAV or Ogg Opus only",
        ));
    }
    let seconds = request
        .max_seconds
        .unwrap_or(DEFAULT_TURNS_SECONDS)
        .min(MAX_TURNS_SECONDS);
    let pcm = moqui_audio::decode::decode_timed(request.audio, TURN_RATE, seconds as usize)
        .map_err(|why| SpeechError::new("invalid", format!("the audio does not decode: {why}")))?;
    let mut made = Turns {
        duration_ms: pcm.len() as u64 * 1_000 / u64::from(TURN_RATE),
        ..Turns::default()
    };
    let mut last_error = None;
    let mut told: Option<Instant> = None;
    for stretch in moqui_audio::stretches::speech_stretches(&pcm, TURN_RATE, LONGEST_TURN) {
        if let Some(progress) = request.progress {
            if told.is_none_or(|at| at.elapsed() >= PROGRESS_EVERY) {
                told = Some(Instant::now());
                if !(progress.0)(stretch.start as f64 / pcm.len().max(1) as f64) {
                    return Err(SpeechError::new("canceled", "the transcription was stopped"));
                }
            }
        }
        let wav = moqui_audio::wav::write(&pcm[stretch.start..stretch.end], TURN_RATE);
        let one = SpeechRequest {
            audio: &wav,
            media_type: "audio/wav",
            max_seconds: Some(u32::try_from(LONGEST_TURN.as_secs()).unwrap_or(30) + 1),
            progress: None,
            ..request.clone()
        };
        match transcribe(factory, &one) {
            Ok(text) if text.trim().is_empty() => {}
            Ok(text) => made.turns.push(SpokenTurn {
                start_ms: stretch.start_ms(TURN_RATE),
                end_ms: stretch.end_ms(TURN_RATE),
                text: text.trim().to_string(),
            }),
            Err(error) if matches!(error.code, "notConfigured" | "notBuiltIn" | "quota" | "refused") => {
                return Err(error)
            }
            Err(error) => {
                tracing::warn!(
                    "{}: the speech at {} ms was not transcribed: {error}",
                    request.purpose,
                    stretch.start_ms(TURN_RATE)
                );
                made.failed += 1;
                last_error = Some(error);
            }
        }
    }
    match last_error {
        Some(error) if made.turns.is_empty() => Err(error),
        _ => Ok(made),
    }
}

/// A [`crate::local::LocalError`] as a [`SpeechError`]: `notBuiltIn`, `invalid` and `failed` keep their code; a model
/// whose files are not here is `notConfigured` (plans/archive/Machine-Learning.md §2.6).
pub(crate) fn local_speech_error(error: &crate::local::LocalError) -> SpeechError {
    let code = match error {
        crate::local::LocalError::NotBuiltIn(_) => "notBuiltIn",
        crate::local::LocalError::NotDownloaded(_) => "notConfigured",
        crate::local::LocalError::Invalid(_) => "invalid",
        crate::local::LocalError::Failed(_) | crate::local::LocalError::Canceled(_) => "failed",
        crate::local::LocalError::Timeout(_) => "timeout",
    };
    SpeechError::new(code, format!("the audio was not transcribed: {}", error.message()))
}

/// One transcription on the built-in engine, within the request's timeout and among the engine's places
/// ([`crate::local::with_permit`]): the audio decoded to 16 kHz (WAV or Ogg Opus only, at most the request's
/// `max_seconds`, else [`crate::local::DEFAULT_AUDIO_SECONDS`]) and transcribed in the language asked for.
///
/// # Errors
///
/// [`crate::local::LocalError::Invalid`] for audio of another kind or that does not decode, `Timeout` past the request's
/// timeout, else the engine's.
pub(crate) fn transcribe_local(
    target: &Target,
    request: &SpeechRequest<'_>,
    opened: &crate::local::Opened,
) -> Result<String, crate::local::LocalError> {
    let engine = crate::local::engine_for(&target.model)?;
    let call = crate::local::Call::within(request.timeout.unwrap_or(DEFAULT_TIMEOUT)).noting(opened);
    crate::local::with_permit(&call, || {
        let seconds = request.max_seconds.unwrap_or(crate::local::DEFAULT_AUDIO_SECONDS);
        let pcm = crate::local::pcm16k(request.audio, seconds)?;
        let options = crate::local::TranscribeOptions {
            language: request
                .language
                .filter(|language| plain_language(language))
                .map(str::to_string),
            timestamps: false,
        };
        Ok(engine
            .transcribe(&target.model, &pcm, &options, &call)?
            .text()
            .trim()
            .to_string())
    })
}

/// Each user's last quota answer and when it was checked.
type QuotaAnswers = HashMap<String, (Instant, Option<String>)>;

/// Why `user_id` is over a quota now, as last checked within [`QUOTA_TTL`] (the answer is kept that long, so a caller
/// that asks often, a call's captions or its agent, asks the database at most that often).
///
/// # Errors
///
/// `notConfigured` without an entity facade, `failed` when the quota could not be read.
pub fn quota_exceeded(factory: &ExecutionContextFactory, user_id: &str) -> Result<Option<String>, SpeechError> {
    static CHECKED: OnceLock<Mutex<QuotaAnswers>> = OnceLock::new();
    let checked = CHECKED.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some((at, answer)) = lock(checked).get(user_id) {
        if at.elapsed() < QUOTA_TTL {
            return Ok(answer.clone());
        }
    }
    let llm = crate::facade(factory);
    let facade = run::facade_of(factory).map_err(|error| SpeechError::new("notConfigured", error.message()))?;
    let status = quietly(|| crate::usage::check_quota(&facade, &llm.conf().limits, user_id, "api", run::now_millis()))
        .map_err(|error| SpeechError::new("failed", format!("the quota could not be read: {}", error.message())))?;
    let mut checked = lock(checked);
    checked.retain(|_, (at, _)| at.elapsed() < QUOTA_TTL);
    checked.insert(user_id.to_string(), (Instant::now(), status.exceeded.clone()));
    Ok(status.exceeded)
}

/// What one speech call of a server job used, for [`record_speech_call`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechUse {
    /// Text spoken: its characters and the audio made.
    Spoken { chars: usize, audio_ms: u64 },
    /// Audio heard: its length and the characters of the text heard.
    Heard { audio_ms: u64, chars: usize },
}

/// One speech call of a server job that makes its own calls (the call agent's built-in worker: a sentence spoken, a
/// turn heard), for [`record_speech_call`].
#[derive(Clone, Copy, Debug)]
pub struct SpeechCall<'a> {
    pub target: &'a Target,
    /// The user it counts against.
    pub user_id: Option<&'a str>,
    /// Kept as the row's `clientId` (at most 60 characters): `call-agent:<callSessionId>`.
    pub client_id: &'a str,
    pub used: SpeechUse,
    pub took: Duration,
    pub outcome: Result<(), &'a SpeechError>,
}

/// Keeps `call` as an `LlmCall` (`source` api), as [`transcribe`] and [`crate::speak::speak`] keep theirs: its use
/// estimated (text at four characters a token, audio heard at about a token a kilobyte of 16 kHz WAV, audio spoken at
/// ten tokens a second), and no price on the built-in engine. A row that cannot be written is logged.
pub fn record_speech_call(factory: &ExecutionContextFactory, call: &SpeechCall<'_>) {
    let facade = match run::facade_of(factory) {
        Ok(facade) => facade,
        Err(error) => {
            tracing::error!(
                "the speech call for {} was not recorded: {}",
                call.client_id,
                error.message()
            );
            return;
        }
    };
    let llm = crate::facade(factory);
    let mut record = CallRecord::new(CallSource::Api, call.target);
    record.user_id = call.user_id.filter(|id| !id.is_empty()).map(str::to_string);
    record.client_id = Some(call.client_id.chars().take(60).collect()).filter(|client: &String| !client.is_empty());
    record.usage_estimated = true;
    record.duration_ms = i64::try_from(call.took.as_millis()).unwrap_or(i64::MAX);
    let (input, output) = match call.used {
        SpeechUse::Spoken { chars, audio_ms } => ((chars as u64).div_ceil(4).max(1), audio_ms.div_ceil(100)),
        SpeechUse::Heard { audio_ms, chars } => ((audio_ms * 32 / 1000).max(1), (chars as u64).div_ceil(4)),
    };
    record.usage.input = input;
    match call.outcome {
        Ok(()) => {
            record.http_status = Some(200);
            record.finish = Some("stop".to_string());
            record.usage.output = output;
        }
        Err(error) => {
            record.finish = Some("error".to_string());
            record.error_class = Some(
                match error.code {
                    "timeout" => "timeout",
                    "failed" => "server",
                    _ => "bad_request",
                }
                .to_string(),
            );
            record.error_text = Some(error.message.chars().take(500).collect());
        }
    }
    let prices = if crate::local::is_local(call.target) {
        crate::conf::Prices::default()
    } else {
        call.target.model.prices.clone()
    };
    if let Err(error) = quietly(|| crate::usage::record_call(&facade, &llm.conf().content_log, &prices, &record)) {
        tracing::error!("the speech call for {} was not recorded: {error}", call.client_id);
    }
}

/// One transcription call to `target`: a multipart form with the model's name, the file, and the language and prompt
/// when given. The text of a JSON answer's `text`, or a plain answer whole.
///
/// # Errors
///
/// Returns an error when the address is refused, the endpoint cannot be reached or does not answer 200 in time. On the
/// built-in engine, as [`transcribe_local`].
pub fn transcribe_with(target: &Target, request: &SpeechRequest<'_>) -> Result<String, Error> {
    if crate::local::is_local(target) {
        return transcribe_local(target, request, &crate::local::Opened::default())
            .map_err(|error| Error::new(error.to_string()));
    }
    // the guard every model call has: a private address needs allow-private-network
    crate::provider::check_address(target).map_err(Error::new)?;
    let boundary = format!("moqui-{}", run::now_millis());
    let media_type = request.media_type;
    let extension = match media_type.rsplit('/').next().unwrap_or("webm") {
        "wave" | "x-wav" | "vnd.wave" => "wav",
        "mpeg" => "mp3",
        other => other,
    };
    let mut body: Vec<u8> = Vec::new();
    let mut field = |name: &str, value: &str| {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    };
    field("model", &target.model.name);
    field("response_format", "json");
    if let Some(language) = request.language {
        field("language", language);
    }
    if let Some(prompt) = request.prompt.filter(|prompt| !prompt.trim().is_empty()) {
        field("prompt", &prompt.chars().take(1_000).collect::<String>());
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.{extension}\"\r\nContent-Type: {media_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(request.audio);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let mut headers = vec![(
        "Content-Type".to_string(),
        format!("multipart/form-data; boundary={boundary}"),
    )];
    if let Some(auth) = target.endpoint.auth() {
        headers.push(auth);
    }
    for (name, value) in &target.endpoint.headers {
        headers.retain(|(known, _)| !known.eq_ignore_ascii_case(name));
        headers.push((name.clone(), value.clone()));
    }
    let url = format!("{}/v1/audio/transcriptions", target.endpoint.url.trim_end_matches('/'));
    let mut response = moqui_core::outbound::open(moqui_core::outbound::OpenRequest {
        method: moqui_core::outbound::Method::Post,
        url,
        headers,
        body: Some(bytes::Bytes::from(body)),
        timeout: Some(request.timeout.unwrap_or(DEFAULT_TIMEOUT)),
        follow_redirects: false,
        // a model endpoint is the configuration's, often on this machine (a local model server)
        deny_internal: false,
        connect_timeout: Some(target.endpoint.connect_duration()),
    })?;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(&mut response.reader, MAX_ANSWER), &mut text)
        .map_err(|error| Error::new(format!("the answer could not be read: {error}")))?;
    if response.status != 200 {
        return Err(Error::new(format!("the endpoint answered HTTP {}", response.status)));
    }
    let answer: Json = serde_json::from_str(&text).unwrap_or(Json::String(text));
    Ok(match answer {
        Json::String(text) => text.trim().to_string(),
        other => other
            .get("text")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .trim()
            .to_string(),
    })
}

#[cfg(test)]
#[path = "speech_tests.rs"]
mod tests;
