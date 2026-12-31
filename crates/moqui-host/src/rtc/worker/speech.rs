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

//! The worker's speech (plans/archive/Machine-Learning.md §2.6, §2.7): [`Voices`] is what the worker hears and speaks
//! through, and [`Bound`] is the server's, the models bound to `transcribe-live` (else `transcribe`) and `speak`.
//!
//! - **Hearing** on the built-in engine is its stream ([`moqui_llm::local::LocalEngine::open_transcribe`]): the turn's
//!   audio pushed as it comes and finished at the turn's end. On an endpoint, which has no stream, the turn is gathered
//!   and sent whole at its end as a WAV ([`moqui_llm::speech::transcribe_with`]).
//! - **Speaking** is [`moqui_llm::speak::speak_with`], on the built-in engine or an endpoint, 24 kHz frames a callback
//!   can stop.
//!
//! Each call has its [`Call`]: the worker's cancel token and a deadline. A turn's stream on the built-in engine holds
//! one of the engine's places ([`moqui_llm::local::permit`]) from its opening to its end, as one long call: a turn is
//! at most [`super::MAX_TURN`], and the node's `local:` legs are capped (`calls/agent@local-legs`), so the streams cannot
//! take every place.
//!
//! **Metering** ([`Meter`], [`FactoryMeter`]): the leg's principal (the agent user, else the call's host) is checked
//! against its quota when the session starts and before each say and turn (the facade's cached check), and each
//! sentence spoken and each turn heard is kept as an `LlmCall` (`clientId` `call-agent:<callSessionId>`, its use
//! estimated, no price on the built-in engine), as `speak#Text` and captions keep theirs. A turn the session's end cuts
//! is not kept.

use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::edge::owner::Owner;
use moqui_core::llm_hooks::{SpeechError, SpeechRequest};
use moqui_lib::error::Error;
use moqui_llm::local::{Call, LocalError, Opened, Permit, Segment, TranscribeOptions, TranscribeStream, Transcript};
use moqui_llm::registry::Target;
use moqui_llm::speak::Speech;
use moqui_llm::speech::SpeechUse;

use super::super::agent::OUT_RATE;
use super::super::voice::SPEECH_RATE;
use super::talking::Talker;

/// The longest an endpoint may take to transcribe a turn.
const ENDPOINT_TIMEOUT: Duration = Duration::from_secs(30);

/// What the worker hears and speaks through.
pub(crate) trait Voices: Send + Sync {
    /// A transcription of one turn, fed as it comes. `language` is an ISO 639-1 code, `None` to let the model tell.
    ///
    /// # Errors
    ///
    /// Why it did not open: `notConfigured`, `notBuiltIn`, `failed`, ...
    fn open_hearing(&self, language: Option<&str>, call: &Call<'_>) -> Result<Box<dyn TranscribeStream>, SpeechError>;

    /// `speech` spoken: 24 kHz mono frames in -1..1 to `on_frame`, which returns false to stop. Out: the samples given.
    ///
    /// # Errors
    ///
    /// As [`moqui_llm::speak::speak_with`].
    fn speak(
        &self,
        speech: &Speech<'_>,
        on_frame: &mut dyn FnMut(&[f32]) -> bool,
        call: &Call<'_>,
    ) -> Result<u64, SpeechError>;

    /// What hears and what speaks, for `session.ready` (`None`: nothing hears).
    fn labels(&self) -> (Option<String>, String);

    /// What talks with a person of the call, with `hear` `live`.
    fn talker(&self) -> Option<Arc<dyn Talker>> {
        None
    }

    /// Whether the leg's principal may make another call now: Err `quotaExceeded` when its quota is spent.
    ///
    /// # Errors
    ///
    /// As said.
    fn check_quota(&self) -> Result<(), SpeechError> {
        Ok(())
    }
}

/// How the worker's calls are counted.
pub(crate) trait Meter: Send + Sync {
    /// Err `quotaExceeded` when the principal's quota is spent.
    ///
    /// # Errors
    ///
    /// As said.
    fn check(&self) -> Result<(), SpeechError>;
    /// One call made: what it used, how long it took and how it ended.
    fn record(&self, target: &Target, used: SpeechUse, took: Duration, outcome: Result<(), &SpeechError>);
}

/// The server's meter: the principal's quota and the `LlmCall` rows of `factory`'s facade, on the service pool (the
/// quota's answer is cached by the facade; a row is written without waiting for it).
pub(crate) struct FactoryMeter {
    pub factory: Arc<ExecutionContextFactory>,
    /// Whom the calls count against; none checks no quota (the rows still name no user).
    pub user: Option<String>,
    /// Whose call it is, the scope its rows are written in.
    pub owner: Owner,
    /// `call-agent:<callSessionId>`.
    pub client: String,
    /// What writes a call's row: [`moqui_llm::speech::record_speech_call`], or a test's.
    pub write: fn(&ExecutionContextFactory, &moqui_llm::speech::SpeechCall<'_>),
}

impl Meter for FactoryMeter {
    fn check(&self) -> Result<(), SpeechError> {
        let Some(user) = self.user.clone() else {
            return Ok(());
        };
        let factory = Arc::clone(&self.factory);
        let answer = self.factory.service_pools().call(move || {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            Ok(moqui_llm::speech::quota_exceeded(&factory, &user))
        });
        match answer.map_err(|error| SpeechError::new("failed", error.message()))? {
            Ok(None) => Ok(()),
            Ok(Some(reason)) => Err(SpeechError::new("quotaExceeded", reason)),
            Err(error) => Err(error),
        }
    }

