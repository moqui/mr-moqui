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

//! The boxes of an MP4 that say something of its sound: the items that iTunes made usual, the list of chapters that Nero did
//! (`chpl`), and the track of text that QuickTime has them in, by its tables.

use encoding_rs::{UTF_16BE, UTF_16LE};

use super::details::{millis, Chapter, Details, TitleAt};
use super::id3::{eight_bits, genre};
use super::parts::{MOST_CHAPTERS, MOST_TITLE};

fn long(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn wide(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(bytes.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// The values of an item: what is in each of its boxes of data.
pub(super) fn item_data(mut bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || {
        let size = usize::try_from(long(bytes, 0)?).ok()?;
        (bytes.get(4..8)? == b"data").then_some(())?;
        // its kind and its language come first
        let value = bytes.get(16..size)?;
        bytes = &bytes[size..];
        Some(value)
    })
}

/// Of the header of a movie or of a track's sound: how many units there are in a second, and how many it lasts.
fn clock(bytes: &[u8]) -> Option<(u64, u64)> {
    match bytes.first()? {
        1 => Some((long(bytes, 20)?.into(), wide(bytes, 24)?)),
        _ => Some((long(bytes, 12)?.into(), long(bytes, 16)?.into())),
    }
}

/// A sample of a track of chapters: the size of its text, and the text.
pub(super) fn sample_text(bytes: &[u8]) -> String {
    let Some((size, rest)) = bytes.split_first_chunk::<2>() else {
        return String::new();
    };
    let text = rest.get(..u16::from_be_bytes(*size).into()).unwrap_or(rest);
    match text {
        [0xfe, 0xff, text @ ..] => UTF_16BE.decode_without_bom_handling(text).0.into_owned(),
        [0xff, 0xfe, text @ ..] => UTF_16LE.decode_without_bom_handling(text).0.into_owned(),
        text => eight_bits(text),
    }
}

/// The tables of one track of text.
#[derive(Clone, Debug, Default)]
struct Track {
    id: u32,
    per_second: u64,
    durations: Vec<u8>,
    sizes: Vec<u8>,
    of_chunks: Vec<u8>,
    chunks: Vec<u8>,
    is_wide: bool,
}

/// What the tracks of a movie say of chapters.
#[derive(Clone, Debug, Default)]
pub(super) struct Tables {
    tracks: Vec<Track>,
    /// The tracks that others name as those of their chapters.
    named: Vec<u32>,
}

impl Tables {
    /// Take the box `id`, of which some are about the sound itself.
    pub(super) fn take(&mut self, details: &mut Details, id: &str, bytes: &[u8]) {
        if id == "tkhd" {
            let at = if bytes.first() == Some(&1) { 20 } else { 12 };
            self.tracks.push(Track {
                id: long(bytes, at).unwrap_or(0),
                ..Track::default()
            });
            return;
        }
        let track = self.tracks.last_mut();
        match (id, track) {
            ("mvhd", _) => {
                if let Some((per_second, count)) = clock(bytes) {
                    details.lasts(millis(count, per_second));
                }
            }
            ("chap", _) => self.named.extend((0..8).filter_map(|index| long(bytes, index * 4))),
            ("chpl", _) => details.chapters = list(bytes),
            ("mdhd", Some(track)) => track.per_second = clock(bytes).map_or(0, |(per_second, _)| per_second),
            ("stts", Some(track)) => track.durations = bytes.to_vec(),
            ("stsz", Some(track)) => track.sizes = bytes.to_vec(),
            ("stsc", Some(track)) => track.of_chunks = bytes.to_vec(),
            ("stco" | "co64", Some(track)) => {
                track.chunks = bytes.to_vec();
                track.is_wide = id == "co64";
            }
            _ => item(details, id, bytes),
        }
    }

    /// Where the names of the chapters are.
    pub(super) fn titles(&self) -> Vec<TitleAt> {
        let track = self.tracks.iter().find(|track| self.named.contains(&track.id));
        track.map(Track::titles).unwrap_or_default()
    }
}

/// Chapters as Nero lists them: a time in ten millionths of a second, and a name after its size.
fn list(bytes: &[u8]) -> Vec<Chapter> {
    let start = if bytes.first() == Some(&1) { 8 } else { 4 };
    let Some((count, mut rest)) = bytes.get(start..).and_then(<[u8]>::split_first) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for _ in 0..*count {
        let (Some(time), Some(size)) = (wide(rest, 0), rest.get(8)) else {
            break;
        };
        let Some((title, after)) = rest.get(9..).and_then(|rest| rest.split_at_checked(usize::from(*size))) else {
            break;
        };
        found.push(Chapter {
            start_ms: time / 10_000,
            end_ms: None,
            title: eight_bits(title),
        });
        rest = after;
    }
    // one count of a byte cannot say of more: then the track of text has them all
    if *count == u8::MAX {
        return Vec::new();
    }
    found
}

impl Track {
    /// The samples of the track, one after another, each with its place and its time.
    fn titles(&self) -> Vec<TitleAt> {
        let count = usize::try_from(long(&self.sizes, 8).unwrap_or(0))
            .unwrap_or(0)
            .min(MOST_CHAPTERS);
        let same = long(&self.sizes, 4).unwrap_or(0);
        let size_of = |sample: usize| {
            if same > 0 {
                Some(same)
            } else {
                long(&self.sizes, 12 + sample * 4)
            }
        };
        let chunk_at = |chunk: usize| {
            if self.is_wide {
                wide(&self.chunks, 8 + chunk * 8)
            } else {
                long(&self.chunks, 8 + chunk * 4).map(u64::from)
            }
        };
        let mut starts = self.starts();
        let mut found = Vec::new();
        // each entry says how many samples the chunks have from one on, to the next entry's
        let entry = |index: usize, part: usize| long(&self.of_chunks, 8 + index * 12 + part * 4);
        let (mut chunk, mut index) = (0, 0);
        while found.len() < count && chunk < MOST_CHAPTERS {
            while entry(index + 1, 0).is_some_and(|first| first as usize == chunk + 1) {
                index += 1;
            }
            let (Some(mut at), Some(samples)) = (chunk_at(chunk), entry(index, 1)) else {
                break;
            };
            for _ in 0..samples {
                let (Some(size), Some(start_ms)) = (size_of(found.len()), starts.next()) else {
                    return found;
                };
                found.push(TitleAt {
                    at,
                    size: usize::try_from(size).unwrap_or(MOST_TITLE).min(MOST_TITLE),
                    start_ms,
                });
                if found.len() == count {
                    break;
                }
                at = at.saturating_add(size.into());
            }
            chunk += 1;
        }
        found
    }

    /// The times at which the samples begin.
    fn starts(&self) -> impl Iterator<Item = u64> + '_ {
        let runs = (0..).map_while(|index| {
            Some((
                long(&self.durations, 8 + index * 8)?,
                long(&self.durations, 12 + index * 8)?,
            ))
        });
        let lengths = runs.flat_map(|(count, length)| std::iter::repeat_n(length, count as usize));
        let per_second = self.per_second;
        lengths.scan(0_u64, move |at, length| {
            let start = millis(*at, per_second);
            *at = at.saturating_add(length.into());
            Some(start)
        })
    }
}

fn item(details: &mut Details, id: &str, bytes: &[u8]) {
    let Some(value) = item_data(bytes).next() else {
        return;
    };
    let name = match id {
        "\u{a9}nam" => "title",
        "\u{a9}ART" => "artist",
        "aART" => "album_artist",
        "\u{a9}alb" => "album",
        "\u{a9}wrt" => "composer",
        "\u{a9}gen" => "genre",
        "\u{a9}day" => "date",
        "trkn" | "disk" => {
            let short = |at: usize| Some(u16::from_be_bytes([*value.get(at)?, *value.get(at + 1)?])).filter(|n| *n > 0);
            let of = short(4).map(|all| format!("/{all}")).unwrap_or_default();
            let place = short(2).map(|number| format!("{number}{of}"));
            details.say(if id == "trkn" { "track" } else { "disc" }, place);
            return;
        }
        "gnre" => {
            let number = value.first_chunk::<2>().map_or(0, |number| u16::from_be_bytes(*number));
            details.say("genre", usize::from(number).checked_sub(1).and_then(genre));
            return;
        }
        "cpil" => {
            if value.first() == Some(&1) {
                details.say("compilation", ["1"]);
            }
            return;
        }
        _ => return,
    };
    details.say(name, item_data(bytes).map(eight_bits));
}
