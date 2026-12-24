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

//! Opus in Ogg (RFC 3533, RFC 7845), written and read in house (plans/archive/Machine-Learning.md §2.1.1).
//!
//! - [`OggOpusWriter`]: the call recorder's audio files (plans/archive/Comms-Framework.md §6.4, §10.1). The first page
//!   holds `OpusHead`, the second `OpusTags`, then the packets as they came, never re-encoded. Each page's granule
//!   position is the 48 kHz sample count at the end of its last packet. A gap (packets that never came) is a jump in
//!   the granule positions at a page boundary, so a player keeps the timing and no audio is made up.
//! - [`packets`]: the packets of an Ogg file's first logical stream, whole across pages, read a page at a time.
//! - [`OpusFile`] and [`encode_opus`]: 48 kHz PCM encoded to an Ogg Opus file, a frame at a time (voicemail's messages
//!   and greetings, plans/archive/Comms-Framework.md §5.3); [`decode_opus`]: an Ogg Opus file back to 48 kHz PCM;
//!   [`decode_opus_timed`]: one back on its own timeline, a recorder's gaps as silence (a recording's transcript,
//!   plans/archive/Machine-Learning.md §2.9).

use std::borrow::Cow;
use std::io::{self, Write};

use crate::opus::{OpusDecoder, OpusEncoder, VOICE_BITRATE};
use crate::{FRAME, RATE};

/// The most lacing values in a page.
const MAX_SEGMENTS: usize = 255;
/// The biggest packet one page holds: 254 lacing values of 255 and a last one of 254.
pub const MAX_PACKET: usize = 255 * MAX_SEGMENTS - 1;
/// A page is written once it holds this much audio: one second.
const PAGE_SAMPLES: u64 = 48_000;

const HEADER_TYPE_CONTINUED: u8 = 0x01;
const HEADER_TYPE_FIRST: u8 = 0x02;
const HEADER_TYPE_LAST: u8 = 0x04;

/// The Ogg page checksum: CRC-32 with polynomial 0x04C11DB7, not reflected, starting at 0, over the page with its
/// checksum field zero.
pub fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (i, entry) in table.iter_mut().enumerate() {
            let mut r = (i as u32) << 24;
            for _ in 0..8 {
                r = if r & 0x8000_0000 != 0 {
                    (r << 1) ^ 0x04C1_1DB7
                } else {
                    r << 1
                };
            }
            *entry = r;
        }
        table
    });
    data.iter()
        .fold(0u32, |crc, b| (crc << 8) ^ table[(((crc >> 24) as u8) ^ b) as usize])
}

/// The 48 kHz samples an Opus packet holds, from its TOC byte (RFC 6716 §3.1); `None` for a malformed packet.
pub fn opus_packet_samples(packet: &[u8]) -> Option<u32> {
    let toc = *packet.first()?;
    let config = toc >> 3;
    let frame: u32 = match config {
        0..=11 => [480, 960, 1_920, 2_880][usize::from(config % 4)],
        12..=15 => [480, 960][usize::from(config % 2)],
        _ => [120, 240, 480, 960][usize::from(config % 4)],
    };
    let frames: u32 = match toc & 0x03 {
        0 => 1,
        1 | 2 => 2,
        _ => u32::from(*packet.get(1)? & 0x3F),
    };
    let samples = frame * frames;
    (frames > 0 && samples <= 5_760).then_some(samples)
}

/// Writes one Opus stream (mono, 48 kHz) as Ogg pages.
pub struct OggOpusWriter<W: Write> {
    out: W,
    serial: u32,
    sequence: u32,
    lacing: Vec<u8>,
    body: Vec<u8>,
    /// The granule position at the end of the last packet taken (in the page being filled or written).
    granule: u64,
    /// The granule position at the start of the page being filled.
    page_start: u64,
    pre_skip: u16,
    bytes: u64,
    packets: u64,
}

impl<W: Write> OggOpusWriter<W> {
    /// Starts a stream: the `OpusHead` and `OpusTags` pages. `pre_skip` is the encoder's delay in samples (0 for packets
    /// taken from the middle of a browser's stream).
    pub fn new(out: W, serial: u32, pre_skip: u16) -> io::Result<Self> {
        let mut head = Vec::with_capacity(19);
        head.extend_from_slice(b"OpusHead");
        head.push(1); // version
        head.push(1); // channels
        head.extend_from_slice(&pre_skip.to_le_bytes());
        head.extend_from_slice(&48_000u32.to_le_bytes()); // the input's rate
        head.extend_from_slice(&0i16.to_le_bytes()); // output gain
        head.push(0); // channel mapping family: mono or stereo
        Self::with_head(out, serial, &head)
    }

