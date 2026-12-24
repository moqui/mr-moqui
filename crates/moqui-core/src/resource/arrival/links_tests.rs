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

use std::io::Write;

use super::super::tests::{gzip, tar_of, zip_of};
use super::*;
use crate::resource::source::MemorySource;

fn links(bytes: &[u8]) -> Result<bool, String> {
    let content: Arc<dyn ByteSource> = Arc::new(MemorySource::new(bytes.to_vec()));
    holds_links(&bytes[..bytes.len().min(BLOCK)], &content)
}

/// A tar's entry: its header with its checksum, and `content` to the next block.
fn entry(kind: u8, name: &str, size: u64, content: &[u8]) -> Vec<u8> {
    let mut header = tar::Header::new_ustar();
    header.set_path(name).unwrap();
    header.set_mode(0o644);
    header.set_size(size);
    header.set_entry_type(tar::EntryType::new(kind));
    header.set_cksum();
    let mut out = header.as_bytes().to_vec();
    out.extend_from_slice(content);
    out.resize(out.len().next_multiple_of(BLOCK), 0);
    out
}

fn tar(entries: &[Vec<u8>]) -> Vec<u8> {
    [entries.concat(), vec![0; 2 * BLOCK]].concat()
}

/// A reader that counts what was taken of it.
struct Counted<R> {
    from: R,
    taken: u64,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let count = self.from.read(buf)?;
        self.taken += count as u64;
        Ok(count)
    }
}

/// A megabyte of gzip is a gigabyte of a tar's long name or pax header, which a library reads into memory. Here the header of
/// either is all that is held: what a pax header says of its size is refused before any of it is read, and a long name is
/// passed over a buffer at a time. The control is a tar.gz with a long name of a usual length.
#[test]
fn a_tar_that_says_a_name_is_huge_takes_no_memory() {
    let pax = entry(b'x', "x", 1 << 30, b"");
    let mut from = Counted {
        from: std::io::Cursor::new(pax).chain(std::io::repeat(0)),
        taken: 0,
    };
    assert_eq!(tar_holds_links(&mut from), Err("a pax header is too large".to_string()));
    assert_eq!(from.taken, BLOCK as u64, "none of what it says it holds was read");

    // a long name of 64 MB before a link: passed over, and the link is found
    let long = 64 << 20;
    let mut bytes = entry(b'L', "././@LongLink", long, b"");
    bytes.resize(BLOCK + usize::try_from(long).unwrap(), b'a');
    bytes.extend(tar(&[entry(b'2', "b", 0, b"")]));
    let small = gzip(&bytes);
    drop(bytes);
    assert!(small.len() < 1 << 20, "{}", small.len());
    let mut largest = Largest(0);
    let mut unpacked = flate2::read::MultiGzDecoder::new(small.as_slice());
    assert_eq!(tar_holds_links(&mut Asked(&mut unpacked, &mut largest)), Ok(true));
    assert!(largest.0 <= 64 * 1024, "asked for {} bytes at once", largest.0);

    let named = tar(&[
        entry(b'L', "././@LongLink", 200, &[b'a'; 200]),
        entry(b'0', "a", 1, b"a"),
    ]);
    assert_eq!(links(&gzip(&named)), Ok(false));
}

/// The most bytes that were asked for at once, which is the largest buffer something was read into.
struct Largest(usize);
struct Asked<'a>(&'a mut dyn Read, &'a mut Largest);

impl Read for Asked<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.1 .0 = self.1 .0.max(buf.len());
        self.0.read(buf)
    }
}

/// Where two readers would go on at different places, the one that hides a link must not be ours: it is refused.
#[test]
fn a_tar_two_readers_see_differently_is_unreadable() {
    let link = || entry(b'2', "b", 0, b"");
    let file = |size: u64| entry(b'0', "a", size, &vec![b'a'; usize::try_from(size).unwrap()]);
    let pax = |kind: u8, text: &str| entry(kind, "x", text.len() as u64, text.as_bytes());
    let sparse = {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::GNUSparse);
        header.set_size(0);
        header.as_gnu_mut().unwrap().set_is_extended(true);
        header.set_cksum();
        header.as_bytes().to_vec()
    };
    for (what, bytes) in [
        ("another size", tar(&[pax(b'x', "10 size=0\n"), file(512), link()])),
        ("two sizes", tar(&[pax(b'x', "10 size=0\n10 size=1\n"), file(1)])),
        ("a size for all", tar(&[pax(b'g', "10 size=1\n"), file(1)])),
        ("a directory's size", tar(&[entry(b'5', "d", 512, &link())])),
        ("a sparse map", tar(&[sparse, link()])),
        // of two readers one may stop at a record that ends where its length does not say, and the other go on
        ("a record cut short", tar(&[pax(b'x', "99 size=0\n"), file(1)])),
        ("a record with no line break", tar(&[pax(b'x', "10 size=1 "), file(1)])),
        ("cut short in a header", tar(&[file(1), link()])[..1100].to_vec()),
    ] {
        assert!(links(&bytes).is_err(), "{what}: {:?}", links(&bytes));
    }
    for (what, bytes) in [
        ("the same size", tar(&[pax(b'x', "10 size=1\n"), file(1)])),
        (
            "another key",
            tar(&[pax(b'x', "11 path=aa\n"), file(1), entry(b'5', "d", 0, b"")]),
        ),
        // as macOS writes a file's color
        (
            "a value with a line break",
            tar(&[pax(b'x', "22 SCHILY.xattr.x=a\nb\n10 size=1\n"), file(1)]),
        ),
    ] {
        assert_eq!(links(&bytes), Ok(false), "{what}");
    }
}

