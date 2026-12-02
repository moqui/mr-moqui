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

//! A chat send the flusher could not send over IP, sent by the account's radio (plans/Chat-Mesh.md §4.7,
//! [`crate::sync::flush::MeshSend`]): text only, to the server's radio as the app's line (`<room>~<ref> <text>`, a
//! command to the node's room with its MAC when the app holds a command key), else, for a direct room whose other
//! person has a radio and with no acknowledgement from the server's radio, to that person's radio as plain text. The
//! operation's `mesh` says what went: `{state: sent | peer, ref, sentAt, senderKey, peerKey, peerName}`; the radio's
//! thread adds the server's answer (`acked` with its `eventSeq`, or `refused` with its reason).

use std::time::Duration;

use base64::Engine as _;
use moqui_mesh::{MeshError, MeshNetwork, NodeKey};
use serde_json::{json, Value};

use super::line::{one_line, post_line, room_token, short_ref, text_room, with_mac};
use super::radio::{now_secs, RadioLink};
use super::{command_key_entry, COUNTER_STATE};
use crate::app::Client;
use crate::store::OutboxOp;
use crate::sync::flush::MeshSend;

/// Time beyond the radio's own suggestion to wait for an acknowledgement.
const ACK_SLACK: Duration = Duration::from_secs(2);

/// The account's radio as the flusher's mesh path, when it has one open.
pub(crate) fn sender<'a>(client: &'a Client, account: &str) -> Option<Box<dyn MeshSend + 'a>> {
    let link = client.mesh.link_of(account)?;
    Some(Box::new(RadioSender { client, link }))
}

struct RadioSender<'a> {
    client: &'a Client,
    link: std::sync::Arc<RadioLink>,
}

/// Send `text` to the radio of `key` and wait for its acknowledgement; true when it came.
pub(crate) fn send_acked(link: &RadioLink, key: &str, text: &str, sent_at: u32) -> bool {
    let Some(node) = NodeKey::from_hex(key) else {
        return false;
    };
    let mut sent = link.core.send_direct(&node, text, sent_at, 0);
    if matches!(sent, Err(MeshError::UnknownNode)) {
        // not a contact yet (a new radio, a full table): kept, and tried again
        if let Err(err) = link.core.keep_contact(&node, "") {
            tracing::info!(
                "Mesh radio of {}: {} not kept as a contact: {err}",
                link.account,
                super::radio::fingerprint(key)
            );
        }
        sent = link.core.send_direct(&node, text, sent_at, 0);
    }
    match sent {
        Ok(direct) => link.wait_ack(direct.ack, direct.timeout + ACK_SLACK),
        Err(err) => {
            tracing::info!(
                "Mesh radio of {}: not sent to {}: {err}",
                link.account,
                super::radio::fingerprint(key)
            );
            false
        }
    }
}

/// Why a send's parameters do not go by mesh, which carries a line of plain text: a reply to a message, mentions,
/// formatting, cards or records; none when they are plain text.
fn not_plain(params: &Value) -> Option<&'static str> {
    let set = |name: &str| match &params[name] {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        _ => true,
    };
    if set("replyToEventSeq") {
        return Some("A reply to a message waits for the connection");
    }
    if [
        "forwardOfChatRoomId",
        "forwardOfEventSeq",
        "encryptedJson",
        "recordList",
        "richJson",
        "chatAttachmentIds",
    ]
    .iter()
    .any(|name| set(name))
    {
        return Some("Only plain text goes by mesh: this waits for the connection");
    }
    let body = params["body"].as_str().unwrap_or_default();
    if body.contains("data-mention-id") {
        return Some("A message with mentions waits for the connection");
    }
    // the editor's paragraphs and line breaks are plain text; any other tag is formatting
    let mut rest = body.to_string();
    for tag in ["<p>", "</p>", "<br>", "<br/>", "<br />"] {
        rest = rest.replace(tag, " ");
    }
    if rest.contains('<') {
        return Some("A formatted message waits for the connection");
    }
    None
}