    /// Starts a stream with the `OpusHead` of another container (a WebM's `CodecPrivate`, [`crate::webm`]), its channels
    /// and pre-skip kept as they are.
    ///
    /// # Errors
    ///
    /// `head` is not an `OpusHead`, or the output fails.
    pub fn with_head(out: W, serial: u32, head: &[u8]) -> io::Result<Self> {
        if head.len() < 19 || !head.starts_with(b"OpusHead") {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "not an OpusHead"));
        }
        let pre_skip = u16::from_le_bytes([head[10], head[11]]);
        let mut writer = OggOpusWriter {
            out,
            serial,
            sequence: 0,
            lacing: Vec::new(),
            body: Vec::new(),
            granule: u64::from(pre_skip),
            page_start: 0,
            pre_skip,
            bytes: 0,
            packets: 0,
        };
        writer.page(HEADER_TYPE_FIRST, 0, &[head])?;
        let vendor = b"moqui";
        let mut tags = Vec::with_capacity(8 + 4 + vendor.len() + 4);
        tags.extend_from_slice(b"OpusTags");
        tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        tags.extend_from_slice(vendor);
        tags.extend_from_slice(&0u32.to_le_bytes()); // no comments
        writer.page(0, 0, &[&tags])?;
        Ok(writer)
    }

    /// Takes one packet that starts at granule position `start` (in samples from the stream's start, without the
    /// pre-skip) and lasts `samples`. A start past the end of the last packet is a gap: the page so far is written
    /// first, so the jump falls between pages. A start before it (a late or repeated packet) is dropped: false. So is
    /// a packet too big for one page (more than [`MAX_PACKET`] bytes; no Opus packet over RTP is), as packets are
    /// never continued on the next page.
    pub fn write(&mut self, start: u64, samples: u32, packet: &[u8]) -> io::Result<bool> {
        let start = start + u64::from(self.pre_skip);
        if start < self.granule || packet.len() > MAX_PACKET {
            return Ok(false);
        }
        if start > self.granule && !self.lacing.is_empty() {
            self.flush(0)?;
        }
        let needed = packet.len() / 255 + 1;
        if self.lacing.len() + needed > MAX_SEGMENTS {
            self.flush(0)?;
        }
        if self.lacing.is_empty() {
            self.page_start = start;
        }
        let mut left = packet.len();
        while left >= 255 {
            self.lacing.push(255);
            left -= 255;
        }
        self.lacing.push(left as u8);
        self.body.extend_from_slice(packet);
        self.granule = start + u64::from(samples);
        self.packets += 1;
        if self.granule - self.page_start >= PAGE_SAMPLES {
            self.flush(0)?;
        }
        Ok(true)
    }

    /// Writes the last page (end of stream) and gives the output back, with the bytes written in all.
    pub fn finish(mut self) -> io::Result<(W, u64)> {
        self.flush(HEADER_TYPE_LAST)?;
        self.out.flush()?;
        Ok((self.out, self.bytes))
    }

    /// The bytes written so far, and those waiting for their page.
    pub fn bytes(&self) -> u64 {
        self.bytes + self.body.len() as u64
    }

    /// The audio taken, in milliseconds: the last packet's end, gaps included.
    pub fn duration_ms(&self) -> u64 {
        (self.granule - u64::from(self.pre_skip)) / 48
    }

    /// The packets taken.
    pub fn packets(&self) -> u64 {
        self.packets
    }

    fn flush(&mut self, header_type: u8) -> io::Result<()> {
        if self.lacing.is_empty() && header_type != HEADER_TYPE_LAST {
            return Ok(());
        }
        let lacing = std::mem::take(&mut self.lacing);
        let body = std::mem::take(&mut self.body);
        self.page_laced(header_type, self.granule, &lacing, &body)
    }

    /// A page of whole packets.
    fn page(&mut self, header_type: u8, granule: u64, packets: &[&[u8]]) -> io::Result<()> {
        let mut lacing = Vec::new();
        let mut body = Vec::new();
        for packet in packets {
            let mut left = packet.len();
            while left >= 255 {
                lacing.push(255);
                left -= 255;
            }
            lacing.push(left as u8);
            body.extend_from_slice(packet);
        }
        self.page_laced(header_type, granule, &lacing, &body)
    }

    fn page_laced(&mut self, header_type: u8, granule: u64, lacing: &[u8], body: &[u8]) -> io::Result<()> {
        debug_assert!(
            lacing.len() <= MAX_SEGMENTS,
            "an Ogg page has at most 255 segments, got {}",
            lacing.len()
        );
        debug_assert!(
            header_type & HEADER_TYPE_CONTINUED == 0,
            "packets are never split across pages"
        );
        let mut page = Vec::with_capacity(27 + lacing.len() + body.len());
        page.extend_from_slice(b"OggS");
        page.push(0); // version
        page.push(header_type);
        page.extend_from_slice(&granule.to_le_bytes());
        page.extend_from_slice(&self.serial.to_le_bytes());
        page.extend_from_slice(&self.sequence.to_le_bytes());
        page.extend_from_slice(&[0; 4]); // the checksum, below
        page.push(lacing.len() as u8);
        page.extend_from_slice(lacing);
        page.extend_from_slice(body);
        let crc = crc32(&page);
        page[22..26].copy_from_slice(&crc.to_le_bytes());
        self.out.write_all(&page)?;
        self.sequence += 1;
        self.bytes += page.len() as u64;
        Ok(())
    }
}

