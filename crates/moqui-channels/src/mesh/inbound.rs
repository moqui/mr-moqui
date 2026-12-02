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

//! What comes in on a radio (plans/Chat-Mesh.md §4.3).
//!
//! - **A direct message** names its sender by a 6-byte prefix of its key, resolved through the radio's contacts as they
//!   are now: a prefix two contacts share is refused (logged, never posted), as is one no contact has. Then by who the
//!   full key is (`MeshServices.find#Sender`):
//!   - a **registered address**: the line ([`super::line`]) as its user. Posting goes through `post#Line`, which posts
//!     as the user with a `CeoInbound` mapping, so a chat command (`!status`, tag 0) reaches the command dispatch as a
//!     verified bridged sender (the adapter declares `sender_verified`);
//!   - a key linked to no one: a link code (`link <code>`, or the 8 digits alone) links it; one whose external actor
//!     was added to rooms has the line too, without `to` and `!`, and posts as that external actor through
//!     `ingest#Event`; anyone else is a **stranger**: silence, unless the radio's `strangersEnabled`, then one line of
//!     help at most once a day for a key (and at most [`STRANGERS_AN_HOUR`] a radio).
//! - **A channel message** of a channel a room is mapped to is posted through `ingest#Event` as the name before its
//!   colon, an external actor with no key behind it (`name:<name>`): nothing verifies it.
//!
//! The answers go back as direct messages, fitted ([`super::fit`]), with no wait for their acknowledgements.

use std::collections::BTreeMap;

use moqui_lib::object::Value;
use moqui_mesh::meshcore::PrefixMatch;
use moqui_mesh::NodeKey;
use serde_json::{json, Value as Json};

use super::fit::{fit, DIRECT_MAX};
use super::line::{bare_code, parse, Line};
use super::radio::{fingerprint, Session, REPLY_FLIGHT_WAIT};
use super::{Inner, LinkTry};
use crate::sms::with_mark;

const MESH: &str = "org.moqui.chat.MeshServices";
/// The one answer of a refusal, as chat commands give it.
pub const REFUSED: &str = "That is not available here.";
/// The most strangers a radio answers an hour, whatever their keys.
pub const STRANGERS_AN_HOUR: u32 = 10;
/// The help a stranger gets, when the radio answers strangers.
pub const STRANGER_HELP: &str =
    "This radio is a Moqui server's. To use it, link your radio: Settings > Chat > Mesh in the app shows a code to send here.";

fn help(linked: bool) -> &'static str {
    if linked {
        "rooms | 1 text: post to room 1 | text: to the last room | to NAME text | follow ROOM | unfollow 1 | quiet 2h, quiet off | more | !CMD: server commands"
    } else {
        "rooms | 1 text: post to room 1 | text: to the last room | follow ROOM | unfollow 1 | quiet 2h, quiet off | more"
    }
}

/// A service's answer as JSON, for reading.
fn json_of(out: &BTreeMap<String, Value>) -> Json {
    let map: moqui_lib::object::ValueMap = out.iter().map(|(key, value)| (key.clone(), value.clone())).collect();
    moqui_lib::json::to_json(&Value::Map(map))
}

fn params(values: Json) -> BTreeMap<String, Value> {
    crate::groupme::parameters(&values)
}

fn word<'a>(out: &'a Json, key: &str) -> Option<&'a str> {
    out.get(key).and_then(Json::as_str).filter(|text| !text.is_empty())
}

/// A short hash of `text`, for an event's id.
fn short_hash(text: &str) -> String {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, text.as_bytes());
    digest
        .as_ref()
        .iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// One direct message's sender and the work of its line.
struct Incoming<'a> {
    inner: &'a Inner,
    session: &'a Session,
    key: NodeKey,
    hex: String,
    name: String,
    sent_at: u32,
    sender: Json,
}

