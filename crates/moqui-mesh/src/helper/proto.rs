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

//! The mesh helper protocol (plans/archive/Chat-Mesh.md §4.9, docs/interfaces/Mesh-Helper.md): JSON lines between
//! mr-moqui and a helper process that drives a radio, the first a radio running Meshtastic through moqui-gpl-helper.
//! mr-moqui writes [`Request`]s (a command and its id); the helper writes [`FromHelper`] lines, the answers to those
//! ids and the events of the mesh. It mirrors the `MeshNetwork` trait: identity, contacts, direct and channel sends,
//! the radio's state, and what the mesh says.
//!
//! Only serde, serde_json and moqui-helper's framing (its `proto`, which the media helper's protocol shares), so a
//! helper links this module alone (`moqui-mesh` with default features off and `helper-proto` on). A line is one JSON
//! object with a `type`, at most [`MAX_LINE`] bytes; fields a reader does not know are passed over, and a `type` it
//! does not know decodes as `Unknown`, never a panic or an error that ends the link. The dispatch on `type` is written
//! out rather than left to serde's tagged enums, which buffer numbers in a way serde_json's `arbitrary_precision` (on
//! in mr-moqui's workspace) does not read back. The framing ([`read_line`], [`LineSplitter`], [`write_line`],
//! [`ProtoError`], [`negotiate`]) is moqui-helper's, re-exported here as the helper has always named it.

use std::fmt;

use moqui_helper::proto::{decode_body, encode_line, object, parse_line, Check};
pub use moqui_helper::proto::{
    logged, negotiate, read_line, write_line, LineSplitter, ProtoError, ReadLine, EXIT_VERSION, MAX_LINE,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

/// The protocol version this module speaks; the hello agrees on one both sides know.
pub const PROTOCOL_VERSION: u32 = 1;
/// The oldest version this module still speaks.
pub const MIN_PROTOCOL_VERSION: u32 = 1;
/// The most bytes of a message's text, or of an error's or a delivery's reason.
pub const MAX_TEXT: usize = 1024;
/// The most bytes of a name (Meshtastic's long name is 39) or of a role, firmware, region or preset.
pub const MAX_NAME: usize = 40;
/// The most characters of a short name (Meshtastic's four).
pub const MAX_SHORT_NAME: usize = 4;
/// The most bytes of an address.
pub const MAX_ADDRESS: usize = 128;
/// The most hex digits of a public key (64 bytes).
pub const MAX_PUBLIC_KEY_HEX: usize = 128;
/// The most contacts in all the answers to one `list_contacts`; a line holds at most this many, and mr-moqui reads
/// no more than this in all.
pub const MAX_CONTACTS: usize = 1024;
/// The most channels in a `channels` answer.
pub const MAX_CHANNELS: usize = 64;
// ---- Values shared by both directions ----

/// A channel, by the radio's index for it (MeshCore's slot, Meshtastic's channel index) or by its name (a group a
/// network names). On the line a number or a string.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ChannelRef {
    Index(u32),
    Name(String),
}

impl Serialize for ChannelRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            ChannelRef::Index(index) => serializer.serialize_u32(*index),
            ChannelRef::Name(name) => serializer.serialize_str(name),
        }
    }
}

impl<'de> Deserialize<'de> for ChannelRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Through a Value, which reads a number under arbitrary_precision too.
        match Value::deserialize(deserializer)? {
            Value::String(name) => Ok(ChannelRef::Name(name)),
            Value::Number(number) => number
                .as_u64()
                .and_then(|index| u32::try_from(index).ok())
                .map(ChannelRef::Index)
                .ok_or_else(|| serde::de::Error::custom("a channel index is a whole number from 0")),
            _ => Err(serde::de::Error::custom("a channel is an index or a name")),
        }
    }
}

impl fmt::Display for ChannelRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChannelRef::Index(index) => write!(f, "{index}"),
            ChannelRef::Name(name) => f.write_str(name),
        }
    }
}

