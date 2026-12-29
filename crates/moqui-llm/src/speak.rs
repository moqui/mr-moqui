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

//! Text to speech (plans/archive/Machine-Learning.md §2.6, "A `speak` binding"): text spoken by the model bound to the
//! `speak` feature, on the built-in engine ([`crate::local::LocalEngine::speak`], 24 kHz frames) or on an
//! OpenAI-compatible endpoint (`POST <endpoint>/v1/audio/speech`, its WAV or PCM answer read as it comes).
//!
//! - [`speak_with`] speaks on one model, giving 24 kHz mono frames to a callback that can stop it: the gateway's
//!   `/audio/speech` and [`speak`] share it.
//! - [`speak`] is the server's call, through [`moqui_core::llm_hooks::speak`] (`speak#Text`, the screens' streaming
//!   transition, the phone's prompts from text): the binding resolved, the text checked ([`MAX_TEXT_CHARS`]), refused
//!   to an external user and with a transaction open unless the caller opts in (then made with it suspended), the
//!   user's `api` quota checked, the frames encoded as asked ([`Encoder`]: Ogg Opus, WAV or PCM) and the call kept as
//!   an `LlmCall` whose use is estimated, with no price on the built-in engine.
//!
//! A model's `api-config` may name its default `voice`; an endpoint model's may set `response_format` `pcm` (raw 16-bit
//! PCM at `sample_rate`, 24000 by default, as OpenAI's) where the server does not answer WAV.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::rc::Rc;
use std::time::{Duration, Instant};

use moqui_audio::ogg::OpusFile;
use moqui_audio::resample::Resampler;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::llm_hooks::{SpeakRequest, SpeechError, SpeechFormat, Spoken};
use serde_json::{json, Value as Json};

use crate::local::{Call, LocalError, SpeakOptions, TTS_RATE};
use crate::registry::Target;
use crate::run::{self, quietly};
use crate::usage::{CallRecord, CallSource};

/// The feature a text to speech model is bound to.
pub const FEATURE: &str = "speak";
/// The longest text spoken in one call, in characters (the API's, which the gateway's speech route holds to too).
pub const MAX_TEXT_CHARS: usize = moqui_ml_api::audio::MAX_SPEECH_CHARS;
/// How long a call may take when the caller sets no limit.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
/// The most audio one call gives: ten minutes at 24 kHz. A model or endpoint that goes on past it fails the call.
pub const MAX_SPEAK_SAMPLES: u64 = 10 * 60 * TTS_RATE as u64;
/// The samples of a frame given to the callback at most: 80 ms at 24 kHz.
const FRAME: usize = TTS_RATE as usize * 80 / 1000;
/// The most bytes of a WAV answer read before its audio.
const MAX_WAV_HEADER: usize = 64 * 1024;
/// The most bytes of an endpoint's refusal kept for the error.
const MAX_REFUSAL: u64 = 2_000;

/// What to speak, for [`speak_with`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Speech<'a> {
    pub text: &'a str,
    /// One of the model's voices; `None` is its default (its `api-config` `voice`).
    pub voice: Option<&'a str>,
    /// An ISO 639-1 code; `None` lets the model tell. An endpoint is sent it only when its `api-config` says
    /// `send_language` true (OpenAI's API has no such field).
    pub language: Option<&'a str>,
    /// The speed, 1.0 the model's own (0.25 to 4).
    pub speed: Option<f32>,
}

/// Whether `voice` is a plain voice id (letters, digits, `_`, `-`, `.`; 1 to 64), so it is never more than a name: the
/// API's rule, which the gateway's speech route holds to too.
#[must_use]
pub fn plain_voice(voice: &str) -> bool {
    moqui_ml_api::audio::plain_voice(voice)
}

