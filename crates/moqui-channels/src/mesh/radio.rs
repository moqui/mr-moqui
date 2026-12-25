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

//! One radio on this node: its connection ([`Radio`]) and the work it brings ([`Session`]).
//!
//! - **[`Radio`]**: the radio's connection, opened by its network's driver ([`super::drivers`]: MeshCore's is
//!   moqui-mesh's threads, reconnect with backoff, keepalive, waiting messages fetched as they come), and a pump
//!   thread of its own that reads its events: an acknowledgement goes to the [`AckBook`] at once, so a delivery waiting
//!   for one on the delivery worker's thread is not held up by the database work; everything else waits in its inbox for the
//!   session. At most the network's window of direct sends ([`moqui_mesh::NetworkTraits::in_flight`]) wait for their
//!   acknowledgement at once, the size of the radio's own table (MeshCore: 8, CM0); one more is refused as
//!   [`MeshError::Busy`].
//! - **[`Session::step`]** takes the inbox's events in a context of the caller's (the radio's worker thread, or a test):
//!   a connect writes the radio's key, name and preset to its `MeshRadio` row and the bridge's status, sets the
//!   channels the bridge's rooms are mapped to on their slots, and adds every registered address as a favourite
//!   contact; a direct message and a channel message go to [`super::inbound`]; a lost link marks both not connected.
//!   [`Session::refresh`] (each minute) writes the battery and the last frame, sets the channels again when the
//!   mappings changed, sends a test the administrator asked for, and every ten minutes what the radio hears.
//! - **Airtime** (CM4, [`super::budget`]): every send is counted on the radio's [`Meter`], estimated by its driver
//!   (MeshCore: from its preset and the packet's bytes); [`Session::refresh`] reads the radio's own count, takes the
//!   budget from the row and writes what was spent, the queue and the drops; [`Session::step`] sends the digests due
//!   ([`super::policy::send_digests`]).

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_core::service::chat_bridge::{note_status, BridgeInfo};
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::{lock, read, write};
use moqui_mesh::link::{Connector, Link, SerialConnector, TcpConnector};
use moqui_mesh::{
    AckModel, AirtimeSource, ChannelRef, ConnectOptions, DirectSend, MeshError, MeshEvent, NetworkTraits, NodeKey,
    NodeKind,
};
use serde_json::{json, Value as Json};

use super::budget::{Answer, Budget, Hold, Meter, BUSY_LINE};
use super::drivers::{Driver, RadioDriver};
use super::{inbound, now_millis, Inner};

const RADIO: &str = "moqui.chat.MeshRadio";
/// How what a bridge's row says begins while the radio has no slot for a channel of its rooms.
const NO_SLOT: &str = "No slot is left on the radio";
/// What the node holding a radio reads of it as it runs (D4): written here, never on [`RADIO`].
pub(crate) const STATE: &str = "moqui.chat.MeshRadioState";
/// A radio with its [`STATE`], for the reads that need both.
pub(crate) const RADIO_STATE: &str = "moqui.chat.MeshRadioAndState";
/// The fields of [`STATE`] beside its key: [`update_radio`] writes these to the state row, the rest to the radio's.
pub(crate) const STATE_FIELDS: &[&str] = &[
    "statusId",
    "lastStatusDate",
    "lastError",
    "lastErrorDate",
    "lastFrameDate",
    "batteryMv",
    "heardJson",
    "heardDate",
    "testRequestJson",
    "testResultText",
    "airtimeLegalPct",
    "airtimeUsedMs",
    "airtimeAllowedMs",
    "airtimeMeasured",
    "airtimeDate",
    "queueDepth",
    "droppedCount",
    "limitedDate",
    "unackedCount",
    "queueOldestDate",
    "downSinceDate",
    "helperFound",
    "helperVersion",
    "firmwareVersion",
    "channelUtilPct",
    "airUtilTxPct",
];
const MAPPING: &str = "moqui.chat.ChatRoomBridge";
/// How long an answer to a radio waits for room in its table of expected acknowledgements (a delivery does not wait:
/// it answers Wait).
pub const REPLY_FLIGHT_WAIT: Duration = Duration::from_secs(5);
/// The shortest wait for an acknowledgement, whatever the radio suggests; the longest is its network's
/// ([`NetworkTraits::ack_wait`]).
pub const ACK_WAIT_MIN: Duration = Duration::from_secs(2);
/// The longest an administrator's test send waits for its acknowledgement on the session's thread.
const TEST_ACK_WAIT: Duration = Duration::from_secs(15);
/// Acknowledgements kept for a sender that has not asked yet.
const ACK_KEEP: Duration = Duration::from_secs(120);
/// Events kept for the session; past it the oldest go.
const INBOX_MAX: usize = 1024;
/// How often the battery, the last frame and the channels are written and checked.
pub const REFRESH: Duration = Duration::from_secs(60);
/// How long the radio's channels wait to be tried again when it did not take them all: at first, and at most.
const CHANNELS_AGAIN: Duration = Duration::from_secs(120);
const CHANNELS_AGAIN_MAX: Duration = Duration::from_secs(3600);
/// How often the contacts the radio hears are read (a whole contact list is slow over serial).
const HEARD_EVERY: Duration = Duration::from_secs(600);
/// How often a test send an administrator asked for is looked for.
const TEST_EVERY: Duration = Duration::from_secs(5);
/// The latest messages heard, kept for the Mesh section.
const HEARD_MESSAGES: usize = 20;
const HEARD_CONTACTS: usize = 30;
/// How often the digests due are looked for.
const DIGEST_EVERY: Duration = Duration::from_secs(10);

// ---- the radio's row ----

/// How a radio is reached, from its `MeshRadio` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    Serial(String),
    /// A host and port; port 0 when the row has none, the network's own default (MeshCore's 5000).
    Tcp(String, u16),
}

/// A radio's `MeshRadio` row, as the adapter reads it.
#[derive(Clone, Debug)]
pub struct RadioRow {
    pub mesh_radio_id: String,
    pub chat_bridge_id: String,
    pub reach: Option<Reach>,
    pub strangers: bool,
    /// The airtime budget (CM4), each setting's default where the row has none.
    pub budget: Budget,
    /// The airtime the row says was spent in the window, and when it was written: a new process starts from it.
    pub airtime_used: Option<(i64, i64)>,
    /// When a session last heard the radio (`lastFrameDate`), in milliseconds.
    pub last_frame: Option<i64>,
}

/// How long before the last frame of a radio's last session a channel may have ended that the session had not cleared.
const ENDED_BEFORE: i64 = 3_600_000;

