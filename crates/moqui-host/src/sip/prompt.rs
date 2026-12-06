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
//! recording, captions) a phone hears as a prompt. The voice services ask for one with `send#SipControl` (action
//! `prompt`, from `VoiceServices.notify#PhoneLeg`); each is a tone pattern of its own, then the deployment's recorded
//! audio when a property names a WAV file (`calls/recording@prompt-audio`, `calls/captions@prompt-audio`).

use std::sync::Arc;

use super::leg::Prompt;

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
}

impl Notice {
    /// The notice of a `prompt` control's `notice`; none or another is the plain recording tone.
    pub(crate) fn from_code(code: &str) -> Notice {
        match code {
            "recordingAck" => Notice::RecordingAck,
            "captions" => Notice::Captions,
            _ => Notice::Recording,
        }
    }

    /// Its tone pattern: (Hz, milliseconds), 0 Hz a silence.
    pub(crate) fn tones(self) -> &'static [(f64, u32)] {
        match self {
            Notice::Recording => &[(1400.0, 400)],
            Notice::RecordingAck => &[(1400.0, 400), (0.0, 200), (1400.0, 400)],
            Notice::Captions => &[(900.0, 250), (0.0, 150), (1200.0, 250)],
        }
    }

    /// The property that names its recorded audio.
    pub(crate) fn audio_property(self) -> &'static str {
        match self {
            Notice::Recording | Notice::RecordingAck => "calls/recording@prompt-audio",
            Notice::Captions => "calls/captions@prompt-audio",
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
/// (moqui-audio's reader, plans/Machine-Learning.md §2.1.1).
pub(crate) fn wav_pcm48(bytes: &[u8]) -> Result<Vec<i16>, String> {
    moqui_audio::wav::read_48k(bytes, MAX_AUDIO_SECONDS)
}
