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

//! The level gate: speech opens it, a 600 ms pause ends the stretch, and a stretch under 300 ms of speech is not enough.
//! Captions' chunks on it are in captions_tests.rs.

use super::*;

fn tone(amplitude: f32, samples: usize) -> Vec<i16> {
    (0..samples)
        .map(|at| (amplitude * (at as f32 * 0.07).sin()) as i16)
        .collect()
}

#[test]
fn the_level_decides_what_is_speech() {
    assert!(!voiced(&[0; 320]));
    // about -60 dBov: room noise
    assert!(!voiced(&tone(40.0, 320)));
    assert!(voiced(&tone(8_000.0, 320)));
}

#[test]
fn speech_opens_the_gate_and_a_pause_ends_the_stretch() {
    let mut gate = Gate::default();
    assert_eq!(gate.step(false), Step::Silent);
    assert!(!gate.is_open());
    assert_eq!(gate.close(), None);
    assert_eq!(gate.step(true), Step::Opened);
    for _ in 0..19 {
        assert_eq!(gate.step(true), Step::Open);
    }
    assert_eq!((gate.frames(), gate.speech()), (20, 20));
    for _ in 0..29 {
        gate.step(false);
        assert!(!gate.paused());
    }
    gate.step(false);
    assert!(gate.paused(), "30 frames are 600 ms");
    let closed = gate.close().expect("it was open");
    assert_eq!(
        closed,
        Closed {
            frames: 50,
            speech: 20,
            pause: 30
        }
    );
    assert!(closed.enough());
    assert!(!gate.is_open());
    assert!(!gate.paused());
    // a click: 100 ms of speech is not enough, and the gate counts afresh when it opens again
    for _ in 0..5 {
        gate.step(true);
    }
    assert_eq!(gate.frames(), 5);
    assert!(!gate.close().expect("open").enough());
}

/// A chunk starts with the 200 ms before the frame that opened the gate, so a soft first sound is in it; a chunk cut at
/// the longest length is followed by one with none (no audio twice).
#[test]
fn a_chunk_starts_with_the_audio_just_before_the_speech() {
    assert_eq!(PRE_ROLL_SAMPLES, 3_200);
    let mut chunker = Chunker::new();
    // a second of quiet (a soft sound under the gate), then 400 ms of speech and a pause
    let quiet = tone(40.0, FRAME);
    let loud = tone(8_000.0, FRAME);
    for _ in 0..50 {
        assert_eq!(chunker.push(Some(&quiet), Duration::from_secs(5)), None);
    }
    for _ in 0..20 {
        assert_eq!(chunker.push(Some(&loud), Duration::from_secs(5)), None);
    }
    let mut chunk = None;
    for _ in 0..30 {
        chunk = chunk.or(chunker.push(None, Duration::from_secs(5)));
    }
    let chunk = chunk.expect("the pause ends the chunk");
    assert!(chunk.ends, "a chunk cut at a pause ends what was said");
    let chunk = chunk.samples;
    // 200 ms before, 400 ms of speech, 600 ms of pause, at 16 kHz
    assert_eq!(chunk.len(), PRE_ROLL_SAMPLES + 16 * 1_000);
    assert!(
        chunk[..PRE_ROLL_SAMPLES].iter().any(|sample| *sample != 0),
        "the quiet sound is kept"
    );
    // a long talk cut at a second: the next chunk goes on from where the first stopped
    let mut chunks = Vec::new();
    for _ in 0..100 {
        chunks.extend(chunker.push(Some(&loud), Duration::from_secs(1)));
    }
    assert_eq!(chunks.len(), 2);
    assert!(
        chunks.iter().all(|chunk| !chunk.ends),
        "a chunk cut at the longest length does not end what was said"
    );
    assert_eq!(
        chunks[1].samples.len(),
        16_000,
        "no pre-roll after a cut: {}",
        chunks[1].samples.len()
    );
    // the speaker goes on a little, then stops: that chunk ends at the pause
    for _ in 0..20 {
        assert_eq!(chunker.push(Some(&loud), Duration::from_secs(1)), None);
    }
    let mut last = None;
    for _ in 0..30 {
        last = last.or(chunker.push(None, Duration::from_secs(1)));
    }
    assert!(last.is_some_and(|chunk| chunk.ends));
}
