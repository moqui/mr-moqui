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

//! How many pixels a picture says it has, from its header alone: a small file may open to gigabytes in whatever draws it.
//! Read here and not by the decoders of the `image` module, which not every build has and which take a whole jpeg in
//! memory for its size. Nothing is decoded, and no more than a few hundred bytes are read at a time.

use super::super::source::ByteSource;

/// What [`of`] tells of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pixels {
    /// No picture of a kind that is measured.
    NoPicture,
    /// A picture whose size cannot be read.
    Unread,
    /// A picture of this many pixels.
    Count(u64),
}

/// The most segments of a jpeg, directories of a tiff and boxes of a heic or avif that are looked through.
const MOST_PARTS: usize = 4096;

/// The sizes a bmp's second header may have: what tells one from a text that begins with BM. The bytes between them that are
/// kept for programs may hold anything.
const BMP_HEADERS: [u64; 8] = [12, 16, 40, 52, 56, 64, 108, 124];

/// The pixels of the picture `content` is, by its first bytes (`head`) and never its name.
pub(super) fn of(head: &[u8], content: &dyn ByteSource) -> Pixels {
    match measured(head, content) {
        None => Pixels::NoPicture,
        // no side is 0: a decoder that takes one would find the size elsewhere
        Some(Some((width, height))) if width > 0 && height > 0 => Pixels::Count(width.saturating_mul(height)),
        Some(_) => Pixels::Unread,
    }
}

/// The width and height that the picture `content` says it has, as it is stored; none when it is no picture or says none.
pub(crate) fn sides(head: &[u8], content: &dyn ByteSource) -> Option<(u64, u64)> {
    measured(head, content).flatten()
}

/// The sides, none within when they cannot be read, of a picture.
fn measured(head: &[u8], content: &dyn ByteSource) -> Option<Option<(u64, u64)>> {
    Some(if head.starts_with(&[0xff, 0xd8, 0xff]) {
        jpeg(content)
    } else if head.starts_with(super::PNG_MAGIC) {
        both(big(head, 16, 4), big(head, 20, 4))
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        both(little(head, 6, 2), little(head, 8, 2))
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        webp(head)
    } else if head.starts_with(b"BM") && is_bmp(head) {
        bmp(head)
    } else if [b"II*\0", b"MM\0*", b"II+\0", b"MM\0+"]
        .iter()
        .any(|magic| head.starts_with(*magic))
    {
        tiff(head, content)
    } else if head.get(4..8) == Some(b"ftyp") && is_heif(head) {
        heif(content)
    } else {
        return None;
    })
}

fn both(width: Option<u64>, height: Option<u64>) -> Option<(u64, u64)> {
    Some((width?, height?))
}

fn larger(one: Option<(u64, u64)>, other: (u64, u64)) -> (u64, u64) {
    match one {
        Some(one) if one.0.saturating_mul(one.1) >= other.0.saturating_mul(other.1) => one,
        _ => other,
    }
}

/// The number of `size` bytes at `at`, its first byte the highest; none past the end.
fn big(bytes: &[u8], at: usize, size: usize) -> Option<u64> {
    let bytes = bytes.get(at..at.checked_add(size)?)?;
    Some(bytes.iter().fold(0, |number, byte| (number << 8) | u64::from(*byte)))
}

/// The same, its first byte the lowest.
fn little(bytes: &[u8], at: usize, size: usize) -> Option<u64> {
    let bytes = bytes.get(at..at.checked_add(size)?)?;
    Some(
        bytes
            .iter()
            .rev()
            .fold(0, |number, byte| (number << 8) | u64::from(*byte)),
    )
}

/// The frame header (SOF) that comes before the first scan.
fn jpeg(content: &dyn ByteSource) -> Option<(u64, u64)> {
    let mut at = 2;
    for _ in 0..MOST_PARTS {
        let part = content.read_at(at, 9).ok()?;
        if part.first() != Some(&0xff) {
            return None;
        }
        match *part.get(1)? {
            // a fill byte before a marker
            0xff => at += 1,
            // markers with no length: TEM and the restarts
            0x01 | 0xd0..=0xd7 => at += 2,
            // the picture's data, or its end, before any frame
            0xd9 | 0xda => return None,
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => return both(big(&part, 7, 2), big(&part, 5, 2)),
            _ => at += 2 + big(&part, 2, 2).filter(|length| *length >= 2)?,
        }
    }
    None
}

/// The canvas of an extended webp, else the picture's own size.
fn webp(head: &[u8]) -> Option<(u64, u64)> {
    match head.get(12..16)? {
        b"VP8X" => both(
            little(head, 24, 3).map(|side| side + 1),
            little(head, 27, 3).map(|side| side + 1),
        ),
        b"VP8L" if head.get(20) == Some(&0x2f) => {
            let bits = little(head, 21, 4)?;
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8 " if head.get(23..26) == Some(&[0x9d, 0x01, 0x2a]) => both(
            little(head, 26, 2).map(|side| side & 0x3fff),
            little(head, 28, 2).map(|side| side & 0x3fff),
        ),
        _ => None,
    }
}

