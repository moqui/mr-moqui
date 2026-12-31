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

//! The worker's speaking thread (plans/archive/Machine-Learning.md §2.7): the says in the order they came, each spoken
//! sentence by sentence ([`sentences`]) through the `speak` model, as 20 ms frames of 24 kHz audio on the worker's out
//! clock.
//!
//! - `say.first_audio {id, from_ms, latency_ms}` follows a say's first frame (`latency_ms` from the say's arrival), with the
//!   `text` of a say of the worker's own ([`Say::own`]), which the bridge does not know;
//! - `say.visemes {id, from_ms, cues: [[ms, shape], ...]}` every [`VISEME_FRAMES`] frames and at the say's end: mouth
//!   shapes from each frame's energy ([`shape`]), since the models give no phoneme timings; a cue is sent only where
//!   the shape changes (and at each event's start);
//! - `say.done {id, interrupted, audio_ms}` ends it: `interrupted` when a barge or a clear stopped it or dropped it
//!   from the queue, `audio_ms` the audio sent (its frames, 20 ms each); `say.error {id, error, message}` ends it instead when a sentence was not spoken (the rest of the say is
//!   not).
//!
//! A say's `opts` (`voice`, `language`, `speed`) are over the session's. Before each say the principal's quota is
//! checked (`say.error` `quotaExceeded`), and before each sentence the say waits while more audio than the session's
//! bound ([`super::MAX_AHEAD`]) is sent and not yet played, never inside a sentence. A panic here ends the session
//! (`session.error` `failed`).
//!
//! On a device that speaks slower than real time a sentence is held back at its start until enough is made that the
//! rest of the say plays without a gap ([`Pace`], plans/archive/Machine-Learning.md D38): the lead is the say's
//! remaining estimated length times `(rtf - 1) / rtf`, at most the session's bound of audio ahead, counting what is
//! still playing, where `rtf` is the speech's measured time per second of audio (the session's so far, else the
//! sentence's first pushes). So a say's first sentence waits longest and its later ones follow on. Faster than real
//! time nothing is held. Held frames go with a barge or a clear, as a stale say's do; `say.first_audio` comes when they
//! go out.

use std::cell::Cell;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_core::llm_hooks::SpeechError;
use moqui_llm::local::Call;
use moqui_llm::provider::CancelToken;
use moqui_llm::speak::Speech;
use moqui_rtc::audio::{level_dbov, to_i16, FRAME_MS};
use serde_json::{json, Map, Value as Json};

use super::speech::Voices;
use super::{Options, Out, OUT_FRAME};

/// The longest one sentence may take to speak.
const SENTENCE_TIMEOUT: Duration = Duration::from_secs(120);
/// The longest sentence spoken in one call, in characters: a longer one is cut at a comma or a space.
pub(crate) const MAX_SENTENCE_CHARS: usize = 400;
/// How long one wait for the play to catch up is, at most.
const PACE_POLL: Duration = Duration::from_millis(100);
/// A `say.visemes` event this often, in frames (200 ms).
pub(crate) const VISEME_FRAMES: usize = 10;
/// The frames after a sentence's first push that measure its speed when the session has no measure yet (one push).
const PACE_FRAMES: u64 = 4;
/// Spoken audio a character of text gives, in seconds, before a session has measured its own (Qwen3-TTS's ryan says
/// about 14 characters a second).
const SECONDS_PER_CHAR: f64 = 0.07;

/// How fast this session's speech is made, and how long its text speaks: measured sentence by sentence.
#[derive(Clone, Copy)]
pub(crate) struct Pace {
    /// Seconds of compute a second of audio takes after a sentence's first frame (over 1: slower than real time).
    pub(crate) rtf: Option<f64>,
    /// Seconds of audio a character of text gives.
    pub(crate) seconds_per_char: f64,
}

impl Default for Pace {
    fn default() -> Self {
        Pace {
            rtf: None,
            seconds_per_char: SECONDS_PER_CHAR,
        }
    }
}

impl Pace {
    /// The audio to have made before a sentence of `chars` starts to play, so that it plays to its end, at `rtf`.
    pub(crate) fn lead(&self, rtf: f64, chars: usize) -> Duration {
        if rtf <= 1.0 {
            return Duration::ZERO;
        }
        let length = chars as f64 * self.seconds_per_char;
        Duration::from_secs_f64(length * (rtf - 1.0) / rtf)
    }

    /// The pace with a sentence's measure (`rtf` when it had one, its audio for its characters) folded in.
    pub(crate) fn after(self, rtf: Option<f64>, audio: Duration, chars: usize) -> Pace {
        let blend = |old: f64, new: f64| 0.5 * old + 0.5 * new;
        Pace {
            rtf: match (self.rtf, rtf) {
                (Some(old), Some(new)) => Some(blend(old, new)),
                (old, new) => new.or(old),
            },
            seconds_per_char: if chars >= 10 && !audio.is_zero() {
                blend(self.seconds_per_char, audio.as_secs_f64() / chars as f64)
            } else {
                self.seconds_per_char
            },
        }
    }
}

