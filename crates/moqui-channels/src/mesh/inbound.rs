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

//! What comes in on a radio (plans/archive/Chat-Mesh.md §4.3).
//!
//! - **A direct message** names its sender as its network does (MeshCore: a 6-byte prefix of its key), resolved
//!   through the radio's contacts as they are now: a name two contacts share is refused (logged, never posted), as is
//!   one no contact has. Then by who the full key is (`MeshServices.find#Sender`):
//!   - a **registered address**: the line ([`super::line`]) as its user. Posting goes through `post#Line`, which posts
//!     as the user with a `CeoInbound` mapping, so a chat command (`!status`, tag 0) reaches the command dispatch as a
//!     verified bridged sender (the adapter declares `sender_verified`); an mr-moqui app's line (`<room>~<ref> text`,
//!     plans/archive/Chat-Mesh.md §4.7) is posted with the `clientRef` `mesh.<ref>` and answered `~<ref> <eventSeq>
//!     <tag>`;
//!   - a key linked to no one: a link code (`link <code>`, or the 8 digits alone) links it; one whose external actor
//!     was added to rooms has the line too, without `to` and `!`, and posts as that external actor through
//!     `ingest#Event`; anyone else is a **stranger**: silence, unless the radio's `strangersEnabled`, then one line of
//!     help at most once a day for a key (and at most [`STRANGERS_AN_HOUR`] a radio).
//! - **A line that changes what the radio follows** (`follow`, `unfollow`, `quiet`) is taken once, by its sender's time or
//!   packet (`accept#Line`, its `followOnly`): the same one heard again changes nothing.
//! - **A channel message** of a channel a room is mapped to is posted through `ingest#Event` as the name before its
//!   colon (where the network puts the sender in the text, as MeshCore does; else the sending node as its driver shows
//!   it, a radio running Meshtastic's `Ann (!a1b2c3d4)`), an external actor with no key behind it (`name:<name>`):
//!   nothing verifies it. Past [`NEW_NAMES_A_DAY`] names new to a bridge, one no one has yet is posted under a person all
//!   of them share, the name before what it said.
//!
//! - **Admin over a mesh** (plans/archive/Chat-Mesh.md §4.6, CM6; moqui-core's `mesh_admin`): from a registered
//!   address, every command line (`!<command>`, and a confirmation number when one waits for the address) passes the
//!   replay checks first (`MeshAdminServices.accept#Line`: the sender timestamp, or the packet's id where the network's
//!   messages carry no time, the line's hash, an app's command MAC, the wait after failures) and is posted
//!   under the event id it was accepted with, by which the node finds it;
//!   `unlock` and `where` pass them too and are answered here, never posted to a room (a code stays out of the room);
//!   `lock` and `lock all` are taken whatever the address's state, since they only take access away.
//!
//! The answers go back as direct messages, fitted ([`super::fit`]), with no wait for their acknowledgements.

use std::collections::BTreeMap;

use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;
use moqui_mesh::{ChannelRef, MeshError, MeshNetwork, NetworkTraits, NodeKey, PacketMark, SenderMatch};
use serde_json::{json, Value as Json};

use super::fit::fit;
use super::line::{bare_code, parse, AppRoom, Line};
use super::radio::{fingerprint, stamp, Session, REPLY_FLIGHT_WAIT};
use super::{now_millis, Inner, LinkTry};
use crate::sms::with_mark;
use moqui_core::service::mesh_admin;

const MESH: &str = "org.moqui.chat.MeshServices";
const MESH_ADMIN: &str = "org.moqui.chat.MeshAdminServices";
/// The one answer of a refusal, as chat commands give it.
pub const REFUSED: &str = "That is not available here.";
/// The most strangers a radio answers an hour, whatever their keys.
pub const STRANGERS_AN_HOUR: u32 = 10;
/// The most names new on a bridge's channels that become people of their own in a day.
pub const NEW_NAMES_A_DAY: i64 = 50;
/// Who a name past that is posted as, on every channel of the bridge: no name a radio gives reads as this id.
const OTHERS_ID: &str = "name:";
const OTHERS_NAME: &str = "Others on the mesh";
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

