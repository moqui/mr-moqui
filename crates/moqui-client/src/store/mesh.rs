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

//! What came by the account's own mesh radio (plans/archive/Chat-Mesh.md §4.7, CM9; [`crate::mesh`]): a followed room's
//! line from the server's radio ([`MESH_SERVER`]), shown with the room's messages marked "by mesh" until the full
//! events come at the next sync; and a direct room's message from the other person's app with no server between
//! ([`MESH_PEER`]), kept as "by mesh, not filed" until it is filed once IP returns. Beside them the radio's small state
//! by name (its command counter). Neither is under the size cap: they are few, and a peer's message is the user's
//! only copy until it is filed.

use rusqlite::params;

use super::{failed, now_ms, Store};
use moqui_lib::error::Error;

/// A followed room's line from the server's radio.
pub const MESH_SERVER: &str = "server";
/// A direct room's message from the other person's radio.
pub const MESH_PEER: &str = "peer";

/// A message that came by the mesh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshMessage {
    /// The row's id; 0 for one not kept yet.
    pub id: i64,
    pub chat_room_id: String,
    /// [`MESH_SERVER`] or [`MESH_PEER`].
    pub source: String,
    /// The key (hex) of the radio it came from: the server's, or the other person's.
    pub sender_key: String,
    /// Who wrote it: the name before the colon of a server's line, or the other person.
    pub sender_name: String,
    /// The sender's timestamp, Unix seconds (a peer's message is filed by it).
    pub sent_at: i64,
    pub text: String,
    /// When this app heard it, ms since the epoch.
    pub heard_ms: i64,
    /// A peer's message: the short form of its sender's `clientRef` (`~<ref> ` before its text), by which both apps'
    /// filings are of one message.
    pub reference: Option<String>,
}

const COLUMNS: &str = "id, chat_room_id, source, sender_key, sender_name, sent_at, text, heard_ms, reference";

fn message_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<MeshMessage> {
    Ok(MeshMessage {
        id: row.get(0)?,
        chat_room_id: row.get(1)?,
        source: row.get(2)?,
        sender_key: row.get(3)?,
        sender_name: row.get(4)?,
        sent_at: row.get(5)?,
        text: row.get(6)?,
        heard_ms: row.get(7)?,
        reference: row.get(8)?,
    })
}

