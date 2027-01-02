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

//! Editing together (plans/archive/IronCalc-DB.md): a saved document is open in a room for each scope of its readers,
//! every room follows the document's edit log ([`crate::log`]), and the people in them see where the others are.
//!
//! - [`catch_up`] brings a room up to the log's last edit: before a room is read, under the log's lock before an edit,
//!   and when the host is told of an edit on any server ([`catch_up_document`], `notws/calc.rs` in moqui-host).
//! - [`edit`], [`take_back`], [`save`] and [`begin_again`] lock the log, so edits of every room and server are one order.
//! - The presence ([`Presence`]) is who has a document open and where: a name, a sheet and a selection, never a value.
//!   The host's socket sets it for a browser, a terminal's reads set it for a terminal, and both read it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::{Error, ExecutionContextFactory};
use moqui_core::entity::{fence, EntityFacade};
use moqui_core::workbook::ironcalc::base::expressions::types::Area;
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use crate::log::{self, LogRow};
use crate::room::{check_unmoved, single_kind, Back, Room, Rooms, SharedRoom, REOPEN};

/// A viewer not heard from for this long is no longer shown.
pub const PRESENCE_TTL: Duration = Duration::from_secs(60);

/// Bring a shared room up to its document's last edit. True when it applied any.
///
/// # Errors
///
/// [`REOPEN`] when the room cannot follow the log (it is behind a revert, the rows it needs are gone, it cannot take
/// back an undone edit, or its document was deleted): the caller drops it, and its viewers open the document again.
pub fn catch_up(facade: &EntityFacade, room: &mut Room) -> Result<bool, Error> {
    let Some(definition_id) = room.definition_id.clone().filter(|_| room.shared) else {
        return Ok(false);
    };
    // none before the first edit
    let head = log::head(facade, &definition_id)?.unwrap_or_default();
    if head.last_seq == room.seq {
        return Ok(false);
    }
    let rows = log::rows_after(facade, &definition_id, room.seq)?;
    follow(room, &rows, &head)?;
    Ok(true)
}

/// Apply `rows` (the log after the room's last edit) to the room, and evaluate once.
fn follow(room: &mut Room, rows: &[LogRow], head: &log::Head) -> Result<(), Error> {
    let followed = follow_paused(room, rows, head);
    if !rows.is_empty() {
        room.evaluate();
    }
    followed
}

/// Apply `rows` (the log after the room's last edit) to the room with its evaluation paused, as [`edit`] and [`save`]
/// do under the log's lock: when there were rows, the caller evaluates ([`Room::evaluate`]) once the lock is let go,
/// whether this failed or not (plans/archive/IronCalc-DB2.md, CG1.3). What an edit takes for its undo is read as typed,
/// never as a value, so it is the same before an evaluation as after one.
fn follow_paused(room: &mut Room, rows: &[LogRow], head: &log::Head) -> Result<(), Error> {
    // the log of a document deleted since, and maybe made again under its id, which another server's room is not told of:
    // the room has the old one's cells, and an edit of it would be written into the new one
    if head.last_seq < room.seq {
        return Err(Error::new(REOPEN));
    }
    if rows.is_empty() {
        return Ok(());
    }
    if rows.first().map(|row| row.seq) != Some(room.seq + 1) {
        return Err(Error::new(REOPEN));
    }
    room.pause();
    rows.iter()
        .try_for_each(|row| room.apply_row(row))
        .map_err(|_| Error::new(REOPEN))?;
    room.saved_through(head.saved_seq);
    if head.saved_version.is_some() {
        if room.version != head.saved_version {
            // saved in another room, which opened with the same left out
            room.left_out.clear();
        }
        room.version = head.saved_version;
    }
    Ok(())
}