/// The part of an event's id that says which of its sender's messages it is, from what the message's own packet carries:
/// the same each time the packet is heard, however late. A message whose packet carries nothing goes by when it was heard.
fn mark_text(mark: PacketMark, sent_at: u32) -> String {
    match mark {
        PacketMark::Id(id) => format!("p{id:08x}"),
        PacketMark::SenderTime | PacketMark::None => sent_at.to_string(),
    }
}

/// One direct message's sender and the work of its line.
struct Incoming<'a> {
    inner: &'a Inner,
    session: &'a Session,
    key: NodeKey,
    hex: String,
    name: String,
    sent_at: u32,
    mark: PacketMark,
    /// The line as it came, with an app's MAC suffix: what the replay checks read.
    raw: String,
    sender: Json,
}

impl Incoming<'_> {
    fn bridge(&self) -> &str {
        &self.session.row.chat_bridge_id
    }

    /// An answer to the sender, fitted; what did not fit is kept for `more`.
    fn reply(&self, text: &str) {
        let fitted = fit(text, self.session.radio.traits().direct_text_max);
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
            self.inner.keep_more(self.bridge(), &self.hex, fitted.rest, None);
        }
    }

    fn call(&self, service: &str, values: Json) -> Result<Json, String> {
        crate::call(&format!("{MESH}.{service}"), params(values)).map(|out| json_of(&out))
    }

    fn call_admin(&self, service: &str, values: Json) -> Result<Json, String> {
        crate::call(&format!("{MESH_ADMIN}.{service}"), params(values)).map(|out| json_of(&out))
    }

    /// The id this message is posted under, whichever room its line goes to: its sender's key, what its packet carries
    /// and the line as it came (a radio that begins its packet ids anew says other words under one).
    fn event_id(&self) -> String {
        format!(
            "dm:{}:{}:{}",
            self.hex.get(..12).unwrap_or_default(),
            mark_text(self.mark, self.sent_at),
            short_hash(&self.raw)
        )
    }

    /// The sender's own time for the message, in seconds; none on a network whose messages carry none, never when it
    /// was heard.
    fn sender_stamp(&self) -> Option<i64> {
        (self.mark == PacketMark::SenderTime).then(|| i64::from(self.sent_at))
    }

    /// The packet's id, on a network whose messages carry one in place of a time.
    fn packet_id(&self) -> Option<i64> {
        match self.mark {
            PacketMark::Id(id) => Some(i64::from(id)),
            PacketMark::SenderTime | PacketMark::None => None,
        }
    }

    /// The message this one was posted as before, if it was: the room and its number there. Asked before a line follows a
    /// room to post in it, so the same one heard again follows nothing anew.
    fn posted_before(&self) -> Option<(String, Option<i64>)> {
        let facade = moqui_core::context::ExecutionContext::with_current(|ec| ec.factory().entity()).flatten()?;
        let row = facade
            .find("moqui.chat.ChatEventExternal")
            .and_then(|find| {
                find.eq("chatBridgeId", Value::string(self.bridge()))
                    .eq("externalEventId", Value::string(self.event_id()))
                    .condition(Condition::like(
                        "externalRoomId",
                        Value::string(format!("follow:{}#%", self.hex)),
                    ))
                    .disable_authz()
                    .list()
            })
            .map(|rows| rows.values().first().cloned());
        match row {
            Ok(row) => row.map(|row| {
                let seq = row.get("eventSeq").and_then(|seq| to_plain_string(seq).parse().ok());
                (row.get("chatRoomId").map(to_plain_string).unwrap_or_default(), seq)
            }),
            Err(error) => {
                tracing::warn!(
                    "Mesh radio of bridge {}: whether a line was posted before was not read: {error}",
                    self.bridge()
                );
                None
            }
        }
    }

    /// The replay checks of this message's line (§4.6 item 6), kept under `event_id` when it is to be posted: true
    /// when accepted. A refusal is answered vaguely; a line seen before is dropped with no answer.
    fn accepted(&self, event_id: Option<&str>) -> bool {
        self.accepted_as(event_id, false)
    }

    /// The same for a line that only changes what the radio follows, of a registered address or of a key in rooms: seen
    /// once and in order, whatever else its address needs for a command.
    fn accepted_once(&self) -> bool {
        self.accepted_as(None, true)
    }

    fn accepted_as(&self, event_id: Option<&str>, follow_only: bool) -> bool {
        self.is_accepted(&self.check_line(event_id, follow_only))
    }

    fn check_line(&self, event_id: Option<&str>, follow_only: bool) -> Result<Json, String> {
        self.call_admin(
            "accept#Line",
            json!({"externalKey": self.hex, "senderStamp": self.sender_stamp(), "packetId": self.packet_id(),
                "text": self.raw, "externalEventId": event_id, "chatBridgeId": self.bridge(),
                "followOnly": follow_only}),
        )
    }

    /// Whether [`Self::check_line`]'s answer is that the line is accepted; what a refusal says is sent.
    fn is_accepted(&self, out: &Result<Json, String>) -> bool {
        match out.as_ref().ok().and_then(|out| word(out, "outcome")) {
            Some("accepted") => true,
            // seen before, a counter used before, an earlier timestamp: dropped with no answer
            Some("dropped") => false,
            // a radio whose clock is ahead or far behind, or whose message came without its packet's id, is told so, its
            // line not taken
            Some("clockAhead" | "clockBehind" | "noMark") => {
                self.reply(out.as_ref().ok().and_then(|out| word(out, "text")).unwrap_or(REFUSED));
                false
            }
            _ => {
                if let Err(error) = out {
                    tracing::warn!(
                        "Mesh radio of bridge {}: a line from {} was not checked: {error}",
                        self.bridge(),
                        fingerprint(&self.key)
                    );
                }
                self.reply(REFUSED);
                false
            }
        }
    }

    /// The user's room with the node, for a line to it: the replay checks first, under the id the line is posted as, so
    /// the node finds it accepted. None when it is not, which is answered here. Both are one transaction, so a line whose
    /// room could not be opened was not seen yet and may come again.
    fn open_node(&self) -> Option<Result<Json, String>> {
        let event_id = self.event_id();
        let (mut checked, mut refused) = (None, None);
        let opened = moqui_core::context::ExecutionContext::with_current(|ec| ec.factory().entity())
            .flatten()
            .ok_or_else(|| LibError::new("no database"))
            .and_then(|facade| {
                moqui_core::service::chat_bridge::force_new(&facade, "moqui.chat.MeshAdminLine", || {
                    let line = self.check_line(Some(&event_id), false);
                    let is_accepted = line.as_ref().is_ok_and(|out| word(out, "outcome") == Some("accepted"));
                    checked = Some(line);
                    if !is_accepted {
                        return Ok(None);
                    }
                    let values = json!({"chatBridgeId": self.bridge(), "externalKey": self.hex, "kind": "node"});
                    let room = self.call_as_user("open#FollowedRoom", values).map_err(LibError::new)?;
                    if let Some(reason) = word(&room, "reasonCode") {
                        let error = LibError::new(reason);
                        refused = Some(room);
                        return Err(error);
                    }
                    Ok(Some(room))
                })
            });
        match opened {
            Ok(Some(room)) => Some(Ok(room)),
            Ok(None) => {
                checked.map(|line| self.is_accepted(&line));
                None
            }
            Err(error) => Some(refused.ok_or_else(|| error.to_string())),
        }
    }

    /// An admin line answered here: `service` of MeshAdminServices, with the bridge it came through, its answer sent
    /// back; an empty answer (a `lock` dropped as a replay) sends nothing.
    fn admin(&self, service: &str, mut values: Json) {
        values["chatBridgeId"] = json!(self.bridge());
        match self.call_admin(service, values) {
            Ok(out) => match out.get("text").and_then(Json::as_str) {
                Some("") => {}
                Some(text) => self.reply(text),
                None => self.reply(REFUSED),
            },
            Err(error) => self.failed(service, &error),
        }
    }

    /// The service run as the address's user (their room with the node, a direct room they make).
    fn call_as_user(&self, service: &str, values: Json) -> Result<Json, String> {
        let user = word(&self.sender, "userId").unwrap_or_default().to_string();
        moqui_core::user::as_user(&user, || self.call(service, values))
            .unwrap_or_else(|| Err(format!("user {user} not found, or their account is closed")))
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
            Line::More => match self.inner.take_more(self.bridge(), &self.hex, &self.follow_rooms()) {
                Some(rest) => self.reply(&rest),
                None => self.reply("Nothing more."),
            },
            Line::Post { tag, text } => self.post(Some(tag), &text),
            Line::Bare(text) => self.post(None, &text),
            Line::Follow(_) | Line::Unfollow(_) | Line::Quiet { .. } if !self.accepted_once() => {}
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
                    self.inner.drop_more(self.bridge(), &self.hex);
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
            Line::To { .. } if linked && self.posted_before().is_some() => {}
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
            Line::Command(command) if linked => match self.open_node() {
                None => {}
                Some(Ok(out)) if word(&out, "reasonCode").is_none() => {
                    self.post(out.get("tagNum").and_then(Json::as_i64).or(Some(0)), &command);
                }
                Some(Ok(_)) => self.reply(REFUSED),
                Some(Err(error)) => self.failed("command", &error),
            },
            Line::Unlock(code) if linked => {
                if self.accepted(None) {
                    self.admin(
                        "unlock#Session",
                        json!({"externalKey": self.hex, "code": code, "senderStamp": self.sender_stamp()}),
                    );
                }
            }
            // it only takes access away: taken whatever the address's state
            Line::Lock { all } if linked => self.admin(
                "lock#Session",
                json!({"externalKey": self.hex, "all": all, "text": self.raw, "senderStamp": self.sender_stamp(),
                    "packetId": self.packet_id()}),
            ),
            Line::Where if linked => {
                if self.accepted(None) {
                    self.admin("get#Where", json!({"externalKey": self.hex}));
                }
            }
            Line::AppPost { room, reference, text } if linked => self.app_post(room, &reference, &text),
            // what an external person may not: a person to write to, a command, admin, an app's line
            Line::To { .. }
            | Line::Command(_)
            | Line::Unlock(_)
            | Line::Lock { .. }
            | Line::Where
            | Line::AppPost { .. } => {
                self.reply(REFUSED);
            }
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

    /// `post#Line` of `text` to the follow tagged `tag` (else the room used last), under this message's event id, with
    /// the `clientRef` an app's line gives.
    fn post_line(&self, tag: Option<i64>, text: &str, client_ref: Option<&str>) -> Result<Json, String> {
        let event = self.event_id();
        let values = json!({"chatBridgeId": self.bridge(), "externalKey": self.hex, "tagNum": tag, "text": text,
            "externalEventId": event, "originDate": i64::from(self.sent_at) * 1000, "displayName": self.name,
            "clientRef": client_ref});
        // the bridge's transport mark: the radio authenticated the sender, for ingest#Event's external path
        with_mark(self.bridge(), || self.call("post#Line", values))
    }

    /// An app's line (plans/archive/Chat-Mesh.md §4.7): to the follow tagged so, or to the room of that id (followed
    /// first); posted with the `clientRef` `mesh.<ref>`, so the app's later send over IP is a duplicate; answered
    /// `~<ref> <eventSeq> <tag>`, or `~<ref> no <reasonCode>`. To the node's room (tag 0) it is a command, and passes the
    /// replay checks first, as `!<command>` does. One posted before follows no room again: it is answered as the first was,
    /// while its room is followed.
    fn app_post(&self, room: AppRoom, reference: &str, text: &str) {
        let refused = |reason: &str| self.reply(&format!("~{reference} no {reason}"));
        if text.is_empty() {
            return refused("empty");
        }
        if matches!(room, AppRoom::Id(_)) {
            if let Some((room, seq)) = self.posted_before() {
                let follows = self.follows();
                let follow = follows.iter().find(|follow| word(follow, "chatRoomId") == Some(&room));
                if let (Some(seq), Some(tag)) = (seq, follow.and_then(|follow| follow.get("tagNum")?.as_i64())) {
                    self.reply(&format!("~{reference} {seq} {tag}"));
                }
                return;
            }
        }
        let opened = match room {
            AppRoom::Tag(0) => match self.open_node() {
                Some(opened) => opened,
                None => return,
            },
            AppRoom::Tag(tag) => Ok(json!({"tagNum": tag})),
            AppRoom::Id(chat_room_id) => self.call(
                "store#Follow",
                json!({"chatBridgeId": self.bridge(), "externalKey": self.hex, "chatRoomId": chat_room_id}),
            ),
        };
        let opened = match opened {
            Ok(out) => out,
            Err(error) => {
                tracing::warn!(
                    "Mesh radio of bridge {}: an app's line from {} was not read: {error}",
                    self.bridge(),
                    fingerprint(&self.key)
                );
                return refused("refused");
            }
        };
        if let Some(reason) = word(&opened, "reasonCode") {
            return refused(reason);
        }
        let Some(tag) = opened.get("tagNum").and_then(Json::as_i64) else {
            return refused("notFound");
        };
        let client_ref = format!("mesh.{reference}");
        match self.post_line(Some(tag), text, Some(&client_ref)) {
            Ok(out) => match (word(&out, "outcome"), out.get("eventSeq").and_then(Json::as_i64)) {
                (Some("accepted" | "duplicate"), Some(seq)) => {
                    let tag = out.get("tagNum").and_then(Json::as_i64).unwrap_or(tag);
                    self.reply(&format!("~{reference} {seq} {tag}"));
                }
                _ => refused(word(&out, "reasonCode").unwrap_or("refused")),
            },
            Err(error) => {
                tracing::warn!(
                    "Mesh radio of bridge {}: an app's line from {} was not posted: {error}",
                    self.bridge(),
                    fingerprint(&self.key)
                );
                refused("refused");
            }
        }
    }

    /// A line to a followed room: tag `tag`, else the room used last.
    fn post(&self, tag: Option<i64>, text: &str) {
        let out = self.post_line(tag, text, None);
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

/// Who sent a direct message: the key the network authenticated with it (`sender_key`, a helper network's PKC
/// message), else the network's own resolution of `from` where its radios authenticate senders (MeshCore: a prefix
/// among the radio's contacts); a network that does neither resolves no one, so a node's name never posts as a
/// registered user (plans/archive/Chat-Mesh.md §4.9).
///
/// # Errors
///
/// The radio's, when it is asked.
pub fn sender_of(
    network: &dyn MeshNetwork,
    from: &NodeKey,
    sender_key: Option<&NodeKey>,
) -> Result<SenderMatch, MeshError> {
    let Some(key) = sender_key else {
        return network.resolve_sender(from);
    };
    // its name as the radio knows it, else its key: the key alone says who it is
    let name = network
        .contacts()
        .ok()
        .and_then(|contacts| contacts.into_iter().find(|contact| &contact.key == key))
        .map_or_else(|| key.to_hex(), |contact| contact.name);
    Ok(SenderMatch::One { key: key.clone(), name })
}

/// A direct message to the server's radio. See the module notes. The name the sender is heard as.
pub fn direct(
    inner: &Inner,
    session: &Session,
    from: &NodeKey,
    sender_key: Option<&NodeKey>,
    (sent_at, mark): (u32, PacketMark),
    text: &str,
) -> String {
    let bridge = &session.row.chat_bridge_id;
    let (key, name) = match sender_of(&*session.radio.core, from, sender_key) {
        Ok(SenderMatch::One { key, name }) => (key, name),
        Ok(SenderMatch::Ambiguous) => {
            // the radio cannot tell which contact sent it: refused, never posted (plans/archive/Chat-Mesh.md §4.3)
            tracing::warn!(
                "Mesh radio of bridge {bridge}: a direct message from {from} was refused: two contacts share that prefix"
            );
            return format!("{from} (refused: a shared prefix)");
        }
        Ok(SenderMatch::None) => {
            tracing::info!("Mesh radio of bridge {bridge}: a direct message from {from}, no contact of the radio");
            return format!("{from} (no contact)");
        }
        Err(error) => {
            tracing::warn!("Mesh radio of bridge {bridge}: the sender {from} was not looked up: {error}");
            return from.to_string();
        }
    };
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
            return name;
        }
    };
    let line = Incoming {
        inner,
        session,
        key,
        hex,
        name: name.clone(),
        sent_at,
        mark,
        raw: text.to_string(),
        sender,
    };
    let parsed = parse(text);
    if line.linked() {
        if line.sender.get("accountOpen").and_then(Json::as_bool) != Some(true) {
            line.reply(REFUSED);
        } else {
            line.dispatch(admin_parse(&line, parsed));
        }
        return name;
    }
    let code = match &parsed {
        Line::Link(code) => Some(code.trim().to_string()),
        Line::Bare(text) => bare_code(text).map(str::to_string),
        _ => None,
    };
    if let Some(code) = code {
        line.link(&code);
        return name;
    }
    let in_rooms = line.sender.get("chatActorId").and_then(Json::as_str).is_some()
        && (line.sender.get("memberRoomCount").and_then(Json::as_i64).unwrap_or(0) > 0 || !line.follows().is_empty());
    if in_rooms {
        line.dispatch(parsed);
    } else {
        // linked to no one and in no room: nothing kept for it stays
        inner.drop_more(bridge, &line.hex);
        if session.row.strangers && inner.stranger_due(&line.hex, &session.row.chat_bridge_id) {
            line.reply(STRANGER_HELP);
        }
    }
    name
}

