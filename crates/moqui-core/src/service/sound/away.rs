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

//! A sound file's blocks of metadata read in a process of their own ([`crate::apart`]): it is given the blocks and gives what
//! they say.

use std::io;

use moqui_helper::process::apart::Frames;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use super::details::{self, Chapter, Said, TitleAt};
use super::parts::{Role, Until, MOST_CHAPTERS, MOST_TITLE};
use super::{mp4, Fault};
use crate::apart;
use crate::resource::source::ByteSource;

/// The work's name.
pub(crate) const APART: &str = "sound";

/// A question about some blocks, whose bytes go with it one after another.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Ask {
    /// What they say: [`Said`].
    Details { roles: Vec<(Role, usize)>, size: u64 },
    /// Texts of a track of chapters, each of so many bytes: a list of texts.
    Titles { sizes: Vec<usize> },
    /// The picture in one: whether there is one, and its bytes.
    Cover { role: Role },
}

type Answer = (Json, Option<Vec<u8>>);

/// Answer in this process.
fn work(ask: Ask, mut file: &[u8]) -> Result<Answer, Fault> {
    let mut next = |size: usize| {
        let (taken, rest) = file.split_at_checked(size).ok_or(Fault::BadInput)?;
        file = rest;
        Ok::<_, Fault>(taken)
    };
    Ok(match ask {
        Ask::Details { roles, size } => {
            let blocks = roles
                .into_iter()
                .map(|(role, size)| Ok((role, next(size)?)))
                .collect::<Result<Vec<_>, Fault>>()?;
            (json!(details::read(&blocks, size)), None)
        }
        Ask::Titles { sizes } => {
            let texts = sizes
                .into_iter()
                .map(|size| Ok(mp4::sample_text(next(size)?)))
                .collect::<Result<Vec<String>, Fault>>()?;
            (json!(texts), None)
        }
        Ask::Cover { role } => {
            let picture = details::picture(&role, file);
            (json!(picture.is_some()), picture)
        }
    })
}

/// `ask` of `bytes`, by another process where there is one.
fn asked(ask: Ask, bytes: &[u8], until: Until) -> Result<Answer, Fault> {
    if !apart::on() {
        return work(ask, bytes);
    }
    let failed = |failed: apart::Failed| Fault::Failed(failed.to_string());
    let has_bytes = matches!(ask, Ask::Cover { .. });
    let mut reading = apart::read(APART, &json!(ask), bytes, until.left()?, None).map_err(failed)?;
    match reading.answer_while(&|| false).map_err(failed)? {
        Ok(answer) if has_bytes && answer == json!(true) => Ok((answer, Some(reading.bytes().map_err(failed)?))),
        Ok(answer) => Ok((answer, None)),
        Err(code) => Err(Fault::of_code(&code)),
    }
}

fn read<T: serde::de::DeserializeOwned>(answer: Json) -> Result<T, Fault> {
    serde_json::from_value(answer).map_err(|_| Fault::Failed(apart::Failed::Garbled.to_string()))
}

pub(super) fn details(parts: &super::parts::Parts, until: Until) -> Result<Said, Fault> {
    let roles = parts.blocks.iter().map(|block| (block.role.clone(), block.bytes.len()));
    let bytes: Vec<u8> = parts.blocks.iter().flat_map(|block| &block.bytes).copied().collect();
    let ask = Ask::Details {
        roles: roles.collect(),
        size: parts.sound_size,
    };
    read(asked(ask, &bytes, until)?.0)
}

/// The chapters whose names are at these places in the file.
pub(super) fn titles(content: &dyn ByteSource, places: &[TitleAt], until: Until) -> Result<Vec<Chapter>, Fault> {
    let mut bytes = Vec::new();
    let mut sizes = Vec::new();
    for place in places.iter().take(MOST_CHAPTERS) {
        until.left()?;
        let text = content.read_at(place.at, place.size.min(MOST_TITLE))?;
        sizes.push(text.len());
        bytes.extend(text);
    }
    let texts: Vec<String> = read(asked(Ask::Titles { sizes }, &bytes, until)?.0)?;
    let named = places.iter().zip(texts).map(|(place, title)| Chapter {
        start_ms: place.start_ms,
        end_ms: None,
        title,
    });
    Ok(named.collect())
}

#[cfg(any(test, feature = "image"))]
pub(super) fn cover(block: &super::parts::Block, until: Until) -> Result<Option<Vec<u8>>, Fault> {
    let ask = Ask::Cover {
        role: block.role.clone(),
    };
    Ok(asked(ask, &block.bytes, until)?.1)
}

/// The other side: read the blocks in this process.
pub(crate) fn work_apart(args: &Json, file: &[u8], out: &mut Frames<'_>) -> io::Result<()> {
    let ask = serde_json::from_value(args.clone()).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    match work(ask, file) {
        Ok((answer, picture)) => {
            apart::answer(out, &answer)?;
            picture.map_or(Ok(()), |picture| out.send(&picture))
        }
        Err(fault) => apart::refuse(out, fault.code()),
    }
}