impl Incoming<'_> {
    fn bridge(&self) -> &str {
        &self.session.row.chat_bridge_id
    }

    /// An answer to the sender, fitted; what did not fit is kept for `more`.
    fn reply(&self, text: &str) {
        let fitted = fit(text, DIRECT_MAX);
        // within the answers' ceiling and limit, else the busy line once, else nothing (CM4)
        let (parts, whole, _hold) = self.session.radio.answer_parts(&self.hex, fitted.parts);
        for part in &parts {
            if let Err(error) = self.session.radio.send_direct(&self.key, part, 0, REPLY_FLIGHT_WAIT) {
                tracing::warn!(
                    "Mesh radio of bridge {}: an answer to {} was not sent: {error}",
                    self.bridge(),
                    fingerprint(&self.key)
                );
                return;
            }
        }
        if whole {
            self.inner.keep_more(&self.hex, fitted.rest, None);
        }
    }

    fn call(&self, service: &str, values: Json) -> Result<Json, String> {
        crate::call(&format!("{MESH}.{service}"), params(values)).map(|out| json_of(&out))
    }

    /// The service run as the address's user (their room with the node, a direct room they make).
    fn call_as_user(&self, service: &str, values: Json) -> Result<Json, String> {
        let user = word(&self.sender, "userId").unwrap_or_default().to_string();
        moqui_core::user::as_user(&user, || self.call(service, values))
            .unwrap_or_else(|| Err(format!("user {user} not found")))
    }

    fn linked(&self) -> bool {
        self.sender.get("linked").and_then(Json::as_bool) == Some(true)
    }

    /// The rooms the key follows now and is still a member of.
    fn follow_rooms(&self) -> Vec<String> {
        self.follows()
            .iter()
            .filter(|follow| follow.get("member").and_then(Json::as_bool) == Some(true))
            .filter_map(|follow| word(follow, "chatRoomId").map(str::to_string))
            .collect()
    }

    fn follows(&self) -> Vec<Json> {
        self.sender
            .get("followList")
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default()
    }

    /// The line, by its sender: a registered address's user, or a key in rooms it was added to.
    fn dispatch(&self, line: Line) {
        let linked = self.linked();
        match line {
            Line::Empty => {}
            Line::Help => self.reply(help(linked)),
            Line::Invalid(what) => self.reply(what),
            Line::Rooms => {
                let mut follows = self.follows();
                follows.sort_by_key(|follow| follow.get("tagNum").and_then(Json::as_i64).unwrap_or(0));
                if follows.is_empty() {
                    self.reply("No rooms followed yet: follow ROOM, a room you are in");
                } else {
                    let list: Vec<String> = follows
                        .iter()
                        .map(|follow| {
                            format!(
                                "{} {}",
                                follow.get("tagNum").and_then(Json::as_i64).unwrap_or(0),
                                word(follow, "roomName").unwrap_or("?")
                            )
                        })
                        .collect();
                    self.reply(&list.join(", "));
                }
            }
            Line::More => match self.inner.take_more(&self.hex, &self.follow_rooms()) {
                Some(rest) => self.reply(&rest),
                None => self.reply("Nothing more."),
            },
            Line::Post { tag, text } => self.post(Some(tag), &text),
            Line::Bare(text) => self.post(None, &text),
            Line::Follow(room) => match self.call(
                "store#Follow",
                json!({"chatBridgeId": self.bridge(), "externalKey": self.hex, "roomName": room}),
            ) {
                Ok(out) => self.followed(&out, &room),
                Err(error) => self.failed("follow", &error),
            },
            Line::Unfollow(tag) => match self.call(
                "end#Follow",
                json!({"chatBridgeId": self.bridge(), "externalKey": self.hex, "tagNum": tag}),
            ) {
                Ok(out) if word(&out, "reasonCode").is_none() => {
                    self.inner.drop_more(&self.hex);
                    self.reply(&format!("Unfollowed {tag} {}", word(&out, "roomName").unwrap_or_default()));
                }
                Ok(_) => self.reply(&format!("No room {tag}: send rooms")),
                Err(error) => self.failed("unfollow", &error),
            },
            Line::Quiet { tag, minutes } => match self.call(
                "set#Quiet",
                json!({"chatBridgeId": self.bridge(), "externalKey": self.hex, "tagNum": tag, "minutes": minutes.unwrap_or(0)}),
            ) {
                Ok(out) if word(&out, "reasonCode").is_none() => self.reply(&match minutes {
                    Some(minutes) if minutes % 60 == 0 => format!("Quiet for {} h", minutes / 60),
                    Some(minutes) => format!("Quiet for {minutes} min"),
                    None => "Quiet off".to_string(),
                }),
                Ok(_) => self.reply(&match tag {
                    Some(tag) => format!("No room {tag}: send rooms"),
                    None => "No rooms followed yet".to_string(),
                }),
                Err(error) => self.failed("quiet", &error),
            },
            Line::To { name, text } if linked => match self.call_as_user(
                "open#FollowedRoom",
                json!({"chatBridgeId": self.bridge(), "externalKey": self.hex, "kind": "person", "personName": name}),
            ) {
                Ok(out) => match word(&out, "reasonCode") {
                    None => {
                        let tag = out.get("tagNum").and_then(Json::as_i64);
                        self.post(tag, &text);
                        if out.get("created").and_then(Json::as_bool) == Some(true) {
                            self.reply(&format!(
                                "{} {}: answers come here",
                                tag.unwrap_or(0),
                                word(&out, "roomName").unwrap_or(&name)
                            ));
                        }
                    }
                    Some("ambiguous") => self.reply(&format!("{name}: which one? {}", matches(&out))),
                    Some("notFound") => self.reply(&format!("No one called {name}")),
                    Some(_) => self.reply(REFUSED),
                },
                Err(error) => self.failed("to", &error),
            },
            Line::Command(command) if linked => match self.call_as_user(
                "open#FollowedRoom",
                json!({"chatBridgeId": self.bridge(), "externalKey": self.hex, "kind": "node"}),
            ) {
                Ok(out) if word(&out, "reasonCode").is_none() => {
                    self.post(out.get("tagNum").and_then(Json::as_i64).or(Some(0)), &command)
                }
                Ok(_) => self.reply(REFUSED),
                Err(error) => self.failed("command", &error),
            },
            // what an external person may not: a person to write to, a command
            Line::To { .. } | Line::Command(_) => self.reply(REFUSED),
            Line::Link(_) => self.reply(&format!(
                "This radio is linked to {} already",
                word(&self.sender, "userName").unwrap_or("you")
            )),
        }
    }

    fn followed(&self, out: &Json, room: &str) {
        match word(out, "reasonCode") {
            None => {
                let tag = out.get("tagNum").and_then(Json::as_i64).unwrap_or(0);
                let name = word(out, "roomName").unwrap_or(room);
                if out.get("created").and_then(Json::as_bool) == Some(true) {
                    self.reply(&format!("{tag} {name}"));
                } else {
                    self.reply(&format!("{tag} {name}, followed already"));
                }
            }
            Some("ambiguous") => self.reply(&format!("{room}: which one? {}", matches(out))),
            Some("encryptedRoom") => self.reply("That room is end-to-end encrypted: it is not carried on the mesh"),
            Some("timerOn") => self.reply("That room's messages disappear: it is not carried on the mesh"),
            Some("tooMany") => self.reply("20 rooms followed already: unfollow one first"),
            Some(_) => self.reply(&format!("No room {room} that you are in")),
        }
    }

    fn failed(&self, what: &str, error: &str) {
        tracing::warn!(
            "Mesh radio of bridge {}: {what} from {} failed: {error}",
            self.bridge(),
            fingerprint(&self.key)
        );
        self.reply("That did not go: try again");
    }

    /// A line to a followed room: tag `tag`, else the room used last.
    fn post(&self, tag: Option<i64>, text: &str) {
        let event = format!(
            "dm:{}:{}:{}",
            self.hex.get(..12).unwrap_or_default(),
            self.sent_at,
            short_hash(text)
        );
        let values = json!({"chatBridgeId": self.bridge(), "externalKey": self.hex, "tagNum": tag, "text": text,
            "externalEventId": event, "originDate": i64::from(self.sent_at) * 1000, "displayName": self.name});
        // the bridge's transport mark: the radio authenticated the sender, for ingest#Event's external path
        let out = with_mark(self.bridge(), || self.call("post#Line", values));
        match out {
            Ok(out) => match (word(&out, "outcome"), word(&out, "reasonCode")) {
                (Some("accepted" | "duplicate"), _) => {}
                (_, Some("noTag")) => self.reply(&format!("No room {}: send rooms", tag.unwrap_or(0))),
                (_, Some("noRoom")) => self.reply("No room yet: follow ROOM, then send to it; help for more"),
                (_, Some("notMember")) => self.reply(&format!(
                    "You are no longer in {}: unfollowed",
                    word(&out, "roomName").unwrap_or("that room")
                )),
                (_, Some(reason)) => {
                    tracing::info!(
                        "Mesh radio of bridge {}: a line from {} was not posted: {reason}",
                        self.bridge(),
                        fingerprint(&self.key)
                    );
                    self.reply(REFUSED);
                }
                _ => self.reply(REFUSED),
            },
            Err(error) => self.failed("a line", &error),
        }
    }

    /// A link code from a radio linked to no one.
    fn link(&self, code: &str) {
        match self.inner.link_try(&self.hex, self.bridge()) {
            LinkTry::Read => {}
            LinkTry::KeyLimited | LinkTry::RadioLimited { tell: false } => return,
            LinkTry::RadioLimited { tell: true } => {
                return self.reply("Too many wrong codes on this radio: try again in an hour");
            }
        }
        let out = match self.call(
            "link#Address",
            json!({"chatBridgeId": self.bridge(), "externalKey": self.hex, "addressName": self.name, "linkCode": code}),
        ) {
            Ok(out) => out,
            Err(error) => return self.failed("link", &error),
        };
        match word(&out, "reasonCode") {
            None => {
                self.inner.link_done(&self.hex);
                // its later messages must be readable whatever the table holds: a favourite contact (CM0)
                if let Err(error) = self.session.radio.core.keep_contact(&self.key, &self.name) {
                    tracing::warn!(
                        "Mesh radio of bridge {}: {} was linked but not kept as a contact: {error}",
                        self.bridge(),
                        fingerprint(&self.key)
                    );
                }
                self.reply(&format!(
                    "Linked to {}. Send help for what you can do here",
                    word(&out, "userName").unwrap_or("your account")
                ));
            }
            Some("linkedAlready") => self.reply(&format!(
                "This radio is linked to {} already",
                word(&out, "userName").unwrap_or("you")
            )),
            Some("keyLinked") => self.reply("This radio is linked to another account: unlink it there first"),
            Some(_) => {
                self.inner.link_failed(&self.hex, self.bridge());
                self.reply("That code is not good: get a new one in Settings > Chat > Mesh");
            }
        }
    }
}

