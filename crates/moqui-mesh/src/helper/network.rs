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

//! A radio driven by a helper process (plans/archive/Chat-Mesh.md §4.9, CM11b; docs/interfaces/Mesh-Helper.md): the
//! [`MeshNetwork`] over [`super::proto`], a [`Layer`] over moqui-helper's supervisor, which starts and watches the
//! helper as a process of its own. mr-moqui links nothing of the helper's: it starts the program the operator installed
//! (`moqui-gpl-helper meshtastic --serial ...`) and speaks JSON lines to it.
//!
//! - **The process** is moqui-helper's ([`Supervisor`], plans/archive/Media.md §2.3): started with the radio's link on its
//!   command line ([`HelperLaunch`]), its input written by a thread of its own through a bounded queue
//!   ([`WRITE_QUEUE`]: a helper that does not read fills the queue, never a caller's thread or a lock, and a full queue
//!   counts as no answer), its output read a bounded line at a time, its standard error kept as the radio's log lines
//!   ([`HelperNetwork::log_tail`]), its environment cut to the path, home, locale and log filter, killed with its process
//!   group. A program that is not installed is said as such ([`NOT_INSTALLED`]) and looked for again with the backoff;
//!   nothing else of the server waits on it.
//! - **The hello** first: the helper's version agreed must be one this side speaks and its network the radio's, else
//!   the link is refused ([`Refusal`]) and the helper stopped. Commands carry ids of this link's own; each answer comes to
//!   the caller waiting for its id, and one with no answer in its time is a [`MeshError::Timeout`], its late answer
//!   dropped.
//! - **Restart with backoff.** The helper ending (its output closed) is the radio's link lost: every command waiting is
//!   answered not connected, and the helper is started again after `backoff_min`, doubling to `backoff_max`, the wait
//!   back at its least after a run that lasted. A helper that stops answering ([`HUNG_TIMEOUTS`] commands in a row with
//!   no answer in their time, its input not read, or its hello not answered: this layer's watchdog, moqui-helper's
//!   `NoAnswerCount`) is killed and started again the same way, the row saying why. Its arguments are made again at
//!   each start, so a TCP host is resolved and checked again.
//! - **Stop** ([`HelperNetwork::close`], or dropping it): its standard input closed, which ends the helper, then a kill
//!   of its process group after [`STOP_GRACE`] (at once for a hung one), so close never hangs.
//! - **Bounded state.** At most [`MAX_CONTACTS`] nodes are kept (the least recently heard go), and a send's wait for
//!   its delivery is forgotten past the network's acknowledgement wait. Events before the hello are dropped.
//! - **Who sent a message.** A direct message's sender is its node (`from`, the node number); `sender_key` is set only
//!   for a `pkc` message, from the key the radio decrypted it with, and never from a node number or the contacts:
//!   [`MeshNetwork::resolve_sender`] keeps its default (no one), so a node number never posts as anyone (§4.9).
//! - **Addresses.** A node is named by its public key (32 bytes) where the radio knows one, else by its node number (4
//!   bytes): a send to a key goes to the node a `pkc` message put that key on, else the node the radio's node list puts
//!   it on; a key the list puts on two nodes is refused ([`MeshError::AmbiguousNode`]) until a `pkc` message settles
//!   it. The node list is read again for a key not known at most each [`CONTACTS_REREAD`], or when a node was heard.
//! - **What it keeps** for the driver beyond the trait ([`HelperNetwork::status`]): the helper's name and version, the
//!   radio's firmware, region and preset, its own metrics (battery, channel and transmit utilisation), the channels by
//!   index and name, the nodes heard with their positions.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use moqui_helper::process::{Backoff, Ended, Handshake, HangPolicy, Layer, Link, NoAnswerCount, SendError, Supervisor};
pub use moqui_helper::process::{
    CommandSpawn, HelperChild, HelperProcess, Spawn, LOG_LINES, LOG_LINE_MAX, LOG_RATE, NOT_INSTALLED, STOP_GRACE,
    WRITE_QUEUE,
};

use super::proto::{
    self, ClientHello, Collected, ContactsCollector, ErrorCode, FromHelper, Outcome, Request, MAX_CONTACTS,
};
use crate::meshcore::ConnectOptions;
use crate::network::{
    ChannelRef, DirectSend, Identity, LinkStatus, MeshContact, MeshError, MeshEvent, MeshNetwork, NetworkId,
    NetworkTraits, NodeKey, NodeKind, PacketMark, RadioSettings, RadioState,
};

/// The wait for the hello's answer, at least (the helper answers at once).
const HELLO_WAIT: Duration = Duration::from_secs(5);
/// How long a send waits for the radio to take it, past the command timeout (the helper answers `accepted` from the
/// radio's queue, or after 3 seconds).
const ACCEPT_SLACK: Duration = Duration::from_secs(5);
/// Commands in a row with no answer in their time, after which the helper is taken as hung: killed and started again.
pub const HUNG_TIMEOUTS: u32 = 3;
/// How long a node list read stands for a key it did not have, unless a node was heard since.
pub const CONTACTS_REREAD: Duration = Duration::from_secs(60);
/// The keys a public key's address is kept for, at most.
const ADDRESSES_MAX: usize = 2 * MAX_CONTACTS;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---- the launch ----