/// Bring every room of `definition_id` on this server up to the log: what the host does when any server announces an
/// edit. The ids of the rooms that changed, and of those dropped (their viewers open the document again).
#[must_use]
pub fn catch_up_document(factory: &ExecutionContextFactory, definition_id: &str) -> (Vec<Followed>, Vec<String>) {
    let rooms = Rooms::of(factory);
    let Some(facade) = factory.entity() else {
        return (Vec::new(), Vec::new());
    };
    let (mut changed, mut dropped) = (Vec::new(), Vec::new());
    for room in rooms.document_rooms(definition_id) {
        let mut held = lock(&room);
        let from = held.seq;
        match catch_up(&facade, &mut held) {
            Ok(true) => changed.push(Followed {
                room: held.id.clone(),
                from,
                changed: held.changed().map(<[_]>::to_vec),
            }),
            Ok(false) => {}
            Err(err) => {
                tracing::info!(room = %held.id, error = %err, "A CalcGrid room is opened anew");
                dropped.push(held.id.clone());
            }
        }
    }
    for id in &dropped {
        rooms.drop_room(id);
    }
    (changed, dropped)
}

/// A room that followed the document's log ([`catch_up_document`]): the edit it was at before, and what the
/// evaluation after changed, when the edits followed changed values only.
pub struct Followed {
    pub room: String,
    pub from: i64,
    pub changed: Option<Vec<Area>>,
}

/// Changed areas as a view reads them: a list of maps of sheet, row, column, width and height.
#[must_use]
pub fn areas_json(areas: &[Area]) -> Json {
    Json::Array(
        areas
            .iter()
            .map(|area| {
                json!({
                    "sheet": area.sheet,
                    "row": area.row,
                    "column": area.column,
                    "width": area.width,
                    "height": area.height,
                })
            })
            .collect(),
    )
}

/// What an edit of a shared room did: the log's edit it is, and the refusal that stopped it part way.
pub struct Edited {
    pub seq: i64,
    pub kind: &'static str,
    pub refused: Option<Error>,
    /// What takes a new edit back on its own, when [`How::keeps_undo`] asked for it.
    pub undo: Option<Json>,
}

/// How a caller's edits are applied.
#[derive(Clone, Default)]
pub struct How {
    /// A refusal takes back the edits before it.
    pub all_or_none: bool,
    /// The edit the caller read the document at: refused when rows, columns or sheets moved since
    /// ([`crate::room::check_unmoved`]).
    pub read_at: Option<i64>,
    /// The edit as it came out on a copy ([`crate::room::Tried`]): with `read_at`, refused when what it writes was changed
    /// since ([`Room::check_unchanged`]).
    pub tried: Vec<Json>,
    /// Answer what takes the edit back on its own ([`Room::kept_undo`]).
    pub keeps_undo: bool,
}

/// With `all_or_none` alone.
impl From<bool> for How {
    fn from(all_or_none: bool) -> Self {
        Self {
            all_or_none,
            ..Self::default()
        }
    }
}