fn text(row: &EntityValue, field: &str) -> Option<String> {
    row.get(field)
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn whole(row: &EntityValue, field: &str) -> Option<i64> {
    text(row, field).and_then(|text| text.split('.').next().and_then(|whole| whole.parse::<i64>().ok()))
}

impl RadioRow {
    pub fn of(row: &EntityValue) -> RadioRow {
        let reach = match text(row, "connectionKind").as_deref() {
            Some("serial") => text(row, "serialPath").map(Reach::Serial),
            Some("tcp") => text(row, "tcpHost").map(|host| {
                let port = text(row, "tcpPort")
                    .and_then(|port| port.split('.').next().and_then(|whole| whole.parse::<u16>().ok()))
                    .filter(|port| *port > 0)
                    .unwrap_or(0);
                Reach::Tcp(host, port)
            }),
            _ => None,
        };
        RadioRow {
            mesh_radio_id: text(row, "meshRadioId").unwrap_or_default(),
            chat_bridge_id: text(row, "chatBridgeId").unwrap_or_default(),
            reach,
            strangers: text(row, "strangersEnabled").as_deref() == Some("Y"),
            budget: Budget::of(
                text(row, "airtimeBudgetPct").and_then(|share| share.parse::<f64>().ok()),
                whole(row, "airtimeWindowMinutes"),
                whole(row, "queueCap"),
                (whole(row, "frequencyKhz"), whole(row, "bandwidthHz")),
            ),
            airtime_used: whole(row, "airtimeUsedMs")
                .zip(row.get("airtimeDate").and_then(moqui_core::user::value_millis))
                .map(|(used, at)| (at, used)),
            last_frame: row.get("lastFrameDate").and_then(moqui_core::user::value_millis),
        }
    }

    /// The radio of bridge `bridge_id`, read now with its state.
    ///
    /// # Errors
    ///
    /// When the row cannot be read.
    pub fn of_bridge(facade: &EntityFacade, bridge_id: &str) -> Result<Option<RadioRow>, moqui_lib::error::Error> {
        Ok(facade
            .find(RADIO_STATE)?
            .eq("chatBridgeId", Value::string(bridge_id))
            .disable_authz()
            .one()?
            .map(|row| RadioRow::of(&row)))
    }
}

/// Write `fields` to radio `radio_id`: its running state ([`STATE_FIELDS`]) to its [`STATE`] row, made when it has
/// none, and the rest (what it said of itself at a connect) to its own row; a failure is logged.
pub fn update_radio(facade: &EntityFacade, radio_id: &str, fields: Vec<(String, Value)>) {
    let (state, own): (Vec<_>, Vec<_>) = fields
        .into_iter()
        .partition(|(name, _)| STATE_FIELDS.contains(&name.as_str()));
    if !own.is_empty() {
        let result = facade.find(RADIO).and_then(|find| {
            find.eq("meshRadioId", Value::string(radio_id))
                .disable_authz()
                .update_all(own)
        });
        if let Err(error) = result {
            tracing::warn!("Mesh radio {radio_id}: its row was not written: {error}");
        }
    }
    if !state.is_empty() {
        update_state(facade, radio_id, None, state);
    }
}

/// Write `fields` to radio `radio_id`'s [`STATE`] row, made when it has none; with `only`, only while that row's
/// condition holds. The number of rows written; a failure is logged as none.
pub(crate) fn update_state(
    facade: &EntityFacade,
    radio_id: &str,
    only: Option<Condition>,
    fields: Vec<(String, Value)>,
) -> i64 {
    let result = facade.make_value(STATE).and_then(|mut row| {
        row.set("meshRadioId", Value::string(radio_id));
        row.create_if_missing(facade)?;
        let mut find = facade.find(STATE)?.eq("meshRadioId", Value::string(radio_id));
        if let Some(only) = only {
            find = find.condition(only);
        }
        find.disable_authz().update_all(fields)
    });
    match result {
        Ok(count) => count,
        Err(error) => {
            tracing::warn!("Mesh radio {radio_id}: its state was not written: {error}");
            0
        }
    }
}

pub(super) fn stamp(millis: i64) -> Value {
    moqui_core::user::stamp_value(millis)
}

// ---- the link ----

/// Whether an address is this machine's or a private network's: loopback, RFC 1918, link-local, or an IPv6 unique
/// local address.
pub fn local_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// Whether `chat/mesh@tcp-public-hosts` lets a radio's TCP host be any address.
pub fn public_hosts_allowed() -> bool {
    moqui_core::context::conf_env::setting("chat/mesh@tcp-public-hosts").eq_ignore_ascii_case("true")
}

/// The host's addresses, refused when one is not local and public hosts are not allowed: a TCP companion has no
/// authentication, so anyone on its network can use it (plans/archive/Chat-Mesh.md §4.2).
///
/// # Errors
///
/// `publicHost: ...`, or why the name did not resolve.
pub fn check_host(host: &str, port: u16, allow_public: bool) -> Result<Vec<SocketAddr>, String> {
    let addresses: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|error| format!("noHost: {host} did not resolve: {error}"))?
        .collect();
    if addresses.is_empty() {
        return Err(format!("noHost: {host} has no address"));
    }
    if !allow_public {
        if let Some(public) = addresses.iter().find(|address| !local_address(address.ip())) {
            return Err(format!(
                "publicHost: {host} is {}, not a loopback or private address (chat/mesh@tcp-public-hosts allows any)",
                public.ip()
            ));
        }
    }
    Ok(addresses)
}

/// The link to the radio `row` names: its serial path at `baud`, or its TCP host (port `default_port` when the row
/// has none), reached only at the addresses checked at each connect ([`LocalTcp`]). For a driver's open.
///
/// # Errors
///
/// No way to reach it in the row, or a TCP host that is not local.
pub(crate) fn connector_of(row: &RadioRow, baud: u32, default_port: u16) -> Result<Box<dyn Connector>, String> {
    match &row.reach {
        Some(Reach::Serial(path)) => Ok(Box::new(SerialConnector::new(path.clone(), baud))),
        Some(Reach::Tcp(host, port)) => {
            let port = if *port == 0 { default_port } else { *port };
            let allow_public = public_hosts_allowed();
            check_host(host, port, allow_public)?;
            Ok(Box::new(LocalTcp {
                host: host.clone(),
                port,
                allow_public,
            }))
        }
        None => Err("noConnection: The radio has no serial path or TCP host".to_string()),
    }
}

/// A TCP companion reached only at a local address: each connect resolves and checks the host again and connects to
/// the very addresses it checked, so a name that resolves elsewhere between the two (rebinding, a spoofed mDNS answer)
/// is never reached.
struct LocalTcp {
    host: String,
    port: u16,
    allow_public: bool,
}

impl Connector for LocalTcp {
    fn connect(&mut self) -> std::io::Result<Link> {
        let addresses = check_host(&self.host, self.port, self.allow_public)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::PermissionDenied, error))?;
        TcpConnector::connect_to(&addresses, Duration::from_secs(5))
    }

    fn describe(&self) -> String {
        format!("tcp {}:{}", self.host, self.port)
    }
}

// ---- acknowledgements ----

/// The direct sends waiting for an acknowledgement, and the acknowledgements come.
#[derive(Default)]
pub struct AckBook {
    /// Each send's acknowledgement code and when the radio stops waiting for it.
    pending: HashMap<u32, Instant>,
    arrived: HashMap<u32, Instant>,
    /// Sends the radio said were not delivered (a helper's radio), with its reason: no acknowledgement will come.
    failed: HashMap<u32, (Instant, String)>,
    /// Sends going to the radio now, their room in the window held while the book is not (CM11b review: the book is
    /// never held across a send, which may wait on the radio or a helper).
    reserved: usize,
}

