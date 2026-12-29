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
//! MediaRecorder made (plans/archive/Media.md §2.5 "Chat"), kept as Ogg Opus, which every browser plays and the server decodes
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

/// The children of a master element of known size, `data` its bytes: each (id, its data), read one at a time. Ends after
/// the first error.
fn children(data: &[u8]) -> impl Iterator<Item = Result<(u32, &[u8]), String>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        (at < data.len()).then(|| {
            let child = child_at(data, at);
            at = child.as_ref().map_or(data.len(), |(_, _, end)| *end);
            child.map(|(id, body, _)| (id, body))
        })
    })
}

/// The element at `at` in a master element's `data`: its id, its data, and where it ends.
fn child_at(data: &[u8], at: usize) -> Result<(u32, &[u8], usize), String> {
    let child = header(data, at).ok_or("a malformed WebM element")?;
    let size = child.size.ok_or("an element of unknown size inside the Tracks")?;
    let end = end_of(child.data, size)?;
    let body = data.get(child.data..end).ok_or("a short WebM element")?;
    Ok((child.id, body, end))
}

/// The end of an element whose data starts at `data` and is `size` long, when it fits in memory's numbers.
fn end_of(data: usize, size: usize) -> Result<usize, String> {
    data.checked_add(size)
        .ok_or_else(|| "a WebM element too large".to_string())
}

/// Whether `head` is an `OpusHead` this module writes into Ogg as it is (RFC 7845 §5.1): version 0.x, one or two
/// channels with mapping family 0, or a mapping table as long as its channels say.
fn valid_head(head: &[u8]) -> bool {
    if head.len() < 19 || !head.starts_with(b"OpusHead") || head[8] >> 4 != 0 {
        return false;
    }
    let channels = usize::from(head[9]);
    match head[18] {
        0 => (1..=2).contains(&channels) && head.len() == 19,
        _ => channels >= 1 && head.len() == 21 + channels,
    }
}

/// The first `A_OPUS` track of the Tracks element `data`: its number and its `OpusHead`.
fn opus_entry(data: &[u8]) -> Result<Option<(u64, &[u8])>, String> {
    for child in children(data) {
        let (id, entry) = child?;
        if id != TRACK_ENTRY {
            continue;
        }
        let (mut number, mut codec, mut head) = (None, None, None);
        for child in children(entry) {
            let (field, value) = child?;
            match field {
                TRACK_NUMBER => number = Some(uint(value)),
                CODEC_ID => codec = Some(value),
                CODEC_PRIVATE => head = Some(value),
                _ => {}
            }
        }
        if codec.is_some_and(|codec| codec.strip_suffix(&[0]).unwrap_or(codec) == b"A_OPUS") {
            let number = number.ok_or("an Opus track with no number")?;
            let head = head.filter(|head| valid_head(head));
            let head = head.ok_or("an Opus track with no OpusHead this server reads")?;
            return Ok(Some((number, head)));
        }
    }
    Ok(None)
}

/// The frames of a block (`data`, a SimpleBlock's or a Block's), when it is of track `track`, each given to `frame` in
/// turn by its lacing, none held.
fn block_frames(data: &[u8], track: u64, frame: &mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
    let (width, number, _) = vint(data, 0, false).ok_or("a malformed WebM block")?;
    if number != track {
        return Ok(());
    }
    // the track number, the 16-bit time and the flags
    let flags = *data.get(width + 2).ok_or("a short WebM block")?;
    let rest = data.get(width + 3..).ok_or("a short WebM block")?;
    let lacing = (flags >> 1) & 0x03;
    if lacing == 0 {
        return frame(rest);
    }
    let count = usize::from(*rest.first().ok_or("a short WebM block")?) + 1;
    if count > MAX_LACED {
        return Err("a WebM block with too many frames".to_string());
    }
    let short = || "a short WebM lacing".to_string();
    let mut at = 1usize;
    let mut sizes: Vec<usize> = Vec::with_capacity(count);
    match lacing {
        // Xiph: each size but the last as a run of 255s and the byte that ends it
        1 => {
            for _ in 1..count {
                let mut size = 0usize;
                loop {
                    let byte = *rest.get(at).ok_or_else(short)?;
                    at += 1;
                    size = size.checked_add(usize::from(byte)).ok_or_else(short)?;
                    if byte != 255 {
                        break;
                    }
                }
                sizes.push(size);
            }
        }
        // EBML: the first size, then each next as a signed difference
        3 => {
            let (first_width, first, _) = vint(rest, at, false).ok_or_else(short)?;
            at += first_width;
            let mut size = i64::try_from(first).map_err(|_| short())?;
            sizes.push(usize::try_from(size).map_err(|_| "a negative WebM frame size")?);
            for _ in 2..count {
                let (delta_width, raw, _) = vint(rest, at, false).ok_or_else(short)?;
                at += delta_width;
                let bias = (1i64 << (7 * delta_width - 1)) - 1;
                let delta = i64::try_from(raw).map_err(|_| short())? - bias;
                size = size.checked_add(delta).ok_or_else(short)?;
                sizes.push(usize::try_from(size).map_err(|_| "a negative WebM frame size")?);
            }
        }
        // fixed: the frames share the rest equally
        _ => {
            let total = rest.len().saturating_sub(at);
            if total % count != 0 {
                return Err("a WebM block of fixed lacing that does not divide".to_string());
            }
            sizes.resize(count - 1, total / count);
        }
    }
    for size in sizes {
        let end = at.checked_add(size).ok_or_else(short)?;
        frame(rest.get(at..end).ok_or("a short WebM frame")?)?;
        at = end;
    }
    frame(rest.get(at..).ok_or("a short WebM frame")?)
}