impl RadioSender<'_> {
    /// The command key the app holds for this account, when it has one.
    fn command_key(&self) -> Option<Vec<u8>> {
        let key = self.client.keys().get(&command_key_entry(&self.link.account))?;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(key.trim()).ok()
    }
}

impl MeshSend for RadioSender<'_> {
    fn send(&self, op: &OutboxOp, payload: &Value) -> Result<Value, String> {
        let link = &self.link;
        if !link.core.is_connected() {
            return Err("The radio is not connected".to_string());
        }
        let own = link.own_key().ok_or("The radio has not answered yet")?;
        let config = link.config();
        if config.address(&own).is_none() {
            return Err("This radio is not linked to the account".to_string());
        }
        if payload["hasFiles"].as_bool() == Some(true) {
            return Err("A message with files waits for the connection".to_string());
        }
        if payload["sealed"].as_bool() == Some(true) || payload["encrypted"].as_bool() == Some(true) {
            return Err("This room is end-to-end encrypted: it is not carried on the mesh".to_string());
        }
        if !payload["threadRootEventSeq"].is_null() {
            return Err("A reply in a thread waits for the connection".to_string());
        }
        if let Some(why) = not_plain(&payload["params"]) {
            return Err(why.to_string());
        }
        let room = payload["chatRoomId"].as_str().unwrap_or_default();
        let text = one_line(payload["text"].as_str().unwrap_or_default());
        if room.is_empty() || text.is_empty() {
            return Err("Only a message's text goes by mesh".to_string());
        }
        let reference = short_ref(&op.id);
        let tag = config.tag_of(&own, room);
        let token = room_token(tag, room);
        // the node's room takes commands: with the MAC when the app holds a command key (§4.6)
        let command_key = if tag == Some(0) { self.command_key() } else { None };
        let room_for_text = text_room(&token, config.direct_max, command_key.is_some());
        if text.len() > room_for_text {
            return Err(format!(
                "Too long for the mesh: {} of {room_for_text} bytes",
                text.len()
            ));
        }
        let mut line = post_line(&token, &reference, &text);
        if let Some(key) = command_key {
            let counter = self
                .client
                .with_store(&link.account, |store| store.mesh_next_counter(COUNTER_STATE))
                .ok_or("The account's data is not open")?
                .map_err(|err| err.to_string())?;
            line = with_mac(&line, &key, counter);
        }
        if line.len() > config.direct_max {
            return Err(format!(
                "Too long for the mesh: {} of {room_for_text} bytes",
                text.len()
            ));
        }
        // the first try's timestamp on each try, so the server and the other app take a try again as the same message
        let sent_at = payload["meshTry"]["sentAt"]
            .as_u64()
            .and_then(|at| u32::try_from(at).ok())
            .unwrap_or_else(now_secs);
        let now = crate::store::now_ms();
        for (key, _) in &config.radios {
            if send_acked(link, key, &line, sent_at) {
                return Ok(json!({ "state": "sent", "ref": reference, "sentAt": sent_at, "at": now,
                    "senderKey": own }));
            }
        }
        // no acknowledgement from the server's radio: a direct room's message to the other person's radio, to be
        // filed by both when IP returns (§4.7, decided 2026-12-01)
        if let Some(peer) = config
            .peers
            .iter()
            .find(|peer| peer.chat_room_id == room && !peer.encrypted)
        {
            // with its reference, so both apps' filings are of one message however often it went
            let peer_text = format!("~{reference} {text}");
            if peer_text.len() <= config.direct_max {
                for key in &peer.keys {
                    if send_acked(link, key, &peer_text, sent_at) {
                        return Ok(json!({ "state": "peer", "ref": reference, "sentAt": sent_at, "at": now,
                            "senderKey": own, "peerKey": key, "peerName": peer.name }));
                    }
                }
            }
        }
        Err("No answer by mesh".to_string())
    }
}
