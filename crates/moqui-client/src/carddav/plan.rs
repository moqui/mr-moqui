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

//! One contacts sync as a plan: the phone's state and the server's answers in, what the phone writes out
//! (plans/archive/Comms-Messaging2.md §4, `plan.rs`). The server is behind [`Dav`], so the algorithm is tested with no socket.
//!
//! 1. The books: the home's address books. A new one is a new group. One the home no longer lists is asked for itself:
//!    when the server says it is not there, its group and raw contacts go, but for a raw contact with an edit not sent
//!    yet, which goes up as a new card in the default book; on any other answer they stay as they are for the next sync.
//! 2. Uploads, each card on its own (one that fails is logged and the rest go on): a dirty raw contact in a writable
//!    book is PUT with `If-Match` its etag; a new one (no source id) at `<book><uuid>.vcf` with `If-None-Match: *`, in
//!    its group's book or else the default book (the first writable one the home lists); a deleted one is DELETEd with
//!    `If-Match`. A 412 or 404 is a conflict the server wins: the card is fetched again (a deleted one comes back). A
//!    403, or a dirty or deleted raw contact of a read-only book, is put back the same way. Many deletions of one book
//!    at once ([`too_many`]) are not sent: they are [`Plan::held`] until the person said to send them or to bring the
//!    cards back, which the next sync's state has. A raw contact whose href is not in its book is not sent. A PUT answered with no
//!    `ETag` (the server stored the card otherwise than sent) keeps [`NO_ETAG`], which no server's tag matches, and the
//!    card is fetched back in this sync over its raw contact, guarded by its `VERSION`; when that fetch fails or an edit
//!    made during the sync wins, the next PUT is refused (412) and the server's card wins.
//! 3. Each book: skipped when its ctag is the one kept and nothing was uploaded to it; else its etags are listed, a
//!    card new or with another etag is fetched (multiget, at most [`MULTIGET`] hrefs a request), and a raw contact
//!    whose href the server no longer lists is deleted on the phone.
//!
//! The phone applies a plan in this order: `clean` (its href, etag and book always, so an upload is never made again
//! as a new card nor sent with an old etag; `DIRTY` 0 only where `VERSION` is still the one read, so an edit made
//! during the sync goes next time, with the new etag), the groups, `deletes`, then `cards`, photos last.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use base64::Engine as _;
use moqui_lib::object::{to_plain_string, Value, ValueMap};
use moqui_lib::pim::vcard;
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use super::rows::{self, Row};

/// The most hrefs one multiget names.
pub const MULTIGET: usize = 100;

/// So many deletions of one book in a sync are sent without a question, whatever the book's size.
pub const FEW_DELETES: usize = 5;

/// More deletions of one book than this in a sync are asked about, however large the book.
pub const MANY_DELETES: usize = 50;

/// Whether `deletes` of a book of `cards` cards (the deleted ones among them) are asked about before they are sent:
/// more than [`FEW_DELETES`] and over a fifth of the book, or more than [`MANY_DELETES`]. Those sent over the last day
/// with no question count on both sides ([`LocalState::deletes_sent`]), so many a few at a time are many too.
#[must_use]
pub fn too_many(deletes: usize, cards: usize) -> bool {
    deletes > MANY_DELETES || (deletes > FEW_DELETES && deletes * 5 > cards)
}

/// The etag kept for a card whose PUT was answered with no `ETag`: a server's tag is never this, so a later PUT of the
/// raw contact before the card is fetched again is refused (412) and the server's card wins.
pub const NO_ETAG: &str = "no-etag";

/// The most bytes of a display photo sent as it is; a larger one is sent as Android's thumbnail.
pub const MAX_PHOTO_BYTES: usize = 512 * 1024;

/// The URI a card's photo is sent back by when the phone did not change it: the server keeps its original.
pub const PHOTO_URN: &str = "urn:moqui:mantle.party.PartyContent:";

/// An address book of the home.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Book {
    /// The book's href, a path ending in `/`.
    pub href: String,
    pub name: String,
    pub ctag: String,
    /// No `write` privilege: a group `GROUP_IS_READ_ONLY`, its raw contacts `RAW_CONTACT_IS_READ_ONLY`.
    pub read_only: bool,
}

/// A book's cards: its own ctag (`None` when the answer had none) and each card's href and etag.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub ctag: Option<String>,
    pub etags: Vec<(String, String)>,
}

/// A card fetched by a multiget: `data` none when the server answered 404 for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetched {
    pub href: String,
    pub etag: String,
    pub data: Option<String>,
}