/// How a radio's helper is started: the program, its arguments (the subcommand and the radio's link), the network it
/// must say it drives, and how the link is described.
#[derive(Clone)]
pub struct HelperLaunch {
    pub spawn: Arc<dyn Spawn>,
    /// The helper's arguments, made at each start (a TCP host resolved and checked again); an error is said on the
    /// radio's row and tried again with the backoff.
    pub args: HelperArgs,
    pub network: NetworkId,
    /// The network's traits before the helper says its limits.
    pub traits: NetworkTraits,
    /// How the radio is reached, for the log and the link status (`serial /dev/ttyACM0`).
    pub link: String,
    /// This side's name and version, in the hello.
    pub client: (String, String),
}

/// How a helper's arguments are made at each start.
pub type HelperArgs = Arc<dyn Fn() -> Result<Vec<String>, String> + Send + Sync>;

/// Arguments that do not change.
pub fn fixed_args(args: Vec<String>) -> HelperArgs {
    Arc::new(move || Ok(args.clone()))
}

/// Why a helper was refused at its hello.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Its protocol version agreed is not one this side speaks, or it answered `version`.
    Version(String),
    /// It drives another network than the radio's.
    Network(String),
}

// ---- what the link keeps ----

/// The radio's state as the helper last said it, for the driver.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HelperStatus {
    /// The helper program and its version, from its hello.
    pub helper: Option<(String, String)>,
    /// The program was not found when last started.
    pub not_installed: bool,
    /// Why the helper was last refused, if it was.
    pub refused: Option<Refusal>,
    pub firmware: Option<String>,
    pub region: Option<String>,
    pub preset: Option<String>,
    /// The radio's own metrics, as last heard.
    pub metrics: Option<proto::Metrics>,
    /// How many times the metrics changed: a figure read again unchanged does not move it (a count, not a clock, so a
    /// clock stepped back never freezes it).
    pub metrics_changes: u64,
    /// The channels, by index and name (never keys).
    pub channels: Vec<proto::Channel>,
    /// The helper's limits, from its hello.
    pub limits: Option<proto::Limits>,
}

/// An answer awaited by a caller.
#[derive(Default)]
struct Waiter {
    answer: Option<Result<FromHelper, MeshError>>,
    contacts: Option<ContactsCollector>,
}

/// The address a public key is on.
#[derive(Clone, Debug, PartialEq, Eq)]
enum KeyAddress {
    /// From a `pkc` message: the radio decrypted it with this key, from this node. It wins over the node list.
    Pkc(String),
    /// From the radio's node list or a node heard.
    Listed(String),
    /// The node list puts it on two nodes: refused until a `pkc` message settles it.
    Ambiguous,
}

/// What a key names.
enum Lookup {
    Found(String),
    Ambiguous,
    Unknown,
}

#[derive(Default)]
struct State {
    next_id: u64,
    waiting: HashMap<u64, Waiter>,
    /// The send each awaited delivery answers, by its command id: when it was sent.
    sends: HashMap<u64, Instant>,
    hello_done: bool,
    /// The helper's link to the radio is up.
    connected: bool,
    /// A link that came up whose details are still to be read before it is said.
    up_pending: Option<proto::Identity>,
    identity: Option<proto::Identity>,
    status: HelperStatus,
    /// The nodes heard, by address, each with when it was last heard (a count): at most [`MAX_CONTACTS`].
    nodes: HashMap<String, (proto::Contact, u64)>,
    heard_count: u64,
    /// The address of each public key, from a `pkc` message or the node list.
    addresses: HashMap<String, KeyAddress>,
    /// When the node list was last read, and whether a node was heard since.
    contacts_read: Option<Instant>,
    nodes_changed: bool,
    /// When the radio's status was last read, for the keepalive.
    status_read: Option<Instant>,
    connects: u32,
    last_frame: Option<Instant>,
    last_error: Option<String>,
    /// The last reason said in a `Disconnected`, so one not changing is said once.
    said_down: Option<String>,
}

struct Shared {
    launch: HelperLaunch,
    options: ConnectOptions,
    /// The helper's process as moqui-helper's supervisor runs it: lines written to it, its end, its log.
    link: Arc<Link>,
    state: Mutex<State>,
    answered: Condvar,
    events: Mutex<VecDeque<MeshEvent>>,
    arrived: Condvar,
    /// This layer's watchdog: hung after [`HUNG_TIMEOUTS`] commands in a row with no answer.
    watchdog: NoAnswerCount,
}

/// A radio reached through its helper. See the module notes.
pub struct HelperNetwork {
    shared: Arc<Shared>,
    supervisor: Supervisor,
}

impl HelperNetwork {
    /// Starts the helper `launch` names, in the background, and again after each end.
    pub fn start(launch: HelperLaunch, options: ConnectOptions) -> HelperNetwork {
        let link = Link::new(format!("Mesh helper ({})", launch.link));
        let spawn = Arc::clone(&launch.spawn);
        let backoff = Backoff::new(options.backoff_min, options.backoff_max);
        let shared = Arc::new(Shared {
            launch,
            options,
            link: Arc::clone(&link),
            state: Mutex::new(State {
                next_id: 1,
                ..State::default()
            }),
            answered: Condvar::new(),
            events: Mutex::new(VecDeque::new()),
            arrived: Condvar::new(),
            watchdog: NoAnswerCount::new(HUNG_TIMEOUTS),
        });
        let layer: Arc<dyn Layer> = Arc::clone(&shared) as Arc<dyn Layer>;
        let supervisor = Supervisor::start(link, layer, spawn, backoff, "moqui-mesh-helper");
        HelperNetwork { shared, supervisor }
    }

    /// Stops the helper: its input closed, killed after [`STOP_GRACE`]; nothing starts it again.
    pub fn close(&self) {
        self.shared.link.begin_stop();
        self.shared.answered.notify_all();
        self.shared.arrived.notify_all();
        self.supervisor.close();
    }

