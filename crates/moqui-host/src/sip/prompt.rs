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

//! A call's notices to a phone leg (docs/interfaces/SIP.md, "Notices"): what a browser sees as an `rtc` frame (the
//! recording, captions, a kept transcript, Assist listening) a phone hears as a prompt. The voice services ask for one with `send#SipControl` (action
//! `prompt`, from `VoiceServices.notify#PhoneLeg`); each is a tone pattern of its own, then the deployment's recorded
//! audio when a setting names a WAV file (`calls/recording@prompt-audio`, `calls/captions@prompt-audio`,
//! `calls/transcript@prompt-audio`, `calls/assist@prompt-audio`), else its text spoken (`calls/recording@prompt-text`,
//! `calls/captions@prompt-text`, `calls/transcript@prompt-text`, `calls/assist@prompt-text`).
//!
//! **Prompts from text** (plans/archive/Machine-Learning.md §2.6): [`text_audio`] speaks a text by the model bound to
//! `speak` into the 48 kHz WAV the engine plays, through `moqui_core::service::speech::text_prompt`, which keeps it
//! under
//! `runtime/tmp/speech-prompts` by text, voice (`calls@prompt-voice`) and model version, so it is spoken once and again
//! only when the model or voice changes. A text that cannot be spoken (nothing bound, a model not downloaded, a
//! failure) is logged and the prompt plays as it would without it: never a broken call. Nothing bound to `speak` is
//! a deployment's choice, so it is a warning once and then debug ([`unspoken_is_warned`]); the others warn each time.
//! A notice's text is localized first ([`notice_text`]): a phone leg has no locale, so the server's default.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::leg::Prompt;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::edge::owner::{self, Owner};

/// The rate prompts play at.
const RATE: u32 = 48_000;
/// The longest prompt audio played; longer is cut.
const MAX_AUDIO_SECONDS: usize = 60;
/// The silence between a notice's tones and its audio.
const GAP_MILLIS: u32 = 300;

/// What a phone leg is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Notice {
    /// The call is recorded: one 1400 Hz tone.
    Recording,
    /// The call is recorded and each leg must acknowledge: the 1400 Hz tone twice, asking for 1.
    RecordingAck,
    /// Captions are on: two rising tones.
    Captions,
    /// A host keeps a transcript of the call (plans/archive/Machine-Learning.md §2.9): one 1100 Hz tone.
    Transcript,
    /// A transcript is kept and each leg must acknowledge: the 1100 Hz tone twice, asking for 1.
    TranscriptAck,
    /// Assist listens in the call (plans/archive/Machine-Learning.md §2.8): three rising tones.
    Assist,
}

impl Notice {
    /// The notice of a `prompt` control's `notice`; none or another is the plain recording tone.
    pub(crate) fn from_code(code: &str) -> Notice {
        match code {
            "recordingAck" => Notice::RecordingAck,
            "captions" => Notice::Captions,
            "transcript" => Notice::Transcript,
            "transcriptAck" => Notice::TranscriptAck,
            "assist" => Notice::Assist,
            _ => Notice::Recording,
        }
    }

    /// Its tone pattern: (Hz, milliseconds), 0 Hz a silence.
    pub(crate) fn tones(self) -> &'static [(f64, u32)] {
        match self {
            Notice::Recording => &[(1400.0, 400)],
            Notice::RecordingAck => &[(1400.0, 400), (0.0, 200), (1400.0, 400)],
            Notice::Captions => &[(900.0, 250), (0.0, 150), (1200.0, 250)],
            Notice::Transcript => &[(1100.0, 400)],
            Notice::TranscriptAck => &[(1100.0, 400), (0.0, 200), (1100.0, 400)],
            Notice::Assist => &[(900.0, 200), (0.0, 100), (1200.0, 200), (0.0, 100), (1500.0, 200)],
        }
    }

    /// The property that names its recorded audio.
    pub(crate) fn audio_property(self) -> &'static str {
        match self {
            Notice::Recording | Notice::RecordingAck => "calls/recording@prompt-audio",
            Notice::Captions => "calls/captions@prompt-audio",
            Notice::Transcript | Notice::TranscriptAck => "calls/transcript@prompt-audio",
            Notice::Assist => "calls/assist@prompt-audio",
        }
    }

    /// The setting of its text, spoken when it has no recorded audio.
    pub(crate) fn text_property(self) -> &'static str {
        match self {
            Notice::Recording | Notice::RecordingAck => "calls/recording@prompt-text",
            Notice::Captions => "calls/captions@prompt-text",
            Notice::Transcript | Notice::TranscriptAck => "calls/transcript@prompt-text",
            Notice::Assist => "calls/assist@prompt-text",
        }
    }
}