/// The answer to a PUT or DELETE: its status and, for a PUT, its `ETag`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub etag: Option<String>,
}

/// A PUT's precondition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition<'a> {
    /// `If-Match`: the card is still this one.
    IfMatch(&'a str),
    /// `If-None-Match: *`: a new card.
    IfNoneMatch,
    /// None (a card with no etag kept).
    None,
}

/// What stops a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DavError {
    /// 401: the app password is revoked or ended with its device key; the whole sync stops.
    Unauthorized,
    /// Anything else: a transport error or an answer that is not one.
    Failed(String),
}

impl std::fmt::Display for DavError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unauthorized => f.write_str("unauthorized"),
            Self::Failed(text) => f.write_str(text),
        }
    }
}

/// The CardDAV requests a sync makes; [`super::Client`] makes them over HTTP.
pub trait Dav {
    /// PROPFIND Depth 1 of the home: its address books.
    fn books(&self) -> Result<Vec<Book>, DavError>;
    /// PROPFIND Depth 1 of a book: its ctag and its cards' etags.
    fn list(&self, book: &str) -> Result<Listing, DavError>;
    /// PROPFIND Depth 0 of a book the home does not list: false only when the server answers that it is not there (404 or
    /// 410), an error for any answer that does not tell.
    fn has_book(&self, book: &str) -> Result<bool, DavError>;
    /// `addressbook-multiget` of at most [`MULTIGET`] hrefs of a book.
    fn multiget(&self, book: &str, hrefs: &[String]) -> Result<Vec<Fetched>, DavError>;
    /// PUT a card. A refusal (403, 404, 412, ...) is an answer, not an error.
    fn put(&self, href: &str, card: &str, condition: Condition<'_>) -> Result<Answer, DavError>;
    /// DELETE a card with `If-Match` its etag.
    fn delete(&self, href: &str, etag: Option<&str>) -> Result<Answer, DavError>;
}

/// The phone's state of one account, as the phone reads it from `ContactsContract`.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LocalState {
    pub groups: Vec<LocalGroup>,
    pub contacts: Vec<LocalContact>,
    /// The deleted raw contacts (`_ID`) the person said to delete on the server too, of those a sync held.
    pub deletes_approved: Vec<i64>,
    /// Those the person said to bring back: the server's cards are written again.
    pub deletes_undone: Vec<i64>,
    /// How many deletions of each book (its href) went to the server over the last day with no question.
    pub deletes_sent: HashMap<String, usize>,
}

/// A group of the account: a book.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LocalGroup {
    /// `Groups._ID`.
    pub id: i64,
    /// `Groups.SOURCE_ID`: the book's href.
    pub source_id: Option<String>,
    /// `Groups.SYNC1`: the book's ctag at the last sync.
    pub ctag: Option<String>,
    /// `Groups.GROUP_IS_READ_ONLY`.
    pub read_only: bool,
    /// `Groups.TITLE`.
    pub title: Option<String>,
}

/// A raw contact of the account.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LocalContact {
    /// `RawContacts._ID`.
    pub id: i64,
    /// `RawContacts.VERSION` as read.
    pub version: i64,
    /// `RawContacts.SOURCE_ID`: the card's href; none for a contact made on the phone.
    pub source_id: Option<String>,
    /// `RawContacts.SYNC1`: the card's etag.
    pub etag: Option<String>,
    /// `RawContacts.SYNC2`: the card's book's href.
    pub book: Option<String>,
    /// `RawContacts.SYNC3`: the server's id of the card's photo (its `X-MOQUI-ID`).
    pub photo_id: Option<String>,
    /// `RawContacts.SYNC4`: the SHA-256 (lower-case hex) of the thumbnail (`Photo.PHOTO`) Android stored for the
    /// card's photo, which the phone takes when it writes the photo.
    pub photo_hash: Option<String>,
    /// `RawContacts.DIRTY`.
    pub dirty: bool,
    /// `RawContacts.DELETED`.
    pub deleted: bool,
    /// The data rows, of a dirty raw contact only ([`rows`]).
    pub rows: Vec<Row>,
    /// A dirty raw contact's thumbnail (`Photo.PHOTO`), base64; none when it has no photo.
    pub thumbnail: Option<String>,
    /// A dirty raw contact's display photo (`RawContacts.DisplayPhoto`), base64, when it has one.
    pub display_photo: Option<String>,
}