/// Apply `ops` of `user_id` to a shared room as the next edit of its document's log, then evaluate. A lone `undo` or
/// `redo` takes back the person's own last edit, or their last undo, since the document was saved. The log's rows the
/// room had not followed and the edit are applied under the log's lock with evaluation paused, and evaluated together
/// once the lock is let go: every editor of the document, on every server, waits on the lock, not on an evaluation.
///
/// # Errors
///
/// An error when nothing was written: the log refused, the room could not follow it ([`REOPEN`]: the caller drops it),
/// or there was nothing to undo or redo. A refusal part way is [`Edited::refused`], with the edits before it written, or
/// with [`How::all_or_none`] nothing of them kept.
pub fn edit(
    facade: &EntityFacade,
    room: &mut Room,
    user_id: &str,
    ops: &[Json],
    how: impl Into<How>,
) -> Result<Edited, Error> {
    let how = how.into();
    // before the room is changed: the log's rows are written after
    room.check_live()?;
    let _own = fence::own_save(&room.live_names());
    let definition_id = room
        .definition_id
        .clone()
        .ok_or_else(|| Error::new("Not a saved document"))?;
    let kind = single_kind(ops).map(str::to_string);
    // set once the room is changed by this edit: a log that then fails leaves it ahead of the log, so it is opened anew
    let mut touched = false;
    let mut kept = false;
    let written = log::locked(facade, &definition_id, user_id, |log| {
        let rows = log.rows_after(room.seq)?;
        follow_paused(room, &rows, &log.head)?;
        if log.head.saved_version.is_none() {
            log.head.saved_version = room.version;
        }
        let base = log.head.saved_seq;
        room.pause();
        match kind.as_deref() {
            Some(log::UNDO) => {
                let mine = log.rows_after(base)?;
                let target = log::undo_target(&mine, user_id, base)
                    .map(|row| row.seq)
                    .ok_or_else(|| Error::new("Nothing of yours to undo since the document was saved"))?;
                // a rule another changed or deleted since is passed by and the rest applied (Room::take_rules_passed);
                // a step that fails leaves the room ahead of the log, so it is opened anew
                touched = true;
                let skipped = room.undo_row(target)?;
                let seq = log.append(log::UNDO, &[], Some(target))?;
                kept = true;
                log.mark_undone(target, seq)?;
                room.record_skipped(seq, skipped);
                room.seq = seq;
                Ok(Edited {
                    seq,
                    kind: log::UNDO,
                    refused: None,
                    undo: None,
                })
            }
            Some(log::REDO) => {
                let mine = log.rows_after(base)?;
                let undo = log::redo_target(&mine, user_id, base)
                    .cloned()
                    .ok_or_else(|| Error::new("Nothing of yours to redo"))?;
                let original = mine
                    .iter()
                    .find(|row| Some(row.seq) == undo.target)
                    .map(|row| row.ops.clone())
                    .unwrap_or_default();
                // the ops its undo passed by whole are not applied again (every room passed by the same)
                let original = room.redone_ops(undo.seq, original);
                touched = true;
                let (applied, inverse, refused) = room.apply_ops(&original);
                let seq = log.append(log::REDO, &applied, Some(undo.seq))?;
                kept = true;
                log.mark_undone(undo.seq, seq)?;
                room.record(seq, inverse);
                room.seq = seq;
                Ok(Edited {
                    seq,
                    kind: log::REDO,
                    refused,
                    undo: None,
                })
            }
            _ => {
                // named over this room's rows, now it has followed the log; the log keeps the table
                if let Some(read) = how.read_at {
                    let since = log.rows_after(read)?;
                    check_unmoved(&since, log.head.last_seq, read)?;
                    room.check_unchanged(&since, &how.tried)?;
                }
                touched = true;
                let charts = room.charts.clone();
                let ops = room.with_table_references(ops);
                let (applied, inverse, refused) = room.apply_edit(&ops, how.all_or_none);
                if applied.is_empty() {
                    return Ok(Edited {
                        seq: room.seq,
                        kind: log::EDIT,
                        refused,
                        undo: None,
                    });
                }
                let seq = log.append(log::EDIT, &applied, None)?;
                kept = true;
                room.record(seq, inverse);
                room.seq = seq;
                let undo = how.keeps_undo.then(|| room.kept_undo(seq, &applied, &charts)).flatten();
                Ok(Edited {
                    seq,
                    kind: log::EDIT,
                    refused,
                    undo,
                })
            }
        }
    });
    room.evaluate();
    let edited = match written {
        Ok(edited) => edited,
        Err(err) if touched => {
            tracing::warn!(room = %room.id, error = %err, "A CalcGrid edit was not written to its log; the room is opened anew");
            return Err(Error::new(REOPEN));
        }
        Err(err) => return Err(err),
    };
    if kept {
        fence::note_live_change();
    }
    if edited.seq > 0 {
        log::announce(facade, &definition_id, edited.seq, user_id, edited.kind);
    }
    Ok(edited)
}

