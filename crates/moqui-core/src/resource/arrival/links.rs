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

//! Whether an archive holds a symbolic or hard link, read as what unpacks one reads it and with little memory: whatever the
//! archive says of itself, no more than a block, a name or a pax header of it is held at a time. Where two readers of an
//! archive may see different files in it, it counts as unreadable, so nothing is hidden behind the difference.

use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::sync::Arc;

use crate::resource::source::ByteSource;

/// The most of a gzip that is unpacked to look for links: a small file can unpack to a thousand times its size.
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;
/// The most a pax header of a tar may be. Long names are not read at all.
const MAX_PAX: u64 = 1024 * 1024;
const BLOCK: usize = 512;
/// How much of the file is read at a time: some storage opens it anew for each read.
const READ: usize = 128 * 1024;

/// A zip's record of its end, before a comment of at most 65,535 bytes.
const END: usize = 22;
const END_REACH: usize = END + u16::MAX as usize;
/// The most records of an end that are followed, and entries read, of one zip.
const MAX_ENDS: usize = 16;
const MAX_ENTRIES: u64 = 5_000_000;
/// The kind of file a Unix mode names, and that of a symbolic link; and the attribute of one Windows made.
const KIND: u32 = 0o170_000;
const SYMLINK: u32 = 0o120_000;
const REPARSE_POINT: u32 = 0x400;

thread_local! {
    /// What the files of the request being read on this thread may still unpack to ([`OneRequest`]).
    static LEFT: Cell<Option<u64>> = const { Cell::new(None) };
}

/// While this is held, the archives read on this thread unpack to [`MAX_UNPACKED`] together, not each: a request may have
/// thousands of small ones, and others wait for its place. Puts back the one before when dropped.
pub(crate) struct OneRequest(Option<u64>);

impl OneRequest {
    #[must_use = "the limit ends when it is dropped"]
    pub(crate) fn enter() -> Self {
        Self(LEFT.replace(Some(MAX_UNPACKED)))
    }
}

impl Drop for OneRequest {
    fn drop(&mut self) {
        LEFT.set(self.0);
    }
}

/// Whether `content` is an archive that holds a link: false for a file that is none, an error for one that cannot be read
/// (or is too large to look through).
pub(super) fn holds_links(head: &[u8], content: &Arc<dyn ByteSource>) -> Result<bool, String> {
    let reader = || Seekable::buffered(content);
    if is_tar(head) {
        return tar_holds_links(&mut reader());
    }
    if head.starts_with(&[0x1f, 0x8b]) {
        let unpacked = || flate2::bufread::MultiGzDecoder::new(reader());
        let mut start = Vec::new();
        // a gzip of anything but a tar holds no names, whatever it is
        if unpacked().take(BLOCK as u64).read_to_end(&mut start).is_err() || !is_tar(&start) {
            return Ok(false);
        }
        let left = LEFT.get();
        let mut limited = unpacked().take(left.unwrap_or(MAX_UNPACKED));
        let links = tar_holds_links(&mut limited);
        if left.is_some() {
            LEFT.set(Some(limited.limit()));
        }
        return if limited.limit() == 0 {
            Err("it unpacks to too much".to_string())
        } else {
            links
        };
    }
    zip_holds_links(head, content, reader)
}

/// Whether a block is the header of a tar's file, told by its checksum as what unpacks one tells it: an old tar has no magic.
fn is_tar(block: &[u8]) -> bool {
    let Some(block) = block.get(..BLOCK) else {
        return false;
    };
    let Ok(said) = tar::Header::from_byte_slice(block).cksum() else {
        return false;
    };
    // the checksum's own eight bytes count as spaces; some old writers added the bytes as signed
    let summed = || {
        block
            .iter()
            .enumerate()
            .map(|(at, byte)| if (148..156).contains(&at) { b' ' } else { *byte })
    };
    let unsigned: i64 = summed().map(i64::from).sum();
    let signed: i64 = summed().map(|byte| i64::from(byte.cast_signed())).sum();
    let said = i64::from(said);
    said == unsigned || said == signed
}

