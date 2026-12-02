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

//! One trait for a mesh network (plans/Chat-Mesh.md §4.1): what the server's adapter and the apps need of a radio,
//! whatever the network. MeshCore implements it ([`crate::meshcore::MeshCore`]); the Meshtastic helper (§4.9) and
//! LXMF (§4.10) are to implement it later, so nothing here is MeshCore's alone.

use std::fmt;
use std::time::Duration;

/// A node's address on its network: a MeshCore public key (32 bytes), and in a received direct message the prefix
/// it is named by.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeKey(pub Vec<u8>);

impl NodeKey {
    pub fn to_hex(&self) -> String {
        crate::meshcore::hex(&self.0)
    }

    pub fn from_hex(text: &str) -> Option<NodeKey> {
        crate::meshcore::unhex(text).map(NodeKey)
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

/// The first bytes of a key that a network names someone by without authenticating them (MeshCore: the 4-byte author
/// of a room server's post). Never a [`NodeKey`]: it identifies no contact and may match several.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct AuthorPrefix(pub [u8; 4]);

impl fmt::Debug for AuthorPrefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AuthorPrefix({})", crate::meshcore::hex(&self.0))
    }
}

impl fmt::Display for AuthorPrefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&crate::meshcore::hex(&self.0))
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

/// Something that happened on the mesh or the link.
#[derive(Clone, Debug, PartialEq)]
pub enum MeshEvent {
    Connected {
        identity: Identity,
    },
    Disconnected {
        reason: String,
    },
    /// A direct message, authenticated by the radios. `from` is what the network names the sender by (MeshCore: the
    /// first 6 bytes of its key); resolve it through the contacts and refuse a match of two.
    Direct {
        from: NodeKey,
        sent_at: u32,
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
    /// A channel message: its text carries its sender's name, which nothing verifies.
    Channel {
        channel: u8,
        sent_at: u32,
        text: String,
        hops: Option<u8>,
        snr: Option<f32>,
    },
    /// A channel datagram with its application type.
    Data {
        channel: u8,
        data_type: u16,
        payload: Vec<u8>,
        hops: Option<u8>,
        snr: Option<f32>,
    },
    /// A direct send was acknowledged by its recipient.
    Acknowledged {
        ack: u32,
        round_trip: Duration,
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
    /// Another contact shares this key's 6-byte prefix, so the radio cannot be told which one is meant (plan §4.3).
    AmbiguousNode,
    /// Empty text.
    Empty,
    /// The firmware build leaves this out.
    Unsupported,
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
        }
    }
}

impl std::error::Error for MeshError {}

/// A mesh network reached through one radio. Calls block until the radio answers or its timeout passes.
pub trait MeshNetwork: Send + Sync {
    /// The network's name (`meshcore`).
    fn network(&self) -> &'static str;
    /// Our radio's key and name, once it has answered.
    fn identity(&self) -> Option<Identity>;
    fn is_connected(&self) -> bool;
    /// The nodes the radio knows.
    fn contacts(&self) -> Result<Vec<MeshContact>, MeshError>;
    /// A direct message, stamped `sent_at` (Unix seconds). `attempt` (0 to 3) marks a resend.
    fn send_direct(&self, to: &NodeKey, text: &str, sent_at: u32, attempt: u8) -> Result<DirectSend, MeshError>;
    /// Forgets the route to a node, so the next send floods (the second try of plan §4.3's delivery).
    fn reset_route(&self, to: &NodeKey) -> Result<(), MeshError>;
    /// A channel message by its slot; the radio adds our name.
    fn send_channel(&self, channel: u8, text: &str, sent_at: u32) -> Result<(), MeshError>;
    /// A channel datagram with an application type.
    fn send_data(&self, channel: u8, data_type: u16, payload: &[u8]) -> Result<(), MeshError>;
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
}
