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

//! The stretches of speech in a recording, by level (plans/archive/Machine-Learning.md §2.9): a transcript of a
//! recording or a file sends each stretch to speech to text on its own and puts its words at the stretch's time, so the
//! turns of several tracks merge by when they were said. The rule is the live captions' gate (moqui-host
//! `rtc/voice.rs`), on a whole recording at once:
//!
//! - a 20 ms frame at [`SPEECH_DBOV`] or louder (RMS) is speech; the first one opens a stretch, which starts
//!   [`PRE_ROLL`] before it (a soft first sound is quieter than the gate);
//! - a pause of [`PAUSE`] ends it, with [`TAIL`] of the pause kept; so does the longest length asked for (a long
//!   monologue is cut and goes on in the next stretch);
//! - a stretch with less than [`MIN_SPEECH`] of speech is dropped (a cough, a click).

use std::time::Duration;

use crate::{level_dbov, FRAME_MS};

/// A frame this loud or louder (RMS, dBov) is speech: the captions' gate.
pub const SPEECH_DBOV: f32 = -50.0;
/// A pause this long ends a stretch.
pub const PAUSE: Duration = Duration::from_millis(600);
/// A stretch with less speech than this is dropped.
pub const MIN_SPEECH: Duration = Duration::from_millis(300);
/// The audio before the first frame of speech a stretch starts with.
pub const PRE_ROLL: Duration = Duration::from_millis(200);
/// The audio after the last frame of speech a stretch keeps.
pub const TAIL: Duration = Duration::from_millis(200);

/// One stretch of speech: its samples, from `start` to `end` (exclusive), in the audio given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stretch {
    pub start: usize,
    pub end: usize,
}

impl Stretch {
    /// Its start in milliseconds at `rate`.
    pub fn start_ms(&self, rate: u32) -> u64 {
        self.start as u64 * 1_000 / u64::from(rate.max(1))
    }

    /// Its end in milliseconds at `rate`.
    pub fn end_ms(&self, rate: u32) -> u64 {
        self.end as u64 * 1_000 / u64::from(rate.max(1))
    }
}

/// The stretches of speech in `pcm` (mono at `rate`), in order, none longer than `longest`.
pub fn speech_stretches(pcm: &[i16], rate: u32, longest: Duration) -> Vec<Stretch> {
    let frame = (rate as usize * FRAME_MS as usize / 1_000).max(1);
    let samples_of = |duration: Duration| (duration.as_millis() as usize * rate as usize / 1_000).max(1);
    let (pause, min_speech, pre_roll, tail) = (
        samples_of(PAUSE),
        samples_of(MIN_SPEECH),
        samples_of(PRE_ROLL),
        samples_of(TAIL),
    );
    let longest = samples_of(longest).max(frame);
    let mut out = Vec::new();
    // the open stretch: where it starts, the end of its last frame of speech, and its speech
    let mut open: Option<(usize, usize, usize)> = None;
    let close = |out: &mut Vec<Stretch>, start: usize, speech: usize, end: usize| {
        if speech >= min_speech {
            out.push(Stretch { start, end });
        }
    };
    // where the last stretch ended: the next one's pre-roll never reaches back past it
    let mut floor = 0;
    let mut at = 0;
    while at < pcm.len() {
        let end = (at + frame).min(pcm.len());
        let voiced = level_dbov(&pcm[at..end]) >= SPEECH_DBOV;
        match open.as_mut() {
            None if voiced => open = Some((at.saturating_sub(pre_roll).max(floor), end, end - at)),
            None => {}
            Some((start, last, speech)) => {
                if voiced {
                    *last = end;
                    *speech += end - at;
                }
                let (start, last, speech) = (*start, *last, *speech);
                if end - start >= longest {
                    // cut at the longest: what follows opens the next stretch if it is speech
                    close(&mut out, start, speech, end);
                    floor = end;
                    open = None;
                } else if !voiced && end - last >= pause {
                    floor = (last + tail).min(pcm.len());
                    close(&mut out, start, speech, floor);
                    open = None;
                }
            }
        }
        at = end;
    }
    if let Some((start, last, speech)) = open {
        close(&mut out, start, speech, (last + tail).min(pcm.len()));
    }
    out
}

#[cfg(test)]
#[path = "stretches_tests.rs"]
mod tests;
