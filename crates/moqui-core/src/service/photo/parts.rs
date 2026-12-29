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

//! What of a photo's file says something of it: its kind, its size, and the blocks of its metadata as they are (EXIF, XMP
//! and IPTC), found by the file's own table of parts. Nothing in a block is read here: that is for another process
//! ([`super::details`]), which so gets some kilobytes and not a file of a hundred megabytes. A HEIC goes to it whole, as
//! heifer reads it from memory.
//!
//! The file is anyone's: each length in it is held to the file and to a limit, a block past its limit is left out, and no
//! more parts are looked through than a photo has.

use super::{tiff, Fault};
use crate::resource::arrival;
use crate::resource::source::ByteSource;

/// The most parts of a file that are looked through. A png has one of its picture's data every 8 KB or so.
const MOST_PARTS: usize = 65_536;
/// The most of a block that is taken: XMP may have a history in it, and IPTC is beside a preview in its block of a jpeg.
const MOST_BLOCK: usize = 2 * 1024 * 1024;
/// The largest HEIC, which is read whole: as the image module's largest picture.
const MOST_WHOLE: u64 = 192_000_000;
/// The bytes read at a time where little is asked for: many small parts take few reads of a far storage.
const WINDOW: usize = 16 * 1024;

const JPEG_EXIF: &[u8] = b"Exif\0\0";
const JPEG_XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const JPEG_PHOTOSHOP: &[u8] = b"Photoshop 3.0\0";
const PNG_XMP: &[u8] = b"XML:com.adobe.xmp\0";

/// The kinds of photo that are read, by a file's first bytes and never its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Jpeg,
    Png,
    Webp,
    Tiff,
    Heic,
}

impl Kind {
    pub(super) fn of(head: &[u8]) -> Option<Self> {
        if head.starts_with(&[0xff, 0xd8, 0xff]) {
            Some(Self::Jpeg)
        } else if head.starts_with(arrival::PNG_MAGIC) {
            Some(Self::Png)
        } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
            Some(Self::Webp)
        } else if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") {
            Some(Self::Tiff)
        } else if is_heif(head) {
            Some(Self::Heic)
        } else {
            None
        }
    }

    pub(super) fn content_type(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Webp => "image/webp",
            Self::Tiff => "image/tiff",
            Self::Heic => "image/heic",
        }
    }
}

/// The HEVC brands of an ISO BMFF `ftyp` box: HEIC images and sequences.
const HEVC_BRANDS: [&[u8; 4]; 6] = [b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx"];
/// The generic HEIF brands, whose codec only their compatible brands tell (AVIF is `mif1` with `avif`).
const GENERIC_HEIF_BRANDS: [&[u8; 4]; 3] = [b"mif1", b"mif2", b"msf1"];

/// Whether `bytes` begin with an `ftyp` box naming an HEVC image or sequence: a major brand of [`HEVC_BRANDS`], or a
/// generic one ([`GENERIC_HEIF_BRANDS`]) with one of them among its compatible brands. An AVIF is not one, so it goes
/// to the `image` crate, which refuses it.
pub(in crate::service) fn is_heif(bytes: &[u8]) -> bool {
    let Some((size, rest)) = bytes.split_first_chunk::<4>() else {
        return false;
    };
    let Some((b"ftyp", _)) = rest.split_first_chunk::<4>() else {
        return false;
    };
    // a size of 0 runs to the end of the file, and 1 says a 64-bit size follows the type; a larger one than the file
    // is read as far as the file goes
    let (size, start) = match u32::from_be_bytes(*size) {
        1 => match bytes.get(8..16).and_then(|large| <[u8; 8]>::try_from(large).ok()) {
            Some(large) => (u64::from_be_bytes(large), 16),
            None => return false,
        },
        size => (u64::from(size), 8),
    };
    let end = if size == 0 {
        bytes.len()
    } else {
        usize::try_from(size).unwrap_or(usize::MAX).min(bytes.len())
    };
    let Some((major, rest)) = bytes.get(start..end).and_then(|body| body.split_first_chunk::<4>()) else {
        return false;
    };
    if HEVC_BRANDS.contains(&major) {
        return true;
    }
    // after the major brand its minor version, then the compatible brands
    let (compatible, _) = rest.get(4..).unwrap_or_default().as_chunks::<4>();
    GENERIC_HEIF_BRANDS.contains(&major) && compatible.iter().any(|brand| HEVC_BRANDS.contains(&brand))
}

/// The kinds of block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// A piece of a TIFF structure, from its place in it: a whole EXIF block, or what was asked for of a tiff.
    Tiff,
    Xmp,
    /// XMP as a png may have it, compressed.
    PackedXmp,
    /// Datasets of IPTC, or the blocks of Photoshop that have them.
    Iptc,
    /// The whole file.
    Whole,
}