fn matches(out: &Json) -> String {
    out.get("matchList")
        .and_then(Json::as_array)
        .map(|names| names.iter().filter_map(Json::as_str).collect::<Vec<_>>().join(", "))
        .unwrap_or_default()
}

/// A direct message to the server's radio. See the module notes. The name the sender is heard as.
pub fn direct(inner: &Inner, session: &Session, from: &NodeKey, sent_at: u32, text: &str) -> String {
    let bridge = &session.row.chat_bridge_id;
    let prefix: Option<[u8; 6]> = from.0.as_slice().try_into().ok();
    let resolved = match prefix.map(|prefix| session.radio.core.resolve_prefix(&prefix)) {
        Some(Ok(PrefixMatch::One(contact))) => contact,
        Some(Ok(PrefixMatch::Ambiguous)) => {
            // the radio cannot tell which contact sent it: refused, never posted (plans/Chat-Mesh.md §4.3)
            tracing::warn!(
                "Mesh radio of bridge {bridge}: a direct message from {from} was refused: two contacts share that prefix"
            );
            return format!("{from} (refused: a shared prefix)");
        }
        Some(Ok(PrefixMatch::None)) => {
            tracing::info!("Mesh radio of bridge {bridge}: a direct message from {from}, no contact of the radio");
            return format!("{from} (no contact)");
        }
        Some(Err(error)) => {
            tracing::warn!("Mesh radio of bridge {bridge}: the sender {from} was not looked up: {error}");
            return from.to_string();
        }
        None => return from.to_string(),
    };
    let key = NodeKey(resolved.key.0.to_vec());
    let hex = key.to_hex();
    let sender = match crate::call(
        &format!("{MESH}.find#Sender"),
        params(json!({"chatBridgeId": bridge, "externalKey": hex})),
    ) {
        Ok(out) => json_of(&out),
        Err(error) => {
            tracing::warn!(
                "Mesh radio of bridge {bridge}: who {} is was not read: {error}",
                fingerprint(&key)
            );
            return resolved.name;
        }
    };
    let line = Incoming {
        inner,
        session,
        key,
        hex,
        name: resolved.name.clone(),
        sent_at,
        sender,
    };
    let parsed = parse(text);
    if line.linked() {
        if line.sender.get("accountOpen").and_then(Json::as_bool) != Some(true) {
            line.reply(REFUSED);
        } else {
            line.dispatch(parsed);
        }
        return resolved.name;
    }
    let code = match &parsed {
        Line::Link(code) => Some(code.trim().to_string()),
        Line::Bare(text) => bare_code(text).map(str::to_string),
        _ => None,
    };
    if let Some(code) = code {
        line.link(&code);
        return resolved.name;
    }
    let in_rooms = line.sender.get("chatActorId").and_then(Json::as_str).is_some()
        && (line.sender.get("memberRoomCount").and_then(Json::as_i64).unwrap_or(0) > 0 || !line.follows().is_empty());
    if in_rooms {
        line.dispatch(parsed);
    } else {
        // linked to no one and in no room: nothing kept for it stays
        inner.drop_more(&line.hex);
        if session.row.strangers && inner.stranger_due(&line.hex, &session.row.chat_bridge_id) {
            line.reply(STRANGER_HELP);
        }
    }
    resolved.name
}

