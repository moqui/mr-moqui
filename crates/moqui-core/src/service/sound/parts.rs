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

//! What of a sound file says something of it: its kind and the blocks of its metadata as they are, found by the file's own
//! table of parts. Nothing in a block is read here but where the next one is: that is for another process
//! ([`super::away`]), which so gets some kilobytes and not the sound.
//!
//! The file is anyone's: each length in it is held to the file, to the part it is in and to a limit, and each step goes on
//! in the file, so none goes round. What is looked at and taken is counted for the file as a whole, however its parts are
//! in one another ([`File`], [`Parts`]), and there is a time for all of it ([`Until`]). A cover is left out, and only where
//! it is is kept; [`cover_of`] takes that one block.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::id3;
use super::Fault;
use crate::resource::source::ByteSource;
use crate::service::window::Window;

/// The most parts that are looked through on one level: the chunks of a file, the boxes in one, the frames of a tag.
const MOST_PARTS: usize = 4096;
/// The most times that a file is looked into, on all levels together.
const MOST_LOOKS: usize = 20_000;
/// The most of one block, of all of them, and how many there may be.
const MOST_BLOCK: usize = 256 * 1024;
const MOST_ALL: usize = 4 * 1024 * 1024;
const MOST_BLOCKS: usize = 4096;
/// The most of a tag that has to be read whole, with the cover in it: of all of them in a file.
const MOST_WHOLE: usize = 24 * 1024 * 1024;
/// The largest cover.
const MOST_COVER: usize = 16 * 1024 * 1024;
/// The start of an MP3's sound, in which its first frame is looked for, and the end of an Ogg, in which its last page is.
const MOST_SOUND: usize = 16 * 1024;
const MOST_END: usize = 128 * 1024;
/// The most of a chapter's frame: its times and its name come before a picture in it.
const MOST_CHAPTER: usize = 16 * 1024;
/// The most values of an APE tag that are looked at.
const MOST_VALUES: u32 = 1000;
pub(super) const MOST_CHAPTERS: usize = 2000;
pub(super) const MOST_TITLE: usize = 1024;

/// Until when a file may be read, from its first byte to what is said of it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Until(Instant);

impl Until {
    pub(super) fn after(time: Duration) -> Self {
        Self(Instant::now() + time)
    }

    /// The time that is left, or that there is none.
    pub(super) fn left(self) -> Result<Duration, Fault> {
        match self.0.saturating_duration_since(Instant::now()) {
            Duration::ZERO => Err(Fault::Failed("it took too long to read".to_string())),
            left => Ok(left),
        }
    }
}

/// The file as it is looked through. Each loop here looks into it at each step, so that the count of looks and the time end
/// every one of them.
struct File<'a> {
    window: Window<'a>,
    looks: usize,
    until: Until,
}

impl File<'_> {
    fn len(&self) -> u64 {
        self.window.len()
    }

    /// The `size` bytes at `at`; none when the file ends before their end, or was looked into too often.
    fn get(&mut self, at: u64, size: usize) -> Result<Option<&[u8]>, Fault> {
        let Some(looks) = self.looks.checked_sub(1) else {
            return Ok(None);
        };
        self.looks = looks;
        self.until.left()?;
        Ok(self.window.get(at, size)?)
    }

    fn array<const N: usize>(&mut self, at: u64) -> Result<Option<[u8; N]>, Fault> {
        Ok(self.get(at, N)?.and_then(|bytes| bytes.try_into().ok()))
    }
}

/// The kinds of block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Role {
    /// The body of a frame of an ID3v2 tag.
    Id3Frame {
        id: String,
        version: u8,
        flags: u16,
    },
    /// All frames of a tag that has to be put right before its frames can be told apart.
    Id3Tag {
        version: u8,
        extended: bool,
    },
    /// The 128 bytes at the end of a file.
    Id3Old,
    /// A value of an APE tag, which some MP3s have at their end.
    Ape {
        id: String,
    },
    /// The start of the sound of an MP3.
    Mpeg,
    /// The comments of FLAC, Vorbis and Opus.
    Vorbis,
    FlacInfo,
    FlacPicture,
    /// The first packet of an Ogg, with the place in the sound of its last page.
    OggHead {
        last: u64,
    },
    /// A chunk of a WAV, or a part of its list.
    Riff {
        id: String,
    },
    Aiff {
        id: String,
    },
    /// A box of an MP4, by the names of those it is in from the movie's own.
    Mp4 {
        id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Block {
    pub(super) role: Role,
    pub(super) bytes: Vec<u8>,
}

/// Where a cover is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Cover {
    role: Role,
    at: u64,
    size: usize,
}

