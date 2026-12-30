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

//! An e-book (EPUB) read for a reader: `org.moqui.media.MediaServices` `read#BookPackage`, `get#BookMember` and `search#Book`
//! (their contract is in MediaServices.xml; docs/interfaces/Books.md).
//!
//! - [`archive`] reads the book's zip by range, a member at a time, and [`package`] what it says of itself, which is kept in the
//!   store of derived pictures ([`super::derived::store`]), as reading it takes some processes.
//! - [`away`] has a process of its own read each member: [`opf`] and [`contents`] the lists of the package, [`pages`] a page by
//!   [`tree`], [`clean`] and [`css`], and [`search`] the words of one.
//! - [`refs`] is the form in which one member names another, [`sheets`] how much the style sheets may take in
//!   of each other, and [`bounds`] how much a page may come to once it is shown.
//! - **Access** is as the other services of MediaServices have it ([`super::photo::location`]), at every call.
//! - **Refusals** of the request are errors with a `reasonCode`; a book that cannot be read answers its `reasonCode` and
//!   `message` with no error.

mod archive;
mod away;
mod bounds;
mod clean;
mod contents;
mod css;
mod limits;
mod lists;
mod looks;
mod opf;
mod package;
mod pages;
mod pdf;
mod refs;
mod search;
mod selectors;
mod sheets;
mod tree;

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_lib::json::from_json;
use moqui_lib::object::{to_plain_string, Value};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use self::away::{ask, Ask, Cleaned, Finds};
use self::limits::{place, Limits};
use self::package::Book;
use self::refs::{type_of, Kind};
use self::search::Room;
use super::derived::name::{open, tag_of, Name};
use super::derived::store::{Store, FAILED_FOR};
use super::derived::Why;
use super::photo::{location, refuse, values, Out, Parameters};
use super::util::param_text;
use crate::context::ExecutionContext;
use crate::entity::EntityFacade;
use crate::resource::source::ByteSource;

pub(crate) use away::{work_apart, APART};
#[cfg(feature = "image")]
pub(in crate::service) use pdf::first_page;

/// The end of the name that a book's package is kept by. Raise the number when what is read of one changes.
const KEPT: &str = ".book-6.json";
/// Raise this when what cleaning leaves of a member changes: a browser then asks for it anew.
const CLEANED: u32 = 6;
/// The longest words that are looked for, in characters, and the most finds of an answer.
const MOST_QUERY: usize = 200;
const MOST_FINDS: usize = 200;
/// The most bytes of the finds of an answer.
const MOST_ANSWER: usize = 2 << 20;
/// How much of the pages one process is given to look in.
const PAGES_AT_ONCE: u64 = 4 << 20;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, read_book_package)?;
    rust_service!(map, get_book_member)?;
    rust_service!(map, search_book)?;
    pdf::register(map)
}

/// Why a book or a member of it is not read.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Fault {
    /// No EPUB, or a member of a kind that is not given.
    Unsupported,
    /// The zip has a password.
    Encrypted,
    /// Its pages are locked by a copy protection.
    Protected,
    Damaged,
    TooLarge,
    /// A page that is more than a browser can show ([`bounds`]).
    TooComplicated,
    /// Reading it took more time or memory than there was, which another time may do.
    TooMuch,
    /// The book has no such member.
    NoMember,
    /// It is no longer the book that the caller has open.
    Changed,
    Busy,
    /// What the storage of the file or of the kept packages says.
    Storage(Why),
    /// The server could not: why, for the log.
    Failed(String),
}

impl From<Why> for Fault {
    fn from(why: Why) -> Self {
        // it is in the log, and its words are of pictures
        if why.code == "failed" {
            return Self::Storage(Why::new("failed", "The book could not be read"));
        }
        Self::Storage(why)
    }
}

impl Fault {
    /// Those that are the book's own, and the same at another try.
    const LASTING: [Self; 6] = [
        Self::Unsupported,
        Self::Encrypted,
        Self::Protected,
        Self::Damaged,
        Self::TooLarge,
        Self::TooComplicated,
    ];

    fn code(&self) -> &str {
        match self {
            Self::Unsupported => "unsupported",
            Self::Encrypted => "encrypted",
            Self::Protected => "protected",
            Self::Damaged => "badInput",
            Self::TooLarge | Self::TooMuch => "refused",
            Self::TooComplicated => "tooComplicated",
            Self::NoMember => "noMember",
            Self::Changed => "changed",
            Self::Busy => "busy",
            Self::Storage(why) => &why.code,
            Self::Failed(_) => "failed",
        }
    }

    fn of_code(code: &str) -> Self {
        let mut all = Self::LASTING.into_iter();
        all.find(|fault| fault.code() == code)
            .unwrap_or_else(|| Self::Failed("the book's reader gave no reason".to_string()))
    }

