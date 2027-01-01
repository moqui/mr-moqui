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

//! What each leg of a call said just now, for the live voice of Assist (docs/ai/Assist.md, "Talking in a call"): its name is
//! heard through the captions a moment after it was said, and the conversation it opens begins with the sound of it.
//! [`Leads`] holds the last [`KEPT`] of each leg's own voice (no shared sound) at the worker's rate, in memory alone, and
//! gives that of the one leg the server opened a conversation with.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use moqui_rtc::audio::resample::Resampler;
use moqui_rtc::audio::room::AudioRoom;
use moqui_rtc::audio::{FRAME, FRAME_MS, RATE};
use moqui_rtc::sfu::Source;

use super::agent::IN_RATE;
use super::voice::{voiced, Gate, Step, PRE_ROLL};

/// The sound kept of a leg.
const KEPT: Duration = Duration::from_secs(20);
/// What a leg said is still what the name was heard in when it ended this long ago at most: the captions' pause, and the
/// time speech to text takes.
const RECENT: Duration = Duration::from_secs(6);

const fn frames(time: Duration) -> usize {
    time.as_millis() as usize / FRAME_MS as usize
}

struct Lead {
    down: Resampler,
    gate: Gate,
    /// Each 20 ms, and whether it is part of something said.
    kept: VecDeque<(Vec<i16>, bool)>,
}

impl Lead {
    fn new() -> Lead {
        Lead {
            down: Resampler::new(RATE, IN_RATE),
            gate: Gate::default(),
            kept: VecDeque::new(),
        }
    }

    /// The leg's next 20 ms at 48 kHz.
    fn push(&mut self, pcm: &[i16]) {
        let mut frame = Vec::with_capacity(FRAME / 3);
        self.down.process(pcm, &mut frame);
        let said = self.gate.step(voiced(&frame)) != Step::Silent;
        if said && self.gate.paused() {
            self.gate.close();
        }
        self.kept.push_back((frame, said));
        if self.kept.len() > frames(KEPT) {
            self.kept.pop_front();
        }
    }

    /// What was said last, from its beginning to now, with a little before it.
    fn said(&self) -> Vec<i16> {
        let recent = self.kept.len().saturating_sub(frames(RECENT));
        let Some(first) = (recent..self.kept.len()).find(|at| self.kept[*at].1) else {
            return Vec::new();
        };
        let before = (0..first).rev().take_while(|at| self.kept[*at].1).count();
        let from = (first - before).saturating_sub(frames(PRE_ROLL));
        self.kept
            .iter()
            .skip(from)
            .flat_map(|(frame, _)| frame.iter().copied())
            .collect()
    }
}

/// The legs of a call, less the agent's own.
#[derive(Default)]
pub(crate) struct Leads {
    legs: HashMap<Arc<str>, Lead>,
}

impl Leads {
    /// Takes the room's last tick.
    pub(crate) fn tick(&mut self, room: &AudioRoom, own: &str) {
        for leg in room.legs().filter(|leg| ***leg != *own) {
            if !self.legs.contains_key(leg) {
                self.legs.insert(leg.clone(), Lead::new());
            }
        }
        let silence = [0i16; FRAME];
        self.legs.retain(|leg, lead| {
            let voice = room
                .source_audio(leg, Source::Microphone)
                .or_else(|| room.source_audio(leg, Source::Phone));
            lead.push(voice.unwrap_or(&silence));
            // one with nothing left to give is let go
            voice.is_some() || lead.kept.len() < frames(KEPT) || lead.kept.iter().any(|(_, said)| *said)
        });
    }

    /// The last 20 ms of `leg`; none of one not heard.
    pub(crate) fn now(&self, leg: &str) -> Option<&[i16]> {
        self.legs.get(leg)?.kept.back().map(|(frame, _)| frame.as_slice())
    }

    /// What `leg` said last.
    pub(crate) fn said(&self, leg: &str) -> Vec<i16> {
        self.legs.get(leg).map(Lead::said).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `seconds` of a loud tone or of silence.
    fn push(lead: &mut Lead, seconds: f32, loud: bool) {
        let level = if loud { 8_000.0 } else { 0.0 };
        let frame: Vec<i16> = (0..FRAME).map(|at| (level * (at as f32 * 0.06).sin()) as i16).collect();
        for _ in 0..(seconds * 1_000.0) as u64 / FRAME_MS {
            lead.push(&frame);
        }
    }

    fn seconds(pcm: &[i16]) -> f32 {
        pcm.len() as f32 / IN_RATE as f32
    }

    #[test]
    fn what_was_said_last_begins_where_its_speaker_did() {
        let mut lead = Lead::new();
        assert!(lead.said().is_empty());
        // something long ago, then the request, the captions' pause and speech to text
        push(&mut lead, 1.0, true);
        push(&mut lead, 8.0, false);
        push(&mut lead, 3.0, true);
        push(&mut lead, 1.6, false);
        let said = seconds(&lead.said());
        assert!((4.7..4.9).contains(&said), "3 s, 1.6 s since and 0.2 s before: {said}");
        // still speaking for longer than what is recent: all of it that is kept
        push(&mut lead, 30.0, true);
        assert!((seconds(&lead.said()) - KEPT.as_secs_f32()).abs() < 0.1);
        push(&mut lead, 7.0, false);
        assert!(lead.said().is_empty(), "too long ago");
    }
}
