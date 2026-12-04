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

//! A message from the Mac as the bridge layer's input (plans/archive/Comms-Messaging2.md §5, "In"), whether a webhook named it
//! (fetched by its guid on the adapter's own connection) or the catch-up or the recheck read it. Each change has
//! transaction and event ids of its own, so a repeat is dropped and a later change is not:
//!
//! - a message of another person: transaction `bb:<guid>`, its text, its files as `media` (the Mac's attachment
//!   addresses, without the password), `threadOriginatorGuid` as the reply's target; an edit (`dateEdited`)
//!   `bb:<guid>:e:<dateEdited>`; an unsend (`dateRetracted`) `bb:<guid>:u`;
//! - our own (`isFromMe`): a guid that is a send's of this server is our echo, left, and its `dateDelivered`,
//!   `dateRead` and error are `note#DeliveryReceipt`; another is held (the webhook usually comes before the send
//!   returns its guid) until it is [`HOLD_MILLIS`] old, then it was sent on the iPhone or the Mac and is the owner's
//!   (`ownerEcho`); an edit or unsend of either made on the iPhone or the Mac is the owner's too, with the ids of
//!   another person's (one this server sent is a delivery's remote id, so an echo), and an unsend of a message never
//!   taken is left;
//! - a tapback: `IMessageServices.receive#Tapback`, deduped by the tapback's own guid;
//! - a group's new name: `ensure#Room` renames its room;
//! - a text the Mac passes on from the paired iPhone (an `SMS;` or `RCS;` chat, a handle whose service is SMS): left,
//!   as it stays on the user's SMS bridge.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use moqui_core::entity::EntityFacade;
use moqui_core::service::chat_bridge::BridgeInfo;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::{json, Value as Json};

use super::api::{guid_of, valid_guid};
use super::{address_id, key_of_tapback, room_of_guid, Config, Inner, Room, TAPBACKS};

/// How long a message of ours the Mac has, not yet known as a send's, is held before it is taken as the owner's own.
pub const HOLD_MILLIS: i64 = 3 * 60_000;
/// The most files of one message taken.
const MAX_FILES: usize = 10;

/// What became of a message from the Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// Stored (`ingest#Event` answered; a refusal of the item for what it is counts, as another try changes nothing).
    Stored,
    /// Left on purpose: our echo, a text through the iPhone, a room not carried.
    Left,
    /// One of ours not yet known as a send's: decided once it is [`HOLD_MILLIS`] old. A catch-up's mark stops before it.
    Held,
    /// Not stored: the server's own failure. A catch-up's mark stops before it.
    Failed,
}

/// One bridge's input, as one webhook, catch-up or recheck works it.
pub struct Inbound<'a> {
    inner: &'a Inner,
    facade: &'a EntityFacade,
    bridge: &'a BridgeInfo,
    config: &'a Config,
    /// Now, in epoch milliseconds (a test's clock).
    now: i64,
    /// The rooms `ensure#Room` answered, by external room id: their mapping, or none when refused for the room limit.
    rooms: RefCell<HashMap<String, Option<String>>>,
}

fn text_field(value: &Json, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn millis(value: &Json, key: &str) -> Option<i64> {
    value.get(key).and_then(Json::as_i64).filter(|at| *at > 0)
}

/// A message's chats: `chats` (a fetched message's and a query's), else `chat`.
fn chats_of(message: &Json) -> Vec<Json> {
    match message.get("chats") {
        Some(Json::Array(list)) => list.clone(),
        _ => message
            .get("chat")
            .filter(|chat| chat.is_object())
            .cloned()
            .into_iter()
            .collect(),
    }
}

/// A tapback's change: whether it adds, and its reaction key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tapback {
    pub add: bool,
    pub key: String,
}

