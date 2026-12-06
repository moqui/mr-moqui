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

//! An audio file as PCM (plans/Machine-Learning.md §2.1.1): a WAV or an Ogg Opus file, told apart by its first bytes,
//! decoded to mono `i16` at the rate the caller asks for. Voicemail and the IVR play a greeting, a prompt or a message
//! at 48 kHz (docs/interfaces/Voicemail.md); a speech model hears a recording at its own rate (16 kHz).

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

/// `bytes` as 48 kHz mono, the call audio's rate: [`decode`] at [`RATE`].
pub fn decode_48k(bytes: &[u8], max_seconds: usize) -> Result<Vec<i16>, String> {
    decode(bytes, RATE, max_seconds)
}

#[cfg(test)]
#[path = "decode_tests.rs"]
mod tests;
