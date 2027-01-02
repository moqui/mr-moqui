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

//! Co-edited documents: a Yjs document (`yrs`, wire-compatible with the browser's Yjs) per record that people edit at
//! once, held in memory on each server that has an editor of it and stored as `moqui.resource.CollabDocument`. The host
//! carries the Yjs sync messages on the notification WebSocket (moqui-host `notws/collab.rs`); this crate keeps the rooms:
//! [`join`] (the access check, the document loaded or seeded from the record's text, the diff the client lacks),
//! [`apply`] (an editor's update), [`tick`] (the state written a second or two after an edit, a version of the record
//! after a while without edits on database files, and when the last editor leaves) and [`save`] (a version now, with a
//! note). Guide: `docs/data/Revision-Management.md`, Co-editing.
//!
//! A document key names its record: `WikiPage:<wikiPageId>` is a wiki page, whose markdown the document is
//! ([`markdown`]); the user needs view access to join and update access to change it (`WikiServices.get#WikiPageAccess`).
//! The page's text is written only as a version (`WikiServices.update#WikiPage`), never on each keystroke, so its history
//! is the saves; the document between saves is its CollabDocument row. The version is made of the document as it is once
//! `update#WikiPage` holds the page, and its row is stored with it ([`page::own_save`]). A page's file changed outside
//! co-editing is merged into the document when the next editor opens it, when an agent reads or edits it, and at the latest
//! by the next version ([`page::take_outside`]); a board with open changes keeps its own drawing. A service that writes a
//! page's text does not change it outside: `update#WikiPage` goes through the document ([`page::before_write`]), and refuses
//! a board that is open or has changes in no version yet ([`page::before_board_write`]).
//!
//! In a cluster an update is relayed once to the other servers that have the document open (`collab-update`). One that
//! is lost there is recovered from the row (plans/archive/High-Level-Review.md HL-018): each [`tick`] reads the stamps of the
//! open documents' rows in one query, merges the state of each row another server wrote since this one last read or
//! wrote it, and gives the part its room lacked to the room's clients ([`Event::Update`]); a version is saved from the
//! document with the stored state merged first. Yjs updates are idempotent, so merging what a room already has changes
//! nothing.
//!
//! A key `DevFile:<rootId>:<path>` is a file of a Dev AIDE root co-edited in shared mode ([`text`]): its own rooms,
//! seeded from the file and kept in memory only, joined and changed through the same functions.
//!
//! This crate is on moqui-core (plans/archive/Crate-Split.md), which reaches it through the [`moqui_core::extension`]
//! entry below: `org.moqui.resource.CollabServices` ([`service`]). moqui-host links it in every build and calls the rooms
//! from its WebSocket; the browser build leaves it out, and its services report that `collab` is not built in.

pub mod agents;
mod board;
mod edit;
pub mod form;
pub mod markdown;
mod meeting;
mod nesting;
pub mod page;
pub use edit::{edit_board, read_board, BoardEdit};
pub use meeting::Meeting;
pub mod service;
pub mod text;

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        features: &["collab"],
        register_services: service::register,
        ..moqui_core::extension::Extension::EMPTY
    }
}

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_lib::sync::lock;
use sha2::Digest;
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{Doc, ReadTxn, StateVector, Transact};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::entity::{fence, Condition};
use moqui_core::screen::agent_tools::{self, ASSIST_EDITOR};
use moqui_core::service::call::{sync_checked, CallOptions};
use moqui_core::watch::names;

const COLLAB_DOCUMENT: &str = "moqui.resource.CollabDocument";
/// The users whose changes to a document are not in a version yet, a row each (Data-Model-Review D2).
const COLLAB_EDITOR: &str = "moqui.resource.CollabDocumentEditor";
/// The state is written this long after the last edit.
const FLUSH_AFTER: Duration = Duration::from_millis(1500);
/// The state is written this long after it was last, though the typing goes on: the other servers of a cluster and those who
/// read the page's text are no further behind.
const FLUSH_LATEST: Duration = Duration::from_secs(5);
/// A document on database files is saved as a version after this long without an edit.
const IDLE_SAVE: Duration = Duration::from_secs(120);
/// A member's access to the page is asked again by the [`tick`] once its answer is this old (SEC-TLS-112).
const ACCESS_RECHECK: Duration = Duration::from_secs(60);
/// An answer this old is not used for an update: the tick did not ask again.
const ACCESS_STALE: Duration = Duration::from_secs(180);
/// A meeting member's grant is asked again this often; a change to the call asks it at the next tick
/// ([`recheck_meeting`]).
const MEETING_RECHECK: Duration = Duration::from_secs(10);

/// Why a message was refused, with the HTTP-like code the client reads.
#[derive(Debug, Clone)]
pub struct Refusal {
    pub code: u16,
    pub message: String,
}

