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

//! Rooms across several networks (plans/archive/Chat-Mesh.md §4.13, CM7; docs/interfaces/Chat-Bridges.md, Relays): what
//! a message one bridge brought in carries when it goes out on the room's other bridges.
//!
//! - **Its sender and network.** [`DeliveryRequest::origin_network`] is the short label of the network the sender is on
//!   (the bridge type's `optionValue`, else its `description`: `XMPP`, `SMS`), for an external actor's event going to
//!   another bridge; [`DeliveryRequest::sender_label`] gives `Ana (XMPP)`.
//! - **Its origin mark** ([`RelayMark`]), so two servers that relay the same networks do not loop: the tag of the
//!   external room it began in, then the mark of each server that relayed it, this one last
//!   ([`DeliveryRequest::relay_mark`]). Only between adapters that declare it ([`super::Capabilities::relay_marks`]: a
//!   mesh channel's), so a person on any other network cannot append one to keep a message from this server. An
//!   adapter sends it in the network's own metadata where it has one, else as its text form after the text
//!   ([`DeliveryRequest::with_relay_mark`]: ` §q7kab2.m3xdf5`). A local user's message has none.
//! - **On the way in** (`ChatBridgeServices.read#RelayMark`, from `process#InboundItem`, for a bridge that declares
//!   marks): the text form is taken out of the text and the mark kept in the item's `ChatEventExternal.metadataJson`.
//!   A message whose mark holds this server's is an echo; one whose origin is a room this room takes in directly, over
//!   a bridge that is not disabled, is a copy of what came from there (a duplicate); one that has passed [`MAX_HOPS`] servers is
//!   posted and relayed nowhere; and none goes out to the room it began in.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use moqui_db::sql::Condition;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use sha2::Digest;

use super::{capabilities_of, current_factory, param, text_of, DeliveryRequest, BRIDGE, EXTERNAL_EVENT, MAPPING};
use crate::context::ExecutionContextFactory;
use crate::entity::{EntityFacade, EntityValue};

pub(super) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, read_relay_mark)?;
    Ok(())
}

/// What starts a mark's text form. In the GSM 7-bit alphabet, so an SMS that carries it is not sent as UCS-2, and
/// rarely typed by a person at the end of a message.
pub const MARK_SIGN: char = '§';
/// The servers a message passes at most; one that has passed this many is not relayed again.
pub const MAX_HOPS: usize = 4;
/// The length of a room tag and of a server's mark: 30 bits.
const ID_LEN: usize = 6;
/// RFC 4648 base32, lower case.
const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// The origin mark of a relayed message: the tag of the external room it began in ([`room_tag`]) and the mark of
/// each server that relayed it, in order ([`server_mark`]). Written `origin.hop[.hop...]`, each six characters of
/// lower-case base32.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayMark {
    pub origin: String,
    pub hops: Vec<String>,
}

impl RelayMark {
    /// The mark written `origin.hop[.hop...]`, with one hop or more (one past [`MAX_HOPS`] is read, and relayed
    /// nowhere); None for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let origin = parts.next().filter(|part| is_id(part))?.to_string();
        let hops: Vec<String> = parts.map(str::to_string).collect();
        if hops.is_empty() || !hops.iter().all(|hop| is_id(hop)) {
            return None;
        }
        Some(Self { origin, hops })
    }

    /// Whether server `mark` relayed it before.
    pub fn holds(&self, mark: &str) -> bool {
        self.hops.iter().any(|hop| hop == mark)
    }

    /// The mark with server `mark` after the others, or None when it has passed [`MAX_HOPS`] servers.
    pub fn passed_on(&self, mark: &str) -> Option<Self> {
        if self.hops.len() >= MAX_HOPS {
            return None;
        }
        let mut hops = self.hops.clone();
        hops.push(mark.to_string());
        Some(Self {
            origin: self.origin.clone(),
            hops,
        })
    }
}

impl fmt::Display for RelayMark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.origin)?;
        for hop in &self.hops {
            write!(f, ".{hop}")?;
        }
        Ok(())
    }
}

fn is_id(text: &str) -> bool {
    text.len() == ID_LEN && text.bytes().all(|byte| ALPHABET.contains(&byte))
}