/// A page's granule position and the packets that end on it, less those of no bytes. A packet within a page is a slice of
/// the file.
type Page<'a> = (u64, Vec<Cow<'a, [u8]>>);

/// The pages of an Ogg file's first logical stream (RFC 3533), read one at a time, so what is held at once does not go by
/// what the file declares: a packet continued onto the next page belongs to the page it ends on, and pages of other
/// streams are skipped. Ends after the first error.
struct Pages<'a> {
    rest: &'a [u8],
    serial: Option<u32>,
    /// What came so far of a packet that goes on on the next page.
    partial: Vec<u8>,
}

impl<'a> Pages<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Pages {
            rest: bytes,
            serial: None,
            partial: Vec::new(),
        }
    }

    /// The next page of the stream, `None` at the file's end.
    fn read(&mut self) -> Result<Option<Page<'a>>, String> {
        while !self.rest.is_empty() {
            let rest = self.rest;
            let header = rest.get(..27).ok_or("a short Ogg page")?;
            if &header[..4] != b"OggS" {
                return Err("not an Ogg page".to_string());
            }
            let granule = u64::from_le_bytes(header[6..14].try_into().map_err(|_| "a short Ogg page")?);
            let segments = usize::from(header[26]);
            let lacing = rest.get(27..27 + segments).ok_or("a short Ogg page")?;
            let body_len: usize = lacing.iter().map(|l| usize::from(*l)).sum();
            let body = rest
                .get(27 + segments..27 + segments + body_len)
                .ok_or("a short Ogg page")?;
            let page_serial = u32::from_le_bytes([header[14], header[15], header[16], header[17]]);
            self.rest = &rest[27 + segments + body_len..];
            if *self.serial.get_or_insert(page_serial) != page_serial {
                continue;
            }
            let mut ended = Vec::new();
            let (mut start, mut at) = (0, 0);
            for size in lacing {
                at += usize::from(*size);
                if *size == 255 {
                    continue;
                }
                let last = &body[start..at];
                start = at;
                if self.partial.is_empty() {
                    if !last.is_empty() {
                        ended.push(Cow::Borrowed(last));
                    }
                } else {
                    let mut packet = std::mem::take(&mut self.partial);
                    packet.extend_from_slice(last);
                    ended.push(Cow::Owned(packet));
                }
            }
            self.partial.extend_from_slice(&body[start..]);
            return Ok(Some((granule, ended)));
        }
        Ok(None)
    }
}

impl<'a> Iterator for Pages<'a> {
    type Item = Result<Page<'a>, String>;

    fn next(&mut self) -> Option<Self::Item> {
        let page = self.read().transpose();
        if matches!(page, Some(Err(_))) {
            self.rest = &[];
        }
        page
    }
}