impl Refusal {
    fn new(code: u16, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl From<Error> for Refusal {
    fn from(err: Error) -> Self {
        Self::new(500, err.message())
    }
}

/// What a joining client gets: whether it may change the document, the update it lacks and the server's state vector.
#[derive(Debug, Clone)]
pub struct Joined {
    pub can_edit: bool,
    pub update: Vec<u8>,
    pub state_vector: Vec<u8>,
    /// The user's name, for the others' presence.
    pub user_name: String,
    /// A co-edited file's room ([`text`]): its seed's id, new each time the room is seeded, by which a client that
    /// joins again knows a room seeded again since (and starts a new document rather than merge an old copy).
    pub seed: Option<String>,
    /// A co-edited file's room: the hash of the file it was seeded from, which a joining tab compares with its own.
    pub base_hash: Option<String>,
}

/// Something the host tells the editors of a document.
#[derive(Debug, Clone)]
pub enum Event {
    /// The document was saved as a version of its record.
    Saved {
        document_key: String,
        version_name: Option<String>,
        user_id: String,
        user_name: String,
    },
    /// Changes another server stored that this server's room lacked, now merged into it: the Yjs update (v1) for the
    /// room's clients.
    Update { document_key: String, update: Vec<u8> },
    /// The user may no longer view the page: the host drops that user's clients from the document (SEC-TLS-112).
    Revoked { document_key: String, user_id: String },
    /// The user's right to change the page changed while they may still view it: the host tells their clients.
    CanEdit {
        document_key: String,
        user_id: String,
        can_edit: bool,
    },
}

/// The record a document key names.
#[derive(Debug, Clone)]
struct WikiTarget {
    codec: Codec,
    /// Its file is Markdown, not HTML or a plain text.
    markdown: bool,
    wiki_space_id: String,
    wiki_page_id: String,
    /// The space keeps its pages on database files (each save a version row), not in git.
    on_database: bool,
}

#[derive(Debug, Clone, Copy)]
enum Codec {
    Markdown,
    Board,
}

impl Codec {
    fn seed(self, doc: &Doc, text: &str) -> Result<(), Refusal> {
        match self {
            Self::Markdown => {
                markdown::seed(doc, text);
                Ok(())
            }
            Self::Board => board::seed(doc, text).map_err(|e| Refusal::new(422, e)),
        }
    }

    /// The record's text of the document; an error when it would be too long ([`markdown::render`]).
    fn render(self, doc: &Doc) -> Result<String, String> {
        match self {
            Self::Markdown => markdown::render(doc),
            Self::Board => Ok(board::render(doc)),
        }
    }

    fn search_text(self, doc: &Doc) -> Result<String, String> {
        match self {
            Self::Markdown => markdown::render(doc),
            Self::Board => Ok(board::search_text(doc)),
        }
    }

    /// What its documents may hold (SEC-TLS-118): a page, its fragment of XML elements and texts; a board, its three
    /// maps of plain values.
    fn shape(self) -> nesting::Shape {
        match self {
            Self::Markdown => nesting::Shape {
                roots: &[markdown::FRAGMENT],
                nested: nesting::Nested::Xml,
            },
            Self::Board => nesting::Shape {
                roots: &["elements", "files", "app"],
                nested: nesting::Nested::None,
            },
        }
    }
}

struct Room {
    saving: Arc<Mutex<()>>,
    doc: Doc,
    board_candidate: Option<Doc>,
    /// The depth of the document's shared types, which an editor's update may not take past its bound (SEC-TLS-118).
    nesting: nesting::Nesting,
    target: WikiTarget,
    /// Since when it has changes that are not in its row.
    dirty: Option<Instant>,
    changed_at: Instant,
    /// The editors whose changes are in no version yet, and the last of them: a user's id, or the editor key of an
    /// agent's changes for one ([`editor_of`]).
    unsaved: BTreeSet<String>,
    meeting_names: BTreeSet<String>,
    last_editor: Option<String>,
    /// Who is in it: the same as the room's in [`rooms`].
    present: Arc<Mutex<Present>>,
    /// With no one in it the room stays open until then, so a group of an agent's calls is one version
    /// ([`edit_board`]).
    held_until: Option<Instant>,
    /// Taken out of [`rooms`]: a join that found it before then loads the room again.
    closed: bool,
    /// When a save of the room last failed for every editor it could be saved as; the idle save waits [`IDLE_SAVE`]
    /// after it, rather than trying again every second.
    save_failed_at: Option<Instant>,
    /// The size of the document's state as last written, and of the updates applied since: what [`apply`] holds to
    /// [`max_state_bytes`].
    state_bytes: usize,
    /// The row's `lastUpdatedStamp` (milliseconds) as this server last read or wrote it; a row with another was written
    /// by another server since, and [`tick`] merges it. `None` when not known, which only costs a read.
    stamp: Option<i64>,
}

impl Room {
    /// It was changed just now.
    fn touched(&mut self) {
        self.changed_at = Instant::now();
        self.dirty.get_or_insert(self.changed_at);
    }

    /// No one is in it, and nothing holds it open.
    fn left(&self) -> bool {
        lock(&self.present).members == 0 && self.held_until.is_none_or(|until| until <= Instant::now())
    }

    /// No one who edits is in it: what they wrote is saved, though others still look on.
    fn editors_left(&self) -> bool {
        let present = lock(&self.present);
        present.members <= present.followers && self.held_until.is_none_or(|until| until <= Instant::now())
    }
}

/// Who is in a room and what each may do, under a lock of its own that is only ever held for a moment: a socket asks it
/// for each frame, while the room itself may be held over the check of a large update or a write. One who holds it
/// takes no room's lock and not that of [`rooms`].
#[derive(Default)]
struct Present {
    members: usize,
    /// Those of the members who only see what the others write ([`follows`]).
    followers: usize,
    /// Each member's access, by user, as last asked.
    grants: HashMap<String, Grant>,
    wiki_space_id: String,
}

/// An open document's room, and who is in it.
#[derive(Clone)]
struct Open {
    room: Arc<Mutex<Room>>,
    present: Arc<Mutex<Present>>,
}

/// Whether a member may change the document, when that was last answered, when to ask again after a check that
/// failed, and how many clients of the user are in the room.
#[derive(Clone)]
struct Grant {
    meeting: Option<Meeting>,
    writer: String,
    name: String,
    can_edit: bool,
    checked: Instant,
    retry_at: Instant,
    failures: u32,
    clients: usize,
    /// Asked again at the next tick, whatever the answer's age ([`recheck_meeting`]).
    nudged: bool,
}

/// The open rooms. One who holds this waits for no room: a room is locked first, or after this is let go.
fn rooms() -> &'static Mutex<HashMap<String, Open>> {
    static ROOMS: OnceLock<Mutex<HashMap<String, Open>>> = OnceLock::new();
    ROOMS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn events() -> &'static Mutex<Vec<Event>> {
    static EVENTS: OnceLock<Mutex<Vec<Event>>> = OnceLock::new();
    EVENTS.get_or_init(|| Mutex::new(Vec::new()))
}

fn room_of(key: &str) -> Option<Arc<Mutex<Room>>> {
    lock(rooms()).get(key).map(|open| Arc::clone(&open.room))
}

fn present_in(key: &str) -> Option<Arc<Mutex<Present>>> {
    lock(rooms()).get(key).map(|open| Arc::clone(&open.present))
}

/// The events since the last call, for the host to send.
pub fn take_events() -> Vec<Event> {
    std::mem::take(&mut *lock(events()))
}

fn text_hash(text: &str) -> String {
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn call_internal(name: &str, parameters: &[(&str, Value)]) -> Result<BTreeMap<String, Value>, Error> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let options = CallOptions {
        disable_authz: true,
        ..Default::default()
    };
    let result = sync_checked(name, &parameters, &options);
    ExecutionContext::with_current(|ec| ec.message().clear_errors());
    result
}

fn text(map: &BTreeMap<String, Value>, key: &str) -> String {
    map.get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
}

fn flag(map: &BTreeMap<String, Value>, key: &str) -> bool {
    map.get(key)
        .is_some_and(|value| matches!(value, Value::Bool(true)) || to_plain_string(value) == "true")
}

/// The wiki page id of a document key.
fn wiki_page_id(key: &str) -> Result<&str, Refusal> {
    key.strip_prefix("WikiPage:")
        .filter(|id| {
            !id.is_empty()
                && id
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' || ch == '.')
        })
        .ok_or_else(|| Refusal::new(404, format!("{key} is not a document that is co-edited")))
}

/// Refuse a change of an open document where nothing may be changed (an agent's read, a preview): it is in memory, so no
/// entity write would refuse it. A tool that changes one document changes that one.
pub(crate) fn check_live(key: &str) -> Result<(), Refusal> {
    let name = match wiki_page_id(key) {
        Ok(page_id) => ("wikiPageId", page_id),
        Err(_) => ("documentKey", key),
    };
    fence::check_live(&[name]).map_err(|refused| Refusal::new(403, refused.message()))
}

/// The user's access to the page.
struct Access {
    can_view: bool,
    can_edit: bool,
    /// The space keeps its pages on database files.
    on_database: bool,
}

/// What [`access`] answers in a test in place of the wiki's: `Some` answers that, `None` asks the wiki.
#[cfg(test)]
static ACCESS_FOR_TEST: Mutex<Option<Result<(bool, bool), u16>>> = Mutex::new(None);

fn access(page_id: &str, user_id: &str) -> Result<Access, Refusal> {
    #[cfg(test)]
    if let Some(answer) = *lock(&ACCESS_FOR_TEST) {
        return match answer {
            Ok((can_view, can_edit)) => Ok(Access {
                can_view,
                can_edit,
                on_database: true,
            }),
            Err(code) => Err(Refusal::new(code, "the access check failed")),
        };
    }
    let out = call_internal(
        "org.moqui.resource.WikiServices.get#WikiPageAccess",
        &[
            ("wikiPageId", Value::string(page_id)),
            ("userId", Value::string(user_id)),
        ],
    )
    .map_err(|err| Refusal::new(404, err.message()))?;
    Ok(Access {
        can_view: flag(&out, "canView"),
        can_edit: flag(&out, "canUpdate") && !flag(&out, "readOnly"),
        on_database: text(&out, "storage") == "db",
    })
}

/// Have the next find of what a page and its file are kept in read the database. A transaction with a cache answers a find by the
/// whole key from the row it read before, which another may have written since; its own writes stay.
fn forget_pages_read() -> Result<(), Error> {
    let facade = entity()?;
    moqui_core::entity::cache::forget_frame_reads(&facade, "moqui.resource.wiki.WikiPage");
    facade.forget_files_read();
    Ok(())
}

/// The text of a page's file as it is now, empty when there is none, and the version that is.
pub(crate) fn file_now(location: &str) -> Result<(String, Option<String>), Refusal> {
    forget_pages_read()?;
    let read = ExecutionContext::with_current(|ec| {
        let _authz = ec.disable_authz();
        let resources = ec.factory().resource();
        let file = resources.get(location)?;
        // one that is there and cannot be read is not an empty page
        let text = if file.try_exists()? && file.is_file() {
            file.read_text()?
        } else {
            String::new()
        };
        let version = resources.current_version(location).ok().flatten();
        Ok::<_, Error>((text, version.map(|version| version.version_name)))
    });
    let read = read.ok_or_else(|| Refusal::new(500, "no execution context"))?;
    read.map_err(|err| Refusal::new(500, format!("the page's file is not read: {}", err.message())))
}

/// The page, its text and the version it is at.
fn read_page(page_id: &str, on_database: bool) -> Result<(WikiTarget, String, Option<String>), Refusal> {
    forget_pages_read()?;
    let info = call_internal(
        "org.moqui.resource.WikiServices.get#WikiPageInfoById",
        &[("wikiPageId", Value::string(page_id))],
    )
    .map_err(|err| Refusal::new(404, err.message()))?;
    let location = text(&info, "pageLocation");
    let (page_text, version) = file_now(&location)?;
    let target = WikiTarget {
        codec: if location.ends_with(".excalidraw") {
            Codec::Board
        } else {
            Codec::Markdown
        },
        markdown: location.ends_with(".md") || location.ends_with(".markdown"),
        wiki_space_id: text(&info, "wikiSpaceId"),
        wiki_page_id: page_id.to_string(),
        on_database,
    };
    Ok((target, page_text, version))
}

fn entity() -> Result<moqui_core::entity::EntityFacade, Error> {
    ExecutionContext::with_current(|ec| ec.factory().entity())
        .flatten()
        .ok_or_else(|| Error::new("no entity facade"))
}

/// The document's row as the database has it, past what this transaction read of it before.
fn stored(key: &str) -> Result<Option<moqui_core::entity::EntityValue>, Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    Ok(entity()?
        .find(COLLAB_DOCUMENT)?
        .eq("documentKey", Value::string(key))
        .stored()
        .one()?)
}

/// Whose a change is that is made on this thread for `user_id`: an agent's are told from its user's own, by a tool of a screen
/// ([`agent_tools::editor_key`]) as by a call of an agent of another program, which has no screen.
fn editor_of(user_id: &str) -> String {
    if ExecutionContext::with_current(ExecutionContext::agent_origin)
        .flatten()
        .is_some()
    {
        format!("{ASSIST_EDITOR}{user_id}")
    } else {
        agent_tools::editor_key(user_id)
    }
}

/// The user an editor is, or changes the document for.
fn user_of(editor: &str) -> &str {
    editor.strip_prefix(ASSIST_EDITOR).unwrap_or(editor)
}

/// The editor of a `CollabDocumentEditor` row.
fn row_editor(row: &moqui_core::entity::EntityValue) -> String {
    let user_id = row.get("userId").map(to_plain_string).unwrap_or_default();
    match row.get("byAssist").map(to_plain_string).as_deref() {
        Some("Y") if !user_id.is_empty() => format!("{ASSIST_EDITOR}{user_id}"),
        _ => user_id,
    }
}

/// The editors whose changes to the document are in no version yet: its `CollabDocumentEditor` rows.
fn editors_of(facade: &moqui_core::entity::EntityFacade, key: &str) -> Result<BTreeSet<String>, Error> {
    Ok(facade
        .find(COLLAB_EDITOR)?
        .eq("documentKey", Value::string(key))
        .stored()
        .list()?
        .iter()
        .map(row_editor)
        .filter(|editor| !editor.is_empty())
        .collect())
}

/// [`editors_of`] the stored document, as the framework reads it.
fn stored_editors(key: &str) -> Result<BTreeSet<String>, Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    editors_of(&entity()?, key)
}

/// Make the document's editor rows `unsaved`: the new ones created, and the ones no longer in it deleted unless `more`,
/// when they are those of another server's editors.
fn write_editors(
    facade: &moqui_core::entity::EntityFacade,
    key: &str,
    unsaved: &BTreeSet<String>,
    more: bool,
) -> Result<(), Error> {
    let rows = facade
        .find(COLLAB_EDITOR)?
        .eq("documentKey", Value::string(key))
        .list()?;
    let mut present = BTreeSet::new();
    for row in rows.iter() {
        let editor = row_editor(row);
        if unsaved.contains(&editor) {
            present.insert(editor);
        } else if !more {
            row.delete(facade)?;
        }
    }
    for editor in unsaved.difference(&present) {
        let mut row = facade.make_value(COLLAB_EDITOR)?;
        row.set("documentKey", Value::string(key));
        row.set("userId", Value::string(user_of(editor)));
        row.set(
            "byAssist",
            Value::string(if editor.starts_with(ASSIST_EDITOR) { "Y" } else { "N" }),
        );
        row.create(facade)?;
    }
    Ok(())
}

