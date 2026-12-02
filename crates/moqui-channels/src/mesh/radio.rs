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
//! - **[`Radio`]**: the [`MeshCore`] connection (moqui-mesh's threads, reconnect with backoff, keepalive, waiting
//!   messages fetched as they come) and a pump thread of its own that reads its events: an acknowledgement goes to the
//!   [`AckBook`] at once, so a delivery waiting for one on the delivery worker's thread is not held up by the database
//!   work; everything else waits in its inbox for the session. At most [`IN_FLIGHT`] direct sends wait for their
//!   acknowledgement at once, the size of the radio's own table (CM0).
//! - **[`Session::step`]** takes the inbox's events in a context of the caller's (the radio's worker thread, or a test):
//!   a connect writes the radio's key, name and preset to its `MeshRadio` row and the bridge's status, sets the
//!   channels the bridge's rooms are mapped to on their slots, and adds every registered address as a favourite
//!   contact; a direct message and a channel message go to [`super::inbound`]; a lost link marks both not connected.
//!   [`Session::refresh`] (each minute) writes the battery and the last frame, sets the channels again when the
//!   mappings changed, sends a test the administrator asked for, and every ten minutes what the radio hears.
//! - **Airtime** (CM4, [`super::budget`]): every send is counted on the radio's [`Meter`], estimated from its preset
//!   ([`Radio::preset`]) and the packet's bytes; [`Session::refresh`] reads the radio's own count, takes the budget
//!   from the row and writes what was spent, the queue and the drops; [`Session::step`] sends the digests due
//!   ([`super::policy::send_digests`]).

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_core::service::chat_bridge::{note_status, BridgeInfo};
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;
use moqui_mesh::airtime::{channel_text_bytes, direct_text_bytes, LoraPreset};
use moqui_mesh::link::{Connector, Link, SerialConnector, TcpConnector};
use moqui_mesh::meshcore::{
    hashtag_secret, Command, ConnectOptions, Connection, Event, MeshCore, Reply, Stats, StatsKind,
};
use moqui_mesh::{DirectSend, MeshError, MeshEvent, MeshNetwork, NodeKey, NodeKind};
use serde_json::{json, Value as Json};

use super::budget::{Answer, Budget, Hold, Meter, BUSY_LINE};
use super::{inbound, now_millis, Inner};

const RADIO: &str = "moqui.chat.MeshRadio";
const MAPPING: &str = "moqui.chat.ChatRoomBridge";
/// The direct sends that wait for an acknowledgement at once: the radio's table of expected acknowledgements (CM0).
pub const IN_FLIGHT: usize = 8;
/// How long an answer to a radio waits for room in that table (a delivery does not wait: it answers Wait).
pub const REPLY_FLIGHT_WAIT: Duration = Duration::from_secs(5);
/// The refusal of a send when the table is full.
const BUSY: &str = "direct messages are waiting for their acknowledgement";
/// The shortest and longest wait for an acknowledgement, whatever the radio suggests.
pub const ACK_WAIT_MIN: Duration = Duration::from_secs(2);
const ACK_WAIT_MAX: Duration = Duration::from_secs(15);
/// Acknowledgements kept for a sender that has not asked yet.
const ACK_KEEP: Duration = Duration::from_secs(120);
/// Events kept for the session; past it the oldest go.
const INBOX_MAX: usize = 1024;
/// How often the battery, the last frame and the channels are written and checked.
pub const REFRESH: Duration = Duration::from_secs(60);
/// How often the contacts the radio hears are read (a whole contact list is slow over serial).
const HEARD_EVERY: Duration = Duration::from_secs(600);
/// How often a test send an administrator asked for is looked for.
const TEST_EVERY: Duration = Duration::from_secs(5);
/// The latest messages heard, kept for the Mesh section.
const HEARD_MESSAGES: usize = 20;
const HEARD_CONTACTS: usize = 30;
/// How often the digests due are looked for.
const DIGEST_EVERY: Duration = Duration::from_secs(10);
/// The hops a direct send's route is taken to have, for its estimated airtime (each is a byte of the packet's path).
const DIRECT_HOPS: usize = 2;
/// The preset a radio's airtime is estimated with before it said its own: MeshCore's former EU default, SF11 at
/// 250 kHz and 4/5, slower than most.
const PRESET_UNKNOWN: (u8, u32, u8) = (11, 250_000, 5);

// ---- the radio's row ----

