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

//! ID3: the frames of a tag of version 2.2, 2.3 or 2.4, the 128 bytes of old, and the first frame of an MP3, by which its
//! length is known.

use encoding_rs::{UTF_16BE, UTF_16LE, WINDOWS_1252};
use std::io::Read as _;

use super::details::{millis, Chapter, Details};

/// The most that a compressed frame may be, and a cover.
const MOST_TEXT_FRAME: u64 = 256 * 1024;
const MOST_COVER: u64 = 16 * 1024 * 1024;

/// A number of 28 bits in four bytes of seven, or none where a byte has more.
pub(super) fn safe(bytes: &[u8]) -> Option<u32> {
    let bytes: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
    bytes
        .iter()
        .all(|byte| *byte < 0x80)
        .then(|| bytes.iter().fold(0, |sum, byte| (sum << 7) | u32::from(*byte)))
}

pub(super) fn head_size(version: u8) -> usize {
    if version == 2 {
        6
    } else {
        10
    }
}

/// How many bytes the part of a tag has that is before its frames.
pub(super) fn extended_size(version: u8, size: [u8; 4]) -> u64 {
    match version {
        3 => u64::from(u32::from_be_bytes(size)) + 4,
        _ => safe(&size).unwrap_or(0).into(),
    }
}

pub(super) fn is_name(name: &[u8]) -> bool {
    name.iter()
        .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

/// The head of a frame.
pub(super) struct Head {
    pub(super) id: String,
    pub(super) flags: u16,
    /// The size, and the one that it would be as a program wrote it that did not know better.
    pub(super) sizes: (u32, Option<u32>),
}

impl Head {
    /// None where no frame begins, as in the empty space after the last one.
    pub(super) fn of(version: u8, head: &[u8]) -> Option<Self> {
        let length = if version == 2 { 3 } else { 4 };
        let name = head.get(..length).filter(|name| is_name(name))?;
        let id = name.iter().map(|byte| char::from(*byte)).collect();
        if version == 2 {
            let size = head
                .get(3..6)?
                .iter()
                .fold(0, |sum, byte| (sum << 8) | u32::from(*byte));
            return Some(Self {
                id,
                flags: 0,
                sizes: (size, None),
            });
        }
        let whole = u32::from_be_bytes(head.get(4..8)?.try_into().ok()?);
        let sizes = match safe(&head[4..8]) {
            Some(size) if version == 4 => (size, (size != whole).then_some(whole)),
            _ => (whole, None),
        };
        Some(Self {
            id,
            flags: u16::from_be_bytes(head.get(8..10)?.try_into().ok()?),
            sizes,
        })
    }
}

/// The tag that a frame of text says.
fn tag_of(id: &str) -> Option<&'static str> {
    Some(match id {
        "TIT2" | "TT2" => "title",
        "TPE1" | "TP1" => "artist",
        "TPE2" | "TP2" => "album_artist",
        "TALB" | "TAL" => "album",
        "TCOM" | "TCM" => "composer",
        "TCON" | "TCO" => "genre",
        "TDRC" | "TYER" | "TYE" => "date",
        "TRCK" | "TRK" => "track",
        "TPOS" | "TPA" => "disc",
        "TCMP" | "TCP" => "compilation",
        _ => return None,
    })
}

/// Whether a frame is read, besides the chapters and the pictures.
pub(super) fn is_wanted(id: &str) -> bool {
    tag_of(id).is_some()
}

/// Bytes with the zero taken out after each 0xff.
fn plain(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut after = false;
    for byte in bytes {
        if !(after && *byte == 0) {
            out.push(*byte);
        }
        after = *byte == 0xff;
    }
    out
}

fn inflated(bytes: &[u8], most: u64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(bytes)
        .take(most)
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}

