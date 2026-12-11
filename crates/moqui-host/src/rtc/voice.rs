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

//! Voice activity by level (plans/archive/Machine-Learning.md §2.3 "Voice activity", §2.7): the gate captions cut their
//! chunks by and the built-in speech worker finds turns and barge-in by, native, with no model.
//!
//! - [`Gate`] takes one 20 ms frame at a time: a frame at [`SPEECH_DBOV`] or louder (RMS) is speech; the first one
//!   opens the gate, and it counts the frames, the speech and the pause since the last speech until it is closed, by a
//!   pause of [`PAUSE`] ([`Gate::paused`]) or by its user (a longest chunk or turn). A stretch with less than
//!   [`MIN_SPEECH`] of speech is not enough ([`Closed::enough`]): a cough, a click.
//! - [`Chunker`] is captions' use of it ([`super::captions`]): one leg's 48 kHz audio cut into chunks of speech at
//!   16 kHz, at a pause or at the longest chunk; a [`Chunk`] says which, since what a speaker said runs over chunks cut
//!   at the longest length until one that ends at a pause (Assist in calls joins them into a request,
//!   plans/archive/Machine-Learning.md §2.8). After a chunk cut at the longest length, the speaker's end still comes:
//!   with the next chunk that ends at a pause, or, when what follows is silence or too short to be a chunk, as an end
//!   with no samples once the gate has been closed for [`PAUSE`] (or the leg leaves), so a request never waits for the
//!   speaker's next words.
//! - A chunk or turn starts [`PRE_ROLL`] before the frame that opened the gate: a soft first sound (the "p" of "Pip, …")
//!   is quieter than the gate and would be cut off, and speech to text then hears another word ("Hip"), which loses
//!   a wake word most of all (docs/ai/Assist.md "The assistant's name").
//!
//! The worker ([`super::worker`]) gates the 16 kHz audio the bridge sends it with the same [`Gate`].

use std::time::Duration;

use moqui_rtc::audio::resample::Resampler;
use moqui_rtc::audio::{level_dbov, FRAME, FRAME_MS};

/// A frame this loud or louder (RMS, dBov) is speech.
pub(crate) const SPEECH_DBOV: f32 = -50.0;
/// A pause this long ends a chunk or a turn.
pub(crate) const PAUSE: Duration = Duration::from_millis(600);
/// A chunk or turn with less speech than this is dropped (a cough, a click).
pub(crate) const MIN_SPEECH: Duration = Duration::from_millis(300);
/// The rate speech goes to speech to text at.
pub(crate) const SPEECH_RATE: u32 = 16_000;
/// The audio before the gate opened that a chunk or turn starts with.
pub(crate) const PRE_ROLL: Duration = Duration::from_millis(200);
/// [`PRE_ROLL`] in samples at [`SPEECH_RATE`].
pub(crate) const PRE_ROLL_SAMPLES: usize = PRE_ROLL.as_millis() as usize * SPEECH_RATE as usize / 1_000;

/// The milliseconds of `frames` 20 ms frames.
pub(crate) fn frames_ms(frames: u32) -> u64 {
    u64::from(frames) * FRAME_MS
}

/// Whether a frame is speech by its level.
pub(crate) fn voiced(pcm: &[i16]) -> bool {
    level_dbov(pcm) >= SPEECH_DBOV
}

/// What one frame did to a [`Gate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// Closed, and still closed: silence.
    Silent,
    /// This frame, speech, opened it.
    Opened,
    /// Open, and still open.
    Open,
}

/// What a closed stretch held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Closed {
    /// The frames from the one that opened it to the last one taken.
    pub frames: u32,
    /// The frames of speech among them.
    pub speech: u32,
    /// The frames since the last speech (the pause it ended on).
    pub pause: u32,
}

impl Closed {
    /// Whether it held at least [`MIN_SPEECH`] of speech.
    pub(crate) fn enough(&self) -> bool {
        u128::from(frames_ms(self.speech)) >= MIN_SPEECH.as_millis()
    }
}

/// Voice activity over 20 ms frames, by level.
#[derive(Debug, Default, Clone)]
pub(crate) struct Gate {
    open: bool,
    frames: u32,
    speech: u32,
    pause: u32,
}