    fn record(&self, target: &Target, used: SpeechUse, took: Duration, outcome: Result<(), &SpeechError>) {
        let factory = Arc::clone(&self.factory);
        let (target, user, client) = (target.clone(), self.user.clone(), self.client.clone());
        let (owner, write) = (self.owner.clone(), self.write);
        let outcome = outcome.map_err(Clone::clone);
        self.factory.service_pools().spawn("call-agent LlmCall", move || {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            let call = moqui_llm::speech::SpeechCall {
                target: &target,
                user_id: user.as_deref(),
                client_id: &client,
                used,
                took,
                outcome: outcome.as_ref().map(|_| ()),
            };
            moqui_core::edge::owner::with(owner, || write(&factory, &call));
            Ok(())
        });
    }
}

/// A [`LocalError`] as a [`SpeechError`] (as moqui-llm's speech does): a model not downloaded is `notConfigured`.
pub(crate) fn speech_error(error: &LocalError) -> SpeechError {
    let code = match error {
        LocalError::NotBuiltIn(_) => "notBuiltIn",
        LocalError::NotDownloaded(_) => "notConfigured",
        LocalError::Invalid(_) => "invalid",
        LocalError::Failed(_) | LocalError::Canceled(_) => "failed",
        LocalError::Timeout(_) => "timeout",
    };
    SpeechError::new(code, error.message())
}

/// The models of the speech features.
pub(crate) struct Bound {
    hear: Option<Target>,
    speak: Target,
    meter: Option<Arc<dyn Meter>>,
    talker: Option<Arc<dyn Talker>>,
}

impl Bound {
    pub(crate) fn new(hear: Option<Target>, speak: Target) -> Bound {
        Bound {
            hear,
            speak,
            meter: None,
            talker: None,
        }
    }

    /// The same models, their calls counted by `meter`.
    #[must_use]
    pub(crate) fn with_meter(mut self, meter: Arc<dyn Meter>) -> Bound {
        self.meter = Some(meter);
        self
    }

    /// The same models, and what talks.
    #[must_use]
    pub(crate) fn with_talker(mut self, talker: Arc<dyn Talker>) -> Bound {
        self.talker = Some(talker);
        self
    }

    fn record(&self, target: &Target, used: SpeechUse, took: Duration, outcome: Result<(), &SpeechError>) {
        if let Some(meter) = &self.meter {
            meter.record(target, used, took, outcome);
        }
    }

