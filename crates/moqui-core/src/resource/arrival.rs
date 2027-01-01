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

//! What a deployer asks of the files people give the server, as they arrive and before anything keeps them: an archive
//! that holds links is refused (`resource-facade/uploads@refuse-archive-links`), a picture of too many pixels is refused
//! (`resource-facade/uploads@image-max-pixels`), and a picture is written again without its metadata
//! (`resource-facade/uploads@remove-image-metadata`). All are off as shipped.
//!
//! **Where.** Before the malware scan ([`super::malware`]), which then reads what is kept: a form's upload (drives, records,
//! chat, mail being written, wiki pages), a DAV `PUT` and PASS's uploads once they have arrived, and a file an SFTP client
//! closes. What a service is given in another form (base64, a text, the chunks it joined) is held by the service that scans it,
//! `MalwareServices.scan#File`. What stays out, and why: `docs/security/Attack-Surface-Files.md`.
//!
//! **Links.** A symbolic or hard link in a zip (which a docx, xlsx, jar or apk is too, and also one that follows something
//! else in the file), a tar or a tar.gz, by the file's content and never its name ([`links`]). What unpacks an archive here
//! skips or refuses links in any case; this keeps one from being stored for somebody else's program to unpack. Archives in
//! archives and other formats (7z, rar, a tar compressed another way), and a tar whose first block is no header, are not
//! opened. One that cannot be read, or in which two readers may see different files, is refused too.
//!
//! **Pixels.** A small file may open to gigabytes in whatever draws it: how many a jpeg, png, gif, webp, bmp, tiff, heic or
//! avif says it has is read from its header ([`pixels`]), and one whose size cannot be read is refused too. The image
//! module has limits of its own for what it decodes, whatever this says.
//!
//! **Metadata.** Where and when a photo was taken, with what, by whom, its thumbnail and its edits: EXIF, XMP, IPTC and
//! comments of a jpeg, png or webp. The picture's own data is kept bit for bit, with its color profile and the way up it is
//! shown. Other kinds (gif, tiff, heic, avif, svg, video, sound, PDF and Office files) are kept as they came.

mod links;
mod pixels;
pub(crate) use links::{zip_says_files, OneRequest, Seekable};
pub(crate) use pixels::sides;

use std::sync::Arc;

use super::malware::Refusal;
use super::source::{ByteSource, MemorySource};
use crate::context::conf_env;

const LINKS: &str = "resource-facade/uploads@refuse-archive-links";
const METADATA: &str = "resource-facade/uploads@remove-image-metadata";
const PIXELS: &str = "resource-facade/uploads@image-max-pixels";
/// The largest picture that is written again; a larger one is refused. It is held twice for that, in one of the places the
/// work on pictures has (`resource-facade@image-max-concurrent`).
pub(crate) const MAX_IMAGE: u64 = 128 * 1024 * 1024;
/// How many files a host should hold to the rules at a time: an archive takes time and little memory.
pub const AT_A_TIME: usize = 4;

/// The settings now.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub refuse_archive_links: bool,
    pub remove_image_metadata: bool,
    /// The most pixels of a picture.
    pub image_max_pixels: Option<u64>,
}

impl Rules {
    /// The rules that are on; none when none is. A most that is no whole number takes no picture, and is told of.
    #[must_use]
    pub fn now() -> Option<Self> {
        let on = |selector| conf_env::setting(selector).trim() == "true";
        let rules = Self {
            refuse_archive_links: on(LINKS),
            remove_image_metadata: on(METADATA),
            image_max_pixels: Self::most_pixels(conf_env::setting(PIXELS).trim()),
        };
        (rules.refuse_archive_links || rules.remove_image_metadata || rules.image_max_pixels.is_some()).then_some(rules)
    }

    fn most_pixels(text: &str) -> Option<u64> {
        (!text.is_empty()).then(|| {
            text.parse().unwrap_or_else(|_| {
                tracing::error!("{PIXELS} is {text:?}, no whole number: no picture is taken");
                0
            })
        })
    }

    /// Hold a text that is to be kept as a file to the rules: it may be an archive, and is no picture.
    ///
    /// # Errors
    ///
    /// Why the text is refused.
    pub fn check_text(self, text: &str) -> Result<(), Refusal> {
        let links_alone = Self {
            remove_image_metadata: false,
            image_max_pixels: None,
            ..self
        };
        let content: Arc<dyn ByteSource> = Arc::new(MemorySource::new(text.as_bytes().to_vec()));
        links_alone.check(&content).map(|_| ())
    }