moqui_helper::open_enum! {
    /// Why a command failed, or what went wrong in the helper.
    ErrorCode {
        /// The line could not be read: not JSON, not an object, or a field of the wrong kind.
        BadRequest = "bad_request",
        /// No version both sides speak; the helper ends after saying so.
        Version = "version",
        /// A command this helper or its radio does not offer.
        Unsupported = "unsupported",
        /// The radio is not connected.
        NotConnected = "not_connected",
        /// The radio did not answer in time.
        Timeout = "timeout",
        /// The text is over the network's limit.
        TooLong = "too_long",
        /// No node has that address.
        UnknownNode = "unknown_node",
        /// No channel has that index or name.
        UnknownChannel = "unknown_channel",
        /// The radio cannot take another send now (its queue is full); try again after a delivery.
        Busy = "busy",
        /// The radio refused (the message says why).
        Refused = "refused",
        /// Anything else: a fault in the helper.
        Internal = "internal",
    }
}

moqui_helper::open_enum! {
    /// What became of a direct send that asked for an acknowledgement.
    Outcome {
        /// The recipient acknowledged it.
        Delivered = "delivered",
        /// A neighbour was heard passing it on, but the recipient's acknowledgement did not come (Meshtastic's
        /// implicit acknowledgement).
        Relayed = "relayed",
        /// It was not delivered; `reason` says why when the radio does.
        Failed = "failed",
    }
}

/// A position, degrees on WGS 84.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub lat: f64,
    pub lon: f64,
    /// Metres above sea level.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt_m: Option<i32>,
    /// How far from the true position it may be, metres, when the radio blurs it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub precision_m: Option<u32>,
    /// When it was taken, Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
}

/// The radio's own identity.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    /// Its address on the network, in the network's text form (Meshtastic: `!a1b2c3d4`).
    pub address: String,
    #[serde(default)]
    pub name: String,
    /// A short name, where the network has one (Meshtastic's four characters).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
    /// Its public key, lowercase hex, where the network has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
}

/// A node the radio knows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Contact {
    pub address: String,
    #[serde(default)]
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
    /// Its public key, lowercase hex, when the radio holds one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    /// What the node says it is (Meshtastic's role: `client`, `router`, ...), as the network names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// When the radio last heard it, Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_heard: Option<u64>,
    /// Hops away when last heard.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hops: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snr: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
}

/// A channel the radio has: its index and name only. A channel's key never crosses the line.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    pub index: u32,
    #[serde(default)]
    pub name: String,
    /// `primary` or `secondary` (Meshtastic), as the network names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

// ---- mr-moqui to the helper ----

/// The first command: what mr-moqui speaks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientHello {
    /// The highest protocol version mr-moqui speaks.
    pub protocol: u32,
    /// The lowest.
    pub min_protocol: u32,
    /// `mr-moqui` and its version.
    #[serde(default)]
    pub client: String,
    #[serde(default)]
    pub client_version: String,
}

impl ClientHello {
    /// This module's versions, from a client with this name and version.
    pub fn new(client: &str, client_version: &str) -> ClientHello {
        ClientHello {
            protocol: PROTOCOL_VERSION,
            min_protocol: MIN_PROTOCOL_VERSION,
            client: client.to_string(),
            client_version: client_version.to_string(),
        }
    }
}

/// A direct message to one node.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendDirect {
    pub to: String,
    pub text: String,
    /// Whether to ask the recipient for an acknowledgement: a `delivery` with this command's id follows.
    #[serde(default)]
    pub want_ack: bool,
    /// The public key the text is for (hex): the helper encrypts to it, or refuses with `unknown_node` when the node's
    /// key is another or not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
}

/// A message on a channel; the radio or the helper adds our name as the network does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendChannel {
    pub channel: ChannelRef,
    pub text: String,
}

/// The name the radio announces.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetName {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
}