#[derive(Debug)]
pub(super) struct Parts {
    pub(super) content_type: &'static str,
    pub(super) blocks: Vec<Block>,
    pub(super) cover: Option<Cover>,
    /// How many bytes the sound itself has, of a kind whose length is told by that.
    pub(super) sound_size: u64,
    /// How many bytes the blocks have, and those of tags that are read whole.
    taken: usize,
    whole: usize,
}

impl Parts {
    fn new(content_type: &'static str) -> Self {
        Self {
            content_type,
            blocks: Vec::new(),
            cover: None,
            sound_size: 0,
            taken: 0,
            whole: 0,
        }
    }

    /// Take the `size` bytes at `at`, or leave them out where they are too many.
    fn take(&mut self, file: &mut File<'_>, role: Role, at: u64, size: u64) -> Result<(), Fault> {
        let room = MOST_BLOCK.min(MOST_ALL - self.taken);
        if let Some(size) = self.add(file, role, at, size, room)? {
            self.taken += size;
        }
        Ok(())
    }

    /// Take a tag as a whole, with the cover in it.
    fn take_whole(&mut self, file: &mut File<'_>, role: Role, at: u64, size: u64) -> Result<(), Fault> {
        if let Some(size) = self.add(file, role, at, size, MOST_WHOLE - self.whole)? {
            self.whole += size;
        }
        Ok(())
    }

    fn add(
        &mut self,
        file: &mut File<'_>,
        role: Role,
        at: u64,
        size: u64,
        room: usize,
    ) -> Result<Option<usize>, Fault> {
        let size = match usize::try_from(size) {
            Ok(size) if size > 0 && size <= room && self.blocks.len() < MOST_BLOCKS => size,
            _ => return Ok(None),
        };
        let Some(bytes) = file.get(at, size)? else {
            return Ok(None);
        };
        let bytes = bytes.to_vec();
        self.blocks.push(Block { role, bytes });
        Ok(Some(size))
    }

    /// A tag says more than the chunks of the file itself, which cut texts short.
    fn tag_first(&mut self) {
        self.blocks
            .sort_by_key(|block| matches!(block.role, Role::Riff { .. } | Role::Aiff { .. }));
    }

    /// Note where a cover is: the first one, or with `is_front` that instead of another.
    fn note_cover(&mut self, role: Role, at: u64, size: u64, is_front: bool) {
        let size = usize::try_from(size)
            .ok()
            .filter(|size| *size > 0 && *size <= MOST_COVER);
        if let Some(size) = size.filter(|_| is_front || self.cover.is_none()) {
            self.cover = Some(Cover { role, at, size });
        }
    }
}

/// The parts of the sound file in `content`.
pub(super) fn of(content: &dyn ByteSource, until: Until) -> Result<Parts, Fault> {
    let mut file = File {
        window: Window::new(content),
        looks: MOST_LOOKS,
        until,
    };
    let head = content.read_at(0, 16)?;
    let of = |from: usize, name: &[u8]| head.get(from..).is_some_and(|head| head.starts_with(name));
    if of(0, b"OggS") {
        ogg(&mut file, content)
    } else if of(0, b"RIFF") && of(8, b"WAVE") {
        wav(&mut file)
    } else if of(0, b"FORM") && (of(8, b"AIFF") || of(8, b"AIFC")) {
        aiff(&mut file)
    } else if of(4, b"ftyp") {
        mp4(&mut file)
    } else {
        tagged(&mut file)
    }
}

/// The block with the cover of the file.
#[cfg(any(test, feature = "image"))]
pub(super) fn cover_of(content: &dyn ByteSource, until: Until) -> Result<Option<Block>, Fault> {
    let parts = of(content, until)?;
    if let Some(Cover { role, at, size }) = parts.cover {
        let bytes = content.read_at(at, size)?;
        return Ok(Some(Block { role, bytes }));
    }
    // those of an Ogg are among its comments, and those of a tag that is read whole in it
    let whole = |block: &Block| matches!(block.role, Role::Vorbis | Role::Id3Tag { .. });
    Ok(parts.blocks.into_iter().find(whole))
}