    /// The radio's state as the helper last said it.
    pub fn status(&self) -> HelperStatus {
        lock(&self.shared.state).status.clone()
    }

    /// The helper's last log lines, oldest first.
    pub fn log_tail(&self) -> Vec<String> {
        self.shared.link.log_tail()
    }

    /// How many times the helper was started (for a test of the restart).
    pub fn spawns(&self) -> u32 {
        self.shared.link.spawns()
    }

    /// The radio's identity as the helper said it: its address and public key.
    pub fn helper_identity(&self) -> Option<proto::Identity> {
        lock(&self.shared.state).identity.clone()
    }

    /// A node heard, by its key ([`NodeKey`] as [`MeshNetwork::contacts`] names it).
    pub fn node(&self, key: &NodeKey) -> Option<proto::Contact> {
        let state = lock(&self.shared.state);
        let Lookup::Found(address) = lookup(&state, key) else {
            return None;
        };
        state.nodes.get(&address).map(|(node, _)| node.clone())
    }

    /// The channels on the radio, read now (indices and names, never keys); the ones known when it cannot be asked.
    pub fn list_channels(&self) -> Vec<proto::Channel> {
        match self
            .shared
            .request(proto::Command::ListChannels, self.shared.options.command_timeout)
        {
            Ok(FromHelper::Channels(answer)) => {
                lock(&self.shared.state).status.channels = answer.channels.clone();
                answer.channels
            }
            _ => self.status().channels,
        }
    }

    /// Reads the radio's status now: its firmware, region, preset and metrics.
    ///
    /// # Errors
    ///
    /// Not connected, or no answer in time.
    pub fn refresh_status(&self) -> Result<HelperStatus, MeshError> {
        refresh_status(&self.shared)?;
        Ok(self.status())
    }
}

impl Drop for HelperNetwork {
    fn drop(&mut self) {
        self.close();
    }
}

// ---- keys and addresses ----

/// A node's text address (`!a1b2c3d4`) as bytes: the node number.
fn number_of(address: &str) -> Option<NodeKey> {
    let hex = address.strip_prefix('!')?;
    (hex.len() == 8).then(|| NodeKey::from_hex(hex)).flatten()
}

/// The key a node is named by: its public key where known, else its node number.
fn key_of(contact: &proto::Contact) -> Option<NodeKey> {
    contact
        .public_key
        .as_deref()
        .and_then(NodeKey::from_hex)
        .filter(|key| key.0.len() == 32)
        .or_else(|| number_of(&contact.address))
}

/// The address of a node named by `key`: a node number as it is, a public key by the node a `pkc` message or the node
/// list put it on.
fn lookup(state: &State, key: &NodeKey) -> Lookup {
    match key.0.len() {
        4 => Lookup::Found(format!("!{}", key.to_hex())),
        32 => match state.addresses.get(&key.to_hex()) {
            Some(KeyAddress::Pkc(address) | KeyAddress::Listed(address)) => Lookup::Found(address.clone()),
            Some(KeyAddress::Ambiguous) => Lookup::Ambiguous,
            None => Lookup::Unknown,
        },
        _ => Lookup::Unknown,
    }
}

impl State {
    /// A node heard: kept as the most recently heard, its position kept from before when it has none; past
    /// [`MAX_CONTACTS`] the least recently heard goes.
    fn keep_node(&mut self, mut contact: proto::Contact) {
        self.heard_count += 1;
        let count = self.heard_count;
        if let Some((known, _)) = self.nodes.get(&contact.address) {
            if contact.position.is_none() {
                contact.position = known.position.clone();
            }
        } else if self.nodes.len() >= MAX_CONTACTS {
            let oldest = self
                .nodes
                .iter()
                .min_by_key(|(_, (_, heard))| *heard)
                .map(|(address, _)| address.clone());
            if let Some(oldest) = oldest {
                self.nodes.remove(&oldest);
            }
        }
        self.nodes.insert(contact.address.clone(), (contact, count));
    }

    /// A node has one key: what `address` was known by before is forgotten when `key` is reported or heard there, so
    /// nothing for the holder of the earlier key goes to it.
    fn one_key(&mut self, key: &str, address: &str) {
        self.addresses.retain(|known, at| {
            known == key || !matches!(at, KeyAddress::Pkc(at) | KeyAddress::Listed(at) if at == address)
        });
    }

    /// A key the node list puts on `address`: unless a `pkc` message put it somewhere, and refused when the list puts
    /// it on another node too.
    fn list_key(&mut self, key: &str, address: &str) {
        self.one_key(key, address);
        let next = match self.addresses.get(key) {
            Some(KeyAddress::Pkc(_) | KeyAddress::Ambiguous) => return,
            Some(KeyAddress::Listed(known)) if known != address => KeyAddress::Ambiguous,
            _ => KeyAddress::Listed(address.to_string()),
        };
        self.cap_addresses();
        self.addresses.insert(key.to_string(), next);
    }

    /// A key a `pkc` message came with, from `address`: it wins.
    fn pkc_key(&mut self, key: &str, address: &str) {
        self.one_key(key, address);
        self.cap_addresses();
        self.addresses
            .insert(key.to_string(), KeyAddress::Pkc(address.to_string()));
    }

    /// At [`ADDRESSES_MAX`] the node list's go (read again at its next read), then all.
    fn cap_addresses(&mut self) {
        if self.addresses.len() >= ADDRESSES_MAX {
            self.addresses.retain(|_, known| matches!(known, KeyAddress::Pkc(_)));
        }
        if self.addresses.len() >= ADDRESSES_MAX {
            self.addresses.clear();
        }
    }