/// What mr-moqui asks of the helper.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Answered by `hello`, or by an `error` with code `version`.
    Hello(ClientHello),
    /// Answered by `identity`.
    GetIdentity,
    /// Answered by `accepted` once the radio took it, then by a `delivery` when `want_ack`.
    SendDirect(SendDirect),
    /// Answered by `accepted`.
    SendChannel(SendChannel),
    /// Answered by `accepted`.
    SetName(SetName),
    /// The radio's fixed position, answered by `accepted`.
    SetPosition(Position),
    /// Answered by `status`.
    GetStatus,
    /// Answered by one or more `contacts` lines, the last with `more` false.
    ListContacts,
    /// Answered by `channels`: indices and names, never keys.
    ListChannels,
    /// Answered by `accepted`; the helper then lets the radio go and ends.
    Shutdown,
    /// A command this side does not know: a helper answers it with an `error` of code `unsupported`.
    Unknown {
        type_name: String,
        fields: Map<String, Value>,
    },
}

impl Command {
    /// Its `type` on the line.
    pub fn type_name(&self) -> &str {
        match self {
            Command::Hello(_) => "hello",
            Command::GetIdentity => "get_identity",
            Command::SendDirect(_) => "send_direct",
            Command::SendChannel(_) => "send_channel",
            Command::SetName(_) => "set_name",
            Command::SetPosition(_) => "set_position",
            Command::GetStatus => "get_status",
            Command::ListContacts => "list_contacts",
            Command::ListChannels => "list_channels",
            Command::Shutdown => "shutdown",
            Command::Unknown { type_name, .. } => type_name,
        }
    }
}

/// A line mr-moqui writes: a command and the id its answers carry. Ids are mr-moqui's, unique on one link.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub id: u64,
    pub command: Command,
}

impl Request {
    pub fn new(id: u64, command: Command) -> Request {
        Request { id, command }
    }

    /// The line, without its newline.
    pub fn encode(&self) -> Result<String, ProtoError> {
        let mut fields = match &self.command {
            Command::Hello(body) => object(body),
            Command::SendDirect(body) => object(body),
            Command::SendChannel(body) => object(body),
            Command::SetName(body) => object(body),
            Command::SetPosition(body) => object(body),
            Command::GetIdentity
            | Command::GetStatus
            | Command::ListContacts
            | Command::ListChannels
            | Command::Shutdown => Map::new(),
            Command::Unknown { fields, .. } => fields.clone(),
        };
        fields.insert("id".to_string(), Value::from(self.id));
        encode_line(self.command.type_name(), fields)
    }

    /// A line read from mr-moqui. A known `type` with a field of the wrong kind is an error that carries the id when
    /// it could be read, so the helper can answer it.
    pub fn decode(text: &str) -> Result<Request, ProtoError> {
        let (type_name, fields) = parse_line(text)?;
        let id = fields.get("id").and_then(Value::as_u64);
        let Some(id) = id else {
            return Err(ProtoError::Field {
                type_name: logged(&type_name),
                id: None,
                message: "no id".to_string(),
            });
        };
        let command = match type_name.as_str() {
            "hello" => Command::Hello(decode_body(&type_name, Some(id), fields)?),
            "get_identity" => Command::GetIdentity,
            "send_direct" => Command::SendDirect(decode_body(&type_name, Some(id), fields)?),
            "send_channel" => Command::SendChannel(decode_body(&type_name, Some(id), fields)?),
            "set_name" => Command::SetName(decode_body(&type_name, Some(id), fields)?),
            "set_position" => Command::SetPosition(decode_body(&type_name, Some(id), fields)?),
            "get_status" => Command::GetStatus,
            "list_contacts" => Command::ListContacts,
            "list_channels" => Command::ListChannels,
            "shutdown" => Command::Shutdown,
            _ => {
                let mut fields = fields;
                fields.remove("type");
                fields.remove("id");
                Command::Unknown {
                    type_name: logged(&type_name),
                    fields,
                }
            }
        };
        Ok(Request { id, command })
    }
}

// ---- The helper to mr-moqui ----