/// How a radio is reached, from its `MeshRadio` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    Serial(String),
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
}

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
                    .unwrap_or(moqui_mesh::meshcore::consts::DEFAULT_TCP_PORT);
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
        }
    }

    /// The radio of bridge `bridge_id`, read now.
    ///
    /// # Errors
    ///
    /// When the row cannot be read.
    pub fn of_bridge(facade: &EntityFacade, bridge_id: &str) -> Result<Option<RadioRow>, moqui_lib::error::Error> {
        Ok(facade
            .find(RADIO)?
            .eq("chatBridgeId", Value::string(bridge_id))
            .disable_authz()
            .one()?
            .map(|row| RadioRow::of(&row)))
    }
}

/// Write `fields` to radio `radio_id`'s row; a failure is logged.
pub fn update_radio(facade: &EntityFacade, radio_id: &str, fields: Vec<(String, Value)>) {
    let result = facade.find(RADIO).and_then(|find| {
        find.eq("meshRadioId", Value::string(radio_id))
            .disable_authz()
            .update_all(fields)
    });
    if let Err(error) = result {
        tracing::warn!("Mesh radio {radio_id}: its row was not written: {error}");
    }
}

fn stamp(millis: i64) -> Value {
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
/// authentication, so anyone on its network can use it (plans/Chat-Mesh.md §4.2).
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
}

impl AckBook {
    fn prune(&mut self, now: Instant) {
        self.pending.retain(|_, until| *until > now);
        self.arrived.retain(|_, at| now.duration_since(*at) < ACK_KEEP);
    }
}

// ---- the radio ----

/// One radio's connection on this node. See the module notes.
pub struct Radio {
    pub bridge_id: String,
    pub radio_id: String,
    pub core: Arc<MeshCore>,
    /// What the radio spent of its airtime budget (kept by the adapter across reconnects).
    pub meter: Arc<Meter>,
    book: Mutex<AckBook>,
    acked: Condvar,
    inbox: Mutex<VecDeque<MeshEvent>>,
    arrived: Condvar,
    /// The channels set on the radio: a mapping's external room id to its slot.
    slots: Mutex<HashMap<String, u8>>,
    stop: AtomicBool,
    pump: Mutex<Option<JoinHandle<()>>>,
    /// Its queue as the last refresh found it, for the gauges (CM8, [`super::health`]).
    pub(crate) queue_seen: super::health::QueueSeen,
}