/// `speech` checked: some text, at most [`MAX_TEXT_CHARS`], a plain voice and language, a speed in 0.25..=4.
///
/// # Errors
///
/// `invalid`, saying which.
pub fn check(speech: &Speech<'_>) -> Result<(), SpeechError> {
    let chars = speech.text.chars().count();
    if speech.text.trim().is_empty() {
        return Err(SpeechError::new("invalid", "there is no text to speak"));
    }
    if chars > MAX_TEXT_CHARS {
        return Err(SpeechError::new(
            "invalid",
            format!("the text is {chars} characters, over the {MAX_TEXT_CHARS} spoken in one call"),
        ));
    }
    if let Some(voice) = speech.voice.filter(|voice| !plain_voice(voice)) {
        return Err(SpeechError::new("invalid", format!("{voice:?} is not a voice id")));
    }
    if let Some(language) = speech
        .language
        .filter(|language| !crate::speech::plain_language(language))
    {
        return Err(SpeechError::new(
            "invalid",
            format!("{language:?} is not a language tag"),
        ));
    }
    if let Some(speed) = speech
        .speed
        .filter(|speed| !(speed.is_finite() && (0.25..=4.0).contains(speed)))
    {
        return Err(SpeechError::new(
            "invalid",
            format!("the speed {speed} is not 0.25 to 4"),
        ));
    }
    Ok(())
}

/// `speech` spoken by the model of `target`: each chunk of 24 kHz mono audio in -1..1 (at most 80 ms) goes to
/// `on_frame`, which returns false to stop (a client gone, barge-in), ending the call with what was made. The call ends
/// by `call`'s deadline and when its cancel token is set. On the built-in engine it waits for one of the engine's
/// places ([`crate::local::with_permit`]); an endpoint is asked by `POST <url>/v1/audio/speech` ([`check_address`]'s
/// rule applies) and its answer read as it comes. Out: the samples given.
///
/// This checks no quota and keeps no `LlmCall`: [`speak`] does, and so does the gateway for its caller.
///
/// # Errors
///
/// `invalid` for what [`check`] refuses (and a mode the model does not have), `notBuiltIn` and `notConfigured` (a
/// built-in model not downloaded) on the built-in engine, `timeout` past the deadline, `failed` otherwise.
///
/// [`check_address`]: crate::provider::check_address
pub fn speak_with(
    target: &Target,
    speech: &Speech<'_>,
    on_frame: &mut dyn FnMut(&[f32]) -> bool,
    call: &Call<'_>,
) -> Result<u64, SpeechError> {
    check(speech)?;
    let mut given = 0_u64;
    let mut over = false;
    let mut give = |pcm: &[f32]| -> bool {
        for frame in pcm.chunks(FRAME) {
            if given + frame.len() as u64 > MAX_SPEAK_SAMPLES {
                over = true;
                return false;
            }
            given += frame.len() as u64;
            if !on_frame(frame) {
                return false;
            }
        }
        true
    };
    if crate::local::is_local(target) {
        speak_local(target, speech, &mut give, call)?;
    } else {
        speak_endpoint(target, speech, &mut give, call)?;
    }
    if over {
        return Err(SpeechError::new(
            "failed",
            format!(
                "the text was not spoken: the model gave more than {} minutes of audio",
                MAX_SPEAK_SAMPLES / u64::from(TTS_RATE) / 60
            ),
        ));
    }
    Ok(given)
}

/// A [`LocalError`] of text to speech as a [`SpeechError`]: a model whose files are not here is `notConfigured`.
fn local_error(error: &LocalError) -> SpeechError {
    let code = match error {
        LocalError::NotBuiltIn(_) => "notBuiltIn",
        LocalError::NotDownloaded(_) => "notConfigured",
        LocalError::Invalid(_) => "invalid",
        LocalError::Failed(_) | LocalError::Canceled(_) => "failed",
        LocalError::Timeout(_) => "timeout",
    };
    SpeechError::new(code, format!("the text was not spoken: {}", error.message()))
}

fn speak_local(
    target: &Target,
    speech: &Speech<'_>,
    give: &mut dyn FnMut(&[f32]) -> bool,
    call: &Call<'_>,
) -> Result<(), SpeechError> {
    let engine = crate::local::engine_for(&target.model).map_err(|error| local_error(&error))?;
    let options = SpeakOptions {
        voice: speech.voice.map(str::to_string),
        rate: speech.speed,
        language: speech.language.map(str::to_string),
    };
    crate::local::with_permit(call, || {
        engine.speak(
            &target.model,
            speech.text,
            &options,
            &mut |pcm, _timings| give(pcm),
            call,
        )
    })
    .map_err(|error| local_error(&error))
}

