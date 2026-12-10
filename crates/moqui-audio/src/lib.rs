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

//! The audio that calls, phone calls and speech models share (plans/archive/Machine-Learning.md §2.1.1, M5): mono `i16`
//! PCM, coded, resampled, and read and written as files. No framework dependency and no SFU, so moqui-rtc (the call
//! audio core), moqui-host (voicemail, prompts, captions) and moqui-ml (speech to text and text to speech) link it, and
//! it builds for Android.
//!
//! - [`opus`]: the Opus encoder and decoder at 48 kHz mono (opus-rs, a pure-Rust port of libopus 1.6), with loss
//!   concealment, in-band FEC and the check of a packet before the library reads it.
//! - [`resample`]: a polyphase windowed-sinc resampler between any two rates (small integer ratios keep it small).
//! - [`ogg`]: Ogg pages (RFC 3533) written and read, Opus in Ogg (RFC 7845) as the call recorder writes it, and whole
//!   Ogg Opus files encoded from and decoded to 48 kHz PCM.
//! - [`wav`]: 16-bit PCM WAV files read (mono, or stereo mixed down; 8 to 48 kHz) and written, at any rate.
//! - [`decode`]: a WAV or Ogg Opus file, told apart by its first bytes, as PCM at a requested rate.
//! - [`webm`]: the Opus of a WebM (a browser's voice note) written as Ogg Opus, never re-encoded.
//! - [`peaks`]: a WAV's or Ogg Opus file's waveform for a player to draw (plans/archive/Media.md §2.5).
//! - [`stretches`]: the stretches of speech in a recording, by level, each transcribed on its own and put at its
//!   time (a transcript's turns, plans/archive/Machine-Learning.md §2.9).
//!
//! The call audio works on 20 ms frames at 48 kHz ([`RATE`], [`FRAME`]), the rate of the browsers' Opus.

pub mod decode;
pub mod ogg;
pub mod opus;
pub mod peaks;
pub mod resample;
pub mod stretches;
pub mod wav;
pub mod webm;

/// The rate Opus and the call mixer work at.
pub const RATE: u32 = 48_000;
/// The samples of one 20 ms frame at [`RATE`].
pub const FRAME: usize = 960;
/// The length of a frame, and of a mixer tick.
pub const FRAME_MS: u64 = 20;
/// The level of silence, in dBov.
pub const SILENT_DBOV: f32 = -127.0;

/// A codec failed on a payload (a malformed packet) or a frame (a length it cannot code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodecError(pub String);

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CodecError {}

/// The RMS level of `pcm` in dBov (0 is a full-scale square wave; [`SILENT_DBOV`] for silence).
pub fn level_dbov(pcm: &[i16]) -> f32 {
    if pcm.is_empty() {
        return SILENT_DBOV;
    }
    let energy: f64 = pcm.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
    let rms = (energy / pcm.len() as f64).sqrt() / 32_768.0;
    if rms <= 0.0 {
        return SILENT_DBOV;
    }
    (20.0 * rms.log10()).max(f64::from(SILENT_DBOV)) as f32
}

/// `f32` PCM in [-1, 1] to `i16`, rounded and clipped.
pub fn to_i16(sample: f32) -> i16 {
    (sample * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16
}

/// Clips a sum to `i16`.
pub fn saturate(sample: i32) -> i16 {
    sample.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

#[cfg(test)]
#[path = "test_util.rs"]
mod test_util;
