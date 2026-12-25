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

//! The worker socket (plans/archive/Assist-Presenter.md §2.2, D13, D23): the fixed set of messages between a node and a
//! browser worker. The node dials the worker (`ws://`, `Authorization: Bearer <token>`); every message is one JSON text
//! frame with a `type`. No DevTools message crosses it.
//!
//! | Direction | `type` | Fields |
//! |---|---|---|
//! | worker → node | `hello` | `workerId`, `version`, `maxSessions`, `sessions`, `sandbox` (`ok`, or why sessions are refused) |
//! | worker → node | `room` | `sessions`, `maxSessions`; every [`ROOM_SECONDS`] |
//! | node → worker | `ping` | none; every [`ROOM_SECONDS`]. A worker ends a connection's sessions after [`SILENT_SECONDS`] with nothing from it |
//! | node → worker | `start` | `id`, `session`, `size` `{width, height, scale}`, `origins` (the server's, `scheme://host:port`), `external`, `allow`, `block`, `certPins` (SPKI sha256 base64 of the server's leaf, trusted besides the system's), `signIn` `{path, key}`, `home` (a path), `actPreviewMs`, `redactKeys` (the conf's, for pictures and reads); the reply has `captureTitle` |
//! | node → worker | `command` | `id`, `session`, `command` (a `moqui_llm::browser::BrowserCommand` as JSON) |
//! | node → worker | `call` | `id`, `session`, `path` (the call page and its query), `key` (the chat user's one-time key), `signIn` (its path), `audio`: the call tab opens, joins the call and captures the content tab (AP2) |
//! | node → worker | `picture` | `id`, `picture` (a name for `stop`), `size`, `origins`, `certPins`, `signIn`, `home` (the page's path), `view` (its user's: [`super::picture`]), `side`, `looks` (several pictures of it), `redactKeys`: a picture of a page as its user, in a browser of its own that is gone when the reply goes; the reply has `png` and what it shows |
//! | node → worker | `stop` | `picture`: that picture ends at once, with the error `stopped`; no reply of its own |
//! | node → worker | `end` | `id`, `session`, `reason` |
//! | worker → node | `reply` | `id`, `ok`; with `ok` the answer (`text`, `url`, `title`, `internal`), else `error` (one of [`ERRORS`]) and `message` |
//! | worker → node | `event` | `session`, `event` `nav` with `url`, `title`, `internal` |
//! | worker → node | `ended` | `session`, `reason` (`exited`, `silent`, `ended`) |
//!
//! The sign-in: the worker navigates the content tab to the origin's `signIn.path` and, holding that request in
//! `Fetch`, sends it on as a POST with `key=<signIn.key>` in its body, so the one-time key is in no URL or log line.

use serde_json::{json, Value};

/// Seconds between the worker's `room` and the node's `ping`.
pub const ROOM_SECONDS: u64 = 10;
/// Seconds of silence from its node after which a worker ends that connection's sessions.
pub const SILENT_SECONDS: u64 = 30;
/// What a child worker says first on its standard output, before the port it listens on.
pub const PORT_LINE: &str = "browser worker port ";
/// The `error` values of a failed `reply`.
pub const ERRORS: [&str; 10] = [
    "busy",
    "sandbox",
    "notFound",
    "refused",
    "failed",
    "badRequest",
    // a picture: the page is kept from agents, or what may be shown of it could not be told
    "kept",
    "unproved",
    // the browser did not get to the page as its user; the user stopped it
    "unopened",
    "stopped",
];

/// The `type` of `message`, or empty.
#[must_use]
pub fn type_of(message: &Value) -> &str {
    message.get("type").and_then(Value::as_str).unwrap_or("")
}

/// A failed reply.
#[must_use]
pub fn refusal(id: &Value, error: &str, message: &str) -> Value {
    json!({ "type": "reply", "id": id, "ok": false, "error": error, "message": message })
}

/// A reply with `answer`'s fields.
#[must_use]
pub fn answer(id: &Value, answer: Value) -> Value {
    let mut out = json!({ "type": "reply", "id": id, "ok": true });
    if let (Some(out), Value::Object(fields)) = (out.as_object_mut(), answer) {
        out.extend(fields);
    }
    out
}

/// The network policy of a session, from a `start` message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    /// The server's own origins, `scheme://host:port`, always reachable (internal addresses included).
    pub origins: Vec<String>,
    /// Public addresses too.
    pub external: bool,
    /// When not empty, the only external domains reachable (a domain matches itself and its subdomains).
    pub allow: Vec<String>,
    /// External domains refused.
    pub block: Vec<String>,
}

impl Policy {
    #[must_use]
    pub fn from_start(start: &Value) -> Self {
        let list = |name: &str| -> Vec<String> {
            start
                .get(name)
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|item| item.trim().trim_end_matches('/').to_ascii_lowercase())
                        .filter(|item| !item.is_empty())
                        .collect()
                })
                .unwrap_or_default()
        };
        Self {
            origins: list("origins"),
            external: start.get("external").and_then(Value::as_bool).unwrap_or(false),
            allow: list("allow"),
            block: list("block"),
        }
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({ "origins": self.origins, "external": self.external, "allow": self.allow, "block": self.block })
    }
}