/// A part of a WebM's Opus track, as [`scan`] gives it.
enum Part<'a> {
    /// Its `OpusHead`, before any frame.
    Head(&'a [u8]),
    Frame(&'a [u8]),
}

/// The Opus track of the WebM `bytes`, its `OpusHead` and then its frames, in order, given to `sink`, none held. A file
/// cut short (a recorder stopped mid-cluster) gives the frames before the cut.
fn scan(bytes: &[u8], sink: &mut dyn FnMut(Part<'_>) -> Result<(), String>) -> Result<(), String> {
    let ebml = header(bytes, 0)
        .filter(|ebml| ebml.id == EBML)
        .ok_or("not a WebM file")?;
    let ebml_size = ebml.size.ok_or("not a WebM file")?;
    let ebml_end = end_of(ebml.data, ebml_size)?;
    let ebml_data = bytes.get(ebml.data..ebml_end).ok_or("a short WebM header")?;
    let doc_type = children(ebml_data)
        .find(|child| !matches!(child, Ok((id, _)) if *id != DOC_TYPE))
        .transpose()?
        .map(|(_, value)| value.strip_suffix(&[0]).unwrap_or(value));
    if !matches!(doc_type, Some(b"webm") | Some(b"matroska")) {
        return Err("not a WebM file".to_string());
    }
    let mut at = ebml_end;
    let mut track = None;
    while at < bytes.len() {
        let Some(element) = header(bytes, at) else {
            break;
        };
        match element.id {
            // entered, not skipped: their children are read in turn, whatever their size says (none when written live)
            SEGMENT | CLUSTER | BLOCK_GROUP => at = element.data,
            TRACKS => {
                let end = end_of(element.data, element.size.ok_or("Tracks of unknown size")?)?;
                let data = bytes.get(element.data..end).ok_or("short WebM Tracks")?;
                if track.is_none() {
                    if let Some((number, opus_head)) = opus_entry(data)? {
                        sink(Part::Head(opus_head))?;
                        track = Some(number);
                    }
                }
                at = end;
            }
            SIMPLE_BLOCK | BLOCK => {
                let end = end_of(element.data, element.size.ok_or("a block of unknown size")?)?;
                let Some(data) = bytes.get(element.data..end) else {
                    // the file ends inside this block: what came before it is kept
                    break;
                };
                if let Some(number) = track {
                    block_frames(data, number, &mut |frame| sink(Part::Frame(frame)))?;
                }
                at = end;
            }
            _ => match element.size {
                Some(size) => at = end_of(element.data, size)?,
                None => return Err("a WebM element of unknown size".to_string()),
            },
        }
    }
    if track.is_none() {
        return Err("no Opus track in the WebM file".to_string());
    }
    Ok(())
}

/// The Opus track of the WebM `bytes`, its packets collected (for tests and small files; [`to_ogg_opus`] holds none).
///
/// # Errors
///
/// Not a WebM or Matroska file, no Opus track, no frames, or a malformed element before the first frame.
pub fn opus_track(bytes: &[u8]) -> Result<OpusTrack, String> {
    let mut opus_head = Vec::new();
    let mut packets = Vec::new();
    scan(bytes, &mut |part| {
        match part {
            Part::Head(head) => opus_head = head.to_vec(),
            Part::Frame(packet) if !packet.is_empty() => packets.push(packet.to_vec()),
            Part::Frame(_) => {}
        }
        Ok(())
    })?;
    if packets.is_empty() {
        return Err("no Opus audio in the WebM file".to_string());
    }
    Ok(OpusTrack {
        head: opus_head,
        packets,
    })
}

/// An Ogg Opus file remuxed from a WebM, and its length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remuxed {
    pub ogg: Vec<u8>,
    pub duration_ms: u64,
}

/// The Opus of the WebM `bytes` as an Ogg Opus file with stream `serial`, its packets written as they are read (its
/// `OpusHead`, with its channels and pre-skip, kept), and its length.
///
/// # Errors
///
/// As [`opus_track`], and a packet that is not Opus.
pub fn to_ogg_opus(bytes: &[u8], serial: u32) -> Result<Remuxed, String> {
    let mut writer: Option<OggOpusWriter<Vec<u8>>> = None;
    let mut start = 0u64;
    scan(bytes, &mut |part| match part {
        Part::Head(head) => {
            writer = Some(OggOpusWriter::with_head(Vec::new(), serial, head).map_err(|e| e.to_string())?);
            Ok(())
        }
        Part::Frame(packet) => {
            let (Some(writer), false) = (writer.as_mut(), packet.is_empty()) else {
                return Ok(());
            };
            let samples = opus_packet_samples(packet).ok_or("a frame of the WebM file is not Opus")?;
            writer.write(start, samples, packet).map_err(|e| e.to_string())?;
            start += u64::from(samples);
            Ok(())
        }
    })?;
    let writer = writer.ok_or("no Opus track in the WebM file")?;
    if start == 0 {
        return Err("no Opus audio in the WebM file".to_string());
    }
    let ogg = writer.finish().map(|(out, _)| out).map_err(|e| e.to_string())?;
    Ok(Remuxed {
        ogg,
        duration_ms: start / 48,
    })
}

#[cfg(test)]
#[path = "webm_tests.rs"]
mod tests;