    /// Hold a file to the rules: its bytes when they are to be kept in place of what came, else none. It reads the file,
    /// so not on a thread that must not block.
    ///
    /// # Errors
    ///
    /// Why the file is refused.
    pub fn check(self, content: &Arc<dyn ByteSource>) -> Result<Option<Vec<u8>>, Refusal> {
        let unread = |err: moqui_lib::error::Error| Refusal::Unavailable(err.message().to_string());
        let head = content.read_at(0, 512).map_err(unread)?;
        if self.refuse_archive_links && links::holds_links(&head, content).unwrap_or(true) {
            return Err(Refusal::Links);
        }
        if let Some(most) = self.image_max_pixels {
            match pixels::of(&head, &**content) {
                pixels::Pixels::NoPicture => {}
                pixels::Pixels::Count(count) if count <= most => {}
                pixels::Pixels::Count(_) | pixels::Pixels::Unread => return Err(Refusal::Pixels(most)),
            }
        }
        if !self.remove_image_metadata {
            return Ok(None);
        }
        let Some(kind) = Picture::of(&head) else {
            return Ok(None);
        };
        if content.len() > MAX_IMAGE {
            return Err(Refusal::Metadata);
        }
        crate::service::in_image_slot(|| {
            let bytes = content
                .read_at(0, usize::try_from(content.len()).unwrap_or(usize::MAX))
                .map_err(unread)?;
            let kept = kind.without_metadata(&bytes).ok_or(Refusal::Metadata)?;
            Ok((kept != bytes).then_some(kept))
        })
    }
}

/// A kind of picture whose metadata is taken off.
#[derive(Clone, Copy, Debug)]
enum Picture {
    Jpeg,
    Png,
    Webp,
}

pub(crate) const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

impl Picture {
    fn of(head: &[u8]) -> Option<Self> {
        if head.starts_with(&[0xff, 0xd8, 0xff]) {
            Some(Self::Jpeg)
        } else if head.starts_with(PNG_MAGIC) {
            Some(Self::Png)
        } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
            Some(Self::Webp)
        } else {
            None
        }
    }

    /// The picture with only what draws it; none when its container is not well formed.
    fn without_metadata(self, bytes: &[u8]) -> Option<Vec<u8>> {
        match self {
            Self::Jpeg => jpeg_without_metadata(bytes),
            Self::Png => png_without_metadata(bytes),
            Self::Webp => webp_without_metadata(bytes),
        }
    }
}

/// An EXIF block's text before its TIFF part.
const EXIF: &[u8] = b"Exif\0\0";

/// The TIFF part of an EXIF block that says which way up a picture is, and nothing else.
fn orientation_only(orientation: u16) -> Vec<u8> {
    let mut out = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
    out.extend_from_slice(&orientation.to_le_bytes());
    out.extend_from_slice(&[0; 6]);
    out
}

/// Whether a TIFF part is one that [`orientation_only`] writes.
pub(crate) fn is_orientation_only(tiff: &[u8]) -> bool {
    orientation_of(tiff).is_some_and(|orientation| orientation_only(orientation) == tiff)
}

/// The orientation a TIFF part names in its first directory; none when it is upright, or does not say.
fn orientation_of(tiff: &[u8]) -> Option<u16> {
    let little = match tiff.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let short = |at: usize| -> Option<u16> {
        let pair = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        })
    };
    let long = |at: usize| -> Option<u32> {
        let four = tiff.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(four)
        } else {
            u32::from_be_bytes(four)
        })
    };
    let directory = usize::try_from(long(4)?).ok()?;
    let entries = usize::from(short(directory)?);
    (0..entries)
        .map_while(|entry| directory.checked_add(2 + entry * 12))
        .find(|at| short(*at) == Some(0x0112))
        .and_then(|at| short(at + 8))
        .filter(|orientation| (2..=8).contains(orientation))
}