/// A packet as it is read: a slice of the file where one page holds it whole.
pub type Packet<'a> = Result<Cow<'a, [u8]>, String>;

/// The packets of an Ogg file's first logical stream, its headers included, whole across pages (RFC 3533) and read a page
/// at a time; one of no bytes is left out. Pages of other streams are skipped. Ends after the first error.
pub fn packets(bytes: &[u8]) -> impl Iterator<Item = Packet<'_>> {
    Pages::new(bytes).flat_map(|page| match page {
        Ok((_, packets)) => packets.into_iter().map(Ok).collect(),
        Err(error) => vec![Err(error)],
    })
}

/// The pre-skip an `OpusHead` packet gives, counted at 48 kHz (RFC 7845 §4.2).
fn pre_skip_of(head: &[u8]) -> Result<u16, String> {
    if head.len() < 19 || !head.starts_with(b"OpusHead") {
        return Err("not Ogg Opus".to_string());
    }
    Ok(u16::from_le_bytes([head[10], head[11]]))
}

/// An Ogg Opus file's pre-skip at 48 kHz, and its audio packets: those after its `OpusHead` and its `OpusTags`.
pub(crate) fn opus_packets(bytes: &[u8]) -> Result<(u16, impl Iterator<Item = Packet<'_>>), String> {
    let mut packets = packets(bytes);
    let pre_skip = pre_skip_of(&packets.next().ok_or("an empty Ogg file")??)?;
    if let Some(tags) = packets.next() {
        tags?;
    }
    Ok((pre_skip, packets))
}

/// An Ogg Opus file as mono floats at `rate` (8, 12, 16, 24 or 48 kHz, which Opus decodes to directly), at most
/// `max_seconds`: [`decode_opus`]'s steps with no 48 kHz copy and no resampling, so a long recording made 16 kHz for a
/// speech model holds a third of the samples, once.
pub fn decode_opus_at(bytes: &[u8], rate: u32, max_seconds: usize) -> Result<Vec<f32>, String> {
    let (pre_skip, packets) = opus_packets(bytes)?;
    let pre_skip = usize::from(pre_skip) * rate as usize / RATE as usize;
    let mut decoder = OpusDecoder::at_rate(rate).map_err(|e| e.to_string())?;
    let limit = max_seconds.saturating_mul(rate as usize).saturating_add(pre_skip);
    let mut out = Vec::new();
    for packet in packets {
        decoder.decode_f32(&packet?, &mut out).map_err(|e| e.to_string())?;
        if out.len() >= limit {
            break;
        }
    }
    out.truncate(limit);
    out.drain(..pre_skip.min(out.len()));
    Ok(out)
}

/// An Ogg Opus file as 48 kHz mono, at most `max_seconds`: its `OpusHead`, its `OpusTags`, then its packets decoded,
/// less the pre-skip.
pub fn decode_opus(bytes: &[u8], max_seconds: usize) -> Result<Vec<i16>, String> {
    let (pre_skip, packets) = opus_packets(bytes)?;
    let pre_skip = usize::from(pre_skip);
    let mut decoder = OpusDecoder::new().map_err(|e| e.to_string())?;
    let limit = max_seconds.saturating_mul(RATE as usize).saturating_add(pre_skip);
    let mut out = Vec::new();
    for packet in packets {
        decoder.decode(&packet?, &mut out).map_err(|e| e.to_string())?;
        if out.len() >= limit {
            break;
        }
    }
    out.truncate(limit);
    Ok(out.split_off(pre_skip.min(out.len())))
}

