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

//! One trait for a mesh network (plans/archive/Chat-Mesh.md §4.1, CM13): what the server's adapter and the apps need of
//! a radio, whatever the network. MeshCore implements it ([`crate::meshcore::MeshCore`]), and a radio driven by a
//! helper process (§4.9, CM11b: `crate::helper::network`, feature `helper`), so nothing here is MeshCore's alone. What
//! differs between networks (text limits, acknowledgements, how a channel names its sender, what a radio offers beyond
//! messages) is in its [`NetworkTraits`], which the adapter reads instead of a network's constants.

use std::fmt;
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

/// Lowercase hex digits of `bytes`.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Bytes from hex digits, either case; `None` for an odd length or a non-hex digit.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let digits: Option<Vec<u8>> = text.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect();
    Some(digits?.chunks(2).map(|pair| pair[0] << 4 | pair[1]).collect())
}

/// A mesh network mr-moqui drives. Its name is the one data and the helper protocol use (`meshcore`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NetworkId {
    MeshCore,
    /// A radio running Meshtastic, through a helper process (§4.9, CM11).
    Meshtastic,
}

impl NetworkId {
    pub const ALL: [NetworkId; 2] = [NetworkId::MeshCore, NetworkId::Meshtastic];

    pub fn name(self) -> &'static str {
        match self {
            NetworkId::MeshCore => "meshcore",
            NetworkId::Meshtastic => "meshtastic",
        }
    }

    pub fn parse(name: &str) -> Option<NetworkId> {
        NetworkId::ALL.into_iter().find(|network| network.name() == name)
    }
}

impl fmt::Display for NetworkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A node's address within its network, as bytes: a MeshCore public key (32 bytes), and in a received direct message
/// the prefix it is named by (6 bytes); a Meshtastic node number (4 bytes).
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeKey(pub Vec<u8>);

impl NodeKey {
    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }

    pub fn from_hex(text: &str) -> Option<NodeKey> {
        unhex(text).map(NodeKey)
    }

    /// Whether `prefix` is the start of this key.
    pub fn starts_with(&self, prefix: &[u8]) -> bool {
        self.0.starts_with(prefix)
    }
}

impl fmt::Debug for NodeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NodeKey({})", self.to_hex())
    }
}

impl fmt::Display for NodeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// A node's address with its network: the same bytes on two networks are two nodes. Written `network:hex`
/// (`meshcore:1a2b…`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeAddress {
    pub network: NetworkId,
    pub key: NodeKey,
}

impl NodeAddress {
    pub fn new(network: NetworkId, key: NodeKey) -> NodeAddress {
        NodeAddress { network, key }
    }

    /// `network:hex`; `None` for an unknown network or bytes that are not hex or are empty.
    pub fn parse(text: &str) -> Option<NodeAddress> {
        let (network, key) = text.trim().split_once(':')?;
        let key = NodeKey::from_hex(key).filter(|key| !key.0.is_empty())?;
        Some(NodeAddress {
            network: NetworkId::parse(network)?,
            key,
        })
    }
}

impl fmt::Display for NodeAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.network, self.key)
    }
}

/// A channel on a radio: one of its numbered slots (MeshCore's channel slot, Meshtastic's channel index), or a
/// group by name, for a network that names them. Written as its number or its name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ChannelRef {
    Slot(u8),
    Group(String),
}

impl fmt::Display for ChannelRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChannelRef::Slot(slot) => write!(f, "{slot}"),
            ChannelRef::Group(name) => f.write_str(name),
        }
    }
}

/// The first bytes of a key that a network names someone by without authenticating them (MeshCore: the 4-byte author
/// of a room server's post). Never a [`NodeKey`]: it identifies no contact and may match several.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct AuthorPrefix(pub Vec<u8>);

impl fmt::Debug for AuthorPrefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AuthorPrefix({})", hex(&self.0))
    }
}

impl fmt::Display for AuthorPrefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex(&self.0))
    }
}