/// A say to speak.
pub(crate) struct Say {
    /// The say's `id`, as given (`null` when none).
    id: Json,
    text: String,
    /// The worker's own, not one that was sent to it.
    own: bool,
    voice: Option<String>,
    language: Option<String>,
    speed: Option<f32>,
    /// The generation it was queued in: stale once a barge or clear came after it.
    generation: u64,
    received: Instant,
}

impl Say {
    /// The say of a `say` message, queued in `generation`.
    pub(crate) fn of(message: &Map<String, Json>, generation: u64) -> Say {
        let opts = message.get("opts").and_then(Json::as_object);
        let text_of = |name: &str| {
            opts.and_then(|opts| opts.get(name))
                .and_then(Json::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        Say {
            id: message.get("id").cloned().unwrap_or(Json::Null),
            text: message
                .get("text")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string(),
            own: false,
            voice: text_of("voice"),
            language: text_of("language"),
            speed: opts
                .and_then(|opts| opts.get("speed"))
                .and_then(Json::as_f64)
                .map(|speed| speed as f32),
            generation,
            received: Instant::now(),
        }
    }

    /// A say of the worker's own, in the session's voice.
    pub(crate) fn own(id: Json, text: &str, generation: u64) -> Say {
        Say {
            id,
            text: text.to_string(),
            own: true,
            voice: None,
            language: None,
            speed: None,
            generation,
            received: Instant::now(),
        }
    }
}

/// Starts the speaking thread: the queue of says, and the thread.
///
/// # Errors
///
/// `failed` when the thread did not start.
pub(super) fn spawn(
    voices: Arc<dyn Voices>,
    out: Arc<Out>,
    cancel: CancelToken,
    options: &Options,
    ahead: Duration,
) -> Result<(Sender<Say>, JoinHandle<()>), SpeechError> {
    let (says, queue) = mpsc::channel();
    let options = options.clone();
    let thread = std::thread::Builder::new()
        .name("moqui-rtc-agent-speak".to_string())
        .spawn(move || {
            let speaker = Speaker {
                voices: &*voices,
                out: &out,
                cancel: &cancel,
                options: &options,
                ahead,
                pace: Cell::new(Pace::default()),
            };
            let spoke = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| speaker.speak_all(&queue)));
            if spoke.is_err() {
                // the session cannot speak any more: it ends, rather than taking says it never answers
                tracing::error!("the built-in call agent worker's speaking thread panicked; the session ends");
                out.event(&json!({"type": "session.error", "error": "failed",
                    "message": "the built-in worker's speaking failed"}));
            }
        })
        .map_err(|err| SpeechError::new("failed", format!("the speaking thread did not start: {err}")))?;
    Ok((says, thread))
}

/// The speaking thread's part of a session.
struct Speaker<'a> {
    voices: &'a dyn Voices,
    out: &'a Out,
    cancel: &'a CancelToken,
    options: &'a Options,
    ahead: Duration,
    /// The speech's measured pace, for the lead a sentence is held back by.
    pace: Cell<Pace>,
}

