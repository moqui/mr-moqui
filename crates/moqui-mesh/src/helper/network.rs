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
//! [`MeshNetwork`] over [`super::proto`], by starting and watching the helper as a process of its own. mr-moqui links
//! nothing of the helper's: it starts the program the operator installed (`mr-gpl-helper meshtastic --serial ...`) and
//! speaks JSON lines to it.
//!
//! - **The process** ([`Spawn`]): started with the radio's link on its command line ([`HelperLaunch`]); its standard
//!   input carries the commands, its standard output the answers and events, read a bounded line at a time
//!   ([`read_line`]), and its standard error its log, kept as the radio's log lines ([`HelperNetwork::log_tail`], at
//!   most [`LOG_LINES`] of at most [`LOG_LINE_MAX`] bytes, and each to `tracing`, at most [`LOG_RATE`] a second). A
//!   program that is not installed (its spawn fails with `NotFound`) is said as such ([`NOT_INSTALLED`]) and looked for
//!   again with the backoff; nothing else of the server waits on it.
//! - **The hello** first: the helper's version agreed must be one this side speaks and its network the radio's, else
//!   the link is refused ([`Refusal`]) and the helper stopped. Commands carry ids of this link's own; each answer comes to
//!   the caller waiting for its id, and one with no answer in its time is a [`MeshError::Timeout`], its late answer
//!   dropped.
//! - **Restart with backoff.** The helper ending (its output closed) is the radio's link lost: every command waiting is
//!   answered not connected, and the helper is started again after `backoff_min`, doubling to `backoff_max`, the wait
//!   back at its least after a run that lasted. A helper that stops answering ([`HUNG_TIMEOUTS`] commands in a row with
//!   no answer in their time, its input not read, or its hello not answered) is killed and started again the same way,
//!   the row saying why. Its arguments are made again at each start, so a TCP host is resolved and checked again.
//! - **Writing** goes through a writer thread of its own, fed by a bounded queue ([`WRITE_QUEUE`]): a helper that does
//!   not read its input fills the queue, never a caller's thread or a lock, and a full queue counts as no answer.
//! - **Stop** ([`HelperNetwork::close`], or dropping it): its standard input closed, which ends the helper, then a kill
//!   of its process group after [`STOP_GRACE`] (at once for a hung one), so close never hangs.
//! - **The environment** of the helper is the server's `PATH`, `HOME`, `LANG`, `LC_*` and `RUST_LOG` only: no secret of
//!   the server's environment reaches it.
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
use std::io::{self, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::proto::{
    self, read_line, write_line, ClientHello, Collected, ContactsCollector, ErrorCode, FromHelper, Outcome, ReadLine,
    Request, MAX_CONTACTS,
};
use crate::meshcore::ConnectOptions;
use crate::network::{
    ChannelRef, DirectSend, Identity, LinkStatus, MeshContact, MeshError, MeshEvent, MeshNetwork, NetworkId,
    NetworkTraits, NodeKey, NodeKind, RadioSettings, RadioState,
};

/// What a radio's row says when its helper's program is not installed.
pub const NOT_INSTALLED: &str = "needs mr-gpl-helper installed";
/// How long a helper has to end after its standard input closes, before it is killed.
pub const STOP_GRACE: Duration = Duration::from_secs(3);
/// The helper's log lines kept.
pub const LOG_LINES: usize = 50;
/// The bytes of a log line kept (the helper writes at most 400).
pub const LOG_LINE_MAX: usize = 400;
/// The log lines a second passed on to `tracing`; past them they are only kept.
pub const LOG_RATE: u32 = 50;
/// The wait for the hello's answer, at least (the helper answers at once).
const HELLO_WAIT: Duration = Duration::from_secs(5);
/// How long a send waits for the radio to take it, past the command timeout (the helper answers `accepted` from the
/// radio's queue, or after 3 seconds).
const ACCEPT_SLACK: Duration = Duration::from_secs(5);
/// A run of the helper this long sets the backoff back to its least.
const RUN_LASTED: Duration = Duration::from_secs(60);
/// Commands in a row with no answer in their time, after which the helper is taken as hung: killed and started again.
pub const HUNG_TIMEOUTS: u32 = 3;
/// The lines waiting for the writer thread; past them the helper is not reading its input.
pub const WRITE_QUEUE: usize = 64;
/// How long a node list read stands for a key it did not have, unless a node was heard since.
pub const CONTACTS_REREAD: Duration = Duration::from_secs(60);
/// The keys a public key's address is kept for, at most.
const ADDRESSES_MAX: usize = 2 * MAX_CONTACTS;
/// The server's environment the helper keeps (and every `LC_*`): nothing else reaches it.
const KEPT_ENV: [&str; 4] = ["PATH", "HOME", "LANG", "RUST_LOG"];

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---- the process ----

/// A helper process as it runs: its pipes and a handle to end it.
pub struct HelperProcess {
    pub stdin: Box<dyn Write + Send>,
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Option<Box<dyn Read + Send>>,
    pub child: Box<dyn HelperChild>,
}

/// The handle of a running helper.
pub trait HelperChild: Send {
    /// Its exit, when it has ended: `Some(code)`, `Some(None)` for one ended by a signal; `None` while it runs.
    fn try_exit(&mut self) -> Option<Option<i32>>;
    /// Ends it now.
    fn kill(&mut self);
}

/// Starts a helper: the real program ([`CommandSpawn`]), or a test's fake.
pub trait Spawn: Send + Sync {
    /// Starts it with `args`.
    ///
    /// # Errors
    ///
    /// The program could not be started (`NotFound` when it is not installed).
    fn spawn(&self, args: &[String]) -> io::Result<HelperProcess>;
    /// The program, for the log (`mr-gpl-helper`).
    fn program(&self) -> String;
}

/// The program the operator installed, found on the `PATH` or by its path: a program alone, never a command line (no
/// arguments are read from it).
#[derive(Clone, Debug)]
pub struct CommandSpawn {
    pub program: String,
}

struct ProcessChild(std::process::Child);

impl HelperChild for ProcessChild {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        match self.0.try_wait() {
            Ok(Some(status)) => Some(status.code()),
            Ok(None) => None,
            // nothing more is known of it: as ended
            Err(_) => Some(None),
        }
    }

    /// Its whole process group (it leads one of its own, `process_group(0)`), so nothing it started outlives it. The
    /// group is signalled only while the child is not reaped: once reaped its pid, and so its group id, may be another
    /// process's.
    fn kill(&mut self) {
        #[cfg(unix)]
        if matches!(self.0.try_wait(), Ok(None)) {
            // The child was found not reaped just now, and nothing else reaps it (the `Child` is ours alone):
            // running, or a zombie, its pid stays reserved, so its group is still its own, never another's.
            if let Some(pid) = i32::try_from(self.0.id())
                .ok()
                .filter(|pid| *pid > 1)
                .and_then(rustix::process::Pid::from_raw)
            {
                let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
            }
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Spawn for CommandSpawn {
    fn spawn(&self, args: &[String]) -> io::Result<HelperProcess> {
        let mut command = Command::new(&self.program);
        // the server's environment is not the helper's: only the path, home, locale and log filter
        command.env_clear();
        for (name, value) in std::env::vars_os() {
            let kept = name
                .to_str()
                .is_some_and(|name| KEPT_ENV.contains(&name) || name.starts_with("LC_"));
            if kept {
                command.env(name, value);
            }
        }
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // its own process group: a terminal's interrupt reaches the server, which closes the helper's input itself
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("the helper's pipes were not opened"));
        };
        let stderr = child
            .stderr
            .take()
            .map(|stderr| Box::new(stderr) as Box<dyn Read + Send>);
        Ok(HelperProcess {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            stderr,
            child: Box::new(ProcessChild(child)),
        })
    }

    fn program(&self) -> String {
        self.program.clone()
    }
}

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
    child: Option<Box<dyn HelperChild>>,
    /// The current process's output closed.
    ended: bool,
    /// Commands in a row that had no answer in their time.
    timeouts: u32,
    /// Taken as hung: it is killed and started again.
    hung: bool,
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
    connects: u32,
    last_frame: Option<Instant>,
    last_error: Option<String>,
    /// The last reason said in a `Disconnected`, so one not changing is said once.
    said_down: Option<String>,
    log: VecDeque<String>,
    log_second: Option<(Instant, u32)>,
    spawns: u32,
}