    fn message(&self) -> &str {
        match self {
            Self::Unsupported => "This is not a book or a part of one that can be read here",
            Self::Encrypted => "The book is locked with a password and cannot be read here",
            Self::Protected => "The book has copy protection and cannot be read here",
            Self::Damaged => "The book is damaged and cannot be read",
            Self::TooLarge => "The book, or this part of it, is too large to read here",
            Self::TooComplicated => "This page of the book is too complicated to be shown",
            Self::TooMuch => "Reading this part of the book took too long",
            Self::NoMember => "The book has no such part",
            Self::Changed => "The book has changed since it was opened",
            Self::Busy => "The server is reading other books; try again in a moment",
            Self::Storage(why) => &why.message,
            Self::Failed(_) => "The book could not be read",
        }
    }

    /// The service's answer: a file that is not there is a refusal of the request, and all else no error.
    fn answer(&self) -> Out {
        if let Self::Failed(why) = self {
            tracing::warn!("A book was not read: {why}");
        }
        if self.code() == "notFound" {
            return refuse(self.code(), self.message());
        }
        Ok(values([
            ("reasonCode", Some(Value::string(self.code()))),
            ("message", Some(Value::string(self.message()))),
        ]))
    }
}

/// What is kept of a file.
#[derive(Serialize, Deserialize)]
enum Kept {
    Book(Box<Book>),
    Failed(String),
}

/// A book with the file it is of, open.
struct Opened {
    source: Arc<dyn ByteSource>,
    book: Book,
    /// What names this content of the file, where its storage says when it changes.
    key: Option<String>,
}

/// Open the book at `location`: what its package says is found where it is kept, or read and kept.
fn opened(location: &str, limits: &Limits) -> Result<Opened, Fault> {
    let factory = ExecutionContext::with_current(|ctx| Arc::clone(ctx.factory()))
        .ok_or_else(|| Fault::Failed("no execution context is entered".to_string()))?;
    let store = Store::open().map_err(|why| {
        tracing::error!("There is no store for what is read of books: {why}");
        Fault::Storage(Why::new("notAvailable", "Books are not read by this server"))
    })?;
    let resources = factory.resource();
    let name = Name::of(location, resources, &store)?;
    let file = open(resources, location)?;
    // of a file that is no longer what its name says nothing is found or kept under the name
    let key = name.is_of(tag_of(&file).as_deref()).then_some(name.key);
    let kept = key.as_deref().and_then(|key| {
        let (bytes, age) = store.beside(key, KEPT)?;
        let kept = serde_json::from_slice(&bytes).ok()?;
        (age < FAILED_FOR || matches!(kept, Kept::Book(_))).then_some(kept)
    });
    let book = match kept {
        Some(Kept::Book(book)) => *book,
        Some(Kept::Failed(code)) => return Err(Fault::of_code(&code)),
        None => {
            let read = Book::read(&*file.source, limits);
            let keep = match &read {
                Ok(book) => Some(Kept::Book(Box::new(book.clone()))),
                Err(fault) if Fault::LASTING.contains(fault) => Some(Kept::Failed(fault.code().to_string())),
                Err(_) => None,
            };
            if let Some((key, keep)) = key.as_deref().zip(keep) {
                let written = serde_json::to_vec(&keep)
                    .map_err(|err| err.to_string())
                    .and_then(|bytes| store.put_beside(key, KEPT, &bytes));
                match written {
                    Ok(()) => {
                        store.settle(key);
                    }
                    Err(err) => tracing::warn!("What was read of a book is not kept: {err}"),
                }
            }
            read?
        }
    };
    Ok(Opened {
        source: file.source,
        book,
        key: key.map(|key| store.key(&format!("book {CLEANED}\n{key}"))),
    })
}

/// The answer that `json` is, without what is null.
fn answer_of(json: Json) -> BTreeMap<String, Value> {
    let Json::Object(fields) = json else {
        return BTreeMap::new();
    };
    let said = fields.into_iter().filter(|(_, value)| !value.is_null());
    said.map(|(name, value)| (name, from_json(&value))).collect()
}

/// `read#BookPackage`: what a book says of itself.
fn read_book_package(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let location = match location(parameters) {
        Ok(location) => location,
        Err(refused) => return refused,
    };
    let found = place().and_then(|_place| opened(&location, &Limits::now()));
    match found {
        Ok(found) => Ok(answer_of(found.book.answer())),
        Err(fault) => fault.answer(),
    }
}