/// Note in `row` that the document is the same as the page's `text`, at `version`: by its hash, and as the text itself, from
/// which a change of the file is told ([`page::take_outside`]).
fn set_base(row: &mut moqui_core::entity::EntityValue, codec: Codec, text: &str, version: Option<&str>) {
    row.set("baseTextHash", Value::string(text_hash(text)));
    // a board is not merged by its text
    if matches!(codec, Codec::Markdown) {
        row.set("baseText", Value::string(text));
    }
    if let Some(version) = version {
        row.set("baseVersionName", Value::string(version));
    }
}

fn bytes_of(row: &moqui_core::entity::EntityValue, field: &str) -> Vec<u8> {
    match row.get(field) {
        Some(Value::Bytes(bytes)) => bytes.clone(),
        _ => Vec::new(),
    }
}

fn now_value() -> Value {
    moqui_core::user::now_value()
}

/// A row's `lastUpdatedStamp` in milliseconds.
fn stamp_of(row: &moqui_core::entity::EntityValue) -> Option<i64> {
    match row.get("lastUpdatedStamp") {
        Some(Value::Timestamp(stamp)) => Some(stamp.as_millisecond()),
        _ => None,
    }
}

/// Merge a state of `doc`'s own kind into it (a board's copy of itself). One that is not one is logged and left out.
fn merge_into(key: &str, codec: Codec, doc: &Doc, state: &[u8]) {
    let mut nesting = nesting::Nesting::for_room(key);
    let _ = merge_checked(key, codec, (doc, &mut nesting), state);
}

/// Merge a stored state into a document that nobody has open, held to the same roots, kinds, clocks and depth as an update
/// (SEC-TLS-118). An error when the state was refused or not applied, which is logged.
fn merge_checked(
    key: &str,
    codec: Codec,
    (doc, nesting): (&Doc, &mut nesting::Nesting),
    state: &[u8],
) -> Result<(), ()> {
    merge_taken(key, codec, (doc, nesting), state, &mut Vec::new())
}

/// [`merge_checked`] into a room's document. In `taken` what the document lacked, for its clients: what others wrote and what
/// they took out, also of a state that was applied in part. Empty when it had it all.
fn merge_taken(
    key: &str,
    codec: Codec,
    (doc, nesting): (&Doc, &mut nesting::Nesting),
    state: &[u8],
    taken: &mut Vec<u8>,
) -> Result<(), ()> {
    if state.is_empty() {
        return Ok(());
    }
    nesting
        .check_server(doc, codec.shape(), state)
        .and_then(|checked| nesting.apply_taken(doc, checked, taken))
        .map_err(|(_, why)| tracing::error!("co-edited {key}: its stored state is refused and not merged: {why}"))
}

/// What another server stored: merged into the room, and what the room lacked queued for its clients.
fn merge_stored(key: &str, room: &mut Room, row: &moqui_core::entity::EntityValue) {
    room.board_candidate = None;
    let codec = room.target.codec;
    let mut merged = Vec::new();
    let state = bytes_of(row, "stateData");
    // one that is refused is logged, and the clients have what the room took of it
    let _ = merge_taken(key, codec, (&room.doc, &mut room.nesting), &state, &mut merged);
    tell_taken(key, merged);
    room.stamp = stamp_of(row);
}

/// Rows read in one query by [`refresh`].
const REFRESH_CHUNK: usize = 500;

/// Merge into the open rooms what other servers stored since this one last read or wrote their rows: the stamps of
/// all of them in one query, then the state of those another server wrote (HL-018). A chunk that cannot be read is
/// logged and the others go on.
fn refresh(open: &[(String, Arc<Mutex<Room>>)]) {
    let facade = match entity() {
        Ok(facade) => facade,
        Err(err) => return tracing::error!("co-editing: the stored documents were not read: {}", err.message()),
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    for chunk in open.chunks(REFRESH_CHUNK) {
        if let Err(err) = refresh_chunk(&facade, chunk) {
            tracing::error!("co-editing: the stored documents were not read: {}", err.message());
        }
    }
}

fn refresh_chunk(facade: &moqui_core::entity::EntityFacade, open: &[(String, Arc<Mutex<Room>>)]) -> Result<(), Error> {
    let by_key: HashMap<&str, &Arc<Mutex<Room>>> = open.iter().map(|(key, room)| (key.as_str(), room)).collect();
    let keys = open.iter().map(|(key, _)| Value::string(key)).collect();
    let stamps = facade
        .find(COLLAB_DOCUMENT)?
        .condition(Condition::is_in("documentKey", keys))
        .select_field("documentKey,lastUpdatedStamp")
        .list()?;
    let present: BTreeSet<String> = stamps
        .iter()
        .filter_map(|row| row.get("documentKey").map(to_plain_string))
        .collect();
    for (key, room) in open.iter().filter(|(key, _)| !present.contains(key)) {
        // The page was deleted on this node or elsewhere. A new join may already
        // have loaded a replacement, so retire only the room in this snapshot.
        let mut all = lock(rooms());
        if all.get(key).is_some_and(|current| Arc::ptr_eq(&current.room, room)) {
            all.remove(key);
            drop(all);
            let present = Arc::clone(&lock(room).present);
            for user_id in lock(&present).grants.keys() {
                lock(events()).push(Event::Revoked {
                    document_key: key.clone(),
                    user_id: user_id.clone(),
                });
            }
        }
    }
    let changed: Vec<Value> = stamps
        .iter()
        .filter(|row| {
            let key = row.get("documentKey").map(to_plain_string).unwrap_or_default();
            by_key
                .get(key.as_str())
                .is_some_and(|room| lock(room).stamp != stamp_of(row))
        })
        .filter_map(|row| row.get("documentKey").cloned())
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    let rows = facade
        .find(COLLAB_DOCUMENT)?
        .condition(Condition::is_in("documentKey", changed))
        .select_field("documentKey,stateData,lastUpdatedStamp")
        .list()?;
    for row in rows.iter() {
        let key = row.get("documentKey").map(to_plain_string).unwrap_or_default();
        if let Some(room) = by_key.get(key.as_str()) {
            merge_stored(&key, &mut lock(room), row);
        }
    }
    Ok(())
}

/// A document as it is kept: its stored state, or its page's text.
struct Kept {
    target: WikiTarget,
    doc: Doc,
    nesting: nesting::Nesting,
    unsaved: BTreeSet<String>,
    meeting_names: BTreeSet<String>,
    /// Read from the page's text: its row is not there, or has another text's state.
    seeded: bool,
    /// The page's text was changed outside co-editing since the row's state: that state is there, and `doc` is what it becomes
    /// ([`page::adopt`]).
    outside: bool,
    stored: bool,
    stamp: Option<i64>,
    text: String,
    version: Option<String>,
}

/// Read a document from its row, or from the page's text. Nothing is written.
fn kept(key: &str, page_id: &str, on_database: bool) -> Result<Kept, Refusal> {
    // the row first: the document of a version made between the two is read as changed by that version, and taken again
    let row = stored(key)?;
    let (target, page_text, version) = read_page(page_id, on_database)?;
    let mut doc = Doc::new();
    let mut nesting = nesting::Nesting::for_room(key);
    let mut unsaved = BTreeSet::new();
    let mut meeting_names = BTreeSet::new();
    let mut seed = true;
    let mut outside = false;
    if let Some(row) = &row {
        let editors = stored_editors(key)?;
        let same_text = page::has_text(row, &page_text);
        // another server may have the page open with the row's state: a new document of the text would say it all twice there
        if same_text || target.markdown || !editors.is_empty() {
            if !same_text && !target.markdown {
                tracing::warn!("co-edited {key}: it changed outside co-editing while changes were open; the co-edited one is kept and its next save writes over the change, which stays in the page's history");
            }
            let state = bytes_of(row, "stateData");
            // a state stored before its updates were checked (SEC-TLS-118) may nest types past the bound, which a
            // delete would overflow the stack on: it is checked as an update, and one refused is not opened
            if !state.is_empty() {
                let read = nesting
                    .check_server(&doc, target.codec.shape(), &state)
                    .and_then(|checked| nesting.apply(&doc, checked));
                match read {
                    Ok(()) => {
                        seed = false;
                        if target.markdown {
                            match page::take_outside(&doc, row, &page_text, !editors.is_empty()) {
                                Ok(taken) => outside = taken,
                                // it opens as it was, so that it can be made shorter
                                Err(refusal) => tracing::error!(
                                    "co-edited {key}: a change of the page outside co-editing is not in it: {}",
                                    refusal.message
                                ),
                            }
                        }
                        unsaved = editors;
                        meeting_names = row
                            .get("meetingEditorNames")
                            .and_then(|v| serde_json::from_str(&to_plain_string(v)).ok())
                            .unwrap_or_default();
                    }
                    Err((_, why)) => {
                        tracing::error!(
                            "co-edited {key}: its stored state is refused ({why}), the page's text is read again"
                        );
                        // nothing of a state that was applied in part stays below the page's text
                        doc = Doc::new();
                        nesting = nesting::Nesting::for_room(key);
                    }
                }
            }
        }
    }
    if seed {
        target.codec.seed(&doc, &page_text)?;
    }
    Ok(Kept {
        target,
        doc,
        nesting,
        unsaved,
        meeting_names,
        seeded: seed,
        outside,
        stored: row.is_some(),
        stamp: row.as_ref().and_then(stamp_of),
        text: page_text,
        version,
    })
}

/// How often a document is read again because its page was written while it was read.
const LOAD_ROUNDS: usize = 5;

/// The room of a document, loaded from its row or seeded from the page's text.
fn load(key: &str, page_id: &str, on_database: bool) -> Result<Arc<Mutex<Room>>, Refusal> {
    for _ in 0..LOAD_ROUNDS {
        if let Some(room) = load_once(key, page_id, on_database)? {
            return Ok(room);
        }
    }
    Err(Refusal::new(409, "the page is changing just now: try again"))
}

/// [`load`], or None when the page or its document was written meanwhile, or another loaded it.
fn load_once(key: &str, page_id: &str, on_database: bool) -> Result<Option<Arc<Mutex<Room>>>, Refusal> {
    // one that closed is loaded again
    if let Some(room) = open_room(key) {
        return Ok(Some(room));
    }
    let Kept {
        target,
        doc,
        mut nesting,
        unsaved,
        meeting_names,
        seeded,
        outside,
        stored,
        mut stamp,
        text,
        version,
    } = kept(key, page_id, on_database)?;
    #[cfg(test)]
    meanwhile("loading");
    if outside {
        if page::adopt(key, page_id, on_database)? {
            return Ok(None);
        }
        return Err(Refusal::new(409, "the page is changing just now: try again"));
    }
    if seeded {
        let writes = Writes {
            stored: if stored { Stored::Replace } else { Stored::Insert },
            known: None,
            base: Some((&text, version.as_deref())),
            unsaved: &unsaved,
            meeting_names: &meeting_names,
            last_editor: None,
            edit: None,
        };
        // nobody has this document yet, so it takes nothing of the row that anyone is to be told
        let written = holding_page(key, || {
            write_held(key, (target.codec, &doc, &mut nesting), writes, &mut Vec::new())
        })?;
        if written.adopt_existing {
            // Another node seeded the document while this join read its wiki page.
            // Its Yjs item ids are already authoritative for other editors.
            return Ok(None);
        }
        stamp = written.stamp;
    }
    let state_bytes = doc.transact().encode_state_as_update_v1(&StateVector::default()).len();
    let present = Arc::new(Mutex::new(Present {
        wiki_space_id: target.wiki_space_id.clone(),
        ..Present::default()
    }));
    let board = matches!(target.codec, Codec::Board);
    let room = Arc::new(Mutex::new(Room {
        saving: Arc::default(),
        doc,
        board_candidate: None,
        nesting,
        target,
        dirty: None,
        changed_at: Instant::now(),
        unsaved,
        meeting_names,
        last_editor: None,
        present: Arc::clone(&present),
        held_until: None,
        closed: false,
        save_failed_at: None,
        state_bytes,
        stamp,
    }));
    // who finds it from here on waits until it is known to be the page's
    let mut loaded = lock(&room);
    {
        let mut all = lock(rooms());
        // another join may have loaded it meanwhile: the first is kept, but it may still be compared with its page and closed,
        // so it is waited for as any that is found
        if all.contains_key(key) {
            return Ok(None);
        }
        let room = Arc::clone(&room);
        all.insert(key.to_string(), Open { room, present });
    }
    if board {
        // a write of the board that saw no room here may not be committed yet; the next one finds this room, and is refused
        // (page::before_board_write). The room is held while the page is waited for, against the order of [`write_room`]: nobody
        // comes there with a room before they had it once, which they have only after this
        let same = board_is(page_id, on_database, &text);
        if !matches!(same, Ok(true)) {
            loaded.closed = true;
            lock(rooms()).remove(key);
            return same.map(|_| None);
        }
    }
    drop(loaded);
    Ok(Some(room))
}

/// Whether the board of `page_id` has the scene `text`, read when no transaction that writes the page is open any more.
fn board_is(page_id: &str, on_database: bool, text: &str) -> Result<bool, Refusal> {
    let facade = entity()?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let tx = facade.transactions_for(COLLAB_DOCUMENT).map_err(Error::from)?;
    tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
        let page = facade
            .find("moqui.resource.wiki.WikiPage")?
            .eq("wikiPageId", Value::string(page_id));
        page.for_update(true).one()?;
        Ok(read_page(page_id, on_database).map(|(_, now, _)| now == text))
    })
    .map_err(Error::from)?
}