    /// The radio's metrics, their count moved on only when they changed.
    fn set_metrics(&mut self, metrics: proto::Metrics) {
        if self.status.metrics.as_ref() != Some(&metrics) {
            self.status.metrics_changes += 1;
            self.status.metrics = Some(metrics);
        }
    }
}

fn kind_of(role: Option<&str>) -> NodeKind {
    match role.map(str::to_ascii_lowercase).as_deref() {
        Some("client" | "client_mute" | "client_hidden" | "tracker" | "lost_and_found" | "tak" | "tak_tracker") => {
            NodeKind::Person
        }
        Some("router" | "router_client" | "repeater" | "router_late" | "client_base") => NodeKind::Repeater,
        Some("sensor") => NodeKind::Sensor,
        _ => NodeKind::Unknown,
    }
}

fn contact_of(contact: &proto::Contact) -> Option<MeshContact> {
    Some(MeshContact {
        key: key_of(contact)?,
        name: if contact.name.is_empty() {
            contact.short_name.clone().unwrap_or_else(|| contact.address.clone())
        } else {
            contact.name.clone()
        },
        kind: kind_of(contact.role.as_deref()),
        hops: contact.hops,
        last_heard: contact.last_heard.and_then(|secs| u32::try_from(secs).ok()),
        position: contact.position.as_ref().map(|at| (at.lat, at.lon)),
    })
}

fn identity_of(identity: &proto::Identity) -> Identity {
    let key = identity
        .public_key
        .as_deref()
        .and_then(NodeKey::from_hex)
        .filter(|key| key.0.len() == 32)
        .or_else(|| number_of(&identity.address))
        .unwrap_or_else(|| NodeKey(identity.address.as_bytes().to_vec()));
    Identity {
        key,
        name: identity.name.clone(),
    }
}

fn error_of(code: &ErrorCode, message: &str, traits: &NetworkTraits) -> MeshError {
    match code {
        ErrorCode::NotConnected => MeshError::NotConnected,
        ErrorCode::Timeout => MeshError::Timeout,
        ErrorCode::TooLong => MeshError::TooLong {
            len: 0,
            max: traits.direct_text_max,
        },
        ErrorCode::UnknownNode => MeshError::UnknownNode,
        ErrorCode::Busy => MeshError::Busy {
            in_flight: traits.in_flight(),
        },
        ErrorCode::Unsupported => MeshError::Unsupported,
        ErrorCode::UnknownChannel => MeshError::Refused(format!("no such channel: {message}")),
        _ => MeshError::Refused(format!("{code}: {message}")),
    }
}

// ---- the link ----

impl Shared {
    fn traits(&self) -> NetworkTraits {
        let mut traits = self.launch.traits;
        if let Some(limits) = lock(&self.state).status.limits.as_ref() {
            let as_usize = |value: u32| usize::try_from(value).unwrap_or(usize::MAX);
            if let Some(max) = limits.direct_text_max.filter(|max| *max > 0) {
                traits.direct_text_max = traits.direct_text_max.min(as_usize(max));
                traits.direct_text_max_late = traits.direct_text_max_late.min(traits.direct_text_max);
            }
            if let Some(max) = limits.channel_text_max.filter(|max| *max > 0) {
                traits.channel_text_max = traits.channel_text_max.min(as_usize(max));
            }
            if let (Some(window), crate::network::AckModel::PerMessage { window: ours }) =
                (limits.in_flight, traits.ack)
            {
                if window > 0 {
                    traits.ack = crate::network::AckModel::PerMessage {
                        window: ours.min(as_usize(window)),
                    };
                }
            }
        }
        traits
    }

    fn push(&self, event: MeshEvent) {
        let mut events = lock(&self.events);
        if events.len() >= self.options.event_capacity.max(1) {
            events.pop_front();
            tracing::warn!("{}: an event was dropped, unread", self.link.label());
        }
        events.push_back(event);
        drop(events);
        self.arrived.notify_all();
    }

    /// Says the link down with `reason`, once for a reason that does not change.
    fn say_down(&self, state: &mut State, reason: &str) {
        state.last_error = Some(reason.to_string());
        if state.said_down.as_deref() == Some(reason) {
            return;
        }
        state.said_down = Some(reason.to_string());
        self.push(MeshEvent::Disconnected {
            reason: reason.to_string(),
        });
    }

    /// Writes command `command` with a new id, its answer (and a send's delivery) awaited from before it is written;
    /// the id, or why it was not written.
    fn send(&self, command: proto::Command) -> Result<u64, MeshError> {
        let contacts = matches!(command, proto::Command::ListContacts);
        let delivery = matches!(&command, proto::Command::SendDirect(body) if body.want_ack);
        // a delivery comes within the ack wait of the radio taking the send, which may take the command's time
        let ack_wait = self.launch.traits.ack_wait + self.options.command_timeout + ACCEPT_SLACK;
        let id = {
            let mut state = lock(&self.state);
            let id = state.next_id;
            state.next_id += 1;
            // a delivery that never came is not waited for past the network's acknowledgement wait
            state.sends.retain(|_, sent| sent.elapsed() < ack_wait);
            state.waiting.insert(
                id,
                Waiter {
                    answer: None,
                    contacts: contacts.then(|| ContactsCollector::new(id)),
                },
            );
            if delivery {
                state.sends.insert(id, Instant::now());
            }
            id
        };
        let written = Request::new(id, command)
            .encode()
            .map_err(|error| MeshError::Refused(error.to_string()))
            .and_then(|line| {
                self.link.send(line).map_err(|error| match error {
                    // the helper does not read its input: as a command with no answer
                    SendError::Full => MeshError::Timeout,
                    SendError::Closed => MeshError::NotConnected,
                })
            });
        if let Err(error) = written {
            let mut state = lock(&self.state);
            state.waiting.remove(&id);
            state.sends.remove(&id);
            drop(state);
            if error == MeshError::Timeout {
                tracing::warn!("{}: its input is full; it is not reading", self.link.label());
                self.no_answer();
            }
            return Err(error);
        }
        Ok(id)
    }