/// Six characters of lower-case base32 from the first 30 bits of the SHA-256 of `kind` and `value`.
fn short_id(kind: &str, value: &str) -> String {
    let digest = sha2::Sha256::digest(format!("moqui-chat-relay {kind}\n{value}").as_bytes());
    let bits = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) >> 2;
    (0..ID_LEN)
        .map(|index| {
            let shift = 5 * (ID_LEN - 1 - index);
            char::from(ALPHABET[((bits >> shift) & 31) as usize])
        })
        .collect()
}

/// The tag of an external room: its network (the bridge type) and its id there. Two servers that map one room (an
/// XMPP group, a mesh channel) give it the same tag.
pub fn room_tag(type_enum_id: &str, external_room_id: &str) -> String {
    short_id("room", &format!("{type_enum_id}\n{external_room_id}"))
}

/// This server's mark, one for all the nodes of a cluster: from the random id kept once in the database
/// (`moqui.chat.ChatRelayIdentity`, made at the first relay), so it is stable over restarts and key rotations and says
/// nothing of any key. Read once per factory.
///
/// # Errors
///
/// When the row can be neither read nor made.
pub fn server_mark(factory: &ExecutionContextFactory, facade: &EntityFacade) -> Result<String, LibError> {
    #[cfg(test)]
    if let Some(id) = factory.extension(|_| TestServer::default()).id.get() {
        return Ok(short_id("server", id));
    }
    let kept = factory.extension(|_| ClusterMark::default());
    if let Some(mark) = kept.mark.get() {
        return Ok(mark.clone());
    }
    let id = stored_server_id(facade)?;
    Ok(kept.mark.get_or_init(|| short_id("server", &id)).clone())
}

const IDENTITY: &str = "moqui.chat.ChatRelayIdentity";

/// The relay server id kept in the database, made with a random value when there is none; when two nodes make it at
/// once, the one that lost reads the other's back.
fn stored_server_id(facade: &EntityFacade) -> Result<String, LibError> {
    let read = || -> Result<Option<String>, LibError> {
        Ok(facade
            .find(IDENTITY)?
            .eq("identityKey", Value::string("server"))
            .disable_authz()
            .one()?
            .and_then(|row| text_of(&row, "relayServerId")))
    };
    if let Some(id) = read()? {
        return Ok(id);
    }
    let id = crate::entity::uuid_v4()?;
    let made = super::force_new(facade, IDENTITY, || {
        let mut row = facade.make_value(IDENTITY)?;
        row.set("identityKey", Value::string("server"));
        row.set("relayServerId", Value::string(&id));
        row.set("createdDate", super::stamp(super::now_millis()));
        row.create(facade)
    });
    let made = made.err();
    if let Some(error) = &made {
        tracing::debug!("chat relay: the relay identity was made elsewhere first: {error}");
    }
    read()?.ok_or_else(|| match made {
        Some(error) => {
            tracing::warn!("chat relay: the relay identity could not be made: {error}");
            LibError::new(format!("the chat relay identity could not be kept: {error}"))
        }
        None => LibError::new("the chat relay identity could not be kept"),
    })
}

/// The cluster's mark, once read.
#[derive(Default)]
struct ClusterMark {
    mark: std::sync::OnceLock<String>,
}

/// A test's server id, so two factories in one process are two servers.
#[cfg(test)]
#[derive(Default)]
struct TestServer {
    id: std::sync::OnceLock<String>,
}

#[cfg(test)]
pub(super) fn set_test_server(factory: &ExecutionContextFactory, id: &str) {
    let _ = factory.extension(|_| TestServer::default()).id.set(id.to_string());
}

/// The text without the mark's text form at its end (` §origin.hop...`), and the mark. A text that is nothing but a
/// mark, or that does not end with a well-formed one, is given back whole.
pub fn strip_mark(text: &str) -> (String, Option<RelayMark>) {
    let trimmed = text.trim_end();
    let Some(at) = trimmed.rfind(MARK_SIGN) else {
        return (text.to_string(), None);
    };
    let Some(mark) = RelayMark::parse(&trimmed[at + MARK_SIGN.len_utf8()..]) else {
        return (text.to_string(), None);
    };
    let before = &trimmed[..at];
    if !before.ends_with(char::is_whitespace) || before.trim().is_empty() {
        return (text.to_string(), None);
    }
    (before.trim_end().to_string(), Some(mark))
}