fn tar_holds_links(from: &mut dyn Read) -> Result<bool, String> {
    let text = |err: std::io::Error| err.to_string();
    let mut archive = tar::Archive::new(from);
    // the size a pax header says the next file has
    let mut said: Option<u64> = None;
    // raw: a long name or a pax header is an entry of its own here, and not read into memory by the library
    for entry in archive.entries().map_err(text)?.raw(true) {
        let mut entry = entry.map_err(text)?;
        let kind = entry.header().entry_type();
        let size = entry.header().entry_size().map_err(text)?;
        if kind.is_symlink() || kind.is_hard_link() {
            return Ok(true);
        }
        if kind.is_pax_local_extensions() || kind.is_pax_global_extensions() {
            if size > MAX_PAX {
                return Err("a pax header is too large".to_string());
            }
            let mut records = Vec::new();
            entry.read_to_end(&mut records).map_err(text)?;
            let mut records = records.as_slice();
            while !records.is_empty() {
                let (key, value) = pax_record(&mut records).ok_or("a pax header that cannot be read")?;
                if key != b"size" {
                    continue;
                }
                let value: u64 = std::str::from_utf8(value)
                    .ok()
                    .and_then(|value| value.parse().ok())
                    .ok_or("a pax header's size is no number")?;
                if kind.is_pax_global_extensions() || said.is_some_and(|other| other != value) {
                    return Err("a pax header gives files another size".to_string());
                }
                said = Some(value);
            }
            continue;
        }
        if kind.is_gnu_longname() || kind.is_gnu_longlink() {
            continue;
        }
        if said.take().is_some_and(|said| said != size) {
            return Err("a file has two sizes".to_string());
        }
        // blocks of a sparse file's map follow its header, and no size counts them
        if entry
            .header()
            .as_gnu()
            .is_some_and(|header| kind.is_gnu_sparse() && header.is_extended())
        {
            return Err("a sparse file's map".to_string());
        }
        // of a directory or a device with a size, some skip that much and some do not
        let has_content = kind.is_file() || kind.is_contiguous() || kind.is_gnu_sparse();
        if size != 0 && !has_content {
            return Err("an entry that is no file has a size".to_string());
        }
    }
    Ok(false)
}

/// The next record of a pax header, `<length> <key>=<value>` and a line break, taken off `records`: by its length, which counts
/// all of it, since a value may hold line breaks (macOS keeps a file's color so). None when it is not one.
fn pax_record<'a>(records: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let all = *records;
    let space = all.iter().position(|byte| *byte == b' ')?;
    let length: usize = std::str::from_utf8(&all[..space]).ok()?.parse().ok()?;
    let record = all.get(space + 1..length)?.strip_suffix(b"\n")?;
    let equals = record.iter().position(|byte| *byte == b'=')?;
    *records = &all[length..];
    Some((&record[..equals], &record[equals + 1..]))
}

/// A zip is read from its end, so one that follows something else (a program that unpacks itself, a picture) is found too.
fn zip_holds_links<R: BufRead + Seek>(
    head: &[u8],
    content: &Arc<dyn ByteSource>,
    reader: impl Fn() -> R,
) -> Result<bool, String> {
    let read = |at: u64, max: usize| content.read_at(at, max).map_err(|err| err.message().to_string());
    let from = content.len().saturating_sub(END_REACH as u64);
    let tail = read(from, END_REACH)?;
    let mut ends = tail
        .windows(END)
        .enumerate()
        .rev()
        .filter(|(_, record)| record.starts_with(b"PK\x05\x06"));
    let mut is_zip = head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06");
    let mut read_one = false;
    let mut left = MAX_ENTRIES;
    // readers differ in which record of the end they take when a comment holds another, so each is followed
    for (at, record) in ends.by_ref().take(MAX_ENDS) {
        let end = from + at as u64;
        let mut starts = vec![end.checked_sub(number(record, 12, 4)), Some(number(record, 16, 4))];
        // a large one's record and its locator are before the end, whatever numbers the end has
        let locator = match end.checked_sub(20) {
            Some(at) => read(at, 20)?,
            None => Vec::new(),
        };
        if locator.starts_with(b"PK\x06\x07") {
            for at in [Some(number(&locator, 8, 8)), end.checked_sub(20 + 56)]
                .into_iter()
                .flatten()
            {
                let record = read(at, 56)?;
                if record.starts_with(b"PK\x06\x06") {
                    starts.extend([at.checked_sub(number(&record, 40, 8)), Some(number(&record, 48, 8))]);
                }
            }
        }
        // the directory is where its offset says, or, with something before the zip, where its size says
        for start in starts.into_iter().flatten() {
            let mut from = reader();
            from.seek(SeekFrom::Start(start)).map_err(|err| err.to_string())?;
            match directory_holds_links(&mut from, &mut left)? {
                Some(true) => return Ok(true),
                Some(false) => read_one = true,
                None => {}
            }
        }
        // one with no files has no directory
        read_one |= number(record, 10, 2) == 0 && number(record, 12, 4) == 0;
        // one whose comment ends with the file is no chance match
        is_zip |= at + END + number(record, 20, 2) as usize == tail.len();
    }
    if (is_zip && !read_one) || ends.next().is_some() {
        return Err("a zip whose directory cannot be read".to_string());
    }
    Ok(false)
}