    /// A command with no answer in its time: past [`HUNG_TIMEOUTS`] in a row the helper is taken as hung.
    fn no_answer(&self) {
        if self.watchdog.no_answer() {
            self.link.nudge();
        }
    }

    /// The answer to `id`, waiting up to `timeout`.
    fn answer(&self, id: u64, timeout: Duration) -> Result<FromHelper, MeshError> {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.state);
        loop {
            if let Some(answer) = state.waiting.get_mut(&id).and_then(|waiter| waiter.answer.take()) {
                state.waiting.remove(&id);
                if answer != Err(MeshError::NotConnected) {
                    self.watchdog.answered();
                }
                return answer;
            }
            if !state.waiting.contains_key(&id) {
                return Err(MeshError::NotConnected);
            }
            let now = Instant::now();
            let stopping = self.link.is_stopping();
            if now >= deadline || stopping {
                // a late answer is dropped
                state.waiting.remove(&id);
                drop(state);
                if !stopping {
                    self.no_answer();
                }
                return Err(MeshError::Timeout);
            }
            state = self
                .answered
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// A command and its answer, within `timeout`. An `error` answer is its [`MeshError`].
    fn request(&self, command: proto::Command, timeout: Duration) -> Result<FromHelper, MeshError> {
        if !matches!(command, proto::Command::Hello(_)) && !lock(&self.state).hello_done {
            return Err(MeshError::NotConnected);
        }
        let id = self.send(command)?;
        self.answer(id, timeout)
    }

    /// Every command waiting answered not connected (the helper ended).
    fn fail_waiting(&self, state: &mut State) {
        for waiter in state.waiting.values_mut() {
            waiter.answer = Some(Err(MeshError::NotConnected));
        }
        self.answered.notify_all();
    }

    /// A line the helper wrote.
    fn dispatch(&self, line: FromHelper) {
        let mut state = lock(&self.state);
        state.last_frame = Some(Instant::now());
        // any line answering a command, late or a delivery, shows the helper alive: a slow one is not taken as hung
        if line.request_id().is_some() {
            self.watchdog.answered();
        }
        // a helper sends no event before it answered the hello: one that does is not believed
        if !state.hello_done && line.request_id().is_none() {
            tracing::debug!(
                "{}: an event before its hello dropped ({})",
                self.link.label(),
                line.type_name()
            );
            return;
        }
        match line {
            FromHelper::Delivery(delivery) => {
                let Some(sent) = state.sends.remove(&delivery.id) else {
                    tracing::debug!("{}: a delivery for no send of ours", self.link.label());
                    return;
                };
                drop(state);
                let ack = delivery.id as u32;
                self.push(match delivery.outcome {
                    Outcome::Delivered => MeshEvent::Acknowledged {
                        ack,
                        round_trip: sent.elapsed(),
                    },
                    Outcome::Relayed => MeshEvent::Relayed { ack },
                    Outcome::Failed | Outcome::Other(_) => MeshEvent::NotDelivered {
                        ack,
                        reason: delivery.reason.unwrap_or_else(|| delivery.outcome.as_str().to_string()),
                    },
                });
            }
            FromHelper::Message(message) => {
                drop(state);
                self.message(message);
            }
            FromHelper::Node(contact) => {
                if contact.check_key() {
                    if let Some(key) = contact.public_key.clone() {
                        state.list_key(&key, &contact.address);
                    }
                }
                state.nodes_changed = true;
                state.keep_node(contact);
            }
            FromHelper::Position(report) => {
                let mut node = state
                    .nodes
                    .get(&report.from)
                    .map(|(node, _)| node.clone())
                    .unwrap_or_else(|| proto::Contact {
                        address: report.from.clone(),
                        ..proto::Contact::default()
                    });
                node.position = Some(report.position);
                state.keep_node(node);
            }
            FromHelper::Metrics(metrics) => {
                if metrics.from.is_none() {
                    state.set_metrics(metrics);
                }
            }
            FromHelper::Link(link) => {
                if link.up {
                    let identity = link.identity.or_else(|| state.identity.clone());
                    match identity {
                        Some(identity) => {
                            state.identity = Some(identity.clone());
                            // said once its details are read (the watch's tick)
                            state.up_pending = Some(identity);
                            drop(state);
                            self.link.nudge();
                        }
                        None => tracing::warn!("{}: its link came up with no identity", self.link.label()),
                    }
                } else {
                    let reason = link.reason.unwrap_or_else(|| "the radio's link is down".to_string());
                    state.connected = false;
                    state.up_pending = None;
                    self.say_down(&mut state, &reason);
                }
            }
            FromHelper::Error(error) if error.id.is_none() => {
                tracing::warn!("{}: {}: {}", self.link.label(), error.code, error.message);
            }
            FromHelper::Unknown { type_name, .. } => {
                tracing::debug!("{}: a line of type {type_name} passed over", self.link.label());
            }
            answer => {
                let Some(id) = answer.request_id() else { return };
                let traits = self.launch.traits;
                let Some(waiter) = state.waiting.get_mut(&id) else {
                    tracing::debug!("{}: a late answer to {id} dropped", self.link.label());
                    return;
                };
                waiter.answer = match answer {
                    FromHelper::Error(error) => Some(Err(error_of(&error.code, &error.message, &traits))),
                    FromHelper::Contacts(part) => match waiter.contacts.as_mut().map(|collector| collector.add(part)) {
                        Some(Collected::Done(contacts)) => Some(Ok(FromHelper::Contacts(proto::Contacts {
                            id,
                            contacts,
                            more: false,
                        }))),
                        Some(Collected::TooMany) => Some(Err(MeshError::Refused("too many contacts".to_string()))),
                        Some(Collected::More) => None,
                        _ => return,
                    },
                    other => Some(Ok(other)),
                };
                drop(state);
                self.answered.notify_all();
            }
        }
    }

    /// A message received: direct (with its sender's key only when `pkc`), or on a channel. It is marked by what its
    /// packet carries: the sender's time, else the packet's id, else nothing (a helper that leaves the id out).
    fn message(&self, message: proto::Message) {
        let Some(from) = number_of(&message.from) else {
            tracing::debug!("{}: a message from an address not read", self.link.label());
            return;
        };
        let sent_at = message
            .sent_at
            .or(message.received_at)
            .and_then(|secs| u32::try_from(secs).ok())
            .unwrap_or_else(now_secs);
        let mark = match (message.sent_at, message.packet_id) {
            (Some(secs), _) if u32::try_from(secs).is_ok() => PacketMark::SenderTime,
            (_, Some(id)) if id != 0 => PacketMark::Id(id),
            _ => PacketMark::None,
        };
        match message.channel {
            Some(channel) => self.push(MeshEvent::Channel {
                channel: match channel {
                    proto::ChannelRef::Index(index) => ChannelRef::Slot(u8::try_from(index).unwrap_or(u8::MAX)),
                    proto::ChannelRef::Name(name) => ChannelRef::Group(name),
                },
                from: Some(from),
                sent_at,
                mark,
                text: message.text,
                hops: message.hops,
                snr: message.snr,
            }),
            None => {
                // the sender's key only from the radio's decryption of a PKC message: never from its node number
                let sender_key = if message.pkc {
                    let key = message
                        .public_key
                        .as_deref()
                        .and_then(NodeKey::from_hex)
                        .filter(|key| key.0.len() == 32);
                    if let Some(key) = &key {
                        lock(&self.state).pkc_key(&key.to_hex(), &message.from);
                    }
                    key
                } else {
                    None
                };
                self.push(MeshEvent::Direct {
                    from,
                    sender_key,
                    sent_at,
                    mark,
                    text: message.text,
                    hops: message.hops,
                    snr: message.snr,
                });
            }
        }
    }

    /// A link that came up, said once its status, channels and nodes are read: what the session reads at once at a
    /// connect, the region and preset, the channels and the nodes.
    fn connect(&self, identity: &proto::Identity) {
        if let Err(error) = refresh_status(self) {
            tracing::warn!("{}: the radio's status was not read: {error}", self.link.label());
        }
        match self.request(proto::Command::ListChannels, self.options.command_timeout) {
            Ok(FromHelper::Channels(answer)) => lock(&self.state).status.channels = answer.channels,
            Ok(_) => {}
            Err(error) => tracing::warn!("{}: its channels were not read: {error}", self.link.label()),
        }
        if let Err(error) = refresh_contacts(self) {
            tracing::warn!("{}: its nodes were not read: {error}", self.link.label());
        }
        if self.link.is_ended() || self.watchdog.hung().is_some() {
            return;
        }
        let mut state = lock(&self.state);
        state.connected = true;
        state.connects += 1;
        state.last_error = None;
        state.said_down = None;
        drop(state);
        self.push(MeshEvent::Connected {
            identity: identity_of(identity),
        });
    }
}

/// The mesh's side of moqui-helper's supervisor: its arguments and hello, its lines dispatched, its watchdog, and a
/// link that came up read and said, the status read again each `keepalive`.
impl Layer for Shared {
    fn args(&self) -> Result<Vec<String>, String> {
        (self.launch.args)()
    }

