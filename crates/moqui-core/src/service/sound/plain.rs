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

//! The chunks of a WAV and of an AIFF that say something, and the values of an APE tag.

use super::details::{millis, Details};
use super::id3::eight_bits;

pub(super) fn riff(details: &mut Details, id: &str, bytes: &[u8], size: u64) {
    let long = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    if id == "fmt " {
        // so many bytes a second
        if let Some(per_second) = long(8).filter(|per_second| *per_second > 0) {
            details.lasts(millis(size, per_second.into()));
        }
        return;
    }
    let Some(mut rest) = bytes.strip_prefix(b"INFO") else {
        return;
    };
    while let Some((head, after)) = rest.split_first_chunk::<8>() {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let text = after.get(..size).unwrap_or(after);
        let name = match &head[..4] {
            b"INAM" => Some("title"),
            b"IART" => Some("artist"),
            b"IPRD" => Some("album"),
            b"ICRD" => Some("date"),
            b"IGNR" => Some("genre"),
            b"ITRK" | b"IPRT" => Some("track"),
            _ => None,
        };
        if let Some(name) = name {
            details.say(
                name,
                [eight_bits(text.split(|byte| *byte == 0).next().unwrap_or_default())],
            );
        }
        let Some(next) = size.checked_add(size % 2).and_then(|size| after.get(size..)) else {
            break;
        };
        rest = next;
    }
}

pub(super) fn aiff(details: &mut Details, id: &str, bytes: &[u8]) {
    match id {
        "NAME" => details.say("title", [eight_bits(bytes)]),
        "AUTH" => details.say("artist", [eight_bits(bytes)]),
        _ => {
            // how many values each channel has, and how many a second, a number of 80 bits
            let (Some(count), Some(rate)) = (bytes.get(2..6), bytes.get(8..18)) else {
                return;
            };
            let power = i32::from(u16::from_be_bytes([rate[0], rate[1]]) & 0x7fff) - 16383;
            let digits = rate[2..].iter().fold(0_u64, |sum, byte| (sum << 8) | u64::from(*byte));
            if (0..=30).contains(&power) {
                let rate = digits >> (63 - power);
                let count = count.iter().fold(0_u64, |sum, byte| (sum << 8) | u64::from(*byte));
                details.lasts(millis(count, rate));
            }
        }
    }
}

/// A value of an APE tag, in UTF-8 with a zero between several.
pub(super) fn ape(details: &mut Details, id: &str, bytes: &[u8]) {
    let name = match id.to_ascii_uppercase().as_str() {
        "TITLE" => "title",
        "ARTIST" => "artist",
        "ALBUM" => "album",
        "ALBUM ARTIST" | "ALBUMARTIST" => "album_artist",
        "COMPOSER" => "composer",
        "GENRE" => "genre",
        "YEAR" => "date",
        "TRACK" => "track",
        "DISC" => "disc",
        "COMPILATION" => "compilation",
        _ => return,
    };
    details.say(name, bytes.split(|byte| *byte == 0).map(eight_bits));
}