/// The answer to `hello`: what the helper speaks and drives.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HelperHello {
    pub id: u64,
    /// The version agreed on ([`negotiate`]).
    pub protocol: u32,
    /// The helper program and its version (`moqui-gpl-helper meshtastic`, `0.1.0`).
    #[serde(default)]
    pub helper: String,
    #[serde(default)]
    pub helper_version: String,
    /// The network it drives (`meshtastic`), the network name mr-moqui's adapter knows it by.
    pub network: String,
    /// The radio's identity, when it is connected already.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<Identity>,
    /// The network's limits, as far as the helper knows them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limits: Option<Limits>,
}

impl HelperHello {
    /// The version the helper says it agreed on, when it is one this module speaks; a hello with another is refused
    /// and the link ended.
    pub fn agreed(&self) -> Option<u32> {
        moqui_helper::proto::agreed(self.protocol, (MIN_PROTOCOL_VERSION, PROTOCOL_VERSION))
    }
}

/// What a network carries, as the helper knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// The most bytes of text in a direct message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_text_max: Option<u32>,
    /// The most bytes of text on a channel, before any name the radio adds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_text_max: Option<u32>,
    /// How many sends that want an acknowledgement the radio holds at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_flight: Option<u32>,
}

/// The answer to `get_identity`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityReply {
    pub id: u64,
    pub identity: Identity,
}

/// A command was taken by the radio.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accepted {
    pub id: u64,
    /// The radio's id for the packet sent, where it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub packet_id: Option<u32>,
}

/// The answer to `get_status`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub id: u64,
    pub connected: bool,
    /// The radio's own metrics, as `metrics` events carry them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics: Option<Metrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub firmware: Option<String>,
    /// The radio's region and modem preset as the network names them (`US`, `LONG_FAST`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
}

/// One part of the answer to `list_contacts`: the helper keeps each line within [`MAX_LINE`] and marks all but the
/// last with `more` ([`contacts_lines`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Contacts {
    pub id: u64,
    #[serde(default)]
    pub contacts: Vec<Contact>,
    #[serde(default)]
    pub more: bool,
}

/// The answer to `list_channels`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channels {
    pub id: u64,
    #[serde(default)]
    pub channels: Vec<Channel>,
}

/// A text message the radio received.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub from: String,
    /// Its channel; `None` for a direct message to us.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<ChannelRef>,
    pub text: String,
    /// A direct message encrypted to our public key by the sender's (Meshtastic's PKC, firmware 2.5+): the radio
    /// vouches that it came from [`Message::public_key`]. False for a channel and for a direct message under a
    /// channel's shared key, whose sender anyone on the channel could claim to be.
    #[serde(default)]
    pub pkc: bool,
    /// The sender's public key, lowercase hex, that the message was decrypted with: required when `pkc`. A verified
    /// sender is bound to this key, never to the radio's contact table for `from`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    /// The sender's own time for it, Unix seconds, when the packet carries one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<u64>,
    /// When the radio received it, Unix seconds by its clock.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub received_at: Option<u64>,
    /// Hops it took, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hops: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snr: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rssi: Option<i32>,
    /// The sender's id for the packet, the same each time it is heard: with the sender's key it is what tells the
    /// message from the sender's others where `sent_at` is left out. Left out when the packet has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub packet_id: Option<u32>,
}

/// What became of a `send_direct` that wanted an acknowledgement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivery {
    /// The `send_direct`'s id.
    pub id: u64,
    pub outcome: Outcome,
    /// The radio's reason for a failure (Meshtastic's routing error: `MAX_RETRANSMIT`, `NO_CHANNEL`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A node's position was heard.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PositionReport {
    pub from: String,
    pub position: Position,
}

/// A radio's metrics: ours (no `from`) or a node's it heard.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Percent; above 100 when on outside power (Meshtastic's 101).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery_level: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voltage: Option<f32>,
    /// Percent of the channel's time in use, all senders, as the radio measures it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_utilization: Option<f32>,
    /// Percent of the last hour this radio spent sending.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub air_util_tx: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uptime_secs: Option<u64>,
}

/// The helper's link to the radio went up or down.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkState {
    pub up: bool,
    /// Why it went down.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The radio's identity, when it came up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<Identity>,
}

/// A command failed (with its `id`), or the helper reports a fault of its own (no `id`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    pub code: ErrorCode,
    #[serde(default)]
    pub message: String,
}