/// What a frame has, with what its flags say undone; none for a locked one.
fn body(version: u8, flags: u16, mut bytes: &[u8], most: u64) -> Option<Vec<u8>> {
    let (packed, locked, grouped, escaped, sized) = match version {
        3 => (flags & 0x80 != 0, flags & 0x40 != 0, flags & 0x20 != 0, false, false),
        4 => (
            flags & 0x08 != 0,
            flags & 0x04 != 0,
            flags & 0x40 != 0,
            flags & 0x02 != 0,
            flags & 0x01 != 0,
        ),
        _ => (false, false, false, false, false),
    };
    if locked {
        return None;
    }
    // before the frame's own: how large it will be, and a group that it is of
    if version == 3 && packed || sized {
        bytes = bytes.get(4..)?;
    }
    if grouped {
        bytes = bytes.get(1..)?;
    }
    let bytes = if escaped { plain(bytes) } else { bytes.to_vec() };
    if packed {
        inflated(&bytes, most)
    } else {
        Some(bytes)
    }
}

/// A text in the encoding that a frame names. Many say that it is Latin-1 of what is UTF-8.
fn decoded(encoding: u8, bytes: &[u8]) -> String {
    match (encoding, bytes) {
        (1, [0xff, 0xfe, rest @ ..]) => UTF_16LE.decode_without_bom_handling(rest).0.into_owned(),
        (1, [0xfe, 0xff, rest @ ..]) | (2, rest) => UTF_16BE.decode_without_bom_handling(rest).0.into_owned(),
        (1, rest) => UTF_16LE.decode_without_bom_handling(rest).0.into_owned(),
        (_, rest) => eight_bits(rest),
    }
}

/// A text of bytes that say no encoding: UTF-8, else as Windows has it in the west.
pub(super) fn eight_bits(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned(),
    }
}

/// The texts of a frame: what is between the zeros, each perhaps with its own mark of the order of bytes.
fn texts(bytes: &[u8]) -> Vec<String> {
    let Some((encoding, rest)) = bytes.split_first() else {
        return Vec::new();
    };
    if matches!(encoding, 1 | 2) {
        let (pairs, _) = rest.as_chunks::<2>();
        // one without a mark is as the one before it
        let mut mark: &[u8] = &[];
        let mut found = Vec::new();
        for part in pairs.split(|pair| pair == &[0, 0]).take(50) {
            let bytes = part.concat();
            let marked = bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]);
            if marked {
                mark = if bytes[0] == 0xff { &[0xff, 0xfe] } else { &[0xfe, 0xff] };
                found.push(decoded(*encoding, &bytes));
            } else {
                found.push(decoded(*encoding, &[mark, &bytes].concat()));
            }
        }
        return found;
    }
    rest.split(|byte| *byte == 0)
        .take(50)
        .map(|part| decoded(*encoding, part))
        .collect()
}

/// A text of the start of `bytes` up to its zero, and what comes after it.
fn split_text(encoding: u8, bytes: &[u8]) -> Option<&[u8]> {
    if matches!(encoding, 1 | 2) {
        let (pairs, _) = bytes.as_chunks::<2>();
        let end = pairs.iter().position(|pair| pair == &[0, 0])?;
        return bytes.get(end * 2 + 2..);
    }
    let end = bytes.iter().position(|byte| *byte == 0)?;
    bytes.get(end + 1..)
}

pub(super) fn frame(details: &mut Details, id: &str, version: u8, flags: u16, bytes: &[u8]) {
    let Some(bytes) = body(version, flags, bytes, MOST_TEXT_FRAME) else {
        return;
    };
    if id == "CHAP" {
        details.chapters.extend(chapter(version, &bytes));
    } else if let Some(name) = tag_of(id) {
        let texts = texts(&bytes);
        if name == "genre" {
            details.say(name, texts.iter().flat_map(|text| genres(text)));
        } else {
            details.say(name, texts);
        }
    }
}