fn long(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |sum, byte| (sum << 8) | u64::from(*byte))
}

fn name_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| char::from(*byte)).collect()
}

// ----- MP3, and what else begins with an ID3 tag -----

fn tagged(file: &mut File<'_>) -> Result<Parts, Fault> {
    let mut parts = Parts::new("audio/mpeg");
    let mut at = 0;
    // some have more than one, of which the first is the last that was written
    for _ in 0..4 {
        match id3_tag(file, &mut parts, at, file.len())? {
            Some(end) => at = end,
            None => break,
        }
    }
    let Some(first) = file.array::<4>(at)? else {
        return if at > 0 { Ok(parts) } else { Err(Fault::Unsupported) };
    };
    if &first == b"fLaC" {
        parts.content_type = "audio/flac";
        flac(file, &mut parts, at + 4)?;
        return Ok(parts);
    }
    // the layer bits of AAC as a stream are none
    if first[0] == 0xff && first[1] & 0xf6 == 0xf0 {
        parts.content_type = "audio/aac";
        return Ok(parts);
    }
    if at == 0 && !id3::is_frame(first) {
        return Err(Fault::Unsupported);
    }
    let end = old_tag(file, &mut parts, at)?;
    let taken = u64::try_from(MOST_SOUND)
        .unwrap_or(u64::MAX)
        .min(end.saturating_sub(at));
    parts.sound_size = end.saturating_sub(at);
    parts.take(file, Role::Mpeg, at, taken)?;
    Ok(parts)
}

/// The tags at the end of the file: one of APE, which says more, and that of old. Where the sound ends.
fn old_tag(file: &mut File<'_>, parts: &mut Parts, from: u64) -> Result<u64, Fault> {
    let end = file.len();
    let at = end.saturating_sub(128);
    if at > from && file.array::<3>(at)?.is_some_and(|name| &name == b"TAG") {
        let sound = ape_tag(file, parts, from, at)?;
        parts.take(file, Role::Id3Old, at, 128)?;
        return Ok(sound);
    }
    ape_tag(file, parts, from, end)
}

/// The values of an APE tag that ends at `end`, as its last 32 bytes say. Where it begins, or `end` when there is none.
fn ape_tag(file: &mut File<'_>, parts: &mut Parts, from: u64, end: u64) -> Result<u64, Fault> {
    let foot = end.saturating_sub(32);
    let Some(tail) = file.array::<32>(foot)?.filter(|tail| tail.starts_with(b"APETAGEX")) else {
        return Ok(end);
    };
    let number = |at: usize| u32::from_le_bytes([tail[at], tail[at + 1], tail[at + 2], tail[at + 3]]);
    let Some(first) = end.checked_sub(number(12).into()).filter(|first| *first >= from) else {
        return Ok(end);
    };
    let mut at = first;
    for _ in 0..number(16).min(MOST_VALUES) {
        // its size, its kind, its name to a zero
        let room = usize::try_from(foot.saturating_sub(at)).unwrap_or(usize::MAX);
        let Some(head) = file.get(at, room.min(8 + 256))?.filter(|head| head.len() > 8) else {
            break;
        };
        let size = u64::from(u32::from_le_bytes([head[0], head[1], head[2], head[3]]));
        let is_text = head[4] & 0b110 == 0;
        let Some(length) = head[8..].iter().position(|byte| *byte == 0) else {
            break;
        };
        let id = name_of(&head[8..8 + length]);
        let body = at + 9 + length as u64;
        at = body + size;
        if at > foot {
            break;
        }
        if is_text {
            parts.take(file, Role::Ape { id }, body, size)?;
        }
    }
    // some say it at the start too
    let head = first.saturating_sub(32).max(from);
    let has_head = file.array::<8>(head)?.is_some_and(|name| &name == b"APETAGEX");
    Ok(if has_head { head } else { first })
}

