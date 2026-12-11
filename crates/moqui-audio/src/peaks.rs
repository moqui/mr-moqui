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

//! A sound's waveform for a player to draw (plans/archive/Media.md §2.5 "Chat": a voice note's or a sound's), as the media
//! helper's `waveform` gives it for the formats the server does not decode: `count` peaks, each the largest magnitude
//! in its share of the sound, 0 to 255 of full scale, and the sound's length. A WAV or an Ogg Opus file is read here;
//! an Ogg Opus file is decoded a packet at a time at 8 kHz, which is enough to draw, so a long one never sits in memory
//! whole.

use crate::decode::decode;
use crate::ogg::packets;
use crate::opus::OpusDecoder;

/// The rate the peaks are taken at.
const PEAK_RATE: u32 = 8_000;

/// A sound's peaks and length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waveform {
    pub peaks: Vec<u8>,
    pub duration_ms: u64,
}

/// The bucket of sample `index` of `total`, for `count` buckets.
fn bucket(index: usize, total: usize, count: usize) -> usize {
    (index.saturating_mul(count) / total.max(1)).min(count - 1)
}

fn level(magnitude: f32) -> u8 {
    (magnitude.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// The `count` peaks of `pcm` (none when either is empty).
pub fn of_pcm(pcm: &[i16], count: usize) -> Vec<u8> {
    if pcm.is_empty() || count == 0 {
        return Vec::new();
    }
    let mut peaks = vec![0u8; count];
    for (index, sample) in pcm.iter().enumerate() {
        let peak = &mut peaks[bucket(index, pcm.len(), count)];
        *peak = (*peak).max(level(f32::from(sample.unsigned_abs()) / 32_767.0));
    }
    peaks
}

/// The last granule position of an Ogg file's first logical stream: its length in 48 kHz samples with the pre-skip.
fn last_granule(bytes: &[u8]) -> Option<u64> {
    let mut rest = bytes;
    let mut serial = None;
    let mut granule = None;
    while let Some(header) = rest.get(..27) {
        if &header[..4] != b"OggS" {
            break;
        }
        let segments = usize::from(header[26]);
        let Some(lacing) = rest.get(27..27 + segments) else {
            break;
        };
        let body: usize = lacing.iter().map(|size| usize::from(*size)).sum();
        let page_serial = u32::from_le_bytes([header[14], header[15], header[16], header[17]]);
        let mut position = [0u8; 8];
        position.copy_from_slice(&header[6..14]);
        let position = u64::from_le_bytes(position);
        // a page cut short at the end of the file is not counted
        let Some(next) = rest.get(27 + segments + body..) else {
            break;
        };
        if *serial.get_or_insert(page_serial) == page_serial && position != u64::MAX {
            granule = Some(position);
        }
        rest = next;
    }
    granule
}

/// The waveform of an Ogg Opus file, at most `max_seconds` of it read.
fn of_ogg_opus(bytes: &[u8], count: usize, max_seconds: usize) -> Result<Waveform, String> {
    let packets = packets(bytes)?;
    let head = packets.first().ok_or("an empty Ogg file")?;
    if head.len() < 19 || &head[..8] != b"OpusHead" {
        return Err("not Ogg Opus".to_string());
    }
    let pre_skip48 = u64::from(u16::from_le_bytes([head[10], head[11]]));
    let ratio = u64::from(crate::RATE / PEAK_RATE);
    let length48 = last_granule(bytes).unwrap_or(0).saturating_sub(pre_skip48);
    let limit = max_seconds.saturating_mul(PEAK_RATE as usize);
    let total = usize::try_from(length48 / ratio).unwrap_or(usize::MAX).min(limit);
    if total == 0 {
        return Err("no audio in it".to_string());
    }
    let mut skip = usize::try_from(pre_skip48 / ratio).unwrap_or(0);
    let mut decoder = OpusDecoder::at_rate(PEAK_RATE).map_err(|e| e.to_string())?;
    let mut peaks = vec![0u8; count];
    let mut frame = Vec::new();
    let mut index = 0usize;
    // the second packet is OpusTags
    for packet in packets.iter().skip(2).filter(|packet| !packet.is_empty()) {
        frame.clear();
        decoder.decode_f32(packet, &mut frame).map_err(|e| e.to_string())?;
        let skipped = skip.min(frame.len());
        skip -= skipped;
        for sample in &frame[skipped..] {
            if index >= total {
                break;
            }
            let peak = &mut peaks[bucket(index, total, count)];
            *peak = (*peak).max(level(sample.abs()));
            index += 1;
        }
        if index >= total {
            break;
        }
    }
    Ok(Waveform {
        peaks,
        duration_ms: (total as u64) * 1000 / u64::from(PEAK_RATE),
    })
}

/// The waveform of a WAV or an Ogg Opus file (told apart by its first bytes), `count` peaks over at most `max_seconds`
/// of it.
///
/// # Errors
///
/// Neither WAV nor Ogg Opus, a file that does not decode, no audio in it, or no peaks asked for.
pub fn of_file(bytes: &[u8], count: usize, max_seconds: usize) -> Result<Waveform, String> {
    if count == 0 {
        return Err("no peaks asked for".to_string());
    }
    if bytes.starts_with(b"OggS") {
        return of_ogg_opus(bytes, count, max_seconds);
    }
    let pcm = decode(bytes, PEAK_RATE, max_seconds)?;
    if pcm.is_empty() {
        return Err("no audio in it".to_string());
    }
    Ok(Waveform {
        peaks: of_pcm(&pcm, count),
        duration_ms: (pcm.len() as u64) * 1000 / u64::from(PEAK_RATE),
    })
}

#[cfg(test)]
#[path = "peaks_tests.rs"]
mod tests;