/// How a row's stored state is taken.
#[derive(Clone, Copy, PartialEq)]
enum Stored {
    /// Seed only if another server has not created the document in the meantime.
    Insert,
    /// Merged into the document, so what another server wrote of it is kept.
    Merge,
    /// Merged after a version save, recording its timestamp in the checkpoint transaction.
    Save,
    /// Replaced: the document was seeded again from its record's text.
    Replace,
}

/// What [`write_held`] did: the stamp it wrote.
struct Written {
    adopt_existing: bool,
    stamp: Option<i64>,
    /// The size of the state written.
    state_bytes: usize,
}

/// A change of the document made while its row is held, once what the row has is merged: false when it made none, and
/// nothing is written.
type Edit<'a> = &'a mut dyn FnMut(&Doc, &mut nesting::Nesting) -> bool;

/// What [`write_held`] writes of a document.
struct Writes<'a> {
    stored: Stored,
    /// The stamp of the row this server last read or wrote.
    known: Option<i64>,
    /// The page's text that the document is the same as, and its version.
    base: Option<(&'a str, Option<&'a str>)>,
    unsaved: &'a BTreeSet<String>,
    meeting_names: &'a BTreeSet<String>,
    last_editor: Option<&'a str>,
    edit: Option<Edit<'a>>,
}

/// Run `write` in a transaction of its own that holds the page of `key`.
fn holding_page<T>(key: &str, write: impl FnOnce() -> Result<T, moqui_lib::error::Error>) -> Result<T, Error> {
    let facade = entity()?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let tx = facade.transactions_for(COLLAB_DOCUMENT)?;
    tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
        let page_id = key.strip_prefix("WikiPage:").unwrap_or_default();
        let page = facade
            .find("moqui.resource.wiki.WikiPage")?
            .eq("wikiPageId", Value::string(page_id));
        if page.for_update(true).one()?.is_none() {
            return Err(moqui_lib::error::Error::new("the co-edited page was removed"));
        }
        write()
    })
    .map_err(Error::from)
}

/// The room that [`write_room`] came to, still held.
type Held<'r> = Option<moqui_lib::sync::MutexGuard<'r, Room>>;

/// Write the open document of `key` with `write` ([`write_held`]), which is given the room once the page is held. The page
/// first and the room after it, as a service that writes the page has them ([`page::before_write`]): one who waits for the page
/// holds no room, so neither waits for the other, and who types waits for no write of the page. Out: what was written, and the
/// room, still held, for the caller to note that in once it is committed; no room when it was not come to. What was merged stays
/// in the document when the write fails: its clients are told that here, and else by [`wrote`].
fn write_room<'r, T>(
    key: &str,
    room: &'r Mutex<Room>,
    write: impl FnOnce(&mut Room, &mut Vec<u8>) -> Result<T, moqui_lib::error::Error>,
) -> (Held<'r>, Result<(T, Vec<u8>), Error>) {
    let mut held: Held<'r> = None;
    let mut merged = Vec::new();
    let written = holding_page(key, || write(held.insert(lock(room)), &mut merged));
    let written = match written {
        Ok(written) => Ok((written, merged)),
        Err(err) => {
            tell_taken(key, merged);
            Err(err)
        }
    };
    (held, written)
}

/// Write the document's state and snapshot, and what else `writes` says, while its page is held ([`holding_page`]). In `merged`
/// what the document took of the row.
fn write_held(
    key: &str,
    (codec, doc, nesting): (Codec, &Doc, &mut nesting::Nesting),
    writes: Writes<'_>,
    merged: &mut Vec<u8>,
) -> Result<Written, moqui_lib::error::Error> {
    let Writes {
        stored,
        known,
        base,
        unsaved,
        meeting_names,
        last_editor,
        mut edit,
    } = writes;
    let facade = entity()?;
    let snapshot_of = |doc: &Doc| match codec.search_text(doc) {
        Ok(text) => Value::string(text),
        // the state is kept, so nothing written is lost, and a save says the same to who asks for it
        Err(why) => {
            tracing::warn!("co-edited {key}: stored without its text: {why}");
            Value::Null
        }
    };
    // with an edit to make, after that
    let mut snapshot = edit.as_ref().map_or_else(|| snapshot_of(doc), |_| Value::Null);
    let existing = facade
        .find(COLLAB_DOCUMENT)?
        .eq("documentKey", Value::string(key))
        .for_update(true)
        .one()?;
    if stored == Stored::Insert && existing.is_some() {
        return Ok(Written {
            adopt_existing: true,
            stamp: None,
            state_bytes: 0,
        });
    }
    let merge = matches!(stored, Stored::Merge | Stored::Save);
    if merge && existing.is_none() {
        return Err(moqui_lib::error::Error::new("the co-edited document was removed"));
    }
    if let Some(row) = existing.as_ref().filter(|_| merge) {
        // another server's edits: into this document too, so nothing either wrote is lost
        let state = bytes_of(row, "stateData");
        let _ = merge_taken(key, codec, (doc, &mut *nesting), &state, merged);
        if edit.is_none() && (known.is_none() || stamp_of(row) != known) {
            snapshot = snapshot_of(doc);
        }
        if let Some(edit) = &mut edit {
            if !edit(doc, &mut *nesting) {
                return Ok(Written {
                    adopt_existing: false,
                    stamp: stamp_of(row),
                    state_bytes: doc.transact().encode_state_as_update_v1(&StateVector::default()).len(),
                });
            }
            snapshot = snapshot_of(doc);
        }
    }
    // the stamp the write gets: when this transaction began, as the entity facade sets it
    let stamp = facade
        .transactions_for(COLLAB_DOCUMENT)?
        .start_time_millis()
        .filter(|millis| *millis > 0);
    let state = doc.transact().encode_state_as_update_v1(&StateVector::default());
    let state_bytes = state.len();
    // a compacted row has no state but is there (compact_row)
    let creating = existing.is_none();
    let mut row = match existing {
        Some(row) => row,
        None => {
            let mut row = facade.make_value(COLLAB_DOCUMENT)?;
            row.set("documentKey", Value::string(key));
            row.set("createdDate", now_value());
            row
        }
    };
    row.set("stateData", Value::Bytes(state));
    row.set("snapshotText", std::mem::replace(&mut snapshot, Value::Null));
    if stored == Stored::Save {
        row.set("lastSaveDate", now_value());
    }
    if let Some((text, version)) = base {
        set_base(&mut row, codec, text, version);
    }
    row.set(
        "meetingEditorNames",
        if meeting_names.is_empty() {
            Value::Null
        } else {
            Value::string(serde_json::json!(meeting_names).to_string())
        },
    );
    if let Some(editor) = last_editor {
        row.set("lastChangeUserId", Value::string(user_of(editor)));
        row.set("lastChangeDate", now_value());
    }
    if creating {
        row.create(&facade)?;
    } else {
        row.update(&facade)?;
    }
    write_editors(&facade, key, unsaved, stored == Stored::Merge)?;
    Ok(Written {
        adopt_existing: false,
        stamp,
        state_bytes,
    })
}