/// The frames of an ID3v2 tag at `at`, in a part of the file that ends at `to`. Where it ends, or none when there is no tag.
fn id3_tag(file: &mut File<'_>, parts: &mut Parts, at: u64, to: u64) -> Result<Option<u64>, Fault> {
    let Some(head) = file.array::<10>(at)? else {
        return Ok(None);
    };
    let (version, flags) = (head[3], head[5]);
    let Some(size) = id3::safe(&head[6..]).filter(|_| head.starts_with(b"ID3")) else {
        return Ok(None);
    };
    let first = at + 10;
    let end = (first + u64::from(size)).min(to);
    if first > end {
        return Ok(None);
    }
    let after = end + if flags & 0x10 != 0 { 10 } else { 0 };
    if !(2..=4).contains(&version) {
        return Ok(Some(after));
    }
    let extended = version > 2 && flags & 0x40 != 0;
    // an older tag that was made safe as a whole says the sizes of before
    if version < 4 && flags & 0x80 != 0 {
        parts.take_whole(file, Role::Id3Tag { version, extended }, first, end - first)?;
        return Ok(Some(after));
    }
    let mut next = first;
    if extended {
        let Some(size) = file.array::<4>(first)? else {
            return Ok(Some(after));
        };
        next += id3::extended_size(version, size);
    }
    for _ in 0..MOST_PARTS {
        let head_size = id3::head_size(version);
        if next + head_size as u64 >= end {
            break;
        }
        let Some(head) = file.get(next, head_size)?.and_then(|head| id3::Head::of(version, head)) else {
            break;
        };
        let body = next + head_size as u64;
        let size = frame_size(file, &head, body, end)?;
        let Some(stop) = body.checked_add(size).filter(|stop| *stop <= end) else {
            break;
        };
        frame(file, parts, &head, version, body, size)?;
        next = stop;
    }
    Ok(Some(after))
}

/// The size of a frame. Some programs wrote the sizes of a tag of version 4 as those of version 3: what follows tells.
fn frame_size(file: &mut File<'_>, head: &id3::Head, body: u64, end: u64) -> Result<u64, Fault> {
    let (size, other) = head.sizes;
    let Some(other) = other else {
        return Ok(size.into());
    };
    let mut fits = |size: u32| -> Result<bool, Fault> {
        let at = body + u64::from(size);
        if at >= end {
            return Ok(at == end);
        }
        let next = file.get(at, 4)?;
        Ok(next.is_some_and(|name| name.iter().all(|byte| *byte == 0) || id3::is_name(name)))
    };
    Ok(if !fits(size)? && fits(other)? { other } else { size }.into())
}

fn frame(
    file: &mut File<'_>,
    parts: &mut Parts,
    head: &id3::Head,
    version: u8,
    at: u64,
    size: u64,
) -> Result<(), Fault> {
    let role = Role::Id3Frame {
        id: head.id.clone(),
        version,
        flags: head.flags,
    };
    match head.id.as_str() {
        "APIC" | "PIC" => {
            let start = usize::try_from(size.min(64)).unwrap_or(0);
            let is_front = file
                .get(at, start)?
                .is_some_and(|start| id3::is_front(version, head.flags, start));
            parts.note_cover(role, at, size, is_front);
        }
        "CHAP" => parts.take(file, role, at, size.min(MOST_CHAPTER as u64))?,
        id if id3::is_wanted(id) => parts.take(file, role, at, size)?,
        _ => {}
    }
    Ok(())
}

// ----- FLAC and Ogg -----

fn flac(file: &mut File<'_>, parts: &mut Parts, mut at: u64) -> Result<(), Fault> {
    for _ in 0..MOST_PARTS {
        let Some(head) = file.array::<4>(at)? else { break };
        let size = long(&head[1..]);
        let body = at + 4;
        match head[0] & 0x7f {
            0 => parts.take(file, Role::FlacInfo, body, size)?,
            4 => parts.take(file, Role::Vorbis, body, size)?,
            6 => {
                let is_front = file.array::<4>(body)? == Some([0, 0, 0, 3]);
                parts.note_cover(Role::FlacPicture, body, size, is_front);
            }
            _ => {}
        }
        if head[0] & 0x80 != 0 {
            break;
        }
        at = body + size;
    }
    Ok(())
}