/// A chapter: its name for the file, its times, and frames of its own, of which its title is read and none in one of those.
fn chapter(version: u8, bytes: &[u8]) -> Option<Chapter> {
    let rest = split_text(0, bytes)?;
    let (times, mut rest) = rest.split_first_chunk::<16>()?;
    let time = |at: usize| u32::from_be_bytes([times[at], times[at + 1], times[at + 2], times[at + 3]]);
    let mut title = None;
    for _ in 0..20 {
        let Some(head) = rest.get(..head_size(version)).and_then(|head| Head::of(version, head)) else {
            break;
        };
        let size = usize::try_from(head.sizes.0).unwrap_or(usize::MAX);
        let after = rest.get(head_size(version)..).unwrap_or_default();
        let Some((inside, next)) = after.split_at_checked(size) else {
            break;
        };
        if head.id == "TIT2" {
            title =
                body(version, head.flags, inside, MOST_TEXT_FRAME).and_then(|bytes| texts(&bytes).into_iter().next());
            break;
        }
        rest = next;
    }
    Some(Chapter {
        start_ms: time(0).into(),
        end_ms: Some(time(4).into()).filter(|end| *end > u64::from(time(0))),
        title: title.unwrap_or_default(),
    })
}

/// The frames of a tag that was made safe as a whole.
fn frames(version: u8, extended: bool, bytes: &[u8]) -> Vec<(Head, Vec<u8>)> {
    let bytes = plain(bytes);
    let mut rest = bytes.as_slice();
    if extended {
        let size = rest.first_chunk::<4>().map_or(0, |size| extended_size(version, *size));
        rest = usize::try_from(size)
            .ok()
            .and_then(|size| rest.get(size..))
            .unwrap_or_default();
    }
    let mut found = Vec::new();
    while found.len() < 4096 {
        let Some(head) = rest.get(..head_size(version)).and_then(|head| Head::of(version, head)) else {
            break;
        };
        let size = usize::try_from(head.sizes.0).unwrap_or(usize::MAX);
        let after = rest.get(head_size(version)..).unwrap_or_default();
        let Some((inside, next)) = after.split_at_checked(size) else {
            break;
        };
        found.push((head, inside.to_vec()));
        rest = next;
    }
    found
}

pub(super) fn tag(details: &mut Details, version: u8, extended: bool, bytes: &[u8]) {
    for (head, inside) in frames(version, extended, bytes) {
        details.has_cover |= matches!(head.id.as_str(), "APIC" | "PIC");
        frame(details, &head.id, version, head.flags, &inside);
    }
}

pub(super) fn picture_in(version: u8, extended: bool, bytes: &[u8]) -> Option<Vec<u8>> {
    let mut pictures: Vec<_> = frames(version, extended, bytes)
        .into_iter()
        .filter(|(head, _)| matches!(head.id.as_str(), "APIC" | "PIC"))
        .collect();
    let front = pictures
        .iter()
        .position(|(head, inside)| is_front(version, head.flags, inside))
        .unwrap_or(0);
    if pictures.is_empty() {
        return None;
    }
    let (head, inside) = pictures.swap_remove(front);
    picture(&head.id, version, head.flags, &inside)
}

/// Where the byte is that says what a picture shows: after the encoding and its type.
fn after_type<'a>(id: &str, bytes: &'a [u8]) -> Option<(u8, &'a [u8])> {
    let (encoding, rest) = bytes.split_first()?;
    let rest = if id == "PIC" {
        rest.get(3..)?
    } else {
        split_text(0, rest)?
    };
    Some((*encoding, rest))
}

/// Whether the start of a picture's frame says that it is the front cover.
pub(super) fn is_front(version: u8, flags: u16, start: &[u8]) -> bool {
    let id = if version == 2 { "PIC" } else { "APIC" };
    let skipped = if version == 4 && flags & 0x01 != 0 { 4 } else { 0 };
    let shown = start.get(skipped..).and_then(|start| after_type(id, start));
    shown.is_some_and(|(_, rest)| rest.first() == Some(&3))
}

/// The bytes of the picture in a frame.
pub(super) fn picture(id: &str, version: u8, flags: u16, bytes: &[u8]) -> Option<Vec<u8>> {
    let bytes = body(version, flags, bytes, MOST_COVER)?;
    let (encoding, rest) = after_type(id, &bytes)?;
    // what it shows, and words about it
    Some(split_text(encoding, rest.get(1..)?)?.to_vec())
}

