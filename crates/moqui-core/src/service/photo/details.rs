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

//! What a photo's blocks of metadata say, one answer of what may be said in several places, and which place it came from.
//! This runs in a process of its own ([`super::away`]) where there is one.
//!
//! **When** it was taken: EXIF's original date, then XMP's, the date it was made as XMP and IPTC have it, the date it was
//! digitized, and last EXIF's date of change, which an editor may have set. **Where**: EXIF, else XMP. **Words** (title,
//! caption, keywords, rating): XMP, which programs for photos write, then IPTC, then EXIF.

use std::io::Read as _;

use serde::{Deserialize, Serialize};

use super::iptc::Iptc;
use super::parts::{Block, Role};
use super::tiff::{tag, Tiff};
use super::when::{offset_text, Moment};
use super::xmp::{Name, Xmp};
use super::{heic, iptc, limited, xmp, Fault};

/// The most of XMP once it is unpacked.
const MOST_UNPACKED: u64 = 4 * 1024 * 1024;
const MOST_KEYWORDS: usize = 200;
/// Texts that a camera writes of itself where a caption goes.
const NO_CAPTION: [&str; 6] = [
    "OLYMPUS DIGITAL CAMERA",
    "SONY DSC",
    "DIGITAL CAMERA",
    "SAMSUNG CAMERA PICTURES",
    "MINOLTA DIGITAL CAMERA",
    "KODAK Digital Still Camera",
];

/// A value and the place it came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Found<T> {
    pub(super) value: T,
    pub(super) source: String,
}

fn said_by<T>(value: T, source: &str) -> Found<T> {
    Found {
        value,
        source: source.to_string(),
    }
}