/// The tapback a message is, from its `associatedMessageType` (`love` to `question` add, `-love` to `-question` take
/// back; 2000 to 2005 and 3000 to 3005 the same as numbers; 2006 and 3006 an iOS 18 emoji tapback, its emoji only in the
/// text, "Reacted 😀 to …"). None for a message that is not a tapback, and for a sticker or an emoji tapback whose emoji
/// is not in its text.
pub fn tapback_of(message: &Json) -> Option<Option<Tapback>> {
    let kind = message.get("associatedMessageType")?;
    let named = |name: &str, add: bool| {
        key_of_tapback(name).map(|key| Tapback {
            add,
            key: key.to_string(),
        })
    };
    match kind {
        Json::String(text) if text.trim().is_empty() => None,
        Json::String(text) => {
            let text = text.trim();
            if let Ok(number) = text.parse::<i64>() {
                return tapback_of(&json!({"associatedMessageType": number, "text": message.get("text")}));
            }
            Some(match text.strip_prefix('-') {
                Some(name) => named(name, false),
                None => named(text, true),
            })
        }
        Json::Number(number) => {
            let number = number.as_i64().unwrap_or(0);
            if number == 0 {
                return None;
            }
            let index = |base: i64| usize::try_from(number - base).ok().and_then(|at| TAPBACKS.get(at));
            Some(match number {
                2000..=2005 => index(2000).and_then(|(name, _)| named(name, true)),
                3000..=3005 => index(3000).and_then(|(name, _)| named(name, false)),
                2006 | 3006 => {
                    emoji_of(text_field(message, "text").as_deref().unwrap_or_default()).map(|key| Tapback {
                        add: number == 2006,
                        key,
                    })
                }
                _ => None,
            })
        }
        _ => None,
    }
}

/// The emoji of an emoji tapback's text: after "Reacted " (an add) or "Removed " (not confirmed), up to the next space.
fn emoji_of(text: &str) -> Option<String> {
    let rest = text
        .strip_prefix("Reacted ")
        .or_else(|| text.strip_prefix("Removed "))?;
    let rest = rest
        .strip_prefix("a ")
        .or_else(|| rest.strip_prefix("an "))
        .unwrap_or(rest);
    let emoji: String = rest.split(' ').next().unwrap_or_default().chars().take(16).collect();
    let pictographic = emoji.chars().any(|c| !c.is_ascii() && !c.is_alphanumeric());
    (pictographic && !emoji.contains(['<', '>'])).then_some(emoji)
}

/// The message guid a tapback names (`p:<part>/<guid>`, `bp:<guid>`, or the guid alone).
pub fn target_of(associated: &str) -> Option<String> {
    let guid = match associated.split_once('/') {
        Some((_, guid)) => guid,
        None => associated.strip_prefix("bp:").unwrap_or(associated),
    };
    valid_guid(guid).then(|| guid.to_string())
}

impl<'a> Inbound<'a> {
    pub fn new(
        inner: &'a Inner,
        facade: &'a EntityFacade,
        bridge: &'a BridgeInfo,
        config: &'a Config,
        now: i64,
    ) -> Self {
        Self {
            inner,
            facade,
            bridge,
            config,
            now,
            rooms: RefCell::new(HashMap::new()),
        }
    }

    fn id(&self) -> &str {
        &self.bridge.chat_bridge_id
    }

    /// One message from the Mac. `from_webhook`: one of ours not yet known as a send's is held whatever its age (the
    /// catch-up decides it).
    pub fn apply(&self, message: &Json, from_webhook: bool) -> Taken {
        let Some(guid) = guid_of(message) else {
            return Taken::Left;
        };
        let from_me = message.get("isFromMe").and_then(Json::as_bool) == Some(true);
        let chat = chats_of(message).into_iter().next();
        let (room, chat_guid) = match &chat {
            Some(chat) => {
                let guid_text = text_field(chat, "guid").unwrap_or_default();
                // an SMS; or RCS; chat: a text through the paired iPhone, which stays on the user's SMS bridge
                let Some(room) = room_of_guid(&guid_text) else {
                    return Taken::Left;
                };
                (room, Some(guid_text))
            }
            // an updated message with no chats: the room it came to before
            None => match self.known_room(&guid) {
                Some(room) => (room, None),
                None => return Taken::Left,
            },
        };
        let handle = message.get("handle").unwrap_or(&Json::Null);
        let service = text_field(handle, "service").unwrap_or_default();
        if !from_me && (service.eq_ignore_ascii_case("SMS") || service.eq_ignore_ascii_case("RCS")) {
            return Taken::Left;
        }
        let item_type = message.get("itemType").and_then(Json::as_i64).unwrap_or(0);
        if item_type == 2 {
            // a group's new name: its room's, unless its owner named it
            let name = text_field(message, "groupTitle");
            let chat = chat.unwrap_or(Json::Null);
            return match self.ensure(&room, &chat, chat_guid.as_deref(), name) {
                Ok(_) => Taken::Left,
                Err(()) => Taken::Failed,
            };
        }
        if item_type != 0 {
            return Taken::Left;
        }
        let chat = chat.unwrap_or(Json::Null);
        if let Some(tapback) = tapback_of(message) {
            return match tapback {
                Some(tapback) => self.tapback(message, &guid, &room, &tapback, from_me),
                None => Taken::Left,
            };
        }
        if from_me {
            self.ours(message, &guid, &room, &chat, chat_guid.as_deref(), from_webhook)
        } else {
            self.theirs(message, &guid, &room, &chat, chat_guid.as_deref())
        }
    }