impl Speaker<'_> {
    fn speak_all(&self, queue: &Receiver<Say>) {
        let out = self.out;
        for say in queue {
            if self.cancel.is_canceled() {
                out.done();
                continue;
            }
            if say.generation != out.generation() {
                // queued before a barge or a clear
                out.event(&json!({"type": "say.done", "id": say.id, "interrupted": true, "audio_ms": 0}));
                out.done();
                continue;
            }
            let ended = match self.voices.check_quota() {
                Ok(()) => {
                    out.saying(Some(say.id.clone()));
                    let ended = self.speak_one(&say);
                    out.saying(None);
                    ended
                }
                Err(error) => {
                    json!({"type": "say.error", "id": say.id, "error": error.code, "message": error.message})
                }
            };
            out.event(&ended);
            out.done();
        }
    }

    /// Waits while more than [`Speaker::ahead`] of audio sent has not played: false when the say became stale or the
    /// session ended meanwhile.
    fn wait_for_room(&self, generation: u64) -> bool {
        loop {
            if self.cancel.is_canceled() || self.out.generation() != generation {
                return false;
            }
            let ahead = self.out.ahead();
            if ahead <= self.ahead {
                return true;
            }
            std::thread::sleep((ahead - self.ahead).min(PACE_POLL));
        }
    }

    /// One say spoken: the event that ends it (`say.done` or `say.error`).
    fn speak_one(&self, say: &Say) -> Json {
        let (out, cancel, options) = (self.out, self.cancel, self.options);
        let id = &say.id;
        let generation = say.generation;
        let mut carry: Vec<i16> = Vec::with_capacity(OUT_FRAME * 8);
        let mut interrupted = false;
        let mut progress = Progress::default();
        // one frame out: false when the say is stale (a barge or a clear) or the bridge is gone
        let send = |frame: &[i16], progress: &mut Progress| -> bool {
            let Some(at_ms) = out.audio(generation, frame) else {
                return false;
            };
            progress.frames += 1;
            if progress.frames == 1 {
                let latency = u64::try_from(say.received.elapsed().as_millis()).unwrap_or(u64::MAX);
                let mut event = json!({"type": "say.first_audio", "id": id, "from_ms": at_ms, "latency_ms": latency});
                if say.own {
                    event["text"] = json!(say.text);
                }
                out.say_event(generation, &event);
            }
            if let Some(cues) = progress.visemes.push(at_ms, frame) {
                out.say_event(generation, &visemes_event(id, &cues));
            }
            true
        };
        let parts = sentences(&say.text);
        // the characters of the say from each sentence on: what its lead covers
        let mut remaining: usize = parts.iter().map(|part| part.chars().count()).sum();
        for sentence in parts {
            // between sentences, never inside one: the audio ahead of the play stays under the bound
            if !self.wait_for_room(generation) {
                interrupted = true;
                break;
            }
            let speech = Speech {
                text: &sentence,
                voice: say.voice.as_deref().or(options.voice.as_deref()),
                language: say.language.as_deref().or(options.language.as_deref()),
                speed: say.speed.or(options.speed),
            };
            let call = Call::new(Some(Instant::now() + SENTENCE_TIMEOUT), Some(cancel));
            let pace = self.pace.get();
            let chars = sentence.chars().count();
            // the lead covers the rest of the say, so its later sentences follow without a silence, within the bound of
            // audio sent ahead
            let rest = remaining;
            let lead = |rtf: f64| pace.lead(rtf, rest).min(self.ahead);
            remaining = remaining.saturating_sub(chars);
            // the sentence's frames: held at its start while the lead is not made, then sent as they come
            let mut held: Vec<Vec<i16>> = Vec::new();
            let mut holding = pace.rtf.is_none_or(|rtf| rtf > 1.0);
            // the first push's time and the frames it gave: the speed is the time since over the audio made since
            let mut first: Option<(Instant, u64)> = None;
            let mut made: u64 = 0;
            let measured = |first: Option<(Instant, u64)>, made: u64| {
                let (at, base) = first?;
                let since = made.saturating_sub(base);
                (since >= PACE_FRAMES).then(|| at.elapsed().as_secs_f64() / (since as f64 * FRAME_MS as f64 / 1000.0))
            };
            let spoken = self.voices.speak(
                &speech,
                &mut |pcm: &[f32]| {
                    carry.extend(pcm.iter().map(|sample| to_i16(*sample)));
                    if first.is_none() {
                        first = Some((Instant::now(), made + (carry.len() / OUT_FRAME) as u64));
                    }
                    while carry.len() >= OUT_FRAME {
                        let frame: Vec<i16> = carry.drain(..OUT_FRAME).collect();
                        made += 1;
                        if holding {
                            held.push(frame);
                        } else if !send(&frame, &mut progress) {
                            interrupted = true;
                            return false;
                        }
                    }
                    if holding {
                        if out.generation() != generation {
                            interrupted = true;
                            return false;
                        }
                        // once a push, when its frames are all in: the measure counts whole pushes
                        let ready = measured(first, made).or(pace.rtf).is_some_and(|rtf| {
                            out.ahead() + Duration::from_millis(held.len() as u64 * FRAME_MS) >= lead(rtf)
                        });
                        if ready {
                            holding = false;
                            for frame in held.drain(..) {
                                if !send(&frame, &mut progress) {
                                    interrupted = true;
                                    return false;
                                }
                            }
                        }
                    }
                    true
                },
                &call,
            );
            if interrupted || cancel.is_canceled() {
                interrupted = true;
                break;
            }
            // what was held to the sentence's end goes out now
            for frame in held.drain(..) {
                if !send(&frame, &mut progress) {
                    interrupted = true;
                    break;
                }
            }
            if interrupted {
                break;
            }
            let audio = Duration::from_millis(made * FRAME_MS);
            self.pace.set(pace.after(measured(first, made), audio, chars));
            if let Err(error) = spoken {
                tracing::warn!("the built-in call agent worker did not speak a sentence: {error}");
                return json!({"type": "say.error", "id": id, "error": error.code, "message": error.message});
            }
        }
        if !interrupted && !carry.is_empty() {
            carry.resize(OUT_FRAME, 0);
            let frame = std::mem::take(&mut carry);
            interrupted = !send(&frame, &mut progress);
        }
        if !interrupted {
            if let Some(cues) = progress.visemes.flush() {
                out.say_event(generation, &visemes_event(id, &cues));
            }
        }
        let audio_ms = progress.frames * FRAME_MS;
        json!({"type": "say.done", "id": id, "interrupted": interrupted, "audio_ms": audio_ms})
    }
}

