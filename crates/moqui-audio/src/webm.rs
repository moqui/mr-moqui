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

//! Opus read out of a WebM (Matroska's EBML) and written as Ogg Opus, never re-encoded: a voice note a browser's
//! MediaRecorder made (plans/Media.md §2.5 "Chat"), kept as Ogg Opus, which every browser plays and the server decodes
//! itself (`transcribe#VoiceNote`, the peaks). Only what a recorder writes is read: the EBML header, a Segment and its
//! Clusters of known or unknown size (MediaRecorder writes them live, with no size), the Tracks with the first `A_OPUS`
//! track and its `CodecPrivate` (the `OpusHead`), and that track's frames in SimpleBlocks and BlockGroups, with any
//! lacing. Everything else is passed over by its size. The packets keep their order; their times are counted from
//! their own lengths, as a recording has no gaps.

use crate::ogg::{opus_packet_samples, OggOpusWriter};

const EBML: u32 = 0x1A45_DFA3;
const DOC_TYPE: u32 = 0x4282;
const SEGMENT: u32 = 0x1853_8067;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const TRACK_NUMBER: u32 = 0xD7;
const CODEC_ID: u32 = 0x86;
const CODEC_PRIVATE: u32 = 0x63A2;
const CLUSTER: u32 = 0x1F43_B675;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const SIMPLE_BLOCK: u32 = 0xA3;

/// The most frames a block's lacing may hold.
const MAX_LACED: usize = 256;

/// The Opus track of a WebM: its `OpusHead` and its packets in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpusTrack {
    pub head: Vec<u8>,
    pub packets: Vec<Vec<u8>>,
}

/// An element's header: its id (with its marker bits), where its data starts, and its size (none when unknown).
struct Header {
    id: u32,
    data: usize,
    size: Option<usize>,
}

/// A variable-length integer at `at`: its width and its value with the marker bit cleared (or kept, for an id), and
/// whether its value bits are all ones (an unknown size).
fn vint(bytes: &[u8], at: usize, keep_marker: bool) -> Option<(usize, u64, bool)> {
    let first = *bytes.get(at)?;
    let width = first.leading_zeros() as usize + 1;
    if width > 8 {
        return None;
    }
    let body = bytes.get(at..at + width)?;
    let mask = if width == 8 { 0 } else { 0xFFu8 >> width };
    let mut value = u64::from(if keep_marker { first } else { first & mask });
    let mut ones = first & mask == mask;
    for byte in &body[1..] {
        value = (value << 8) | u64::from(*byte);
        ones &= *byte == 0xFF;
    }
    Some((width, value, ones))
}

fn header(bytes: &[u8], at: usize) -> Option<Header> {
    let (id_width, id, _) = vint(bytes, at, true)?;
    if id_width > 4 {
        return None;
    }
    let (size_width, size, unknown) = vint(bytes, at + id_width, false)?;
    Some(Header {
        id: u32::try_from(id).ok()?,
        data: at + id_width + size_width,
        size: if unknown { None } else { usize::try_from(size).ok() },
    })
}

fn uint(data: &[u8]) -> u64 {
    data.iter().fold(0, |value, byte| (value << 8) | u64::from(*byte))
}

/// The children of a master element of known size, `data` its bytes: each (id, its data).
fn children(data: &[u8]) -> Result<Vec<(u32, &[u8])>, String> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let child = header(data, at).ok_or("a malformed WebM element")?;
        let size = child.size.ok_or("an element of unknown size inside the Tracks")?;
        let body = data.get(child.data..child.data + size).ok_or("a short WebM element")?;
        out.push((child.id, body));
        at = child.data + size;
    }
    Ok(out)
}

/// The first `A_OPUS` track of the Tracks element `data`: its number and its `OpusHead`.
fn opus_entry(data: &[u8]) -> Result<Option<(u64, Vec<u8>)>, String> {
    for (id, entry) in children(data)? {
        if id != TRACK_ENTRY {
            continue;
        }
        let (mut number, mut codec, mut head) = (None, None, None);
        for (field, value) in children(entry)? {
            match field {
                TRACK_NUMBER => number = Some(uint(value)),
                CODEC_ID => codec = Some(value),
                CODEC_PRIVATE => head = Some(value),
                _ => {}
            }
        }
        if codec.is_some_and(|codec| codec.strip_suffix(&[0]).unwrap_or(codec) == b"A_OPUS") {
            let number = number.ok_or("an Opus track with no number")?;
            let head = head.filter(|head| head.len() >= 19 && head.starts_with(b"OpusHead"));
            let head = head.ok_or("an Opus track with no OpusHead")?;
            return Ok(Some((number, head.to_vec())));
        }
    }
    Ok(None)
}