    /// The room of a message this bridge had before.
    fn known_room(&self, guid: &str) -> Option<Room> {
        let row = self
            .facade
            .find("moqui.chat.ChatEventExternal")
            .and_then(|find| {
                find.eq("chatBridgeId", Value::string(self.id()))
                    .eq("externalEventId", Value::string(guid))
                    .disable_authz()
                    .list()
            })
            .ok()?;
        row.values()
            .iter()
            .find_map(|row| row.get("externalRoomId").map(to_plain_string))
            .and_then(|external| Room::parse(&external))
    }

    /// Whether the bridge has an event of `guid` in `external`.
    fn known(&self, external: &str, guid: &str) -> bool {
        self.facade
            .find("moqui.chat.ChatEventExternal")
            .and_then(|find| {
                find.eq("chatBridgeId", Value::string(self.id()))
                    .eq("externalRoomId", Value::string(external))
                    .eq("externalEventId", Value::string(guid))
                    .disable_authz()
                    .count()
            })
            .is_ok_and(|count| count > 0)
    }

    /// Whether `guid` is a send's of this server: a delivery's remote id, or a part of a message it sent.
    fn ours_sent(&self, guid: &str) -> bool {
        let delivered = self
            .facade
            .find("moqui.chat.ChatBridgeDelivery")
            .and_then(|find| {
                find.eq("chatBridgeId", Value::string(self.id()))
                    .eq("remoteEventId", Value::string(guid))
                    .disable_authz()
                    .count()
            })
            .unwrap_or(0);
        delivered > 0
            || self
                .facade
                .find("moqui.chat.ChatEventExternal")
                .and_then(|find| {
                    find.eq("chatBridgeId", Value::string(self.id()))
                        .eq("externalEventId", Value::string(guid))
                        .eq("originEnumId", Value::string("CeoOutbound"))
                        .disable_authz()
                        .count()
                })
                .is_ok_and(|count| count > 0)
    }

    /// The room of `room`, found or made (`ensure#Room`), once an input: its mapping, or none when refused for the room
    /// limit (left). `name` is a group's new name.
    fn ensure(
        &self,
        room: &Room,
        chat: &Json,
        chat_guid: Option<&str>,
        name: Option<String>,
    ) -> Result<Option<String>, ()> {
        let external = room.external_id();
        if name.is_none() {
            if let Some(known) = self.rooms.borrow().get(&external) {
                return Ok(known.clone());
            }
        }
        let name = name
            .or_else(|| text_field(chat, "displayName"))
            .unwrap_or_else(|| match room {
                Room::Direct(address) => address.clone(),
                Room::Group(_) => {
                    let people: Vec<String> = chat
                        .get("participants")
                        .and_then(Json::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|person| text_field(person, "address"))
                        .map(|address| address_id(&address))
                        .collect();
                    people.join(", ").chars().take(200).collect()
                }
            });
        let kind = match room {
            Room::Direct(_) => "direct",
            Room::Group(_) => "group",
        };
        let mut call = json!({"chatBridgeId": self.id(), "externalRoomId": external, "kind": kind, "name": name});
        if let Some(guid) = chat_guid {
            call["chatGuid"] = Json::String(guid.to_string());
        }
        match crate::call(
            "org.moqui.chat.IMessageServices.ensure#Room",
            crate::groupme::parameters(&call),
        ) {
            Ok(out) => {
                let mapping = out
                    .get("chatRoomBridgeId")
                    .map(to_plain_string)
                    .filter(|id| !id.is_empty());
                if mapping.is_none() {
                    let reason = out.get("reasonCode").map(to_plain_string).unwrap_or_default();
                    tracing::warn!("iMessage bridge {}: no room for {external}: {reason}", self.id());
                    if reason != "roomLimit" {
                        return Err(());
                    }
                }
                self.rooms.borrow_mut().insert(external, mapping.clone());
                Ok(mapping)
            }
            Err(error) => {
                tracing::error!(
                    "iMessage bridge {}: the room of {external} was not made: {error}",
                    self.id()
                );
                Err(())
            }
        }
    }