/// Texts of a date: the day, and the clock's time and its zone where they are known.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Taken {
    pub(super) day: String,
    pub(super) local: Option<String>,
    pub(super) zone: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Position {
    pub(super) latitude: f64,
    pub(super) longitude: f64,
    /// Meters over the sea, below it less than 0.
    pub(super) altitude: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Details {
    /// As shown: turned as `orientation` says.
    pub(super) sides: Option<(u32, u32)>,
    /// How a viewer has yet to turn it, 1 to 8 as EXIF counts.
    pub(super) orientation: u8,
    pub(super) taken: Option<Found<Taken>>,
    pub(super) position: Option<Found<Position>>,
    pub(super) make: Option<String>,
    pub(super) model: Option<String>,
    pub(super) lens: Option<String>,
    pub(super) exposure_seconds: Option<f64>,
    pub(super) aperture: Option<f64>,
    pub(super) iso: Option<u32>,
    pub(super) focal_length: Option<f64>,
    pub(super) focal_length_35: Option<u32>,
    pub(super) flash: Option<bool>,
    pub(super) rating: Option<Found<u8>>,
    pub(super) title: Option<Found<String>>,
    pub(super) caption: Option<Found<String>>,
    pub(super) keywords: Option<Found<Vec<String>>>,
}

/// A HEIC opened: its size as shown and its blocks ([`heic`]).
pub(super) struct Opened {
    pub(super) sides: (u32, u32),
    /// Whether its own properties turn it, so that its EXIF does not.
    pub(super) turned: bool,
    pub(super) blocks: Vec<Block>,
}

/// What `blocks` say of a photo of `sides`, as stored.
pub(super) fn read(sides: Option<(u32, u32)>, blocks: Vec<Block>) -> Result<Details, Fault> {
    if let [Block {
        role: Role::Whole,
        bytes,
        ..
    }] = blocks.as_slice()
    {
        let opened = heic::open(bytes)?;
        return Ok(of_blocks(Some(opened.sides), opened.turned, &opened.blocks));
    }
    Ok(of_blocks(sides, false, &blocks))
}

fn of_blocks(sides: Option<(u32, u32)>, turned: bool, blocks: &[Block]) -> Details {
    let block = |role| {
        blocks
            .iter()
            .find_map(|block| (block.role == role).then_some(block.bytes.as_slice()))
    };
    let pieces = blocks.iter().filter(|block| block.role == Role::Tiff);
    let none = Tiff::of(vec![(0, b"II*\0\0\0\0\0")]);
    let Some(tiff) = Tiff::of(pieces.map(|block| (block.at, block.bytes.as_slice())).collect()).or(none) else {
        return Details::default();
    };
    let first = tiff.first();
    let exif = tiff.inner(&first, tag::EXIF);
    let gps = tiff.inner(&first, tag::GPS);
    let unpacked = block(Role::PackedXmp).map(|packed| {
        let mut text = Vec::new();
        // what comes before it breaks off is read
        let _ = flate2::read::ZlibDecoder::new(packed)
            .take(MOST_UNPACKED)
            .read_to_end(&mut text);
        text
    });
    let xmp = block(Role::Xmp)
        .or(unpacked.as_deref())
        .or_else(|| first.bytes(tag::XMP))
        .map(xmp::read)
        .unwrap_or_default();
    let iptc = block(Role::Iptc)
        .or_else(|| first.bytes(tag::IPTC))
        .or_else(|| first.bytes(tag::PHOTOSHOP))
        .map(iptc::read)
        .unwrap_or_default();

    // a raw file's first picture is its preview, whose size is not the photo's
    let raw = first.number(tag::SUBFILE).is_some_and(|kind| kind % 2.0 == 1.0)
        || first.has(tag::DNG_VERSION)
        || tiff.at(8, 2) == Some(b"CR");
    let side = |tag| first.number(tag).filter(|side| *side >= 1.0).map(|side| side as u32);
    let sides = sides.or_else(|| side(tag::WIDTH).zip(side(tag::HEIGHT)).filter(|_| !raw));
    let orientation = first
        .number(tag::ORIENTATION)
        .filter(|turn| !turned && (1.0..=8.0).contains(turn))
        .map_or(1, |turn| turn as u8);
    let text = |text: Option<String>| text.and_then(|text| limited(&text, 200));
    let or_xmp = |found: Option<String>, name| text(found.or_else(|| xmp.text(name).map(str::to_string)));
    let positive = |number: Option<f64>| number.filter(|number| *number > 0.0);
    let whole = |number: Option<f64>| {
        positive(number)
            .filter(|number| *number < 1e9)
            .map(|number| number as u32)
    };
    Details {
        sides: sides.map(|(width, height)| {
            if orientation >= 5 {
                (height, width)
            } else {
                (width, height)
            }
        }),
        orientation,
        taken: taken(|tag| exif.text(tag), first.text(tag::MODIFIED), &xmp, &iptc),
        position: position(&gps, &xmp),
        make: or_xmp(first.text(tag::MAKE), Name::Make),
        model: or_xmp(first.text(tag::MODEL), Name::Model),
        lens: or_xmp(exif.text(tag::LENS), Name::Lens),
        exposure_seconds: positive(exif.number(tag::EXPOSURE)),
        aperture: positive(exif.number(tag::APERTURE)),
        iso: whole(exif.number(tag::ISO)),
        focal_length: positive(exif.number(tag::FOCAL_LENGTH)),
        focal_length_35: whole(exif.number(tag::FOCAL_LENGTH_35)),
        flash: exif.number(tag::FLASH).map(|flash| flash % 2.0 == 1.0),
        rating: rating(&xmp, first.number(tag::RATING)),
        title: first_of([
            (xmp.text(Name::Title).map(str::to_string), "xmp"),
            (iptc.title, "iptc"),
            (first.wide_text(tag::XP_TITLE), "exif"),
        ]),
        caption: first_of([
            (xmp.text(Name::Caption).map(str::to_string), "xmp"),
            (iptc.caption, "iptc"),
            (first.text(tag::DESCRIPTION), "exif"),
            (first.wide_text(tag::XP_COMMENT), "exif"),
        ]),
        keywords: keywords([
            (xmp.all(Name::Keywords).map(str::to_string).collect(), "xmp"),
            (iptc.keywords, "iptc"),
            (
                first
                    .wide_text(tag::XP_KEYWORDS)
                    .map(|text| text.split(';').map(str::to_string).collect())
                    .unwrap_or_default(),
                "exif",
            ),
        ]),
    }
}

fn taken(
    exif: impl Fn(u16) -> Option<String>,
    modified: Option<String>,
    xmp: &Xmp,
    iptc: &Iptc,
) -> Option<Found<Taken>> {
    let of_exif =
        |date: Option<String>, zone: u16| Moment::parse(&date?).map(|moment| moment.with_offset(exif(zone).as_deref()));
    let of_xmp = |name| Moment::parse(xmp.text(name)?);
    let original = of_exif(exif(tag::TAKEN), tag::TAKEN_ZONE).map(|moment| {
        let part = exif(tag::TAKEN_FRACTION).unwrap_or_default();
        moment.with_fraction(&part)
    });
    let said = [
        (original, "exifOriginal"),
        (of_xmp(Name::Taken), "xmpOriginal"),
        (of_xmp(Name::Created), "xmpCreated"),
        (iptc.created.as_deref().and_then(Moment::parse), "iptcCreated"),
        (of_exif(exif(tag::DIGITIZED), tag::DIGITIZED_ZONE), "exifDigitized"),
        (of_xmp(Name::Digitized), "xmpDigitized"),
        (of_exif(modified, tag::MODIFIED_ZONE), "exifModified"),
    ];
    let (mut moment, source) = said
        .iter()
        .find_map(|(moment, source)| moment.map(|moment| (moment, *source)))?;
    if moment.offset.is_none() {
        // the zone may be beside the same time said elsewhere
        let same = said
            .iter()
            .filter_map(|(other, _)| *other)
            .filter(|other| moment.is_at(other));
        moment.offset = same.filter_map(|other| other.offset).next();
    }
    let local = moment.time.map(|time| moment.day.to_datetime(time).to_string());
    Some(said_by(
        Taken {
            day: moment.day.to_string(),
            zone: moment.offset.filter(|_| local.is_some()).map(offset_text),
            local,
        },
        source,
    ))
}

fn position(gps: &super::tiff::Directory<'_, '_>, xmp: &Xmp) -> Option<Found<Position>> {
    let degrees = |value: u16, side: u16, below: u8| {
        let parts = gps.numbers(value)?;
        let degrees: f64 = parts.iter().zip([1.0, 60.0, 3600.0]).map(|(part, of)| part / of).sum();
        let below = gps.bytes(side)?.first()?.eq_ignore_ascii_case(&below);
        Some(if below { -degrees } else { degrees })
    };
    let found = degrees(tag::LATITUDE, tag::NORTH_SOUTH, b'S').zip(degrees(tag::LONGITUDE, tag::EAST_WEST, b'W'));
    let (place, altitude, source) = match found.and_then(place) {
        Some(place) => {
            let below = gps.bytes(tag::BELOW_SEA) == Some(&[1]);
            (place, gps.number(tag::ALTITUDE).map(|high| (high, below)), "exif")
        }
        None => {
            let degrees = |name| xmp.text(name).and_then(xmp_degrees);
            let altitude = xmp.text(Name::Altitude).and_then(|text| match text.split_once('/') {
                Some((high, of)) => Some(high.trim().parse::<f64>().ok()? / of.trim().parse::<f64>().ok()?),
                None => text.parse::<f64>().ok(),
            });
            let below = xmp.text(Name::BelowSea) == Some("1");
            (
                place((degrees(Name::Latitude)?, degrees(Name::Longitude)?))?,
                altitude.map(|high| (high, below)),
                "xmp",
            )
        }
    };
    let altitude = altitude
        .map(|(high, below)| if below { -high.abs() } else { high })
        .filter(|high| high.abs() < 100_000.0);
    Some(said_by(
        Position {
            latitude: place.0,
            longitude: place.1,
            altitude,
        },
        source,
    ))
}

/// A latitude and longitude that are on the globe. Both 0 is what a camera writes that has not found its place yet.
fn place((latitude, longitude): (f64, f64)) -> Option<(f64, f64)> {
    let on = latitude.abs() <= 90.0 && longitude.abs() <= 180.0 && (latitude, longitude) != (0.0, 0.0);
    // to the centimeter
    let rounded = |degrees: f64| (degrees * 1e7).round() / 1e7;
    on.then(|| (rounded(latitude), rounded(longitude)))
}

/// Degrees as XMP has them: `12,34.5678N` or `12,34,56N`.
fn xmp_degrees(text: &str) -> Option<f64> {
    let side = text.chars().next_back()?.to_ascii_uppercase();
    let parts = text.get(..text.len().checked_sub(1)?)?;
    let mut degrees = 0.0;
    for (part, of) in parts.splitn(3, ',').zip([1.0, 60.0, 3600.0]) {
        degrees += part.trim().parse::<f64>().ok().filter(|part| *part >= 0.0)? / of;
    }
    match side {
        'N' | 'E' => Some(degrees),
        'S' | 'W' => Some(-degrees),
        _ => None,
    }
}

/// 1 to 5 stars; none is no rating, and neither is what a program marks a rejected photo with.
fn rating(xmp: &Xmp, exif: Option<f64>) -> Option<Found<u8>> {
    let stars = |number: f64| (1.0..=5.0).contains(&number).then_some(number.round() as u8);
    match xmp.text(Name::Rating).and_then(|text| text.parse::<f64>().ok()) {
        Some(number) => stars(number).map(|stars| said_by(stars, "xmp")),
        None => exif.and_then(stars).map(|stars| said_by(stars, "exif")),
    }
}

fn first_of<const N: usize>(said: [(Option<String>, &str); N]) -> Option<Found<String>> {
    said.into_iter().find_map(|(text, source)| {
        let text = limited(&text?, 4000).filter(|text| !NO_CAPTION.contains(&text.as_str()))?;
        Some(said_by(text, source))
    })
}

fn keywords<const N: usize>(said: [(Vec<String>, &str); N]) -> Option<Found<Vec<String>>> {
    said.into_iter().find_map(|(words, source)| {
        let mut kept: Vec<String> = Vec::new();
        for word in words.iter().filter_map(|word| limited(word, 200)) {
            if kept.len() < MOST_KEYWORDS && !kept.contains(&word) {
                kept.push(word);
            }
        }
        (!kept.is_empty()).then(|| said_by(kept, source))
    })
}
