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

//! A waveform (plans/archive/Media.md §2.5): loud and quiet halves of a WAV and of an Ogg Opus file show as high and low peaks,
//! with the sound's length; a limit on the seconds read, and what is not a sound.

use super::{of_file, of_pcm};
use crate::ogg::encode_opus;
use crate::test_util::{tone, wav_file};

/// A second of a loud tone, then a second of a quiet one, at 48 kHz.
fn loud_then_quiet() -> Vec<i16> {
    let mut pcm = tone(440.0, 24_000.0, 48_000, 48_000);
    pcm.extend(tone(440.0, 1_000.0, 48_000, 48_000));
    pcm
}

#[test]
fn the_peaks_of_pcm_are_the_largest_magnitude_of_each_share() {
    assert_eq!(of_pcm(&[0, 100, -32_767, 50], 2), vec![1, 255]);
    assert_eq!(of_pcm(&[], 8), Vec::<u8>::new());
    // more peaks than samples: each sample in its own, the rest empty
    assert_eq!(of_pcm(&[32_767], 3), vec![255, 0, 0]);
}

#[test]
fn a_wav_and_an_ogg_opus_file_give_high_then_low_peaks_and_their_length() {
    let pcm = loud_then_quiet();
    for (name, file) in [
        ("wav", wav_file(48_000, 1, &pcm)),
        ("ogg", encode_opus(&pcm, 3).unwrap()),
    ] {
        let wave = of_file(&file, 16, 600).unwrap();
        assert_eq!(wave.peaks.len(), 16, "{name}");
        assert!(
            wave.duration_ms.abs_diff(2_000) <= 40,
            "{name}: {} ms",
            wave.duration_ms
        );
        let (loud, quiet) = wave.peaks.split_at(8);
        assert!(loud[1..7].iter().all(|peak| *peak > 120), "{name}: {loud:?}");
        assert!(quiet[1..].iter().all(|peak| *peak < 30), "{name}: {quiet:?}");
    }
}

#[test]
fn only_the_seconds_asked_for_are_read_and_what_is_not_a_sound_is_refused() {
    let file = encode_opus(&loud_then_quiet(), 3).unwrap();
    let first = of_file(&file, 4, 1).unwrap();
    assert_eq!(first.duration_ms, 1_000);
    assert!(first.peaks.iter().all(|peak| *peak > 120), "{:?}", first.peaks);
    assert!(of_file(b"ID3 an mp3", 16, 600).is_err());
    assert!(of_file(&file, 0, 600).is_err());
}