    /// A batch of `items` to `ingest#Event` as transaction `transaction`, under the bridge's transport mark: whether it
    /// was taken (stored; each item's own refusal is logged).
    fn ingest(&self, transaction: &str, items: Vec<Json>) -> bool {
        let call = json!({"chatBridgeId": self.id(), "transactionId": transaction, "transportVerified": true,
            "itemList": items});
        let result = crate::sms::with_mark(self.id(), || {
            crate::call(
                "org.moqui.chat.ChatBridgeServices.ingest#Event",
                crate::groupme::parameters(&call),
            )
        });
        match result {
            Ok(out) => {
                if let Some(Value::List(outcomes)) = out.get("outcomeList") {
                    for outcome in outcomes {
                        let outcome = moqui_lib::json::to_json(outcome);
                        if outcome.get("outcome").and_then(Json::as_str) == Some("rejected") {
                            tracing::warn!(
                                "iMessage bridge {}: {transaction} was refused: {} {}",
                                self.id(),
                                outcome.get("reasonCode").and_then(Json::as_str).unwrap_or_default(),
                                outcome.get("message").and_then(Json::as_str).unwrap_or_default()
                            );
                        }
                    }
                }
                true
            }
            Err(error) => {
                tracing::error!("iMessage bridge {}: {transaction} was not taken: {error}", self.id());
                false
            }
        }
    }

    /// A message's words, without the marks iMessage puts where its files are.
    fn words_of(message: &Json) -> String {
        message
            .get("text")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .replace('\u{FFFC}', "")
            .trim()
            .to_string()
    }

    /// A message's item: its words, files and reply's target. None when it has neither words nor files.
    fn message_item(&self, message: &Json, guid: &str, external: &str, sender: &str, owner_echo: bool) -> Option<Json> {
        let text = Self::words_of(message);
        let media: Vec<Json> = message
            .get("attachments")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter(|file| {
                // a link preview's payload is not a file of the message
                !text_field(file, "transferName").is_some_and(|name| name.ends_with(".pluginPayloadAttachment"))
                    && file.get("hideAttachment").and_then(Json::as_bool) != Some(true)
            })
            .filter_map(|file| {
                let guid = text_field(file, "guid").filter(|guid| valid_guid(guid))?;
                let url = self.config.attachment_url(&guid)?;
                Some(json!({"url": url, "contentType": text_field(file, "mimeType"),
                    "fileName": text_field(file, "transferName"), "maxBytes": self.config.max_inbound_media_bytes}))
            })
            .take(MAX_FILES)
            .collect();
        if text.is_empty() && media.is_empty() {
            return None;
        }
        let mut item = json!({"itemId": guid, "type": "message", "externalRoomId": external, "externalEventId": guid,
            "externalUserId": sender, "displayName": sender, "text": text});
        if !media.is_empty() {
            item["media"] = Json::Array(media);
        }
        if let Some(at) = millis(message, "dateCreated") {
            item["originDate"] = json!(at);
        }
        if let Some(reply) = text_field(message, "threadOriginatorGuid").filter(|guid| valid_guid(guid)) {
            item["replyToExternalEventId"] = Json::String(reply);
        }
        if owner_echo {
            item["ownerEcho"] = Json::Bool(true);
        }
        Some(item)
    }

