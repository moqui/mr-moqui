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

//! WAV files of 16-bit PCM (plans/archive/Machine-Learning.md §2.1.1): read at their own rate ([`read`]) or resampled
//! to another ([`read_at`], [`read_48k`] for the call audio's rate), and written mono at any rate ([`write`]). A phone
//! prompt or greeting is read here (docs/interfaces/SIP.md, "Notices"; Voicemail), a caption chunk written here for the
//! speech provider, and a speech model's clip read and written at 16 or 24 kHz.

use crate::resample::resample;
use crate::RATE;

/// The lowest rate read.
pub const MIN_RATE: u32 = 8_000;
/// The highest rate read.
pub const MAX_RATE: u32 = 48_000;

/// A WAV file's audio: mono samples at the file's rate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wav {
    pub samples: Vec<i16>,
    pub rate: u32,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// A WAV file's audio as mono at its own rate: 16-bit PCM, mono or stereo (mixed down), [`MIN_RATE`] to [`MAX_RATE`],
/// at most `max_seconds`. A chunk the reader does not know is skipped; a data chunk that claims more than the file has
/// ends at the file.
pub fn read(bytes: &[u8], max_seconds: usize) -> Result<Wav, String> {
    if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err("not a WAV file".to_string());
    }
    let mut format = None;
    let mut data = None;
    let mut at = 12;
    while let (Some(id), Some(size)) = (bytes.get(at..at + 4), u32_at(bytes, at + 4)) {
        let start = at + 8;
        let end = start.saturating_add(size as usize).min(bytes.len());
        let body = &bytes[start..end];
        match id {
            b"fmt " => format = Some(body),
            b"data" => data = Some(body),
            _ => {}
        }
        at = end + (size as usize & 1);
    }
    let format = format.ok_or("no fmt chunk")?;
    let data = data.ok_or("no data chunk")?;
    let (Some(tag), Some(channels), Some(rate), Some(bits)) = (
        u16_at(format, 0),
        u16_at(format, 2),
        u32_at(format, 4),
        u16_at(format, 14),
    ) else {
        return Err("a short fmt chunk".to_string());
    };
    // 1 is PCM; 0xFFFE (extensible) is taken when its other fields are 16-bit PCM
    if !(tag == 1 || tag == 0xFFFE) || bits != 16 {
        return Err(format!("not 16-bit PCM (format {tag}, {bits} bits)"));
    }
    if !(1..=2).contains(&channels) {
        return Err(format!("{channels} channels; mono or stereo only"));
    }
    if !(MIN_RATE..=MAX_RATE).contains(&rate) {
        return Err(format!("{rate} Hz; 8 to 48 kHz only"));
    }
    let frame = 2 * channels as usize;
    let samples = data
        .chunks_exact(frame)
        .take(max_seconds.saturating_mul(rate as usize))
        .map(|f| {
            let left = i32::from(i16::from_le_bytes([f[0], f[1]]));
            if channels == 2 {
                ((left + i32::from(i16::from_le_bytes([f[2], f[3]]))) / 2) as i16
            } else {
                left as i16
            }
        })
        .collect();
    Ok(Wav { samples, rate })
}

/// A WAV file's audio as mono at `rate`, resampled from the file's own: [`read`], then [`resample`].
pub fn read_at(bytes: &[u8], rate: u32, max_seconds: usize) -> Result<Vec<i16>, String> {
    let wav = read(bytes, max_seconds)?;
    Ok(if wav.rate == rate {
        wav.samples
    } else {
        resample(&wav.samples, wav.rate, rate)
    })
}

/// A WAV file's audio as 48 kHz mono, the call audio's rate ([`RATE`]).
pub fn read_48k(bytes: &[u8], max_seconds: usize) -> Result<Vec<i16>, String> {
    read_at(bytes, RATE, max_seconds)
}

/// 16-bit mono PCM at `rate` as a WAV file.
pub fn write(samples: &[i16], rate: u32) -> Vec<u8> {
    let data = u32::try_from(samples.len() * 2).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&36u32.saturating_add(data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&rate.saturating_mul(2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

#[cfg(test)]
#[path = "wav_tests.rs"]
mod tests;
