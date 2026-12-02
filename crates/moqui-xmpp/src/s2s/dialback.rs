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

//! Server dialback (XEP-0220) with keys made as XEP-0185 says: the fallback when a peer's certificate does not prove
//! its domain (plans/archive/JMP-Chat.md §4.2).
//!
//! The originating server sends `<db:result>` with a key over its stream to the receiving server; the receiving server
//! asks the originating domain's authoritative server, over a stream of its own, whether the key is right
//! (`<db:verify>`); and answers the result `valid` or `invalid`. A key is an HMAC of the two domains and the stream's
//! id under the node's dialback secret, so any node holding the secret answers for it with nothing kept. One stream
//! carries a result for each pair of domains it is used for (piggybacking).

use hmac::{KeyInit, Mac};
use minidom::Element;
use sha2::{Digest, Sha256};

use crate::ns;
use crate::session::xml::{attr, E};

/// The dialback key (XEP-0185 §3): HMAC-SHA256 under the hex SHA-256 of the secret, over the receiving domain, the
/// originating domain and the stream id with a space between each, in hex.
pub fn key(secret: &[u8], receiving: &str, originating: &str, stream_id: &str) -> String {
    let hashed = hex(&Sha256::digest(secret));
    let mut mac = hmac::Hmac::<Sha256>::new_from_slice(hashed.as_bytes()).expect("HMAC takes a key of any length");
    mac.update(format!("{receiving} {originating} {stream_id}").as_bytes());
    hex(&mac.finalize().into_bytes())
}

/// Whether `given` is the key of the receiving and originating domains and the stream id, compared in constant time.
pub fn is_key(secret: &[u8], receiving: &str, originating: &str, stream_id: &str, given: &str) -> bool {
    let expected = key(secret, receiving, originating, stream_id);
    let given = given.trim().to_ascii_lowercase();
    if expected.len() != given.len() {
        return false;
    }
    expected
        .bytes()
        .zip(given.bytes())
        .fold(0_u8, |diff, (a, b)| diff | (a ^ b))
        == 0
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Which dialback element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `<db:result>`: from the originating server with a key, or the receiving server's answer.
    Result,
    /// `<db:verify>`: from the receiving server to the authoritative one with a key and stream id, or its answer.
    Verify,
}

/// A dialback element read from a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialback {
    pub kind: Kind,
    pub from: String,
    pub to: String,
    /// The stream id, on `<db:verify>`.
    pub id: String,
    /// The key, on a request.
    pub key: String,
    /// `valid`, `invalid` or `error` on an answer; empty on a request.
    pub answer: String,
}

impl Dialback {
    /// The dialback element `element` is, or None.
    pub fn parse(element: &Element) -> Option<Dialback> {
        let kind = match element.name() {
            "result" if element.ns() == ns::DIALBACK => Kind::Result,
            "verify" if element.ns() == ns::DIALBACK => Kind::Verify,
            _ => return None,
        };
        Some(Dialback {
            kind,
            from: attr(element, "from").to_lowercase(),
            to: attr(element, "to").to_lowercase(),
            id: attr(element, "id"),
            key: element.text().trim().to_string(),
            answer: attr(element, "type"),
        })
    }

    pub fn is_request(&self) -> bool {
        self.answer.is_empty()
    }
}

/// The originating server's `<db:result>` with its key.
pub fn result_request(from: &str, to: &str, key: &str) -> Element {
    E::new("result", ns::DIALBACK)
        .a("from", from)
        .a("to", to)
        .t(key)
        .build()
}

/// The receiving server's answer to a `<db:result>`: `valid` or `invalid`.
pub fn result_answer(from: &str, to: &str, valid: bool) -> Element {
    E::new("result", ns::DIALBACK)
        .a("from", from)
        .a("to", to)
        .a("type", if valid { "valid" } else { "invalid" })
        .build()
}

/// An error answer to a `<db:result>` (XEP-0220 §2.4): `condition` of the stanza errors, such as `item-not-found` for
/// a domain that is not served here or `remote-server-not-found` for one that cannot be asked.
pub fn result_error(from: &str, to: &str, condition: &str) -> Element {
    E::new("result", ns::DIALBACK)
        .a("from", from)
        .a("to", to)
        .a("type", "error")
        .c(E::new("error", ns::DIALBACK)
            .a("type", "cancel")
            .c(E::new(condition, ns::STANZAS)))
        .build()
}

/// The receiving server's `<db:verify>` to the authoritative server.
pub fn verify_request(from: &str, to: &str, id: &str, key: &str) -> Element {
    E::new("verify", ns::DIALBACK)
        .a("from", from)
        .a("to", to)
        .a("id", id)
        .t(key)
        .build()
}

/// The authoritative server's answer to a `<db:verify>`.
pub fn verify_answer(from: &str, to: &str, id: &str, valid: bool) -> Element {
    E::new("verify", ns::DIALBACK)
        .a("from", from)
        .a("to", to)
        .a("id", id)
        .a("type", if valid { "valid" } else { "invalid" })
        .build()
}