/// An Ogg Opus file as mono at `rate` (8, 12, 16, 24 or 48 kHz) on its own timeline, at most `max_seconds`: a gap the
/// recorder left (a jump in the granule positions between pages, [`OggOpusWriter::write`]: packets that never came, a
/// muted track) comes out as that much silence, so a sample's place is its time in the file. A speech job uses it to
/// put a recording's words at the time they were said (plans/archive/Machine-Learning.md §2.9). The pre-skip is
/// dropped, as [`decode_opus`] drops it.
///
/// # Errors
///
/// Not Ogg Opus, a rate Opus does not decode to, or a packet that does not decode.
pub fn decode_opus_timed(bytes: &[u8], rate: u32, max_seconds: usize) -> Result<Vec<i16>, String> {
    let to_rate = |samples48: u64| usize::try_from(samples48 * u64::from(rate) / u64::from(RATE)).unwrap_or(usize::MAX);
    let mut decoder = OpusDecoder::at_rate(rate).map_err(|e| e.to_string())?;
    let mut pages = Pages::new(bytes);
    let (_, first) = pages.next().ok_or("an empty Ogg file")??;
    let pre_skip = u64::from(pre_skip_of(first.first().map_or(&[][..], |head| &head[..]))?);
    let limit = max_seconds
        .saturating_mul(rate as usize)
        .saturating_add(to_rate(pre_skip));
    let mut out: Vec<i16> = Vec::new();
    // the 48 kHz position of the end of what is out, the pre-skip counted as the granule positions count it
    let mut position: u64 = 0;
    // the headers' pages (OpusHead, OpusTags) carry granule 0 and no audio
    let mut tags = true;
    'pages: for page in pages {
        let (granule, audio) = page?;
        if audio.is_empty() {
            continue;
        }
        if std::mem::take(&mut tags) {
            continue;
        }
        let page_samples: u64 = audio
            .iter()
            .map(|p| u64::from(opus_packet_samples(p).unwrap_or(0)))
            .sum();
        // -1: no packet ends on the page; otherwise a start past what is out is a gap, filled with silence
        if granule != u64::MAX {
            let start = granule.saturating_sub(page_samples);
            if start > position {
                let gap = to_rate(start - position).min(limit.saturating_sub(out.len()));
                out.resize(out.len() + gap, 0);
                position = start;
            }
        }
        for packet in audio {
            decoder.decode(&packet, &mut out).map_err(|e| e.to_string())?;
            position += u64::from(opus_packet_samples(&packet).unwrap_or(0));
            if out.len() >= limit {
                break 'pages;
            }
        }
    }
    out.truncate(limit);
    Ok(out.split_off(to_rate(pre_skip).min(out.len())))
}

/// The encoder's delay in samples, which a player skips (RFC 7845 §4.2).
pub const PRE_SKIP: u16 = 312;

/// Writes 48 kHz mono audio as Ogg Opus, a frame (20 ms) at a time.
pub struct OpusFile<W: Write> {
    writer: OggOpusWriter<W>,
    encoder: OpusEncoder,
    frames: u64,
}

impl<W: Write> OpusFile<W> {
    pub fn new(out: W, serial: u32) -> Result<Self, String> {
        Ok(OpusFile {
            writer: OggOpusWriter::new(out, serial, PRE_SKIP).map_err(|e| e.to_string())?,
            encoder: OpusEncoder::new(VOICE_BITRATE).map_err(|e| e.to_string())?,
            frames: 0,
        })
    }

    /// One frame of [`FRAME`] samples (a shorter one is padded with silence).
    pub fn push(&mut self, pcm: &[i16]) -> Result<(), String> {
        let mut frame = [0i16; FRAME];
        let n = pcm.len().min(FRAME);
        frame[..n].copy_from_slice(&pcm[..n]);
        let packet = self.encoder.encode(&frame).map_err(|e| e.to_string())?;
        self.writer
            .write(self.frames * FRAME as u64, FRAME as u32, packet)
            .map_err(|e| e.to_string())?;
        self.frames += 1;
        Ok(())
    }

    /// The audio taken, in milliseconds.
    pub fn duration_ms(&self) -> u64 {
        self.frames * 20
    }

    /// The last page written, and the output back.
    pub fn finish(mut self) -> Result<W, String> {
        // the encoder's delay: a frame of silence flushes the last of the audio out of it
        let silence = [0i16; FRAME];
        if let Ok(packet) = self.encoder.encode(&silence) {
            let _ = self.writer.write(self.frames * FRAME as u64, FRAME as u32, packet);
        }
        self.writer.finish().map(|(out, _)| out).map_err(|e| e.to_string())
    }
}

/// 48 kHz mono audio as an Ogg Opus file.
pub fn encode_opus(pcm: &[i16], serial: u32) -> Result<Vec<u8>, String> {
    let mut file = OpusFile::new(Vec::new(), serial)?;
    for frame in pcm.chunks(FRAME) {
        file.push(frame)?;
    }
    file.finish()
}

#[cfg(test)]
#[path = "ogg_tests.rs"]
mod tests;
