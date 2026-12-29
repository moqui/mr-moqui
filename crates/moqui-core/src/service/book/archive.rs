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

//! A book's zip read by range: its directory, and then one member at a time, never the whole file.
//!
//! - **One reading of it.** The record of its end ends with the file, the directory lies right before that record, at the
//!   place it says, and has as many entries as it says; two entries of one name, or a member whose own header names another,
//!   are damage. So no two readers may see different files in it.
//! - **Names.** An entry whose name is no plain path within the package ([`plain`]), or that is a link, is no member: nothing
//!   can name it. Nothing is ever written to a disk by its name.
//! - **Limits.** The file, the count of the entries, the directory, and for each member what it unpacks to and how many times its
//!   packed size that is ([`Limits`]), or how much larger it is packed ([`Entry::is_padded`]), and the time of the call, asked at
//!   each read. A member is unpacked to the size the directory says and its checksum is compared.

use std::collections::HashMap;
use std::io::Read;

use serde::{Deserialize, Serialize};

use super::{Fault, Limits};
use crate::resource::source::ByteSource;

/// The record of a zip's end, before a comment of at most 65,535 bytes; a large one's locator and record; an entry of the
/// directory and a member's own header, before their names.
const END: usize = 22;
const LOCATOR: u64 = 20;
const LARGE_END: u64 = 56;
const ENTRY: usize = 46;
const HEADER: usize = 30;
/// The most a directory takes: 20,000 entries of long names are some 4 MB.
const MOST_DIRECTORY: u64 = 32 << 20;
/// How much is read at a time.
const WINDOW: usize = 1 << 20;
/// Under this size a member may be packed as well as it will.
const SMALL: u64 = 1 << 20;
/// What a member may be larger packed than unpacked, beside an eighth of it.
const PADDING: u64 = 64 << 10;
/// The longest name of a member, in bytes.
const MOST_NAME: usize = 1024;
/// The kind of file a Unix mode names, and that of a symbolic link; and the attribute of one Windows made.
const KIND: u64 = 0o170_000;
const SYMLINK: u64 = 0o120_000;
const REPARSE_POINT: u64 = 0x400;

/// Where a member is and what it unpacks to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Entry {
    at: u64,
    packed: u64,
    pub(super) size: u64,
    pub(super) crc: u32,
    method: u16,
}

impl Entry {
    /// Whether it is far larger packed than unpacked, which no packing makes of a file: reading it would be work for nothing.
    fn is_padded(&self) -> bool {
        self.packed > self.size.saturating_add(self.size / 8).saturating_add(PADDING)
    }

    /// The bytes that reading it goes through, packed or unpacked.
    pub(super) fn work(&self) -> u64 {
        self.size.max(self.packed)
    }
}

/// Whether `name` is a path within the package that nothing reads as something else: no scheme or drive, nothing above it or
/// from the root, no `#`, `\` or control character.
pub(super) fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MOST_NAME
        && !name.contains(['\\', ':', '#', '\u{fffd}'])
        && !name.chars().any(char::is_control)
        && name.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// The little-endian number of `size` bytes at `at`; 0 past the end.
fn number(bytes: &[u8], at: usize, size: usize) -> u64 {
    let bytes = bytes.get(at..at + size).unwrap_or_default();
    bytes
        .iter()
        .rev()
        .fold(0, |number, byte| (number << 8) | u64::from(*byte))
}

/// [`number`] of two bytes, as a length.
fn length(bytes: &[u8], at: usize) -> usize {
    usize::try_from(number(bytes, at, 2)).unwrap_or(usize::MAX)
}

fn read_at(source: &dyn ByteSource, at: u64, size: u64, limits: &Limits) -> Result<Vec<u8>, Fault> {
    let wanted = usize::try_from(size).map_err(|_| Fault::TooLarge)?;
    let mut out = Vec::new();
    while out.len() < wanted {
        limits.left()?;
        let part = source
            .read_at(at + out.len() as u64, (wanted - out.len()).min(WINDOW))
            .map_err(|err| Fault::Failed(err.message().to_string()))?;
        if part.is_empty() {
            return Err(Fault::Damaged);
        }
        out.extend_from_slice(&part);
    }
    Ok(out)
}

/// The place of the directory, its size and its count of entries.
struct Directory {
    at: u64,
    size: u64,
    count: u64,
}

