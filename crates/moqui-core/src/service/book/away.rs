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

//! What reads a book's members, in a process of its own ([`crate::apart`]): it is given the members that a question is about and
//! nothing else of the book, and gives what they say or their clean text.

use std::collections::HashMap;
use std::io;
use std::time::Duration;

use moqui_helper::process::apart::{Frames, Over};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use super::bounds::Size;
use super::contents::{self, Lists};
use super::looks::Looks;
use super::refs::{Kind, Refs};
use super::search::{self, Hit, Room};
use super::sheets::Sheet;
use super::{opf, pages, Fault};
use crate::apart::{self, Failed};

/// The work's name.
pub(crate) const APART: &str = "book";

/// A question about some members of a book, whose bytes go with it in the order they are named here.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Ask {
    /// The container, and the lists of locked files and of one maker's options where they are there: [`opf::Container`].
    Container { encryption: bool, options: bool },
    /// The package file: [`opf::Package`].
    Package { most_items: usize },
    /// The page of lists, the ncx and the first page, those that are there: [`Contents`].
    Contents { nav: bool, ncx: bool, page: Option<Kind> },
    /// A page or a style sheet to be cleaned, and the members it may name: [`Cleaned`], and its text.
    Clean {
        path: String,
        kind: Kind,
        members: HashMap<String, Kind>,
        /// Those of the book's style sheets.
        looks: Looks,
        fixed: bool,
    },
    /// Style sheets, by their paths, for what each takes in of the others: a [`Sheet`] for each.
    Sheets {
        paths: Vec<String>,
        members: HashMap<String, Kind>,
        fixed: bool,
    },
    /// Pages to look for words in, and how much may be found: [`Finds`].
    Find {
        query: String,
        pages: Vec<Kind>,
        room: Room,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Contents {
    pub(super) lists: Lists,
    /// Whether the contents and the pages of print are those of the ncx, not of the page of lists.
    pub(super) contents_of_ncx: bool,
    pub(super) pages_of_ncx: bool,
    /// The size that the first page says.
    pub(super) size: Option<(u32, u32)>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Cleaned {
    pub(super) size: Option<(u32, u32)>,
    /// The paths of the style sheets that it takes in.
    pub(super) sheets: Vec<String>,
    /// What a page comes to without them.
    pub(super) load: Size,
}

/// What was found in the pages of an [`Ask::Find`].
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Finds {
    /// The finds of each page, up to the last that was looked in.
    pub(super) pages: Vec<Vec<Hit>>,
    /// Whether the last page has another, for which there was no room.
    pub(super) is_full: bool,
}

/// What an [`Ask`] is answered: what is said, and the text that it is of.
type Answer = (Json, Option<String>);

/// Answer in this process.
fn work(ask: Ask, members: &[&[u8]]) -> Result<Answer, Fault> {
    let mut members = members.iter().copied();
    let mut next = |is_there: bool| -> Result<Option<&[u8]>, Fault> {
        if is_there {
            members.next().map(Some).ok_or(Fault::Damaged)
        } else {
            Ok(None)
        }
    };
    let said = |answer: serde_json::Result<Json>| answer.map_err(|err| Fault::Failed(err.to_string()));
    let answer = match ask {
        Ask::Container { encryption, options } => {
            let container = next(true)?.map(pages::text_of).unwrap_or_default();
            let encryption = next(encryption)?.map(pages::text_of);
            let options = next(options)?.map(pages::text_of);
            let found = opf::container(&container, encryption.as_deref(), options.as_deref())?;
            said(serde_json::to_value(found))?
        }
        Ask::Package { most_items } => {
            let text = next(true)?.map(pages::text_of).unwrap_or_default();
            said(serde_json::to_value(opf::package(&text, most_items)?))?
        }
        Ask::Contents { nav, ncx, page } => {
            // a book is read without the lists that cannot be
            let nav = next(nav)?.and_then(|nav| contents::of_nav(&pages::text_of(nav)).ok());
            let ncx = next(ncx)?.and_then(|ncx| contents::of_ncx(&pages::text_of(ncx)).ok());
            let nav = nav.unwrap_or_default();
            let ncx = ncx.unwrap_or_default();
            let (contents_of_ncx, pages_of_ncx) = (nav.contents.is_empty(), nav.pages.is_empty());
            let none = Refs::new("", HashMap::new());
            let size = match (next(page.is_some())?, page) {
                (Some(bytes), Some(kind)) => pages::cleaned(bytes, kind, &none)
                    .ok()
                    .and_then(|tree| pages::size(&tree)),
                _ => None,
            };
            let lists = Lists {
                contents: if contents_of_ncx { ncx.contents } else { nav.contents },
                pages: if pages_of_ncx { ncx.pages } else { nav.pages },
                landmarks: nav.landmarks,
            };
            said(serde_json::to_value(Contents {
                lists,
                contents_of_ncx,
                pages_of_ncx,
                size,
            }))?
        }
        Ask::Clean {
            path,
            kind,
            members,
            looks,
            fixed,
        } => {
            let bytes = next(true)?.unwrap_or_default();
            let refs = Refs::new(&path, members).fixed(fixed);
            let (size, text, load) = if kind == Kind::Style {
                (None, pages::style(bytes, &refs).0, Size::default())
            } else {
                let (tree, load) = pages::settled(bytes, kind, &refs, looks)?;
                (pages::size(&tree), tree.write(), load)
            };
            let sheets = refs.sheets();
            return Ok((said(serde_json::to_value(Cleaned { size, sheets, load }))?, Some(text)));
        }
        Ask::Sheets { paths, members, fixed } => {
            let mut sheets = Vec::new();
            for path in paths {
                let refs = Refs::new(&path, members.clone()).fixed(fixed);
                let (css, styles) = pages::style(next(true)?.unwrap_or_default(), &refs);
                sheets.push(Sheet {
                    bytes: css.len() as u64,
                    rules: styles.rules,
                    tables: styles.tables,
                    looks: styles.looks,
                    imports: refs.sheets(),
                });
            }
            said(serde_json::to_value(sheets))?
        }
        Ask::Find { query, pages, mut room } => {
            let none = Refs::new("", HashMap::new());
            let query = search::folded(&query);
            let mut found = Finds::default();
            for kind in pages {
                // a page that cannot be read has no words
                let tree = next(true)?.and_then(|bytes| pages::cleaned(bytes, kind, &none).ok());
                let hits = tree.map(|tree| search::find(&tree, &query, &mut room));
                found.pages.push(hits.unwrap_or_default());
                found.is_full = room.is_full;
                if found.is_full {
                    break;
                }
                // those given before are of the first page
                room.skip = 0;
            }
            said(serde_json::to_value(found))?
        }
    };
    Ok((answer, None))
}

/// Have the members read, apart where there is a process for it, within `time`.
///
/// # Errors
///
/// The reader's refusal of them, or why there is no answer.
pub(super) fn ask<T: DeserializeOwned>(
    ask: Ask,
    members: &[Vec<u8>],
    time: Duration,
) -> Result<(T, Option<String>), Fault> {
    let (said, text) = if apart::on() {
        let sizes: Vec<usize> = members.iter().map(Vec::len).collect();
        let args = json!({ "ask": ask, "sizes": sizes });
        let mut reading = apart::read(APART, &args, &members.concat(), time, None).map_err(failed)?;
        let said = match reading.answer_while(&|| false).map_err(failed)? {
            Ok(said) => said,
            Err(code) => return Err(Fault::of_code(&code)),
        };
        let text = if said["text"] == true {
            let text = reading.bytes().map_err(failed)?;
            Some(String::from_utf8(text).map_err(|_| failed(Failed::Garbled))?)
        } else {
            None
        };
        (said["said"].clone(), text)
    } else {
        let members: Vec<&[u8]> = members.iter().map(Vec::as_slice).collect();
        work(ask, &members)?
    };
    let said = serde_json::from_value(said).map_err(|_| failed(Failed::Garbled))?;
    Ok((said, text))
}

fn failed(failed: Failed) -> Fault {
    match failed {
        Failed::Over(Over::TooMuch) => Fault::TooMuch,
        Failed::Over(Over::Ended) => Fault::Damaged,
        failed => Fault::Failed(failed.to_string()),
    }
}

/// The other side: read the members in this process.
pub(crate) fn work_apart(args: &Json, file: &[u8], out: &mut Frames<'_>) -> io::Result<()> {
    let sizes: Vec<usize> = serde_json::from_value(args["sizes"].clone()).unwrap_or_default();
    let mut rest = file;
    let mut members = Vec::new();
    for size in sizes {
        let Some((member, after)) = rest.split_at_checked(size) else {
            return apart::refuse(out, Fault::Damaged.code());
        };
        members.push(member);
        rest = after;
    }
    let Ok(ask) = serde_json::from_value(args["ask"].clone()) else {
        return apart::refuse(out, "failed");
    };
    match work(ask, &members) {
        Ok((said, text)) => {
            apart::answer(out, &json!({ "said": said, "text": text.is_some() }))?;
            match text {
                Some(text) => out.send(text.as_bytes()),
                None => Ok(()),
            }
        }
        Err(fault) => apart::refuse(out, fault.code()),
    }
}