/// The genres of a text: names, numbers of the old list, "(17)" and "(17)Rock".
fn genres(text: &str) -> Vec<String> {
    let named = |number: &str| Some(genre(number.trim().parse().ok()?)?.to_string());
    let mut rest = text.trim();
    let mut found = Vec::new();
    while let Some((number, after)) = rest.strip_prefix('(').and_then(|rest| rest.split_once(')')) {
        match named(number) {
            Some(name) => found.push(name),
            None => break,
        }
        rest = after.trim();
    }
    if !rest.is_empty() {
        found.push(named(rest).unwrap_or_else(|| rest.to_string()));
    }
    found
}

/// The tag of old: what a newer one says goes first.
pub(super) fn old(details: &mut Details, bytes: &[u8]) {
    let Some(bytes) = bytes.first_chunk::<128>() else {
        return;
    };
    let text = |from: usize, to: usize| {
        let bytes = &bytes[from..to];
        let end = bytes.iter().position(|byte| *byte == 0).unwrap_or(bytes.len());
        [eight_bits(&bytes[..end])]
    };
    details.say("title", text(3, 33));
    details.say("artist", text(33, 63));
    details.say("album", text(63, 93));
    details.say("date", text(93, 97));
    if bytes[125] == 0 && bytes[126] != 0 {
        details.say("track", [bytes[126].to_string()]);
    }
    details.say("genre", genre(bytes[127].into()));
}

/// Whether an MP3's sound begins with these bytes.
pub(super) fn is_frame(head: [u8; 4]) -> bool {
    Frame::of(head).is_some()
}

struct Frame {
    /// Bits a second, and the values of sound a second and in one frame.
    bits: u64,
    rate: u64,
    samples: u64,
    /// Where the count of all frames is, in a file that has it.
    side: usize,
    size: usize,
}

