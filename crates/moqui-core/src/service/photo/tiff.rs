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

//! The TIFF structure that EXIF is, and that a tiff's file is: directories of tagged values, each at the place its
//! directory says. Two sides read it. [`pieces`] copies out of a tiff's file the directories and the values that
//! [`super::details`] asks for, so the file itself, which may be large, stays where it is. [`Tiff`] reads the values, of
//! those pieces or of an EXIF block whole.
//!
//! No place in it is trusted: three directories are read, each once, so none can lead back to another; a directory has at
//! most [`MOST_ENTRIES`] entries, and each tag that is asked for is taken once; and a value is within its limit and its
//! piece, or is not there.

use super::Fault;
use crate::service::window::Window;

/// The most entries of a directory that are read.
const MOST_ENTRIES: u16 = 1024;
/// The most bytes of a value: a text, or numbers.
const MOST_VALUE: usize = 16 * 1024;
/// The most bytes of XMP or IPTC as a value.
const MOST_BLOCK: usize = 2 * 1024 * 1024;

pub(super) mod tag {
    //! The tags that are read.

    pub(in crate::service::photo) const SUBFILE: u16 = 0x00fe;
    pub(in crate::service::photo) const WIDTH: u16 = 0x0100;
    pub(in crate::service::photo) const HEIGHT: u16 = 0x0101;
    pub(in crate::service::photo) const DESCRIPTION: u16 = 0x010e;
    pub(in crate::service::photo) const MAKE: u16 = 0x010f;
    pub(in crate::service::photo) const MODEL: u16 = 0x0110;
    pub(in crate::service::photo) const ORIENTATION: u16 = 0x0112;
    pub(in crate::service::photo) const MODIFIED: u16 = 0x0132;
    pub(in crate::service::photo) const XMP: u16 = 0x02bc;
    pub(in crate::service::photo) const RATING: u16 = 0x4746;
    pub(in crate::service::photo) const IPTC: u16 = 0x83bb;
    pub(in crate::service::photo) const PHOTOSHOP: u16 = 0x8649;
    pub(in crate::service::photo) const EXIF: u16 = 0x8769;
    pub(in crate::service::photo) const GPS: u16 = 0x8825;
    pub(in crate::service::photo) const XP_TITLE: u16 = 0x9c9b;
    pub(in crate::service::photo) const XP_COMMENT: u16 = 0x9c9c;
    pub(in crate::service::photo) const XP_KEYWORDS: u16 = 0x9c9e;
    pub(in crate::service::photo) const DNG_VERSION: u16 = 0xc612;
    // of the EXIF directory
    pub(in crate::service::photo) const EXPOSURE: u16 = 0x829a;
    pub(in crate::service::photo) const APERTURE: u16 = 0x829d;
    pub(in crate::service::photo) const ISO: u16 = 0x8827;
    pub(in crate::service::photo) const TAKEN: u16 = 0x9003;
    pub(in crate::service::photo) const DIGITIZED: u16 = 0x9004;
    pub(in crate::service::photo) const MODIFIED_ZONE: u16 = 0x9010;
    pub(in crate::service::photo) const TAKEN_ZONE: u16 = 0x9011;
    pub(in crate::service::photo) const DIGITIZED_ZONE: u16 = 0x9012;
    pub(in crate::service::photo) const FLASH: u16 = 0x9209;
    pub(in crate::service::photo) const FOCAL_LENGTH: u16 = 0x920a;
    pub(in crate::service::photo) const TAKEN_FRACTION: u16 = 0x9291;
    pub(in crate::service::photo) const FOCAL_LENGTH_35: u16 = 0xa405;
    pub(in crate::service::photo) const LENS: u16 = 0xa434;
    // of the GPS directory
    pub(in crate::service::photo) const NORTH_SOUTH: u16 = 1;
    pub(in crate::service::photo) const LATITUDE: u16 = 2;
    pub(in crate::service::photo) const EAST_WEST: u16 = 3;
    pub(in crate::service::photo) const LONGITUDE: u16 = 4;
    pub(in crate::service::photo) const BELOW_SEA: u16 = 5;
    pub(in crate::service::photo) const ALTITUDE: u16 = 6;
}

const FIRST: [u16; 16] = [
    tag::SUBFILE,
    tag::WIDTH,
    tag::HEIGHT,
    tag::DESCRIPTION,
    tag::MAKE,
    tag::MODEL,
    tag::ORIENTATION,
    tag::MODIFIED,
    tag::XMP,
    tag::RATING,
    tag::IPTC,
    tag::PHOTOSHOP,
    tag::XP_TITLE,
    tag::XP_COMMENT,
    tag::XP_KEYWORDS,
    tag::DNG_VERSION,
];
const EXIF: [u16; 13] = [
    tag::EXPOSURE,
    tag::APERTURE,
    tag::ISO,
    tag::TAKEN,
    tag::DIGITIZED,
    tag::MODIFIED_ZONE,
    tag::TAKEN_ZONE,
    tag::DIGITIZED_ZONE,
    tag::FLASH,
    tag::FOCAL_LENGTH,
    tag::TAKEN_FRACTION,
    tag::FOCAL_LENGTH_35,
    tag::LENS,
];
const GPS: [u16; 6] = [
    tag::NORTH_SOUTH,
    tag::LATITUDE,
    tag::EAST_WEST,
    tag::LONGITUDE,
    tag::BELOW_SEA,
    tag::ALTITUDE,
];