/// Take back one edit of `editor` in a shared room, `kept` of it ([`Room::kept_undo`]), as the next row of its document's
/// log: what is left as it is, in words ([`Room::steps_back`]).
///
/// # Errors
///
/// As [`edit`] and [`Room::steps_back`]; nothing was written then.
pub fn take_back(facade: &EntityFacade, room: &mut Room, editor: &str, kept: &Json) -> Result<Vec<String>, Error> {
    room.check_live()?;
    let _own = fence::own_save(&room.live_names());
    let definition_id = room
        .definition_id
        .clone()
        .ok_or_else(|| Error::new("Not a saved document"))?;
    let seq = kept["seq"].as_i64().unwrap_or(0);
    let mut touched = false;
    let written = log::locked(facade, &definition_id, editor, |log| {
        let rows = log.rows_after(room.seq)?;
        follow_paused(room, &rows, &log.head)?;
        let rows = log.rows_after(seq - 1)?;
        if rows.last().map(|row| row.seq) != Some(log.head.last_seq) {
            return Err(Error::new("Too much changed since, so this change is not taken back"));
        }
        let earlier = |target: i64| {
            log.rows_after(target - 1)
                .ok()?
                .into_iter()
                .next()
                .filter(|row| row.seq == target)
        };
        let back = room.steps_back(kept, editor, &rows, &earlier)?;
        room.pause();
        touched = true;
        let (kind, steps, left) = match back {
            Back::Whole => {
                let skipped = room.undo_row(seq)?;
                let by = log.append(log::UNDO, &[], Some(seq))?;
                log.mark_undone(seq, by)?;
                room.record_skipped(by, skipped);
                room.seq = by;
                return Ok((Some((by, log::UNDO)), Vec::new()));
            }
            Back::Steps(steps, left) => (log::TAKE_BACK, steps, left),
        };
        if steps.is_empty() {
            return Ok((None, left));
        }
        room.set_back(&steps);
        let by = log.append(kind, &steps, Some(seq))?;
        if left.is_empty() {
            log.mark_undone(seq, by)?;
        }
        room.seq = by;
        Ok((Some((by, kind)), left))
    });
    room.evaluate();
    match written {
        Ok((row, left)) => {
            if let Some((by, kind)) = row {
                fence::note_live_change();
                log::announce(facade, &definition_id, by, editor, kind);
            }
            Ok(left)
        }
        Err(err) if touched => {
            tracing::warn!(room = %room.id, error = %err, "A CalcGrid change taken back was not written to its log; the room is opened anew");
            Err(Error::new(REOPEN))
        }
        Err(err) => Err(err),
    }
}

/// Whether `user_id` has an edit of their own to undo in the room, and an undo to redo: from the document's log for a
/// shared room, from the room's own for a scratch one. Neither when the log cannot be read.
#[must_use]
pub fn undo_state(facade: &EntityFacade, room: &Room, user_id: &str) -> (bool, bool) {
    let Some(definition_id) = room.definition_id.as_deref().filter(|_| room.shared) else {
        return room.undo_state(user_id);
    };
    let base = log::head(facade, definition_id)
        .ok()
        .flatten()
        .map_or(0, |head| head.saved_seq);
    log::rows_after(facade, definition_id, base)
        .map(|rows| log::undo_state(&rows, user_id, base))
        .unwrap_or((false, false))
}

/// How many edits of the room's document are not saved yet.
#[must_use]
pub fn unsaved(facade: &EntityFacade, room: &Room) -> i64 {
    room.definition_id
        .as_deref()
        .filter(|_| room.shared)
        .and_then(|definition_id| log::head(facade, definition_id).ok().flatten())
        .map_or(0, |head| (head.last_seq - head.saved_seq).max(0))
}