/// How a network acknowledges a direct message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckModel {
    /// Not at all: a send the radio took is as far as anyone knows.
    None,
    /// Each message by its recipient, with at most `window` sends awaiting theirs at once (MeshCore: the radio's table
    /// of expected acknowledgements, 8, CM0).
    PerMessage { window: usize },
}

/// Where a radio's time on air comes from, for the airtime budget (plans/archive/Chat-Mesh.md §4.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AirtimeSource {
    /// Not known.
    None,
    /// Estimated from the radio's region preset and each packet's bytes, corrected by the radio's own count where its
    /// firmware gives one (MeshCore).
    PresetEstimate,
    /// The radio's own share of the last hour it spent sending, in percent (a radio running Meshtastic: its
    /// `air_util_tx`, through its helper); estimated from the preset between two reads. The budget compares the share to
    /// its own.
    RadioHourShare,
}

/// What a network carries and offers, which the adapter and the apps read in place of a network's constants. Text
/// limits are bytes of UTF-8.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetworkTraits {
    /// A direct message's text.
    pub direct_text_max: usize,
    /// A direct message's text on the late attempts that carry more of their own (MeshCore: the fourth on, 2 bytes,
    /// CM0); what a message cut once for every attempt is cut to.
    pub direct_text_max_late: usize,
    /// A channel message's text, with the sender's name and `: ` when the radio puts them in it
    /// ([`NetworkTraits::channel_sender_in_text`]).
    pub channel_text_max: usize,
    pub ack: AckModel,
    /// The longest a direct send's acknowledgement may take, the radio's own wait included: no wait for one goes past it
    /// (MeshCore: 15 seconds; a helper's radio: past the helper's own acknowledgement timeout, after which it says what
    /// became of the send).
    pub ack_wait: Duration,
    /// A channel message's sender rides in its text, `Name: text`, put there by the sending radio and verified by
    /// nothing (MeshCore); otherwise the event names the sender's node.
    pub channel_sender_in_text: bool,
    /// The radio's private key can be exported and imported, so a replacement takes its identity (§4.12).
    pub custody: bool,
    /// Nodes advertise positions, and the radio can be given its own (§4.11).
    pub positions: bool,
    pub airtime: AirtimeSource,
    /// Every message is signed by its sender's identity, so a sender is verified by the signature rather than by the
    /// link to the radio (none of the networks built in).
    pub signed_senders: bool,
}

impl NetworkTraits {
    /// The most bytes of one answer of the node (a chat command's): a direct message less room for the tag a
    /// follower's line puts before it (`0 `, up to 10 bytes).
    pub fn answer_text_max(&self) -> usize {
        self.direct_text_max.saturating_sub(10)
    }

    /// The direct sends that may await their acknowledgement at once: the window, or no limit when nothing is
    /// acknowledged.
    pub fn in_flight(&self) -> usize {
        match self.ack {
            AckModel::None => usize::MAX,
            AckModel::PerMessage { window } => window.max(1),
        }
    }
}

/// The radio's own identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub key: NodeKey,
    pub name: String,
}

/// What a node says it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    /// A person's radio (a MeshCore companion).
    Person,
    Repeater,
    /// A bulletin board node (a MeshCore room server).
    Room,
    Sensor,
    Unknown,
}

/// A node the radio knows.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshContact {
    pub key: NodeKey,
    pub name: String,
    pub kind: NodeKind,
    /// Hops on the known route; `None` when sends to it flood.
    pub hops: Option<u8>,
    /// When the radio last heard from it or changed it, Unix seconds by the radio's clock.
    pub last_heard: Option<u32>,
    /// Its advertised position, degrees.
    pub position: Option<(f64, f64)>,
}

/// Who sent a direct message, as the radio's contacts say now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SenderMatch {
    /// One contact: its full key and name.
    One { key: NodeKey, name: String },
    /// No contact.
    None,
    /// Several contacts the network's name for the sender fits (MeshCore: a shared 6-byte prefix): refused, never
    /// guessed (plan §4.3).
    Ambiguous,
}