/// The segments of a jpeg that draw it: all but its comments and the application segments, of which its JFIF header (with no
/// small picture in it), color profile and Adobe's color transform stay. What follows the picture's end (a second picture, a
/// video) goes too.
fn jpeg_without_metadata(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = bytes.get(..2)?.to_vec();
    let mut at = 2;
    // the bytes of a marker's segment, its length first
    let segment = |at: usize| -> Option<&[u8]> {
        let size = usize::from(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
        bytes.get(at..at.checked_add(size)?).filter(|_| size >= 2)
    };
    let mut orientation = None;
    let mut drawn = false;
    loop {
        // a file cut short ends where it ends, as a viewer shows it, once something of the picture is there
        let Some(marker) = bytes.get(at..at + 2) else {
            return drawn.then_some(out);
        };
        let (0xff, code) = (marker[0], marker[1]) else {
            return None;
        };
        match code {
            // a fill byte before a marker
            0xff => {
                at += 1;
                continue;
            }
            0xd9 => {
                out.extend_from_slice(marker);
                return Some(out);
            }
            0x01 | 0xd0..=0xd7 => {
                out.extend_from_slice(marker);
                at += 2;
                continue;
            }
            _ => {}
        }
        let Some(body) = segment(at + 2) else {
            return drawn.then_some(out);
        };
        let after = at + 2 + body.len();
        let keep = match code {
            // its header is of 14 bytes, the last two the sides of a small picture that may follow, which does not stay
            0xe0 if body.len() > 16 && body[2..].starts_with(b"JFIF\0") => {
                out.extend_from_slice(&[0xff, 0xe0, 0, 16]);
                out.extend_from_slice(&body[2..14]);
                out.extend_from_slice(&[0, 0]);
                false
            }
            0xe0 => body[2..].starts_with(b"JFIF\0"),
            0xe1 => {
                if let Some(tiff) = body[2..].strip_prefix(EXIF) {
                    // the first one a viewer reads
                    if orientation.is_none() {
                        orientation = orientation_of(tiff);
                        if let Some(orientation) = orientation {
                            let exif = [EXIF, &orientation_only(orientation)].concat();
                            out.extend_from_slice(&[0xff, 0xe1]);
                            out.extend_from_slice(&u16::try_from(exif.len() + 2).ok()?.to_be_bytes());
                            out.extend_from_slice(&exif);
                        }
                    }
                }
                false
            }
            0xe2 => body[2..].starts_with(b"ICC_PROFILE\0"),
            0xee => body[2..].starts_with(b"Adobe"),
            0xe3..=0xed | 0xef | 0xfe => false,
            _ => true,
        };
        if keep {
            out.extend_from_slice(&bytes[at..after]);
        }
        at = after;
        if code == 0xda {
            // the scan's data, up to the next marker that is no restart and no stuffed byte
            drawn = true;
            let scan = &bytes[at..];
            let end = scan
                .windows(2)
                .position(|pair| pair[0] == 0xff && !matches!(pair[1], 0x00 | 0xd0..=0xd7 | 0xff))
                .unwrap_or(scan.len());
            out.extend_from_slice(&scan[..end]);
            at += end;
        }
    }
}

/// The chunks of a png that draw it: all but its texts, its time, its EXIF but for the way up, and the private ones no standard names.
fn png_without_metadata(bytes: &[u8]) -> Option<Vec<u8>> {
    const KEPT: [&[u8; 4]; 21] = [
        b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"cHRM", b"gAMA", b"iCCP", b"sBIT", b"sRGB", b"cICP", b"mDCV",
        b"cLLI", b"bKGD", b"hIST", b"pHYs", b"sPLT", b"acTL", b"fcTL", b"fdAT", b"sTER",
    ];
    let mut out = PNG_MAGIC.to_vec();
    let mut rest = bytes.strip_prefix(PNG_MAGIC)?;
    loop {
        let size = usize::try_from(u32::from_be_bytes(rest.get(..4)?.try_into().ok()?)).ok()?;
        let whole = rest.get(..size.checked_add(12)?)?;
        let kind = &whole[4..8];
        if KEPT.iter().any(|kept| kind == kept.as_slice()) {
            out.extend_from_slice(whole);
        } else if kind == b"eXIf" {
            if let Some(orientation) = orientation_of(&whole[8..8 + size]) {
                let mut chunk = b"eXIf".to_vec();
                chunk.extend_from_slice(&orientation_only(orientation));
                out.extend_from_slice(&u32::try_from(chunk.len() - 4).ok()?.to_be_bytes());
                let mut crc = flate2::Crc::new();
                crc.update(&chunk);
                out.extend_from_slice(&chunk);
                out.extend_from_slice(&crc.sum().to_be_bytes());
            }
        }
        if kind == b"IEND" {
            return Some(out);
        }
        rest = &rest[whole.len()..];
    }
}

/// A webp as a rich text's is ([`crate::service::webp_without_metadata`]), with the way up its EXIF names.
fn webp_without_metadata(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = crate::service::webp_without_metadata(bytes)?;
    // the first chunk's header has the flags of an extended webp, the only one that may have an EXIF chunk
    if out.get(12..16) != Some(b"VP8X") {
        return Some(out);
    }
    let mut rest = bytes.get(12..)?;
    let mut orientation = None;
    while let Some((header, after)) = rest.split_at_checked(8) {
        let size = usize::try_from(u32::from_le_bytes(header[4..].try_into().ok()?)).ok()?;
        let Some(chunk) = after.get(..size) else { break };
        if header.starts_with(b"EXIF") {
            orientation = orientation_of(chunk.strip_prefix(EXIF).unwrap_or(chunk));
            break;
        }
        rest = after.get(size + size % 2..).unwrap_or_default();
    }
    if let Some(orientation) = orientation {
        let tiff = orientation_only(orientation);
        out.extend_from_slice(b"EXIF");
        out.extend_from_slice(&u32::try_from(tiff.len()).ok()?.to_le_bytes());
        out.extend_from_slice(&tiff);
        *out.get_mut(20)? |= 0x08;
        let size = u32::try_from(out.len() - 8).ok()?;
        out[4..8].copy_from_slice(&size.to_le_bytes());
    }
    Some(out)
}

#[cfg(test)]
#[path = "arrival_tests.rs"]
mod tests;