fn directory(source: &dyn ByteSource, limits: &Limits) -> Result<Directory, Fault> {
    let reach = source.len().min((END + usize::from(u16::MAX)) as u64);
    let from = source.len() - reach;
    let tail = read_at(source, from, reach, limits)?;
    let at = tail
        .windows(END)
        .enumerate()
        .rev()
        .find(|(at, record)| record.starts_with(b"PK\x05\x06") && at + END + length(record, 20) == tail.len())
        .map(|(at, _)| at)
        .ok_or(Fault::Damaged)?;
    let record = &tail[at..];
    let mut end = from + at as u64;
    let mut found = Directory {
        at: number(record, 16, 4),
        size: number(record, 12, 4),
        count: number(record, 10, 2),
    };
    let mut disks = [number(record, 4, 2), number(record, 6, 2)];
    let locator = match end.checked_sub(LOCATOR) {
        Some(at) => read_at(source, at, LOCATOR, limits)?,
        None => Vec::new(),
    };
    if locator.starts_with(b"PK\x06\x07") {
        let at = number(&locator, 8, 8);
        // the record lies right before what tells its place
        if at.checked_add(LARGE_END).is_none_or(|record| record > end - LOCATOR) {
            return Err(Fault::Damaged);
        }
        let large = read_at(source, at, LARGE_END, limits)?;
        if !large.starts_with(b"PK\x06\x06") {
            return Err(Fault::Damaged);
        }
        found = Directory {
            at: number(&large, 48, 8),
            size: number(&large, 40, 8),
            count: number(&large, 32, 8),
        };
        disks = [number(&large, 16, 4), number(&large, 20, 4)];
        end = at;
    }
    if disks != [0, 0] || found.at.checked_add(found.size) != Some(end) {
        return Err(Fault::Damaged);
    }
    Ok(found)
}

/// The members of the zip in `source` by their names.
///
/// # Errors
///
/// It is no zip, or one that is encrypted, damaged or past a limit.
pub(super) fn members(source: &dyn ByteSource, limits: &Limits) -> Result<HashMap<String, Entry>, Fault> {
    if source.len() > limits.bytes {
        return Err(Fault::TooLarge);
    }
    let head = source
        .read_at(0, 4)
        .map_err(|err| Fault::Failed(err.message().to_string()))?;
    if head != b"PK\x03\x04" {
        return Err(Fault::Unsupported);
    }
    let directory = directory(source, limits)?;
    if directory.count > limits.members as u64 || directory.size > MOST_DIRECTORY {
        return Err(Fault::TooLarge);
    }
    let bytes = read_at(source, directory.at, directory.size, limits)?;
    let mut rest = bytes.as_slice();
    let mut found = HashMap::new();
    for _ in 0..directory.count {
        let Some((entry, after)) = rest
            .split_at_checked(ENTRY)
            .filter(|(entry, _)| entry.starts_with(b"PK\x01\x02"))
        else {
            return Err(Fault::Damaged);
        };
        let (name, after) = after.split_at_checked(length(entry, 28)).ok_or(Fault::Damaged)?;
        let (extra, after) = after.split_at_checked(length(entry, 30)).ok_or(Fault::Damaged)?;
        rest = after.get(length(entry, 32)..).ok_or(Fault::Damaged)?;
        let (flags, method) = (number(entry, 8, 2), number(entry, 10, 2));
        // the bits of an encrypted member and of an encrypted directory, and the method that names the first
        if flags & 0x2001 != 0 || method == 99 {
            return Err(Fault::Encrypted);
        }
        let member = sizes(entry, extra, u16::try_from(method).unwrap_or(u16::MAX))?;
        let whole = member.at.checked_add(HEADER as u64 + member.packed);
        if whole.is_none_or(|end| end > directory.at) {
            return Err(Fault::Damaged);
        }
        let attributes = number(entry, 38, 4);
        let is_link = (attributes >> 16) & KIND == SYMLINK || attributes & REPARSE_POINT != 0;
        let Some(name) = std::str::from_utf8(name).ok().filter(|name| plain(name) && !is_link) else {
            continue;
        };
        if found.insert(name.to_string(), member).is_some() {
            return Err(Fault::Damaged);
        }
    }
    if !rest.is_empty() {
        return Err(Fault::Damaged);
    }
    Ok(found)
}