impl AckBook {
    fn prune(&mut self, now: Instant) {
        self.pending.retain(|_, until| *until > now);
        self.arrived.retain(|_, at| now.duration_since(*at) < ACK_KEEP);
        self.failed.retain(|_, (at, _)| now.duration_since(*at) < ACK_KEEP);
    }
}

// ---- the radio ----

/// One radio's connection on this node. See the module notes.
pub struct Radio {
    pub bridge_id: String,
    pub radio_id: String,
    /// The radio, as its network's driver opened it.
    pub core: Arc<dyn RadioDriver>,
    /// Its network's driver.
    pub driver: &'static dyn Driver,
    /// What the radio spent of its airtime budget (kept by the adapter across reconnects).
    pub meter: Arc<Meter>,
    book: Mutex<AckBook>,
    acked: Condvar,
    inbox: Mutex<VecDeque<MeshEvent>>,
    arrived: Condvar,
    /// The channels set on the radio: a mapping's external room id to its channel.
    slots: Mutex<HashMap<String, ChannelRef>>,
    /// Held to write while the channels are set on the radio, and to read from a channel's lookup until the radio took what
    /// goes on it ([`Radio::send_to_room`]).
    setting: RwLock<()>,
    stop: AtomicBool,
    pump: Mutex<Option<JoinHandle<()>>>,
    /// Its queue as the last refresh found it, for the gauges (CM8, [`super::health`]).
    pub(crate) queue_seen: super::health::QueueSeen,
}

impl Radio {
    /// Connects to the radio `row` names, through its network's `driver`, and starts its pump. The connection opens in
    /// the background and again after each loss.
    ///
    /// # Errors
    ///
    /// No way to reach it in the row, or a TCP host that is not local; the pump's thread not made.
    pub fn open(
        driver: &'static dyn Driver,
        row: &RadioRow,
        meter: Arc<Meter>,
        options: ConnectOptions,
    ) -> Result<Arc<Radio>, String> {
        let core = driver.open(row, options)?;
        let radio = Arc::new(Radio {
            bridge_id: row.chat_bridge_id.clone(),
            radio_id: row.mesh_radio_id.clone(),
            core,
            driver,
            meter,
            book: Mutex::new(AckBook::default()),
            acked: Condvar::new(),
            inbox: Mutex::new(VecDeque::new()),
            arrived: Condvar::new(),
            slots: Mutex::new(HashMap::new()),
            setting: RwLock::new(()),
            stop: AtomicBool::new(false),
            pump: Mutex::new(None),
            queue_seen: super::health::QueueSeen::default(),
        });
        let weak = Arc::downgrade(&radio);
        let handle = std::thread::Builder::new()
            .name(format!("moqui-mesh-{}", row.chat_bridge_id))
            .spawn(move || pump(&weak))
            .map_err(|error| format!("noThread: the radio's reader did not start: {error}"))?;
        *lock(&radio.pump) = Some(handle);
        Ok(radio)
    }

    /// Stops the pump and closes the connection once the last handle goes.
    pub fn close(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.arrived.notify_all();
        self.acked.notify_all();
        let handle = lock(&self.pump).take();
        if let Some(handle) = handle {
            if handle.thread().id() != std::thread::current().id() {
                let _ = handle.join();
            }
        }
    }

    pub fn is_connected(&self) -> bool {
        self.core.is_connected()
    }