/// A message's text as compared with an event's: its words, with a numbered part's `1/3 ` and the server's
/// `… (more in the app)` taken off (docs/interfaces/Chat-Mesh.md, fitting).
pub(crate) fn comparable(text: &str) -> String {
    let mut text = text.trim();
    if let Some((number, rest)) = text.split_once(' ') {
        let part = number.split_once('/').is_some_and(|(at, of)| {
            !at.is_empty() && !of.is_empty() && (at.bytes().chain(of.bytes())).all(|b| b.is_ascii_digit())
        });
        if part {
            text = rest;
        }
    }
    let text = text.strip_suffix("… (more in the app)").unwrap_or(text);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Store {
    /// Keep a message that came by the mesh; false when it was kept before (a radio sends a message again when its
    /// acknowledgement is lost).
    ///
    /// # Errors
    ///
    /// Returns an error when the row cannot be written.
    pub fn mesh_keep(&self, message: &MeshMessage) -> Result<bool, Error> {
        let heard = if message.heard_ms > 0 {
            message.heard_ms
        } else {
            now_ms()
        };
        let added = self
            .conn
            .execute(
                "INSERT OR IGNORE INTO mesh_message (chat_room_id, source, sender_key, sender_name, sent_at, text, heard_ms,
                    reference)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    message.chat_room_id,
                    message.source,
                    message.sender_key,
                    message.sender_name,
                    message.sent_at,
                    message.text,
                    heard,
                    message.reference
                ],
            )
            .map_err(failed("mesh message not kept"))?;
        Ok(added > 0)
    }

    /// The messages that came by the mesh, of one room or all, oldest heard first.
    pub fn mesh_messages(&self, chat_room_id: Option<&str>) -> Vec<MeshMessage> {
        match chat_room_id {
            Some(room) => self.rows(
                "mesh messages",
                &format!("SELECT {COLUMNS} FROM mesh_message WHERE chat_room_id = ?1 ORDER BY heard_ms, id"),
                params![room],
                message_of,
            ),
            None => self.rows(
                "mesh messages",
                &format!("SELECT {COLUMNS} FROM mesh_message ORDER BY heard_ms, id"),
                [],
                message_of,
            ),
        }
    }

    /// The direct rooms' messages from other apps not filed yet.
    pub fn mesh_unfiled(&self) -> Vec<MeshMessage> {
        self.rows(
            "mesh messages to file",
            &format!("SELECT {COLUMNS} FROM mesh_message WHERE source = ?1 ORDER BY heard_ms, id"),
            params![super::mesh::MESH_PEER],
            message_of,
        )
    }

    /// Remove a message that came by the mesh (filed, or replaced by its event).
    ///
    /// # Errors
    ///
    /// Returns an error when the row cannot be deleted.
    pub fn mesh_remove(&self, id: i64) -> Result<bool, Error> {
        self.conn
            .execute("DELETE FROM mesh_message WHERE id = ?1", params![id])
            .map(|count| count > 0)
            .map_err(failed("mesh message not removed"))
    }

    /// The server's lines of a room heard before `before_ms`, replaced by a read of the room's latest events from the
    /// server: whatever its radio sent was an event of the room by then. Gives how many went.
    ///
    /// # Errors
    ///
    /// Returns an error when the rows cannot be deleted.
    pub fn mesh_replaced(&self, chat_room_id: &str, before_ms: i64) -> Result<usize, Error> {
        self.conn
            .execute(
                "DELETE FROM mesh_message WHERE chat_room_id = ?1 AND source = ?2 AND heard_ms < ?3",
                params![chat_room_id, MESH_SERVER, before_ms],
            )
            .map_err(failed("mesh messages not replaced"))
    }

    /// The server's lines of a room that an event written now (its JSON) stands for, removed: those whose text is
    /// within the event's text.
    pub(crate) fn mesh_replaced_by(&self, chat_room_id: &str, event_json: &str) -> rusqlite::Result<usize> {
        let lines: Vec<(i64, String)> = {
            let mut statement = self
                .conn
                .prepare_cached("SELECT id, text FROM mesh_message WHERE chat_room_id = ?1 AND source = ?2")?;
            let rows = statement.query_map(params![chat_room_id, MESH_SERVER], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        if lines.is_empty() {
            return Ok(0);
        }
        let event: serde_json::Value = serde_json::from_str(event_json).unwrap_or_default();
        let event = comparable(event["bodyText"].as_str().unwrap_or_default());
        if event.is_empty() {
            return Ok(0);
        }
        let mut removed = 0;
        for (id, text) in lines {
            let line = comparable(&text);
            if !line.is_empty() && event.contains(&line) {
                removed += self
                    .conn
                    .execute("DELETE FROM mesh_message WHERE id = ?1", params![id])?;
            }
        }
        Ok(removed)
    }

    /// A value of the radio's state kept by name.
    pub fn mesh_state(&self, name: &str) -> Option<String> {
        self.rows(
            "mesh state",
            "SELECT value FROM mesh_state WHERE name = ?1",
            params![name],
            |row| row.get(0),
        )
        .into_iter()
        .next()
    }

    /// Keep a value of the radio's state by name; none removes it.
    ///
    /// # Errors
    ///
    /// Returns an error when the row cannot be written.
    pub fn set_mesh_state(&self, name: &str, value: Option<&str>) -> Result<(), Error> {
        match value {
            Some(value) => self.conn.execute(
                "INSERT INTO mesh_state (name, value) VALUES (?1, ?2)
                ON CONFLICT (name) DO UPDATE SET value = excluded.value",
                params![name, value],
            ),
            None => self
                .conn
                .execute("DELETE FROM mesh_state WHERE name = ?1", params![name]),
        }
        .map(|_| ())
        .map_err(failed("mesh state not kept"))
    }

    /// The next value of a counter kept by name, kept before it is given (a command's MAC counter, which the server
    /// takes only rising): 1 the first time.
    ///
    /// # Errors
    ///
    /// Returns an error when the counter cannot be kept.
    pub fn mesh_next_counter(&self, name: &str) -> Result<u32, Error> {
        self.atomic(|store| {
            let last: u32 = store.mesh_state(name).and_then(|value| value.parse().ok()).unwrap_or(0);
            let next = last
                .checked_add(1)
                .ok_or_else(|| Error::new("The command counter is used up"))?;
            store.set_mesh_state(name, Some(&next.to_string()))?;
            Ok(next)
        })
    }
}