impl Gate {
    /// The next frame, speech or not.
    pub(crate) fn step(&mut self, voiced: bool) -> Step {
        let opened = if self.open {
            false
        } else if voiced {
            *self = Gate {
                open: true,
                ..Gate::default()
            };
            true
        } else {
            return Step::Silent;
        };
        self.frames += 1;
        if voiced {
            self.speech += 1;
            self.pause = 0;
        } else {
            self.pause += 1;
        }
        if opened {
            Step::Opened
        } else {
            Step::Open
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// The frames since it opened.
    pub(crate) fn frames(&self) -> u32 {
        self.frames
    }

    /// The frames of speech since it opened.
    pub(crate) fn speech(&self) -> u32 {
        self.speech
    }

    /// The frames since the last speech (0 while speaking).
    pub(crate) fn quiet(&self) -> u32 {
        self.pause
    }

    /// Whether the pause since the last speech is [`PAUSE`] or longer: the stretch is over.
    pub(crate) fn paused(&self) -> bool {
        self.open && u128::from(frames_ms(self.pause)) >= PAUSE.as_millis()
    }

    /// Closes it: what the stretch held, `None` when it was not open.
    pub(crate) fn close(&mut self) -> Option<Closed> {
        if !self.open {
            return None;
        }
        self.open = false;
        Some(Closed {
            frames: self.frames,
            speech: self.speech,
            pause: self.pause,
        })
    }
}

/// A chunk of one leg's speech at 16 kHz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chunk {
    pub samples: Vec<i16>,
    /// It ended at a pause (or the leg left): the end of what the speaker said. False for a chunk cut at the longest
    /// length, which the speaker's next chunk goes on from.
    pub ends: bool,
}

impl Chunk {
    /// The end of what the speaker said with no audio of its own: what came after a chunk cut at the longest length
    /// was silence, or too short to be a chunk.
    pub(crate) fn end() -> Chunk {
        Chunk {
            samples: Vec::new(),
            ends: true,
        }
    }
}

/// One leg's audio cut into chunks of speech (captions).
pub(crate) struct Chunker {
    resampler: Resampler,
    /// The chunk so far, at 16 kHz; while the gate is closed, the last [`PRE_ROLL`] of the leg's audio.
    samples: Vec<i16>,
    gate: Gate,
    /// The last chunk given was cut at the longest length: the speaker's end is still to come.
    unended: bool,
    /// The frames since the gate closed, while it stays closed.
    quiet: u32,
}

impl Chunker {
    pub(crate) fn new() -> Self {
        Chunker {
            resampler: Resampler::new(moqui_rtc::audio::RATE, SPEECH_RATE),
            samples: Vec::new(),
            gate: Gate::default(),
            unended: false,
            quiet: 0,
        }
    }

    /// Whether a chunk is open.
    pub(crate) fn is_open(&self) -> bool {
        self.gate.is_open()
    }

    /// Whether it holds nothing: no chunk open and no end owed after a cut. An idle chunker may be dropped.
    pub(crate) fn is_idle(&self) -> bool {
        !self.gate.is_open() && !self.unended
    }

    /// The leg's next 20 ms at 48 kHz (`None`: it sent nothing); a finished chunk at 16 kHz when this frame ends one.
    pub(crate) fn push(&mut self, pcm: Option<&[i16]>, max_chunk: Duration) -> Option<Chunk> {
        let step = self.gate.step(pcm.is_some_and(voiced));
        match pcm {
            Some(pcm) => self.resampler.process(pcm, &mut self.samples),
            None => self.resampler.process(&[0; FRAME], &mut self.samples),
        }
        if step == Step::Silent {
            // the pre-roll: the next chunk starts with what came just before it
            let over = self.samples.len().saturating_sub(PRE_ROLL_SAMPLES);
            self.samples.drain(..over);
            // silence after a chunk cut at the longest length: the speaker ended there
            self.quiet = self.quiet.saturating_add(1);
            if u128::from(frames_ms(self.quiet)) >= PAUSE.as_millis() {
                return self.owed_end();
            }
            return None;
        }
        self.quiet = 0;
        let paused = self.gate.paused();
        if paused || u128::from(frames_ms(self.gate.frames())) >= max_chunk.as_millis() {
            return self.close(paused);
        }
        None
    }

    /// Ends the chunk as the leg leaves: its samples, when it had enough speech, else the end owed after a cut.
    pub(crate) fn finish(&mut self) -> Option<Chunk> {
        self.close(true)
    }

    /// Ends the chunk (a pause, the longest chunk, the leg leaving): its samples, when it had enough speech; else, when
    /// it ends what was said, the end owed after a chunk cut at the longest length.
    fn close(&mut self, ends: bool) -> Option<Chunk> {
        self.quiet = 0;
        if let Some(closed) = self.gate.close() {
            let samples = std::mem::take(&mut self.samples);
            if closed.enough() {
                self.unended = !ends;
                return Some(Chunk { samples, ends });
            }
        }
        if ends {
            self.owed_end()
        } else {
            None
        }
    }

    /// The end of what was said, when a chunk cut at the longest length still owes one.
    fn owed_end(&mut self) -> Option<Chunk> {
        std::mem::take(&mut self.unended).then(Chunk::end)
    }
}

#[cfg(test)]
#[path = "voice_tests.rs"]
mod tests;