impl Role {
    const ALL: [(Self, &'static str); 5] = [
        (Self::Tiff, "tiff"),
        (Self::Xmp, "xmp"),
        (Self::PackedXmp, "packedXmp"),
        (Self::Iptc, "iptc"),
        (Self::Whole, "whole"),
    ];

    pub(super) fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(role, _)| *role == self)
            .map_or("", |(_, name)| name)
    }

    pub(super) fn named(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find_map(|(role, known)| (*known == name).then_some(*role))
    }
}

#[derive(Debug)]
pub(super) struct Block {
    pub(super) role: Role,
    /// Its place in the TIFF structure; 0 for the others.
    pub(super) at: u64,
    pub(super) bytes: Vec<u8>,
}

#[derive(Debug)]
pub(super) struct Parts {
    pub(super) kind: Kind,
    /// As stored, not yet turned; none where only the blocks tell.
    pub(super) sides: Option<(u32, u32)>,
    pub(super) blocks: Vec<Block>,
}

impl Parts {
    fn take(&mut self, role: Role, bytes: &[u8]) {
        // the first of a kind is the one that readers take
        if bytes.len() <= MOST_BLOCK && !self.has(role) {
            self.blocks.push(Block {
                role,
                at: 0,
                bytes: bytes.to_vec(),
            });
        }
    }

    fn has(&self, role: Role) -> bool {
        self.blocks.iter().any(|block| block.role == role)
    }

    /// Whether nothing is said of the photo but which way up it is, as the remover of [`arrival`] writes it.
    pub(super) fn says_nothing(&self) -> bool {
        self.blocks
            .iter()
            .all(|block| block.role == Role::Tiff && arrival::is_orientation_only(&block.bytes))
    }
}

/// The parts of the photo in `content`.
pub(super) fn of(content: &dyn ByteSource) -> Result<Parts, Fault> {
    let mut file = Window {
        content,
        at: 0,
        held: Vec::new(),
    };
    let head = content.read_at(0, 512).map_err(unread)?;
    let kind = Kind::of(&head).ok_or(Fault::Unsupported)?;
    let mut parts = Parts {
        kind,
        sides: None,
        blocks: Vec::new(),
    };
    match kind {
        Kind::Jpeg | Kind::Png | Kind::Webp => {
            let side = |side: u64| u32::try_from(side).ok().filter(|side| *side > 0);
            let sides = arrival::sides(&head, content).ok_or(Fault::BadInput)?;
            parts.sides = Some(side(sides.0).zip(side(sides.1)).ok_or(Fault::BadInput)?);
            match kind {
                Kind::Jpeg => jpeg(&mut file, &mut parts)?,
                Kind::Png => png(&mut file, &mut parts)?,
                _ => webp(&mut file, &mut parts)?,
            }
        }
        Kind::Tiff => {
            let pieces = tiff::pieces(&mut file)?;
            parts.blocks.extend(pieces.into_iter().map(|(at, bytes)| Block {
                role: Role::Tiff,
                at,
                bytes,
            }));
        }
        Kind::Heic if !cfg!(feature = "heic") => return Err(Fault::NotAvailable),
        Kind::Heic if content.len() > MOST_WHOLE => return Err(Fault::TooLarge),
        Kind::Heic => parts.blocks.push(Block {
            role: Role::Whole,
            at: 0,
            bytes: whole(content)?,
        }),
    }
    Ok(parts)
}

/// All of a file, whose size the caller has looked at.
pub(super) fn whole(content: &dyn ByteSource) -> Result<Vec<u8>, Fault> {
    content
        .read_at(0, usize::try_from(content.len()).unwrap_or(usize::MAX))
        .map_err(unread)
}

fn unread(err: moqui_lib::error::Error) -> Fault {
    Fault::Failed(format!("the photo could not be read: {}", err.message()))
}

/// A file read a window at a time.
pub(super) struct Window<'a> {
    content: &'a dyn ByteSource,
    at: u64,
    held: Vec<u8>,
}