/// The frames of a block (`data`, a SimpleBlock's or a Block's) when it is of track `track`, by its lacing.
fn block_frames(data: &[u8], track: u64, out: &mut Vec<Vec<u8>>) -> Result<(), String> {
    let (width, number, _) = vint(data, 0, false).ok_or("a malformed WebM block")?;
    if number != track {
        return Ok(());
    }
    // the track number, the 16-bit time and the flags
    let flags = *data.get(width + 2).ok_or("a short WebM block")?;
    let rest = data.get(width + 3..).ok_or("a short WebM block")?;
    let lacing = (flags >> 1) & 0x03;
    if lacing == 0 {
        out.push(rest.to_vec());
        return Ok(());
    }
    let count = usize::from(*rest.first().ok_or("a short WebM block")?) + 1;
    if count > MAX_LACED {
        return Err("a WebM block with too many frames".to_string());
    }
    let mut at = 1;
    let mut sizes: Vec<usize> = Vec::with_capacity(count);
    match lacing {
        // Xiph: each size but the last as a run of 255s and the byte that ends it
        1 => {
            for _ in 1..count {
                let mut size = 0usize;
                loop {
                    let byte = *rest.get(at).ok_or("a short WebM lacing")?;
                    at += 1;
                    size += usize::from(byte);
                    if byte != 255 {
                        break;
                    }
                }
                sizes.push(size);
            }
        }
        // EBML: the first size, then each next as a signed difference
        3 => {
            let (first_width, first, _) = vint(rest, at, false).ok_or("a short WebM lacing")?;
            at += first_width;
            let mut size = i64::try_from(first).map_err(|_| "a WebM lacing too large")?;
            sizes.push(usize::try_from(size).map_err(|_| "a negative WebM frame size")?);
            for _ in 2..count {
                let (delta_width, raw, _) = vint(rest, at, false).ok_or("a short WebM lacing")?;
                at += delta_width;
                let bias = (1i64 << (7 * delta_width - 1)) - 1;
                size += i64::try_from(raw).map_err(|_| "a WebM lacing too large")? - bias;
                sizes.push(usize::try_from(size).map_err(|_| "a negative WebM frame size")?);
            }
        }
        // fixed: the frames share the rest equally
        _ => {
            let total = rest.len() - at;
            if total % count != 0 {
                return Err("a WebM block of fixed lacing that does not divide".to_string());
            }
            sizes.resize(count - 1, total / count);
        }
    }
    for size in sizes {
        let frame = rest.get(at..at + size).ok_or("a short WebM frame")?;
        out.push(frame.to_vec());
        at += size;
    }
    out.push(rest.get(at..).ok_or("a short WebM frame")?.to_vec());
    Ok(())
}

/// The Opus track of the WebM `bytes`. A file cut short (a recorder stopped mid-cluster) keeps the frames before the
/// cut.
///
/// # Errors
///
/// Not a WebM or Matroska file, no Opus track, no frames, or a malformed element before the first frame.
pub fn opus_track(bytes: &[u8]) -> Result<OpusTrack, String> {
    let ebml = header(bytes, 0)
        .filter(|ebml| ebml.id == EBML)
        .ok_or("not a WebM file")?;
    let ebml_size = ebml.size.ok_or("not a WebM file")?;
    let ebml_data = bytes
        .get(ebml.data..ebml.data + ebml_size)
        .ok_or("a short WebM header")?;
    let doc_type = children(ebml_data)?
        .into_iter()
        .find(|(id, _)| *id == DOC_TYPE)
        .map(|(_, value)| value.strip_suffix(&[0]).unwrap_or(value));
    if !matches!(doc_type, Some(b"webm") | Some(b"matroska")) {
        return Err("not a WebM file".to_string());
    }
    let mut at = ebml.data + ebml_size;
    let mut track = None;
    let mut packets = Vec::new();
    while at < bytes.len() {
        let Some(element) = header(bytes, at) else {
            break;
        };
        match element.id {
            // entered, not skipped: their children are read in turn, whatever their size says (none when written live)
            SEGMENT | CLUSTER | BLOCK_GROUP => at = element.data,
            TRACKS => {
                let size = element.size.ok_or("Tracks of unknown size")?;
                let data = bytes
                    .get(element.data..element.data + size)
                    .ok_or("short WebM Tracks")?;
                if track.is_none() {
                    track = opus_entry(data)?;
                }
                at = element.data + size;
            }
            SIMPLE_BLOCK | BLOCK => {
                let size = element.size.ok_or("a block of unknown size")?;
                let Some(data) = bytes.get(element.data..element.data + size) else {
                    // the file ends inside this block: what came before it is kept
                    break;
                };
                if let Some((number, _)) = &track {
                    block_frames(data, *number, &mut packets)?;
                }
                at = element.data + size;
            }
            _ => match element.size {
                Some(size) => at = element.data + size,
                None => return Err("a WebM element of unknown size".to_string()),
            },
        }
    }
    let (_, head) = track.ok_or("no Opus track in the WebM file")?;
    packets.retain(|packet| !packet.is_empty());
    if packets.is_empty() {
        return Err("no Opus audio in the WebM file".to_string());
    }
    Ok(OpusTrack { head, packets })
}

/// The Opus of the WebM `bytes` as an Ogg Opus file with stream `serial`, its packets as they were (its `OpusHead`,
/// with its channels and pre-skip, kept).
///
/// # Errors
///
/// As [`opus_track`], and a packet that is not Opus.
pub fn to_ogg_opus(bytes: &[u8], serial: u32) -> Result<Vec<u8>, String> {
    let track = opus_track(bytes)?;
    let mut writer = OggOpusWriter::with_head(Vec::new(), serial, &track.head).map_err(|e| e.to_string())?;
    let mut start = 0u64;
    for packet in &track.packets {
        let samples = opus_packet_samples(packet).ok_or("a frame of the WebM file is not Opus")?;
        writer.write(start, samples, packet).map_err(|e| e.to_string())?;
        start += u64::from(samples);
    }
    writer.finish().map(|(out, _)| out).map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "webm_tests.rs"]
mod tests;