impl DeliveryRequest {
    /// The sender as a relayed message names them: `Ana (XMPP)` for a person on another network
    /// ([`DeliveryRequest::origin_network`]), else the name alone (a local user, a person on this request's own
    /// bridge). The name is cut to `name_max` characters (0: whole); None when there is no name.
    pub fn sender_label(&self, name_max: usize) -> Option<String> {
        let name = self
            .sender_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())?;
        let name: String = if name_max == 0 {
            name.to_string()
        } else {
            name.chars().take(name_max).collect()
        };
        Some(match self.origin_network.as_deref() {
            Some(network) => format!("{name} ({network})"),
            None => name,
        })
    }

    /// `text` with the origin mark's text form after it (` §q7kab2.m3xdf5`), for a network that carries text only and
    /// whose room other servers may relay too (a group, a channel); `text` alone when the request has no mark. Fit
    /// the text to the network first, so the mark is never cut.
    pub fn with_relay_mark(&self, text: &str) -> String {
        match self.relay_mark.as_deref() {
            Some(mark) => format!("{text} {MARK_SIGN}{mark}"),
            None => text.to_string(),
        }
    }
}

/// What a delivery of `event` to bridge `bridge_id` says of where it came from: the sender's network, for an external
/// actor's event that came in on another bridge, and the origin mark to carry, for a message one came in with.
pub(super) struct Origin {
    pub network: Option<String>,
    pub mark: Option<String>,
}

/// The [`Origin`] of a delivery of `event` (a message, edit, reaction or delete) to bridge `bridge_id`. A local user's
/// event has none.
pub(super) fn origin_of(facade: &EntityFacade, event: &EntityValue, bridge_id: &str) -> Result<Origin, LibError> {
    let none = Origin {
        network: None,
        mark: None,
    };
    if text_of(event, "senderUserId").is_some() || text_of(event, "senderActorId").is_none() {
        return Ok(none);
    }
    let (Some(room_id), Some(seq)) = (text_of(event, "chatRoomId"), super::int_of(event, "eventSeq")) else {
        return Ok(none);
    };
    let inbound = facade
        .find(EXTERNAL_EVENT)?
        .eq("chatRoomId", Value::string(&room_id))
        .eq("eventSeq", Value::I64(seq))
        .eq("originEnumId", Value::string("CeoInbound"))
        .order_by("createdDate", false)
        .limit(1)
        .disable_authz()
        .list()?
        .values()
        .first()
        .cloned();
    let Some(inbound) = inbound else {
        return Ok(none);
    };
    let source = text_of(&inbound, "chatBridgeId").unwrap_or_default();
    let type_enum_id = facade
        .find(BRIDGE)?
        .eq("chatBridgeId", Value::string(&source))
        .disable_authz()
        .one()?
        .and_then(|row| text_of(&row, "typeEnumId"))
        .unwrap_or_default();
    let network = if source == bridge_id || type_enum_id.is_empty() {
        None
    } else {
        facade
            .find("moqui.basic.Enumeration")?
            .eq("enumId", Value::string(&type_enum_id))
            .disable_authz()
            .one()?
            .and_then(|row| text_of(&row, "optionValue").or_else(|| text_of(&row, "description")))
    };
    let factory = current_factory();
    let marks_of = |bridge: &str| -> Result<bool, LibError> {
        Ok(match &factory {
            Some(factory) => capabilities_of(factory, facade, bridge)?.is_some_and(|caps| caps.relay_marks),
            None => false,
        })
    };
    let mark = if marks_of(bridge_id)? && text_of(event, "eventTypeEnumId").as_deref() == Some("CetMessage") {
        // the mark it came with, only from a bridge that reads marks
        let came_with = if marks_of(&source)? {
            text_of(&inbound, "metadataJson")
        } else {
            None
        };
        let came_with = came_with
            .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
            .and_then(|metadata| {
                metadata
                    .get("relayMark")
                    .and_then(|mark| mark.as_str())
                    .map(str::to_string)
            })
            .and_then(|mark| RelayMark::parse(&mark));
        let came_with = came_with.unwrap_or_else(|| RelayMark {
            origin: room_tag(&type_enum_id, &text_of(&inbound, "externalRoomId").unwrap_or_default()),
            hops: Vec::new(),
        });
        let ours = match factory.as_deref() {
            Some(factory) => Some(server_mark(factory, facade)?),
            None => None,
        };
        ours.and_then(|ours| came_with.passed_on(&ours))
            .map(|mark| mark.to_string())
    } else {
        None
    };
    Ok(Origin { network, mark })
}