fn config<'a>(target: &'a Target, key: &str) -> Option<&'a Json> {
    target.model.api_config.as_ref().and_then(|config| config.get(key))
}

fn config_text<'a>(target: &'a Target, key: &str) -> Option<&'a str> {
    config(target, key)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// The request body of an endpoint's `/v1/audio/speech`: the model's name, the text, the voice (the caller's, else the
/// `api-config`'s; none leaves it to the server), `wav` or the `api-config`'s `pcm`, and the speed when given.
pub(crate) fn request_body(target: &Target, speech: &Speech<'_>) -> Json {
    let mut body = json!({
        "model": target.model.name,
        "input": speech.text,
        "response_format": if config_text(target, "response_format") == Some("pcm") { "pcm" } else { "wav" },
    });
    if let Some(voice) = speech.voice.or_else(|| config_text(target, "voice")) {
        body["voice"] = json!(voice);
    }
    if let Some(speed) = speech.speed {
        body["speed"] = json!(speed);
    }
    if let Some(language) = speech.language {
        if config(target, "send_language").and_then(Json::as_bool) == Some(true) {
            body["language"] = json!(language);
        }
    }
    body
}

fn speak_endpoint(
    target: &Target,
    speech: &Speech<'_>,
    give: &mut dyn FnMut(&[f32]) -> bool,
    call: &Call<'_>,
) -> Result<(), SpeechError> {
    let failed = |message: String| SpeechError::new("failed", format!("the text was not spoken: {message}"));
    crate::provider::check_address(target).map_err(failed)?;
    call.check().map_err(|error| local_error(&error))?;
    let body = request_body(target, speech);
    let pcm_rate = (body["response_format"] == "pcm").then(|| {
        config(target, "sample_rate")
            .and_then(Json::as_u64)
            .and_then(|rate| u32::try_from(rate).ok())
            .filter(|rate| (8_000..=48_000).contains(rate))
            .unwrap_or(TTS_RATE)
    });
    let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
    if let Some(auth) = target.endpoint.auth() {
        headers.push(auth);
    }
    for (name, value) in &target.endpoint.headers {
        headers.retain(|(known, _)| !known.eq_ignore_ascii_case(name));
        headers.push((name.clone(), value.clone()));
    }
    let timeout = call.deadline.map_or(DEFAULT_TIMEOUT, |deadline| {
        deadline.saturating_duration_since(Instant::now())
    });
    let url = format!("{}/v1/audio/speech", target.endpoint.url.trim_end_matches('/'));
    let started = Instant::now();
    let opened = moqui_core::outbound::open(moqui_core::outbound::OpenRequest {
        method: moqui_core::outbound::Method::Post,
        url,
        headers,
        body: Some(bytes::Bytes::from(body.to_string())),
        timeout: Some(timeout.max(Duration::from_millis(1))),
        follow_redirects: false,
        // a model endpoint is the configuration's, often on this machine (a local model server)
        deny_internal: false,
        connect_timeout: Some(target.endpoint.connect_duration()),
    });
    let timed_out = |started: Instant| started.elapsed() + Duration::from_millis(50) >= timeout;
    let mut response = match opened {
        Ok(response) => response,
        Err(error) if timed_out(started) => {
            return Err(SpeechError::new(
                "timeout",
                format!("the text was not spoken in time: {}", error.message()),
            ))
        }
        Err(error) => return Err(failed(error.message().to_string())),
    };
    if response.status != 200 {
        let mut text = String::new();
        let _ = (&mut response.reader).take(MAX_REFUSAL).read_to_string(&mut text);
        let text: String = text.chars().filter(|ch| !ch.is_control()).take(300).collect();
        return Err(failed(format!(
            "the endpoint answered HTTP {}: {text}",
            response.status
        )));
    }
    let mut decoder = match pcm_rate {
        Some(rate) => PcmDecoder::raw(rate),
        None => PcmDecoder::wav(),
    };
    let mut buffer = vec![0_u8; 16 * 1024];
    let mut frames = Vec::new();
    loop {
        call.check().map_err(|error| local_error(&error))?;
        let count = match response.reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if timed_out(started) => {
                return Err(SpeechError::new(
                    "timeout",
                    format!("the text was not spoken in time: {error}"),
                ))
            }
            Err(error) => return Err(failed(format!("the answer could not be read: {error}"))),
        };
        frames.clear();
        decoder.push(&buffer[..count], &mut frames).map_err(failed)?;
        if !frames.is_empty() && !give(&frames) {
            return Ok(());
        }
    }
    frames.clear();
    decoder.finish(&mut frames).map_err(failed)?;
    if !frames.is_empty() {
        give(&frames);
    }
    Ok(())
}