/// The plan: what the phone writes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Plan {
    /// Uploaded cards: these columns written always (the card's href and new etag, so an edit made during the sync is
    /// sent next time over this card), and `DIRTY` 0 only where `VERSION` is still `version`.
    pub clean: Vec<Clean>,
    pub groups_add: Vec<GroupAdd>,
    /// A group whose title, ctag or read-only flag changed; a changed `readOnly` goes to its raw contacts'
    /// `RAW_CONTACT_IS_READ_ONLY` too.
    pub groups_update: Vec<GroupUpdate>,
    /// Groups (`_ID`) of books that are gone; their raw contacts are in `deletes`, or in `clean` when an edit went up to
    /// another book.
    pub groups_remove: Vec<i64>,
    /// Raw contacts (`_ID`) to delete (as the sync adapter, so they go for good).
    pub deletes: Vec<i64>,
    /// Raw contacts (`_ID`) deleted on the phone whose deletion was not sent, as there are many: the phone asks.
    pub held: Vec<i64>,
    /// How many deletions of each book (its href) this sync sent with no question ([`LocalState::deletes_sent`]).
    pub deletes_sent: BTreeMap<String, usize>,
    /// Cards to write.
    pub cards: Vec<CardWrite>,
    pub stats: Stats,
}

/// An uploaded card.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Clean {
    pub id: i64,
    pub version: i64,
    /// `SOURCE_ID`.
    pub source_id: String,
    /// `SYNC1`.
    pub etag: String,
    /// `SYNC2`.
    pub book: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GroupAdd {
    /// `SOURCE_ID`.
    pub source_id: String,
    /// `TITLE`.
    pub title: String,
    /// `SYNC1`; empty when the book could not be listed, so the next sync lists it.
    pub ctag: String,
    /// `GROUP_IS_READ_ONLY`.
    pub read_only: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GroupUpdate {
    pub id: i64,
    pub title: String,
    pub ctag: String,
    pub read_only: bool,
}

/// A card to write: over the raw contact `id`, or a new raw contact when none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CardWrite {
    pub id: Option<i64>,
    /// `SOURCE_ID`.
    pub source_id: String,
    /// `SYNC1`.
    pub etag: String,
    /// `SYNC2`.
    pub book: String,
    /// `RAW_CONTACT_IS_READ_ONLY`.
    pub read_only: bool,
    /// Set `DIRTY` 0: the server's card wins over an edit on the phone (a conflict, a read-only book).
    pub clear_dirty: bool,
    /// The raw contact's data rows, all of them (the rows not listed are deleted).
    pub rows: Vec<Row>,
    /// The display photo: none removes the raw contact's photo (and clears `SYNC3` and `SYNC4`).
    pub photo: Option<PhotoWrite>,
    /// A card fetched back after this sync uploaded it (its photo's bytes went up, so the server's photo id comes with
    /// it): the raw contact's `VERSION` as read. The phone writes the rows only where `VERSION` is still this one, and
    /// else keeps the raw contact as it is and dirty (an edit made during the sync goes next time); the photo's id
    /// (`photo.id`, `keep`) goes to `SYNC3` either way, and the hash of the thumbnail it has to `SYNC4` only with the
    /// rows. None for any other card.
    pub version: Option<i64>,
}

/// A card's photo: `keep` leaves the raw contact's photo as it is; else `data` (base64) is written as its display
/// photo, `id` to `SYNC3`, and the SHA-256 of the thumbnail Android makes of it to `SYNC4`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PhotoWrite {
    pub keep: bool,
    pub data: Option<String>,
    pub id: Option<String>,
}

/// What a sync did, for the log and the phone's check row.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stats {
    /// Cards PUT.
    pub uploaded: u32,
    /// Cards DELETEd on the server.
    pub deleted_on_server: u32,
    /// Phone edits the server won (412 or 404): lost on the phone.
    pub conflicts: u32,
    /// Edits of read-only cards put back.
    pub put_back: u32,
    /// Cards fetched and written.
    pub fetched: u32,
    /// Raw contacts deleted on the phone because their card or book is gone.
    pub removed: u32,
    /// Books skipped by their ctag.
    pub books_skipped: u32,
    /// Requests that failed and were left for the next sync.
    pub failed: u32,
    /// What failed, one line each (no secret).
    pub errors: Vec<String>,
}

/// A fetch: whether the server's card wins over a phone edit (`clear_dirty`).
struct Refetch {
    clear_dirty: bool,
}

