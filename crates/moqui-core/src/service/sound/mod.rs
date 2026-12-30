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

//! What a sound file says of itself, with no media helper: `org.moqui.media.MediaServices` `read#SoundInfo` (its contract is
//! in MediaServices.xml), and the cover in it, of which the store of derived pictures makes its own ([`cover`]).
//!
//! - [`parts`] finds the blocks of metadata by the file's own table of parts, a window at a time, and reads none of them:
//!   those of an MP3, an MP4 (M4A, M4B), FLAC, Ogg with Vorbis or Opus, WAV and AIFF.
//! - [`away`] has a process of its own read them: [`id3`], [`mp4`], [`vorbis`] and [`plain`] say what is in one, and
//!   [`details`] puts it together.
//! - **Access, refusals and faults** are as [`super::photo`] has them.

mod away;
mod details;
mod id3;
mod mp4;
mod parts;
mod plain;
mod vorbis;

use std::collections::BTreeMap;
use std::time::Duration;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::{Value, ValueMap};

use super::photo::{location, open, values, Out, Parameters};
use crate::entity::EntityFacade;
use crate::resource::source::ByteSource;
use details::Details;
use parts::Until;

pub(crate) use away::{work_apart, APART};

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, read_sound_info)
}

/// Why a sound file is not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::service) enum Fault {
    /// No sound of a kind that is read.
    Unsupported,
    BadInput,
    /// The server could not: why, for the log.
    Failed(String),
}

impl Fault {
    fn code(&self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported",
            Self::BadInput => "badInput",
            Self::Failed(_) => "failed",
        }
    }

    fn of_code(code: &str) -> Self {
        [Self::Unsupported, Self::BadInput]
            .into_iter()
            .find(|fault| fault.code() == code)
            .unwrap_or_else(|| Self::Failed("the sound file's reader gave no reason".to_string()))
    }

    fn message(&self) -> &'static str {
        match self {
            Self::Unsupported => "The file is not a sound file of a kind that is read here",
            Self::BadInput => "The sound file is damaged and cannot be read",
            Self::Failed(_) => "The sound file could not be read",
        }
    }
}

impl From<LibError> for Fault {
    fn from(err: LibError) -> Self {
        Self::Failed(err.message().to_string())
    }
}

/// The time for all that is asked of one file.
const MOST_TIME: Duration = Duration::from_secs(30);

/// What `content` says of itself, with what kind of file it is.
fn details_of(content: &dyn ByteSource) -> Result<(&'static str, Details), Fault> {
    let until = Until::after(MOST_TIME);
    let parts = parts::of(content, until)?;
    let said = away::details(&parts, until)?;
    let mut details = said.details;
    details.has_cover |= parts.cover.is_some();
    // the names of an MP4's chapters are samples of a track of text, whose places its tables say
    if !said.titles.is_empty() {
        details.chapters = away::titles(content, &said.titles, until)?;
    }
    details.settle();
    Ok((parts.content_type, details))
}

/// The picture in a sound file, the front cover where it says which that is: a jpeg, a png or what else it has there, not
/// looked at.
#[cfg(any(test, feature = "image"))]
pub(in crate::service) fn cover(content: &dyn ByteSource) -> Result<Option<Vec<u8>>, Fault> {
    let until = Until::after(MOST_TIME);
    match parts::cover_of(content, until)? {
        Some(block) => away::cover(&block, until),
        None => Ok(None),
    }
}

/// `read#SoundInfo`: what a sound file's metadata says of it.
fn read_sound_info(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let content = match location(parameters).and_then(|location| open(&location)) {
        Ok(content) => content,
        Err(refused) => return refused,
    };
    match details_of(&*content) {
        Ok((content_type, details)) => Ok(answer(content_type, details)),
        Err(fault) => {
            if let Fault::Failed(why) = &fault {
                tracing::warn!("A sound file was not read: {why}");
            }
            Ok(values([
                ("reasonCode", Some(Value::string(fault.code()))),
                ("message", Some(Value::string(fault.message()))),
            ]))
        }
    }
}

fn answer(content_type: &str, details: Details) -> BTreeMap<String, Value> {
    let millis = |millis: u64| Value::I64(i64::try_from(millis).unwrap_or(i64::MAX));
    let map = |entries: Vec<(&str, Value)>| {
        let mut map = ValueMap::default();
        for (name, value) in entries {
            map.insert(name.to_string(), value);
        }
        Value::Map(map)
    };
    let tags = details
        .tags
        .iter()
        .map(|(name, value)| (name.as_str(), Value::string(value)));
    let chapters = details.chapters.iter().map(|chapter| {
        map(vec![
            ("startMs", millis(chapter.start_ms)),
            ("endMs", chapter.end_ms.map_or(Value::Null, millis)),
            ("title", Value::string(&chapter.title)),
        ])
    });
    values([
        ("contentType", Some(Value::string(content_type))),
        ("durationMs", details.duration_ms.map(millis)),
        ("tags", Some(map(tags.collect()))),
        ("chapters", Some(Value::List(chapters.collect()))),
        ("coverArt", Some(Value::Bool(details.has_cover))),
    ])
}

#[cfg(test)]
mod tests;