/// A line the helper writes: an answer to a command (with its id) or an event of the mesh.
#[derive(Clone, Debug, PartialEq)]
pub enum FromHelper {
    Hello(HelperHello),
    Identity(IdentityReply),
    Accepted(Accepted),
    Status(Status),
    Contacts(Contacts),
    Channels(Channels),
    Message(Message),
    Delivery(Delivery),
    /// A node was heard or changed.
    Node(Contact),
    Position(PositionReport),
    Metrics(Metrics),
    Link(LinkState),
    Error(ErrorReport),
    /// A line of a `type` this side does not know, kept whole: mr-moqui logs it and goes on.
    Unknown {
        type_name: String,
        fields: Map<String, Value>,
    },
}

impl FromHelper {
    /// Its `type` on the line.
    pub fn type_name(&self) -> &str {
        match self {
            FromHelper::Hello(_) => "hello",
            FromHelper::Identity(_) => "identity",
            FromHelper::Accepted(_) => "accepted",
            FromHelper::Status(_) => "status",
            FromHelper::Contacts(_) => "contacts",
            FromHelper::Channels(_) => "channels",
            FromHelper::Message(_) => "message",
            FromHelper::Delivery(_) => "delivery",
            FromHelper::Node(_) => "node",
            FromHelper::Position(_) => "position",
            FromHelper::Metrics(_) => "metrics",
            FromHelper::Link(_) => "link",
            FromHelper::Error(_) => "error",
            FromHelper::Unknown { type_name, .. } => type_name,
        }
    }

    /// The command id this line answers, if it answers one.
    pub fn request_id(&self) -> Option<u64> {
        match self {
            FromHelper::Hello(body) => Some(body.id),
            FromHelper::Identity(body) => Some(body.id),
            FromHelper::Accepted(body) => Some(body.id),
            FromHelper::Status(body) => Some(body.id),
            FromHelper::Contacts(body) => Some(body.id),
            FromHelper::Channels(body) => Some(body.id),
            FromHelper::Delivery(body) => Some(body.id),
            FromHelper::Error(body) => body.id,
            FromHelper::Message(_)
            | FromHelper::Node(_)
            | FromHelper::Position(_)
            | FromHelper::Metrics(_)
            | FromHelper::Link(_) => None,
            FromHelper::Unknown { fields, .. } => fields.get("id").and_then(Value::as_u64),
        }
    }

    /// The line, without its newline.
    pub fn encode(&self) -> Result<String, ProtoError> {
        let fields = match self {
            FromHelper::Hello(body) => object(body),
            FromHelper::Identity(body) => object(body),
            FromHelper::Accepted(body) => object(body),
            FromHelper::Status(body) => object(body),
            FromHelper::Contacts(body) => object(body),
            FromHelper::Channels(body) => object(body),
            FromHelper::Message(body) => object(body),
            FromHelper::Delivery(body) => object(body),
            FromHelper::Node(body) => object(body),
            FromHelper::Position(body) => object(body),
            FromHelper::Metrics(body) => object(body),
            FromHelper::Link(body) => object(body),
            FromHelper::Error(body) => object(body),
            FromHelper::Unknown { fields, .. } => fields.clone(),
        };
        encode_line(self.type_name(), fields)
    }