/// The entry's place and sizes, those that do not fit its fields from its record of large ones.
fn sizes(entry: &[u8], mut extra: &[u8], method: u16) -> Result<Entry, Fault> {
    let mut size = number(entry, 24, 4);
    let mut packed = number(entry, 20, 4);
    let mut at = number(entry, 42, 4);
    let too_large = u64::from(u32::MAX);
    if [size, packed, at].contains(&too_large) {
        let mut large: &[u8] = &[];
        while extra.len() >= 4 {
            let end = 4 + length(extra, 2);
            if number(extra, 0, 2) == 1 {
                large = extra.get(4..end).ok_or(Fault::Damaged)?;
                break;
            }
            extra = extra.get(end..).unwrap_or_default();
        }
        for field in [&mut size, &mut packed, &mut at] {
            if *field == too_large {
                let (value, rest) = large.split_at_checked(8).ok_or(Fault::Damaged)?;
                (*field, large) = (number(value, 0, 8), rest);
            }
        }
    }
    Ok(Entry {
        at,
        packed,
        size,
        crc: u32::try_from(number(entry, 16, 4)).unwrap_or_default(),
        method,
    })
}

/// The member `name` unpacked, when that is at most `most` bytes.
///
/// # Errors
///
/// It is past a limit or the time of the call, damaged, or packed in a way that is not read; or the storage failed.
pub(super) fn member(
    source: &dyn ByteSource,
    name: &str,
    entry: &Entry,
    most: u64,
    limits: &Limits,
) -> Result<Vec<u8>, Fault> {
    if entry.size > most || (entry.size > SMALL && entry.size / entry.packed.max(1) > limits.ratio) {
        return Err(Fault::TooLarge);
    }
    if entry.is_padded() {
        return Err(Fault::Damaged);
    }
    limits.left()?;
    let mut from = Windows {
        source,
        limits,
        at: entry.at,
        // a small member comes with its header
        window: usize::try_from(entry.packed)
            .unwrap_or(WINDOW)
            .saturating_add(HEADER + 2 * MOST_NAME)
            .min(WINDOW),
        held: Vec::new(),
        taken: 0,
        failed: None,
    };
    let unpacked = unpack(&mut from, name, entry);
    match from.failed {
        Some(why) => Err(why),
        None => unpacked,
    }
}

fn unpack(from: &mut Windows<'_>, name: &str, entry: &Entry) -> Result<Vec<u8>, Fault> {
    let damaged = |_| Fault::Damaged;
    let mut header = [0; HEADER];
    from.read_exact(&mut header).map_err(damaged)?;
    let mut own = vec![0; length(&header, 26)];
    from.read_exact(&mut own).map_err(damaged)?;
    let of_entry = header.starts_with(b"PK\x03\x04")
        && own == name.as_bytes()
        && number(&header, 6, 2) & 1 == 0
        && number(&header, 8, 2) == u64::from(entry.method);
    if !of_entry {
        return Err(Fault::Damaged);
    }
    std::io::copy(&mut from.by_ref().take(number(&header, 28, 2)), &mut std::io::sink()).map_err(damaged)?;
    let packed = from.take(entry.packed);
    let most = entry.size.saturating_add(1);
    let mut out = Vec::new();
    match entry.method {
        0 => packed.take(most).read_to_end(&mut out),
        8 => flate2::read::DeflateDecoder::new(packed)
            .take(most)
            .read_to_end(&mut out),
        _ => return Err(Fault::Unsupported),
    }
    .map_err(damaged)?;
    let mut crc = flate2::Crc::new();
    crc.update(&out);
    if out.len() as u64 != entry.size || crc.sum() != entry.crc {
        return Err(Fault::Damaged);
    }
    Ok(out)
}

/// The source from a place on, a window at a time.
struct Windows<'a> {
    source: &'a dyn ByteSource,
    limits: &'a Limits,
    at: u64,
    window: usize,
    held: Vec<u8>,
    taken: usize,
    /// Why no more was read, when that is no damage of the book: the storage gave nothing, or the time is over.
    failed: Option<Fault>,
}

impl Read for Windows<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.taken == self.held.len() {
            let window = self.limits.left().and_then(|_| {
                let window = self.source.read_at(self.at, self.window);
                window.map_err(|err| Fault::Failed(err.message().to_string()))
            });
            self.held = window.map_err(|why| {
                self.failed = Some(why);
                std::io::Error::other("no more is read")
            })?;
            self.at += self.held.len() as u64;
            self.taken = 0;
        }
        let count = buf.len().min(self.held.len() - self.taken);
        buf[..count].copy_from_slice(&self.held[self.taken..self.taken + count]);
        self.taken += count;
        Ok(count)
    }
}