/// The audio of an endpoint's answer as it comes, 16-bit PCM (a WAV's, or raw at a known rate) to 24 kHz mono floats.
pub(crate) struct PcmDecoder {
    /// The bytes not yet used: a WAV's header so far, or an odd byte of a sample.
    held: Vec<u8>,
    /// The rate and channels once known (a raw stream's at once; a WAV's after its header).
    format: Option<(u32, u16)>,
    resampler: Option<Resampler>,
    /// Outputs of the resampler still to drop (its delay), and the inputs and outputs so far, for its flush.
    skip: usize,
    input: u64,
    output: u64,
    /// The bytes of audio still to come, when a WAV's data chunk says (not 0 or 0xFFFFFFFF, a stream's); what follows
    /// it (a LIST chunk) is not audio.
    data_left: Option<u64>,
}

impl PcmDecoder {
    pub(crate) fn wav() -> Self {
        PcmDecoder {
            held: Vec::new(),
            format: None,
            resampler: None,
            skip: 0,
            input: 0,
            output: 0,
            data_left: None,
        }
    }

    pub(crate) fn raw(rate: u32) -> Self {
        let mut decoder = Self::wav();
        decoder.start(rate, 1);
        decoder
    }

    fn start(&mut self, rate: u32, channels: u16) {
        self.format = Some((rate, channels.max(1)));
        if rate != TTS_RATE {
            let resampler = Resampler::new(rate, TTS_RATE);
            self.skip = resampler.delay();
            self.resampler = Some(resampler);
        }
    }