/// Note what [`write_room`] did in the room: its stamp, and the merged update for the room's clients.
fn wrote(key: &str, room: &mut Room, (written, merged): (Written, Vec<u8>)) {
    room.stamp = written.stamp;
    room.state_bytes = written.state_bytes;
    tell_taken(key, merged);
}

/// An error unless the current user may view the document.
pub fn check_view(key: &str) -> Result<(), Refusal> {
    if text::is_key(key) {
        return Err(Refusal::new(
            404,
            format!("{key} is a co-edited file: its editors join it"),
        ));
    }
    let page_id = wiki_page_id(key)?;
    let user_id = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    if access(page_id, &user_id)?.can_view {
        Ok(())
    } else {
        Err(Refusal::new(404, format!("{key} not found")))
    }
}

/// A client joins a document as `user_id`: the access check, the room, the update the client's state vector lacks.
/// Runs on a request worker in a fresh context.
pub fn join(key: &str, user_id: &str, client_state_vector: &[u8]) -> Result<Joined, Refusal> {
    join_scoped(key, user_id, client_state_vector, None)
}

pub fn join_scoped(
    key: &str,
    user_id: &str,
    client_state_vector: &[u8],
    meeting: Option<Meeting>,
) -> Result<Joined, Refusal> {
    if text::is_key(key) {
        // a file is co-edited by its writers, never from a meeting
        if meeting.is_some() {
            return Err(Refusal::new(404, "board not found"));
        }
        return text::join(key, user_id, client_state_vector);
    }
    let page_id = wiki_page_id(key)?;
    let key_of_actor = meeting.as_ref().map_or_else(|| user_id.to_string(), Meeting::key);
    let (
        Access {
            can_view,
            can_edit,
            on_database,
        },
        writer,
        name,
    ) = if let Some(scope) = &meeting {
        scope.grant(page_id)?
    } else {
        (access(page_id, user_id)?, user_id.to_string(), names::public(user_id))
    };
    if !can_view {
        return Err(Refusal::new(404, format!("{key} not found")));
    }
    // the client's state vector first: a refused join is no member, which no leave would ever take away (SEC-TLS-111)
    let vector = if client_state_vector.is_empty() {
        StateVector::default()
    } else {
        StateVector::decode_v1(client_state_vector)
            .map_err(|err| Refusal::new(400, format!("not a Yjs state vector: {err}")))?
    };
    loop {
        let room = load(key, page_id, on_database)?;
        let room = lock(&room);
        // one the tick closed between the load and the lock is loaded again, or the member would be in no room
        if room.closed {
            continue;
        }
        if meeting.is_some() && !matches!(room.target.codec, Codec::Board) {
            return Err(Refusal::new(404, "board not found"));
        }
        let mut present = lock(&room.present);
        present.members += 1;
        let now = Instant::now();
        let clients = present.grants.get(&key_of_actor).map_or(0, |grant| grant.clients) + 1;
        present.grants.insert(
            key_of_actor,
            Grant {
                meeting,
                writer,
                name: name.clone(),
                can_edit,
                checked: now,
                retry_at: now,
                failures: 0,
                clients,
                nudged: false,
            },
        );
        drop(present);
        let txn = room.doc.transact();
        let update = txn.encode_state_as_update_v1(&vector);
        let state_vector = txn.state_vector().encode_v1();
        drop(txn);
        return Ok(Joined {
            can_edit,
            update,
            state_vector,
            user_name: name,
            seed: None,
            base_hash: None,
        });
    }
}

/// What was written in the open document since `state_vector` ([`Joined::state_vector`]); none when nothing was. A client
/// gets the updates of others from when it is on the host's list: what came between its join and that is asked for here.
#[must_use]
pub fn written_since(key: &str, state_vector: &[u8]) -> Option<Vec<u8>> {
    if text::is_key(key) {
        return text::written_since(key, state_vector);
    }
    let room = room_of(key)?;
    let room = lock(&room);
    written_in(&room.doc, state_vector)
}

/// What `doc` has that a document at `state_vector` lacks; none when that is nothing.
fn written_in(doc: &Doc, state_vector: &[u8]) -> Option<Vec<u8>> {
    let vector = StateVector::decode_v1(state_vector).ok()?;
    let update = doc.transact().encode_state_as_update_v1(&vector);
    // one with no block and nothing deleted is two bytes
    (update.len() > 2).then_some(update)
}

/// A user's name in full, for the note of a version.
fn user_name(user_id: &str) -> String {
    let row = ExecutionContext::with_current(|ec| {
        let _authz = ec.disable_authz();
        ec.factory()
            .entity()?
            .find("moqui.security.UserAccount")
            .ok()?
            .eq("userId", Value::string(user_id))
            .one()
            .ok()
            .flatten()
    })
    .flatten();
    row.and_then(|row| {
        row.get("userFullName")
            .or_else(|| row.get("username"))
            .map(to_plain_string)
    })
    .filter(|name| !name.is_empty())
    .unwrap_or_else(|| user_id.to_string())
}

/// An editor's name for a version's note: an agent's changes are named as such, beside their user.
fn editor_name(editor: &str) -> String {
    let name = user_name(user_of(editor));
    if editor.starts_with(ASSIST_EDITOR) {
        format!("Assist for {name}")
    } else {
        name
    }
}

/// An update from an editor of the document; refused when the user did not join it or may not change it. Answers the
/// update as the room encodes what it took, for the other editors: empty when it held all of it.
pub fn apply(key: &str, user_id: &str, update: &[u8]) -> Result<Vec<u8>, Refusal> {
    check_live(key)?;
    if text::is_key(key) {
        return text::apply(key, user_id, update);
    }
    let room = room_of(key).ok_or_else(|| Refusal::new(409, format!("{key} is not open here: join it first")))?;
    let mut room = lock(&room);
    let grant = lock(&room.present).grants.get(user_id).cloned();
    let grant = match grant {
        Some(grant) if grant.checked.elapsed() > ACCESS_STALE => {
            return Err(Refusal::new(403, "your access to this page could not be checked again"))
        }
        Some(grant) if grant.can_edit => grant,
        Some(_) => return Err(Refusal::new(403, "you may view this page and not change it")),
        None => return Err(Refusal::new(409, format!("{key} is not open here: join it first"))),
    };
    match change(key, &mut room, update) {
        Err((refusal, false)) => Err(refusal),
        // it held all of it, as when a client joins again and sends what it has: no one wrote anything
        Ok((taken, false)) => Ok(taken),
        // the part that went in is the editor's, and in the next version
        applied => {
            if grant.meeting.is_some() {
                room.meeting_names.insert(grant.name);
            }
            room.unsaved.insert(grant.writer.clone());
            room.last_editor = Some(grant.writer);
            fence::note_live_change();
            applied.map(|(taken, _)| taken).map_err(|(refusal, _)| refusal)
        }
    }
}

/// Apply `update` to the room once it is checked: within the size limits, of the document's own roots, kinds and depth,
/// and of what a board may hold. Answers what the document took of it ([`nesting::Nesting::apply_taken`]). A refusal by
/// these checks changes nothing; one of yrs after them may have taken a part, which the document's editors are told. The
/// second of the answer, and of the error, says whether the document has more now than before.
fn change(key: &str, room: &mut Room, update: &[u8]) -> Result<(Vec<u8>, bool), (Refusal, bool)> {
    let checked = check_change(room, update).map_err(|refusal| (refusal, false))?;
    let Room { doc, nesting, .. } = &mut *room;
    let mut taken = Vec::new();
    let waited = nesting::waiting(doc);
    let applied = nesting.apply_taken(doc, checked, &mut taken);
    // counted also when nothing shows of it yet ([`nesting::waiting`])
    let more = !taken.is_empty() || nesting::waiting(doc) != waited;
    if more {
        room.state_bytes = room.state_bytes.saturating_add(update.len());
        room.touched();
    }
    match applied {
        Ok(()) => Ok((taken, more)),
        Err((status, why)) => {
            tell_taken(key, taken);
            Err((Refusal::new(status, why), more))
        }
    }
}

/// `update` checked for [`change`].
fn check_change<'a>(room: &mut Room, update: &'a [u8]) -> Result<nesting::Checked<'a>, Refusal> {
    // the whole state is held in memory and written again at each flush: bounded (SEC-TLS-113)
    let max = match room.target.codec {
        Codec::Markdown => max_state_bytes(),
        Codec::Board => {
            if update.len() > board::limit("board@max-update-bytes", 1 << 20) {
                return Err(Refusal::new(413, "board update exceeds the size limit"));
            }
            board::limit("board@max-document-bytes", 20 << 20)
        }
    };
    if room.state_bytes.saturating_add(update.len()) > max {
        return Err(Refusal::new(413, format!("the document is larger than {max} bytes")));
    }
    // its roots and nested types, before anything of it is applied, here or to the board's candidate (SEC-TLS-118)
    let shape = room.target.codec.shape();
    let checked = {
        let Room { doc, nesting, .. } = room;
        nesting
            .check(doc, shape, update)
            .map_err(|(status, why)| Refusal::new(status, why))?
    };
    if matches!(room.target.codec, Codec::Board) {
        let Room {
            doc, board_candidate, ..
        } = room;
        board::validate_update(doc, board_candidate, update)?;
    }
    Ok(checked)
}