    fn started(&self) {
        let mut state = lock(&self.state);
        state.status.not_installed = false;
        state.hello_done = false;
        drop(state);
        self.watchdog.reset();
    }

    fn line(&self, line: &str) {
        match FromHelper::decode(line) {
            Ok(read) => self.dispatch(read),
            Err(error) => tracing::warn!("{}: a line dropped: {error}", self.link.label()),
        }
    }

    fn handshake(&self) -> Handshake {
        match hello(self) {
            Ok(()) => Handshake::Ready,
            Err(Some(refusal)) => {
                let reason = match &refusal {
                    Refusal::Version(text) => format!("the helper speaks another protocol version: {text}"),
                    Refusal::Network(network) => {
                        format!("the helper drives {network}, not {}", self.launch.network)
                    }
                };
                lock(&self.state).status.refused = Some(refusal);
                Handshake::Refused(reason)
            }
            Err(None) => Handshake::NoAnswer,
        }
    }

    fn hung(&self) -> Option<String> {
        self.watchdog.hung()
    }

    fn tick(&self) {
        let pending = {
            let mut state = lock(&self.state);
            if let Some(identity) = state.up_pending.take() {
                Some(Some(identity))
            } else {
                let keepalive_due = state.connected
                    && self
                        .options
                        .keepalive
                        .is_some_and(|every| state.status_read.is_none_or(|read| read.elapsed() >= every));
                keepalive_due.then_some(None)
            }
        };
        let Some(pending) = pending else { return };
        lock(&self.state).status_read = Some(Instant::now());
        match pending {
            Some(identity) => self.connect(&identity),
            None => {
                if let Err(error) = refresh_status(self) {
                    tracing::debug!("{}: its status was not read: {error}", self.link.label());
                }
            }
        }
    }

