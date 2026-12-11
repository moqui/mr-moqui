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

//! An audio file as PCM (plans/archive/Machine-Learning.md §2.1.1): a WAV or an Ogg Opus file, told apart by its first
//! bytes, decoded to mono `i16` at the rate the caller asks for. Voicemail and the IVR play a greeting, a prompt or a
//! message at 48 kHz (docs/interfaces/Voicemail.md); a speech model hears a recording at its own rate (16 kHz).

use crate::resample::resample;
use crate::{ogg, wav, RATE};

/// `bytes` as mono at `rate`, at most `max_seconds`: WAV (16-bit PCM, mono or stereo, 8 to 48 kHz; [`wav::read`]) or
/// Ogg Opus ([`ogg::decode_opus`]), each resampled from its own rate when that is not `rate`.
pub fn decode(bytes: &[u8], rate: u32, max_seconds: usize) -> Result<Vec<i16>, String> {
    if bytes.starts_with(b"RIFF") {
        wav::read_at(bytes, rate, max_seconds)
    } else if bytes.starts_with(b"OggS") {
        let pcm = ogg::decode_opus(bytes, max_seconds)?;
        Ok(if rate == RATE { pcm } else { resample(&pcm, RATE, rate) })
    } else {
        Err("neither WAV nor Ogg".to_string())
    }
}

/// `bytes` as mono floats in -1..1 at `rate`, at most `max_seconds`, for a speech model: Ogg Opus decoded at that rate
/// directly when Opus decodes to it (8, 12, 16, 24 or 48 kHz, [`ogg::decode_opus_at`]), else as [`decode`] does.
pub fn decode_f32(bytes: &[u8], rate: u32, max_seconds: usize) -> Result<Vec<f32>, String> {
    if bytes.starts_with(b"OggS") && [8_000, 12_000, 16_000, 24_000, 48_000].contains(&rate) {
        return ogg::decode_opus_at(bytes, rate, max_seconds);
    }
    Ok(decode(bytes, rate, max_seconds)?
        .into_iter()
        .map(|sample| f32::from(sample) / 32_768.0)
        .collect())
}

/// `bytes` as mono at `rate` on the file's own timeline, at most `max_seconds`: a WAV as [`decode`] reads it, an Ogg
/// Opus file with the gaps a recorder left as silence ([`ogg::decode_opus_timed`]), so a sample's place is its time in
/// the file (a transcript's turns, plans/archive/Machine-Learning.md §2.9).
pub fn decode_timed(bytes: &[u8], rate: u32, max_seconds: usize) -> Result<Vec<i16>, String> {
    if !bytes.starts_with(b"OggS") {
        return decode(bytes, rate, max_seconds);
    }
    if [8_000, 12_000, 16_000, 24_000, 48_000].contains(&rate) {
        return ogg::decode_opus_timed(bytes, rate, max_seconds);
    }
    Ok(resample(&ogg::decode_opus_timed(bytes, RATE, max_seconds)?, RATE, rate))
}

/// `bytes` as 48 kHz mono, the call audio's rate: [`decode`] at [`RATE`].
pub fn decode_48k(bytes: &[u8], max_seconds: usize) -> Result<Vec<i16>, String> {
    decode(bytes, RATE, max_seconds)
}

#[cfg(test)]
#[path = "decode_tests.rs"]
mod tests;
