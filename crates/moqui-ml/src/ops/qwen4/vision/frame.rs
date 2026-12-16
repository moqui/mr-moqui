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

//! What an encoded image's own bytes say before a decoder is given them: the size of the frame inside, which a decoder
//! allocates for and a small header around it can deny, whether the file was cut, and what decoding it takes.

use image::ImageFormat;

/// An image's inner frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Frame {
    /// The largest frame a decoder would make, when the format has one apart from the image's own size.
    pub size: Option<(u32, u32)>,
    /// The most bytes a pixel of the image takes while it is decoded, the output's among them, where it is more than the
    /// output's own.
    pub bytes: u64,
}

/// The inner frame of `bytes`, or why they are refused. A file too short or odd to tell is left to its decoder, which
/// refuses it.
pub(super) fn frame(format: ImageFormat, bytes: &[u8]) -> Result<Frame, &'static str> {
    let none = Frame { size: None, bytes: 0 };
    match format {
        ImageFormat::Jpeg => jpeg(bytes),
        ImageFormat::WebP => Ok(webp(bytes)),
        ImageFormat::Gif => Ok(gif(bytes).unwrap_or(none)),
        _ => Ok(none),
    }
}

fn u16_le(bytes: &[u8], at: usize) -> Option<u32> {
    let two = bytes.get(at..)?.first_chunk::<2>()?;
    Some(u16::from_le_bytes(*two).into())
}

/// A JPEG's markers from its beginning to its end. One with no end was cut: its decoder would make the rest grey.
fn jpeg(bytes: &[u8]) -> Result<Frame, &'static str> {
    const CUT: &str = "the file is cut: the JPEG has no end";
    // components, and whether all of them are decoded at once, with no coefficients kept for a later scan
    let (mut components, mut kept) = (0u64, false);
    let (mut scanned, mut at) = (false, 2);
    loop {
        at += bytes
            .get(at..)
            .and_then(|rest| rest.iter().position(|b| *b == 0xff))
            .ok_or(CUT)?;
        let marker = *bytes.get(at + 1).ok_or(CUT)?;
        match marker {
            // a fill byte
            0xff => {
                at += 1;
                continue;
            }
            // the end
            0xd9 => break,
            // a byte of 255 in the data, a restart, or a marker alone
            0x00 | 0x01 | 0xd0..=0xd8 => {
                at += 2;
                continue;
            }
            _ => {}
        }
        let segment = bytes.get(at + 2..).ok_or(CUT)?;
        let length = segment
            .first_chunk::<2>()
            .map(|two| u16::from_be_bytes(*two))
            .ok_or(CUT)?;
        match marker {
            // a frame's header: its length, precision, height and width, then its components
            0xc0..=0xc2 => {
                components = segment.get(7).copied().unwrap_or(0).into();
                kept |= marker == 0xc2;
            }
            0xda if !scanned => {
                scanned = true;
                kept |= u64::from(segment.get(2).copied().unwrap_or(0)) < components;
            }
            _ => {}
        }
        at += 2 + usize::from(length);
    }
    // a 16 bit coefficient for each component of a pixel, beside the three bytes of the output
    let bytes = if kept { 3 + 2 * components } else { 3 };
    Ok(Frame { size: None, bytes })
}

/// A WebP's frames: every bitstream of the file, at the top or in an animation's frame, says its own size.
fn webp(bytes: &[u8]) -> Frame {
    let mut found = Webp::default();
    found.chunks(bytes.get(12..).unwrap_or_default(), false);
    // The planes of a lossy frame (1.5), its transparency (5, as it is unpacked), the frame and the canvas of an
    // animation (4 each), and the output; a lossless one is unpacked to 4 and copied.
    let bytes = match (found.animated, found.alpha) {
        (true, _) => 15,
        (false, true) => 11,
        (false, false) => 8,
    };
    Frame {
        size: Some(found.largest),
        bytes,
    }
}

#[derive(Default)]
struct Webp {
    largest: (u32, u32),
    alpha: bool,
    animated: bool,
}

impl Webp {
    /// The chunks of `rest`, at the top or `inside` an animation's frame, which holds no other.
    fn chunks(&mut self, mut rest: &[u8], inside: bool) {
        while let Some((head, data)) = rest.split_first_chunk::<8>() {
            let [a, b, c, d, length @ ..] = *head;
            let length = u32::from_le_bytes(length) as usize;
            let chunk = data.get(..length).unwrap_or(data);
            let size = match &[a, b, c, d] {
                // an animation's frame: 16 bytes of its own, then chunks
                b"ANMF" if !inside => {
                    self.animated = true;
                    self.chunks(chunk.get(16..).unwrap_or_default(), true);
                    None
                }
                b"ALPH" => {
                    self.alpha = true;
                    None
                }
                b"VP8 " => u16_le(chunk, 6)
                    .zip(u16_le(chunk, 8))
                    .map(|(w, h)| (w & 0x3fff, h & 0x3fff)),
                b"VP8L" => {
                    let bits = chunk.get(1..).and_then(|rest| rest.first_chunk::<4>());
                    let bits = bits.map(|bits| u32::from_le_bytes(*bits));
                    bits.map(|bits| ((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
                }
                _ => None,
            };
            if let Some((width, height)) = size {
                self.largest = (self.largest.0.max(width), self.largest.1.max(height));
            }
            rest = data.get(length.saturating_add(length % 2)..).unwrap_or_default();
        }
    }
}

/// A GIF's first frame, which need not be the size of its screen.
fn gif(bytes: &[u8]) -> Option<Frame> {
    let table = |flags: u8| {
        if flags & 0x80 == 0 {
            0
        } else {
            3usize << ((flags & 7) + 1)
        }
    };
    let mut at = 13 + table(*bytes.get(10)?);
    loop {
        match bytes.get(at)? {
            // an extension: its kind, then blocks by their lengths to an empty one
            0x21 => {
                at += 2;
                loop {
                    let length = usize::from(*bytes.get(at)?);
                    at += 1 + length;
                    if length == 0 {
                        break;
                    }
                }
            }
            0x2c => break,
            _ => return None,
        }
    }
    let size = Some((u16_le(bytes, at + 5)?, u16_le(bytes, at + 7)?));
    Some(Frame { size, bytes: 8 })
}

#[cfg(test)]
#[path = "frame_tests.rs"]
mod tests;