/// The raw contacts to delete, each once, and the cards to fetch again by book.
#[derive(Default)]
struct Work {
    deletes: Vec<i64>,
    deleted: HashSet<i64>,
    /// Deleted raw contacts the server's card comes back for: inserted anew.
    reinsert: HashSet<i64>,
    refetch: BTreeMap<String, BTreeMap<String, Refetch>>,
}

impl Work {
    fn delete(&mut self, id: i64) -> bool {
        let new = self.deleted.insert(id);
        if new {
            self.deletes.push(id);
        }
        new
    }

    fn refetch(&mut self, book: &str, href: &str, clear_dirty: bool) {
        self.refetch
            .entry(book.to_string())
            .or_default()
            .insert(href.to_string(), Refetch { clear_dirty });
    }

    /// The server's card wins over the phone's edit or delete of `contact`.
    fn put_back(&mut self, out: &mut Plan, contact: &LocalContact, book: &str, href: &str, conflict: bool) {
        if conflict {
            out.stats.conflicts += 1;
        } else {
            out.stats.put_back += 1;
        }
        if contact.deleted {
            self.delete(contact.id);
            self.reinsert.insert(contact.id);
        }
        self.refetch(book, href, true);
    }
}

fn fail(out: &mut Plan, what: String) {
    tracing::warn!("contacts sync: {what}");
    out.stats.failed += 1;
    out.stats.errors.push(what);
}

/// The parent collection of an href (`/a/b/c.vcf` gives `/a/b/`).
pub fn parent_of(href: &str) -> String {
    match href.trim_end_matches('/').rfind('/') {
        Some(at) => href[..=at].to_string(),
        None => String::new(),
    }
}

/// Whether `href` is a card right in `book`: its name one plain path segment.
fn in_book(href: &str, book: &str) -> bool {
    let Some(name) = href.strip_prefix(book).filter(|_| book.ends_with('/')) else {
        return false;
    };
    let read = name.to_ascii_lowercase().replace("%2e", ".");
    !matches!(read.as_str(), "" | "." | "..")
        && !read.contains(['/', '\\', '?', '#'])
        && !read.contains("%2f")
        && !read.contains("%5c")
        && !read.contains(|ch: char| ch.is_ascii_control() || ch == ' ')
}

/// The UID a card made on the phone was given: its name (`<book><uid>.vcf`).
pub fn uid_of(href: &str) -> String {
    let name = href.rsplit('/').next().unwrap_or_default();
    name.strip_suffix(".vcf").unwrap_or(name).to_string()
}