/// The first two packets of an Ogg's first stream, its head and its comments, and the place of its last page.
fn ogg(file: &mut File<'_>, content: &dyn ByteSource) -> Result<Parts, Fault> {
    let mut parts = Parts::new("audio/ogg");
    let mut packets: Vec<Vec<u8>> = vec![Vec::new()];
    let mut stream = None;
    let mut at = 0;
    let mut taken = 0;
    'pages: for _ in 0..MOST_PARTS {
        let Some(head) = file.array::<27>(at)?.filter(|head| head.starts_with(b"OggS")) else {
            break;
        };
        let serial = [head[14], head[15], head[16], head[17]];
        let Some(sizes) = file.get(at + 27, usize::from(head[26]))?.map(<[u8]>::to_vec) else {
            break;
        };
        let body = at + 27 + sizes.len() as u64;
        at = body + sizes.iter().map(|size| u64::from(*size)).sum::<u64>();
        // of a film the sound is another stream than the first
        if *stream.get_or_insert(serial) != serial {
            continue;
        }
        let size = sizes.iter().map(|size| usize::from(*size)).sum();
        taken += size;
        if taken > MOST_WHOLE {
            break;
        }
        let Some(mut page) = file.get(body, size)? else {
            break;
        };
        for size in sizes {
            let Some((bytes, rest)) = page.split_at_checked(size.into()) else {
                break 'pages;
            };
            page = rest;
            if let Some(packet) = packets.last_mut() {
                packet.extend_from_slice(bytes);
            }
            if size < 255 {
                if packets.len() == 2 {
                    break 'pages;
                }
                packets.push(Vec::new());
            }
        }
    }
    let mut packets = packets.into_iter();
    let head = packets.next().unwrap_or_default();
    let name: &[u8] = if head.starts_with(b"OpusHead") {
        b"OpusTags"
    } else if head.starts_with(b"\x01vorbis") {
        b"\x03vorbis"
    } else {
        return Err(Fault::Unsupported);
    };
    let last = last_page(content, stream.unwrap_or_default())?;
    parts.blocks.push(Block {
        role: Role::OggHead { last },
        bytes: head,
    });
    if let Some(comments) = packets.next().as_deref().and_then(|packet| packet.strip_prefix(name)) {
        parts.blocks.push(Block {
            role: Role::Vorbis,
            bytes: comments.to_vec(),
        });
    }
    Ok(parts)
}

/// The place in the sound that the last page of a stream says; 0 when it is not found.
fn last_page(content: &dyn ByteSource, stream: [u8; 4]) -> Result<u64, Fault> {
    let from = content.len().saturating_sub(MOST_END as u64);
    let end = content.read_at(from, MOST_END)?;
    let last = memchr::memmem::rfind_iter(&end, b"OggS").find_map(|at| {
        let head = end.get(at..at + 18)?;
        let place = u64::from_le_bytes(head.get(6..14)?.try_into().ok()?);
        (head[14..18] == stream && place != u64::MAX).then_some(place)
    });
    Ok(last.unwrap_or(0))
}

// ----- WAV and AIFF -----

fn wav(file: &mut File<'_>) -> Result<Parts, Fault> {
    let mut parts = Parts::new("audio/wav");
    let mut at = 12;
    for _ in 0..MOST_PARTS {
        let Some(head) = file.array::<8>(at)? else { break };
        let size = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
        let (id, body) = (name_of(&head[..4]), at + 8);
        match id.as_str() {
            // one that was never ended goes to the end of the file
            "data" => parts.sound_size = size.min(file.len().saturating_sub(body)),
            "fmt " | "LIST" => parts.take(file, Role::Riff { id }, body, size)?,
            "id3 " | "ID3 " => {
                let end = (body + size).min(file.len());
                id3_tag(file, &mut parts, body, end)?;
            }
            _ => {}
        }
        at = body + size + size % 2;
    }
    parts.tag_first();
    Ok(parts)
}

fn aiff(file: &mut File<'_>) -> Result<Parts, Fault> {
    let mut parts = Parts::new("audio/aiff");
    let mut at = 12;
    for _ in 0..MOST_PARTS {
        let Some(head) = file.array::<8>(at)? else { break };
        let size = long(&head[4..]);
        let (id, body) = (name_of(&head[..4]), at + 8);
        match id.as_str() {
            "COMM" | "NAME" | "AUTH" => parts.take(file, Role::Aiff { id }, body, size)?,
            "ID3 " | "id3 " => {
                let end = (body + size).min(file.len());
                id3_tag(file, &mut parts, body, end)?;
            }
            _ => {}
        }
        at = body + size + size % 2;
    }
    parts.tag_first();
    Ok(parts)
}

// ----- MP4 -----

/// A box: its name, and where what is in it begins and ends.
struct Inside {
    name: [u8; 4],
    from: u64,
    to: u64,
}