/// The answer to a direct send: what to wait for, and how long.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectSend {
    /// The acknowledgement code a later [`MeshEvent::Acknowledged`] carries.
    pub ack: u32,
    /// Whether it went by flood (no route known).
    pub flood: bool,
    /// The radio's suggestion for how long to wait for the acknowledgement.
    pub timeout: Duration,
}

/// What a message's own packet carries that tells it from its sender's other messages, the same each time the packet is
/// heard. What is made here at each reception (the time it was heard) never is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacketMark {
    /// The sender's own time, in the message's `sent_at`: it gives the order of the sender's messages too (MeshCore).
    SenderTime,
    /// The sender's id for the packet, which says nothing of its order (Meshtastic). `sent_at` is when it was heard.
    Id(u32),
    /// Nothing. `sent_at` is when it was heard.
    None,
}

/// Something that happened on the mesh or the link.
#[derive(Clone, Debug, PartialEq)]
pub enum MeshEvent {
    Connected {
        identity: Identity,
    },
    Disconnected {
        reason: String,
    },
    /// A direct message. `from` is what the network names the sender by (MeshCore: the first 6 bytes of its key, a
    /// Meshtastic node number), which alone is never an identity. Who sent it is `sender_key` when the network
    /// authenticated the sender with the message, else what [`MeshNetwork::resolve_sender`] makes of `from` where the
    /// network's radios authenticate senders (MeshCore's), refusing a match of two; else no one.
    Direct {
        from: NodeKey,
        /// The sender's key, set only when the network authenticated it with this message (a helper network's PKC
        /// message: the key it was decrypted with). MeshCore leaves it `None`: its radios authenticate the sender and
        /// name it by a prefix, which its `resolve_sender` resolves among the radio's contacts.
        sender_key: Option<NodeKey>,
        /// The sender's time where `mark` is [`PacketMark::SenderTime`], else when it was heard.
        sent_at: u32,
        mark: PacketMark,
        text: String,
        hops: Option<u8>,
        snr: Option<f32>,
    },
    /// A room server's relay of a post (MeshCore's signed text): `room` is the server that sent it, `author` the
    /// first bytes of the key of the person who wrote it, `posted_at` the post's own time. Only the room server is
    /// authenticated by the radios, so this is never a direct message from `author`.
    RoomPost {
        room: NodeKey,
        author: AuthorPrefix,
        posted_at: u32,
        text: String,
        hops: Option<u8>,
        snr: Option<f32>,
    },
    /// A channel message. Where the network's [`NetworkTraits::channel_sender_in_text`], its text carries its sender's
    /// name, which nothing verifies, and `from` is `None`; otherwise `from` is the sending node.
    Channel {
        channel: ChannelRef,
        from: Option<NodeKey>,
        /// As a direct message's.
        sent_at: u32,
        mark: PacketMark,
        text: String,
        hops: Option<u8>,
        snr: Option<f32>,
    },
    /// A channel datagram with its application's type on the network (MeshCore's data type).
    Data {
        channel: ChannelRef,
        app: u32,
        payload: Vec<u8>,
        hops: Option<u8>,
        snr: Option<f32>,
    },
    /// A direct send was acknowledged by its recipient.
    Acknowledged {
        ack: u32,
        round_trip: Duration,
    },
    /// A direct send was passed on by a neighbour, but its recipient's acknowledgement did not come (Meshtastic's
    /// implicit acknowledgement, through its helper): the mesh took it, and sending it again would most likely double it.
    Relayed {
        ack: u32,
    },
    /// A direct send was not delivered, with the radio's reason (a routing error, no acknowledgement in time): the
    /// acknowledgement awaited will not come.
    NotDelivered {
        ack: u32,
        reason: String,
    },
    /// A node's advert was heard. A node the radio stores (known, or added now by its auto-add) comes with
    /// `not_stored` empty: read the contacts for its details. `not_stored` carries a node the radio heard but did not
    /// store (manual add, past its hop limit, or a full table); messages from it cannot be read until it is added.
    Advert {
        key: NodeKey,
        not_stored: Option<MeshContact>,
    },
    /// The radio learned a new route to a node.
    PathUpdated {
        key: NodeKey,
    },
    /// Messages are waiting on the radio (when the connection does not fetch them by itself).
    MessagesWaiting,
    /// The radio's contact table is full.
    ContactsFull,
}

