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

//! WAV files (plans/archive/Machine-Learning.md §2.1.1): read at their own rate or made 48 kHz mono, stereo mixed down,
//! what is not 16-bit PCM refused, and written mono at any rate.

use super::{read, read_48k, read_at, write, Wav};
use crate::test_util::{best_correlation, tone, wav_file};

#[test]
fn prompt_audio_is_a_wav_file_made_48_khz_mono() {
    let wav_pcm48 = |bytes: &[u8]| read_48k(bytes, 60);
    // 48 kHz mono as it is
    assert_eq!(wav_pcm48(&wav_file(48_000, 1, &[1, 2, 3])).unwrap(), vec![1, 2, 3]);
    // stereo is mixed down
    assert_eq!(
        wav_pcm48(&wav_file(48_000, 2, &[100, 300, -50, -150])).unwrap(),
        vec![200, -100]
    );
    // 8 kHz is six times as many samples
    assert_eq!(wav_pcm48(&wav_file(8_000, 1, &[1000; 800])).unwrap().len(), 4800);
    // what is not 16-bit PCM WAV is refused, whatever its name
    assert!(wav_pcm48(b"OggS not a wav").is_err());
    let mut eight_bit = wav_file(8_000, 1, &[0; 10]);
    eight_bit[34] = 8;
    assert!(wav_pcm48(&eight_bit).unwrap_err().contains("16-bit"));
    assert!(wav_pcm48(&wav_file(96_000, 1, &[0; 10])).is_err());
    assert!(wav_pcm48(&wav_file(48_000, 6, &[0; 12])).is_err());
    // a data chunk that claims more than the file has ends at the file
    let mut short = wav_file(48_000, 1, &[5, 6]);
    let n = short.len();
    short[n - 8..n - 4].copy_from_slice(&1000u32.to_le_bytes());
    assert_eq!(wav_pcm48(&short).unwrap(), vec![5, 6]);
}

/// A speech model's rates: 16 kHz in, 24 kHz out, read as they are and resampled, and cut at the longest asked for.
#[test]
fn a_wav_reads_at_its_own_rate_or_another() {
    let speech = tone(300.0, 8_000.0, 16_000, 16_000);
    let file = wav_file(16_000, 1, &speech);
    assert_eq!(
        read(&file, 60).unwrap(),
        Wav {
            samples: speech.clone(),
            rate: 16_000
        }
    );
    assert_eq!(
        read_at(&file, 16_000, 60).unwrap(),
        speech,
        "the same rate is not resampled"
    );
    assert_eq!(read(&file, 0).unwrap().samples.len(), 0);
    let half = wav_file(16_000, 1, &[7; 24_000]);
    assert_eq!(read(&half, 1).unwrap().samples.len(), 16_000, "cut at a second");

    let voice = tone(300.0, 8_000.0, 24_000, 24_000);
    let wav24 = read(&wav_file(24_000, 1, &voice), 60).unwrap();
    assert_eq!((wav24.rate, wav24.samples.len()), (24_000, 24_000));
    let at16 = read_at(&wav_file(24_000, 1, &voice), 16_000, 60).unwrap();
    assert_eq!(at16.len(), 16_000);
    let (corr, lag) = best_correlation(&speech[1_600..], &at16[1_600..], 200);
    assert!(corr > 0.999, "24 kHz made 16 kHz: correlation {corr:.5} at lag {lag}");
    assert_eq!(read_48k(&wav_file(24_000, 1, &voice), 60).unwrap().len(), 48_000);
}

#[test]
fn stereo_at_any_rate_is_mixed_to_mono() {
    // left and right of each frame, averaged: 16 and 24 kHz as 48 kHz is
    for rate in [16_000, 24_000, 44_100] {
        let wav = read(&wav_file(rate, 2, &[1_000, 3_000, -2_000, 0, 10, 11]), 60).unwrap();
        assert_eq!((wav.rate, wav.samples), (rate, vec![2_000, -1_000, 10]), "{rate} Hz");
    }
    // the extremes do not wrap
    let loud = read(&wav_file(16_000, 2, &[i16::MAX, i16::MAX, i16::MIN, i16::MIN]), 60).unwrap();
    assert_eq!(loud.samples, vec![i16::MAX, i16::MIN]);
}

#[test]
fn a_written_wav_reads_back_at_its_rate() {
    for rate in [16_000, 24_000, 48_000] {
        let pcm = tone(440.0, 6_000.0, rate, rate as usize / 10);
        let file = write(&pcm, rate);
        assert_eq!(file.len(), 44 + 2 * pcm.len());
        assert_eq!(&file[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(file[24..28].try_into().unwrap()), rate);
        assert_eq!(read(&file, 60).unwrap(), Wav { samples: pcm, rate });
    }
    assert_eq!(read(&write(&[], 16_000), 60).unwrap().samples, Vec::<i16>::new());
}