/// A random UUID (version 4), the name and UID of a card made on the phone.
pub fn new_uid() -> String {
    let mut bytes = [0_u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        // the OS gave no randomness: the time keeps the name unique enough for one device
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        bytes = nanos.to_le_bytes();
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// The SHA-256 of bytes, lower-case hex (`SYNC4`).
pub fn photo_hash(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn decode(base64: &str) -> Option<Vec<u8>> {
    let compact: String = base64.chars().filter(|ch| !ch.is_ascii_whitespace()).collect();
    base64::engine::general_purpose::STANDARD.decode(compact).ok()
}

/// A dirty raw contact as vCard 3.0, and whether its photo's bytes went with it. `uid` is a new card's.
pub fn card_text(contact: &LocalContact, uid: Option<&str>) -> Result<(String, bool), String> {
    let mut card = rows::card_of(&contact.rows);
    if let Some(uid) = uid {
        card.insert("uid".into(), Value::String(uid.to_string()));
    }
    let mut sent_bytes = false;
    if let Some(thumbnail) = contact.thumbnail.as_deref().filter(|text| !text.trim().is_empty()) {
        match decode(thumbnail) {
            Some(thumbnail) => {
                let unchanged = contact.photo_hash.as_deref() == Some(photo_hash(&thumbnail).as_str());
                match contact.photo_id.as_deref().filter(|id| !id.is_empty()) {
                    // not changed on the phone: the server keeps its original, never Android's copy
                    Some(id) if unchanged => {
                        card.insert("photo.uri".into(), Value::String(format!("{PHOTO_URN}{id}")));
                    }
                    _ => {
                        let bytes = contact
                            .display_photo
                            .as_deref()
                            .and_then(decode)
                            .filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_PHOTO_BYTES)
                            .unwrap_or(thumbnail);
                        card.insert(
                            "photo".into(),
                            Value::String(base64::engine::general_purpose::STANDARD.encode(bytes)),
                        );
                        sent_bytes = true;
                    }
                }
            }
            None => tracing::warn!(
                "contacts sync: raw contact {}'s thumbnail is not base64; sent with no photo",
                contact.id
            ),
        }
    }
    let text = vcard::write(&[Value::Map(card)], "3.0")?;
    Ok((text, sent_bytes))
}

/// The photo to write for a card fetched from the server, over `local` when there is one. `changed` when the phone's
/// contact was edited, so its photo may not be the card's.
fn photo_write(card: &ValueMap, local: Option<&LocalContact>, changed: bool) -> Option<PhotoWrite> {
    let text = |key: &str| {
        card.get(key)
            .map(to_plain_string)
            .filter(|text| !text.trim().is_empty())
    };
    let id = text("photo.id");
    if let Some(data) = text("photo") {
        let same = local.is_some_and(|local| {
            !changed && local.photo_hash.is_some() && local.photo_id.is_some() && local.photo_id == id
        });
        return Some(if same {
            PhotoWrite {
                keep: true,
                data: None,
                id,
            }
        } else {
            PhotoWrite {
                keep: false,
                data: Some(data),
                id,
            }
        });
    }
    // a URI is never fetched: what the phone has stays
    if text("photo.uri").is_some() && local.is_some_and(|local| local.photo_hash.is_some()) {
        return Some(PhotoWrite {
            keep: true,
            data: None,
            id: local.and_then(|local| local.photo_id.clone()),
        });
    }
    None
}

fn is_success(status: u16) -> bool {
    (200..300).contains(&status)
}

/// The sync's plan, asking `dav` what it needs. Only a 401 or an unreadable home stops it; any other failure is in the
/// plan's stats and its card or book is left for the next sync.
pub fn plan<D: Dav + ?Sized>(dav: &D, local: &LocalState) -> Result<Plan, DavError> {
    let mut out = Plan::default();
    let books = dav.books()?;
    let book_of: HashMap<&str, &Book> = books.iter().map(|book| (book.href.as_str(), book)).collect();
    let default_book = books.iter().find(|book| !book.read_only).map(|book| book.href.clone());
    let groups: HashMap<&str, &LocalGroup> = local
        .groups
        .iter()
        .filter_map(|group| group.source_id.as_deref().map(|href| (href, group)))
        .collect();
    let contact_book = |contact: &LocalContact| -> Option<String> {
        contact
            .book
            .clone()
            .filter(|book| !book.is_empty())
            .or_else(|| rows::book_of(&contact.rows))
            .or_else(|| contact.source_id.as_deref().map(parent_of))
    };
    let mut work = Work::default();

    // 1. gone books: their groups and raw contacts. A list may leave out a book that is there, so each is asked for
    let unlisted: BTreeSet<String> = local
        .groups
        .iter()
        .filter_map(|group| group.source_id.clone())
        .chain(local.contacts.iter().filter_map(contact_book))
        .filter(|book| !book.is_empty() && !book_of.contains_key(book.as_str()))
        .collect();
    let mut gone: HashSet<String> = HashSet::new();
    for book in unlisted {
        match dav.has_book(&book) {
            Ok(false) => {
                gone.insert(book);
            }
            Ok(true) => fail(&mut out, format!("{book} is there but not listed: left as it is")),
            Err(DavError::Unauthorized) => return Err(DavError::Unauthorized),
            Err(DavError::Failed(err)) => fail(&mut out, format!("{book} is not listed: left as it is ({err})")),
        }
    }
    for group in &local.groups {
        if group.source_id.as_ref().is_none_or(|href| gone.contains(href)) {
            out.groups_remove.push(group.id);
        }
    }
    for contact in &local.contacts {
        let Some(book) = contact_book(contact).filter(|book| gone.contains(book)) else {
            continue;
        };
        let read_only = groups.get(book.as_str()).is_some_and(|group| group.read_only);
        let unsent = contact.dirty && !contact.deleted && !read_only;
        if contact.source_id.is_some() && !unsent && work.delete(contact.id) {
            out.stats.removed += 1;
        }
    }

    // the deletions of each book that would be sent: many at once wait for the person's word
    let undone: HashSet<i64> = local.deletes_undone.iter().copied().collect();
    let approved: HashSet<i64> = local.deletes_approved.iter().copied().collect();
    let mut held: HashSet<i64> = HashSet::new();
    for book in books.iter().filter(|book| !book.read_only) {
        let cards: Vec<&LocalContact> = local
            .contacts
            .iter()
            .filter(|contact| contact.source_id.as_ref().is_some_and(|href| !href.is_empty()))
            .filter(|contact| contact_book(contact).as_deref() == Some(book.href.as_str()))
            .collect();
        let deletes: Vec<i64> = cards
            .iter()
            .filter(|contact| contact.deleted && !undone.contains(&contact.id) && !approved.contains(&contact.id))
            .map(|contact| contact.id)
            .collect();
        let lately = local.deletes_sent.get(&book.href).copied().unwrap_or(0);
        if !deletes.is_empty() && too_many(deletes.len() + lately, cards.len() + lately) {
            tracing::warn!(
                "contacts sync: {} of {} cards of a book were deleted on the phone, {lately} more over the last day: not \
                 sent before the person said so",
                deletes.len(),
                cards.len()
            );
            held.extend(deletes);
        }
    }

    // 2. uploads
    let mut uploaded_books: HashSet<String> = HashSet::new();
    let mut etag_now: HashMap<i64, String> = HashMap::new();
    // the raw contact (`_ID`, `VERSION`) of each card this sync uploaded, by href: a card made on the phone had none
    let mut uploaded_from: HashMap<String, (i64, i64)> = HashMap::new();
    for contact in local.contacts.iter().filter(|contact| contact.dirty || contact.deleted) {
        if work.deleted.contains(&contact.id) {
            continue;
        }
        let book = contact_book(contact);
        // an edit of a gone book's card: a new card elsewhere, with its photo's bytes, as its old one is gone
        let moved = book.as_ref().is_some_and(|book| gone.contains(book));
        let Some(href) = contact.source_id.clone().filter(|href| !href.is_empty() && !moved) else {
            if contact.deleted {
                // made and deleted on the phone, never sent
                work.delete(contact.id);
                continue;
            }
            if !moved && book.as_ref().is_some_and(|book| !book_of.contains_key(book.as_str())) {
                // as below
                continue;
            }
            let target = book
                .filter(|book| book_of.get(book.as_str()).is_some_and(|known| !known.read_only))
                .or_else(|| default_book.clone());
            let Some(target) = target else {
                fail(
                    &mut out,
                    format!("raw contact {} has no writable address book", contact.id),
                );
                continue;
            };
            let uid = new_uid();
            let href = format!("{target}{uid}.vcf");
            let anew;
            let contact = if moved {
                anew = LocalContact {
                    photo_id: None,
                    ..contact.clone()
                };
                &anew
            } else {
                contact
            };
            let (text, sent_bytes) = match card_text(contact, Some(&uid)) {
                Ok(written) => written,
                Err(err) => {
                    fail(&mut out, format!("raw contact {}: {err}", contact.id));
                    continue;
                }
            };
            match dav.put(&href, &text, Condition::IfNoneMatch) {
                Ok(answer) if is_success(answer.status) => {
                    out.stats.uploaded += 1;
                    let etag = answer.etag.filter(|etag| !etag.is_empty()).unwrap_or_else(|| {
                        // stored otherwise than sent: fetched back now, guarded by its VERSION
                        work.refetch(&target, &href, false);
                        NO_ETAG.to_string()
                    });
                    etag_now.insert(contact.id, etag.clone());
                    uploaded_from.insert(href.clone(), (contact.id, contact.version));
                    out.clean.push(Clean {
                        id: contact.id,
                        version: contact.version,
                        source_id: href.clone(),
                        etag,
                        book: target.clone(),
                    });
                    // the server's id of the new photo, or the group of the book it is in now, comes with the card
                    if sent_bytes || moved {
                        work.refetch(&target, &href, false);
                    }
                    uploaded_books.insert(target);
                }
                Ok(answer) => fail(&mut out, format!("PUT {href}: {}", answer.status)),
                Err(DavError::Unauthorized) => return Err(DavError::Unauthorized),
                Err(DavError::Failed(err)) => fail(&mut out, format!("PUT {href}: {err}")),
            }
            continue;
        };
        let book = book.unwrap_or_else(|| parent_of(&href));
        let Some(known) = book_of.get(book.as_str()) else {
            // not listed, and not known to be gone: the edit stays for the next sync
            continue;
        };
        if !in_book(&href, &book) {
            fail(
                &mut out,
                format!(
                    "raw contact {} names a card that is not in its address book: not sent",
                    contact.id
                ),
            );
            continue;
        }
        if held.contains(&contact.id) {
            out.held.push(contact.id);
            continue;
        }
        if known.read_only || (contact.deleted && undone.contains(&contact.id)) {
            work.put_back(&mut out, contact, &book, &href, false);
            continue;
        }
        let etag = contact.etag.as_deref().filter(|etag| !etag.is_empty());
        if contact.deleted {
            match dav.delete(&href, etag) {
                Ok(answer) if is_success(answer.status) || answer.status == 404 => {
                    out.stats.deleted_on_server += 1;
                    if !approved.contains(&contact.id) {
                        *out.deletes_sent.entry(book.clone()).or_default() += 1;
                    }
                    work.delete(contact.id);
                }
                Ok(answer) if answer.status == 412 => work.put_back(&mut out, contact, &book, &href, true),
                Ok(answer) if answer.status == 403 => work.put_back(&mut out, contact, &book, &href, false),
                Ok(answer) => fail(&mut out, format!("DELETE {href}: {}", answer.status)),
                Err(DavError::Unauthorized) => return Err(DavError::Unauthorized),
                Err(DavError::Failed(err)) => fail(&mut out, format!("DELETE {href}: {err}")),
            }
            continue;
        }
        // a card made on the phone has no UID row (the plan's clean writes columns only): its UID is its name
        let has_uid = contact
            .rows
            .iter()
            .any(|row| rows::column(row, "mimetype") == rows::CARD_MIMETYPE && !rows::column(row, "data1").is_empty());
        let named_uid = (!has_uid).then(|| uid_of(&href)).filter(|uid| !uid.is_empty());
        let (text, sent_bytes) = match card_text(contact, named_uid.as_deref()) {
            Ok(written) => written,
            Err(err) => {
                fail(&mut out, format!("raw contact {}: {err}", contact.id));
                continue;
            }
        };
        let condition = etag.map_or(Condition::None, Condition::IfMatch);
        match dav.put(&href, &text, condition) {
            Ok(answer) if is_success(answer.status) => {
                out.stats.uploaded += 1;
                let etag = answer.etag.filter(|etag| !etag.is_empty()).unwrap_or_else(|| {
                    // stored otherwise than sent: fetched back now, guarded by its VERSION
                    work.refetch(&book, &href, false);
                    NO_ETAG.to_string()
                });
                etag_now.insert(contact.id, etag.clone());
                uploaded_from.insert(href.clone(), (contact.id, contact.version));
                out.clean.push(Clean {
                    id: contact.id,
                    version: contact.version,
                    source_id: href.clone(),
                    etag,
                    book: book.clone(),
                });
                uploaded_books.insert(book.clone());
                if sent_bytes {
                    // the server's id of the new photo comes with the card
                    work.refetch(&book, &href, false);
                }
            }
            Ok(answer) if answer.status == 412 || answer.status == 404 => {
                work.put_back(&mut out, contact, &book, &href, true)
            }
            Ok(answer) if answer.status == 403 => work.put_back(&mut out, contact, &book, &href, false),
            Ok(answer) => fail(&mut out, format!("PUT {href}: {}", answer.status)),
            Err(DavError::Unauthorized) => return Err(DavError::Unauthorized),
            Err(DavError::Failed(err)) => fail(&mut out, format!("PUT {href}: {err}")),
        }
    }

    // 3. each book
    for book in &books {
        let group = groups.get(book.href.as_str()).copied();
        let kept_ctag = group
            .and_then(|group| group.ctag.clone())
            .filter(|ctag| !ctag.is_empty());
        let wanted = work.refetch.remove(&book.href).unwrap_or_default();
        let locals: HashMap<&str, &LocalContact> = local
            .contacts
            .iter()
            .filter(|contact| contact_book(contact).as_deref() == Some(book.href.as_str()))
            .filter_map(|contact| contact.source_id.as_deref().map(|href| (href, contact)))
            .collect();
        let mut new_ctag: Option<String> = None;
        let mut fetch: Vec<(String, bool)> = Vec::new();
        let skip =
            group.is_some() && kept_ctag.as_deref() == Some(book.ctag.as_str()) && !uploaded_books.contains(&book.href);
        if skip {
            out.stats.books_skipped += 1;
        } else {
            match dav.list(&book.href) {
                Ok(listing) => {
                    new_ctag = Some(listing.ctag.clone().unwrap_or_else(|| book.ctag.clone()));
                    let server: HashMap<&str, &str> = listing
                        .etags
                        .iter()
                        .map(|(href, etag)| (href.as_str(), etag.as_str()))
                        .collect();
                    for (href, contact) in &locals {
                        let gone_here = work.deleted.contains(&contact.id) && !work.reinsert.contains(&contact.id);
                        match server.get(href) {
                            None => {
                                if work.delete(contact.id) {
                                    out.stats.removed += 1;
                                }
                            }
                            Some(_) if gone_here || held.contains(&contact.id) => {}
                            Some(etag) => {
                                let known = etag_now
                                    .get(&contact.id)
                                    .map(String::as_str)
                                    .or(contact.etag.as_deref());
                                if known != Some(*etag) && !wanted.contains_key(*href) {
                                    fetch.push((href.to_string(), true));
                                }
                            }
                        }
                    }
                    let uploaded: HashSet<&str> = out.clean.iter().map(|clean| clean.source_id.as_str()).collect();
                    for (href, _) in &listing.etags {
                        if !locals.contains_key(href.as_str())
                            && !uploaded.contains(href.as_str())
                            && !wanted.contains_key(href)
                        {
                            fetch.push((href.clone(), true));
                        }
                    }
                }
                Err(DavError::Unauthorized) => return Err(DavError::Unauthorized),
                Err(DavError::Failed(err)) => fail(&mut out, format!("PROPFIND {}: {err}", book.href)),
            }
        }
        fetch.extend(wanted.into_iter().map(|(href, refetch)| (href, refetch.clear_dirty)));
        let clear_of: HashMap<String, bool> = fetch.iter().cloned().collect();
        let hrefs: Vec<String> = fetch.into_iter().map(|(href, _)| href).collect();
        for batch in hrefs.chunks(MULTIGET) {
            let fetched = match dav.multiget(&book.href, batch) {
                Ok(fetched) => fetched,
                Err(DavError::Unauthorized) => return Err(DavError::Unauthorized),
                Err(DavError::Failed(err)) => {
                    fail(&mut out, format!("REPORT {}: {err}", book.href));
                    // the ctag is not kept, so the next sync lists the book again
                    new_ctag = None;
                    continue;
                }
            };
            for card in fetched {
                let local = locals.get(card.href.as_str()).copied();
                let Some(data) = card.data else {
                    if local.is_some_and(|local| work.delete(local.id)) {
                        out.stats.removed += 1;
                    }
                    continue;
                };
                let Some(parsed) = vcard::parse(&data).into_iter().next() else {
                    fail(&mut out, format!("{} is not a vCard", card.href));
                    continue;
                };
                out.stats.fetched += 1;
                // fetched back after its upload (for its photo's id): over the raw contact it came from, a card made
                // on the phone too, guarded by its VERSION; the phone's photo stays, which is the one that went up
                let refetched = uploaded_from
                    .get(&card.href)
                    .copied()
                    .filter(|(id, _)| !work.deleted.contains(id) && clear_of.get(&card.href) == Some(&false));
                if let Some((id, version)) = refetched {
                    let photo_id = parsed
                        .get("photo.id")
                        .map(to_plain_string)
                        .filter(|text| !text.trim().is_empty());
                    out.cards.push(CardWrite {
                        id: Some(id),
                        source_id: card.href.clone(),
                        etag: card.etag.clone(),
                        book: book.href.clone(),
                        read_only: book.read_only,
                        clear_dirty: false,
                        rows: rows::rows_of(&parsed, &book.href),
                        photo: Some(PhotoWrite {
                            keep: true,
                            data: None,
                            id: photo_id,
                        }),
                        version: Some(version),
                    });
                    continue;
                }
                let overwrite = local.filter(|local| !work.deleted.contains(&local.id));
                let changed = local.is_some_and(|local| local.dirty || local.deleted);
                out.cards.push(CardWrite {
                    id: overwrite.map(|local| local.id),
                    source_id: card.href.clone(),
                    etag: card.etag.clone(),
                    book: book.href.clone(),
                    read_only: book.read_only,
                    clear_dirty: clear_of.get(&card.href).copied().unwrap_or(true),
                    rows: rows::rows_of(&parsed, &book.href),
                    photo: photo_write(&parsed, overwrite, changed),
                    version: None,
                });
            }
        }
        match group {
            None => out.groups_add.push(GroupAdd {
                source_id: book.href.clone(),
                title: book.name.clone(),
                ctag: new_ctag.unwrap_or_default(),
                read_only: book.read_only,
            }),
            Some(group) => {
                let ctag = new_ctag.or(kept_ctag.clone()).unwrap_or_default();
                if group.title.as_deref().unwrap_or_default() != book.name
                    || group.read_only != book.read_only
                    || Some(ctag.as_str()) != kept_ctag.as_deref()
                {
                    out.groups_update.push(GroupUpdate {
                        id: group.id,
                        title: book.name.clone(),
                        ctag,
                        read_only: book.read_only,
                    });
                }
            }
        }
    }
    out.deletes = work.deletes;
    Ok(out)
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