/// `get#BookMember`: one member, cleaned.
fn get_book_member(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let text = |name: &str| param_text(parameters, name);
    let (id, path, tag) = (text("memberId"), text("memberPath"), text("structureTag"));
    if id.is_empty() == path.is_empty() {
        return refuse("badRequest", "Name a part of the book by its id or by its path");
    }
    let location = match location(parameters) {
        Ok(location) => location,
        Err(refused) => return refused,
    };
    match member(&location, &id, &path, &tag) {
        Ok(member) => Ok(member),
        Err(fault) => fault.answer(),
    }
}

fn member(location: &str, id: &str, path: &str, tag: &str) -> Result<BTreeMap<String, Value>, Fault> {
    let _place = place()?;
    let limits = Limits::now();
    let Opened { source, book, key } = opened(location, &limits)?;
    if !tag.is_empty() && tag != book.tag {
        return Err(Fault::Changed);
    }
    let member = book.member(id, path).ok_or(Fault::NoMember)?;
    if member.kind == Kind::Other {
        return Err(Fault::Unsupported);
    }
    // what it would do to a page is not known
    if book.is_unread(member) {
        return Err(Fault::TooLarge);
    }
    let bytes = book.bytes(&*source, member, &limits)?;
    let side = |side: u32| i32::try_from(side).ok().map(Value::I32);
    let (kind, content_type, text, bytes, size) = match member.kind {
        Kind::Picture | Kind::Font => {
            let (kind, content_type) = type_of(&bytes).ok_or(Fault::Unsupported)?;
            let kind = if kind == Kind::Font { "font" } else { "picture" };
            (kind, content_type, None, Some(Value::Bytes(bytes)), None)
        }
        kind => {
            let parts = [bytes];
            let clean = |members| -> Result<(Cleaned, _), Fault> {
                let path = member.path.clone();
                let (looks, fixed) = (book.looks.clone(), book.is_fixed(member));
                let question = Ask::Clean {
                    path,
                    kind,
                    members,
                    looks,
                    fixed,
                };
                ask(question, &parts, limits.left()?)
            };
            let mut members = book.named(member);
            let (mut cleaned, mut text) = clean(members.clone())?;
            let (over, load) = book.over(&cleaned.sheets, cleaned.load);
            // a page with all of its sheets; one of its own is held to its limits already
            if load.is_over() {
                return Err(Fault::TooComplicated);
            }
            if kind != Kind::Style && !over.is_empty() {
                members.retain(|path, _| !over.contains(path));
                (cleaned, text) = clean(members)?;
            }
            let (kind, content_type) = match kind {
                Kind::Style => ("style", "text/css;charset=UTF-8"),
                Kind::Drawing => ("drawing", "image/svg+xml;charset=UTF-8"),
                _ => ("page", "application/xhtml+xml;charset=UTF-8"),
            };
            (kind, content_type, text.map(Value::String), None, cleaned.size)
        }
    };
    let tag = key.map(|key| package::digest(&format!("{key}\n{}", member.path)));
    Ok(values([
        ("memberId", Some(Value::string(&member.id))),
        ("memberPath", Some(Value::string(&member.path))),
        ("kind", Some(Value::string(kind))),
        ("contentType", Some(Value::string(content_type))),
        ("text", text),
        ("contentBytes", bytes),
        ("contentTag", tag.map(Value::String)),
        ("viewportWidth", size.and_then(|(width, _)| side(width))),
        ("viewportHeight", size.and_then(|(_, height)| side(height))),
        ("structureTag", Some(Value::string(&book.tag))),
    ]))
}

/// The bytes of the picture that the book at `location` has as its cover, not looked at.
#[cfg(feature = "image")]
pub(in crate::service) fn cover(location: &str) -> Result<Vec<u8>, Why> {
    let read = || {
        let _place = place()?;
        let limits = Limits::now();
        let Opened { source, book, .. } = opened(location, &limits)?;
        let member = book.cover_member().ok_or(Fault::Unsupported)?;
        book.bytes(&*source, member, &limits)
    };
    read().map_err(|fault| match fault {
        Fault::Failed(why) => Why::failed(why),
        Fault::Storage(why) => why,
        // the time or the memory, which another try may have
        Fault::TooMuch | Fault::Busy => Why::new("busy", "The server is reading other books; try again in a moment"),
        Fault::Unsupported | Fault::NoMember => Why::new("unsupported", "There is no cover in the book"),
        fault => Why::new(
            if fault == Fault::Damaged { "badInput" } else { "refused" },
            fault.message(),
        ),
    })
}

/// Where a search goes on: a page of the spine, and how many finds of it were given; none for what no answer gave.
fn cursor(text: &str) -> Option<(usize, usize)> {
    if text.is_empty() {
        return Some((0, 0));
    }
    let (leaf, given) = text.split_once('.')?;
    let given = given.parse().ok().filter(|given| *given <= search::MOST_TEXT)?;
    Some((leaf.parse().ok()?, given))
}