/// A registered address's line read for the admin path (§4.6): an app's ` ~<counter>.<mac>` suffix is taken off a
/// command or admin line before it is read (the replay checks verify it on the line as it came), and a bare
/// confirmation number (`4821`, `no 4821`) goes to the node's room when one waits for the address.
fn admin_parse(line: &Incoming<'_>, parsed: Line) -> Line {
    let (bare, suffix) = mesh_admin::split_mac(&line.raw);
    if suffix.is_some() {
        let read = parse(bare);
        let admin = matches!(
            read,
            Line::Command(_)
                | Line::Unlock(_)
                | Line::Lock { .. }
                | Line::Where
                | Line::AppPost {
                    room: AppRoom::Tag(0),
                    ..
                }
        );
        if !admin && mesh_admin::confirmation_of(bare).is_none() {
            return parsed;
        }
        return confirmation_or(line, bare, read);
    }
    confirmation_or(line, bare, parsed)
}

/// `parsed`, or the confirmation number in `bare` as a command to the node when one waits for the address.
fn confirmation_or(line: &Incoming<'_>, bare: &str, parsed: Line) -> Line {
    if mesh_admin::confirmation_of(bare).is_none() {
        return parsed;
    }
    let waiting = line
        .call_admin(
            "check#ConfirmPending",
            json!({"externalKey": line.hex, "chatBridgeId": line.bridge()}),
        )
        .ok()
        .and_then(|out| out.get("waiting").and_then(Json::as_bool))
        == Some(true);
    if waiting {
        Line::Command(bare.trim().to_string())
    } else {
        parsed
    }
}