/// The document of `key` has `taken` now, which none of its editors sent whole: what others stored, or the part of an update
/// that it stopped in. Every editor is told that, the deletions too, and goes on showing what the server holds.
fn tell_taken(key: &str, taken: Vec<u8>) {
    if !taken.is_empty() {
        lock(events()).push(Event::Update {
            document_key: key.to_string(),
            update: taken,
        });
    }
}

/// Append `markdown` to the page of `key` (`WikiPage:<id>`) while it is open on this server, as `user_id`, who may
/// change it (a capture, plans/archive/Autofill-Tools.md §3.10): written into the document, so the next save keeps it, and
/// its update given to the room's clients ([`Event::Update`]). Answers false when the page is not open here: then the
/// caller writes the page's text, which the next editor to join reads. A page open on another server of a cluster
/// gets it from the row once this one writes it.
///
/// # Errors
///
/// A key that is not a wiki page, no right to change it, or a document that would pass its size limit.
pub fn append(key: &str, user_id: &str, markdown: &str) -> Result<bool, Refusal> {
    let page_id = wiki_page_id(key)?;
    let Some(room) = room_of(key) else {
        return Ok(false);
    };
    if !access(page_id, user_id)?.can_edit {
        return Err(Refusal::new(403, "you may not change this page"));
    }
    check_live(key)?;
    let mut room = lock(&room);
    if room.closed || !matches!(room.target.codec, Codec::Markdown) {
        return Ok(false);
    }
    // a markdown text makes a state of about its size: refused before it is written, as an editor's update is
    if room.state_bytes.saturating_add(markdown.len().saturating_mul(2)) > max_state_bytes() {
        return Err(Refusal::new(
            413,
            format!("the document is larger than {} bytes", max_state_bytes()),
        ));
    }
    let before = room.doc.transact().state_vector();
    markdown::append(&room.doc, markdown);
    let update = room.doc.transact().encode_state_as_update_v1(&before);
    room.state_bytes = room.state_bytes.saturating_add(update.len());
    room.touched();
    let editor = editor_of(user_id);
    room.unsaved.insert(editor.clone());
    room.last_editor = Some(editor);
    drop(room);
    fence::note_live_change();
    tell_watches(key, user_id);
    lock(events()).push(Event::Update {
        document_key: key.to_string(),
        update,
    });
    Ok(true)
}

/// Those who watch the page hear of the edit now, not when a version is saved. An edit of a browser's comes with no context:
/// its socket tells it.
fn tell_watches(key: &str, user_id: &str) {
    if let Ok(facade) = entity() {
        moqui_core::watch::document_changed(&facade, key, user_id);
    }
}

/// The most bytes a co-edited document's state may take: `resource-facade@collab-max-state-bytes`, 8 MiB by default.
fn max_state_bytes() -> usize {
    moqui_core::context::conf_env::setting("resource-facade@collab-max-state-bytes")
        .parse::<usize>()
        .ok()
        .filter(|max| *max > 0)
        .unwrap_or(8 * 1024 * 1024)
}

/// An update another server applied: into this server's room, when it has the document open. That server writes it.
/// Answers what the room took of it, for this server's editors: one it refuses comes with the row, at a later tick.
pub fn apply_remote(key: &str, update: &[u8]) -> Vec<u8> {
    let mut taken = Vec::new();
    if text::is_key(key) {
        text::apply_remote(key, update);
        return taken;
    }
    let Some(room) = room_of(key) else { return taken };
    let mut room = lock(&room);
    room.board_candidate = None;
    // held to the same roots, kinds and depth as an editor's update, so a cluster member does not get past them
    // (SEC-TLS-118)
    let shape = room.target.codec.shape();
    let Room { doc, nesting, .. } = &mut *room;
    let applied = nesting
        .check_server(doc, shape, update)
        .and_then(|checked| nesting.apply_taken(doc, checked, &mut taken));
    if let Err((_, why)) = applied {
        tracing::error!("co-edited {key}: an update from another server is refused: {why}");
    }
    taken
}

/// One more client of the document, or one fewer, only follows what the others write: it keeps nothing from being saved
/// when those who edit have left.
pub fn follows(key: &str, more: bool) {
    if let Some(present) = present_in(key) {
        let mut present = lock(&present);
        present.followers = if more {
            present.followers + 1
        } else {
            present.followers.saturating_sub(1)
        };
    }
}

/// A client left the document. The room is written, saved and closed by the next [`tick`] once no one is in it.
pub fn leave(key: &str) {
    leave_as(key, None);
}

/// A client of `user_id` left the document: the room counts one member fewer, and the user's access answer goes with
/// their last client (SEC-TLS-112).
pub fn leave_as(key: &str, user_id: Option<&str>) {
    if text::is_key(key) {
        return text::leave(key, user_id);
    }
    let Some(present) = present_in(key) else { return };
    let mut present = lock(&present);
    if let Some(user_id) = user_id {
        let last = present.grants.get_mut(user_id).is_some_and(|grant| {
            grant.clients = grant.clients.saturating_sub(1);
            grant.clients == 0
        });
        if last {
            present.grants.remove(user_id);
        }
    }
    present.members = present.members.saturating_sub(1);
}

/// Searchable text of an open document: Markdown, or board text in reading order.
pub fn snapshot(key: &str) -> Option<String> {
    if text::is_key(key) {
        return text::snapshot(key);
    }
    let room = room_of(key)?;
    let room = lock(&room);
    room.target.codec.search_text(&room.doc).ok()
}

/// The keys of the documents open on this server.
pub fn open_documents() -> Vec<String> {
    let mut keys: Vec<String> = lock(rooms()).keys().cloned().collect();
    keys.extend(text::open_keys());
    keys
}

/// How long one [`tick`] goes on writing rooms; those left are first in the next.
const WRITE_SPAN: Duration = Duration::from_secs(5);

/// Write the rooms' state a moment after their edits, save a version of a document on database files that has been
/// left a while, and save and close the rooms no one is in. Each room stands alone: a failure is logged and the others
/// go on. The members' access is asked for every room before any is written, and the writing stops after
/// [`WRITE_SPAN`], so what a large document takes delays no other room's access or, for long, its write. Runs on a
/// request worker in a fresh context every second or two.
pub fn tick() {
    tick_beside(&BTreeSet::new());
}

/// [`tick`] of a member of a cluster, with the documents someone edits on another one: what was written here is stored, and
/// the version of it waits until they have left too, the document open meanwhile. The first server to see that makes it, of
/// what all wrote; the others find nothing more to save.
pub fn tick_beside(edited_elsewhere: &BTreeSet<String>) {
    let mut revoked = Vec::new();
    text::tick(&mut revoked);
    lock(events()).extend(revoked);
    let keys: Vec<(String, Arc<Mutex<Room>>)> = lock(rooms())
        .iter()
        .map(|(key, open)| (key.clone(), Arc::clone(&open.room)))
        .collect();
    if keys.is_empty() {
        return;
    }
    refresh(&keys);
    let open = |key: &str, room: &Arc<Mutex<Room>>| room_of(key).is_some_and(|current| Arc::ptr_eq(&current, room));
    for (key, room) in &keys {
        if open(key, room) {
            recheck_access(key, room);
        }
    }
    // the room the last tick stopped before, whose turn it is
    static NEXT: Mutex<Option<String>> = Mutex::new(None);
    let next = lock(&NEXT).take();
    let first = next.map_or(0, |next| keys.iter().position(|(key, _)| *key == next).unwrap_or(0));
    let started = Instant::now();
    for (key, room) in keys[first..].iter().chain(&keys[..first]) {
        if started.elapsed() > WRITE_SPAN {
            *lock(&NEXT) = Some(key.clone());
            break;
        }
        if !open(key, room) {
            continue;
        }
        if let Err(err) = tick_room(key, room, edited_elsewhere.contains(key)) {
            tracing::error!("co-edited {key}: {}", err.message());
        }
    }
}

/// Ask again the access of each member whose answer is [`ACCESS_RECHECK`] old: a user whose right to change the page
/// was taken away has their updates refused from then on, and one who may no longer view it is dropped from the
/// document ([`Event::Revoked`]). A check that fails leaves the answer to go stale, when [`apply`] refuses it
/// (SEC-TLS-112).
fn recheck_access(key: &str, room: &Mutex<Room>) {
    let (page_id, present) = {
        let room = lock(room);
        (room.target.wiki_page_id.clone(), Arc::clone(&room.present))
    };
    let due: Vec<_> = {
        let now = Instant::now();
        lock(&present)
            .grants
            .iter()
            .filter(|(_, grant)| {
                let every = if grant.meeting.is_some() {
                    MEETING_RECHECK
                } else {
                    ACCESS_RECHECK
                };
                (grant.nudged || grant.checked.elapsed() >= every) && grant.retry_at <= now
            })
            .map(|(user, grant)| (user.clone(), grant.meeting.clone()))
            .collect()
    };
    for (user_id, scope) in due {
        let revoke = |user_id: String| {
            lock(&present).grants.remove(&user_id);
            lock(events()).push(Event::Revoked {
                document_key: key.to_string(),
                user_id,
            });
        };
        let found = if let Some(scope) = &scope {
            scope.grant(&page_id).map(|(access, _, _)| access)
        } else {
            access(&page_id, &user_id)
        };
        match found {
            Ok(found) if found.can_view => {
                let mut present = lock(&present);
                let Some(grant) = present.grants.get_mut(&user_id) else {
                    continue;
                };
                let changed = grant.can_edit != found.can_edit;
                grant.can_edit = found.can_edit;
                grant.checked = Instant::now();
                grant.retry_at = grant.checked;
                grant.failures = 0;
                grant.nudged = false;
                drop(present);
                if changed {
                    lock(events()).push(Event::CanEdit {
                        document_key: key.to_string(),
                        user_id,
                        can_edit: found.can_edit,
                    });
                }
            }
            Ok(_) => revoke(user_id),
            Err(refusal) => {
                tracing::warn!(
                    "co-edited {key}: the access of {user_id} was not checked again: {}",
                    refusal.message
                );
                // an answer that could not be renewed past ACCESS_STALE takes the member out; until then the check is
                // tried again later each time (5 s, 10 s, ... at most a minute)
                let stale = lock(&present)
                    .grants
                    .get(&user_id)
                    .is_some_and(|grant| grant.checked.elapsed() > ACCESS_STALE);
                if stale || scope.is_some() {
                    revoke(user_id);
                } else if let Some(grant) = lock(&present).grants.get_mut(&user_id) {
                    grant.failures = grant.failures.saturating_add(1);
                    let wait = Duration::from_secs(5u64.saturating_mul(1 << grant.failures.min(4)).min(60));
                    grant.retry_at = Instant::now() + wait;
                }
            }
        }
    }
}