    /// The models bound in `factory`'s facade, resolved on the service pool: `speak`'s, and with `hear`
    /// `transcribe-live`'s (else `transcribe`'s).
    ///
    /// # Errors
    ///
    /// The first feature that has no model (`notConfigured`), or the pool's refusal (`failed`).
    pub(crate) fn resolve(factory: &Arc<ExecutionContextFactory>, hear: bool) -> Result<Bound, SpeechError> {
        let resolving = Arc::clone(factory);
        let resolved = factory.service_pools().call(move || {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            let hear = hear.then(|| moqui_llm::speech::target(&resolving, moqui_llm::speech::LIVE_FEATURE));
            let speak = moqui_llm::speech::target(&resolving, moqui_llm::speak::FEATURE);
            Ok((hear, speak))
        });
        let (hear, speak) = resolved.map_err(|error| SpeechError::new("failed", error.message()))?;
        let hear = hear.transpose()?;
        Ok(Bound::new(hear, speak?))
    }
}

impl Voices for Bound {
    fn open_hearing(&self, language: Option<&str>, call: &Call<'_>) -> Result<Box<dyn TranscribeStream>, SpeechError> {
        let Some(target) = &self.hear else {
            return Err(SpeechError::new("notConfigured", "this session does not hear"));
        };
        let opened = Instant::now();
        let model = Opened::default();
        let stream: Result<(Box<dyn TranscribeStream>, Option<Permit>), SpeechError> =
            if moqui_llm::local::is_local(target) {
                (|| {
                    let engine = moqui_llm::local::engine_for(&target.model)?;
                    let permit = moqui_llm::local::permit(call)?;
                    let options = TranscribeOptions {
                        language: language.map(str::to_string),
                        timestamps: false,
                    };
                    let call = call.noting(&model);
                    Ok((engine.open_transcribe(&target.model, &options, &call)?, Some(permit)))
                })()
                .map_err(|error: LocalError| speech_error(&error))
            } else {
                Ok((
                    Box::new(WholeTurn {
                        target: target.clone(),
                        language: language.map(str::to_string),
                        pcm: Vec::new(),
                    }) as Box<dyn TranscribeStream>,
                    None,
                ))
            };
        match stream {
            Ok((stream, permit)) => Ok(Box::new(Metered {
                stream,
                permit,
                meter: self.meter.clone(),
                target: as_opened(target, &model),
                samples: 0,
                opened,
            })),
            Err(error) => {
                self.record(
                    &as_opened(target, &model),
                    SpeechUse::Heard { audio_ms: 0, chars: 0 },
                    opened.elapsed(),
                    Err(&error),
                );
                Err(error)
            }
        }
    }

    fn speak(
        &self,
        speech: &Speech<'_>,
        on_frame: &mut dyn FnMut(&[f32]) -> bool,
        call: &Call<'_>,
    ) -> Result<u64, SpeechError> {
        let started = Instant::now();
        let model = Opened::default();
        let spoken = moqui_llm::speak::speak_with(&self.speak, speech, on_frame, &call.noting(&model));
        let samples = spoken.as_ref().map_or(0, |samples| *samples);
        let used = SpeechUse::Spoken {
            chars: speech.text.chars().count(),
            audio_ms: samples * 1000 / u64::from(OUT_RATE),
        };
        self.record(
            &as_opened(&self.speak, &model),
            used,
            started.elapsed(),
            spoken.as_ref().map(|_| ()),
        );
        spoken
    }

    fn labels(&self) -> (Option<String>, String) {
        let label = |target: &Target| format!("{} ({})", target.endpoint.id, target.model.name);
        (self.hear.as_ref().map(label), label(&self.speak))
    }

    fn talker(&self) -> Option<Arc<dyn Talker>> {
        self.talker.clone()
    }