/// What a say has sent so far.
#[derive(Default)]
struct Progress {
    frames: u64,
    visemes: Visemes,
}

fn visemes_event(id: &Json, cues: &[(u64, &'static str)]) -> Json {
    let from = cues.first().map_or(0, |cue| cue.0);
    let cues: Vec<Json> = cues.iter().map(|(at, shape)| json!([at, shape])).collect();
    json!({"type": "say.visemes", "id": id, "from_ms": from, "cues": cues})
}

/// The mouth shape of a 20 ms frame by its energy, in the letters of Rhubarb Lip Sync's basic shapes: `X` at rest
/// (silence), `B` nearly closed, `C` open, `D` wide open.
pub(crate) fn shape(frame: &[i16]) -> &'static str {
    let level = level_dbov(frame);
    if level < -45.0 {
        "X"
    } else if level < -32.0 {
        "B"
    } else if level < -22.0 {
        "C"
    } else {
        "D"
    }
}

/// The cues of a say since its last `say.visemes`.
#[derive(Default)]
pub(crate) struct Visemes {
    cues: Vec<(u64, &'static str)>,
    frames: usize,
}

impl Visemes {
    /// A frame at `at_ms` on the out clock: the cues to send when [`VISEME_FRAMES`] frames have gathered.
    pub(crate) fn push(&mut self, at_ms: u64, frame: &[i16]) -> Option<Vec<(u64, &'static str)>> {
        let shape = shape(frame);
        if self.cues.last().is_none_or(|last| last.1 != shape) {
            self.cues.push((at_ms, shape));
        }
        self.frames += 1;
        if self.frames >= VISEME_FRAMES {
            self.flush()
        } else {
            None
        }
    }

    /// The cues gathered, if any.
    pub(crate) fn flush(&mut self) -> Option<Vec<(u64, &'static str)>> {
        self.frames = 0;
        (!self.cues.is_empty()).then(|| std::mem::take(&mut self.cues))
    }
}

/// Whether `ch` ends a sentence wherever it is (the full-width marks of Chinese and Japanese).
fn ends_alone(ch: char) -> bool {
    matches!(ch, '。' | '！' | '？' | '…')
}

/// Whether `ch` closes a quote or a bracket, which stays with the sentence it ends.
fn closes(ch: char) -> bool {
    matches!(ch, '"' | '\'' | ')' | ']' | '”' | '’' | '」')
}

/// `text` cut into sentences: after `.`, `!` or `?` before a space, after a full-width mark, and at a line break; a
/// sentence over [`MAX_SENTENCE_CHARS`] is cut again at its last comma, semicolon or colon, else its last space, else
/// at the length. Blank pieces are left out.
pub(crate) fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\n' || ch == '\r' {
            push_sentence(&mut out, &mut current);
            continue;
        }
        current.push(ch);
        let next_ends = chars.peek().is_none_or(|next| next.is_whitespace() || closes(*next));
        if ends_alone(ch) || (matches!(ch, '.' | '!' | '?') && next_ends) {
            // closing quotes and brackets stay with their sentence
            while let Some(&next) = chars.peek() {
                if closes(next) {
                    current.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            push_sentence(&mut out, &mut current);
        }
    }
    push_sentence(&mut out, &mut current);
    out
}

/// The sentence so far, cut to [`MAX_SENTENCE_CHARS`] pieces, onto `out`.
fn push_sentence(out: &mut Vec<String>, current: &mut String) {
    let mut rest = std::mem::take(current).trim().to_string();
    while rest.chars().count() > MAX_SENTENCE_CHARS {
        let cut_at = rest
            .char_indices()
            .nth(MAX_SENTENCE_CHARS)
            .map_or(rest.len(), |(at, _)| at);
        let head = &rest[..cut_at];
        let cut = head
            .rfind([',', ';', ':', '，', '；'])
            .map(|at| at + head[at..].chars().next().map_or(1, char::len_utf8))
            .or_else(|| head.rfind(char::is_whitespace))
            .filter(|at| *at > 0)
            .unwrap_or(cut_at);
        let (piece, tail) = rest.split_at(cut);
        let piece = piece.trim();
        if !piece.is_empty() {
            out.push(piece.to_string());
        }
        rest = tail.trim().to_string();
    }
    if !rest.is_empty() {
        out.push(rest);
    }
}