    /// The WAV header in `held`, when it is all there: the rate and channels of 16-bit PCM, where its data starts, and
    /// the data chunk's size.
    fn header(&self) -> Result<Option<(u32, u16, usize, u32)>, String> {
        let bytes = &self.held;
        if bytes.len() < 12 {
            return Ok(None);
        }
        if &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            return Err("the answer is not a WAV file".to_string());
        }
        let mut at = 12;
        let mut format = None;
        while at + 8 <= bytes.len() {
            let id = &bytes[at..at + 4];
            let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]]) as usize;
            if id == b"data" {
                let Some((rate, channels)) = format else {
                    return Err("the WAV answer has no fmt chunk before its data".to_string());
                };
                return Ok(Some((rate, channels, at + 8, size as u32)));
            }
            let end = at + 8 + size + (size & 1);
            if end > bytes.len() {
                return Ok(None);
            }
            if id == b"fmt " && size >= 16 {
                let field = |offset: usize| u16::from_le_bytes([bytes[at + 8 + offset], bytes[at + 9 + offset]]);
                let (tag, channels, bits) = (field(0), field(2), field(14));
                let rate = u32::from_le_bytes([bytes[at + 12], bytes[at + 13], bytes[at + 14], bytes[at + 15]]);
                if !(tag == 1 || tag == 0xFFFE) || bits != 16 {
                    return Err(format!("the WAV answer is not 16-bit PCM (format {tag}, {bits} bits)"));
                }
                if !(8_000..=48_000).contains(&rate) || channels == 0 || channels > 8 {
                    return Err(format!(
                        "the WAV answer's rate {rate} or channels {channels} are not taken"
                    ));
                }
                format = Some((rate, channels));
            }
            at = end;
        }
        Ok(None)
    }

    /// The audio in `bytes`, appended to `out` as 24 kHz mono floats.
    pub(crate) fn push(&mut self, bytes: &[u8], out: &mut Vec<f32>) -> Result<(), String> {
        self.held.extend_from_slice(bytes);
        if self.format.is_none() {
            match self.header()? {
                Some((rate, channels, data, size)) => {
                    self.held.drain(..data);
                    self.data_left = (size != 0 && size != u32::MAX).then_some(u64::from(size));
                    self.start(rate, channels);
                }
                None if self.held.len() > MAX_WAV_HEADER => {
                    return Err(format!(
                        "the WAV answer has no audio in its first {MAX_WAV_HEADER} bytes"
                    ))
                }
                None => return Ok(()),
            }
        }
        let Some((_, channels)) = self.format else {
            return Ok(());
        };
        if let Some(left) = self.data_left {
            // past the data chunk (a trailing LIST chunk): not audio
            let audio = usize::try_from(left).unwrap_or(usize::MAX);
            if self.held.len() > audio {
                self.held.truncate(audio);
            }
        }
        let width = 2 * usize::from(channels);
        let whole = self.held.len() / width * width;
        if let Some(left) = self.data_left.as_mut() {
            *left -= whole as u64;
        }
        let samples: Vec<i16> = self.held[..whole]
            .chunks_exact(width)
            .map(|frame| {
                let sum: i32 = frame
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|sample| i32::from(i16::from_le_bytes(*sample)))
                    .sum();
                moqui_audio::saturate(sum / i32::from(channels))
            })
            .collect();
        self.held.drain(..whole);
        self.convert(&samples, out);
        Ok(())
    }

    fn convert(&mut self, samples: &[i16], out: &mut Vec<f32>) {
        self.input += samples.len() as u64;
        match self.resampler.as_mut() {
            None => out.extend(samples.iter().map(|sample| f32::from(*sample) / 32_768.0)),
            Some(resampler) => {
                let mut resampled = Vec::with_capacity(samples.len() * 3);
                resampler.process(samples, &mut resampled);
                let dropped = self.skip.min(resampled.len());
                self.skip -= dropped;
                self.output += (resampled.len() - dropped) as u64;
                out.extend(resampled[dropped..].iter().map(|sample| f32::from(*sample) / 32_768.0));
            }
        }
    }

    /// The end of the answer: the resampler's last outputs.
    pub(crate) fn finish(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
        let Some((rate, _)) = self.format else {
            return if self.held.is_empty() {
                Ok(())
            } else {
                Err("the WAV answer ended in its header".to_string())
            };
        };
        if let Some(mut resampler) = self.resampler.take() {
            let wanted = self.input * u64::from(TTS_RATE) / u64::from(rate);
            let flush = (resampler.delay() * rate as usize).div_ceil(TTS_RATE as usize) + 1;
            let mut resampled = Vec::new();
            resampler.process(&vec![0; flush], &mut resampled);
            let dropped = self.skip.min(resampled.len());
            let left = usize::try_from(wanted.saturating_sub(self.output)).unwrap_or(0);
            out.extend(
                resampled[dropped..]
                    .iter()
                    .take(left)
                    .map(|sample| f32::from(*sample) / 32_768.0),
            );
        }
        Ok(())
    }
}