    /// Another person's message: the message, then its edit and its unsend, each a change of its own.
    fn theirs(&self, message: &Json, guid: &str, room: &Room, chat: &Json, chat_guid: Option<&str>) -> Taken {
        let external = room.external_id();
        let Some(sender) = text_field(message.get("handle").unwrap_or(&Json::Null), "address").map(|a| address_id(&a))
        else {
            return Taken::Left;
        };
        match self.ensure(room, chat, chat_guid, None) {
            Ok(Some(_)) => {}
            Ok(None) => return Taken::Left,
            Err(()) => return Taken::Failed,
        }
        if millis(message, "dateRetracted").is_some() {
            // an unsend of a message never brought in changes nothing
            if !self.known(&external, guid) {
                return Taken::Left;
            }
            return self.change(message, guid, &external, &sender, false);
        }
        let Some(item) = self.message_item(message, guid, &external, &sender, false) else {
            return Taken::Left;
        };
        if !self.ingest(&format!("bb:{guid}"), vec![item]) {
            return Taken::Failed;
        }
        match self.change(message, guid, &external, &sender, false) {
            Taken::Failed => Taken::Failed,
            _ => Taken::Stored,
        }
    }

    /// A message's unsend (`dateRetracted`; transaction `bb:<guid>:u`, a `redaction` item `<guid>:u`), else its latest
    /// edit (`dateEdited`; `bb:<guid>:e:<dateEdited>`, an `edit` item `<guid>:e:<dateEdited>`), each about `<guid>`:
    /// Stored or Failed, Left when it has neither. `owner_echo`: the owner's own, made on the iPhone or the Mac. An edit
    /// or unsend this server sent has a delivery's remote id of these same ids (`deliver`), kept as the network id of its
    /// event, so `ingest#Event` takes it as an echo; one whose webhook came before its send answered is an echo by that
    /// send still under way, or an edit by the message's words already its own (`process#InboundItem`).
    fn change(&self, message: &Json, guid: &str, external: &str, sender: &str, owner_echo: bool) -> Taken {
        let (transaction, mut item) = if millis(message, "dateRetracted").is_some() {
            (
                format!("bb:{guid}:u"),
                json!({"itemId": guid, "type": "redaction", "externalRoomId": external,
                    "externalEventId": format!("{guid}:u"), "externalUserId": sender, "relatesToExternalEventId": guid}),
            )
        } else if let Some(at) = millis(message, "dateEdited") {
            let text = Self::words_of(message);
            if text.is_empty() {
                return Taken::Left;
            }
            (
                format!("bb:{guid}:e:{at}"),
                json!({"itemId": format!("{guid}:e"), "type": "edit", "externalRoomId": external,
                    "externalEventId": format!("{guid}:e:{at}"), "externalUserId": sender,
                    "relatesToExternalEventId": guid, "text": text, "originDate": at}),
            )
        } else {
            return Taken::Left;
        };
        if owner_echo {
            item["ownerEcho"] = Json::Bool(true);
        }
        if self.ingest(&transaction, vec![item]) {
            Taken::Stored
        } else {
            Taken::Failed
        }
    }

