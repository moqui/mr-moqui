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

//! A board read and changed by the server's own code, for a tool that draws ([`read_board`], [`edit_board`]).
//!
//! A browser sends its changes as Yjs updates from a document it joined ([`super::apply`]). Here the caller has read the
//! scene and gives whole elements, each with the revision it was made from, and the board takes all of them or none: when
//! someone changed one of them since, the caller reads again and makes its change anew. The same checks hold as for a
//! browser's update, and an element's link is checked too.
//!
//! A board nobody has open is loaded for it, and stays open a while ([`HOLD`]), so that a group of calls is saved as one
//! version; its state is in its row within seconds, as any edit's.

use std::time::Instant;

use serde_json::Value as Json;

use super::{
    access, board, change, check_live, editor_name, editor_of, events, fence, kept, load, lock, page::HOLD, room_of,
    user_name, wiki_page_id, Access, Codec, Event, Meeting, Refusal,
};

/// What [`edit_board`] did.
#[derive(Debug, PartialEq)]
pub enum BoardEdit {
    /// The elements as the board has them now, with their new revisions.
    Written(Vec<Json>),
    /// Nothing was written: these were changed, deleted or added by someone since the caller read the board.
    ChangedSince(Vec<String>),
}

/// The user's access to the board, the user a version of it is saved as, and their name there: in a call by the call's
/// grant, else by the wiki's.
fn access_of(page_id: &str, user_id: &str, meeting: Option<&Meeting>) -> Result<(Access, String, String), Refusal> {
    match meeting {
        Some(meeting) => meeting.grant(page_id),
        None => Ok((access(page_id, user_id)?, user_id.to_string(), user_name(user_id))),
    }
}

/// The scene of the board of `key` as it is now, open or not, and whether `user_id` may change it. Nothing is written.
///
/// # Errors
///
/// A board the user may not see, or a page that is none.
pub fn read_board(key: &str, user_id: &str, meeting: Option<&Meeting>) -> Result<(String, bool), Refusal> {
    let page_id = wiki_page_id(key)?;
    let (access, ..) = access_of(page_id, user_id, meeting)?;
    let none = || Refusal::new(404, "board not found");
    if !access.can_view {
        return Err(none());
    }
    let (codec, scene) = match room_of(key) {
        Some(room) => {
            let room = lock(&room);
            (room.target.codec, room.target.codec.render(&room.doc))
        }
        None => {
            let kept = kept(key, page_id, access.on_database)?;
            (kept.target.codec, kept.target.codec.render(&kept.doc))
        }
    };
    if matches!(codec, Codec::Board) {
        Ok((scene.map_err(|why| Refusal::new(413, why))?, access.can_edit))
    } else {
        Err(none())
    }
}

/// Put whole Excalidraw `elements` on the board of `key` as `user_id`, who may change it (with `meeting`, by the call's
/// grant): all of them or none, sent to everyone who has the board open. An element that the board has comes with the
/// `version` and `versionNonce` it was read with, a new one with none; `isDeleted` deletes. The server gives the new
/// revisions, and puts a new element above the others.
///
/// # Errors
///
/// No right to change it, an element or a link that may not be on a board, or a size limit passed.
pub fn edit_board(
    key: &str,
    user_id: &str,
    elements: &[Json],
    meeting: Option<&Meeting>,
) -> Result<BoardEdit, Refusal> {
    let page_id = wiki_page_id(key)?;
    let (access, writer, name) = access_of(page_id, user_id, meeting)?;
    if !access.can_view {
        return Err(Refusal::new(404, "board not found"));
    }
    if !access.can_edit {
        return Err(Refusal::new(403, "you may not change this board"));
    }
    check_live(key)?;
    let shared = loop {
        // the row of a board read from its page for the first time is the document's own
        let _own = fence::own_save(&[("wikiPageId", page_id)]);
        let room = load(key, page_id, access.on_database)?;
        if !lock(&room).closed {
            break room;
        }
    };
    let mut room = lock(&shared);
    if room.closed {
        return Err(Refusal::new(409, "the board just closed: try again"));
    }
    if !matches!(room.target.codec, Codec::Board) {
        return Err(Refusal::new(404, "board not found"));
    }
    let (update, written) = match board::edit(&room.doc, elements)? {
        board::Edit::Made { update, written } => (update, written),
        board::Edit::ChangedSince(since) => return Ok(BoardEdit::ChangedSince(since)),
    };
    if written.is_empty() {
        return Ok(BoardEdit::Written(written));
    }
    let changed = match change(key, &mut room, &update) {
        Err((refusal, false)) => return Err(refusal),
        // the part that went in is the editor's, and in the next version
        changed => changed.map_err(|(refusal, _)| refusal),
    };
    let editor = editor_of(user_id);
    if meeting.is_some() {
        // a guest of the wiki: the version is the host's, and its note names who drew
        let name = if editor == user_id { name } else { editor_name(&editor) };
        room.meeting_names.insert(name);
        room.unsaved.insert(writer.clone());
        room.last_editor = Some(writer);
    } else {
        room.unsaved.insert(editor.clone());
        room.last_editor = Some(editor);
    }
    room.held_until = Some(Instant::now() + HOLD);
    drop(room);
    fence::note_live_change();
    changed?;
    super::tell_watches(key, user_id);
    lock(events()).push(Event::Update {
        document_key: key.to_string(),
        update,
    });
    Ok(BoardEdit::Written(written))
}