    fn lost(&self) {
        let mut state = lock(&self.state);
        state.hello_done = false;
        state.up_pending = None;
        self.fail_waiting(&mut state);
        state.sends.clear();
    }

    fn ended(&self, ended: &Ended) {
        let mut state = lock(&self.state);
        match ended {
            Ended::NotInstalled { .. } => state.status.not_installed = true,
            // the link is lost: said again, though the reason is the last one's
            Ended::Killed(_) | Ended::Exited(_) => {
                state.connected = false;
                state.said_down = None;
            }
            Ended::NotStarted(_) | Ended::NotSpawned(_) | Ended::Refused(_) => {}
        }
        self.say_down(&mut state, &ended.reason());
    }
}

fn now_secs() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| u32::try_from(since.as_secs()).unwrap_or(u32::MAX))
}

impl proto::Contact {
    /// Its public key is one of 32 bytes.
    fn check_key(&self) -> bool {
        self.public_key
            .as_deref()
            .and_then(NodeKey::from_hex)
            .is_some_and(|key| key.0.len() == 32)
    }
}

/// The radio's status read and kept.
fn refresh_status(shared: &Shared) -> Result<(), MeshError> {
    match shared.request(proto::Command::GetStatus, shared.options.command_timeout)? {
        FromHelper::Status(status) => {
            let mut state = lock(&shared.state);
            state.status.firmware = status.firmware;
            state.status.region = status.region;
            state.status.preset = status.preset;
            if let Some(metrics) = status.metrics {
                state.set_metrics(metrics);
            }
            Ok(())
        }
        _ => Err(MeshError::Refused("not a status".to_string())),
    }
}

/// The node list read and kept: each node's key put on its address afresh (a `pkc` message's kept), a key the list
/// puts on two nodes refused.
fn refresh_contacts(shared: &Shared) -> Result<Vec<proto::Contact>, MeshError> {
    match shared.request(proto::Command::ListContacts, shared.options.command_timeout)? {
        FromHelper::Contacts(answer) => {
            let mut state = lock(&shared.state);
            state.addresses.retain(|_, known| matches!(known, KeyAddress::Pkc(_)));
            for contact in &answer.contacts {
                if contact.check_key() {
                    if let Some(key) = &contact.public_key {
                        state.list_key(key, &contact.address);
                    }
                }
                state.keep_node(contact.clone());
            }
            state.contacts_read = Some(Instant::now());
            state.nodes_changed = false;
            Ok(answer.contacts)
        }
        _ => Err(MeshError::Refused("not a contact list".to_string())),
    }
}

/// The hello and its answer. `Err(Some)` refused, `Err(None)` no answer (the helper ended or did not answer).
fn hello(shared: &Shared) -> Result<(), Option<Refusal>> {
    let (client, version) = &shared.launch.client;
    let command = proto::Command::Hello(ClientHello::new(client, version));
    let answer = shared.request(command, shared.options.command_timeout.max(HELLO_WAIT));
    let hello = match answer {
        Ok(FromHelper::Hello(hello)) => hello,
        Ok(_) => return Err(None),
        Err(MeshError::Refused(text)) if text.starts_with("version") => return Err(Some(Refusal::Version(text))),
        Err(error) => {
            tracing::warn!("{}: no answer to its hello: {error}", shared.link.label());
            return Err(None);
        }
    };
    if hello.agreed().is_none() {
        return Err(Some(Refusal::Version(format!("version {}", hello.protocol))));
    }
    if hello.network != shared.launch.network.name() {
        return Err(Some(Refusal::Network(hello.network)));
    }
    tracing::info!(
        "{}: {} {} speaks protocol {} for {}",
        shared.link.label(),
        hello.helper,
        hello.helper_version,
        hello.protocol,
        hello.network
    );
    let mut state = lock(&shared.state);
    state.hello_done = true;
    state.status_read = Some(Instant::now());
    state.status.refused = None;
    state.status.helper = Some((hello.helper.clone(), hello.helper_version.clone()));
    state.status.limits = hello.limits.clone();
    if let Some(identity) = hello.identity {
        state.identity = Some(identity.clone());
        state.up_pending = Some(identity);
    }
    Ok(())
}

// ---- the network ----

impl MeshNetwork for HelperNetwork {
    fn network(&self) -> NetworkId {
        self.shared.launch.network
    }

    fn traits(&self) -> NetworkTraits {
        self.shared.traits()
    }

    fn identity(&self) -> Option<Identity> {
        let state = lock(&self.shared.state);
        state
            .connected
            .then(|| state.identity.as_ref().map(identity_of))
            .flatten()
    }

    fn is_connected(&self) -> bool {
        lock(&self.shared.state).connected
    }

    fn link_status(&self) -> LinkStatus {
        let state = lock(&self.shared.state);
        LinkStatus {
            connected: state.connected,
            link: format!("helper {}", self.shared.launch.link),
            connects: state.connects,
            last_frame: state.last_frame,
            battery_mv: state
                .status
                .metrics
                .as_ref()
                .and_then(|metrics| metrics.voltage)
                .filter(|volts| volts.is_finite() && *volts > 0.0)
                .map(|volts| (volts * 1000.0).round().min(f32::from(u16::MAX)) as u16),
            last_error: state.last_error.clone(),
        }
    }