/// Whether the zip's directory `from` is at names a link; none where there is no directory. `left` is how many more entries
/// may be read.
fn directory_holds_links(from: &mut impl BufRead, left: &mut u64) -> Result<Option<bool>, String> {
    let mut found = None;
    loop {
        let mut entry = Vec::with_capacity(46);
        from.by_ref()
            .take(46)
            .read_to_end(&mut entry)
            .map_err(|err| err.to_string())?;
        if entry.len() < 46 || !entry.starts_with(b"PK\x01\x02") {
            return Ok(found);
        }
        *left = left.checked_sub(1).ok_or("a zip of too many files")?;
        let attributes = u32::try_from(number(&entry, 38, 4)).unwrap_or(u32::MAX);
        if (attributes >> 16) & KIND == SYMLINK || attributes & REPARSE_POINT != 0 {
            return Ok(Some(true));
        }
        found = Some(false);
        let names = number(&entry, 28, 2) + number(&entry, 30, 2) + number(&entry, 32, 2);
        std::io::copy(&mut from.by_ref().take(names), &mut std::io::sink()).map_err(|err| err.to_string())?;
    }
}

/// The little-endian number of `size` bytes at `at`; 0 past the end.
fn number(bytes: &[u8], at: usize, size: usize) -> u64 {
    bytes
        .get(at..at + size)
        .unwrap_or_default()
        .iter()
        .rev()
        .fold(0, |number, byte| (number << 8) | u64::from(*byte))
}

/// A file's content as a reader that can go back.
pub(crate) struct Seekable {
    content: Arc<dyn ByteSource>,
    at: u64,
}

impl Seekable {
    /// The content from its start, read [`READ`] bytes at a time.
    pub(crate) fn buffered(content: &Arc<dyn ByteSource>) -> BufReader<Self> {
        let from = Self {
            content: Arc::clone(content),
            at: 0,
        };
        BufReader::with_capacity(READ, from)
    }
}

/// The most files any record of a zip's end says it has, without reading its directory, which may be as large as the file.
pub(crate) fn zip_says_files(content: &Arc<dyn ByteSource>) -> Result<u64, String> {
    let read = |at: u64, max: usize| content.read_at(at, max).map_err(|err| err.message().to_string());
    let from = content.len().saturating_sub(END_REACH as u64);
    let tail = read(from, END_REACH)?;
    let mut most = 0;
    for (at, record) in tail.windows(END).enumerate() {
        if !record.starts_with(b"PK\x05\x06") {
            continue;
        }
        most = most.max(number(record, 10, 2));
        let Some(before) = (from + at as u64).checked_sub(20) else {
            continue;
        };
        let locator = read(before, 20)?;
        if locator.starts_with(b"PK\x06\x07") {
            for at in [Some(number(&locator, 8, 8)), before.checked_sub(56)]
                .into_iter()
                .flatten()
            {
                let record = read(at, 56)?;
                if record.starts_with(b"PK\x06\x06") {
                    most = most.max(number(&record, 32, 8));
                }
            }
        }
    }
    Ok(most)
}

impl Read for Seekable {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let bytes = self
            .content
            .read_at(self.at, buf.len())
            .map_err(|err| std::io::Error::other(err.message().to_string()))?;
        let count = bytes.len().min(buf.len());
        buf[..count].copy_from_slice(&bytes[..count]);
        self.at += count as u64;
        Ok(count)
    }
}

impl Seek for Seekable {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.content.len().checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = at.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        Ok(self.at)
    }
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