impl Window<'_> {
    /// The `size` bytes at `at`; none when the file ends before their end.
    pub(super) fn get(&mut self, at: u64, size: usize) -> Result<Option<&[u8]>, Fault> {
        let inside = |window: &Self| {
            let from = usize::try_from(at.checked_sub(window.at)?).ok()?;
            let to = from.checked_add(size)?;
            (to <= window.held.len()).then_some(from..to)
        };
        if inside(self).is_none() {
            if at.checked_add(size as u64).is_none_or(|end| end > self.content.len()) {
                return Ok(None);
            }
            self.held = self.content.read_at(at, size.max(WINDOW)).map_err(unread)?;
            self.at = at;
        }
        Ok(inside(self).and_then(|range| self.held.get(range)))
    }

    /// The `N` bytes at `at`, to be read as a number.
    pub(super) fn array<const N: usize>(&mut self, at: u64) -> Result<Option<[u8; N]>, Fault> {
        Ok(self.get(at, N)?.and_then(|bytes| bytes.try_into().ok()))
    }
}

/// The application segments of a jpeg, which come before the picture's data. One that breaks off has what was found.
fn jpeg(file: &mut Window<'_>, parts: &mut Parts) -> Result<(), Fault> {
    let mut at = 2;
    let mut photoshop = Vec::new();
    for _ in 0..MOST_PARTS {
        let Some([0xff, code]) = file.array(at)? else { break };
        match code {
            0xff => {
                at += 1;
                continue;
            }
            0x01 | 0xd0..=0xd7 => {
                at += 2;
                continue;
            }
            0xd9 | 0xda => break,
            _ => {}
        }
        let Some(size) = file.array(at + 2)?.map(u16::from_be_bytes).filter(|size| *size >= 2) else {
            break;
        };
        if matches!(code, 0xe1 | 0xed) {
            let Some(body) = file.get(at + 4, usize::from(size) - 2)? else {
                break;
            };
            if let Some(exif) = body.strip_prefix(JPEG_EXIF).filter(|_| code == 0xe1) {
                parts.take(Role::Tiff, exif);
            } else if let Some(xmp) = body.strip_prefix(JPEG_XMP).filter(|_| code == 0xe1) {
                parts.take(Role::Xmp, xmp);
            } else if let Some(more) = body.strip_prefix(JPEG_PHOTOSHOP).filter(|_| code == 0xed) {
                // one block may go on in the next segment
                if photoshop.len() + more.len() <= MOST_BLOCK {
                    photoshop.extend_from_slice(more);
                }
            }
        }
        at += 2 + u64::from(size);
    }
    if !photoshop.is_empty() {
        parts.take(Role::Iptc, &photoshop);
    }
    Ok(())
}

fn png(file: &mut Window<'_>, parts: &mut Parts) -> Result<(), Fault> {
    let mut at = arrival::PNG_MAGIC.len() as u64;
    for _ in 0..MOST_PARTS {
        let Some(head) = file.array::<8>(at)? else { break };
        let size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let kind = &head[4..];
        if kind == b"IEND" {
            break;
        }
        let taken = usize::try_from(size).ok().filter(|size| *size <= MOST_BLOCK);
        if let Some(taken) = taken.filter(|_| kind == b"eXIf" || kind == b"iTXt") {
            let Some(body) = file.get(at + 8, taken)? else { break };
            if kind == b"eXIf" {
                parts.take(Role::Tiff, body.strip_prefix(JPEG_EXIF).unwrap_or(body));
            } else if let Some([packed, _method, rest @ ..]) = body.strip_prefix(PNG_XMP) {
                // its language and its name in that language come before the text
                if let Some(text) = rest.splitn(3, |byte| *byte == 0).nth(2) {
                    parts.take(if *packed == 1 { Role::PackedXmp } else { Role::Xmp }, text);
                }
            }
        }
        at += size + 12;
    }
    Ok(())
}

fn webp(file: &mut Window<'_>, parts: &mut Parts) -> Result<(), Fault> {
    let mut at = 12;
    for _ in 0..MOST_PARTS {
        let Some(head) = file.array::<8>(at)? else { break };
        let size = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
        let kind = &head[..4];
        let taken = usize::try_from(size).ok().filter(|size| *size <= MOST_BLOCK);
        if let Some(taken) = taken.filter(|_| kind == b"EXIF" || kind == b"XMP ") {
            let Some(body) = file.get(at + 8, taken)? else { break };
            if kind == b"EXIF" {
                parts.take(Role::Tiff, body.strip_prefix(JPEG_EXIF).unwrap_or(body));
            } else {
                parts.take(Role::Xmp, body);
            }
        }
        at += 8 + size + size % 2;
    }
    Ok(())
}