/// Save a shared room's document with `write`, under the log's lock after bringing the room up to it: the version
/// `write` gets is the saved one, at the room's last edit. `write` answers the version it saved. The rows the room
/// follows are applied with evaluation paused and evaluated once the lock is let go: what `write` saves is the stored
/// form, which is evaluated anew from its formulas ([`Room::stored_form`]), not the room's values.
///
/// # Errors
///
/// `write`'s error, or the log's; nothing is saved then.
pub fn save(
    facade: &EntityFacade,
    room: &mut Room,
    user_id: &str,
    write: impl FnOnce(&Room, Option<i64>) -> Result<Option<i64>, Error>,
) -> Result<Option<i64>, Error> {
    let definition_id = room
        .definition_id
        .clone()
        .ok_or_else(|| Error::new("Not a saved document"))?;
    // set when rows of the log are applied with evaluation paused, for the evaluation after the lock
    let mut followed = false;
    let saved = log::locked(facade, &definition_id, user_id, |log| {
        let rows = log.rows_after(room.seq)?;
        followed = !rows.is_empty();
        follow_paused(room, &rows, &log.head)?;
        let version = write(room, log.head.saved_version.or(room.version))?;
        log.saved(room.seq, version)?;
        Ok((version, room.seq))
    });
    if followed {
        room.evaluate();
    }
    let saved = saved?;
    room.version = saved.0;
    room.saved_through(saved.1);
    room.left_out.clear();
    log::announce(facade, &definition_id, saved.1, user_id, "save");
    Ok(saved.0)
}

/// Begin the log of `definition_id` again from its saved version `version`: a document saved over from a scratch room,
/// or saved outside CalcGrid, or whose unsaved edits are discarded. Every open room of it is opened anew. The log's
/// edit the saved version now is.
///
/// # Errors
///
/// The log's error.
pub fn begin_again(
    facade: &EntityFacade,
    definition_id: &str,
    user_id: &str,
    version: Option<i64>,
) -> Result<i64, Error> {
    let seq = log::locked(facade, definition_id, user_id, |log| {
        if log.head.last_seq == 0 {
            log.head.saved_version = version;
            return Ok(0);
        }
        log.begin_again(version)
    })?;
    if seq > 0 {
        log::announce(facade, definition_id, seq, user_id, log::REVERT);
    }
    Ok(seq)
}

/// The log's state for a new room of `definition_id` at `version`: the edit its saved version holds. A saved version
/// other than the log's was saved outside CalcGrid, and the log begins again from it.
///
/// # Errors
///
/// The log's error.
pub fn opening_seq(
    facade: &EntityFacade,
    definition_id: &str,
    user_id: &str,
    version: Option<i64>,
) -> Result<i64, Error> {
    match log::head(facade, definition_id)? {
        None => Ok(0),
        Some(head) if head.saved_version.is_none() || head.saved_version == version => Ok(head.saved_seq),
        Some(_) => begin_again(facade, definition_id, user_id, version),
    }
}

/// A reader of a document as the others see them.
#[derive(Clone, Debug)]
struct Peer {
    user_id: String,
    name: String,
    /// The membership the mark is of ([`View::membership`]).
    membership: String,
    sheet: Option<u32>,
    area: Json,
    seen: Instant,
}

/// A view of a document, as its mark is set and taken away.
#[derive(Clone, Copy, Debug)]
pub struct View<'a> {
    /// The id the browser made up for it.
    pub client: &'a str,
    pub user_id: &'a str,
    pub name: &'a str,
    /// The socket it joined on, on any server: what joins again with its client id has another, and its mark is not taken
    /// away by the end of the one before. Empty when not known (a read, a server of an earlier version).
    pub membership: &'a str,
}

/// Who has each document open and where, by the document (or a scratch room's id) and each view's client id.
#[derive(Default)]
pub struct Presence {
    by_document: Mutex<HashMap<String, HashMap<String, Peer>>>,
}

impl Presence {
    /// The presence of `factory`.
    #[must_use]
    pub fn of(factory: &ExecutionContextFactory) -> Arc<Self> {
        factory.extension(|_| Self::default())
    }