    /// A line read from the helper.
    pub fn decode(text: &str) -> Result<FromHelper, ProtoError> {
        let (type_name, fields) = parse_line(text)?;
        let id = fields.get("id").and_then(Value::as_u64);
        Ok(match type_name.as_str() {
            "hello" => FromHelper::Hello(decode_body(&type_name, id, fields)?),
            "identity" => FromHelper::Identity(decode_body(&type_name, id, fields)?),
            "accepted" => FromHelper::Accepted(decode_body(&type_name, id, fields)?),
            "status" => FromHelper::Status(decode_body(&type_name, id, fields)?),
            "contacts" => FromHelper::Contacts(decode_body(&type_name, id, fields)?),
            "channels" => FromHelper::Channels(decode_body(&type_name, id, fields)?),
            "message" => FromHelper::Message(decode_body(&type_name, id, fields)?),
            "delivery" => FromHelper::Delivery(decode_body(&type_name, id, fields)?),
            "node" => FromHelper::Node(decode_body(&type_name, id, fields)?),
            "position" => FromHelper::Position(decode_body(&type_name, id, fields)?),
            "metrics" => FromHelper::Metrics(decode_body(&type_name, id, fields)?),
            "link" => FromHelper::Link(decode_body(&type_name, id, fields)?),
            "error" => FromHelper::Error(decode_body(&type_name, id, fields)?),
            _ => {
                let mut fields = fields;
                fields.remove("type");
                FromHelper::Unknown {
                    type_name: logged(&type_name),
                    fields,
                }
            }
        })
    }

    /// An error answering command `id`.
    pub fn error(id: Option<u64>, code: ErrorCode, message: impl Into<String>) -> FromHelper {
        FromHelper::Error(ErrorReport {
            id,
            code,
            message: message.into(),
        })
    }
}

/// The answer to `list_contacts` as lines within [`MAX_LINE`], all but the last with `more`: always at least one,
/// empty for no contacts. At most [`MAX_CONTACTS`] in all, the first as given; a contact that breaks a check (a name
/// too long, a position out of range) or too long for a line of its own is left out, so one bad node does not cost the
/// line it would be in.
pub fn contacts_lines(id: u64, contacts: Vec<Contact>) -> Vec<FromHelper> {
    let mut lines = Vec::new();
    let mut part: Vec<Contact> = Vec::new();
    // The envelope with room to spare: {"type":"contacts","id":...,"contacts":[],"more":false}.
    let mut size = 96;
    for contact in contacts
        .into_iter()
        .filter(|contact| contact.check().is_ok())
        .take(MAX_CONTACTS)
    {
        let len = serde_json::to_string(&contact).map_or(usize::MAX, |text| text.len() + 1);
        if len > MAX_LINE - 96 {
            continue;
        }
        if size + len > MAX_LINE && !part.is_empty() {
            lines.push(FromHelper::Contacts(Contacts {
                id,
                contacts: std::mem::take(&mut part),
                more: true,
            }));
            size = 96;
        }
        size += len;
        part.push(contact);
    }
    lines.push(FromHelper::Contacts(Contacts {
        id,
        contacts: part,
        more: false,
    }));
    lines
}

/// What [`ContactsCollector::add`] made of a `contacts` line.
#[derive(Clone, Debug, PartialEq)]
pub enum Collected {
    /// More parts are to come.
    More,
    /// The last part came: every contact of the answer.
    Done(Vec<Contact>),
    /// Past [`MAX_CONTACTS`] in all: the answer is given up.
    TooMany,
    /// A part of another command's answer, not taken.
    OtherId,
    /// A part after the answer's last, not taken.
    Ended,
}

/// The parts of one `list_contacts` answer gathered on mr-moqui's side, with [`MAX_CONTACTS`] the most in all.
/// Parts with no contacts and `more` set could come without end: the caller's timeout for the command bounds them.
#[derive(Clone, Debug)]
pub struct ContactsCollector {
    id: u64,
    contacts: Vec<Contact>,
    over: bool,
    done: bool,
}

impl ContactsCollector {
    /// For the answer to the `list_contacts` of id `id`.
    pub fn new(id: u64) -> ContactsCollector {
        ContactsCollector {
            id,
            contacts: Vec::new(),
            over: false,
            done: false,
        }
    }

    /// Takes a part. Once past the most in all every later part answers [`Collected::TooMany`].
    pub fn add(&mut self, part: Contacts) -> Collected {
        if part.id != self.id {
            return Collected::OtherId;
        }
        if self.done {
            return Collected::Ended;
        }
        if self.over || self.contacts.len().saturating_add(part.contacts.len()) > MAX_CONTACTS {
            self.over = true;
            self.contacts.clear();
            return Collected::TooMany;
        }
        self.contacts.extend(part.contacts);
        if part.more {
            Collected::More
        } else {
            self.done = true;
            Collected::Done(std::mem::take(&mut self.contacts))
        }
    }
}