/// Whether the meeting member `actor_key` ([`Meeting::key`]) of the open document `key` may see its frames, or with
/// `editing` change it: answered from the room's grant, which the [`tick`] renews every [`MEETING_RECHECK`] and at
/// once after [`recheck_meeting`], so the socket asks no service per frame. A grant past [`ACCESS_STALE`] allows
/// nothing.
pub fn meeting_allows(key: &str, actor_key: &str, editing: bool) -> bool {
    let Some(present) = present_in(key) else {
        return false;
    };
    let present = lock(&present);
    present.grants.get(actor_key).is_some_and(|grant| {
        grant.meeting.is_some() && grant.checked.elapsed() <= ACCESS_STALE && (!editing || grant.can_edit)
    })
}

/// The call `call_id` changed (a leg left, a board closed, a guest was removed): its members' grants on this server
/// are asked again at the next [`tick`], which drops or tells those that changed. The host calls it for each
/// `collab-recheck` message (`CollabServices.recheck#MeetingBoards`).
pub fn recheck_meeting(call_id: &str) {
    let open: Vec<Open> = lock(rooms()).values().cloned().collect();
    let now = Instant::now();
    for open in open {
        for grant in lock(&open.present).grants.values_mut() {
            if grant.meeting.as_ref().is_some_and(|meeting| meeting.call_id == call_id) {
                grant.nudged = true;
                grant.retry_at = now;
            }
        }
    }
}

/// The space `wiki_space_id`'s access changed (a member left the chat room whose boards it holds, the room was
/// archived): the grants of the editors of its pages open on this server are asked again at the next [`tick`], so one
/// who lost the page stops changing it within about a second rather than at the next [`ACCESS_RECHECK`].
pub fn recheck_space(wiki_space_id: &str) {
    let open: Vec<Open> = lock(rooms()).values().cloned().collect();
    let now = Instant::now();
    for open in open {
        let mut present = lock(&open.present);
        if present.wiki_space_id != wiki_space_id {
            continue;
        }
        for grant in present.grants.values_mut().filter(|grant| grant.meeting.is_none()) {
            grant.nudged = true;
            grant.retry_at = now;
        }
    }
}

/// Age every member's access answer of `key` by `by`, as if it were asked that long ago.
#[cfg(test)]
fn age_grants(key: &str, by: Duration) {
    if let Some(present) = present_in(key) {
        for grant in lock(&present).grants.values_mut() {
            grant.checked = grant.checked.checked_sub(by).unwrap_or(grant.checked);
            grant.retry_at = grant.retry_at.checked_sub(by).unwrap_or(grant.retry_at);
        }
    }
}

fn tick_room(key: &str, room: &Arc<Mutex<Room>>, elsewhere: bool) -> Result<(), Error> {
    let (dirty, late, quiet, left, unsaved, on_database, failed_lately) = {
        let room = lock(room);
        (
            room.dirty.is_some(),
            room.dirty.is_some_and(|since| since.elapsed() >= FLUSH_LATEST),
            room.changed_at.elapsed(),
            room.left(),
            !room.unsaved.is_empty(),
            room.target.on_database,
            room.save_failed_at.is_some_and(|at| at.elapsed() < IDLE_SAVE),
        )
    };
    let waits = unsaved && elsewhere;
    let left = left && !waits;
    let editors_left = unsaved && !waits && !failed_lately && lock(room).editors_left();
    if late || (dirty && quiet >= FLUSH_AFTER) {
        flush(key, room)?;
    }
    let idle_save = unsaved && on_database && quiet >= IDLE_SAVE && !failed_lately;
    if left || idle_save || editors_left {
        if unsaved {
            if !save_as_an_editor(key, room) && lock(room).dirty.is_some() {
                // the state, with its editors, is in the row: the next join or Save versions it
                flush(key, room)?;
            }
        } else if dirty {
            flush(key, room)?;
        }
        if left {
            let closed = close_room(key, room, Room::left);
            let (compact, stamp) = {
                let room = lock(room);
                let compact =
                    matches!(room.target.codec, Codec::Board) && room.unsaved.is_empty() && room.dirty.is_none();
                (compact, room.stamp)
            };
            if closed && compact {
                if let Err(err) = compact_row(key, stamp) {
                    tracing::warn!("co-edited {key}: its stored state was not compacted: {}", err.message());
                }
            }
        }
    }
    Ok(())
}

/// Save the room as a version, as the first of its editors who may still change the page: the last editor, the others
/// whose changes are unsaved, then the members who may edit now. An editor who lost access (left the room's chat,
/// was removed from the space) is passed over. Out: whether a version was saved; when none could be, the failure is
/// logged once and the idle save waits a while before it tries again.
fn save_as_an_editor(key: &str, room: &Mutex<Room>) -> bool {
    let candidates: Vec<String> = {
        let room = lock(room);
        let mut ordered: Vec<String> = room.last_editor.iter().cloned().collect();
        ordered.extend(room.unsaved.iter().cloned());
        ordered.extend(
            lock(&room.present)
                .grants
                .iter()
                .filter(|(_, grant)| grant.can_edit && grant.meeting.is_none())
                .map(|(user, _)| user.clone()),
        );
        let mut seen = BTreeSet::new();
        ordered.retain(|editor| !editor.is_empty() && seen.insert(user_of(editor).to_string()));
        ordered.iter().map(|editor| user_of(editor).to_string()).collect()
    };
    let mut failures = Vec::new();
    for editor in &candidates {
        match save_room(key, room, editor, None) {
            Ok(_) => {
                lock(room).save_failed_at = None;
                return true;
            }
            Err(err) => failures.push(format!("{editor}: {}", err.message())),
        }
    }
    let mut room = lock(room);
    if room.save_failed_at.is_none() {
        tracing::error!(
            "co-edited {key}: no editor could save it as a version ({}); its state is kept for the next save",
            failures.join("; ")
        );
    }
    room.save_failed_at = Some(Instant::now());
    false
}

/// A board's room closed with every change in a version: its row's state is cleared, so the next join seeds the
/// document again from the saved scene ([`load`], [`Stored::Replace`]) and its Yjs history (every revision of every
/// element) does not grow for good. The saved scene keeps the deleted elements' tombstones (`board::render`). Left as
/// it is when another server wrote the row since this one did (`stamp`), as it may have the board open.
fn compact_row(key: &str, stamp: Option<i64>) -> Result<(), Error> {
    let facade = entity()?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let tx = facade.transactions_for(COLLAB_DOCUMENT)?;
    tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
        let Some(mut row) = facade
            .find(COLLAB_DOCUMENT)?
            .eq("documentKey", Value::string(key))
            .for_update(true)
            .one()?
        else {
            return Ok(());
        };
        let unsaved = !editors_of(&facade, key)?.is_empty();
        if unsaved || stamp.is_none() || stamp_of(&row) != stamp {
            return Ok(());
        }
        row.set("stateData", Value::Null);
        row.update(&facade)?;
        Ok(())
    })
    .map_err(Error::from)
}

/// Write the room's state now.
fn flush(key: &str, room: &Mutex<Room>) -> Result<(), Error> {
    // one that closed has nothing of its own, and the page may be another since, or none
    if lock(room).closed {
        return Ok(());
    }
    let (held, written) = write_room(key, room, |room, merged| {
        if room.closed {
            return Ok(None);
        }
        // the write may bring in what others stored
        room.board_candidate = None;
        let writes = Writes {
            stored: Stored::Merge,
            known: room.stamp,
            base: None,
            unsaved: &room.unsaved,
            meeting_names: &room.meeting_names,
            last_editor: room.last_editor.as_deref(),
            edit: None,
        };
        write_held(key, (room.target.codec, &room.doc, &mut room.nesting), writes, merged).map(Some)
    });
    if let (Some(mut room), (Some(written), merged)) = (held, written?) {
        wrote(key, &mut room, (written, merged));
        room.dirty = None;
    }
    Ok(())
}