impl Frame {
    fn of(head: [u8; 4]) -> Option<Self> {
        let [first, second, third, fourth] = head;
        if first != 0xff || second & 0xe0 != 0xe0 {
            return None;
        }
        let version = (second >> 3) & 3;
        let layer = 4 - usize::from((second >> 1) & 3);
        let is_first = version == 3;
        if version == 1 || layer == 4 {
            return None;
        }
        let table: [u64; 14] = match (is_first, layer) {
            (true, 1) => [32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
            (true, 2) => [32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
            (true, _) => [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
            (false, 1) => [32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
            (false, _) => [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
        };
        let bits = table.get(usize::from(third >> 4).checked_sub(1)?)? * 1000;
        let rate = [44_100, 48_000, 32_000].get(usize::from((third >> 2) & 3))?
            >> match version {
                3 => 0,
                2 => 1,
                _ => 2,
            };
        let samples: u64 = match (layer, is_first) {
            (1, _) => 384,
            (3, false) => 576,
            _ => 1152,
        };
        let is_mono = fourth >> 6 == 3;
        let side = match (is_first, is_mono) {
            (true, false) => 32,
            (true, true) | (false, false) => 17,
            (false, true) => 9,
        };
        let padding = u64::from((third >> 1) & 1) * if layer == 1 { 4 } else { 1 };
        Some(Self {
            bits,
            rate,
            samples,
            side: 4 + side,
            size: usize::try_from(samples / 8 * bits / rate + padding).ok()?,
        })
    }
}

/// How long an MP3 is, of the start of its sound and the size of all of it.
pub(super) fn mpeg(details: &mut Details, bytes: &[u8], size: u64) {
    let head = |at: usize| Frame::of(bytes.get(at..at + 4)?.try_into().ok()?);
    // one that another follows, or which is the only one there
    let first = (0..bytes.len().min(4096)).find_map(|at| {
        let frame = head(at)?;
        let next = at + frame.size;
        (next + 4 > bytes.len() || head(next).is_some()).then_some((at, frame))
    });
    let Some((at, frame)) = first else { return };
    let long = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let named = |at: usize, name: &[u8]| bytes.get(at..at + 4) == Some(name);
    let list = at + frame.side;
    let count = if named(list, b"Xing") || named(list, b"Info") {
        long(list + 4)
            .filter(|flags| flags & 1 != 0)
            .and_then(|_| long(list + 8))
    } else if named(at + 36, b"VBRI") {
        long(at + 36 + 14)
    } else {
        None
    };
    details.lasts(match count.filter(|count| *count > 0) {
        Some(count) => millis(u64::from(count) * frame.samples, frame.rate),
        None => millis(size.saturating_sub(at as u64).saturating_mul(8), frame.bits),
    });
}

/// A genre of the old list by its number.
pub(super) fn genre(number: usize) -> Option<&'static str> {
    GENRES.get(number).copied()
}

const GENRES: [&str; 148] = [
    "Blues",
    "Classic Rock",
    "Country",
    "Dance",
    "Disco",
    "Funk",
    "Grunge",
    "Hip-Hop",
    "Jazz",
    "Metal",
    "New Age",
    "Oldies",
    "Other",
    "Pop",
    "R&B",
    "Rap",
    "Reggae",
    "Rock",
    "Techno",
    "Industrial",
    "Alternative",
    "Ska",
    "Death Metal",
    "Pranks",
    "Soundtrack",
    "Euro-Techno",
    "Ambient",
    "Trip-Hop",
    "Vocal",
    "Jazz+Funk",
    "Fusion",
    "Trance",
    "Classical",
    "Instrumental",
    "Acid",
    "House",
    "Game",
    "Sound Clip",
    "Gospel",
    "Noise",
    "Alternative Rock",
    "Bass",
    "Soul",
    "Punk",
    "Space",
    "Meditative",
    "Instrumental Pop",
    "Instrumental Rock",
    "Ethnic",
    "Gothic",
    "Darkwave",
    "Techno-Industrial",
    "Electronic",
    "Pop-Folk",
    "Eurodance",
    "Dream",
    "Southern Rock",
    "Comedy",
    "Cult",
    "Gangsta",
    "Top 40",
    "Christian Rap",
    "Pop/Funk",
    "Jungle",
    "Native American",
    "Cabaret",
    "New Wave",
    "Psychedelic",
    "Rave",
    "Showtunes",
    "Trailer",
    "Lo-Fi",
    "Tribal",
    "Acid Punk",
    "Acid Jazz",
    "Polka",
    "Retro",
    "Musical",
    "Rock & Roll",
    "Hard Rock",
    "Folk",
    "Folk-Rock",
    "National Folk",
    "Swing",
    "Fast Fusion",
    "Bebop",
    "Latin",
    "Revival",
    "Celtic",
    "Bluegrass",
    "Avantgarde",
    "Gothic Rock",
    "Progressive Rock",
    "Psychedelic Rock",
    "Symphonic Rock",
    "Slow Rock",
    "Big Band",
    "Chorus",
    "Easy Listening",
    "Acoustic",
    "Humour",
    "Speech",
    "Chanson",
    "Opera",
    "Chamber Music",
    "Sonata",
    "Symphony",
    "Booty Bass",
    "Primus",
    "Porn Groove",
    "Satire",
    "Slow Jam",
    "Club",
    "Tango",
    "Samba",
    "Folklore",
    "Ballad",
    "Power Ballad",
    "Rhythmic Soul",
    "Freestyle",
    "Duet",
    "Punk Rock",
    "Drum Solo",
    "A Cappella",
    "Euro-House",
    "Dance Hall",
    "Goa",
    "Drum & Bass",
    "Club-House",
    "Hardcore",
    "Terror",
    "Indie",
    "BritPop",
    "Afro-Punk",
    "Polsk Punk",
    "Beat",
    "Christian Gangsta Rap",
    "Heavy Metal",
    "Black Metal",
    "Crossover",
    "Contemporary Christian",
    "Christian Rock",
    "Merengue",
    "Salsa",
    "Thrash Metal",
    "Anime",
    "JPop",
    "Synthpop",
];