pub(crate) fn tone(hz: f64, millis: u32, out: &mut Vec<i16>) {
    let n = millis as usize * (RATE as usize / 1000);
    if hz <= 0.0 {
        out.resize(out.len() + n, 0);
        return;
    }
    out.extend((0..n).map(|i| (6000.0 * (2.0 * std::f64::consts::PI * hz * i as f64 / f64::from(RATE)).sin()) as i16));
}

/// The notice's prompt: its tones, then `audio` (48 kHz mono) after a short silence.
pub(crate) fn notice_prompt(notice: Notice, audio: Option<&[i16]>) -> Prompt {
    let mut out = Vec::new();
    for (hz, millis) in notice.tones() {
        tone(*hz, *millis, &mut out);
    }
    if let Some(audio) = audio.filter(|a| !a.is_empty()) {
        tone(0.0, GAP_MILLIS, &mut out);
        out.extend_from_slice(audio);
    }
    Prompt(Arc::from(out))
}

/// A WAV file's audio as 48 kHz mono: 16-bit PCM, mono or stereo (mixed down), 8 to 48 kHz, at most a minute
/// (moqui-audio's reader, plans/archive/Machine-Learning.md §2.1.1).
pub(crate) fn wav_pcm48(bytes: &[u8]) -> Result<Vec<i16>, String> {
    moqui_audio::wav::read_48k(bytes, MAX_AUDIO_SECONDS)
}

/// How long a live call waits for a text to be spoken when `calls@prompt-speak-seconds` does not say.
const SPEAK_SECONDS: u64 = 15;

/// `text` spoken as a prompt (48 kHz mono, at most `max_seconds`), on this blocking thread in an execution context of
/// its own: from the prompt cache, else spoken now by the model bound to `speak`, within `calls@prompt-speak-seconds`
/// (15 by default). A live call never waits for another: a prompt being spoken for another call, or one that failed in
/// the last few minutes, answers at once. `user_id` is whom the speaking counts against (a box owner's greeting); none
/// is the framework's own (an admin's menu text). `owner` is whose call hears it, the scope it is spoken in
/// ([`moqui_core::edge::owner`]). `None` when it cannot be spoken (logged as a warning): the caller
/// plays its tones or recording instead.
pub(crate) fn text_audio(
    factory: &Arc<ExecutionContextFactory>,
    owner: Owner,
    text: &str,
    max_seconds: usize,
    user_id: Option<&str>,
    purpose: &str,
) -> Option<Vec<i16>> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let context = factory.new_context();
    let _entered = context.enter();
    let seconds = moqui_core::context::conf_env::setting("calls@prompt-speak-seconds")
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|seconds| *seconds > 0)
        .unwrap_or(SPEAK_SECONDS)
        .min(120);
    let request = moqui_core::service::speech::PromptRequest {
        text,
        user_id: user_id.filter(|id| !id.is_empty()),
        purpose,
        timeout: Some(std::time::Duration::from_secs(seconds)),
        max_seconds: Some(u32::try_from(max_seconds).unwrap_or(u32::MAX)),
        wait: false,
        ..Default::default()
    };
    let spoken = owner::with(owner, || moqui_core::service::speech::text_prompt(factory, &request))
        .map_err(|error| (error.code, error.to_string()))
        .and_then(|prompt| moqui_audio::wav::read_48k(&prompt.wav, max_seconds).map_err(|error| ("failed", error)));
    match spoken {
        Ok(pcm) if !pcm.is_empty() => Some(pcm),
        Ok(_) => None,
        Err((code, error)) if unspoken_is_warned(code, &UNBOUND_WARNED) => {
            tracing::warn!("SIP: a prompt's text ({purpose}) was not spoken, it plays without it: {error}");
            None
        }
        Err((_, error)) => {
            tracing::debug!("SIP: a prompt's text ({purpose}) was not spoken, it plays without it: {error}");
            None
        }
    }
}

/// Whether nothing bound to `speak` was warned of in this process.
static UNBOUND_WARNED: AtomicBool = AtomicBool::new(false);

/// Whether a text not spoken for the reason `code` is a warning: every failure, but nothing bound to `speak`
/// (`notConfigured`, or `notBuiltIn` in a binary without the agent runtime) once per process (`warned`), as that is a
/// deployment that plays its notices' tones alone, on every call.
pub(crate) fn unspoken_is_warned(code: &str, warned: &AtomicBool) -> bool {
    if matches!(code, "notConfigured" | "notBuiltIn") {
        return !warned.swap(true, Ordering::Relaxed);
    }
    true
}

/// A notice's text as a phone leg hears it: localized (a `LocalizedMessage`) in the server's default locale, as a phone
/// leg has no locale of its own; the browser's notice is the same words in the user's.
pub(crate) fn notice_text(factory: &Arc<ExecutionContextFactory>, text: &str) -> String {
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::l10n::localize(text.trim()).unwrap_or_else(|_| text.trim().to_string())
}