/// The sender's name and what they said, of a channel message: the name before its colon where the network puts it
/// in the text (as nothing verifies it), else the sending node's address, else `unknown`.
pub fn channel_sender(traits: &NetworkTraits, from: Option<&NodeKey>, text: &str) -> (String, String) {
    if traits.channel_sender_in_text {
        return match text.split_once(": ") {
            Some((name, said)) if !name.trim().is_empty() && name.len() <= 32 => {
                (name.trim().to_string(), said.trim().to_string())
            }
            _ => ("unknown".to_string(), text.trim().to_string()),
        };
    }
    let name = from.map_or_else(|| "unknown".to_string(), NodeKey::to_hex);
    (name, text.trim().to_string())
}

/// Whether another radio of ours posted `event` to the room that `external_room` of `bridge` is mapped to: two radios
/// that hear one packet of a channel both carry to one room post it once.
fn heard_by_another(facade: &EntityFacade, bridge: &str, external_room: &str, event: &str) -> Result<bool, LibError> {
    let open = |field: &str, value: &str| {
        facade
            .find("moqui.chat.ChatRoomBridge")?
            .eq(field, Value::string(value))
            .eq("thruDate", Value::Null)
            .disable_authz()
            .list()
    };
    let field = |row: &EntityValue, name: &str| row.get(name).map(to_plain_string).unwrap_or_default();
    let ours = open("chatBridgeId", bridge)?;
    let Some(ours) = ours
        .values()
        .iter()
        .find(|row| field(row, "externalRoomId") == external_room)
    else {
        return Ok(false);
    };
    for other in open("chatRoomId", &field(ours, "chatRoomId"))?.values() {
        let (other_bridge, room) = (field(other, "chatBridgeId"), field(other, "externalRoomId"));
        if other_bridge == bridge || !room.starts_with("ch:") {
            continue;
        }
        let posted = facade
            .find("moqui.chat.ChatEventExternal")?
            .eq("chatBridgeId", Value::string(other_bridge))
            .eq("externalRoomId", Value::string(room))
            .eq("externalEventId", Value::string(event))
            .disable_authz()
            .one()?;
        if posted.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Who `name` of a channel is on `bridge`, with what the message shows: a person of that name, or past
/// [`NEW_NAMES_A_DAY`] (or when that is not read) the one the others share, the name before the text.
fn channel_person(facade: &EntityFacade, bridge: &str, name: &str, said: &str) -> (String, String, String) {
    let id = format!("name:{name}");
    let people = || -> Result<_, LibError> {
        Ok(facade
            .find("moqui.chat.ChatExternalUser")?
            .eq("chatBridgeId", Value::string(bridge))
            .disable_authz())
    };
    let is_own = || -> Result<bool, LibError> {
        if people()?.eq("externalUserId", Value::string(&id)).one()?.is_some() {
            return Ok(true);
        }
        let day_ago = stamp(now_millis() - 24 * 3_600_000);
        let new = people()?
            .condition(Condition::like("externalUserId", Value::string("name:%")))
            .condition(Condition::greater("createdDate", day_ago))
            .count()?;
        Ok(new < NEW_NAMES_A_DAY)
    };
    match is_own() {
        Ok(true) => (id, name.to_string(), said.to_string()),
        Ok(false) => (
            OTHERS_ID.to_string(),
            OTHERS_NAME.to_string(),
            format!("{name}: {said}"),
        ),
        Err(error) => {
            tracing::warn!("Mesh radio of bridge {bridge}: the names on its channels were not read: {error}");
            (
                OTHERS_ID.to_string(),
                OTHERS_NAME.to_string(),
                format!("{name}: {said}"),
            )
        }
    }
}

/// A channel message on `channel`: to the room mapped to that channel, as its sender ([`channel_sender`]).
pub fn channel(
    inner: &Inner,
    session: &Session,
    facade: &EntityFacade,
    channel: &ChannelRef,
    from: Option<&NodeKey>,
    (sent_at, mark): (u32, PacketMark),
    text: &str,
) {
    let Some(room) = session.radio.channel_of(channel) else {
        return;
    };
    let traits = session.radio.traits();
    let (name, said) = match from {
        // a network that names the sending node: as its driver shows it (its long name as heard, with its address)
        Some(node) if !traits.channel_sender_in_text => (session.radio.core.node_label(node), text.trim().to_string()),
        _ => channel_sender(&traits, from, text),
    };
    let (name, said) = (name.as_str(), said.as_str());
    if said.is_empty() {
        return;
    }
    let bridge = &session.row.chat_bridge_id;
    let event = match (mark, from) {
        // by its sending node and packet, whatever slot the channel has on this radio
        (PacketMark::Id(_), Some(node)) => {
            format!("ch:{}:{}:{}", node.to_hex(), mark_text(mark, sent_at), short_hash(text))
        }
        _ => format!("ch:{channel}:{}:{}", mark_text(mark, sent_at), short_hash(text)),
    };
    // this node's radios one at a time, so of two that hear a packet at once the second finds it posted
    let alone = matches!(mark, PacketMark::Id(_)).then(|| lock(&inner.channel_post));
    if alone.is_some() {
        match heard_by_another(facade, bridge, &room, &event) {
            Ok(false) => {}
            Ok(true) => return,
            Err(error) => {
                tracing::warn!(
                    "Mesh radio of bridge {bridge}: whether another radio posted {event} was not read: {error}"
                );
            }
        }
    }
    let (person, shown, said) = channel_person(facade, bridge, name, said);
    let item = json!({"itemId": "1", "type": "message", "externalRoomId": room, "externalEventId": event,
        // a name with no key behind it: nothing verifies it (plans/archive/Chat-Mesh.md §4.3)
        "externalUserId": person, "displayName": shown, "text": said,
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