/// Which end of a number comes first.
#[derive(Clone, Copy)]
struct Order {
    little: bool,
}

impl Order {
    fn of(head: &[u8]) -> Option<Self> {
        match head.get(..4)? {
            b"II*\0" => Some(Self { little: true }),
            b"MM\0*" => Some(Self { little: false }),
            _ => None,
        }
    }

    fn short(self, bytes: [u8; 2]) -> u16 {
        if self.little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        }
    }

    fn long(self, bytes: [u8; 4]) -> u32 {
        if self.little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        }
    }
}

/// One tagged value of a directory.
#[derive(Clone, Copy)]
struct Entry {
    tag: u16,
    kind: u16,
    /// Its bytes in all.
    size: usize,
    /// The value when it is of 4 bytes at most, else its place.
    held: [u8; 4],
}

/// The bytes of one number of a kind.
fn size_of(kind: u16) -> Option<usize> {
    match kind {
        1 | 2 | 6 | 7 => Some(1),
        3 | 8 => Some(2),
        4 | 9 | 11 | 13 => Some(4),
        5 | 10 | 12 => Some(8),
        _ => None,
    }
}

impl Entry {
    /// The entries of a directory's table, the first of each tag.
    fn all(order: Order, table: &[u8]) -> Vec<Self> {
        let mut found: Vec<Self> = Vec::new();
        for entry in table.as_chunks::<12>().0 {
            let [t0, t1, k0, k1, c0, c1, c2, c3, held @ ..] = *entry;
            let (tag, kind) = (order.short([t0, t1]), order.short([k0, k1]));
            let size = usize::try_from(order.long([c0, c1, c2, c3]))
                .ok()
                .zip(size_of(kind))
                .and_then(|(count, size)| count.checked_mul(size));
            if let Some(size) = size.filter(|_| found.iter().all(|other| other.tag != tag)) {
                found.push(Self { tag, kind, size, held });
            }
        }
        found
    }

    /// Where the value is when it is not in the entry.
    fn place(&self, order: Order) -> Option<u64> {
        (self.size > 4).then(|| u64::from(order.long(self.held)))
    }

    fn most(&self) -> usize {
        match self.tag {
            tag::XMP | tag::IPTC | tag::PHOTOSHOP => MOST_BLOCK,
            _ => MOST_VALUE,
        }
    }
}

/// The pieces of a tiff's file that [`Tiff`] reads, each with its place.
pub(super) fn pieces(file: &mut Window<'_>) -> Result<Vec<(u64, Vec<u8>)>, Fault> {
    // past the header, what a raw file of one camera maker says it is
    let head = file.get(0, 10)?.ok_or(Fault::BadInput)?.to_vec();
    let order = Order::of(&head).ok_or(Fault::BadInput)?;
    let mut found = Vec::new();
    let place = |bytes: &[u8]| -> Option<u64> { Some(order.long(bytes.get(4..8)?.try_into().ok()?).into()) };
    let first = place(&head).ok_or(Fault::BadInput)?;
    found.push((0, head));
    let first = directory(file, order, first, &FIRST, &mut found)?.ok_or(Fault::BadInput)?;
    for (named, tags) in [(tag::EXIF, EXIF.as_slice()), (tag::GPS, GPS.as_slice())] {
        if let Some(entry) = first.iter().find(|entry| entry.tag == named && entry.size == 4) {
            // one that is not where it is said to be costs its own values only
            directory(file, order, order.long(entry.held).into(), tags, &mut found)?;
        }
    }
    Ok(found)
}

/// Add the table of the directory at `at` and its values of `tags` to `found`: its entries, or none when it is not there.
fn directory(
    file: &mut Window<'_>,
    order: Order,
    at: u64,
    tags: &[u16],
    found: &mut Vec<(u64, Vec<u8>)>,
) -> Result<Option<Vec<Entry>>, Fault> {
    let Some(count) = file.array(at)? else {
        return Ok(None);
    };
    let count = order.short(count).min(MOST_ENTRIES);
    let Some(table) = file.get(at, 2 + usize::from(count) * 12)? else {
        return Ok(None);
    };
    let entries = Entry::all(order, &table[2..]);
    found.push((at, table.to_vec()));
    for entry in entries.iter().filter(|entry| tags.contains(&entry.tag)) {
        let Some(place) = entry.place(order).filter(|_| entry.size <= entry.most()) else {
            continue;
        };
        if let Some(value) = file.get(place, entry.size)? {
            found.push((place, value.to_vec()));
        }
    }
    Ok(Some(entries))
}