    /// Whether it was closed (its session ended).
    pub fn is_closed(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// What its network carries and offers.
    pub fn traits(&self) -> NetworkTraits {
        self.core.traits()
    }

    /// The direct sends waiting for their acknowledgement now (at most the network's window).
    pub fn unacknowledged(&self) -> usize {
        let mut book = lock(&self.book);
        book.prune(Instant::now());
        book.pending.len()
    }

    /// The channel of a channel mapping's external room id, once set on the radio.
    pub fn slot_of(&self, external_room_id: &str) -> Option<ChannelRef> {
        lock(&self.slots).get(external_room_id).cloned()
    }

    /// The external room id of a channel.
    pub fn channel_of(&self, channel: &ChannelRef) -> Option<String> {
        lock(&self.slots)
            .iter()
            .find(|(_, at)| *at == channel)
            .map(|(room, _)| room.clone())
    }

    /// A direct message's estimated time on air, as its driver estimates it.
    pub fn direct_airtime(&self, text: &str) -> Duration {
        self.core.direct_airtime(text)
    }

    /// A channel message's estimated time on air, with what the radio adds to it.
    pub fn channel_airtime(&self, text: &str) -> Duration {
        self.core.channel_airtime(text)
    }

    /// What of a reply to the key `hex` may go now (CM4, [`Meter::answer`]): its `parts` (`true`), or within its limit
    /// the busy line alone, once, or nothing (`false`); and the airtime it reserves until it is sent. The radio's own
    /// answers to a line have a command's ceiling and limit.
    pub fn answer_parts(&self, hex: &str, parts: Vec<String>) -> (Vec<String>, bool, Option<Hold<'_>>) {
        let need = parts
            .iter()
            .map(|part| self.direct_airtime(part).as_millis())
            .sum::<u128>();
        let busy_ms = self.direct_airtime(BUSY_LINE).as_millis();
        let as_ms = |ms: u128| i64::try_from(ms).unwrap_or(i64::MAX);
        let (answer, hold) = self
            .meter
            .answer(&[format!("key:{hex}")], self.meter.now(), as_ms(need), as_ms(busy_ms));
        match answer {
            Answer::Send => (parts, true, hold),
            Answer::Busy => (vec![BUSY_LINE.to_string()], false, hold),
            Answer::Drop => (Vec::new(), false, None),
        }
    }

    /// A channel message on `channel`, its airtime counted.
    ///
    /// # Errors
    ///
    /// The radio's refusal.
    pub fn send_channel(&self, channel: &ChannelRef, text: &str, sent_at: u32) -> Result<(), MeshError> {
        self.core.send_channel(channel, text, sent_at)?;
        self.meter.spend(self.meter.now(), self.channel_airtime(text));
        Ok(())
    }

    /// [`Radio::send_channel`] on the channel external room id `external_room_id` has now, which stays its own until the
    /// radio took the text; none while it is not set on the radio.
    pub fn send_to_room(&self, external_room_id: &str, text: &str, sent_at: u32) -> Option<Result<(), MeshError>> {
        let _setting = read(&self.setting);
        let channel = self.slot_of(external_room_id)?;
        Some(self.send_channel(&channel, text, sent_at))
    }

    /// The longest wait for an acknowledgement on its network.
    fn ack_wait(&self) -> Duration {
        self.traits().ack_wait.max(ACK_WAIT_MIN)
    }

    fn on_event(&self, event: MeshEvent) {
        let settled = match &event {
            MeshEvent::Acknowledged { ack, .. } => Some((*ack, None)),
            // a neighbour passed it on and the recipient's acknowledgement did not come: taken, as sending it again
            // would most likely double it (CM11b)
            MeshEvent::Relayed { ack } => {
                tracing::info!(
                    "Mesh radio of bridge {}: a direct message was relayed, its recipient's acknowledgement not heard",
                    self.bridge_id
                );
                Some((*ack, None))
            }
            MeshEvent::NotDelivered { ack, reason } => Some((*ack, Some(reason.clone()))),
            _ => None,
        };
        if let Some((ack, failure)) = settled {
            let mut book = lock(&self.book);
            book.pending.remove(&ack);
            match failure {
                None => {
                    book.arrived.insert(ack, Instant::now());
                }
                Some(reason) => {
                    book.failed.insert(ack, (Instant::now(), reason));
                }
            }
            drop(book);
            self.acked.notify_all();
            return;
        }
        let mut inbox = lock(&self.inbox);
        if inbox.len() >= INBOX_MAX {
            inbox.pop_front();
            tracing::warn!(
                "Mesh radio of bridge {}: its oldest event was dropped, unread",
                self.bridge_id
            );
        }
        inbox.push_back(event);
        drop(inbox);
        self.arrived.notify_all();
    }

    /// The events come, waiting up to `wait` for the first.
    pub fn take_events(&self, wait: Duration) -> Vec<MeshEvent> {
        let inbox = lock(&self.inbox);
        let (mut inbox, _) = self
            .arrived
            .wait_timeout_while(inbox, wait, |inbox| {
                inbox.is_empty() && !self.stop.load(Ordering::SeqCst)
            })
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inbox.drain(..).collect()
    }

    /// A direct message, once the radio's table of expected acknowledgements has room (the network's window), waiting
    /// up to `flight_wait` for it. `attempt` (0 to 3) marks a resend. On a network with no acknowledgements nothing is
    /// awaited.
    ///
    /// # Errors
    ///
    /// The radio's refusal, or no room in its table within `flight_wait` ([`MeshError::Busy`]).
    pub fn send_direct(
        &self,
        to: &NodeKey,
        text: &str,
        attempt: u8,
        flight_wait: Duration,
    ) -> Result<DirectSend, MeshError> {
        let deadline = Instant::now() + flight_wait;
        let traits = self.traits();
        let in_flight = traits.in_flight();
        let mut book = lock(&self.book);
        loop {
            let now = Instant::now();
            book.prune(now);
            if book.pending.len() + book.reserved < in_flight {
                break;
            }
            if now >= deadline || self.stop.load(Ordering::SeqCst) {
                return Err(MeshError::Busy { in_flight });
            }
            let wait = deadline.saturating_duration_since(now).min(Duration::from_millis(250));
            book = self
                .acked
                .wait_timeout(book, wait)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        // its room held, and the book let go while the radio takes it; given back however the send ends, a panic too
        book.reserved += 1;
        drop(book);
        let slot = WindowSlot {
            radio: self,
            held: true,
        };
        let sent_at = u32::try_from(now_millis() / 1000).unwrap_or(u32::MAX);
        let result = self.core.send_direct(to, text, sent_at, attempt);
        let mut book = lock(&self.book);
        slot.release(&mut book);
        let sent = match result {
            Ok(sent) => sent,
            Err(error) => {
                drop(book);
                self.acked.notify_all();
                return Err(error);
            }
        };
        // an acknowledgement or a failure that came while the book was let go settles it already
        if traits.ack != AckModel::None && !book.arrived.contains_key(&sent.ack) && !book.failed.contains_key(&sent.ack)
        {
            let wait = sent.timeout.clamp(ACK_WAIT_MIN, self.ack_wait());
            book.pending.insert(sent.ack, Instant::now() + wait);
        }
        drop(book);
        self.meter.spend(self.meter.now(), self.direct_airtime(text));
        Ok(sent)
    }

    /// Whether `sent` was acknowledged within its suggested timeout ([`Acked::Yes`], [`Acked::No`]), or the caller's
    /// time ran out first, at `by`, while the radio still waits for it ([`Acked::OutOfTime`]: ask [`Radio::arrived`]
    /// later).
    pub fn wait_ack(&self, sent: &DirectSend, by: Instant) -> Acked {
        if self.traits().ack == AckModel::None {
            // nothing comes: taken by the radio is as far as anyone knows
            return Acked::Yes;
        }
        let radio_deadline = Instant::now() + sent.timeout.clamp(ACK_WAIT_MIN, self.ack_wait());
        let deadline = radio_deadline.min(by);
        let mut book = lock(&self.book);
        loop {
            if book.arrived.remove(&sent.ack).is_some() {
                book.pending.remove(&sent.ack);
                return Acked::Yes;
            }
            if let Some((_, reason)) = book.failed.remove(&sent.ack) {
                return Acked::Failed(reason);
            }
            let now = Instant::now();
            if now >= deadline || self.stop.load(Ordering::SeqCst) {
                if deadline < radio_deadline && !self.stop.load(Ordering::SeqCst) {
                    return Acked::OutOfTime;
                }
                book.pending.remove(&sent.ack);
                return Acked::No;
            }
            book = self
                .acked
                .wait_timeout(book, deadline.saturating_duration_since(now))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }
}

/// A direct send's room in the radio's window, held while the book is let go ([`Radio::send_direct`]): given back
/// when released, or when dropped without being released (a send that panicked), so the window never shrinks.
struct WindowSlot<'a> {
    radio: &'a Radio,
    held: bool,
}

impl WindowSlot<'_> {
    /// Gives the room back under the book's lock the caller holds.
    fn release(mut self, book: &mut AckBook) {
        book.reserved = book.reserved.saturating_sub(1);
        self.held = false;
    }
}

impl Drop for WindowSlot<'_> {
    fn drop(&mut self) {
        if self.held {
            let mut book = lock(&self.radio.book);
            book.reserved = book.reserved.saturating_sub(1);
            drop(book);
            self.radio.acked.notify_all();
        }
    }
}

/// An earlier send's acknowledgement, asked for again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AckState {
    Arrived,
    /// The radio still waits for it, this long.
    Pending(Duration),
    /// Not come, and no longer awaited: the part goes again.
    Gone,
    /// The radio said it was not delivered, and why (a helper's radio).
    Failed(String),
}

/// What came of a direct send's wait for its acknowledgement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Acked {
    Yes,
    /// Not within the radio's suggested timeout.
    No,
    /// The caller's time ran out first; the radio may still be acknowledged.
    OutOfTime,
    /// The radio said it was not delivered, and why (a helper's radio).
    Failed(String),
}

