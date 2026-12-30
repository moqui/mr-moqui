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

//! What the blocks of a sound file say, put together: of each tag the first place that has it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::parts::{Role, MOST_CHAPTERS};
use super::{id3, mp4, plain, vorbis};

/// The most characters of a tag or of a chapter's name.
const MOST_TEXT: usize = 1000;
/// The longest that a sound is taken to be: a file whose header says more is not believed.
const MOST_MILLIS: u64 = 1000 * 3600 * 1000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Chapter {
    pub(super) start_ms: u64,
    pub(super) end_ms: Option<u64>,
    pub(super) title: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Details {
    pub(super) duration_ms: Option<u64>,
    /// By the names that the media helper gives them too: title, artist, album, album_artist, composer, genre, date, track,
    /// disc, compilation. Several values have "; " between them.
    pub(super) tags: BTreeMap<String, String>,
    pub(super) chapters: Vec<Chapter>,
    pub(super) has_cover: bool,
}

/// Where the name of a chapter is in the file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct TitleAt {
    pub(super) at: u64,
    pub(super) size: usize,
    pub(super) start_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Said {
    pub(super) details: Details,
    /// Chapters whose names are still to be read.
    pub(super) titles: Vec<TitleAt>,
}

/// A text with no control character in it, of [`MOST_TEXT`] characters at most, or none.
pub(super) fn clean(text: &str) -> Option<String> {
    let kept: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && *c != '\u{feff}')
        .collect();
    let kept: String = kept.trim().chars().take(MOST_TEXT).collect();
    let kept = kept.trim_end();
    (!kept.is_empty()).then(|| kept.to_string())
}

impl Details {
    /// The values of a tag, unless it was said before.
    pub(super) fn say<S: AsRef<str>>(&mut self, name: &str, values: impl IntoIterator<Item = S>) {
        if self.tags.contains_key(name) {
            return;
        }
        let mut kept: Vec<String> = Vec::new();
        for value in values.into_iter().take(50).filter_map(|value| clean(value.as_ref())) {
            if !kept.contains(&value) {
                kept.push(value);
            }
        }
        if !kept.is_empty() {
            let all: String = kept.join("; ").chars().take(MOST_TEXT).collect();
            self.tags.insert(name.to_string(), all);
        }
    }

    pub(super) fn lasts(&mut self, millis: u64) {
        if self.duration_ms.is_none() && (1..=MOST_MILLIS).contains(&millis) {
            self.duration_ms = Some(millis);
        }
    }

    /// The chapters in their order, each to the one after it, with those left out that begin after the end of the sound.
    pub(super) fn settle(&mut self) {
        self.chapters.sort_by_key(|chapter| chapter.start_ms);
        self.chapters.truncate(MOST_CHAPTERS);
        let last = self.duration_ms;
        self.chapters
            .retain(|chapter| last.is_none_or(|last| chapter.start_ms < last));
        let starts: Vec<u64> = self.chapters.iter().map(|chapter| chapter.start_ms).collect();
        for (index, chapter) in self.chapters.iter_mut().enumerate() {
            let next = starts.get(index + 1).copied().or(last);
            let end = chapter.end_ms.filter(|end| *end > chapter.start_ms).or(next);
            // none goes into the next one
            chapter.end_ms = end.map(|end| next.map_or(end, |next| end.min(next)));
            chapter.title = clean(&chapter.title).unwrap_or_default();
        }
    }
}

/// How many milliseconds `size` lasts, of which there are `per_second` in a second.
pub(super) fn millis(size: u64, per_second: u64) -> u64 {
    let millis = u128::from(size) * 1000 / u128::from(per_second.max(1));
    u64::try_from(millis).unwrap_or(u64::MAX)
}

/// What the blocks say, of a file whose sound itself has `size` bytes.
pub(super) fn read(blocks: &[(Role, &[u8])], size: u64) -> Said {
    let mut said = Said::default();
    let mut tables = mp4::Tables::default();
    for (role, bytes) in blocks {
        let details = &mut said.details;
        match role {
            Role::Id3Frame { id, version, flags } => id3::frame(details, id, *version, *flags, bytes),
            Role::Id3Tag { version, extended } => id3::tag(details, *version, *extended, bytes),
            Role::Id3Old => id3::old(details, bytes),
            Role::Ape { id } => plain::ape(details, id, bytes),
            Role::Mpeg => id3::mpeg(details, bytes, size),
            Role::Vorbis => vorbis::comments(details, bytes),
            Role::FlacInfo => vorbis::flac_info(details, bytes),
            Role::OggHead { last } => vorbis::ogg_lasts(details, bytes, *last),
            Role::Riff { id } => plain::riff(details, id, bytes, size),
            Role::Aiff { id } => plain::aiff(details, id, bytes),
            Role::Mp4 { id } => tables.take(details, id, bytes),
            // of these the picture alone is asked for
            Role::FlacPicture => {}
        }
    }
    if said.details.chapters.is_empty() {
        said.titles = tables.titles();
    }
    said
}

/// The picture in a block.
pub(super) fn picture(role: &Role, bytes: &[u8]) -> Option<Vec<u8>> {
    match role {
        Role::Id3Frame { id, version, flags } => id3::picture(id, *version, *flags, bytes),
        Role::Id3Tag { version, extended } => id3::picture_in(*version, *extended, bytes),
        Role::Vorbis => vorbis::picture_in(bytes),
        Role::FlacPicture => vorbis::picture(bytes),
        Role::Mp4 { .. } => mp4::item_data(bytes).next().map(<[u8]>::to_vec),
        _ => None,
    }
    .filter(|picture| !picture.is_empty())
}