impl Radio {
    /// Connects to the radio `row` names and starts its pump. The connection opens in the background and again after
    /// each loss.
    ///
    /// # Errors
    ///
    /// No way to reach it in the row, or a TCP host that is not local; the pump's thread not made.
    pub fn open(row: &RadioRow, meter: Arc<Meter>, options: ConnectOptions) -> Result<Arc<Radio>, String> {
        let connection = match &row.reach {
            Some(Reach::Serial(path)) => Connection::start(
                SerialConnector::new(path.clone(), moqui_mesh::meshcore::consts::DEFAULT_BAUD),
                options,
            ),
            Some(Reach::Tcp(host, port)) => {
                let allow_public = public_hosts_allowed();
                check_host(host, *port, allow_public)?;
                Connection::start(
                    LocalTcp {
                        host: host.clone(),
                        port: *port,
                        allow_public,
                    },
                    options,
                )
            }
            None => return Err("noConnection: The radio has no serial path or TCP host".to_string()),
        };
        let radio = Arc::new(Radio {
            bridge_id: row.chat_bridge_id.clone(),
            radio_id: row.mesh_radio_id.clone(),
            core: Arc::new(MeshCore::new(connection)),
            meter,
            book: Mutex::new(AckBook::default()),
            acked: Condvar::new(),
            inbox: Mutex::new(VecDeque::new()),
            arrived: Condvar::new(),
            slots: Mutex::new(HashMap::new()),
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

    /// The direct sends waiting for their acknowledgement now (at most [`IN_FLIGHT`]).
    pub fn unacknowledged(&self) -> usize {
        let mut book = lock(&self.book);
        book.prune(Instant::now());
        book.pending.len()
    }

    /// The slot of a channel mapping's external room id, once set on the radio.
    pub fn slot_of(&self, external_room_id: &str) -> Option<u8> {
        lock(&self.slots).get(external_room_id).copied()
    }

    /// The external room id of a channel slot.
    pub fn channel_of(&self, slot: u8) -> Option<String> {
        lock(&self.slots)
            .iter()
            .find(|(_, at)| **at == slot)
            .map(|(room, _)| room.clone())
    }

    /// The radio's region preset as it said it, for its airtime; [`PRESET_UNKNOWN`] until it has.
    pub fn preset(&self) -> LoraPreset {
        match self.core.self_info() {
            Some(info) if info.bandwidth_hz > 0 && info.spreading_factor > 0 => {
                LoraPreset::meshcore(info.spreading_factor, info.bandwidth_hz, info.coding_rate)
            }
            _ => LoraPreset::meshcore(PRESET_UNKNOWN.0, PRESET_UNKNOWN.1, PRESET_UNKNOWN.2),
        }
    }

    /// A direct message's estimated time on air.
    pub fn direct_airtime(&self, text: &str) -> Duration {
        self.preset().time_on_air(direct_text_bytes(text.len(), DIRECT_HOPS))
    }

    /// A channel message's estimated time on air: the radio sends its own name, `: ` and the text.
    pub fn channel_airtime(&self, text: &str) -> Duration {
        let name = self.core.identity().map_or(0, |identity| identity.name.len());
        self.preset().time_on_air(channel_text_bytes(name + 2 + text.len()))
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

    /// A channel message on `slot`, its airtime counted.
    ///
    /// # Errors
    ///
    /// The radio's refusal.
    pub fn send_channel(&self, slot: u8, text: &str, sent_at: u32) -> Result<(), MeshError> {
        self.core.send_channel(slot, text, sent_at)?;
        self.meter.spend(self.meter.now(), self.channel_airtime(text));
        Ok(())
    }

    fn on_event(&self, event: MeshEvent) {
        if let MeshEvent::Acknowledged { ack, .. } = event {
            let mut book = lock(&self.book);
            book.pending.remove(&ack);
            book.arrived.insert(ack, Instant::now());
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

    /// A direct message, once the radio's table of expected acknowledgements has room ([`IN_FLIGHT`]), waiting up to
    /// `flight_wait` for it. `attempt` (0 to 3) marks a resend.
    ///
    /// # Errors
    ///
    /// The radio's refusal, or no room in its table within `flight_wait` ([`busy`]).
    pub fn send_direct(
        &self,
        to: &NodeKey,
        text: &str,
        attempt: u8,
        flight_wait: Duration,
    ) -> Result<DirectSend, MeshError> {
        let deadline = Instant::now() + flight_wait;
        let mut book = lock(&self.book);
        loop {
            let now = Instant::now();
            book.prune(now);
            if book.pending.len() < IN_FLIGHT {
                break;
            }
            if now >= deadline || self.stop.load(Ordering::SeqCst) {
                return Err(MeshError::Refused(format!("{IN_FLIGHT} {BUSY}")));
            }
            let wait = deadline.saturating_duration_since(now).min(Duration::from_millis(250));
            book = self
                .acked
                .wait_timeout(book, wait)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        let sent_at = u32::try_from(now_millis() / 1000).unwrap_or(u32::MAX);
        let sent = self.core.send_direct(to, text, sent_at, attempt)?;
        self.meter.spend(self.meter.now(), self.direct_airtime(text));
        let wait = sent.timeout.clamp(ACK_WAIT_MIN, ACK_WAIT_MAX);
        book.pending.insert(sent.ack, Instant::now() + wait);
        Ok(sent)
    }

    /// Whether `sent` was acknowledged within its suggested timeout ([`Acked::Yes`], [`Acked::No`]), or the caller's
    /// time ran out first, at `by`, while the radio still waits for it ([`Acked::OutOfTime`]: ask [`Radio::arrived`]
    /// later).
    pub fn wait_ack(&self, sent: &DirectSend, by: Instant) -> Acked {
        let radio_deadline = Instant::now() + sent.timeout.clamp(ACK_WAIT_MIN, ACK_WAIT_MAX);
        let deadline = radio_deadline.min(by);
        let mut book = lock(&self.book);
        loop {
            if book.arrived.remove(&sent.ack).is_some() {
                book.pending.remove(&sent.ack);
                return Acked::Yes;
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

/// An earlier send's acknowledgement, asked for again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckState {
    Arrived,
    /// The radio still waits for it, this long.
    Pending(Duration),
    /// Not come, and no longer awaited: the part goes again.
    Gone,
}

/// What came of a direct send's wait for its acknowledgement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Acked {
    Yes,
    /// Not within the radio's suggested timeout.
    No,
    /// The caller's time ran out first; the radio may still be acknowledged.
    OutOfTime,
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

/// Whether a send was refused for a full table of expected acknowledgements.
pub fn busy(error: &MeshError) -> bool {
    matches!(error, MeshError::Refused(reason) if reason.ends_with(BUSY))
}

/// Whether the link to bridge `bridge_id`'s radio is trusted, so its registered addresses' lines are verified senders
/// (plans/Chat-Mesh.md §4.5): a serial radio; a TCP radio on a loopback address literal; a TCP radio elsewhere only
/// when an administrator trusts its network (`MeshRadio.trustNetwork`), since anyone there can take the radio over
/// (CM0) and post as any registered address. False when the row cannot be read.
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
    connected: bool,
    /// The direct messages worked so far.
    pub directs: u64,
    /// The custody work's state (CM8, [`super::custody`]).
    pub(crate) care: super::custody::Care,
    /// Since when the link has been up, this time (CM8): two minutes up clears the row's `downSinceDate`.
    pub(crate) up_since: Option<Instant>,
}

/// What a channel slot is set to: its name and secret.
fn channel_secret(bridge: &BridgeInfo, name: &str) -> Option<[u8; 16]> {
    if name.eq_ignore_ascii_case("public") {
        return Some(moqui_mesh::meshcore::consts::PUBLIC_CHANNEL_SECRET);
    }
    if name.starts_with('#') {
        return Some(hashtag_secret(name));
    }
    // a private channel's secret is kept with the bridge's other secrets (its encrypted configJson): channels.<name>
    let hex = bridge
        .config
        .get("channels")
        .and_then(|channels| channels.get(name))
        .and_then(Json::as_str)?;
    let bytes = moqui_mesh::meshcore::unhex(hex.trim())?;
    bytes.try_into().ok()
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
        let radio = Radio::open(&row, Arc::clone(&meter), options)?;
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
            connected: false,
            directs: 0,
            care: super::custody::Care::default(),
            up_since: None,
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
                let now = now_millis();
                // when it first went down, kept through a link that comes back and drops again (CM8)
                super::health::note_down(facade, &self.row.mesh_radio_id, now);
                update_radio(
                    facade,
                    &self.row.mesh_radio_id,
                    vec![
                        ("statusId".to_string(), Value::string("MrsNotConnected")),
                        ("lastStatusDate".to_string(), stamp(now)),
                        ("lastErrorText".to_string(), Value::string(&reason)),
                        ("lastErrorDate".to_string(), stamp(now)),
                    ],
                );
                note_status(
                    facade,
                    &self.row.chat_bridge_id,
                    false,
                    Some(&format!("notConnected: {reason}")),
                );
            }
            MeshEvent::Direct {
                from, sent_at, text, ..
            } => {
                self.directs += 1;
                let from_name = inbound::direct(inner, self, &from, sent_at, &text);
                self.hear("direct", &from_name, &format!("a direct message, {} bytes", text.len()));
            }
            MeshEvent::Channel {
                channel, sent_at, text, ..
            } => {
                inbound::channel(self, channel, sent_at, &text);
                self.hear("channel", &format!("channel {channel}"), &text);
            }
            MeshEvent::RoomPost { room, author, .. } => {
                // a room server's relay is never a direct message from its author (plans/Chat-Mesh.md §4.3)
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
            ("lastErrorText".to_string(), Value::Null),
            ("publicKey".to_string(), Value::string(identity.key.to_hex())),
            ("radioName".to_string(), Value::string(&identity.name)),
        ];
        if let Some(info) = self.radio.core.self_info() {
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
        self.sync_channels(facade);
        self.keep_addresses();
        self.heard.read = None;
    }

    /// Every registered address as a favourite contact of the radio: a direct message from a key not in its contacts
    /// cannot be read (CM0). One that fails is logged and the rest go on.
    pub fn keep_addresses(&self) {
        let out = match crate::call("org.moqui.chat.MeshServices.find#Addresses", Default::default()) {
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

    /// The channels the bridge's rooms are mapped to (`ch:<name>`), set on the radio's slots when they changed:
    /// `ch:Public` on slot 0, the others from 1, a `#name` channel's secret from its name, another's from the bridge's
    /// configuration. A slot left over is cleared.
    pub fn sync_channels(&mut self, facade: &EntityFacade) {
        let rows = match facade.find(MAPPING).and_then(|find| {
            find.eq("chatBridgeId", Value::string(&self.row.chat_bridge_id))
                .condition(Condition::is_null("thruDate"))
                .condition(Condition::like("externalRoomId", Value::string("ch:%")))
                .disable_authz()
                .list()
        }) {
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
        let max = self
            .radio
            .core
            .connection()
            .status()
            .device_info
            .and_then(|info| info.max_channels)
            .unwrap_or(8)
            .max(1);
        let before: HashMap<String, u8> = lock(&self.radio.slots).clone();
        let mut slots: HashMap<String, u8> = HashMap::new();
        let mut next = 1u8;
        for room in &wanted {
            let name = room.trim_start_matches("ch:");
            let slot = if name.eq_ignore_ascii_case("public") {
                0
            } else if next < max {
                next += 1;
                next - 1
            } else {
                tracing::warn!(
                    "Mesh radio of bridge {}: no slot left for channel {name} ({max} on this radio)",
                    self.row.chat_bridge_id
                );
                continue;
            };
            let Some(secret) = channel_secret(&self.bridge, name) else {
                tracing::error!(
                    "Mesh radio of bridge {}: channel {name} has no secret (channels.{name} in the bridge's configuration, or a #name)",
                    self.row.chat_bridge_id
                );
                continue;
            };
            match self.radio.core.set_channel(slot, name, secret) {
                Ok(()) => {
                    slots.insert(room.clone(), slot);
                }
                Err(error) => tracing::error!(
                    "Mesh radio of bridge {}: channel {name} was not set on slot {slot}: {error}",
                    self.row.chat_bridge_id
                ),
            }
        }
        for (room, slot) in before {
            if slot != 0 && !slots.values().any(|kept| *kept == slot) {
                if let Err(error) = self.radio.core.set_channel(slot, "", [0; 16]) {
                    tracing::warn!(
                        "Mesh radio of bridge {}: slot {slot} ({room}) was not cleared: {error}",
                        self.row.chat_bridge_id
                    );
                }
            }
        }
        *lock(&self.radio.slots) = slots;
        self.channels = Some(wanted);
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
        if !self.radio.is_connected() {
            self.write_airtime(facade);
            return;
        }
        self.read_radio_count();
        self.sync_channels(facade);
        let status = self.radio.core.connection().status();
        let mut fields = Vec::new();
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
                    contacts.sort_by_key(|contact| std::cmp::Reverse(contact.last_heard));
                    // a radio linked to a user: its position is its person's to share, never kept here (CM8)
                    let linked = super::positions::linked_keys(facade);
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
                Err(error) => tracing::warn!(
                    "Mesh radio of bridge {}: its contacts were not read: {error}",
                    self.row.chat_bridge_id
                ),
            }
        }
        let heard = json!({"contacts": self.heard.contacts, "messages": self.heard.messages});
        fields.push(("heardJson".to_string(), Value::string(heard.to_string())));
        fields.push(("heardDate".to_string(), stamp(now_millis())));
        update_radio(facade, &self.row.mesh_radio_id, fields);
        self.write_airtime(facade);
    }

    /// The radio's own count of its transmit airtime (protocol v8 and later), for its meter; none from older firmware.
    fn read_radio_count(&self) {
        match self.radio.core.request(Command::GetStats(StatsKind::Radio)) {
            Ok(Reply::Frame(Event::Stats(Stats::Radio { tx_air_secs, .. }))) => {
                self.radio.meter.radio_count(self.radio.meter.now(), tx_air_secs);
            }
            _ => self.radio.meter.no_radio_count(),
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
                .find(RADIO)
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

    /// A test send the administrator asked for (`testRequestJson`): to a key, or on the public channel; the outcome
    /// in `testResultText`.
    fn send_test(&mut self, facade: &EntityFacade) {
        let row = facade.find(RADIO).and_then(|find| {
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
                    super::fit::cut(&words, super::fit::DIRECT_MAX),
                    0,
                    REPLY_FLIGHT_WAIT,
                ) {
                    Ok(sent)
                        if self
                            .radio
                            .wait_ack(&sent, Instant::now() + ACK_WAIT_MAX + Duration::from_secs(1))
                            == Acked::Yes =>
                    {
                        format!("Sent to {}: acknowledged", fingerprint(key))
                    }
                    Ok(_) => format!("Sent to {}: no acknowledgement", fingerprint(key)),
                    Err(error) => format!("Not sent to {}: {error}", fingerprint(key)),
                },
                None => {
                    let sent_at = u32::try_from(now_millis() / 1000).unwrap_or(u32::MAX);
                    match self.radio.send_channel(0, super::fit::cut(&words, 100), sent_at) {
                        Ok(()) => "Sent on the public channel".to_string(),
                        Err(error) => format!("Not sent on the public channel: {error}"),
                    }
                }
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