impl Radio {
    /// What became of the acknowledgement `ack` of an earlier send: come (taken: asked once), or still awaited by the
    /// radio, waited for here until `by`, or given up (the part is sent again).
    pub fn await_pending(&self, ack: u32, by: Instant) -> AckState {
        let mut book = lock(&self.book);
        loop {
            let now = Instant::now();
            book.prune(now);
            if book.arrived.remove(&ack).is_some() {
                book.pending.remove(&ack);
                return AckState::Arrived;
            }
            if let Some((_, reason)) = book.failed.remove(&ack) {
                return AckState::Failed(reason);
            }
            let Some(until) = book.pending.get(&ack).copied() else {
                return AckState::Gone;
            };
            if now >= by || self.stop.load(Ordering::SeqCst) {
                return AckState::Pending(until.saturating_duration_since(now));
            }
            book = self
                .acked
                .wait_timeout(book, until.min(by).saturating_duration_since(now))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }
}

/// Whether the link to bridge `bridge_id`'s radio is trusted, so its registered addresses' lines are verified senders
/// (plans/archive/Chat-Mesh.md §4.5): a serial radio; a TCP radio on a loopback address literal; a TCP radio elsewhere
/// only when an administrator trusts its network (`MeshRadio.trustNetwork`), since a radio on TCP has no password and is
/// only as safe as its network (CM0). False when the row cannot be read.
pub fn link_trusted(facade: &EntityFacade, bridge_id: &str) -> bool {
    let row = facade
        .find(RADIO)
        .and_then(|find| find.eq("chatBridgeId", Value::string(bridge_id)).disable_authz().one());
    let Ok(Some(row)) = row else { return false };
    match RadioRow::of(&row).reach {
        Some(Reach::Serial(_)) => true,
        Some(Reach::Tcp(host, _)) => {
            let literal = host
                .trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<IpAddr>();
            literal.is_ok_and(|ip| ip.is_loopback()) || text(&row, "trustNetwork").as_deref() == Some("Y")
        }
        None => false,
    }
}

impl Drop for Radio {
    fn drop(&mut self) {
        self.close();
    }
}

/// The radio's events, read as they come: acknowledgements to the book, the rest to the inbox.
fn pump(radio: &Weak<Radio>) {
    loop {
        let Some(radio) = radio.upgrade() else { return };
        if radio.stop.load(Ordering::SeqCst) {
            return;
        }
        if let Some(event) = radio.core.next_event(Duration::from_millis(200)) {
            radio.on_event(event);
        }
    }
}

// ---- the session ----

/// What the radio heard lately, for the Mesh section.
#[derive(Default)]
struct Heard {
    messages: VecDeque<Json>,
    contacts: Vec<Json>,
    read: Option<Instant>,
    /// The contacts were not read at the last look, which the row says.
    unread: bool,
}

/// The work one radio brings on this node. See the module notes.
pub struct Session {
    pub radio: Arc<Radio>,
    pub row: RadioRow,
    pub bridge: BridgeInfo,
    heard: Heard,
    refreshed: Option<Instant>,
    tested: Option<Instant>,
    digests: Option<Instant>,
    /// The meter took what the row says was spent, at this session's first refresh.
    seeded: bool,
    /// The channel mappings last set on the radio.
    channels: Option<Vec<String>>,
    /// The channels the radio did not take whole: which were wanted, when they are tried again and the wait after that.
    channels_again: Option<(Vec<String>, Instant, Duration)>,
    /// The slots kept from before this session for channels no room has now were cleared.
    ended_cleared: bool,
    /// The channels the bridge's row says the radio has no slot for; none before this session's first look.
    no_slot: Option<Vec<String>>,
    connected: bool,
    /// The direct messages worked so far.
    pub directs: u64,
    /// The custody work's state (CM8, [`super::custody`]).
    pub(crate) care: super::custody::Care,
    /// Since when the link has been up, this time (CM8): two minutes up clears the row's `downSinceDate`.
    pub(crate) up_since: Option<Instant>,
    /// The server's addresses as last read, for its app radios (CM15, [`super::whereabouts`]).
    pub(crate) watch: super::whereabouts::Watch,
    /// The radio's clock was set on this connection, or held back from an unsure clock and said so (CM15,
    /// [`super::clock`]).
    pub(crate) clock_set: bool,
    pub(crate) clock_held: bool,
}

impl Session {
    /// Opens the radio of `row` for `bridge`, and makes it this node's radio of the bridge.
    ///
    /// # Errors
    ///
    /// As [`Radio::open`].
    pub fn open(inner: &Inner, row: RadioRow, bridge: BridgeInfo, options: ConnectOptions) -> Result<Session, String> {
        let meter = inner.meter(&row.chat_bridge_id);
        meter.set_budget(row.budget);
        // the session sets the radio's clock itself, only from a sure clock (CM15, [`super::clock`])
        let options = ConnectOptions {
            set_clock: false,
            ..options
        };
        let radio = Radio::open(inner.driver(), &row, Arc::clone(&meter), options)?;
        inner.add_radio(&radio);
        super::health::register(&radio);
        Ok(Session {
            radio,
            row,
            bridge,
            heard: Heard::default(),
            refreshed: None,
            tested: None,
            digests: None,
            seeded: false,
            channels: None,
            channels_again: None,
            ended_cleared: false,
            no_slot: None,
            connected: false,
            directs: 0,
            care: super::custody::Care::default(),
            up_since: None,
            watch: super::whereabouts::Watch::default(),
            clock_set: false,
            clock_held: false,
        })
    }

    /// Takes this node's radio of the bridge away and closes it.
    pub fn close(self, inner: &Inner) {
        inner.remove_radio(&self.radio);
        self.radio.close();
    }

