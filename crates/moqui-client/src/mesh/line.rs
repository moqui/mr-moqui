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

//! The text an app and the server's radio send each other (docs/interfaces/Chat-Mesh.md, "An app's radio"):
//!
//! - **A message to a room**, the app's form of the line: `<room>~<ref> <text>`, `<room>` the room's tag among the
//!   radio's follows or `#<chatRoomId>`, `<ref>` the first 10 hex digits of the SHA-256 of the outbox operation's
//!   `clientRef` ([`short_ref`]). The server posts it as the user with the `clientRef` `mesh.<ref>`, and a later send
//!   over IP with the whole `clientRef` is answered as that message (`send#Message`).
//! - **A command to the node's room** (tag 0) is the same line with the command MAC after it when the app holds a
//!   command key: ` ~<counter>.<mac>` (plans/archive/Chat-Mesh.md §4.6, [`command_mac`]).
//! - **The server's answers**: `~<ref> <eventSeq> <tag>` (posted, or posted before), `~<ref> no <reasonCode>`
//!   (refused); a followed room's message `<tag> <sender>: <text>`, the node's `0 <answer>`, a digest `<tag> 3 new in
//!   Ops`; the server's local addresses, `Here: <host:port>, ...` (the `where` answer, also sent unasked when they
//!   change, CM15); anything else is a line of the radio's own (a link's answer, `help`).

use base64::Engine as _;
use sha2::{Digest, Sha256};

/// The hex digits of a `clientRef`'s short form.
pub const REF_LEN: usize = 10;
/// The label the command MAC is made under (moqui-core's `mesh_admin::MAC_LABEL`).
const MAC_LABEL: &[u8] = b"moqui-mesh-cmd";

/// The short form of a `clientRef` a line carries: the first [`REF_LEN`] lower-case hex digits of its SHA-256.
pub fn short_ref(client_ref: &str) -> String {
    let digest = Sha256::digest(client_ref.as_bytes());
    let mut hex = moqui_lib::codec::hex_encode(&digest);
    hex.truncate(REF_LEN);
    hex
}

/// How a line names its room: a tag of the radio's follows, or the room's id.
pub fn room_token(tag: Option<i64>, chat_room_id: &str) -> String {
    match tag {
        Some(tag) => tag.to_string(),
        None => format!("#{chat_room_id}"),
    }
}

/// The app's line to a room: `<room>~<ref> <text>`.
pub fn post_line(room: &str, reference: &str, text: &str) -> String {
    format!("{room}~{reference} {}", one_line(text))
}

/// The text of a message as one line: its line breaks as spaces (a mesh message is a line).
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The most bytes a command MAC's suffix takes: ` ~`, a counter of up to 10 digits, `.` and 11 characters.
pub const MAC_SUFFIX_MAX: usize = 2 + 10 + 1 + 11;

/// The bytes left for a message's text in a line to `room`, within `max` (the network's direct limit, 160), and less
/// the command MAC's suffix for a command that carries one.
pub fn text_room(room: &str, max: usize, with_mac: bool) -> usize {
    let mac = if with_mac { MAC_SUFFIX_MAX } else { 0 };
    max.saturating_sub(room.len() + 1 + REF_LEN + 1 + mac)
}

/// The command MAC of `text` at `counter` under `key` (plans/archive/Chat-Mesh.md §4.6, decided 2026-12-01): the first
/// 8 bytes of HMAC-SHA256 over `moqui-mesh-cmd`, a zero byte, the counter as 4 bytes big-endian and the text, in
/// unpadded base64url (11 characters).
pub fn command_mac(key: &[u8], counter: u32, text: &str) -> String {
    use hmac::{KeyInit as _, Mac as _};
    let Ok(mut mac) = hmac::Hmac::<Sha256>::new_from_slice(key) else {
        return String::new();
    };
    mac.update(MAC_LABEL);
    mac.update(&[0]);
    mac.update(&counter.to_be_bytes());
    mac.update(text.as_bytes());
    let tag = mac.finalize().into_bytes();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(tag.get(..8).unwrap_or_default())
}