/// The radio's region preset and identity settings.
#[derive(Clone, Debug, PartialEq)]
pub struct RadioSettings {
    pub name: String,
    /// The radio's clock, Unix seconds.
    pub clock: Option<u32>,
    pub frequency_khz: u32,
    pub bandwidth_hz: u32,
    pub spreading_factor: u8,
    pub coding_rate: u8,
    pub tx_power_dbm: i8,
}

/// The radio's health.
#[derive(Clone, Debug, PartialEq)]
pub struct RadioState {
    pub connected: bool,
    pub battery_mv: Option<u16>,
    /// The nodes the radio knows, newest heard first.
    pub heard: Vec<MeshContact>,
    /// Seconds spent sending and receiving since the radio started, when its firmware counts them.
    pub airtime_tx_secs: Option<u32>,
    pub airtime_rx_secs: Option<u32>,
}

/// The link to the radio as its connection last saw it, without asking the radio.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkStatus {
    pub connected: bool,
    /// How the radio is reached (`tcp 127.0.0.1:5000`, `serial /dev/ttyACM0`).
    pub link: String,
    /// Links opened since the connection started.
    pub connects: u32,
    /// When the radio last sent anything.
    pub last_frame: Option<Instant>,
    pub battery_mv: Option<u16>,
    pub last_error: Option<String>,
}

/// A radio's private key, as its network's custody exports it (§4.12): zeroed when dropped, never printed.
pub struct PrivateKey(Zeroizing<Vec<u8>>);

impl PrivateKey {
    /// The key from `bytes`, copied once into its own block.
    pub fn from_slice(bytes: &[u8]) -> PrivateKey {
        PrivateKey(Zeroizing::new(bytes.to_vec()))
    }

    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for PrivateKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PrivateKey(<redacted>)")
    }
}

/// Why a mesh call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeshError {
    NotConnected,
    /// The radio did not answer in time.
    Timeout,
    /// The radio refused (its reason).
    Refused(String),
    /// The text or data is over the network's limit; fit it first.
    TooLong {
        len: usize,
        max: usize,
    },
    /// No contact has this key.
    UnknownNode,
    /// Another contact matches the name the network sends this key by (MeshCore: a shared 6-byte prefix), so the
    /// radio cannot be told which one is meant (plan §4.3).
    AmbiguousNode,
    /// Empty text.
    Empty,
    /// The firmware build, or the network, leaves this out.
    Unsupported,
    /// A private key that is not one of the radio's network (the wrong length): nothing was sent to the radio.
    InvalidKey,
    /// `in_flight` direct sends already await their acknowledgement, the most the radio holds
    /// ([`NetworkTraits::ack`]): try again after one comes.
    Busy {
        in_flight: usize,
    },
}

impl fmt::Display for MeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MeshError::NotConnected => f.write_str("the radio is not connected"),
            MeshError::Timeout => f.write_str("the radio did not answer in time"),
            MeshError::Refused(reason) => write!(f, "the radio refused: {reason}"),
            MeshError::TooLong { len, max } => write!(f, "{len} bytes is over the limit of {max}"),
            MeshError::UnknownNode => f.write_str("the radio has no contact with that key"),
            MeshError::AmbiguousNode => f.write_str("another contact shares that key's prefix"),
            MeshError::Empty => f.write_str("nothing to send"),
            MeshError::Unsupported => f.write_str("the radio's firmware does not offer this"),
            MeshError::InvalidKey => f.write_str("the key is not a private key of this radio's network"),
            MeshError::Busy { in_flight } => {
                write!(f, "{in_flight} direct messages are waiting for their acknowledgement")
            }
        }
    }
}

impl std::error::Error for MeshError {}

