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

//! Decoding a file (plans/archive/Machine-Learning.md §2.1.1): a WAV greeting made Ogg Opus and decoded back, either
//! kind at a speech model's rate, and what is neither refused.

use super::{decode, decode_48k, decode_f32};
use crate::test_util::{tone, wav_file};
use crate::{ogg, FRAME};

/// A WAV greeting becomes Ogg Opus that decodes back to about as long (voicemail's convert#GreetingAudio).
#[test]
fn a_wav_greeting_converts_to_ogg_opus() {
    let pcm = tone(440.0, 8_000.0, 48_000, 50 * FRAME);
    let decoded = decode_48k(&wav_file(48_000, 1, &pcm), 60).unwrap();
    assert_eq!(decoded, pcm);
    let ogg = ogg::encode_opus(&decoded, 7).unwrap();
    let back = decode_48k(&ogg, 60).unwrap();
    assert!(
        back.len() >= pcm.len() && back.len() <= pcm.len() + 2 * FRAME,
        "{}",
        back.len()
    );
    assert!(decode_48k(b"not audio at all", 60).is_err());
}

#[test]
fn either_kind_decodes_at_the_rate_asked_for() {
    let pcm = tone(440.0, 8_000.0, 48_000, 50 * FRAME);
    let ogg = ogg::encode_opus(&pcm, 7).unwrap();
    let at16 = decode(&ogg, 16_000, 60).unwrap();
    let at48 = decode(&ogg, 48_000, 60).unwrap();
    assert_eq!(at16.len(), at48.len() / 3, "Ogg Opus made 16 kHz");
    let wav = wav_file(24_000, 1, &tone(440.0, 8_000.0, 24_000, 24_000));
    assert_eq!(
        decode(&wav, 16_000, 60).unwrap().len(),
        16_000,
        "a 24 kHz WAV made 16 kHz"
    );
    assert_eq!(decode(&wav, 24_000, 60).unwrap().len(), 24_000);
    // the longest asked for, of either kind
    assert_eq!(decode(&wav, 24_000, 0).unwrap().len(), 0);
    assert!(decode(&ogg, 48_000, 0).unwrap().is_empty());
    assert!(decode(b"ID3 an mp3", 16_000, 60).is_err());
}

/// A speech model's 16 kHz floats: Ogg Opus decoded at 16 kHz directly, about as long and as loud as the 48 kHz decode
/// resampled, and a WAV as its samples; the longest asked for holds.
#[test]
fn a_recording_decodes_to_16_khz_floats_for_a_model() {
    let pcm = tone(440.0, 8_000.0, 48_000, 50 * FRAME);
    let ogg = ogg::encode_opus(&pcm, 7).unwrap();
    let direct = decode_f32(&ogg, 16_000, 60).unwrap();
    let resampled = decode(&ogg, 16_000, 60).unwrap();
    assert!(
        direct.len().abs_diff(resampled.len()) <= 16,
        "{} and {}",
        direct.len(),
        resampled.len()
    );
    let rms = |samples: &[f32]| (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
    let level = rms(&resampled.iter().map(|s| f32::from(*s) / 32_768.0).collect::<Vec<_>>());
    assert!(
        (rms(&direct) - level).abs() < level * 0.2,
        "{} and {level}",
        rms(&direct)
    );
    assert!(direct.iter().all(|s| (-1.0..=1.0).contains(s)));
    assert!(decode_f32(&ogg, 16_000, 0).unwrap().is_empty());
    let wav = wav_file(16_000, 1, &tone(440.0, 8_000.0, 16_000, 16_000));
    let floats = decode_f32(&wav, 16_000, 60).unwrap();
    assert_eq!(floats.len(), 16_000);
    assert_eq!(decode_f32(&wav, 16_000, 0).unwrap().len(), 0);
    assert!(decode_f32(b"ID3 an mp3", 16_000, 60).is_err());
}