    /// The events that came within `wait`, each worked; then [`Session::refresh`] when it is due. The events worked.
    pub fn step(&mut self, inner: &Inner, facade: &EntityFacade, wait: Duration) -> usize {
        let events = self.radio.take_events(wait);
        let count = events.len();
        for event in events {
            let worked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.handle(inner, facade, event)));
            if worked.is_err() {
                tracing::error!(
                    "Mesh radio of bridge {}: an event failed and was left",
                    self.row.chat_bridge_id
                );
            }
        }
        if self.refreshed.is_none_or(|at| at.elapsed() >= REFRESH) {
            self.refresh(facade);
        }
        if self.tested.is_none_or(|at| at.elapsed() >= TEST_EVERY) {
            self.tested = Some(Instant::now());
            self.send_test(facade);
            // what an administrator asked of the radio's key (CM8)
            super::custody::step(self, facade);
        }
        if self.digests.is_none_or(|at| at.elapsed() >= DIGEST_EVERY) {
            self.digests = Some(Instant::now());
            super::policy::send_digests(self, facade);
        }
        count
    }

    fn handle(&mut self, inner: &Inner, facade: &EntityFacade, event: MeshEvent) {
        match event {
            MeshEvent::Connected { identity } => self.connected(facade, &identity),
            MeshEvent::Disconnected { reason } => {
                self.connected = false;
                self.up_since = None;
                self.clock_set = false;
                self.clock_held = false;
                let now = now_millis();
                // when it first went down, kept through a link that comes back and drops again (CM8)
                super::health::note_down(facade, &self.row.mesh_radio_id, now);
                let mut fields = vec![
                    ("statusId".to_string(), Value::string("MrsNotConnected")),
                    ("lastStatusDate".to_string(), stamp(now)),
                    ("lastError".to_string(), Value::string(&reason)),
                    ("lastErrorDate".to_string(), stamp(now)),
                ];
                // a helper's radio: whether its helper was found (CM11b)
                fields.extend(self.report_fields());
                update_radio(facade, &self.row.mesh_radio_id, fields);
                note_status(
                    facade,
                    &self.row.chat_bridge_id,
                    false,
                    Some(&format!("notConnected: {reason}")),
                );
            }
            MeshEvent::Direct {
                from,
                sender_key,
                sent_at,
                mark,
                text,
                ..
            } => {
                self.directs += 1;
                let from_name = inbound::direct(inner, self, &from, sender_key.as_ref(), (sent_at, mark), &text);
                self.hear("direct", &from_name, &format!("a direct message, {} bytes", text.len()));
            }
            MeshEvent::Channel {
                channel,
                from,
                sent_at,
                mark,
                text,
                ..
            } => {
                inbound::channel(inner, self, facade, &channel, from.as_ref(), (sent_at, mark), &text);
                self.hear("channel", &format!("channel {channel}"), &text);
            }
            MeshEvent::RoomPost { room, author, .. } => {
                // a room server's relay is never a direct message from its author (plans/archive/Chat-Mesh.md §4.3)
                self.hear(
                    "room post",
                    &format!("room server {} for {author}", fingerprint(&room)),
                    "not taken",
                );
            }
            // a stored node's advert: a registered address's position for its user's shares (CM8)
            MeshEvent::Advert { key, not_stored: None } => super::positions::advert(self, facade, &key),
            MeshEvent::Advert {
                key,
                not_stored: Some(contact),
            } => {
                self.hear(
                    "advert",
                    &format!("{} {}", contact.name, fingerprint(&key)),
                    "not stored",
                );
            }
            MeshEvent::ContactsFull => {
                tracing::warn!(
                    "Mesh radio of bridge {}: its contact table is full; favourites stay",
                    self.row.chat_bridge_id
                );
            }
            _ => {}
        }
    }

    /// A message heard, kept for the Mesh section (a direct message's text is not kept: only that one came).
    fn hear(&mut self, kind: &str, from: &str, text: &str) {
        let text: String = text.chars().take(80).collect();
        self.heard
            .messages
            .push_front(json!({"at": now_millis(), "kind": kind, "from": from, "text": text}));
        self.heard.messages.truncate(HEARD_MESSAGES);
    }

    /// A connect: the radio's row and the bridge's status, the channels and the registered addresses.
    fn connected(&mut self, facade: &EntityFacade, identity: &moqui_mesh::Identity) {
        self.connected = true;
        self.up_since = Some(Instant::now());
        let now = now_millis();
        // back after one long outage: not a link that keeps dropping (CM8)
        super::health::note_up(facade, &self.row.mesh_radio_id, now);
        let mut fields = vec![
            ("statusId".to_string(), Value::string("MrsConnected")),
            ("lastStatusDate".to_string(), stamp(now)),
            ("lastFrameDate".to_string(), stamp(now)),
            ("lastError".to_string(), Value::Null),
            ("publicKey".to_string(), Value::string(identity.key.to_hex())),
            ("radioName".to_string(), Value::string(&identity.name)),
        ];
        // its network's direct text limit (an app's composer), and a helper's radio's helper and preset (CM11b)
        fields.extend(self.report_fields());
        if let Some(info) = self.radio.core.preset() {
            fields.extend([
                ("frequencyKhz".to_string(), Value::I64(i64::from(info.frequency_khz))),
                ("bandwidthHz".to_string(), Value::I64(i64::from(info.bandwidth_hz))),
                (
                    "spreadingFactor".to_string(),
                    Value::I64(i64::from(info.spreading_factor)),
                ),
                ("codingRate".to_string(), Value::I64(i64::from(info.coding_rate))),
                ("txPowerDbm".to_string(), Value::I64(i64::from(info.tx_power_dbm))),
                // the region's limit for this channel, with the preset it comes from (CM4)
                (
                    "airtimeLegalPct".to_string(),
                    super::budget::legal_limit_pct(
                        Some(i64::from(info.frequency_khz)),
                        Some(i64::from(info.bandwidth_hz)),
                    )
                    .map_or(Value::Null, Value::F64),
                ),
            ]);
        }
        update_radio(facade, &self.row.mesh_radio_id, fields);
        // the budget for the channel the radio is on now
        if let Ok(Some(row)) = RadioRow::of_bridge(facade, &self.row.chat_bridge_id) {
            self.row.budget = row.budget;
            self.radio.meter.set_budget(row.budget);
        }
        note_status(facade, &self.row.chat_bridge_id, true, None);
        self.channels = None;
        self.channels_again = None;
        self.sync_channels(facade);
        self.keep_addresses();
        self.heard.read = None;
        super::clock::step(self, facade);
    }

    /// Every registered address as a favourite contact of the radio: a direct message from a key not in its contacts
    /// cannot be read (CM0). One that fails is logged and the rest go on.
    pub fn keep_addresses(&self) {
        // the addresses of this radio's network only
        let parameters = crate::groupme::parameters(&json!({"chatBridgeId": self.row.chat_bridge_id}));
        let out = match crate::call("org.moqui.chat.MeshServices.find#Addresses", parameters) {
            Ok(out) => out,
            Err(error) => {
                tracing::warn!(
                    "Mesh radio of bridge {}: the addresses were not read: {error}",
                    self.row.chat_bridge_id
                );
                return;
            }
        };
        let list = moqui_lib::json::to_json(out.get("addressList").unwrap_or(&Value::Null));
        for address in list.as_array().into_iter().flatten() {
            let Some(key) = address
                .get("externalKey")
                .and_then(Json::as_str)
                .and_then(NodeKey::from_hex)
            else {
                continue;
            };
            let name = address.get("addressName").and_then(Json::as_str).unwrap_or_default();
            if let Err(error) = self.radio.core.keep_contact(&key, name) {
                tracing::warn!(
                    "Mesh radio of bridge {}: address {} was not kept as a contact: {error}",
                    self.row.chat_bridge_id,
                    fingerprint(&key)
                );
            }
        }
    }

    /// The channels the bridge's rooms are mapped to (`ch:<name>`), set on the radio by its driver when they changed
    /// (MeshCore: `ch:Public` on slot 0, the others from 1, each keeping its slot while it is mapped, a `#name` channel's
    /// secret from its name, another's from the bridge's configuration, a slot left over cleared). What the radio did not
    /// take is tried again after a wait ([`CHANNELS_AGAIN`]), longer each time.
    pub fn sync_channels(&mut self, facade: &EntityFacade) {
        let mapped = |ended_since: Option<i64>| {
            facade.find(MAPPING).and_then(|find| {
                let find = find
                    .eq("chatBridgeId", Value::string(&self.row.chat_bridge_id))
                    .condition(Condition::like("externalRoomId", Value::string("ch:%")));
                let find = find.condition(match ended_since {
                    Some(since) => Condition::greater("thruDate", stamp(since)),
                    None => Condition::is_null("thruDate"),
                });
                find.disable_authz().list()
            })
        };
        let rows = match mapped(None) {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(
                    "Mesh radio of bridge {}: its channels were not read: {error}",
                    self.row.chat_bridge_id
                );
                return;
            }
        };
        let mut wanted: Vec<String> = rows
            .values()
            .iter()
            .filter_map(|row| text(row, "externalRoomId"))
            .collect();
        wanted.sort();
        wanted.dedup();
        if self.channels.as_ref() == Some(&wanted) || !self.radio.is_connected() {
            return;
        }
        let wait = match &self.channels_again {
            Some((of, at, _)) if *of == wanted && Instant::now() < *at => return,
            Some((of, _, wait)) if *of == wanted => (*wait * 2).min(CHANNELS_AGAIN_MAX),
            _ => CHANNELS_AGAIN,
        };
        // the channels ended since the radio's last session, while none ran: what the radio kept for one is cleared
        let last_session = self.row.last_frame.filter(|_| !self.ended_cleared);
        let ended: Vec<String> = match last_session.map(|at| at - ENDED_BEFORE) {
            None => Vec::new(),
            since => match mapped(since) {
                Ok(rows) => {
                    let mut ended: Vec<String> = rows
                        .values()
                        .iter()
                        .filter_map(|row| text(row, "externalRoomId"))
                        .filter(|room| !wanted.contains(room))
                        .collect();
                    ended.sort();
                    ended.dedup();
                    ended
                }
                Err(error) => {
                    tracing::warn!(
                        "Mesh radio of bridge {}: its ended channels were not read: {error}",
                        self.row.chat_bridge_id
                    );
                    Vec::new()
                }
            },
        };
        // nothing goes on a channel meanwhile
        let setting = write(&self.radio.setting);
        let before: HashMap<String, ChannelRef> = lock(&self.radio.slots).clone();
        let synced = self.radio.core.sync_channels(&self.bridge, &wanted, &before, &ended);
        // one with no slot may have an ended one's at the next look
        let is_waiting = synced.slots.len() < wanted.len() && before.keys().any(|room| !wanted.contains(room));
        *lock(&self.radio.slots) = synced.slots;
        drop(setting);
        if !is_waiting {
            self.note_no_slot(facade, synced.no_slot);
        }
        self.ended_cleared |= synced.whole;
        let is_done = synced.whole && !is_waiting;
        self.channels_again = (!synced.whole && !is_waiting).then(|| (wanted.clone(), Instant::now() + wait, wait));
        self.channels = is_done.then_some(wanted);
    }

    /// Has the bridge's row say which `channels` the radio has no slot for, and what to do; nothing of it once they fit.
    fn note_no_slot(&mut self, facade: &EntityFacade, channels: Vec<String>) {
        if self.no_slot.as_ref() == Some(&channels) {
            return;
        }
        let bridge_id = &self.row.chat_bridge_id;
        if channels.is_empty() {
            let cleared = facade.find("moqui.chat.ChatBridge").and_then(|find| {
                find.eq("chatBridgeId", Value::string(bridge_id))
                    .condition(Condition::like("lastError", Value::string(format!("{NO_SLOT}%"))))
                    .disable_authz()
                    .update_all([("lastError".to_string(), Value::Null)])
            });
            if let Err(error) = cleared {
                tracing::warn!("Mesh radio of bridge {bridge_id}: that its channels fit was not written: {error}");
                return;
            }
        } else {
            let text = format!(
                "{NO_SLOT} for channel {}: remove a channel nobody uses from the radio with its own app, or end the \
                 mapping of another channel of this bridge",
                channels.join(", ")
            );
            note_status(facade, bridge_id, true, Some(&text));
        }
        self.no_slot = Some(channels);
    }

    /// The battery and last frame, the channels when their mappings changed, and every ten minutes what the radio
    /// hears, written to its row.
    pub fn refresh(&mut self, facade: &EntityFacade) {
        self.refreshed = Some(Instant::now());
        if let Ok(Some(slot)) = crate::groupme::push::slot_of(facade, &self.row.chat_bridge_id) {
            self.bridge = slot.info;
        }
        if let Ok(Some(row)) = RadioRow::of_bridge(facade, &self.row.chat_bridge_id) {
            self.row.strangers = row.strangers;
            self.row.budget = row.budget;
            self.radio.meter.set_budget(row.budget);
            // once a session: what the row says was spent, where it is more than the meter counts (a restart, or the
            // radio held by another node before)
            if !self.seeded {
                self.seeded = true;
                if let Some((written, used)) = row.airtime_used {
                    self.radio.meter.seed(self.radio.meter.now(), written, used);
                }
            }
        }
        // a kept key under an earlier keyring version sealed again, the advert's position as the setup says (CM8)
        super::custody::refresh(self, facade);
        // the clock once it may be set, and the server's addresses to its app radios when they changed (CM15)
        super::clock::step(self, facade);
        super::whereabouts::step(self, facade);
        if !self.radio.is_connected() {
            update_radio(facade, &self.row.mesh_radio_id, self.report_fields());
            self.write_airtime(facade);
            return;
        }
        self.read_radio_count();
        self.sync_channels(facade);
        let status = self.radio.core.link_status();
        let mut fields = self.report_fields();
        if let Some(last) = status.last_frame {
            let millis = now_millis() - i64::try_from(last.elapsed().as_millis()).unwrap_or(0);
            fields.push(("lastFrameDate".to_string(), stamp(millis)));
        }
        if let Some(battery) = status.battery_mv {
            fields.push(("batteryMv".to_string(), Value::I64(i64::from(battery))));
        }
        if self.heard.read.is_none_or(|at| at.elapsed() >= HEARD_EVERY) {
            self.heard.read = Some(Instant::now());
            match self.radio.core.contacts() {
                Ok(mut contacts) => {
                    if std::mem::take(&mut self.heard.unread) {
                        fields.push(("lastError".to_string(), Value::Null));
                    }
                    super::health::note_heard(
                        &self.radio,
                        contacts.iter().map(|contact| contact.last_heard),
                        now_millis() / 1000,
                    );
                    contacts.sort_by_key(|contact| std::cmp::Reverse(contact.last_heard));
                    // a radio linked to a user: its position is its person's to share, never kept here (CM8)
                    let linked = super::positions::linked_keys(facade, self.radio.driver.network_enum());
                    self.heard.contacts = contacts
                        .iter()
                        .take(HEARD_CONTACTS)
                        .map(|contact| {
                            // its advertised position, for the Mesh radios map layer (CM8), to 5 decimals (about a metre)
                            let at = |degrees: f64| (degrees * 1e5).round() / 1e5;
                            let position = contact.position.filter(|_| !linked.contains(&contact.key.to_hex()));
                            json!({"name": contact.name, "key": contact.key.to_hex(), "fingerprint": fingerprint(&contact.key),
                                "kind": kind_name(contact.kind), "hops": contact.hops,
                                "lastHeard": contact.last_heard.map(|secs| i64::from(secs) * 1000),
                                "lat": position.map(|(lat, _)| at(lat)), "lon": position.map(|(_, lon)| at(lon))})
                        })
                        .collect();
                }
                Err(error) => {
                    tracing::warn!(
                        "Mesh radio of bridge {}: its contacts were not read: {error}",
                        self.row.chat_bridge_id
                    );
                    // who sends to it is not known until they are: its row says why
                    fields.push((
                        "lastError".to_string(),
                        Value::string(format!("Its contacts were not read: {error}")),
                    ));
                    fields.push(("lastErrorDate".to_string(), stamp(now_millis())));
                    self.heard.unread = true;
                }
            }
        }
        let heard = json!({"contacts": self.heard.contacts, "messages": self.heard.messages});
        fields.push(("heardJson".to_string(), Value::string(heard.to_string())));
        fields.push(("heardDate".to_string(), stamp(now_millis())));
        update_radio(facade, &self.row.mesh_radio_id, fields);
        self.write_airtime(facade);
    }

    /// What the radio's driver says of it beyond the trait (CM11b), as its row's fields, with its network's direct text
    /// limit, which an app's composer shows.
    fn report_fields(&self) -> Vec<(String, Value)> {
        let mut fields = vec![(
            "directTextMax".to_string(),
            Value::I64(i64::try_from(self.radio.traits().direct_text_max).unwrap_or(i64::MAX)),
        )];
        let Some(report) = self.radio.core.report() else {
            return fields;
        };
        let text = |name: &str, value: Option<String>| value.map(|value| (name.to_string(), Value::string(value)));
        let share = |name: &str, value: Option<f64>| {
            value
                .filter(|pct| pct.is_finite())
                .map(|pct| (name.to_string(), Value::F64((pct * 100.0).round() / 100.0)))
        };
        fields.extend(
            [
                report
                    .helper_found
                    .map(|found| ("helperFound".to_string(), Value::string(if found { "Y" } else { "N" }))),
                text("helperVersion", report.helper),
                text("regionName", report.region),
                text("presetName", report.preset),
                text("firmwareVersion", report.firmware),
                share("channelUtilPct", report.channel_util_pct),
                share("airUtilTxPct", report.air_util_tx_pct),
            ]
            .into_iter()
            .flatten(),
        );
        fields
    }

    /// The radio's own count of its transmit airtime, for its meter, where it gives one (MeshCore: protocol v8 and
    /// later), or its share of the last hour (a helper's radio, CM11b).
    fn read_radio_count(&self) {
        if self.radio.traits().airtime == AirtimeSource::RadioHourShare {
            match self.radio.core.radio_air_share() {
                Some((share, figure_at)) => self.radio.meter.radio_share(self.radio.meter.now(), share, figure_at),
                None => self.radio.meter.no_radio_count(),
            }
            return;
        }
        match self.radio.core.radio_airtime_secs() {
            Some(tx_air_secs) => self.radio.meter.radio_count(self.radio.meter.now(), tx_air_secs),
            None => self.radio.meter.no_radio_count(),
        }
    }

    /// What the radio spent of its budget, its queue and the drops since, written to its row for the Mesh section and
    /// for the next process to start its window with.
    pub fn write_airtime(&self, facade: &EntityFacade) {
        let meter = &self.radio.meter;
        let at = meter.now();
        let mut fields = vec![
            ("airtimeUsedMs".to_string(), Value::I64(meter.used(at))),
            ("airtimeAllowedMs".to_string(), Value::I64(meter.budget().airtime_ms())),
            (
                "airtimeLegalPct".to_string(),
                meter.budget().legal_pct.map_or(Value::Null, Value::F64),
            ),
            ("airtimeDate".to_string(), stamp(at)),
            (
                "airtimeMeasured".to_string(),
                Value::string(if meter.radio_counts() { "Y" } else { "N" }),
            ),
        ];
        let depth = super::policy::queue_depth(facade, &self.row.chat_bridge_id);
        if let Some(depth) = depth {
            fields.push(("queueDepth".to_string(), Value::I64(depth)));
        }
        // its health beside it: the sends not acknowledged, the oldest delivery waiting (CM8)
        fields.extend(super::health::fields(self, facade, depth));
        if let Some(limited) = meter.limited_at() {
            fields.push(("limitedDate".to_string(), stamp(limited)));
        }
        let dropped = meter.take_dropped();
        if dropped > 0 {
            let before = facade
                .find(STATE)
                .and_then(|find| {
                    find.eq("meshRadioId", Value::string(&self.row.mesh_radio_id))
                        .disable_authz()
                        .one()
                })
                .ok()
                .flatten()
                .and_then(|row| whole(&row, "droppedCount"))
                .unwrap_or(0);
            let dropped = i64::try_from(dropped).unwrap_or(i64::MAX);
            fields.push(("droppedCount".to_string(), Value::I64(before.saturating_add(dropped))));
        }
        update_radio(facade, &self.row.mesh_radio_id, fields);
    }

    /// A test send the administrator asked for (`testRequestJson`): to a key, or on the network's public channel; the
    /// outcome in `testResultText`.
    fn send_test(&mut self, facade: &EntityFacade) {
        let row = facade.find(STATE).and_then(|find| {
            find.eq("meshRadioId", Value::string(&self.row.mesh_radio_id))
                .select_field("testRequestJson")
                .disable_authz()
                .one()
        });
        let Some(request) = row
            .ok()
            .flatten()
            .and_then(|row| text(&row, "testRequestJson"))
            .and_then(|json| serde_json::from_str::<Json>(&json).ok())
        else {
            return;
        };
        let words = request.get("text").and_then(Json::as_str).unwrap_or("Test").to_string();
        let to = request.get("to").and_then(Json::as_str).and_then(NodeKey::from_hex);
        let result = if !self.radio.is_connected() {
            "Not sent: the radio is not connected".to_string()
        } else if self.radio.meter.budget().blocked() {
            "Not sent: the radio's channel touches a band where it may not send".to_string()
        } else {
            match &to {
                Some(key) => match self.radio.send_direct(
                    key,
                    super::fit::cut(&words, self.radio.traits().direct_text_max),
                    0,
                    REPLY_FLIGHT_WAIT,
                ) {
                    Ok(sent) => match self
                        .radio
                        .wait_ack(&sent, Instant::now() + TEST_ACK_WAIT + Duration::from_secs(1))
                    {
                        Acked::Yes => format!("Sent to {}: acknowledged", fingerprint(key)),
                        Acked::OutOfTime => format!(
                            "Sent to {}: no acknowledgement yet (it can take minutes on this network)",
                            fingerprint(key)
                        ),
                        Acked::Failed(reason) => format!("Sent to {}: not delivered ({reason})", fingerprint(key)),
                        Acked::No => format!("Sent to {}: no acknowledgement", fingerprint(key)),
                    },
                    Err(error) => format!("Not sent to {}: {error}", fingerprint(key)),
                },
                None => match self.radio.core.public_channel() {
                    Some(public) => {
                        let sent_at = u32::try_from(now_millis() / 1000).unwrap_or(u32::MAX);
                        match self.radio.send_channel(&public, super::fit::cut(&words, 100), sent_at) {
                            Ok(()) => "Sent on the public channel".to_string(),
                            Err(error) => format!("Not sent on the public channel: {error}"),
                        }
                    }
                    None => "Not sent: this network has no public channel".to_string(),
                },
            }
        };
        update_radio(
            facade,
            &self.row.mesh_radio_id,
            vec![
                ("testRequestJson".to_string(), Value::Null),
                ("testResultText".to_string(), Value::string(result)),
            ],
        );
    }
}

/// A key's first 8 bytes in groups of 4 hex digits, as the screens show it.
pub fn fingerprint(key: &NodeKey) -> String {
    let hex = key.to_hex();
    hex.as_bytes()
        .chunks(4)
        .take(4)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

fn kind_name(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Person => "person",
        NodeKind::Repeater => "repeater",
        NodeKind::Room => "room server",
        NodeKind::Sensor => "sensor",
        NodeKind::Unknown => "unknown",
    }
}