    /// One of the owner's messages on the Mac: our echo (its receipts kept), held, or the owner's own; then its edit or
    /// unsend made on the iPhone or the Mac, the owner's, whichever sent the message.
    fn ours(
        &self,
        message: &Json,
        guid: &str,
        room: &Room,
        chat: &Json,
        chat_guid: Option<&str>,
        from_webhook: bool,
    ) -> Taken {
        let error = message.get("error").and_then(Json::as_i64).unwrap_or(0);
        let external = room.external_id();
        if self.ours_sent(guid) {
            if error != 0 {
                self.receipt(
                    guid,
                    "failed",
                    Some(format!("The Mac could not send it (error {error})")),
                    None,
                );
                return Taken::Left;
            }
            if let Some(at) = millis(message, "dateDelivered") {
                self.receipt(guid, "delivered", None, Some(at));
            }
            if let Some(at) = millis(message, "dateRead") {
                self.receipt(guid, "read", None, Some(at));
            }
            return self.change(message, guid, &external, &self.own_id(), true);
        }
        // sent elsewhere and failed there: nothing of it to show
        if error != 0 {
            return Taken::Left;
        }
        // taken before: only its edit or unsend is new
        if self.known(&external, guid) {
            return self.change(message, guid, &external, &self.own_id(), true);
        }
        // unsent before it was ever taken: nothing of it to show
        if millis(message, "dateRetracted").is_some() {
            return Taken::Left;
        }
        let created = millis(message, "dateCreated").unwrap_or(0);
        if from_webhook || self.now.saturating_sub(created) < HOLD_MILLIS {
            return Taken::Held;
        }
        match self.ensure(room, chat, chat_guid, None) {
            Ok(Some(_)) => {}
            Ok(None) => return Taken::Left,
            Err(()) => return Taken::Failed,
        }
        let own = self.own_id();
        // a send of ours whose answer was lost: its echo, kept as that message's, not the owner's own a second time; an
        // edit or unsend of it made since on the iPhone or the Mac is still the owner's
        if let Some((room_id, seq)) = self.uncertain_send(message, &external) {
            if !self.keep_ours(&room_id, seq, &external, guid) {
                return Taken::Left;
            }
            return self.change(message, guid, &external, &own, true);
        }
        let Some(item) = self.message_item(message, guid, &external, &own, true) else {
            return Taken::Left;
        };
        if !self.ingest(&format!("bb:{guid}"), vec![item]) {
            return Taken::Failed;
        }
        match self.change(message, guid, &external, &own, true) {
            Taken::Failed => Taken::Failed,
            _ => Taken::Stored,
        }
    }

    /// The owner's address on the bridge: the Mac's iMessage account, else `me`.
    fn own_id(&self) -> String {
        self.inner
            .known_info(self.id(), self.config)
            .and_then(|info| info.detected_imessage)
            .map(|address| address_id(&address))
            .unwrap_or_else(|| "me".to_string())
    }

    /// The local message (room, eventSeq) of an uncertain send of this bridge (its answer was lost, so its guid is not
    /// known) that `message` of ours is: by its `tempGuid` (`mq-<idempotency key>`, a file's `-<n>` after it) when the
    /// Mac gives one, else by its words in the same room, sent within [`HOLD_MILLIS`] of it.
    fn uncertain_send(&self, message: &Json, external: &str) -> Option<(String, i64)> {
        let room_id = self
            .facade
            .find("moqui.chat.ChatRoomBridge")
            .and_then(|find| {
                find.eq("chatBridgeId", Value::string(self.id()))
                    .eq("externalRoomId", Value::string(external))
                    .eq("thruDate", Value::Null)
                    .disable_authz()
                    .list()
            })
            .ok()?
            .values()
            .iter()
            .find_map(|row| row.get("chatRoomId").map(to_plain_string))?;
        let rows = self
            .facade
            .find("moqui.chat.ChatBridgeDelivery")
            .and_then(|find| {
                find.eq("chatBridgeId", Value::string(self.id()))
                    .eq("chatRoomId", Value::string(&room_id))
                    .eq("statusEnumId", Value::string("CdsUncertain"))
                    .disable_authz()
                    .list()
            })
            .ok()?;
        let field =
            |row: &moqui_core::entity::EntityValue, name: &str| row.get(name).map(to_plain_string).unwrap_or_default();
        let seq_of = |row: &moqui_core::entity::EntityValue| field(row, "eventSeq").parse::<i64>().ok();
        if let Some(temp) =
            text_field(message, "tempGuid").and_then(|temp| temp.strip_prefix(super::TEMP_GUID).map(str::to_string))
        {
            let found = rows.values().iter().find(|row| {
                let key = field(row, "idempotencyKey");
                !key.is_empty() && (temp == key || temp.starts_with(&format!("{key}-")))
            });
            if let Some(row) = found {
                return seq_of(row).map(|seq| (room_id.clone(), seq));
            }
        }
        let words = Self::words_of(message);
        let created = millis(message, "dateCreated")?;
        if words.is_empty() {
            return None;
        }
        rows.values().iter().find_map(|row| {
            let at = row.get("lastAttemptDate").and_then(moqui_core::user::value_millis)?;
            if (at - created).abs() > HOLD_MILLIS {
                return None;
            }
            let seq = seq_of(row)?;
            let event = self
                .facade
                .find("moqui.chat.ChatEvent")
                .and_then(|find| {
                    find.eq("chatRoomId", Value::string(&room_id))
                        .eq("eventSeq", Value::I64(seq))
                        .disable_authz()
                        .one()
                })
                .ok()
                .flatten()?;
            let body = event.get("bodyText").map(to_plain_string).unwrap_or_default();
            (body.trim() == words).then(|| (room_id.clone(), seq))
        })
    }