/// The boxes from `at` to `end`. Those of the whole file are no more than the looks there are for it.
fn boxes(file: &mut File<'_>, mut at: u64, end: u64) -> Result<Vec<Inside>, Fault> {
    let mut found = Vec::new();
    while found.len() < MOST_PARTS && at + 8 <= end {
        let Some(head) = file.array::<8>(at)? else { break };
        let (size, from) = match long(&head[..4]) {
            // to the end of what it is in
            0 => (end - at, at + 8),
            1 => match file.array::<8>(at + 8)? {
                Some(size) => (u64::from_be_bytes(size), at + 16),
                None => break,
            },
            size => (size, at + 8),
        };
        let Some(to) = at.checked_add(size).filter(|to| *to >= from && *to <= end) else {
            break;
        };
        found.push(Inside {
            name: [head[4], head[5], head[6], head[7]],
            from,
            to,
        });
        at = to;
    }
    Ok(found)
}

fn mp4(file: &mut File<'_>) -> Result<Parts, Fault> {
    let mut parts = Parts::new("audio/mp4");
    let end = file.len();
    let Some(movie) = boxes(file, 0, end)?.into_iter().find(|inside| &inside.name == b"moov") else {
        return Err(Fault::BadInput);
    };
    let role = |id: &str| Role::Mp4 { id: id.to_string() };
    for part in boxes(file, movie.from, movie.to)? {
        match &part.name {
            b"mvhd" => parts.take(file, role("mvhd"), part.from, part.to - part.from)?,
            b"trak" => track(file, &mut parts, &part)?,
            b"udta" => {
                for part in boxes(file, part.from, part.to)? {
                    match &part.name {
                        b"chpl" => parts.take(file, role("chpl"), part.from, part.to - part.from)?,
                        b"meta" => items(file, &mut parts, &part)?,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(parts)
}

/// The items of the list that iTunes made: titles, names and the cover.
fn items(file: &mut File<'_>, parts: &mut Parts, meta: &Inside) -> Result<(), Fault> {
    // some programs leave out the version of this box
    let from = match file.array::<8>(meta.from)? {
        Some(head) if &head[4..] == b"hdlr" => meta.from,
        _ => meta.from + 4,
    };
    for list in boxes(file, from, meta.to)? {
        if &list.name != b"ilst" {
            continue;
        }
        for item in boxes(file, list.from, list.to)? {
            let id = name_of(&item.name);
            let size = item.to - item.from;
            if &item.name == b"covr" {
                parts.note_cover(Role::Mp4 { id }, item.from, size, false);
            } else if &item.name != b"----" {
                parts.take(file, Role::Mp4 { id }, item.from, size)?;
            }
        }
    }
    Ok(())
}

/// What tells of a track whether it is one of chapters, and where its texts are.
fn track(file: &mut File<'_>, parts: &mut Parts, track: &Inside) -> Result<(), Fault> {
    let mut found = Vec::new();
    let mut is_text = false;
    for part in boxes(file, track.from, track.to)? {
        match &part.name {
            b"tkhd" => found.push(("tkhd", part)),
            b"tref" => {
                let chapters = boxes(file, part.from, part.to)?
                    .into_iter()
                    .find(|inside| &inside.name == b"chap");
                found.extend(chapters.map(|inside| ("chap", inside)));
            }
            b"mdia" => {
                for part in boxes(file, part.from, part.to)? {
                    match &part.name {
                        b"mdhd" => found.push(("mdhd", part)),
                        b"hdlr" => {
                            is_text = file
                                .array::<4>(part.from + 8)?
                                .is_some_and(|kind| matches!(&kind, b"text" | b"sbtl"));
                        }
                        b"minf" => {
                            for part in boxes(file, part.from, part.to)? {
                                if &part.name != b"stbl" {
                                    continue;
                                }
                                for part in boxes(file, part.from, part.to)? {
                                    let name = match &part.name {
                                        b"stts" => "stts",
                                        b"stsz" => "stsz",
                                        b"stsc" => "stsc",
                                        b"stco" => "stco",
                                        b"co64" => "co64",
                                        _ => continue,
                                    };
                                    found.push((name, part));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    for (name, part) in found {
        // the tables of the sound itself are large, and say nothing here
        if name == "chap" || is_text {
            parts.take(file, Role::Mp4 { id: name.to_string() }, part.from, part.to - part.from)?;
        }
    }
    Ok(())
}