/// `line` with its command MAC: ` ~<counter>.<mac>`.
pub fn with_mac(line: &str, key: &[u8], counter: u32) -> String {
    format!("{line} ~{counter}.{}", command_mac(key, counter, line))
}

/// A line from the server's radio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerLine {
    /// `~<ref> <eventSeq> <tag>`: the message of `reference` is the room's event `event_seq`, its room tag `tag`.
    Posted {
        reference: String,
        event_seq: i64,
        tag: Option<i64>,
    },
    /// `~<ref> no <reasonCode>`.
    Refused { reference: String, reason: String },
    /// `<tag> <sender>: <text>`, or the node's `0 <answer>` and a digest (no sender).
    Room { tag: i64, sender: String, text: String },
    /// `Here: <host:port>, ...`: the server's local addresses (plans/archive/Chat-Mesh.md §4.8), asked or sent unasked.
    Where(Vec<String>),
    /// Anything else: the radio's own answer.
    Other(String),
}

/// Reads a line from the server's radio.
pub fn parse_server(text: &str) -> ServerLine {
    let line = text.trim();
    if let Some(addresses) = where_addresses(line) {
        return ServerLine::Where(addresses);
    }
    if let Some(rest) = line.strip_prefix('~') {
        let mut words = rest.split_whitespace();
        let reference = words.next().unwrap_or_default();
        if reference.len() == REF_LEN && reference.bytes().all(|b| b.is_ascii_hexdigit()) {
            let reference = reference.to_ascii_lowercase();
            match (words.next(), words.next()) {
                (Some("no"), reason) => {
                    return ServerLine::Refused {
                        reference,
                        reason: reason.unwrap_or("refused").to_string(),
                    }
                }
                (Some(seq), tag) => {
                    if let Ok(event_seq) = seq.parse::<i64>() {
                        return ServerLine::Posted {
                            reference,
                            event_seq,
                            tag: tag.and_then(|tag| tag.parse().ok()),
                        };
                    }
                }
                (None, _) => {}
            }
        }
        return ServerLine::Other(line.to_string());
    }
    let Some((first, rest)) = line.split_once(' ') else {
        return ServerLine::Other(line.to_string());
    };
    let tag = match first.parse::<i64>() {
        Ok(tag) if first.len() <= 3 && first.bytes().all(|b| b.is_ascii_digit()) => tag,
        _ => return ServerLine::Other(line.to_string()),
    };
    let rest = rest.trim();
    // a sender's name is short (cut to 20 characters, with its network after it), and never the whole line
    match rest.split_once(": ") {
        Some((sender, said)) if tag != 0 && !sender.is_empty() && sender.chars().count() <= 40 => ServerLine::Room {
            tag,
            sender: sender.trim().to_string(),
            text: said.trim().to_string(),
        },
        _ => ServerLine::Room {
            tag,
            sender: String::new(),
            text: rest.to_string(),
        },
    }
}

/// The addresses of a `Here: a, b` line, each `host:port` (`[v6]:port`) with no space in it; none for another line,
/// or one with an address that is not one.
fn where_addresses(line: &str) -> Option<Vec<String>> {
    let rest = line.strip_prefix("Here: ")?;
    let addresses: Vec<String> = rest.split(',').map(str::trim).map(str::to_string).collect();
    let address = |text: &str| {
        let port = text.rsplit_once(':').map(|(host, port)| (host, port.parse::<u16>()));
        !text.contains(char::is_whitespace) && matches!(port, Some((host, Ok(port))) if !host.is_empty() && port > 0)
    };
    addresses.iter().all(|text| address(text)).then_some(addresses)
}

#[cfg(test)]
#[path = "line_tests.rs"]
mod tests;