// ---- Checks ----

// What a decoded body must hold beyond its types (moqui-helper's `Check`): finite numbers in their ranges, bounded
// names and texts, a key with a PKC message. A body that fails is refused as a [`ProtoError::Field`] naming the rule,
// never the value.

fn finite(value: Option<f32>, what: &'static str) -> Result<(), &'static str> {
    match value {
        Some(value) if !value.is_finite() => Err(what),
        _ => Ok(()),
    }
}

fn percent(value: Option<f32>, what: &'static str) -> Result<(), &'static str> {
    match value {
        Some(value) if !(value.is_finite() && (0.0..=100.0).contains(&value)) => Err(what),
        _ => Ok(()),
    }
}

fn address(text: &str) -> Result<(), &'static str> {
    if text.is_empty() || text.len() > MAX_ADDRESS {
        Err("an address is empty or too long")
    } else {
        Ok(())
    }
}

fn name(text: &str) -> Result<(), &'static str> {
    if text.len() > MAX_NAME {
        Err("a name is too long")
    } else {
        Ok(())
    }
}

fn short_name(text: Option<&String>) -> Result<(), &'static str> {
    if text.is_some_and(|text| text.chars().count() > MAX_SHORT_NAME) {
        Err("a short name is too long")
    } else {
        Ok(())
    }
}

fn names(texts: &[Option<&String>]) -> Result<(), &'static str> {
    texts.iter().flatten().try_for_each(|text| name(text))
}

fn text(text: &str) -> Result<(), &'static str> {
    if text.len() > MAX_TEXT {
        Err("a text is too long")
    } else {
        Ok(())
    }
}

fn public_key(key: Option<&String>) -> Result<(), &'static str> {
    match key {
        Some(key)
            if key.is_empty()
                || key.len() > MAX_PUBLIC_KEY_HEX
                || !key.len().is_multiple_of(2)
                || !key
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) =>
        {
            Err("a public key is not lowercase hex of at most 64 bytes")
        }
        _ => Ok(()),
    }
}

fn channel(channel: &ChannelRef) -> Result<(), &'static str> {
    match channel {
        ChannelRef::Name(text) if text.is_empty() => Err("a channel's name is empty"),
        ChannelRef::Name(text) => name(text),
        ChannelRef::Index(_) => Ok(()),
    }
}

impl Check for Position {
    fn check(&self) -> Result<(), &'static str> {
        if !(self.lat.is_finite() && (-90.0..=90.0).contains(&self.lat)) {
            return Err("a latitude is not within -90 to 90");
        }
        if !(self.lon.is_finite() && (-180.0..=180.0).contains(&self.lon)) {
            return Err("a longitude is not within -180 to 180");
        }
        Ok(())
    }
}

impl Check for Identity {
    fn check(&self) -> Result<(), &'static str> {
        address(&self.address)?;
        name(&self.name)?;
        short_name(self.short_name.as_ref())?;
        public_key(self.public_key.as_ref())
    }
}

impl Check for Contact {
    fn check(&self) -> Result<(), &'static str> {
        address(&self.address)?;
        name(&self.name)?;
        short_name(self.short_name.as_ref())?;
        public_key(self.public_key.as_ref())?;
        names(&[self.role.as_ref()])?;
        finite(self.snr, "an SNR is not a finite number")?;
        self.position.as_ref().map_or(Ok(()), Check::check)
    }
}

impl Check for Channel {
    fn check(&self) -> Result<(), &'static str> {
        name(&self.name)?;
        names(&[self.role.as_ref()])
    }
}

impl Check for ClientHello {
    fn check(&self) -> Result<(), &'static str> {
        if self.min_protocol > self.protocol {
            return Err("the lowest protocol is above the highest");
        }
        names(&[Some(&self.client), Some(&self.client_version)])
    }
}

impl Check for SendDirect {
    fn check(&self) -> Result<(), &'static str> {
        address(&self.to)?;
        public_key(self.public_key.as_ref())?;
        text(&self.text)
    }
}

