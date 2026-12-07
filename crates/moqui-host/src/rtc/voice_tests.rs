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