struct Shared {
    launch: HelperLaunch,
    options: ConnectOptions,
    state: Mutex<State>,
    /// The queue of the writer thread that owns the helper's standard input: a write that blocks holds no lock.
    writer: Mutex<Option<SyncSender<String>>>,
    answered: Condvar,
    events: Mutex<VecDeque<MeshEvent>>,
    arrived: Condvar,
    stop: AtomicBool,
}

/// A radio reached through its helper. See the module notes.
pub struct HelperNetwork {
    shared: Arc<Shared>,
    supervisor: Mutex<Option<JoinHandle<()>>>,
}

impl HelperNetwork {
    /// Starts the helper `launch` names, in the background, and again after each end.
    pub fn start(launch: HelperLaunch, options: ConnectOptions) -> HelperNetwork {
        let shared = Arc::new(Shared {
            launch,
            options,
            state: Mutex::new(State {
                next_id: 1,
                ..State::default()
            }),
            writer: Mutex::new(None),
            answered: Condvar::new(),
            events: Mutex::new(VecDeque::new()),
            arrived: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let running = Arc::clone(&shared);
        let supervisor = std::thread::Builder::new()
            .name("moqui-mesh-helper".to_string())
            .spawn(move || supervise(&running))
            .map_err(|error| tracing::error!("Mesh helper: its supervisor did not start: {error}"))
            .ok();
        HelperNetwork {
            shared,
            supervisor: Mutex::new(supervisor),
        }
    }

    /// Stops the helper: its input closed, killed after [`STOP_GRACE`]; nothing starts it again.
    pub fn close(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.answered.notify_all();
        self.shared.arrived.notify_all();
        stop_process(&self.shared, STOP_GRACE);
        let handle = lock(&self.supervisor).take();
        if let Some(handle) = handle {
            if handle.thread().id() != std::thread::current().id() {
                let _ = handle.join();
            }
        }
    }

    /// The radio's state as the helper last said it.
    pub fn status(&self) -> HelperStatus {
        lock(&self.shared.state).status.clone()
    }

    /// The helper's last log lines, oldest first.
    pub fn log_tail(&self) -> Vec<String> {
        lock(&self.shared.state).log.iter().cloned().collect()
    }

    /// How many times the helper was started (for a test of the restart).
    pub fn spawns(&self) -> u32 {
        lock(&self.shared.state).spawns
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

    /// A key the node list puts on `address`: unless a `pkc` message put it somewhere, and refused when the list puts
    /// it on another node too.
    fn list_key(&mut self, key: &str, address: &str) {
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
            tracing::warn!("Mesh helper ({}): an event was dropped, unread", self.launch.link);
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
            .and_then(|line| match lock(&self.writer).as_ref() {
                Some(queue) => queue.try_send(line).map_err(|error| match error {
                    // the helper does not read its input: as a command with no answer
                    TrySendError::Full(_) => MeshError::Timeout,
                    TrySendError::Disconnected(_) => MeshError::NotConnected,
                }),
                None => Err(MeshError::NotConnected),
            });
        if let Err(error) = written {
            let mut state = lock(&self.state);
            state.waiting.remove(&id);
            state.sends.remove(&id);
            if error == MeshError::Timeout {
                tracing::warn!(
                    "Mesh helper ({}): its input is full; it is not reading",
                    self.launch.link
                );
                self.no_answer(&mut state);
            }
            return Err(error);
        }
        Ok(id)
    }

    /// A command with no answer in its time: past [`HUNG_TIMEOUTS`] in a row the helper is taken as hung.
    fn no_answer(&self, state: &mut State) {
        state.timeouts += 1;
        if state.timeouts >= HUNG_TIMEOUTS && !state.hung {
            state.hung = true;
            self.answered.notify_all();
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
                    state.timeouts = 0;
                }
                return answer;
            }
            if !state.waiting.contains_key(&id) {
                return Err(MeshError::NotConnected);
            }
            let now = Instant::now();
            if now >= deadline || self.stop.load(Ordering::SeqCst) {
                // a late answer is dropped
                state.waiting.remove(&id);
                if !self.stop.load(Ordering::SeqCst) {
                    self.no_answer(&mut state);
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

    /// A log line of the helper's standard error: kept, and to `tracing` within [`LOG_RATE`] a second.
    fn log_line(&self, line: &str) {
        let mut cut = line.trim_end().to_string();
        if cut.len() > LOG_LINE_MAX {
            let mut at = LOG_LINE_MAX;
            while !cut.is_char_boundary(at) {
                at -= 1;
            }
            cut.truncate(at);
        }
        let mut state = lock(&self.state);
        let now = Instant::now();
        let second = match state.log_second {
            Some((since, count)) if now.duration_since(since) < Duration::from_secs(1) => (since, count + 1),
            _ => (now, 1),
        };
        state.log_second = Some(second);
        if second.1 <= LOG_RATE {
            tracing::info!("Mesh helper ({}): {cut}", self.launch.link);
        }
        if state.log.len() >= LOG_LINES {
            state.log.pop_front();
        }
        state.log.push_back(cut);
    }

    /// A line the helper wrote.
    fn dispatch(&self, line: FromHelper) {
        let mut state = lock(&self.state);
        state.last_frame = Some(Instant::now());
        // any line answering a command, late or a delivery, shows the helper alive: a slow one is not taken as hung
        if line.request_id().is_some() {
            state.timeouts = 0;
        }
        // a helper sends no event before it answered the hello: one that does is not believed
        if !state.hello_done && line.request_id().is_none() {
            tracing::debug!(
                "Mesh helper ({}): an event before its hello dropped ({})",
                self.launch.link,
                line.type_name()
            );
            return;
        }
        match line {
            FromHelper::Delivery(delivery) => {
                let Some(sent) = state.sends.remove(&delivery.id) else {
                    tracing::debug!("Mesh helper ({}): a delivery for no send of ours", self.launch.link);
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
                            // said once its details are read ([`supervise`])
                            state.up_pending = Some(identity);
                            drop(state);
                            self.answered.notify_all();
                        }
                        None => tracing::warn!("Mesh helper ({}): its link came up with no identity", self.launch.link),
                    }
                } else {
                    let reason = link.reason.unwrap_or_else(|| "the radio's link is down".to_string());
                    state.connected = false;
                    state.up_pending = None;
                    self.say_down(&mut state, &reason);
                }
            }
            FromHelper::Error(error) if error.id.is_none() => {
                tracing::warn!("Mesh helper ({}): {}: {}", self.launch.link, error.code, error.message);
            }
            FromHelper::Unknown { type_name, .. } => {
                tracing::debug!(
                    "Mesh helper ({}): a line of type {type_name} passed over",
                    self.launch.link
                );
            }
            answer => {
                let Some(id) = answer.request_id() else { return };
                let traits = self.launch.traits;
                let Some(waiter) = state.waiting.get_mut(&id) else {
                    tracing::debug!("Mesh helper ({}): a late answer to {id} dropped", self.launch.link);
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

    /// A message received: direct (with its sender's key only when `pkc`), or on a channel.
    fn message(&self, message: proto::Message) {
        let Some(from) = number_of(&message.from) else {
            tracing::debug!("Mesh helper ({}): a message from an address not read", self.launch.link);
            return;
        };
        let sent_at = message
            .sent_at
            .or(message.received_at)
            .and_then(|secs| u32::try_from(secs).ok())
            .unwrap_or_else(now_secs);
        match message.channel {
            Some(channel) => self.push(MeshEvent::Channel {
                channel: match channel {
                    proto::ChannelRef::Index(index) => ChannelRef::Slot(u8::try_from(index).unwrap_or(u8::MAX)),
                    proto::ChannelRef::Name(name) => ChannelRef::Group(name),
                },
                from: Some(from),
                sent_at,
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
                    text: message.text,
                    hops: message.hops,
                    snr: message.snr,
                });
            }
        }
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

/// Stops the current process: its input closed (the writer's queue dropped), killed after `grace` (a hung one at once).
/// A writer blocked on a full pipe ends when the kill closes it, so this does not wait past `grace` but for the kill's
/// own reaping: a helper stuck in uninterruptible sleep (D state, a wedged USB driver) is reaped only once the kernel lets
/// it go, and a descendant that left its process group (`setsid`) is not killed with it.
fn stop_process(shared: &Shared, grace: Duration) {
    *lock(&shared.writer) = None;
    let mut child = lock(&shared.state).child.take();
    let Some(child) = child.as_mut() else { return };
    let until = Instant::now() + grace;
    while Instant::now() < until {
        if child.try_exit().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if !grace.is_zero() {
        tracing::warn!(
            "Mesh helper ({}): it did not end {} seconds after its input closed; killing it",
            shared.launch.link,
            grace.as_secs()
        );
    }
    child.kill();
}

/// Waits `wait` unless stopped.
fn pause(shared: &Shared, wait: Duration) {
    let until = Instant::now() + wait;
    while Instant::now() < until && !shared.stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20).min(until.saturating_duration_since(Instant::now())));
    }
}

/// Starts the helper, and again with backoff after each end, until stopped.
fn supervise(shared: &Arc<Shared>) {
    let mut backoff = shared.options.backoff_min;
    while !shared.stop.load(Ordering::SeqCst) {
        let started = Instant::now();
        let refused = run_once(shared);
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        if started.elapsed() >= RUN_LASTED {
            backoff = shared.options.backoff_min;
        }
        // a helper refused at its hello waits the longest: starting it again changes nothing until it is replaced
        let wait = if refused { shared.options.backoff_max } else { backoff };
        pause(shared, wait);
        backoff = (backoff * 2).min(shared.options.backoff_max);
    }
    stop_process(shared, STOP_GRACE);
}

/// One run of the helper: started, its hello, then its link watched until its output closes. True when it was
/// refused at its hello.
fn run_once(shared: &Arc<Shared>) -> bool {
    let launch = &shared.launch;
    // made again at each start: a TCP host resolved and checked again
    let args = match (launch.args)() {
        Ok(args) => args,
        Err(reason) => {
            tracing::warn!("Mesh helper ({}): not started: {reason}", launch.link);
            let mut state = lock(&shared.state);
            shared.say_down(&mut state, &reason);
            return false;
        }
    };
    let process = match launch.spawn.spawn(&args) {
        Ok(process) => process,
        Err(error) => {
            let mut state = lock(&shared.state);
            let reason = if error.kind() == io::ErrorKind::NotFound {
                state.status.not_installed = true;
                tracing::warn!(
                    "Mesh helper ({}): {} was not found: {NOT_INSTALLED} (cargo install --git https://github.com/moqui/mr-gpl-helper)",
                    launch.link,
                    launch.spawn.program()
                );
                format!("{NOT_INSTALLED}: {} was not found", launch.spawn.program())
            } else {
                tracing::warn!("Mesh helper ({}): it did not start: {error}", launch.link);
                format!("the helper did not start: {error}")
            };
            shared.say_down(&mut state, &reason);
            return false;
        }
    };
    let HelperProcess {
        stdin,
        stdout,
        stderr,
        child,
    } = process;
    {
        let mut state = lock(&shared.state);
        state.spawns += 1;
        state.status.not_installed = false;
        state.child = Some(child);
        state.ended = false;
        state.hello_done = false;
        state.timeouts = 0;
        state.hung = false;
    }
    // the writer thread owns the helper's input: it ends when its queue is dropped, or the pipe is closed by a kill
    let (queue, lines) = sync_channel::<String>(WRITE_QUEUE);
    let writer = {
        let link = launch.link.clone();
        std::thread::Builder::new()
            .name("moqui-mesh-helper-in".to_string())
            .spawn(move || {
                let mut stdin = stdin;
                for line in lines {
                    if let Err(error) = write_line(&mut stdin, &line) {
                        tracing::debug!("Mesh helper ({link}): its input closed: {error}");
                        return;
                    }
                }
            })
    };
    if let Err(error) = writer {
        tracing::error!("Mesh helper ({}): its writer did not start: {error}", launch.link);
        stop_process(shared, Duration::ZERO);
        return false;
    }
    *lock(&shared.writer) = Some(queue);
    let reader = {
        let shared = Arc::clone(shared);
        std::thread::Builder::new()
            .name("moqui-mesh-helper-out".to_string())
            .spawn(move || read_output(&shared, stdout))
    };
    if let Err(error) = reader {
        tracing::error!("Mesh helper ({}): its reader did not start: {error}", launch.link);
        stop_process(shared, Duration::ZERO);
        return false;
    }
    if let Some(stderr) = stderr {
        let shared = Arc::clone(shared);
        let _ = std::thread::Builder::new()
            .name("moqui-mesh-helper-log".to_string())
            .spawn(move || read_log(&shared, stderr));
    }
    // why it ended, when this side ended it
    let mut ended_why: Option<String> = None;
    let refused = match hello(shared) {
        Ok(()) => {
            ended_why = watch(shared);
            false
        }
        Err(Some(refusal)) => {
            let reason = match &refusal {
                Refusal::Version(text) => format!("the helper speaks another protocol version: {text}"),
                Refusal::Network(network) => {
                    format!("the helper drives {network}, not {}", launch.network)
                }
            };
            tracing::error!("Mesh helper ({}): refused: {reason}", launch.link);
            let mut state = lock(&shared.state);
            state.status.refused = Some(refusal);
            shared.say_down(&mut state, &reason);
            drop(state);
            stop_process(shared, STOP_GRACE);
            true
        }
        Err(None) => {
            if !lock(&shared.state).ended {
                ended_why = Some("the helper did not answer its hello".to_string());
            }
            false
        }
    };
    // a helper that stopped answering is killed at once, not given the grace to end by itself
    let grace = if ended_why.is_some() {
        Duration::ZERO
    } else {
        STOP_GRACE
    };
    // its output closed (or it was refused): the link is lost
    let exit = {
        *lock(&shared.writer) = None;
        let mut state = lock(&shared.state);
        state.hello_done = false;
        state.up_pending = None;
        shared.fail_waiting(&mut state);
        state.sends.clear();
        state.child.as_mut().and_then(|child| child.try_exit())
    };
    stop_process(shared, grace);
    if !refused && !shared.stop.load(Ordering::SeqCst) {
        let reason = match (ended_why, exit) {
            (Some(why), _) => format!("{why}: killed and started again"),
            (None, Some(Some(2))) => "the helper ended: it speaks another protocol version (exit 2)".to_string(),
            (None, Some(Some(code))) => format!("the helper ended (exit {code})"),
            (None, _) => "the helper ended".to_string(),
        };
        tracing::warn!("Mesh helper ({}): {reason}; started again with backoff", launch.link);
        let mut state = lock(&shared.state);
        state.connected = false;
        state.said_down = None;
        shared.say_down(&mut state, &reason);
    }
    refused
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
            tracing::warn!("Mesh helper ({}): no answer to its hello: {error}", shared.launch.link);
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
        "Mesh helper ({}): {} {} speaks protocol {} for {}",
        shared.launch.link,
        hello.helper,
        hello.helper_version,
        hello.protocol,
        hello.network
    );
    let mut state = lock(&shared.state);
    state.hello_done = true;
    state.status.refused = None;
    state.status.helper = Some((hello.helper.clone(), hello.helper_version.clone()));
    state.status.limits = hello.limits.clone();
    if let Some(identity) = hello.identity {
        state.identity = Some(identity.clone());
        state.up_pending = Some(identity);
    }
    Ok(())
}

/// The link watched until the helper's output closes, or it is taken as hung (why, then): a link that came up said
/// once its status, channels and nodes are read; the status read again each `keepalive`.
fn watch(shared: &Shared) -> Option<String> {
    let mut status_read = Instant::now();
    loop {
        let pending = {
            let mut state = lock(&shared.state);
            loop {
                if state.ended || shared.stop.load(Ordering::SeqCst) {
                    return None;
                }
                if state.hung {
                    tracing::warn!(
                        "Mesh helper ({}): {HUNG_TIMEOUTS} commands in a row had no answer; it is taken as hung",
                        shared.launch.link
                    );
                    return Some(format!(
                        "the helper stopped answering ({HUNG_TIMEOUTS} commands in a row had no answer in their time)"
                    ));
                }
                if let Some(identity) = state.up_pending.take() {
                    break Some(identity);
                }
                let keepalive_due = state.connected
                    && shared
                        .options
                        .keepalive
                        .is_some_and(|every| status_read.elapsed() >= every);
                if keepalive_due {
                    break None;
                }
                state = shared
                    .answered
                    .wait_timeout(state, Duration::from_millis(200))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        };
        status_read = Instant::now();
        let Some(identity) = pending else {
            if let Err(error) = refresh_status(shared) {
                tracing::debug!("Mesh helper ({}): its status was not read: {error}", shared.launch.link);
            }
            continue;
        };
        // what the session reads at once at a connect: the region and preset, the channels and the nodes
        if let Err(error) = refresh_status(shared) {
            tracing::warn!(
                "Mesh helper ({}): the radio's status was not read: {error}",
                shared.launch.link
            );
        }
        match shared.request(proto::Command::ListChannels, shared.options.command_timeout) {
            Ok(FromHelper::Channels(answer)) => lock(&shared.state).status.channels = answer.channels,
            Ok(_) => {}
            Err(error) => tracing::warn!(
                "Mesh helper ({}): its channels were not read: {error}",
                shared.launch.link
            ),
        }
        if let Err(error) = refresh_contacts(shared) {
            tracing::warn!("Mesh helper ({}): its nodes were not read: {error}", shared.launch.link);
        }
        let mut state = lock(&shared.state);
        if state.ended || state.hung {
            continue;
        }
        state.connected = true;
        state.connects += 1;
        state.last_error = None;
        state.said_down = None;
        drop(state);
        shared.push(MeshEvent::Connected {
            identity: identity_of(&identity),
        });
    }
}

/// The helper's output, a bounded line at a time, each dispatched; its end marks the process ended.
fn read_output(shared: &Shared, stdout: Box<dyn Read + Send>) {
    let mut reader = BufReader::new(stdout);
    loop {
        match read_line(&mut reader) {
            Ok(ReadLine::Line(line)) => match FromHelper::decode(&line) {
                Ok(read) => shared.dispatch(read),
                Err(error) => tracing::warn!("Mesh helper ({}): a line dropped: {error}", shared.launch.link),
            },
            Ok(ReadLine::TooLong(len)) => {
                tracing::warn!("Mesh helper ({}): a line of {len} bytes dropped", shared.launch.link)
            }
            Ok(ReadLine::NotUtf8) => tracing::warn!("Mesh helper ({}): a line not UTF-8 dropped", shared.launch.link),
            Ok(ReadLine::Eof) | Err(_) => break,
        }
    }
    lock(&shared.state).ended = true;
    shared.answered.notify_all();
}

/// The helper's standard error, its log.
fn read_log(shared: &Shared, stderr: Box<dyn Read + Send>) {
    let mut reader = BufReader::new(stderr);
    loop {
        match read_line(&mut reader) {
            Ok(ReadLine::Line(line)) => shared.log_line(&line),
            Ok(ReadLine::TooLong(_) | ReadLine::NotUtf8) => shared.log_line("(a log line not read)"),
            Ok(ReadLine::Eof) | Err(_) => return,
        }
    }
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
                events.is_empty() && !self.shared.stop.load(Ordering::SeqCst)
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