/// A TIFF structure, or the pieces of one.
pub(super) struct Tiff<'a> {
    order: Order,
    pieces: Vec<(u64, &'a [u8])>,
}

impl<'a> Tiff<'a> {
    pub(super) fn of(pieces: Vec<(u64, &'a [u8])>) -> Option<Self> {
        let (_, head) = pieces.iter().find(|(at, _)| *at == 0)?;
        Some(Self {
            order: Order::of(head)?,
            pieces,
        })
    }

    pub(super) fn at(&self, at: u64, size: usize) -> Option<&'a [u8]> {
        self.pieces.iter().find_map(|(from, piece)| {
            let from = usize::try_from(at.checked_sub(*from)?).ok()?;
            piece.get(from..from.checked_add(size)?)
        })
    }

    pub(super) fn first(&self) -> Directory<'a, '_> {
        let place = self.at(4, 4).and_then(|bytes| bytes.try_into().ok());
        self.directory(place.map(|place| self.order.long(place)))
    }

    /// The directory that `named` of `first` leads to.
    pub(super) fn inner(&self, first: &Directory<'a, '_>, named: u16) -> Directory<'a, '_> {
        self.directory(
            first
                .entry(named)
                .filter(|entry| entry.size == 4)
                .map(|entry| self.order.long(entry.held)),
        )
    }

    /// The directory at a place: of one cut short the entries that are there, and of one that is not there none.
    fn directory(&self, at: Option<u32>) -> Directory<'a, '_> {
        let table = at.map(u64::from).and_then(|at| {
            let count = self.order.short(self.at(at, 2)?.try_into().ok()?).min(MOST_ENTRIES);
            (0..=usize::from(count))
                .rev()
                .find_map(|count| self.at(at + 2, count * 12))
        });
        Directory {
            tiff: self,
            entries: Entry::all(self.order, table.unwrap_or_default()),
        }
    }
}

pub(super) struct Directory<'a, 't> {
    tiff: &'t Tiff<'a>,
    entries: Vec<Entry>,
}

impl Directory<'_, '_> {
    fn entry(&self, tag: u16) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.tag == tag)
    }

    pub(super) fn has(&self, tag: u16) -> bool {
        self.entry(tag).is_some()
    }

    /// A value's bytes.
    pub(super) fn bytes(&self, tag: u16) -> Option<&[u8]> {
        let entry = self.entry(tag).filter(|entry| entry.size <= entry.most())?;
        match entry.place(self.tiff.order) {
            Some(place) => self.tiff.at(place, entry.size),
            None => entry.held.get(..entry.size),
        }
    }

    /// The numbers of a value; none when one of them is no number, as 0 over 0 is not.
    pub(super) fn numbers(&self, tag: u16) -> Option<Vec<f64>> {
        let order = self.tiff.order;
        let kind = self.entry(tag)?.kind;
        let bytes = self.bytes(tag)?;
        let longs =
            |bytes: &[u8]| -> Vec<u32> { bytes.as_chunks::<4>().0.iter().map(|long| order.long(*long)).collect() };
        let signed = |long: u32| f64::from(i32::from_ne_bytes(long.to_ne_bytes()));
        let numbers: Vec<f64> = match kind {
            1 | 7 => bytes.iter().map(|byte| f64::from(*byte)).collect(),
            3 => bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|short| f64::from(order.short(*short)))
                .collect(),
            4 => longs(bytes).into_iter().map(f64::from).collect(),
            9 => longs(bytes).into_iter().map(signed).collect(),
            5 => longs(bytes)
                .as_chunks::<2>()
                .0
                .iter()
                .map(|[a, b]| f64::from(*a) / f64::from(*b))
                .collect(),
            10 => longs(bytes)
                .as_chunks::<2>()
                .0
                .iter()
                .map(|[a, b]| signed(*a) / signed(*b))
                .collect(),
            _ => return None,
        };
        (!numbers.is_empty() && numbers.iter().all(|number| number.is_finite())).then_some(numbers)
    }

    pub(super) fn number(&self, tag: u16) -> Option<f64> {
        self.numbers(tag)?.first().copied()
    }

    /// A text, up to its first NUL.
    pub(super) fn text(&self, tag: u16) -> Option<String> {
        self.entry(tag).filter(|entry| matches!(entry.kind, 1 | 2 | 7))?;
        let bytes = self.bytes(tag)?.split(|byte| *byte == 0).next()?;
        Some(super::text_of(bytes))
    }

    /// A text as Windows writes it, in UTF-16.
    pub(super) fn wide_text(&self, tag: u16) -> Option<String> {
        let units = self
            .bytes(tag)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit));
        let units: Vec<u16> = units.take_while(|unit| *unit != 0).collect();
        Some(String::from_utf16_lossy(&units))
    }
}