/// A mesh network reached through one radio. Calls block until the radio answers or its timeout passes. What a
/// network may leave out (custody, positions, contact tables) has a default that says so; its [`NetworkTraits`] say
/// which it offers.
pub trait MeshNetwork: Send + Sync {
    fn network(&self) -> NetworkId;
    /// What it carries and offers.
    fn traits(&self) -> NetworkTraits;
    /// Our radio's key and name, once it has answered.
    fn identity(&self) -> Option<Identity>;
    fn is_connected(&self) -> bool;
    /// The link as the connection last saw it, without asking the radio.
    fn link_status(&self) -> LinkStatus {
        LinkStatus {
            connected: self.is_connected(),
            ..LinkStatus::default()
        }
    }
    /// The nodes the radio knows.
    fn contacts(&self) -> Result<Vec<MeshContact>, MeshError>;
    /// Who a direct message's `from` is, for a network whose radios authenticate the sender they name (MeshCore: its
    /// prefix among the radio's contacts as they are now). By default no one: a network's name for a node (a
    /// Meshtastic node number) is never an identity, and such a network says who sent a message only by the event's
    /// `sender_key`.
    fn resolve_sender(&self, from: &NodeKey) -> Result<SenderMatch, MeshError> {
        let _ = from;
        Ok(SenderMatch::None)
    }
    /// Keeps `key` among the radio's contacts whatever else it hears (MeshCore: a favourite, without which its
    /// messages cannot be read, CM0), named `name` when it is new. By default nothing to do.
    fn keep_contact(&self, key: &NodeKey, name: &str) -> Result<(), MeshError> {
        let _ = (key, name);
        Ok(())
    }
    /// A direct message, stamped `sent_at` (Unix seconds). `attempt` (0 to 3) marks a resend.
    fn send_direct(&self, to: &NodeKey, text: &str, sent_at: u32, attempt: u8) -> Result<DirectSend, MeshError>;
    /// Forgets the route to a node, so the next send floods (the second try of plan §4.3's delivery).
    fn reset_route(&self, to: &NodeKey) -> Result<(), MeshError>;
    /// A channel message; the radio adds our name where the network carries it in the text.
    fn send_channel(&self, channel: &ChannelRef, text: &str, sent_at: u32) -> Result<(), MeshError>;
    /// A channel datagram with its application's type on the network.
    fn send_data(&self, channel: &ChannelRef, app: u32, payload: &[u8]) -> Result<(), MeshError>;
    /// The next event, waiting up to `wait`.
    fn next_event(&self, wait: Duration) -> Option<MeshEvent>;
    /// Fetches the messages waiting on the radio, for a caller that polls.
    fn fetch_waiting(&self) -> Result<Vec<MeshEvent>, MeshError>;
    fn radio_state(&self) -> Result<RadioState, MeshError>;
    fn radio_settings(&self) -> Result<RadioSettings, MeshError>;
    /// Sets the radio's clock, Unix seconds.
    fn set_clock(&self, unix_secs: u32) -> Result<(), MeshError>;
    /// Sets the name the radio advertises.
    fn set_name(&self, name: &str) -> Result<(), MeshError>;
    /// Announces the radio: to the whole mesh by flood, or to the radios in range.
    fn send_advert(&self, flood: bool) -> Result<(), MeshError>;
    /// Sets the position the radio advertises, degrees ([`NetworkTraits::positions`]).
    fn set_position(&self, lat: f64, lon: f64) -> Result<(), MeshError> {
        let _ = (lat, lon);
        Err(MeshError::Unsupported)
    }
    /// The position the radio's own advert carries as it last said, millionths of a degree ((0, 0): none); none when
    /// it cannot say.
    fn own_position(&self) -> Option<(i32, i32)> {
        None
    }
    /// The radio's private key ([`NetworkTraits::custody`]), where its build gives it.
    fn export_private_key(&self) -> Result<PrivateKey, MeshError> {
        Err(MeshError::Unsupported)
    }
    /// Gives the radio a key an export gave, whose identity it then takes ([`NetworkTraits::custody`]).
    fn import_private_key(&self, key: PrivateKey) -> Result<(), MeshError> {
        drop(key);
        Err(MeshError::Unsupported)
    }
}

#[cfg(test)]
#[path = "network_tests.rs"]
mod tests;
