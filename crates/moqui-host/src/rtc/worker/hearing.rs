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

//! The worker's hearing thread (plans/archive/Machine-Learning.md §2.7): each turn the session announces is streamed to
//! speech to text as it comes (about 100 ms a push) and finished at its end, off the session's thread, so a slow model
//! never holds the bridge's frames.
//!
//! - `turn.final {text, language, start_ms, end_ms, took_ms}`: the turn's words; `took_ms` from the turn's end (the
//!   pause that closed it) to its text;
//! - `ignored {reason: "noText", start_ms, end_ms}` when the model heard no words, `ignored {reason: "failed", error,
//!   message, start_ms, end_ms}` when it failed (logged). The next turn opens a stream of its own.
//!
//! Each turn's calls end by [`TURN_DEADLINE`] after it opened, and at once when the session ends. The principal's
//! quota is checked as a turn opens (`ignored` `failed` with `error` `quotaExceeded`). Pushes that wait while the model
//! is busy are joined into one, so a slow model hears the backlog at once rather than falling further behind; past
//! [`MAX_WAITING`] of audio waiting, the turn that goes on is let go (`ignored` `failed` with `error` `overloaded`). A panic
//! here ends the session (`session.error` `failed`).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_core::llm_hooks::SpeechError;
use moqui_llm::local::{Call, TranscribeStream};
use moqui_llm::provider::CancelToken;
use serde_json::json;

use super::speech::{speech_error, Voices};
use super::{Options, Out, IN_RATE, MAX_TURN};

/// How long a turn's calls may take from its opening: the longest turn and half a minute to finish it.
const TURN_DEADLINE: Duration = Duration::from_secs(MAX_TURN.as_secs() + 30);

/// The most audio that waits for a busy model, in samples: the longest turn, and a second for the lead it starts with.
const MAX_WAITING: usize = (MAX_TURN.as_secs() as usize + 1) * IN_RATE as usize;

/// What the session sends the hearing thread.
enum HearCmd {
    /// A turn is announced.
    Open,
    /// More of the turn's audio, 16 kHz in -1..1.
    Push(Vec<f32>),
    /// The turn's audio from here on is dropped, as too much waits: the turn fails.
    Lost,
    /// The speaker paused: the text of what was pushed, worked out now, so the turn's `Finish` has nothing left to do.
    Partial,
    /// The turn ended, at `at`, its times on the heard clock.
    Finish { start_ms: u64, end_ms: u64, at: Instant },
}

/// The session's way to its hearing thread, which ends when this is dropped. A thread that ended takes nothing more: the
/// session ends then.
pub(super) struct Hearing {
    commands: Sender<HearCmd>,
    /// The samples pushed that the thread has not taken yet.
    waiting: Arc<AtomicUsize>,
    /// The turn's audio is dropped from here on.
    lost: bool,
}

impl Hearing {
    /// A turn is announced.
    pub(super) fn open(&mut self) {
        self.lost = false;
        let _ = self.commands.send(HearCmd::Open);
    }

    /// More of the turn's audio, 16 kHz in -1..1, dropped with the rest of the turn past [`MAX_WAITING`].
    pub(super) fn push(&mut self, pcm: Vec<f32>) {
        if self.lost {
            return;
        }
        if self.waiting.load(Ordering::Relaxed) + pcm.len() > MAX_WAITING {
            self.lost = true;
            let _ = self.commands.send(HearCmd::Lost);
            return;
        }
        self.waiting.fetch_add(pcm.len(), Ordering::Relaxed);
        let _ = self.commands.send(HearCmd::Push(pcm));
    }

    /// The speaker paused: the turn's text is worked out now.
    pub(super) fn partial(&mut self) {
        let _ = self.commands.send(HearCmd::Partial);
    }

    /// The turn ended, now, its times on the heard clock.
    pub(super) fn finish(&mut self, start_ms: u64, end_ms: u64) {
        let _ = self.commands.send(HearCmd::Finish {
            start_ms,
            end_ms,
            at: Instant::now(),
        });
    }
}