/// A shared buffer the Ogg writer writes into, taken after each push.
#[derive(Clone, Default)]
struct Shared(Rc<RefCell<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 24 kHz mono frames encoded as one of [`SpeechFormat`]'s, as they come: Ogg Opus at 48 kHz (a page at a time), a WAV
/// or raw 16-bit PCM at the rate asked for (resampled with its delay taken out, so the output is as long as the
/// input). A streamed WAV's header names no length; a whole one is held to the end and written with its lengths.
pub struct Encoder {
    format: SpeechFormat,
    rate: u32,
    streaming: bool,
    resampler: Option<Resampler>,
    skip: usize,
    input: u64,
    output: u64,
    opus: Option<OpusFile<Shared>>,
    pages: Shared,
    /// Opus input not yet a whole 20 ms frame.
    pending: Vec<i16>,
    /// A whole WAV's samples, until the end.
    held: Vec<i16>,
    header_sent: bool,
}

impl Encoder {
    /// An encoder to `format`; `rate` is that of WAV and PCM (8000 to 48000; Ogg Opus is 48 kHz whatever it says).
    ///
    /// # Errors
    ///
    /// `invalid` for a rate out of range, `failed` when the Opus encoder does not start.
    pub fn new(format: SpeechFormat, rate: u32, streaming: bool) -> Result<Self, SpeechError> {
        let rate = if format == SpeechFormat::OggOpus {
            moqui_audio::RATE
        } else {
            rate
        };
        if !(8_000..=48_000).contains(&rate) {
            return Err(SpeechError::new(
                "invalid",
                format!("the rate {rate} is not 8000 to 48000"),
            ));
        }
        let pages = Shared::default();
        let opus = if format == SpeechFormat::OggOpus {
            let serial = u32::try_from(run::now_millis() & 0xffff_ffff).unwrap_or(1);
            Some(
                OpusFile::new(pages.clone(), serial)
                    .map_err(|error| SpeechError::new("failed", format!("the Opus encoder did not start: {error}")))?,
            )
        } else {
            None
        };
        let resampler = (rate != TTS_RATE).then(|| Resampler::new(TTS_RATE, rate));
        Ok(Encoder {
            format,
            rate,
            streaming,
            skip: resampler.as_ref().map_or(0, Resampler::delay),
            resampler,
            input: 0,
            output: 0,
            opus,
            pages,
            pending: Vec::new(),
            held: Vec::new(),
            header_sent: false,
        })
    }

    /// The rate of the output.
    #[must_use]
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// The media type of the output.
    #[must_use]
    pub fn media_type(&self) -> String {
        self.format.media_type(self.rate)
    }

    /// The milliseconds of audio taken.
    #[must_use]
    pub fn duration_ms(&self) -> u64 {
        self.input * 1000 / u64::from(TTS_RATE)
    }

    fn resampled(&mut self, samples: &[i16]) -> Vec<i16> {
        let Some(resampler) = self.resampler.as_mut() else {
            self.output += samples.len() as u64;
            return samples.to_vec();
        };
        let mut out = Vec::with_capacity(samples.len() * 2 + 8);
        resampler.process(samples, &mut out);
        let dropped = self.skip.min(out.len());
        self.skip -= dropped;
        out.drain(..dropped);
        self.output += out.len() as u64;
        out
    }

    fn take_pages(&self) -> Vec<u8> {
        std::mem::take(&mut *self.pages.0.borrow_mut())
    }

    fn wav_header(&self, samples: Option<usize>) -> Vec<u8> {
        let mut header = moqui_audio::wav::write(&[], self.rate);
        if let Some(samples) = samples {
            let data = u32::try_from(samples * 2).unwrap_or(u32::MAX - 36);
            header[4..8].copy_from_slice(&(36 + data).to_le_bytes());
            header[40..44].copy_from_slice(&data.to_le_bytes());
        } else {
            header[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
            header[40..44].copy_from_slice(&(u32::MAX - 36).to_le_bytes());
        }
        header
    }

    fn encode(&mut self, samples: Vec<i16>) -> Result<Vec<u8>, String> {
        match self.format {
            SpeechFormat::OggOpus => {
                self.pending.extend_from_slice(&samples);
                let whole = self.pending.len() / moqui_audio::FRAME * moqui_audio::FRAME;
                if let Some(opus) = self.opus.as_mut() {
                    for frame in self.pending[..whole].as_chunks::<{ moqui_audio::FRAME }>().0 {
                        opus.push(frame)?;
                    }
                }
                self.pending.drain(..whole);
                Ok(self.take_pages())
            }
            SpeechFormat::Wav if !self.streaming => {
                self.held.extend_from_slice(&samples);
                Ok(Vec::new())
            }
            SpeechFormat::Wav | SpeechFormat::Pcm => {
                let mut out = if self.format == SpeechFormat::Wav && !self.header_sent {
                    self.header_sent = true;
                    self.wav_header(None)
                } else {
                    Vec::with_capacity(samples.len() * 2)
                };
                for sample in samples {
                    out.extend_from_slice(&sample.to_le_bytes());
                }
                Ok(out)
            }
        }
    }

    /// 24 kHz mono frames in -1..1: the bytes they make now (none until a whole Opus frame or page is there, or for a
    /// whole WAV).
    ///
    /// # Errors
    ///
    /// The Opus encoder's.
    pub fn push(&mut self, pcm: &[f32]) -> Result<Vec<u8>, String> {
        self.input += pcm.len() as u64;
        let samples: Vec<i16> = pcm.iter().map(|sample| moqui_audio::to_i16(*sample)).collect();
        let samples = self.resampled(&samples);
        self.encode(samples)
    }

    /// The end: the resampler's and the encoder's last bytes (a whole WAV, all of it).
    ///
    /// # Errors
    ///
    /// The Opus encoder's.
    pub fn finish(mut self) -> Result<Vec<u8>, String> {
        let mut tail = Vec::new();
        if let Some(mut resampler) = self.resampler.take() {
            let wanted = self.input * u64::from(self.rate) / u64::from(TTS_RATE);
            let flush = (resampler.delay() * TTS_RATE as usize).div_ceil(self.rate as usize) + 1;
            resampler.process(&vec![0; flush], &mut tail);
            let dropped = self.skip.min(tail.len());
            tail.drain(..dropped);
            tail.truncate(usize::try_from(wanted.saturating_sub(self.output)).unwrap_or(0));
            self.output += tail.len() as u64;
        }
        let mut out = self.encode(tail)?;
        match self.format {
            SpeechFormat::OggOpus => {
                let pending = std::mem::take(&mut self.pending);
                if let Some(mut opus) = self.opus.take() {
                    if !pending.is_empty() {
                        opus.push(&pending)?;
                    }
                    opus.finish()?;
                }
                out.extend_from_slice(&self.take_pages());
            }
            SpeechFormat::Wav if !self.streaming => {
                let mut whole = self.wav_header(Some(self.held.len()));
                for sample in &self.held {
                    whole.extend_from_slice(&sample.to_le_bytes());
                }
                out = whole;
            }
            SpeechFormat::Wav if !self.header_sent => {
                let mut whole = self.wav_header(None);
                whole.extend_from_slice(&out);
                out = whole;
            }
            _ => {}
        }
        Ok(out)
    }
}

/// The speak feature a caller asks for: empty is [`FEATURE`], the only one there is.
///
/// # Errors
///
/// `invalid` for any other name.
pub fn speak_feature(asked: &str) -> Result<&'static str, SpeechError> {
    match asked.trim() {
        "" | FEATURE => Ok(FEATURE),
        other => Err(SpeechError::new(
            "invalid",
            format!("{other} is not a text to speech feature: speak"),
        )),
    }
}

/// One text spoken for the server (`speak#Text`, a screen's stream, a phone prompt), through
/// [`moqui_core::llm_hooks::speak`]: the request checked, the `speak` binding resolved, refused to a
/// user the models are refused to and
/// with a transaction open unless the caller opts in (made then with it suspended, ending when it would), the user's
/// `api` quota checked, the audio spoken by [`speak_with`] within the request's timeout and encoded ([`Encoder`]) into
/// `on_chunk` as it is made, and the call kept as an `LlmCall` (`source` api, `clientId` the request's purpose; the
/// text at four characters a token and the audio at ten tokens a second, estimated; no price on the built-in engine).
///
/// # Errors
///
/// A [`SpeechError`]: `invalid`, `notConfigured`, `notBuiltIn`, `refused` (the user, a transaction open),
/// `quota`, `timeout` or `failed`.
pub fn speak(
    factory: &ExecutionContextFactory,
    request: &SpeakRequest<'_>,
    on_chunk: &mut dyn FnMut(&[u8]) -> bool,
) -> Result<Spoken, SpeechError> {
    speak_feature(request.feature)?;
    let speech = Speech {
        text: request.text.trim(),
        voice: request.voice.map(str::trim).filter(|voice| !voice.is_empty()),
        language: request.language.map(str::trim).filter(|language| !language.is_empty()),
        speed: request.speed,
    };
    check(&speech)?;
    let mut encoder = Encoder::new(request.format, request.rate.unwrap_or(TTS_RATE), request.streaming)?;
    let target = crate::speech::target(factory, FEATURE)?;
    let facade = run::facade_of(factory).map_err(|error| SpeechError::new("notConfigured", error.message()))?;
    if let Some(refusal) = crate::provider::transaction_refusal(&target.model.id, request.allow_in_transaction) {
        return Err(SpeechError::new("refused", refusal));
    }
    let user_id = request.user_id.filter(|id| !id.is_empty());
    if let Some(user_id) = user_id {
        if moqui_core::user::models_refused(user_id, moqui_core::user::ModelUse::ReadAloud) {
            return Err(SpeechError::new(
                "refused",
                "the text was not spoken: the models are not available to this user",
            ));
        }
        if let Some(reason) = crate::speech::quota_exceeded(factory, user_id)? {
            return Err(SpeechError::new("quota", format!("the text was not spoken: {reason}")));
        }
    }
    let llm = crate::facade(factory);
    let mut record = CallRecord::new(CallSource::Api, &target);
    record.user_id = user_id.map(str::to_string);
    record.client_id = Some(request.purpose.chars().take(60).collect()).filter(|purpose: &String| !purpose.is_empty());
    record.usage_estimated = true;
    record.usage.input = (speech.text.chars().count() as u64).div_ceil(4).max(1);
    if llm.conf().content_log.enabled {
        record.request_json = Some(request_body(&target, &speech).to_string());
    }
    let timeout = request.timeout.unwrap_or(DEFAULT_TIMEOUT);
    let started = Instant::now();
    let mut encoding: Option<String> = None;
    let mut stopped = false;
    let max_ms = request.max_seconds.map(|seconds| u64::from(seconds) * 1000);
    let opened = crate::local::Opened::default();
    let answered = crate::provider::outside_transaction(Some(&facade), &target.model.id, |ends| {
        let limit = Instant::now() + timeout;
        let call = Call::new(Some(ends.map_or(limit, |ends| ends.min(limit))), None).noting(&opened);
        speak_with(
            &target,
            &speech,
            &mut |pcm| match encoder.push(pcm) {
                Ok(bytes) => {
                    let more = bytes.is_empty() || on_chunk(&bytes);
                    stopped |= !more;
                    // the caller's bound: what was made is kept, and the model stops
                    more && !max_ms.is_some_and(|max| encoder.duration_ms() >= max)
                }
                Err(error) => {
                    encoding = Some(error);
                    false
                }
            },
            &call,
        )
    })
    .map_err(|error| SpeechError::new("refused", error.message()))
    .and_then(|answered| answered);
    record.opened(&opened);
    let answered = match (answered, encoding) {
        (Err(error), _) => Err(error),
        (Ok(_), Some(error)) => Err(SpeechError::new(
            "failed",
            format!("the audio was not encoded: {error}"),
        )),
        (Ok(_), None) => Ok(()),
    };
    let duration_ms = encoder.duration_ms();
    let (rate, media_type) = (encoder.rate(), encoder.media_type());
    let answered = answered.and_then(|()| {
        if stopped {
            return Ok(());
        }
        let tail = encoder
            .finish()
            .map_err(|error| SpeechError::new("failed", format!("the audio was not encoded: {error}")))?;
        if !tail.is_empty() {
            on_chunk(&tail);
        }
        Ok(())
    });
    record.duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    match &answered {
        Ok(()) => {
            record.http_status = Some(200);
            record.finish = Some(if stopped { "canceled" } else { "stop" }.to_string());
            record.usage.output = duration_ms.div_ceil(100);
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
    // the built-in engine runs on this server's own hardware: no price, whatever a row says
    let prices = if crate::local::is_local(&target) {
        crate::conf::Prices::default()
    } else {
        target.model.prices.clone()
    };
    if let Err(error) = quietly(|| crate::usage::record_call(&facade, &llm.conf().content_log, &prices, &record)) {
        tracing::error!(
            "the text to speech call for {} was not recorded: {error}",
            request.purpose
        );
    }
    answered.map(|()| Spoken {
        media_type,
        rate,
        duration_ms,
        provider: crate::speech::provider_of(&target),
    })
}

#[cfg(test)]
#[path = "speak_tests.rs"]
mod tests;