/// `search#Book`: the places of the book that have some words.
fn search_book(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    let query = param_text(parameters, "query").trim().to_string();
    let after = cursor(param_text(parameters, "after").trim());
    let limit = parameters.get("limit").map(to_plain_string).unwrap_or_default();
    let limit = limit.parse().ok().filter(|limit| (1..=MOST_FINDS).contains(limit));
    let (Some(after), Some(limit)) = (after, limit) else {
        return refuse("badRequest", "limit is 1 to 200, and after what the last answer gave");
    };
    if search::folded(&query).is_empty() || query.chars().count() > MOST_QUERY {
        return refuse("badRequest", "Give the words to look for, at most 200 characters");
    }
    let tag = param_text(parameters, "structureTag");
    let location = match location(parameters) {
        Ok(location) => location,
        Err(refused) => return refused,
    };
    match find(&location, &query, &tag, after, limit) {
        Ok(found) => Ok(found),
        Err(fault) => fault.answer(),
    }
}

fn find(
    location: &str,
    query: &str,
    tag: &str,
    (from, given): (usize, usize),
    limit: usize,
) -> Result<BTreeMap<String, Value>, Fault> {
    let _place = place()?;
    let limits = Limits::now();
    let Opened { source, book, .. } = opened(location, &limits)?;
    if !tag.is_empty() && tag != book.tag {
        return Err(Fault::Changed);
    }
    let labels = book.labels();
    let first = book.first_leaves();
    let mut found = Vec::new();
    let mut unread = 0;
    let mut unpacked = 0;
    let mut bytes = MOST_ANSWER;
    let mut leaf = from;
    let mut after = None;
    while leaf < book.spine.len() {
        if unpacked >= limits.search_bytes || limits.left().is_err() {
            if leaf == from {
                // no page was looked in, and another call would end here too
                return Err(Fault::TooMuch);
            }
            after = Some((leaf, 0));
            break;
        }
        let start = leaf;
        let mut leaves = Vec::new();
        let mut parts = Vec::new();
        let mut size = 0;
        while let Some(page) = book.spine.get(leaf).filter(|_| size < PAGES_AT_ONCE) {
            let at = leaf;
            leaf += 1;
            // a page that the spine names again is looked in where it is first
            let Some(member) = page.member.filter(|member| first[*member] == Some(at)) else {
                continue;
            };
            let member = &book.members[member];
            size += member.work().min(limits.text_bytes);
            match book.bytes(&*source, member, &limits) {
                Ok(bytes) => {
                    leaves.push((at, member));
                    parts.push(bytes);
                }
                Err(Fault::Failed(why)) => return Err(Fault::Failed(why)),
                // the time is over: the next call begins with it
                Err(Fault::TooMuch) if at > from => {
                    leaf = at;
                    break;
                }
                // the other pages are looked in
                Err(_) => unread += 1,
            }
        }
        unpacked += size;
        let Some((at, _)) = leaves.first() else {
            continue;
        };
        let question = Ask::Find {
            query: query.to_string(),
            pages: leaves.iter().map(|(_, member)| member.kind).collect(),
            room: Room {
                // the finds of the page `from` that were given before
                skip: if *at == from { given } else { 0 },
                finds: limit - found.len(),
                bytes,
                is_full: false,
            },
        };
        let answer = limits.left().and_then(|left| ask(question, &parts, left));
        let (finds, _): (Finds, _) = match answer {
            Ok(finds) => finds,
            Err(Fault::Failed(why)) => return Err(Fault::Failed(why)),
            Err(Fault::TooMuch) if start > from => {
                after = Some((start, 0));
                break;
            }
            Err(_) => {
                unread += parts.len();
                continue;
            }
        };
        let last = finds.pages.len();
        for (count, ((at, member), hits)) in leaves.into_iter().zip(finds.pages).enumerate() {
            if finds.is_full && count + 1 == last {
                after = Some((at, hits.len() + if at == from { given } else { 0 }));
            }
            for hit in hits.into_iter().take(limit - found.len()) {
                bytes = bytes.saturating_sub(hit.size());
                found.push(json!({
                    "spineIndex": at,
                    "memberId": member.id,
                    "path": member.path,
                    "cfi": format!("epubcfi({}!{})", book.spine[at].step, hit.at),
                    "label": labels[at],
                    "before": hit.before,
                    "words": hit.words,
                    "after": hit.after,
                }));
            }
        }
        if after.is_some() {
            break;
        }
    }
    Ok(answer_of(json!({
        "matchList": found,
        "after": after.map(|(leaf, given)| format!("{leaf}.{given}")),
        "unreadCount": unread,
        "structureTag": book.tag,
    })))
}

#[cfg(test)]
mod tests;