/// Starts the hearing thread: the way to it, and the thread.
///
/// # Errors
///
/// `failed` when the thread did not start.
pub(super) fn spawn(
    voices: Arc<dyn Voices>,
    out: Arc<Out>,
    cancel: CancelToken,
    options: &Options,
) -> Result<(Hearing, JoinHandle<()>), SpeechError> {
    let (commands, inbox) = mpsc::channel();
    let waiting = Arc::new(AtomicUsize::new(0));
    let taken = Arc::clone(&waiting);
    let language = options.language.clone();
    let thread = std::thread::Builder::new()
        .name("moqui-rtc-agent-hear".to_string())
        .spawn(move || {
            let heard = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                hear_all(&inbox, &taken, &*voices, &out, &cancel, language.as_deref());
            }));
            if heard.is_err() {
                // the session cannot hear any more: it ends, rather than taking turns it never answers
                tracing::error!("the built-in call agent worker's hearing thread panicked; the session ends");
                out.event(&json!({"type": "session.error", "error": "failed",
                    "message": "the built-in worker's hearing failed"}));
            }
        })
        .map_err(|err| SpeechError::new("failed", format!("the hearing thread did not start: {err}")))?;
    let hearing = Hearing {
        commands,
        waiting,
        lost: false,
    };
    Ok((hearing, thread))
}

/// A turn's stream, or why it has none.
enum Stream {
    None,
    Open(Box<dyn TranscribeStream>, Instant),
    Failed(SpeechError),
}

fn hear_all(
    inbox: &Receiver<HearCmd>,
    waiting: &AtomicUsize,
    voices: &dyn Voices,
    out: &Out,
    cancel: &CancelToken,
    language: Option<&str>,
) {
    let mut stream = Stream::None;
    let mut next: Option<HearCmd> = None;
    loop {
        let Some(command) = next.take().or_else(|| inbox.recv().ok()) else {
            return;
        };
        if cancel.is_canceled() {
            return;
        }
        match command {
            HearCmd::Open => {
                let opened = Instant::now();
                let call = Call::new(Some(opened + TURN_DEADLINE), Some(cancel));
                stream = match voices.check_quota().and_then(|()| voices.open_hearing(language, &call)) {
                    Ok(open) => Stream::Open(open, opened),
                    Err(error) => Stream::Failed(error),
                };
            }
            HearCmd::Push(mut pcm) => {
                // a slow model's backlog goes as one push: the pushes waiting are joined, up to the next command
                while let Ok(more) = inbox.try_recv() {
                    match more {
                        HearCmd::Push(more) => pcm.extend(more),
                        other => {
                            next = Some(other);
                            break;
                        }
                    }
                }
                waiting.fetch_sub(pcm.len(), Ordering::Relaxed);
                if let Stream::Open(open, opened) = &mut stream {
                    let call = Call::new(Some(*opened + TURN_DEADLINE), Some(cancel));
                    if let Err(error) = open.push(&pcm, &call) {
                        stream = Stream::Failed(speech_error(&error));
                    }
                }
            }
            HearCmd::Lost => {
                if let Stream::Open(..) = stream {
                    stream = Stream::Failed(SpeechError::new("overloaded", "the model is behind what was said"));
                }
            }
            HearCmd::Partial => {
                if let Stream::Open(open, opened) = &mut stream {
                    let call = Call::new(Some(*opened + TURN_DEADLINE), Some(cancel));
                    if let Err(error) = open.partial(&call) {
                        stream = Stream::Failed(speech_error(&error));
                    }
                }
            }
            HearCmd::Finish { start_ms, end_ms, at } => {
                let heard = match std::mem::replace(&mut stream, Stream::None) {
                    Stream::Open(open, opened) => {
                        let call = Call::new(Some(opened + TURN_DEADLINE), Some(cancel));
                        open.finish(&call).map_err(|error| speech_error(&error))
                    }
                    Stream::Failed(error) => Err(error),
                    Stream::None => continue,
                };
                if cancel.is_canceled() {
                    return;
                }
                let event = match heard {
                    Ok(transcript) => {
                        let text = transcript.text();
                        if text.trim().is_empty() {
                            json!({"type": "ignored", "reason": "noText", "start_ms": start_ms, "end_ms": end_ms})
                        } else {
                            let took = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
                            json!({"type": "turn.final", "text": text.trim(), "language": transcript.language,
                                "start_ms": start_ms, "end_ms": end_ms, "took_ms": took})
                        }
                    }
                    Err(error) => {
                        tracing::warn!("the built-in call agent worker did not hear a turn: {error}");
                        json!({"type": "ignored", "reason": "failed", "error": error.code, "message": error.message,
                            "start_ms": start_ms, "end_ms": end_ms})
                    }
                };
                out.event(&event);
            }
        }
    }
}
