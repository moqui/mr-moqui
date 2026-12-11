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
//! is busy are joined into one, so a slow model hears the backlog at once rather than falling further behind. A panic
//! here ends the session (`session.error` `failed`).

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_core::llm_hooks::SpeechError;
use moqui_llm::local::{Call, TranscribeStream};
use moqui_llm::provider::CancelToken;
use serde_json::json;

use super::speech::{speech_error, Voices};
use super::{Options, Out, MAX_TURN};

/// How long a turn's calls may take from its opening: the longest turn and half a minute to finish it.
const TURN_DEADLINE: Duration = Duration::from_secs(MAX_TURN.as_secs() + 30);

/// What the session sends the hearing thread.
pub(super) enum HearCmd {
    /// A turn is announced.
    Open,
    /// More of the turn's audio, 16 kHz in -1..1.
    Push(Vec<f32>),
    /// The speaker paused: the text of what was pushed, worked out now, so the turn's `Finish` has nothing left to do.
    Partial,
    /// The turn ended, at `at`, its times on the heard clock.
    Finish { start_ms: u64, end_ms: u64, at: Instant },
}

/// Starts the hearing thread: its commands, and the thread.
///
/// # Errors
///
/// `failed` when the thread did not start.
pub(super) fn spawn(
    voices: Arc<dyn Voices>,
    out: Arc<Out>,
    cancel: CancelToken,
    options: &Options,
) -> Result<(Sender<HearCmd>, JoinHandle<()>), SpeechError> {
    let (commands, inbox) = mpsc::channel();
    let language = options.language.clone();
    let thread = std::thread::Builder::new()
        .name("moqui-rtc-agent-hear".to_string())
        .spawn(move || {
            let heard = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                hear_all(&inbox, &*voices, &out, &cancel, language.as_deref());
            }));
            if heard.is_err() {
                // the session cannot hear any more: it ends, rather than taking turns it never answers
                tracing::error!("the built-in call agent worker's hearing thread panicked; the session ends");
                out.event(&json!({"type": "session.error", "error": "failed",
                    "message": "the built-in worker's hearing failed"}));
            }
        })
        .map_err(|err| SpeechError::new("failed", format!("the hearing thread did not start: {err}")))?;
    Ok((commands, thread))
}

/// A turn's stream, or why it has none.
enum Stream {
    None,
    Open(Box<dyn TranscribeStream>, Instant),
    Failed(SpeechError),
}

fn hear_all(inbox: &Receiver<HearCmd>, voices: &dyn Voices, out: &Out, cancel: &CancelToken, language: Option<&str>) {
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
                if let Stream::Open(open, opened) = &mut stream {
                    let call = Call::new(Some(*opened + TURN_DEADLINE), Some(cancel));
                    if let Err(error) = open.push(&pcm, &call) {
                        stream = Stream::Failed(speech_error(&error));
                    }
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