    /// `view` is at `area` (`row`, `column`, `width`, `height`) of `sheet` in `document`, or only there with no sheet.
    /// Kept for [`PRESENCE_TTL`]; with no membership the mark stays of the one it has. False, and nothing is kept, when
    /// another user's view has that client id in the document and was seen within that time: a browser makes up the id,
    /// and its view is that user's.
    #[must_use]
    pub fn set(&self, document: &str, view: &View<'_>, sheet: Option<u32>, area: Json) -> bool {
        let mut all = lock(&self.by_document);
        let peers = all.entry(document.to_string()).or_default();
        let held = peers.get(view.client);
        if held.is_some_and(|peer| peer.user_id != view.user_id && peer.seen.elapsed() < PRESENCE_TTL) {
            return false;
        }
        let membership = match held.filter(|peer| view.membership.is_empty() && peer.user_id == view.user_id) {
            Some(peer) => peer.membership.clone(),
            None => view.membership.to_string(),
        };
        peers.insert(
            view.client.to_string(),
            Peer {
                user_id: view.user_id.to_string(),
                name: view.name.to_string(),
                membership,
                sheet,
                area,
                seen: Instant::now(),
            },
        );
        true
    }

    /// `view` left `document`. False when the client id's mark there is another's, which stays: another user's view, or
    /// the same user's that joined again on another socket.
    pub fn leave(&self, document: &str, view: &View<'_>) -> bool {
        let mut all = lock(&self.by_document);
        if let Some(peers) = all.get_mut(document) {
            let another = |peer: &Peer| {
                peer.user_id != view.user_id
                    || (!peer.membership.is_empty()
                        && !view.membership.is_empty()
                        && peer.membership != view.membership)
            };
            if peers.get(view.client).is_some_and(another) {
                return false;
            }
            peers.remove(view.client);
            if peers.is_empty() {
                all.remove(document);
            }
        }
        true
    }

    /// Every view of `user_id` left `document`: they may no longer read it.
    pub fn leave_user(&self, document: &str, user_id: &str) {
        let mut all = lock(&self.by_document);
        if let Some(peers) = all.get_mut(document) {
            peers.retain(|_, peer| peer.user_id != user_id);
            if peers.is_empty() {
                all.remove(document);
            }
        }
    }

    /// The viewers of `document` seen within [`PRESENCE_TTL`] but `client`: `client`, `userId`, `name` (the one anyone may
    /// see), `sheet`, `area`.
    #[must_use]
    pub fn peers(&self, document: &str, client: &str) -> Vec<Json> {
        let mut all = lock(&self.by_document);
        let Some(peers) = all.get_mut(document) else {
            return Vec::new();
        };
        peers.retain(|_, peer| peer.seen.elapsed() < PRESENCE_TTL);
        let mut out: Vec<Json> = peers
            .iter()
            .filter(|(id, _)| id.as_str() != client)
            .map(|(id, peer)| {
                json!({"client": id, "userId": peer.user_id, "name": peer.name, "sheet": peer.sheet, "area": peer.area})
            })
            .collect();
        out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        out
    }
}

/// A view's place as the others see it: four numbers (`row`, `column`, `width`, `height`); anything else the client
/// sent is not kept or passed on, by the socket's `select` or by `get#CalcCells` (SEC-TLS-113).
#[must_use]
pub fn place_of(area: &Json) -> Json {
    json!({"row": area["row"].as_i64(), "column": area["column"].as_i64(),
        "width": area["width"].as_i64(), "height": area["height"].as_i64()})
}

/// The key a room's viewers are found by: its saved document, so the rooms of every scope see each other, or a
/// scratch room's own id.
#[must_use]
pub fn presence_key(room: &Room) -> String {
    room.definition_id
        .clone()
        .filter(|_| room.shared)
        .unwrap_or_else(|| room.id.clone())
}

/// Whether `user_id` has the room `room_id` open on this server: what a socket's join is allowed by. The room's
/// presence key with it, when they do.
#[must_use]
pub fn member_of(factory: &ExecutionContextFactory, user_id: &str, room_id: &str) -> Option<String> {
    let room: SharedRoom = Rooms::of(factory).get(user_id, room_id)?;
    let held = lock(&room);
    Some(presence_key(&held))
}

#[cfg(test)]
#[path = "together_tests.rs"]
mod tests;