impl Check for SendChannel {
    fn check(&self) -> Result<(), &'static str> {
        channel(&self.channel)?;
        text(&self.text)
    }
}

impl Check for SetName {
    fn check(&self) -> Result<(), &'static str> {
        name(&self.name)?;
        short_name(self.short_name.as_ref())
    }
}

impl Check for HelperHello {
    fn check(&self) -> Result<(), &'static str> {
        if self.network.is_empty() {
            return Err("a hello names no network");
        }
        names(&[Some(&self.helper), Some(&self.helper_version), Some(&self.network)])?;
        self.identity.as_ref().map_or(Ok(()), Check::check)
    }
}

impl Check for IdentityReply {
    fn check(&self) -> Result<(), &'static str> {
        self.identity.check()
    }
}

impl Check for Accepted {
    fn check(&self) -> Result<(), &'static str> {
        Ok(())
    }
}

impl Check for Status {
    fn check(&self) -> Result<(), &'static str> {
        names(&[self.firmware.as_ref(), self.region.as_ref(), self.preset.as_ref()])?;
        self.metrics.as_ref().map_or(Ok(()), Check::check)
    }
}

impl Check for Contacts {
    fn check(&self) -> Result<(), &'static str> {
        if self.contacts.len() > MAX_CONTACTS {
            return Err("too many contacts");
        }
        self.contacts.iter().try_for_each(Check::check)
    }
}

impl Check for Channels {
    fn check(&self) -> Result<(), &'static str> {
        if self.channels.len() > MAX_CHANNELS {
            return Err("too many channels");
        }
        self.channels.iter().try_for_each(Check::check)
    }
}

impl Check for Message {
    fn check(&self) -> Result<(), &'static str> {
        address(&self.from)?;
        text(&self.text)?;
        self.channel.as_ref().map_or(Ok(()), channel)?;
        public_key(self.public_key.as_ref())?;
        if self.pkc && self.public_key.is_none() {
            return Err("a PKC message has no public key");
        }
        if self.pkc && self.channel.is_some() {
            return Err("a channel message is never PKC");
        }
        finite(self.snr, "an SNR is not a finite number")
    }
}

/// A value of an open set this side does not know: no longer than a name.
fn open_value(value: &str) -> Result<(), &'static str> {
    if value.is_empty() || value.len() > MAX_NAME {
        Err("a code or outcome is empty or too long")
    } else {
        Ok(())
    }
}

impl Check for Delivery {
    fn check(&self) -> Result<(), &'static str> {
        open_value(self.outcome.as_str())?;
        self.reason.as_deref().map_or(Ok(()), text)
    }
}

impl Check for PositionReport {
    fn check(&self) -> Result<(), &'static str> {
        address(&self.from)?;
        self.position.check()
    }
}

impl Check for Metrics {
    /// A battery level is 0 to 100, or 101 on outside power (Meshtastic's mark); a utilisation 0 to 100.
    fn check(&self) -> Result<(), &'static str> {
        self.from.as_deref().map_or(Ok(()), address)?;
        if self.battery_level.is_some_and(|level| level > 101) {
            return Err("a battery level is over 101");
        }
        if self
            .voltage
            .is_some_and(|volts| !(volts.is_finite() && (0.0..=100.0).contains(&volts)))
        {
            return Err("a voltage is not within 0 to 100");
        }
        percent(self.channel_utilization, "a channel utilisation is not within 0 to 100")?;
        percent(self.air_util_tx, "an air utilisation is not within 0 to 100")
    }
}

impl Check for LinkState {
    fn check(&self) -> Result<(), &'static str> {
        self.reason.as_deref().map_or(Ok(()), text)?;
        self.identity.as_ref().map_or(Ok(()), Check::check)
    }
}

impl Check for ErrorReport {
    fn check(&self) -> Result<(), &'static str> {
        open_value(self.code.as_str())?;
        text(&self.message)
    }
}

#[cfg(test)]
#[path = "proto_tests.rs"]
mod tests;