    fn check_quota(&self) -> Result<(), SpeechError> {
        self.meter.as_ref().map_or(Ok(()), |meter| meter.check())
    }
}

/// `target` as a call's `LlmCall` row names it: with the model the call opened on the built-in engine (a family's
/// variant, plans/archive/ML-Helper.md H-6), else as bound.
fn as_opened(target: &Target, opened: &Opened) -> Target {
    let mut target = target.clone();
    if let Some(model) = opened.model() {
        target.model.name = model;
    }
    target
}

/// A turn's stream, counted: its audio, kept as an `LlmCall` at its end (or at a push that fails), with the engine's
/// place it holds.
struct Metered {
    stream: Box<dyn TranscribeStream>,
    permit: Option<Permit>,
    meter: Option<Arc<dyn Meter>>,
    target: Target,
    samples: usize,
    opened: Instant,
}

/// Keeps a turn as an `LlmCall`, when there is a meter.
fn record_heard(
    meter: Option<&Arc<dyn Meter>>,
    target: &Target,
    samples: usize,
    took: Duration,
    chars: usize,
    outcome: Result<(), &SpeechError>,
) {
    if let Some(meter) = meter {
        let audio_ms = samples as u64 * 1000 / u64::from(SPEECH_RATE);
        meter.record(target, SpeechUse::Heard { audio_ms, chars }, took, outcome);
    }
}

impl TranscribeStream for Metered {
    fn push(&mut self, pcm16k: &[f32], call: &Call<'_>) -> Result<Option<String>, LocalError> {
        self.samples += pcm16k.len();
        let pushed = self.stream.push(pcm16k, call);
        if let Err(error) = &pushed {
            let error = speech_error(error);
            record_heard(
                self.meter.as_ref(),
                &self.target,
                self.samples,
                self.opened.elapsed(),
                0,
                Err(&error),
            );
        }
        pushed
    }

    fn finish(self: Box<Self>, call: &Call<'_>) -> Result<Transcript, LocalError> {
        let this = *self;
        let finished = this.stream.finish(call);
        let took = this.opened.elapsed();
        match &finished {
            Ok(transcript) => {
                let chars = transcript.text().chars().count();
                record_heard(this.meter.as_ref(), &this.target, this.samples, took, chars, Ok(()));
            }
            Err(error) => {
                let error = speech_error(error);
                record_heard(this.meter.as_ref(), &this.target, this.samples, took, 0, Err(&error));
            }
        }
        // the engine's place is let go here, with the stream
        drop(this.permit);
        finished
    }
}

/// A turn for an endpoint: gathered, and sent whole at its end.
struct WholeTurn {
    target: Target,
    language: Option<String>,
    pcm: Vec<f32>,
}

impl TranscribeStream for WholeTurn {
    fn push(&mut self, pcm16k: &[f32], call: &Call<'_>) -> Result<Option<String>, LocalError> {
        call.check()?;
        self.pcm.extend_from_slice(pcm16k);
        Ok(None)
    }

    fn finish(self: Box<Self>, call: &Call<'_>) -> Result<Transcript, LocalError> {
        call.check()?;
        let samples: Vec<i16> = self
            .pcm
            .iter()
            .map(|sample| moqui_rtc::audio::to_i16(*sample))
            .collect();
        let wav = moqui_audio::wav::write(&samples, SPEECH_RATE);
        let timeout = call.deadline.map_or(ENDPOINT_TIMEOUT, |deadline| {
            deadline
                .saturating_duration_since(std::time::Instant::now())
                .min(ENDPOINT_TIMEOUT)
        });
        let request = SpeechRequest {
            audio: &wav,
            media_type: "audio/wav",
            language: self.language.as_deref(),
            purpose: "call-agent",
            feature: moqui_llm::speech::LIVE_FEATURE,
            timeout: Some(timeout),
            ..SpeechRequest::default()
        };
        let text = moqui_llm::speech::transcribe_with(&self.target, &request)
            .map_err(|error: Error| LocalError::Failed(error.message().to_string()))?;
        let seconds = samples.len() as f32 / SPEECH_RATE as f32;
        Ok(Transcript {
            language: self.language,
            segments: vec![Segment {
                start: 0.0,
                end: seconds,
                text,
                words: Vec::new(),
            }],
        })
    }
}