/// `read#RelayMark` (chatRoomId, chatBridgeId: where it came from, text, relayMark: one the network carried as
/// metadata): `text` without the mark's text form, `relayMark` (the mark, or none), `verdict` (`relay`: post it and
/// relay it; `own`: it holds this server's mark, an echo; `origin`: it began in an external room this room takes in
/// directly over a bridge that is not disabled, so it is a copy of what came from there; `last`: it has passed [`MAX_HOPS`]
/// servers, post it and relay it nowhere) and `skipChatRoomBridgeIdList` (the mappings it is not to go out on: the
/// room it began in, or all of them for `last`). A bridge whose adapter does not declare
/// [`super::Capabilities::relay_marks`] has no marks: its text is given back whole and the verdict is `relay`.
fn read_relay_mark(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let room_id = param(parameters, "chatRoomId").unwrap_or_default();
    let factory = current_factory().ok_or_else(|| LibError::new("no execution context"))?;
    let source = param(parameters, "chatBridgeId").unwrap_or_default();
    let marks = capabilities_of(&factory, facade, &source)?.is_some_and(|caps| caps.relay_marks);
    let text = parameters
        .get("text")
        .filter(|value| !is_empty(value))
        .map(to_plain_string);
    let (text, from_text) = match text {
        Some(text) if marks => {
            let (text, mark) = strip_mark(&text);
            (Some(text), mark)
        }
        other => (other, None),
    };
    let mark = param(parameters, "relayMark")
        .filter(|_| marks)
        .and_then(|mark| RelayMark::parse(&mark))
        .or(from_text);
    let answer = |mark: Option<&RelayMark>, verdict: &str, skip: Vec<Value>| {
        BTreeMap::from([
            ("text".to_string(), text.clone().map_or(Value::Null, Value::string)),
            (
                "relayMark".to_string(),
                mark.map_or(Value::Null, |mark| Value::string(mark.to_string())),
            ),
            ("verdict".to_string(), Value::string(verdict)),
            ("skipChatRoomBridgeIdList".to_string(), Value::List(skip)),
        ])
    };
    let Some(mark) = mark else {
        return Ok(answer(None, "relay", Vec::new()));
    };
    if mark.holds(&server_mark(&factory, facade)?) {
        return Ok(answer(Some(&mark), "own", Vec::new()));
    }
    let mappings = facade
        .find(MAPPING)?
        .eq("chatRoomId", Value::string(&room_id))
        .condition(Condition::is_null("thruDate"))
        .disable_authz()
        .list()?;
    // each bridge's type and whether it is enabled
    let mut bridges: HashMap<String, (String, bool)> = HashMap::new();
    let mut origin_out = Vec::new();
    let mut all = Vec::new();
    for mapping in mappings.values() {
        let (Some(id), Some(bridge)) = (text_of(mapping, "chatRoomBridgeId"), text_of(mapping, "chatBridgeId")) else {
            continue;
        };
        all.push(Value::string(&id));
        if !bridges.contains_key(&bridge) {
            let row = facade
                .find(BRIDGE)?
                .eq("chatBridgeId", Value::string(&bridge))
                .disable_authz()
                .one()?;
            let type_enum_id = row
                .as_ref()
                .and_then(|row| text_of(row, "typeEnumId"))
                .unwrap_or_default();
            let enabled = row.is_some_and(|row| text_of(&row, "statusId").as_deref() != Some("CbsDisabled"));
            bridges.insert(bridge.clone(), (type_enum_id, enabled));
        }
        let (type_enum_id, enabled) = bridges
            .get(&bridge)
            .map(|(type_enum_id, enabled)| (type_enum_id.as_str(), *enabled))
            .unwrap_or_default();
        let external = text_of(mapping, "externalRoomId").unwrap_or_default();
        if room_tag(type_enum_id, &external) != mark.origin {
            continue;
        }
        // the direct copy comes over an active mapping that takes in, on a bridge that is not disabled (one not connected
        // for its sends still takes input); on a disabled one it never comes, so this one is posted
        let takes_in = enabled
            && text_of(mapping, "directionEnumId").as_deref() != Some("CrbOut")
            && text_of(mapping, "memberChatActorId").is_none();
        if takes_in {
            return Ok(answer(Some(&mark), "origin", Vec::new()));
        }
        origin_out.push(Value::string(&id));
    }
    if mark.hops.len() >= MAX_HOPS {
        return Ok(answer(Some(&mark), "last", all));
    }
    Ok(answer(Some(&mark), "relay", origin_out))
}