    /// Keep `guid` as the Mac's id of our message (room, eventSeq), so a repeat, a tapback or a reply finds it: whether it
    /// was kept (a failure is logged).
    fn keep_ours(&self, room_id: &str, seq: i64, external: &str, guid: &str) -> bool {
        let now = moqui_core::user::stamp_value(self.now);
        let result = self
            .facade
            .make_value("moqui.chat.ChatEventExternal")
            .and_then(|mut row| {
                row.set_sequenced_id_primary(self.facade)?;
                row.set("chatRoomId", Value::string(room_id));
                row.set("eventSeq", Value::I64(seq));
                row.set("chatBridgeId", Value::string(self.id()));
                row.set("externalRoomId", Value::string(external));
                row.set("externalEventId", Value::string(guid));
                row.set("originEnumId", Value::string("CeoOutbound"));
                row.set("originDate", now.clone());
                row.set("createdDate", now.clone());
                row.create_if_missing(self.facade)
            });
        match result {
            Ok(_) => {
                tracing::info!(
                    "iMessage bridge {}: {guid} is the echo of {room_id}::{seq}, whose send was uncertain",
                    self.id()
                );
                true
            }
            Err(error) => {
                tracing::warn!("iMessage bridge {}: {guid} was not kept: {error}", self.id());
                false
            }
        }
    }

    /// A receipt of a message of ours (`note#DeliveryReceipt`), which a repeat does not change.
    fn receipt(&self, guid: &str, status: &str, error: Option<String>, at: Option<i64>) {
        let mut parameters = BTreeMap::from([
            ("chatBridgeId".to_string(), Value::string(self.id())),
            ("remoteEventId".to_string(), Value::string(guid)),
            ("status".to_string(), Value::string(status)),
        ]);
        if let Some(error) = error {
            parameters.insert("error".to_string(), Value::string(error));
        }
        if let Some(at) = at {
            parameters.insert("receiptDate".to_string(), moqui_core::user::stamp_value(at));
        }
        if let Err(error) = crate::call("org.moqui.chat.ChatBridgeServices.note#DeliveryReceipt", parameters) {
            tracing::warn!(
                "iMessage bridge {}: the {status} receipt of {guid} was not kept: {error}",
                self.id()
            );
        }
    }

    /// A tapback: `receive#Tapback`, deduped by the tapback's own guid.
    fn tapback(&self, message: &Json, guid: &str, room: &Room, tapback: &Tapback, from_me: bool) -> Taken {
        let Some(target) = text_field(message, "associatedMessageGuid").and_then(|text| target_of(&text)) else {
            return Taken::Left;
        };
        let sender = text_field(message.get("handle").unwrap_or(&Json::Null), "address")
            .map(|address| address_id(&address))
            .unwrap_or_default();
        if !from_me && sender.is_empty() {
            return Taken::Left;
        }
        let call = json!({"chatBridgeId": self.id(), "externalRoomId": room.external_id(), "tapbackGuid": guid,
            "targetGuid": target, "key": tapback.key, "add": tapback.add, "fromMe": from_me, "externalUserId": sender,
            "originDate": millis(message, "dateCreated")});
        let result = crate::sms::with_mark(self.id(), || {
            crate::call(
                "org.moqui.chat.IMessageServices.receive#Tapback",
                crate::groupme::parameters(&call),
            )
        });
        match result {
            Ok(out) => match out.get("outcome").map(to_plain_string).as_deref() {
                Some("sent") => Taken::Stored,
                _ => Taken::Left,
            },
            Err(error) => {
                tracing::error!("iMessage bridge {}: tapback {guid} was not taken: {error}", self.id());
                Taken::Failed
            }
        }
    }
}