/// A tar from before there was a magic is one by its checksum, as for what unpacks it.
#[test]
fn an_old_tar_is_read_too() {
    let old = |kind: u8| {
        let mut header = tar::Header::new_old();
        header.set_path("b").unwrap();
        header.set_size(0);
        header.set_entry_type(tar::EntryType::new(kind));
        header.set_cksum();
        tar(&[header.as_bytes().to_vec()])
    };
    assert!(!old(b'2').windows(5).any(|at| at == b"ustar"));
    assert_eq!(links(&old(b'2')), Ok(true));
    assert_eq!(links(&gzip(&old(b'1'))), Ok(true));
    assert_eq!(links(&old(b'0')), Ok(false));
}

/// What unpacks a zip looks for its end, whatever the file starts with and whatever its comment holds.
#[test]
fn a_zip_after_something_else_is_read_too() {
    let after = |zip: Vec<u8>| [b"#!/bin/sh\nexit\n".to_vec(), zip].concat();
    // a comment, whose length the record of the end says in its last two bytes
    let comment = |mut zip: Vec<u8>, comment: &[u8]| {
        let at = zip.len() - 2;
        zip[at..].copy_from_slice(&u16::try_from(comment.len()).unwrap().to_le_bytes());
        [zip, comment.to_vec()].concat()
    };
    let false_end = [b"PK\x05\x06".as_slice(), &[0; 18]].concat();
    for (what, bytes) in [
        ("after a script", after(zip_of(true))),
        ("a comment that is an end too", comment(zip_of(true), &false_end)),
        ("something after it", [zip_of(true), b"more".to_vec()].concat()),
    ] {
        assert_eq!(links(&bytes), Ok(true), "{what}");
    }
    for (what, bytes) in [
        ("after a script", after(zip_of(false))),
        ("with a comment", comment(zip_of(false), b"a comment")),
        (
            "no files",
            zip::ZipWriter::new(std::io::Cursor::new(Vec::new()))
                .finish()
                .unwrap()
                .into_inner(),
        ),
        (
            "the words of an end alone",
            b"a text of PK\x05\x06 and what follows it in a file".to_vec(),
        ),
        ("cut short", b"PK\x05\x06".to_vec()[..3].to_vec()),
    ] {
        assert_eq!(links(&bytes), Ok(false), "{what}");
    }
    assert!(
        links(&comment(zip_of(true), &false_end.repeat(MAX_ENDS + 1))).is_err(),
        "too many ends to follow"
    );
    // a link Windows made has an attribute and no mode
    let mut reparse = zip_of(false);
    let entry = reparse.windows(4).position(|at| at == b"PK\x01\x02").unwrap();
    reparse[entry + 38..entry + 42].copy_from_slice(&REPARSE_POINT.to_le_bytes());
    assert_eq!(links(&reparse), Ok(true));
    // a tar is told by its first block
    let mut held = Vec::new();
    held.write_all(&tar_of(None)).unwrap();
    assert_eq!(links(&held), Ok(false));
}

/// The archives of one request unpack to a gigabyte together, so that a request of many small ones does not hold its place for
/// minutes; each request has its own. The control is the same archives, each alone.
#[test]
fn the_archives_of_a_request_unpack_to_a_limit_together() {
    let zeros = |size: u64| gzip(&[entry(b'0', "a", 0, b""), vec![0; usize::try_from(size).unwrap()]].concat());
    let one = zeros(8 * 1024 * 1024);
    let request = OneRequest::enter();
    LEFT.set(Some(20 * 1024 * 1024));
    // a tar ends at its first empty blocks, so what is counted is what was read of each
    let read = || {
        let before = LEFT.get().unwrap();
        assert_eq!(links(&one), Ok(false));
        before - LEFT.get().unwrap()
    };
    assert!(read() > 0, "nothing was counted");
    LEFT.set(Some(BLOCK as u64));
    assert!(links(&one).is_err(), "past the request's limit");
    drop(request);
    assert_eq!(links(&one), Ok(false), "a request of its own");
}