    fn contacts(&self) -> Result<Vec<MeshContact>, MeshError> {
        let contacts = refresh_contacts(&self.shared)?;
        Ok(contacts.iter().filter_map(contact_of).collect())
    }

    fn send_direct(&self, to: &NodeKey, text: &str, _sent_at: u32, _attempt: u8) -> Result<DirectSend, MeshError> {
        if text.is_empty() {
            return Err(MeshError::Empty);
        }
        let traits = self.traits();
        if text.len() > traits.direct_text_max {
            return Err(MeshError::TooLong {
                len: text.len(),
                max: traits.direct_text_max,
            });
        }
        let known = lookup(&lock(&self.shared.state), to);
        let address = match known {
            Lookup::Found(address) => address,
            Lookup::Ambiguous => return Err(MeshError::AmbiguousNode),
            Lookup::Unknown => {
                // a key the node list may have put on a node since: read again when it is not fresh, or a node was heard
                let stale = {
                    let state = lock(&self.shared.state);
                    state.nodes_changed || state.contacts_read.is_none_or(|read| read.elapsed() >= CONTACTS_REREAD)
                };
                if !stale {
                    return Err(MeshError::UnknownNode);
                }
                refresh_contacts(&self.shared)?;
                match lookup(&lock(&self.shared.state), to) {
                    Lookup::Found(address) => address,
                    Lookup::Ambiguous => return Err(MeshError::AmbiguousNode),
                    Lookup::Unknown => return Err(MeshError::UnknownNode),
                }
            }
        };
        // its delivery is awaited from before it is written: it may come before this side reads the acceptance
        let id = self.shared.send(proto::Command::SendDirect(proto::SendDirect {
            to: address,
            text: text.to_string(),
            want_ack: true,
            public_key: (to.0.len() == 32).then(|| to.to_hex()),
        }))?;
        match self
            .shared
            .answer(id, self.shared.options.command_timeout + ACCEPT_SLACK)
        {
            Ok(_) => Ok(DirectSend {
                ack: id as u32,
                flood: true,
                timeout: traits.ack_wait,
            }),
            Err(error) => {
                lock(&self.shared.state).sends.remove(&id);
                Err(match error {
                    MeshError::TooLong { max, .. } => MeshError::TooLong { len: text.len(), max },
                    other => other,
                })
            }
        }
    }

    /// Nothing to reset: every send floods.
    fn reset_route(&self, _to: &NodeKey) -> Result<(), MeshError> {
        Ok(())
    }

    fn send_channel(&self, channel: &ChannelRef, text: &str, _sent_at: u32) -> Result<(), MeshError> {
        if text.is_empty() {
            return Err(MeshError::Empty);
        }
        let traits = self.traits();
        if text.len() > traits.channel_text_max {
            return Err(MeshError::TooLong {
                len: text.len(),
                max: traits.channel_text_max,
            });
        }
        let channel = match channel {
            ChannelRef::Slot(index) => proto::ChannelRef::Index(u32::from(*index)),
            ChannelRef::Group(name) => proto::ChannelRef::Name(name.clone()),
        };
        self.shared
            .request(
                proto::Command::SendChannel(proto::SendChannel {
                    channel,
                    text: text.to_string(),
                }),
                self.shared.options.command_timeout + ACCEPT_SLACK,
            )
            .map(|_| ())
    }

    fn send_data(&self, _channel: &ChannelRef, _app: u32, _payload: &[u8]) -> Result<(), MeshError> {
        Err(MeshError::Unsupported)
    }

    fn next_event(&self, wait: Duration) -> Option<MeshEvent> {
        let events = lock(&self.shared.events);
        let (mut events, _) = self
            .shared
            .arrived
            .wait_timeout_while(events, wait, |events| {
                events.is_empty() && !self.shared.link.is_stopping()
            })
            .unwrap_or_else(PoisonError::into_inner);
        events.pop_front()
    }

    /// The helper sends messages as they come.
    fn fetch_waiting(&self) -> Result<Vec<MeshEvent>, MeshError> {
        Ok(Vec::new())
    }

    fn radio_state(&self) -> Result<RadioState, MeshError> {
        refresh_status(&self.shared)?;
        let heard = self.contacts().unwrap_or_default();
        let link = self.link_status();
        Ok(RadioState {
            connected: link.connected,
            battery_mv: link.battery_mv,
            heard,
            airtime_tx_secs: None,
            airtime_rx_secs: None,
        })
    }

    /// The helper gives a region and a preset by name ([`HelperNetwork::status`]), not their numbers.
    fn radio_settings(&self) -> Result<RadioSettings, MeshError> {
        Err(MeshError::Unsupported)
    }

    /// The radio keeps its own clock from its clients and the mesh.
    fn set_clock(&self, _unix_secs: u32) -> Result<(), MeshError> {
        Err(MeshError::Unsupported)
    }

    fn set_name(&self, name: &str) -> Result<(), MeshError> {
        self.shared
            .request(
                proto::Command::SetName(proto::SetName {
                    name: name.to_string(),
                    short_name: None,
                }),
                self.shared.options.command_timeout,
            )
            .map(|_| ())
    }

    /// The radio announces itself on its own schedule.
    fn send_advert(&self, _flood: bool) -> Result<(), MeshError> {
        Err(MeshError::Unsupported)
    }

    fn set_position(&self, lat: f64, lon: f64) -> Result<(), MeshError> {
        self.shared
            .request(
                proto::Command::SetPosition(proto::Position {
                    lat,
                    lon,
                    ..proto::Position::default()
                }),
                self.shared.options.command_timeout,
            )
            .map(|_| ())
    }
}

#[cfg(test)]
#[path = "network_tests.rs"]
mod tests;