/// A channel message on slot `slot`: to the room mapped to that channel, as the name before its colon.
pub fn channel(session: &Session, slot: u8, sent_at: u32, text: &str) {
    let Some(room) = session.radio.channel_of(slot) else {
        return;
    };
    let (name, said) = match text.split_once(": ") {
        Some((name, said)) if !name.trim().is_empty() && name.len() <= 32 => (name.trim(), said.trim()),
        _ => ("unknown", text.trim()),
    };
    if said.is_empty() {
        return;
    }
    let bridge = &session.row.chat_bridge_id;
    let event = format!("ch:{slot}:{sent_at}:{}", short_hash(text));
    let item = json!({"itemId": "1", "type": "message", "externalRoomId": room, "externalEventId": event,
        // a name with no key behind it: nothing verifies it (plans/Chat-Mesh.md §4.3)
        "externalUserId": format!("name:{name}"), "displayName": name, "text": said,
        "originDate": i64::from(sent_at) * 1000});
    let values = params(
        json!({"chatBridgeId": bridge, "transactionId": event, "transportVerified": true,
        "itemList": [item]}),
    );
    let out = with_mark(bridge, || {
        crate::call("org.moqui.chat.ChatBridgeServices.ingest#Event", values)
    });
    match out {
        Ok(out) => {
            let out = json_of(&out);
            let outcome = out
                .get("outcomeList")
                .and_then(Json::as_array)
                .and_then(|list| list.first())
                .cloned()
                .unwrap_or(Json::Null);
            if !matches!(word(&outcome, "outcome"), Some("accepted" | "duplicate" | "echo")) {
                tracing::info!(
                    "Mesh radio of bridge {bridge}: a channel message on {room} was not posted: {}",
                    word(&outcome, "reasonCode").unwrap_or("rejected")
                );
            }
        }
        Err(error) => {
            tracing::warn!("Mesh radio of bridge {bridge}: a channel message on {room} was not posted: {error}")
        }
    }
}