/// A file that ends before its second header is one when the bytes for programs are 0, as they nearly always are.
fn is_bmp(head: &[u8]) -> bool {
    little(head, 14, 4).map_or(head.get(6..10) == Some(&[0; 4]), |size| BMP_HEADERS.contains(&size))
}

/// A height below 0 is a picture kept from the top down.
fn bmp(head: &[u8]) -> Option<(u64, u64)> {
    let side = |at| {
        let side = u32::try_from(little(head, at, 4)?).ok()?;
        Some(u64::from(i32::from_ne_bytes(side.to_ne_bytes()).unsigned_abs()))
    };
    if little(head, 14, 4)? == 12 {
        return both(little(head, 18, 2), little(head, 20, 2));
    }
    both(side(18), side(22))
}

/// The largest page of a tiff, or of a BigTIFF: the pages are a chain of directories.
fn tiff(head: &[u8], content: &dyn ByteSource) -> Option<(u64, u64)> {
    let number = if head.starts_with(b"II") { little } else { big };
    // the sizes of an offset, of the count of a directory's entries, and of an entry
    let (offset, count, entry) = if number(head, 2, 2)? == 43 {
        (8, 8, 20)
    } else {
        (4, 2, 12)
    };
    let mut at = number(head, if offset == 8 { 8 } else { 4 }, offset)?;
    let mut largest = None;
    for _ in 0..MOST_PARTS {
        if at == 0 {
            return largest;
        }
        let entries = usize::try_from(number(&content.read_at(at, count).ok()?, 0, count)?).ok()?;
        if entries > MOST_PARTS {
            return None;
        }
        let from = at.checked_add(count as u64)?;
        let directory = content.read_at(from, entries * entry + offset).ok()?;
        let side = |tag| {
            let found = directory
                .chunks_exact(entry)
                .take(entries)
                .find(|item| number(item, 0, 2) == Some(tag))?;
            // a short, a long or a BigTIFF's 8 bytes, at the start of the value's place
            let size = match number(found, 2, 2)? {
                3 => 2,
                4 => 4,
                16 => 8,
                _ => return None,
            };
            number(found, entry - offset, size)
        };
        largest = Some(larger(largest, both(side(256), side(257))?));
        at = number(&directory, entries * entry, offset)?;
    }
    None
}

/// A heic, heif or avif by its brand or one of those it says it is compatible with, as its readers take it: the others of this
/// container are video and sound.
fn is_heif(head: &[u8]) -> bool {
    const BRANDS: [&[u8]; 15] = [
        b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"hevm", b"hevs", b"mif1", b"msf1", b"avif", b"avis",
        b"miaf", b"MA1A", b"MA1B",
    ];
    let end = big(head, 0, 4).map_or(0, |size| usize::try_from(size).unwrap_or(usize::MAX));
    let others = head.get(16..end.min(head.len())).unwrap_or_default();
    head.get(8..12)
        .into_iter()
        .chain(others.as_chunks::<4>().0.iter().map(|brand| brand.as_slice()))
        .any(|brand| BRANDS.contains(&brand))
}

/// The largest size its pictures are said to have (`meta/iprp/ipco/ispe`), or a sequence's tracks (`moov/trak/tkhd`).
fn heif(content: &dyn ByteSource) -> Option<(u64, u64)> {
    let mut largest = None;
    let mut places = vec![(0, content.len())];
    let mut parts = 0;
    while let Some((mut at, end)) = places.pop() {
        while at < end {
            parts += 1;
            if parts > MOST_PARTS {
                return None;
            }
            let head = content.read_at(at, 16).ok()?;
            let (size, start) = match big(&head, 0, 4)? {
                0 => (end - at, 8),
                1 => (big(&head, 8, 8)?, 16),
                size => (size, 8),
            };
            let next = at.checked_add(size).filter(|next| size >= start && *next <= end)?;
            let inside = at + start;
            match head.get(4..8)? {
                // a full box: its version and flags come first
                b"meta" => places.push((inside + 4, next)),
                b"iprp" | b"ipco" | b"moov" | b"trak" => places.push((inside, next)),
                b"ispe" => {
                    let sides = content.read_at(inside, 12).ok()?;
                    largest = Some(larger(largest, both(big(&sides, 4, 4), big(&sides, 8, 4))?));
                }
                b"tkhd" => {
                    // its last two numbers, in 16.16 fixed point
                    let sides = content.read_at(next.checked_sub(8)?, 8).ok()?;
                    let sides = both(big(&sides, 0, 2), big(&sides, 4, 2))?;
                    largest = Some(larger(largest, sides));
                }
                _ => {}
            }
            at = next;
        }
    }
    largest
}

#[cfg(test)]
#[path = "pixels_tests.rs"]
mod tests;
