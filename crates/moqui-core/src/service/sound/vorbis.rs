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

//! The comments of FLAC, Vorbis and Opus, FLAC's picture, and how long these last.

use std::collections::BTreeMap;

use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine as _;

use super::details::{millis, Chapter, Details};
use super::parts::MOST_CHAPTERS;

/// The most comments that are read.
const MOST: usize = 10_000;

/// The bytes of a size, and what comes after them.
fn sized(bytes: &[u8], size: impl Fn([u8; 4]) -> u32) -> Option<(&[u8], &[u8])> {
    let (count, rest) = bytes.split_first_chunk::<4>()?;
    rest.split_at_checked(usize::try_from(size(*count)).ok()?)
}

/// Each comment, its name in upper case. One that breaks off is the last.
fn each(bytes: &[u8]) -> impl Iterator<Item = (String, &[u8])> {
    let after = sized(bytes, u32::from_le_bytes).and_then(|(_vendor, rest)| rest.split_first_chunk::<4>());
    let (count, mut rest) = after.map_or((0, bytes), |(count, rest)| (u32::from_le_bytes(*count), rest));
    let count = usize::try_from(count).unwrap_or(MOST).min(MOST);
    (0..count)
        .map_while(move |_| {
            let (comment, after) = sized(rest, u32::from_le_bytes)?;
            rest = after;
            Some(comment)
        })
        .filter_map(|comment| {
            let at = comment.iter().take(100).position(|byte| *byte == b'=')?;
            Some((
                String::from_utf8_lossy(&comment[..at]).to_uppercase(),
                &comment[at + 1..],
            ))
        })
}

pub(super) fn comments(details: &mut Details, bytes: &[u8]) {
    let mut found: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut chapters: BTreeMap<usize, Chapter> = BTreeMap::new();
    for (name, value) in each(bytes) {
        let tag = match name.as_str() {
            "TITLE" => "title",
            "ARTIST" => "artist",
            "ALBUM" => "album",
            "ALBUMARTIST" | "ALBUM ARTIST" => "album_artist",
            "COMPOSER" => "composer",
            "GENRE" => "genre",
            "DATE" | "YEAR" => "date",
            "TRACKNUMBER" | "TRACK" => "track",
            "DISCNUMBER" | "DISC" => "disc",
            "COMPILATION" => "compilation",
            "METADATA_BLOCK_PICTURE" | "COVERART" => {
                details.has_cover = true;
                continue;
            }
            other => {
                chapter(&mut chapters, other, &String::from_utf8_lossy(value));
                continue;
            }
        };
        found
            .entry(tag)
            .or_default()
            .push(String::from_utf8_lossy(value).into_owned());
    }
    for (name, values) in found {
        // a date and a year of the same thing
        if name == "date" {
            details.say(name, values.first());
        } else {
            details.say(name, values);
        }
    }
    details.chapters.extend(chapters.into_values());
}

/// CHAPTER001=00:01:02.500 and CHAPTER001NAME=The start.
fn chapter(chapters: &mut BTreeMap<usize, Chapter>, name: &str, value: &str) {
    let Some(rest) = name.strip_prefix("CHAPTER") else {
        return;
    };
    let (number, is_name) = rest.strip_suffix("NAME").map_or((rest, false), |number| (number, true));
    let Ok(number) = number.parse::<usize>() else { return };
    if chapters.len() >= MOST_CHAPTERS && !chapters.contains_key(&number) {
        return;
    }
    if is_name {
        // the time comes first
        if let Some(chapter) = chapters.get_mut(&number) {
            chapter.title = value.to_string();
        }
        return;
    }
    let parts: Vec<f64> = value.trim().split(':').map_while(|part| part.parse().ok()).collect();
    if let [hours, minutes, seconds] = parts[..] {
        let millis = ((hours * 60.0 + minutes) * 60.0 + seconds) * 1000.0;
        if (0.0..1e12).contains(&millis) {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let start_ms = millis.round() as u64;
            chapters.entry(number).or_default().start_ms = start_ms;
        }
    }
}

/// The picture that an Ogg has among its comments, the front cover where one says that it is that.
pub(super) fn picture_in(bytes: &[u8]) -> Option<Vec<u8>> {
    let decoded = |value: &[u8]| {
        let end = value.iter().rposition(|byte| *byte != b'=').map_or(0, |at| at + 1);
        STANDARD_NO_PAD.decode(&value[..end]).ok()
    };
    let mut first = None;
    for (name, value) in each(bytes) {
        let found = match name.as_str() {
            "METADATA_BLOCK_PICTURE" => {
                decoded(value).and_then(|block| Some((block.starts_with(&[0, 0, 0, 3]), picture(&block)?)))
            }
            // of old: the picture alone
            "COVERART" => decoded(value).map(|picture| (false, picture)),
            _ => None,
        };
        match found {
            Some((true, picture)) => return Some(picture),
            Some((false, picture)) if first.is_none() => first = Some(picture),
            _ => {}
        }
    }
    first
}

/// The picture of a block of FLAC: what it shows, its kind, words about it, its sides and colors, and its bytes.
pub(super) fn picture(bytes: &[u8]) -> Option<Vec<u8>> {
    let (_kind, rest) = sized(bytes.get(4..)?, u32::from_be_bytes)?;
    let (_words, rest) = sized(rest, u32::from_be_bytes)?;
    let (picture, _) = sized(rest.get(16..)?, u32::from_be_bytes)?;
    Some(picture.to_vec())
}

pub(super) fn flac_info(details: &mut Details, bytes: &[u8]) {
    let Some(bytes) = bytes.get(10..18).and_then(|bytes| <[u8; 8]>::try_from(bytes).ok()) else {
        return;
    };
    let all = u64::from_be_bytes(bytes);
    let (rate, count) = (all >> 44, all & 0xf_ffff_ffff);
    if rate > 0 {
        details.lasts(millis(count, rate));
    }
}

/// How long an Ogg lasts, by its first packet and the place of its last page.
pub(super) fn ogg_lasts(details: &mut Details, head: &[u8], last: u64) {
    if head.starts_with(b"OpusHead") {
        // what is before the sound is counted too
        let before = head
            .get(10..12)
            .map_or(0, |bytes| u16::from_le_bytes([bytes[0], bytes[1]]));
        details.lasts(millis(last.saturating_sub(before.into()), 48_000));
    } else if let Some(rate) = head.get(12..16).and_then(|bytes| <[u8; 4]>::try_from(bytes).ok()) {
        details.lasts(millis(last, u32::from_le_bytes(rate).into()));
    }
}