/// What others do in a test at a place that is named there: once a document is read and not yet among the open ones
/// (`loading`), once a save has the open one and not yet its turn (`found`), once one is rendered and its page not yet written
/// (`saving`), once an edit has read the page's row and not yet its file (`editing`), once a page is written with its row and
/// not yet committed (`stored`).
#[cfg(test)]
type Meanwhile = (&'static str, Box<dyn FnOnce() + Send>);
#[cfg(test)]
static MEANWHILE_FOR_TEST: Mutex<Option<Meanwhile>> = Mutex::new(None);

#[cfg(test)]
fn meanwhile(place: &str) {
    let others = lock(&MEANWHILE_FOR_TEST).take_if(|(at, _)| *at == place);
    if let Some((_, act)) = others {
        act();
    }
}

/// What [`save_room`] did.
enum Saved {
    /// The version made, none when the text was unchanged.
    Version(Option<String>),
    /// Nothing: the room closed, with all of it saved, before its turn came. The document is to be loaded again.
    Closed,
}

/// Save the document as a version of its record, as `user_id` (an editor with update access), with `note` or one that
/// names its editors.
fn save_room(key: &str, room: &Mutex<Room>, user_id: &str, note: Option<&str>) -> Result<Saved, Error> {
    let saving = Arc::clone(&lock(room).saving);
    let _save = lock(&saving);
    // from here on it is not closed ([`close_room`]); before, the page may have become another
    if lock(room).closed {
        return Ok(Saved::Closed);
    }
    // what other servers stored goes into the version too, though an update of theirs was lost on its way here, and who
    // wrote it into its note
    let row = stored(key)?;
    let wrote_elsewhere = stored_editors(key)?;
    let (target, rendered, state, editors, meeting_names, saved_at) = {
        let mut room = lock(room);
        if let Some(row) = &row {
            merge_stored(key, &mut room, row);
        }
        room.unsaved.extend(wrote_elsewhere);
        let state = room.doc.transact().encode_state_as_update_v1(&StateVector::default());
        (
            room.target.clone(),
            room.target.codec.render(&room.doc),
            state,
            room.unsaved.clone(),
            room.meeting_names.clone(),
            room.changed_at,
        )
    };
    let page_text = rendered.map_err(|why| Error::new(format!("{key} is not saved as a version: {why}")))?;
    let note = note
        .map(str::to_string)
        .filter(|note| !note.trim().is_empty())
        .unwrap_or_else(|| {
            let names: Vec<String> = editors.iter().map(|editor| editor_name(editor)).collect();
            match names.as_slice() {
                [name] if editors.iter().any(|editor| editor.starts_with(ASSIST_EDITOR)) => format!("Edited by {name}"),
                [] | [_] => "Edited".to_string(),
                _ => format!("Edited together by {}", names.join(", ")),
            }
        });
    let note = if meeting_names.is_empty() {
        note
    } else {
        format!("{note} — {}", meeting_names.into_iter().collect::<Vec<_>>().join(", "))
    };
    // the version is the user's: their name on it and their access checked, in their own login
    let username = ExecutionContext::with_current(|ec| {
        let _authz = ec.disable_authz();
        ec.factory()
            .entity()?
            .find("moqui.security.UserAccount")
            .ok()?
            .eq("userId", Value::string(user_id))
            .one()
            .ok()
            .flatten()
    })
    .flatten()
    .and_then(|row| row.get("username").map(to_plain_string))
    .ok_or_else(|| Error::new(format!("no user {user_id} to save {key} as")))?;
    let current = moqui_core::user::current_user_id().ok().flatten();
    let switched = current.as_deref() != Some(user_id);
    let identity = moqui_core::user::session::identity();
    if switched {
        moqui_core::user::internal_login_user(&username)?;
    }
    let parameters: BTreeMap<String, Value> = [
        ("wikiSpaceId", Value::string(&target.wiki_space_id)),
        ("wikiPageId", Value::string(&target.wiki_page_id)),
        // the space's id for its name: it keeps the name and place it has, which may be others since it was opened
        ("pageName", Value::string(&target.wiki_space_id)),
        ("pageText", Value::string(&page_text)),
        ("versionNote", Value::string(&note)),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value))
    .collect();
    // No artifact authorization: an idle save runs on the socket's thread with no screen to inherit a grant from, and
    // update#WikiPage applies the wiki's access rule to the logged-in editor itself.
    let options = CallOptions {
        // Release the WikiPage version lock before writing the CRDT checkpoint
        // (a separate transaction), including when called while a meeting ends.
        require_new_transaction: Some(true),
        disable_authz: true,
        ..Default::default()
    };
    #[cfg(test)]
    meanwhile("saving");
    let (result, own) = page::own_save(key, state, || {
        sync_checked("org.moqui.resource.WikiServices.update#WikiPage", &parameters, &options)
    });
    ExecutionContext::with_current(|ec| ec.message().clear_errors());
    if result.is_err() {
        if let Err(err) = page::keep_written(key, &target, &own) {
            tracing::error!(
                "co-edited {key}: what its failed save wrote is not known: {}",
                err.message()
            );
        }
        ExecutionContext::with_current(|ec| ec.message().clear_errors());
    }
    if switched {
        moqui_core::user::session::restore_identity(&identity);
    }
    let out = result?;
    let version_name = Some(text(&out, "versionName")).filter(|name| !name.is_empty());
    // The page service ran without the room lock. A stroke made meanwhile belongs
    // to the following version, even when it came from the same editor.
    let not_in_it = |room: &Room| {
        let unsaved = if room.changed_at == saved_at {
            BTreeSet::new()
        } else {
            room.unsaved.clone()
        };
        let names = if unsaved.is_empty() {
            BTreeSet::new()
        } else {
            room.meeting_names.clone()
        };
        (unsaved, names)
    };
    if own.stored {
        // what the page has now, with what others wrote until it was held
        let row = stored(key)?;
        let mut guard = lock(room);
        let room = &mut *guard;
        (room.unsaved, room.meeting_names) = not_in_it(room);
        if let Some(row) = row {
            merge_stored(key, room, &row);
        }
        room.state_bytes = room
            .doc
            .transact()
            .encode_state_as_update_v1(&StateVector::default())
            .len();
        if room.changed_at == saved_at {
            room.dirty = None;
        }
    } else {
        let (held, written) = write_room(key, room, |room, merged| {
            room.board_candidate = None;
            let (unsaved, names) = not_in_it(room);
            let writes = Writes {
                stored: Stored::Save,
                known: room.stamp,
                base: Some((&page_text, version_name.as_deref())),
                unsaved: &unsaved,
                meeting_names: &names,
                last_editor: None,
                edit: None,
            };
            write_held(key, (room.target.codec, &room.doc, &mut room.nesting), writes, merged)
        });
        let written = written?;
        if let Some(mut room) = held {
            (room.unsaved, room.meeting_names) = not_in_it(&room);
            room.dirty = None;
            wrote(key, &mut room, written);
        }
    }
    lock(events()).push(Event::Saved {
        document_key: key.to_string(),
        version_name: version_name.clone(),
        user_id: user_id.to_string(),
        user_name: names::public(user_id),
    });
    Ok(Saved::Version(version_name))
}

/// A document open here, as those who use it hold it.
type SharedRoom = Arc<Mutex<Room>>;

/// [`save_room`] of the room that `find` answers, asked again when that one closed before the save had its turn. Out: the
/// room, and the version made; None when `find` answers none, as nothing is there to save.
fn save_found(
    key: &str,
    user_id: &str,
    note: Option<&str>,
    find: impl Fn() -> Result<Option<SharedRoom>, Refusal>,
) -> Result<Option<(SharedRoom, Option<String>)>, Refusal> {
    for _ in 0..LOAD_ROUNDS {
        let Some(room) = find()? else {
            return Ok(None);
        };
        #[cfg(test)]
        meanwhile("found");
        if let Saved::Version(version) = save_room(key, &room, user_id, note)? {
            return Ok(Some((room, version)));
        }
    }
    Err(Refusal::new(409, "the page is changing just now: try again"))
}

/// The room of a document that is open here; one being opened is waited for until it is known to be the page's.
fn open_room(key: &str) -> Option<SharedRoom> {
    room_of(key).filter(|room| !lock(room).closed)
}

/// Save a document as a version now, as the current user, who needs update access (`CollabServices.save#CollabDocument`,
/// the editor's Save). The document need not be open on this server: its stored state is saved. Out: the version made,
/// none when nothing changed.
pub fn save(key: &str, note: Option<&str>) -> Result<Option<String>, Refusal> {
    let page_id = wiki_page_id(key)?;
    // the room is marked saved, so a sim, which keeps no version, would leave it wrong
    check_live(key)?;
    let _own = fence::own_save(&[("wikiPageId", page_id)]);
    let user_id = moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| Refusal::new(401, "log in to save"))?;
    let access = access(page_id, &user_id)?;
    if !access.can_edit {
        return Err(Refusal::new(403, "you may not change this page"));
    }
    let done = save_found(key, &user_id, note, || {
        let room = match open_room(key) {
            Some(room) => {
                flush(key, &room)?;
                room
            }
            None => load(key, page_id, access.on_database)?,
        };
        // the saver's own changes count even when they came through another server
        lock(&room).unsaved.insert(user_id.clone());
        Ok(Some(room))
    })?;
    let Some((room, saved)) = done else {
        return Ok(None);
    };
    if saved.is_some() {
        fence::note_live_change();
    }
    // what was written meanwhile is saved by the next tick
    close_room(key, &room, |room| {
        lock(&room.present).members == 0 && room.unsaved.is_empty()
    });
    Ok(saved)
}

/// Take the room out of [`rooms`] when `may` and nothing in it is only there, under both locks, so that a join between finds it
/// closed and loads it again, and not while it is saved: who saves it closes it after that. What was added while it was saved or
/// written is so at the next [`tick`].
/// The room's first: who waits for a room, which a write to the database may hold, holds up no other one. Out: whether it is
/// closed.
fn close_room(key: &str, shared: &Arc<Mutex<Room>>, may: impl Fn(&Room) -> bool) -> bool {
    let mut room = lock(shared);
    let saving = Arc::clone(&room.saving);
    // not waited for: who saves takes this room's lock meanwhile
    let free = !matches!(saving.try_lock(), Err(std::sync::TryLockError::WouldBlock));
    if free && room.dirty.is_none() && may(&room) {
        room.closed = true;
        let mut all = lock(rooms());
        // another one may have been loaded in place of one whose page was deleted
        if all.get(key).is_some_and(|open| Arc::ptr_eq(&open.room, shared)) {
            all.remove(key);
        }
    }
    room.closed
}

/// The rooms, their events and the stood-in access answers are the process's: every test that uses them (the
/// document tests and the text tests) takes this one turn, not a lock of its own module's. A turn starts with no
/// document rooms and no events, whatever the test before left (its last save's event, its open room when it failed).
#[cfg(test)]
pub(crate) fn test_serial() -> moqui_lib::sync::MutexGuard<'static, ()> {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let turn = lock(&SERIAL);
    lock(rooms()).clear();
    lock(events()).clear();
    turn
}

#[cfg(test)]
mod tests;
