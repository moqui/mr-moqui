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

//! The stretches of speech of a recording (plans/archive/Machine-Learning.md §2.9): where they start and end, a pause
//! between them, the longest length, and a click dropped.

use std::time::Duration;

use super::{speech_stretches, Stretch};
use crate::test_util::tone;

const RATE: u32 = 16_000;

/// For each pair, that many seconds of silence and then that many of tone.
fn audio(parts: &[(f64, f64)]) -> Vec<i16> {
    let mut out = Vec::new();
    for (silence, speech) in parts {
        out.resize(out.len() + (silence * f64::from(RATE)) as usize, 0);
        out.extend(tone(300.0, 6_000.0, RATE, (speech * f64::from(RATE)) as usize));
    }
    out
}

fn ms(stretch: &Stretch) -> (u64, u64) {
    (stretch.start_ms(RATE), stretch.end_ms(RATE))
}

#[test]
fn speech_after_a_pause_is_a_stretch_of_its_own() {
    // 1 s quiet, 1.5 s speech, 2 s quiet, 1 s speech, then 1 s quiet
    let mut pcm = audio(&[(1.0, 1.5), (2.0, 1.0)]);
    pcm.resize(pcm.len() + RATE as usize, 0);
    let found = speech_stretches(&pcm, RATE, Duration::from_secs(30));
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(ms(&found[0]), (800, 2_700), "the pre-roll before, the tail after");
    assert_eq!(ms(&found[1]), (4_300, 5_700));
}

#[test]
fn a_short_pause_does_not_end_a_stretch_and_the_longest_cuts_one() {
    // speech, a 0.3 s breath, speech: one stretch
    let pcm = audio(&[(0.5, 1.0), (0.3, 1.0)]);
    let found = speech_stretches(&pcm, RATE, Duration::from_secs(30));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(ms(&found[0]), (300, 2_800), "to the end of the audio");
    // 12 s of talk with no pause, cut at 5 s
    let long = audio(&[(0.0, 12.0)]);
    let cut = speech_stretches(&long, RATE, Duration::from_secs(5));
    assert_eq!(
        cut.iter().map(ms).collect::<Vec<_>>(),
        [(0, 5_000), (5_000, 10_000), (10_000, 12_000)]
    );
}

#[test]
fn a_click_and_silence_make_no_stretch() {
    assert!(speech_stretches(&audio(&[(1.0, 0.1)]), RATE, Duration::from_secs(30)).is_empty());
    assert!(speech_stretches(&vec![0i16; RATE as usize * 3], RATE, Duration::from_secs(30)).is_empty());
    assert!(speech_stretches(&[], RATE, Duration::from_secs(30)).is_empty());
}
