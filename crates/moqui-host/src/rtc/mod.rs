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

//! The call media node (plans/archive/Comms-Framework.md §6.2, §6.5): the UDP media socket and one driver thread that owns it
//! and the [`moqui_rtc::Sfu`]. On while `media-server@enabled` is true (plans/archive/Runtime-Config.md §3.2), on `media-server@port`. The socket binds
//! `media-server@host` (127.0.0.1 by default) and advertises `media-server@public-address` (the bound address by default; a node
//! behind 1:1 NAT names its public one) as its ICE candidate.
//!
//! The listener registry starts and stops it while the server runs ([`MediaNode`], `listeners/media.rs`,
//! plans/archive/Runtime-Config.md RC8). Its driver's command channel is the process's one ([`command`]), so a node starts only
//! once the one before it has stopped, and a stop clears the channel only while it is its own. An ICE-TCP port that did
//! not bind is opened by a later pass on the running node (RC11-c): a start for the same settings takes the node over
//! (counted in its runs, as TURN's server), binds the port and tells the driver ([`Command::Tcp`]), so the calls go on
//! and the legs that join from then on are offered it. A stop takes no new call
//! (the node registers draining), keeps the calls on it through the grace, then closes the media port and its ICE-TCP
//! port, removes the node's row and ends its calls as a lost media node's end (`expire#Calls`), so their participants are
//! told. The embedded TURN server is a listener of its own ([`turn`], `listeners/turn.rs`): the node reads its URLs from
//! [`TurnSlot`] at each registration and in its advert, and TURN tells it when they change.
//!
//! The driver takes commands from a bounded channel: the signaling frames of the legs whose media is here (from
//! `notws/rtc.rs` on this node or another, by the `rtc-signal` cluster topic) and the control messages of the call
//! services (`send#MediaControl`). It runs no business logic: who may join was checked by `bind#Connection` on the
//! signaling node, and each frame carries the connection generation the SFU fences with. Replies go back to the socket
//! that sent the frame, on this node or by `rtc-signal` to its node. While the socket is up, the node registers itself
//! every 20 seconds (`register#MediaNode`); a call whose node stops registering ends (`expire#Calls`).
//!
//! On an edge node (`moqui_conf__instance__node_role=front_edge`, plans/archive/Edge-Node.md §5.4, E7) the media node is its local node's: it registers
//! no row of its own, since it has no call state. Its media address and TURN URLs go in its link Hello
//! (`moqui_core::edge::media::set_advert`), and the local node keeps its `CallMediaNode` row from the link. Its frames,
//! replies and controls go over the link (`moqui_core::edge::signal`), its media events and captions' services are
//! delegated to the local node, and its recordings' segments are queued there (`recorder.rs`).
//!
//! An all-in-one node (`moqui_conf__instance__node_role=all-in-one`, plans/archive/Edge-Node.md §10, E12) is both: it registers its own row for its
//! own calls and advertises its media node to its paired node. The driver keys a paired node's rooms by node and call
//! (`moqui_core::edge::media::room_key`, from the link's stamp on each message), so the two databases' call ids never
//! meet; the room's work (media events, captions, recordings) goes to the room's owner.
//!
//! Cascading media nodes (W7, `media-server@cascade-enabled`): a leg's media may be on another node than the call's (a leg node,
//! the node of its signaling socket). The leg node's SFU links the room to the call's node (its origin) with a relay
//! link on the two nodes' media sockets, negotiated by `rtc-signal` messages of kind `relay`; the room's notices and
//! relayed frames go between them as `roomFrame` (`driver.rs`). A leg node that stops ends only its legs
//! (`expire#Calls`).
//!
//! The voices of people in a place ([`place_voices`]) are no calls: they have an engine and a thread of their own beside the
//! driver, on the same socket, and nothing here writes a row of them.

pub(crate) mod agent;
pub(crate) mod captions;
mod driver;
pub(crate) mod follow;
mod ink;
mod leads;
pub(crate) mod media;
pub(crate) mod place_voices;
pub(crate) mod recorder;
pub(crate) mod stop;
mod tcp;
pub(crate) mod transport;
pub(crate) mod turn;
pub(crate) mod voice;
pub(crate) mod watch;
// the built-in speech worker of `calls/agent@url` `local:` (plans/archive/Machine-Learning.md §2.7), on the llm
// facade's speech
#[cfg(feature = "llm")]
pub(crate) mod worker;
#[cfg(not(feature = "llm"))]
#[path = "worker_off.rs"]
pub(crate) mod worker;
// the edge wizard's TURN check, which only the edge link calls
#[cfg(feature = "edge")]
pub(crate) mod turn_probe;
// Its TURN client comes with the rtc feature, since a feature cannot ask for rtc and edge both; with no edge link it is
// linked and unused.
#[cfg(not(feature = "edge"))]
use turn_client_proto as _;

use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use serde_json::Value as Json;

pub(crate) use driver::Route;
use place_voices::PlaceVoices;

/// Commands waiting for the driver; past this a frame is refused with `overloaded`.
const COMMAND_QUEUE: usize = 4_096;
/// How often the node registers itself.
const REGISTER_EVERY: Duration = Duration::from_secs(20);
const REGISTER_SERVICE: &str = "org.moqui.call.CallServices.register#MediaNode";

/// Something for the driver.
pub(crate) enum Command {
    /// A signaling frame of a leg, from the socket at `route`. `origin` is the call's media node: another node's when
    /// the leg's media is on this one as a leg node (W7).
    Frame {
        route: Route,
        room: String,
        leg: String,
        generation: u64,
        origin: String,
        frame: Json,
    },
    /// A message of the SFU of the node `from` about the room's relay link (W7).
    Relay {
        room: String,
        from: String,
        message: Box<moqui_rtc::RelayMessage>,
    },
    /// The room here relays to `origin`, the call's node (W7): a phone leg's media is on this node.
    Link {
        room: String,
        origin: String,
    },
    /// A frame for the room's legs from another node of the room (W7): a relayed `mute`, a `participant`, a notice
    /// (kept here as `notice` says) or the captions' lines. Not sent back to `from`.
    RoomFrame {
        room: String,
        from: String,
        except: Option<String>,
        frame: Json,
        notice: Option<(NoticeKind, bool)>,
    },
    /// The call services closed a leg or the call.
    CloseLeg {
        room: String,
        leg: String,
    },
    CloseRoom {
        room: String,
    },
    /// A keyframe of every video track published in the room, asked of the browsers: the recorder waits for one to
    /// start a file (`recorder.rs`).
    Keyframes {
        room: String,
    },
    /// ICE-TCP opened (`Shared::open_missing`, at the start or by a later pass, plans/archive/Runtime-Config.md RC11-c): the
    /// legs that join from now on are offered `addr`, and the driver takes the datagrams of its connections
    /// (`frames`), whose writing halves are `streams`.
    Tcp {
        addr: SocketAddr,
        streams: tcp::Streams,
        frames: std::sync::mpsc::Receiver<tcp::Frame>,
    },
    /// A consumer attaching or an injected leg (`media.rs`).
    Media(media::MediaCommand),
    /// A frame for every leg of a room, from the room's own work on this node (captions).
    ToRoom {
        room: String,
        frame: Json,
    },
    /// Whether guests get the Assist presenter's video in a room (plans/archive/Assist-Presenter.md §2.10).
    PresenterGuests {
        room: String,
        guests: bool,
    },
    /// The call engine's committed stage, for every local leg and the SFU forwarding gate.
    Stage {
        room: String,
        frame: Json,
    },
    /// A notice (an `rtc` frame) for every leg of a room now. With `keep`, the room's notice of that kind: each leg
    /// that joins later gets it right after its `joined`, with the room's other kinds, until a notice of the same kind
    /// without `keep` (the recording stopped, captions off) takes it down.
    RoomNotice {
        room: String,
        kind: NoticeKind,
        frame: Json,
        keep: bool,
    },
    Stop,
}

/// Whether `stage` takes follow frames from its presenter: a follow stage, or the Assist presenter's (kind `browser`),
/// whose call tab sends its content tab's screens (plans/archive/Assist-Presenter.md §2.4).
pub(crate) fn follows_frames(stage: &Json) -> bool {
    stage["kind"] == "follow" || stage["kind"] == "browser"
}

/// What a room's notice is about. A room keeps one notice of each kind, and a joining leg gets them in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum NoticeKind {
    /// The `recording` frame (`recorder.rs`, W5).
    Recording,
    /// The `captions` frame (`captions.rs`, W6).
    Captions,
    /// The `presenter` frame of the Assist presenter (plans/archive/Assist-Presenter.md §2.10).
    Presenter,
    /// The `assistLook` frame `looks`: the shared screens Assist looked at in the call (CallAssistLook.js).
    AssistLooks,
}

impl NoticeKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            NoticeKind::Recording => "recording",
            NoticeKind::Captions => "captions",
            NoticeKind::Presenter => "presenter",
            NoticeKind::AssistLooks => "assistLooks",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "recording" => Some(NoticeKind::Recording),
            "captions" => Some(NoticeKind::Captions),
            "presenter" => Some(NoticeKind::Presenter),
            "assistLooks" => Some(NoticeKind::AssistLooks),
            _ => None,
        }
    }
}

/// The driver's command channel while a media node runs, with that node's generation: a stop clears it only while it is
/// its own, so nothing talks to a stopped driver and a node's late stop never clears the next node's.
fn media() -> &'static Mutex<Option<Channel>> {
    static MEDIA: Mutex<Option<Channel>> = Mutex::new(None);
    &MEDIA
}

/// A media node's generation and its driver's channel.
type Channel = (u64, SyncSender<Command>);

/// Taken by each unit test that sets the process's driver channel ([`media`]), so two never share it.
#[cfg(test)]
pub(crate) static CHANNEL_TESTS: Mutex<()> = Mutex::new(());

/// The next number of a media node or TURN server, each start's own.
pub(crate) fn next_generation() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The driver's channel, while a media node runs.
fn sender() -> Option<SyncSender<Command>> {
    lock(media()).as_ref().map(|(_, sender)| sender.clone())
}

/// Hands a command to this node's driver. Err `noMedia` when this node holds no media, `overloaded` when the driver
/// is behind.
pub(crate) fn command(command: Command) -> Result<(), &'static str> {
    let sender = sender().ok_or("noMedia")?;
    match sender.try_send(command) {
        Ok(()) => Ok(()),
        Err(TrySendError::Full(_)) => Err("overloaded"),
        Err(TrySendError::Disconnected(_)) => Err("noMedia"),
    }
}

/// A command that must not be dropped (a recording's notice to its legs): when the queue is full it waits for room, up to
/// `wait`, instead of answering `overloaded` at once.
pub(crate) fn command_waiting(mut command: Command, wait: Duration) -> Result<(), &'static str> {
    let sender = sender().ok_or("noMedia")?;
    let until = std::time::Instant::now() + wait;
    loop {
        match sender.try_send(command) {
            Ok(()) => return Ok(()),
            Err(TrySendError::Disconnected(_)) => return Err("noMedia"),
            Err(TrySendError::Full(back)) => {
                if std::time::Instant::now() >= until {
                    return Err("overloaded");
                }
                command = back;
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// This node's id for calls: its cluster instance id.
pub(crate) fn own_node(factory: &ExecutionContextFactory) -> String {
    moqui_core::cluster::instance_id(factory).unwrap_or_else(|| "local".to_string())
}

/// Call media as it runs now, per factory: what `Server::rtc_address`, the SIP engine's and TURN's settings and the
/// listener rows read (plans/archive/Runtime-Config.md RC8). Set by a start, cleared as its stop begins.
#[derive(Default)]
pub(crate) struct MediaSlot(Mutex<Option<MediaNow>>);

/// A running media node, as [`MediaSlot`] holds it.
#[derive(Clone)]
pub(crate) struct MediaNow {
    generation: u64,
    /// The media socket's bound address.
    pub(crate) bound: SocketAddr,
    /// The address it is advertised at.
    pub(crate) public: SocketAddr,
    /// What its node registers with and is told of TURN through.
    shared: Arc<Shared>,
}

/// Call media of `factory` as it runs now: none while it is off, or stopping.
pub(crate) fn running(factory: &ExecutionContextFactory) -> Option<MediaNow> {
    lock(&factory.extension(|_| MediaSlot::default()).0).clone()
}

/// The media socket's bound address while call media runs, for `Server::rtc_address`.
pub(crate) fn address(factory: &ExecutionContextFactory) -> Option<SocketAddr> {
    running(factory).map(|now| now.bound)
}

/// The embedded TURN server as it runs now, per factory (plans/archive/Runtime-Config.md RC8): its URLs, which the media node
/// registers and advertises, and the server, which the driver revokes a leaving leg's credential on.
#[derive(Default)]
pub(crate) struct TurnSlot(Mutex<Option<TurnNow>>);

struct TurnNow {
    generation: u64,
    node: Weak<turn::TurnNode>,
    urls: Vec<String>,
}

/// The URLs of `factory`'s TURN server while it runs, else none.
pub(crate) fn turn_urls(factory: &ExecutionContextFactory) -> Vec<String> {
    lock(&factory.extension(|_| TurnSlot::default()).0)
        .as_ref()
        .map(|now| now.urls.clone())
        .unwrap_or_default()
}

/// The generation of `factory`'s TURN server while it runs, else 0: a new server's is new, also when its URLs are the
/// same (a live `media-server/turn-server@auth-secret` change starts one), so an edge node's up connections tell their
/// local nodes its pairing secrets again (plans/archive/Runtime-Config.md RC11-b).
#[cfg(feature = "edge")]
pub(crate) fn turn_generation(factory: &ExecutionContextFactory) -> u64 {
    lock(&factory.extension(|_| TurnSlot::default()).0)
        .as_ref()
        .map_or(0, |now| now.generation)
}

/// The UDP listener's address of `factory`'s TURN server while it runs, else its first stream listener's, for
/// `Server::turn_address`.
pub(crate) fn turn_address(factory: &ExecutionContextFactory) -> Option<SocketAddr> {
    let node = lock(&factory.extension(|_| TurnSlot::default()).0)
        .as_ref()
        .and_then(|now| now.node.upgrade())?;
    let bound = node.bound();
    bound.udp.or(bound.tcp).or(bound.tls).or(bound.tls443)
}

/// TURN started, or opened more listeners: `node` with `urls` is the one registered and advertised from now on.
pub(crate) fn set_turn(factory: &ExecutionContextFactory, node: &Arc<turn::TurnNode>, urls: Vec<String>) {
    *lock(&factory.extension(|_| TurnSlot::default()).0) = Some(TurnNow {
        generation: node.generation,
        node: Arc::downgrade(node),
        urls,
    });
    turn_changed(factory);
}

/// TURN server `generation` stops: its URLs are no longer registered or advertised, unless a newer one took its place.
pub(crate) fn clear_turn(factory: &ExecutionContextFactory, generation: u64) {
    {
        let slot = factory.extension(|_| TurnSlot::default());
        let mut now = lock(&slot.0);
        if now.as_ref().is_some_and(|now| now.generation != generation) {
            return;
        }
        *now = None;
    }
    turn_changed(factory);
}

/// The voices of places on `factory`'s call media, while it runs.
pub(crate) fn voices(factory: &ExecutionContextFactory) -> Option<Arc<PlaceVoices>> {
    running(factory).map(|now| Arc::clone(&now.shared.voices))
}

/// What the thread of the voices says, to the pages' sockets and the rooms.
fn teller(factory: &Arc<ExecutionContextFactory>) -> place_voices::Tell {
    let factory = Arc::downgrade(factory);
    Box::new(move |told| match told {
        place_voices::Told::Page { socket, frame } => crate::notws::push_to_socket(socket, frame.to_string()),
        place_voices::Told::Line { line, is_up } => {
            if let Some(factory) = factory.upgrade() {
                crate::notws::voice_line(&factory, line, is_up);
            }
            true
        }
    })
}

/// Revoke `leg`'s TURN credential on `factory`'s TURN server, while one runs.
pub(crate) fn revoke_turn(factory: &ExecutionContextFactory, leg: &str) {
    let node = lock(&factory.extension(|_| TurnSlot::default()).0)
        .as_ref()
        .and_then(|now| now.node.upgrade());
    if let Some(node) = node {
        node.revoke(leg);
    }
}

/// What TURN's URLs are now, told to the running media node when they changed since it was last told (and the first
/// time): its advert on a node that takes links carries them, and it registers again at once. TURN's entry calls this
/// after each pass, right after call media's.
pub(crate) fn turn_changed(factory: &ExecutionContextFactory) {
    let Some(media) = running(factory) else {
        return;
    };
    let urls = turn_urls(factory);
    {
        let mut told = lock(&media.shared.told_turn);
        if told.as_ref() == Some(&urls) {
            return;
        }
        *told = Some(urls.clone());
    }
    if let Some(started) = media.shared.advertised {
        let advert = moqui_core::edge::media::advert(factory).filter(|advert| advert.started_ms == started);
        if let Some(mut advert) = advert {
            advert.turn_urls = urls;
            moqui_core::edge::media::set_advert(factory, Some(advert));
        }
    }
    media.shared.nudge.poke();
}

/// A wake-up for the media node's registration: a poke ends its wait at once.
#[derive(Default)]
struct Nudge {
    count: Mutex<u64>,
    changed: Condvar,
}

impl Nudge {
    fn poke(&self) {
        *lock(&self.count) += 1;
        self.changed.notify_all();
    }

    /// The pokes so far.
    fn count(&self) -> u64 {
        *lock(&self.count)
    }

    /// Wait up to `wait` for a poke after `seen`; the pokes so far.
    fn wait(&self, seen: u64, wait: Duration) -> u64 {
        let deadline = std::time::Instant::now().checked_add(wait);
        let mut count = lock(&self.count);
        while *count == seen {
            let left = deadline.map_or(wait, |deadline| {
                deadline.saturating_duration_since(std::time::Instant::now())
            });
            if left.is_zero() {
                break;
            }
            count = moqui_lib::sync::wait_timeout(&self.changed, count, left).0;
        }
        *count
    }
}

/// What a media node (its engine: the socket, the driver, ICE-TCP and the registration), its runs and its stop share.
struct Shared {
    generation: u64,
    factory: Weak<ExecutionContextFactory>,
    /// The settings it was started for: a start for the same takes it over ([`Shared::takes_over`]).
    config: MediaConfig,
    /// The media socket's bound address, and the address browsers are told.
    bound: SocketAddr,
    public: SocketAddr,
    /// Ends the driver and the registration (ICE-TCP has a stop of its own, which the node's stop sets too).
    stop: Arc<AtomicBool>,
    /// It takes no new call: it registers draining.
    draining: AtomicBool,
    nudge: Nudge,
    /// TURN's URLs as it was last told them ([`turn_changed`]); none before the first.
    told_turn: Mutex<Option<Vec<String>>>,
    /// On a node that takes links, when the advert it set was made: cleared at its stop only while it is its own.
    advertised: Option<i64>,
    /// It registers its own row (not a dedicated edge node), so its stop ends the calls on it.
    registers: bool,
    /// Its own driver's channel, which ICE-TCP opened later is told on ([`Command::Tcp`]): never the process's lookup
    /// ([`command`]), which in a process of several servers may hold another factory's node.
    commands: SyncSender<Command>,
    /// The writing half of each ICE-TCP connection, which its listener's thread fills and the driver writes through.
    streams: tcp::Streams,
    /// The voices of places, on the same socket and a thread of their own.
    voices: Arc<PlaceVoices>,
    /// The ICE-TCP listener's bound address, from when it opened until the node's stop.
    tcp: Mutex<Option<SocketAddr>>,
    /// The registry's runs that hold it ([`MediaNode`]): a run's stop stops it only while no newer run took it over.
    /// Counted, not read off its `Arc`, which [`MediaSlot`] holds too (plans/archive/Runtime-Config.md RC8-c, RC11-c).
    runs: AtomicUsize,
    threads: Mutex<Option<Threads>>,
}

struct Threads {
    driver: JoinHandle<()>,
    register: Option<JoinHandle<()>>,
    /// ICE-TCP, once it opened and the driver was told of it.
    tcp: Option<TcpThread>,
}

/// ICE-TCP's accept thread and the stop its connections' threads share, its own, so a listener the driver could not be
/// told of stops alone; the node's stop sets it too.
struct TcpThread {
    accept: JoinHandle<()>,
    stop: Arc<AtomicBool>,
}

/// Why ICE-TCP did not open while the node stops.
const TCP_STOPPING: &str = "ICE-TCP did not open: call media is stopping";

impl Shared {
    /// Whether a start for `config` may take this node over to open what it lacks: the same settings, and its stop has
    /// not begun (a stop leaves [`MediaSlot`] before anything else, so a draining node is not found there).
    fn takes_over(&self, config: &MediaConfig) -> bool {
        self.config == *config && !self.draining.load(Ordering::Acquire) && !self.stop.load(Ordering::Acquire)
    }

    /// The runs that hold it now.
    fn runs(&self) -> usize {
        self.runs.load(Ordering::Acquire)
    }

    /// A run lets go of it: the runs that still hold it.
    fn let_go(&self) -> usize {
        self.runs.fetch_sub(1, Ordering::AcqRel).saturating_sub(1)
    }

    /// Open ICE-TCP while its port is set and it is not open, at the start or for a later pass (plans/archive/Runtime-Config.md
    /// RC11-c), all with the threads held: a stop that took them already leaves it closed, and one that comes later
    /// joins its thread. Bound and served, then told to the driver on the node's own channel, so the legs that join from
    /// now on are offered it, and kept as open only once the driver was told; a listener it could not be told of is
    /// stopped and joined, so a later pass tries again. Why it did not open, else none (also when it is not set).
    fn open_missing(&self) -> Option<String> {
        let port = self.config.tcp_port?;
        let mut held = lock(&self.threads);
        let Some(threads) = held.as_mut() else {
            return Some(TCP_STOPPING.to_string());
        };
        if threads.tcp.is_some() {
            return None;
        }
        let listener = match std::net::TcpListener::bind((self.config.bind.ip(), port)) {
            Ok(listener) => listener,
            Err(err) => return Some(format!("media-server@tcp-port {port} did not bind: {err}")),
        };
        let local = listener.local_addr().map_or(port, |at| at.port());
        let stop = Arc::new(AtomicBool::new(false));
        let (accept, frames) = match tcp::start(listener, Arc::clone(&self.streams), Arc::clone(&stop)) {
            Ok(started) => started,
            Err(err) => return Some(format!("ICE-TCP did not start: {err}")),
        };
        let told = Command::Tcp {
            addr: SocketAddr::new(self.public.ip(), local),
            streams: Arc::clone(&self.streams),
            frames,
        };
        // with the threads held: the driver drains its queue without them, and ends only once a stop that took them has
        // begun (or it is gone, and the send fails at once), so this waits only while its queue is full
        if self.commands.send(told).is_err() {
            stop.store(true, Ordering::Release);
            if accept.join().is_err() {
                tracing::error!("Call media's ICE-TCP thread panicked as it stopped");
            }
            return Some(TCP_STOPPING.to_string());
        }
        threads.tcp = Some(TcpThread { accept, stop });
        *lock(&self.tcp) = Some(SocketAddr::new(self.bound.ip(), local));
        None
    }

    /// Leave [`MediaSlot`] while it is this node's: SIP and TURN find no media from now on, nor do the rooms, whose voices
    /// have no grace.
    fn leave_slot(&self) {
        self.voices.close();
        let Some(factory) = self.factory.upgrade() else {
            return;
        };
        let slot = factory.extension(|_| MediaSlot::default());
        let mut now = lock(&slot.0);
        if now.as_ref().is_some_and(|now| now.generation == self.generation) {
            *now = None;
        }
    }

    /// Stop now: the driver, ICE-TCP and the registration end (the media ports are let go and the node's row goes),
    /// the driver's channel and the advert go while they are this node's, and the calls on it end. Once.
    fn finish(&self) {
        let Some(threads) = lock(&self.threads).take() else {
            return;
        };
        self.leave_slot();
        self.stop.store(true, Ordering::Release);
        if let Some(tcp) = &threads.tcp {
            tcp.stop.store(true, Ordering::Release);
        }
        self.nudge.poke();
        {
            let mut channel = lock(media());
            if channel
                .as_ref()
                .is_some_and(|(generation, _)| *generation == self.generation)
            {
                if let Some((_, sender)) = channel.take() {
                    // ends its wait at once; the flag ends it otherwise
                    let _ = sender.try_send(Command::Stop);
                }
            }
        }
        for thread in [
            threads.register,
            threads.tcp.map(|tcp| tcp.accept),
            Some(threads.driver),
        ]
        .into_iter()
        .flatten()
        {
            if thread.join().is_err() {
                tracing::error!("A call media thread panicked as it stopped");
            }
        }
        self.voices.stop();
        *lock(&self.tcp) = None;
        let Some(factory) = self.factory.upgrade() else {
            return;
        };
        if let Some(started) = self.advertised {
            if moqui_core::edge::media::advert(&factory).is_some_and(|advert| advert.started_ms == started) {
                moqui_core::edge::media::set_advert(&factory, None);
            }
        }
        if self.registers {
            end_calls(&factory);
        }
    }
}

/// End the calls on this node's media now that its row is gone, as a lost media node's calls end (`expire#Calls`,
/// `CerMediaNodeLost`), so their participants are told the call ended rather than wait for the next cleanup.
fn end_calls(factory: &Arc<ExecutionContextFactory>) {
    let ran = factory.service_pools().call(|| {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        moqui_core::service::sync(EXPIRE_SERVICE, &std::collections::BTreeMap::new()).map(|_| ())
    });
    if let Err(err) = ran {
        tracing::warn!(
            "Call media stopped, but its calls were not ended now (the next cleanup ends them): {}",
            err.message()
        );
    }
}

/// The calls' cleanup, which ends a stopped media node's calls.
const EXPIRE_SERVICE: &str = "org.moqui.call.CallServices.expire#Calls";

/// How long a media node's stop waits for a SIP engine stopping in the same pass to finish first.
const SIP_FIRST_WAIT: Duration = Duration::from_secs(3);

/// How long a new media node waits for TURN's entry, in the same pass, to tell it TURN's URLs before its first
/// registration ([`turn_changed`]); past this it registers without them.
const FIRST_REGISTER_WAIT: Duration = Duration::from_secs(2);

/// A run of a media node, as the listener registry holds it: the node it started, or took over to open the ICE-TCP port
/// an earlier start of the same settings could not (plans/archive/Runtime-Config.md RC11-c), as TURN takes its server over. Its
/// stop ([`MediaNode::begin_stop`]) keeps the node's calls through the grace on a thread of its own
/// ([`stop::GraceStop`]), unless a newer run holds the node, which goes on with it; dropped, it stops the node at once
/// when it was the node's last run.
pub(crate) struct MediaNode {
    shared: Arc<Shared>,
    stop: stop::GraceStop,
    /// Its stop stopped the node: no newer run held it ([`Shared::runs`]).
    stopped: bool,
    /// It started the node, rather than taking over one that ran.
    pub(crate) fresh: bool,
    /// The media socket's bound address.
    pub(crate) bound: SocketAddr,
    /// The address browsers are told.
    pub(crate) public: SocketAddr,
    /// Why ICE-TCP did not open at this start, when its port is set and it did not.
    pub(crate) tcp_failed: Option<String>,
}

impl MediaNode {
    /// A run that holds `shared` from now on, which it started (`fresh`) or took over.
    fn holding(shared: Arc<Shared>, tcp_failed: Option<String>, fresh: bool) -> Self {
        shared.runs.fetch_add(1, Ordering::AcqRel);
        MediaNode {
            bound: shared.bound,
            public: shared.public,
            shared,
            stop: stop::GraceStop::default(),
            stopped: false,
            fresh,
            tcp_failed,
        }
    }

    /// The node's ICE-TCP listener's bound address, from when it opened until the node's stop.
    pub(crate) fn tcp(&self) -> Option<SocketAddr> {
        *lock(&self.shared.tcp)
    }

    /// Begin to stop, unless a newer run took the node over (it holds it too): that run goes on with it. Else it takes no
    /// new call from now on and SIP and TURN find no media, its calls go on for `grace` (none: at once), then its ports
    /// are let go and its calls end. A second begin with no grace ends the grace now.
    pub(crate) fn begin_stop(&mut self, grace: Option<Duration>) {
        if !self.stopped {
            if self.shared.runs() > 1 {
                return;
            }
            self.stopped = true;
            self.shared.leave_slot();
            self.shared.draining.store(true, Ordering::Release);
            self.shared.nudge.poke();
        }
        let shared = Arc::clone(&self.shared);
        self.stop.begin("moqui-rtc-stop", grace, move || {
            // a SIP engine stopping in the same pass hangs its calls up first: its phone legs are in this media
            crate::sip::wait_stopped(SIP_FIRST_WAIT);
            shared.finish();
        });
    }

    /// What ends the grace now, while its stop stops the node.
    pub(crate) fn end_now_handle(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        self.stopped.then(|| self.stop.end_now_handle())
    }

    /// Wait up to `wait` for its stop to have let its ports go and ended its calls; at once for a run whose stop left
    /// the node to a newer run.
    pub(crate) fn finished(&self, wait: Duration) -> bool {
        !self.stopped || self.stop.finished(wait)
    }
}

/// Dropped, it lets go of the node, and stops it at once when its stop stopped it (the grace ended now) or no other run
/// holds it (the registry's close, a run dropped with no stop); a run whose node a newer run holds stops nothing.
impl Drop for MediaNode {
    fn drop(&mut self) {
        let others = self.shared.let_go();
        if self.stopped || others == 0 {
            let shared = Arc::clone(&self.shared);
            self.stop.end(move || shared.finish());
        }
    }
}

/// The media settings: where to bind, what to advertise.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MediaConfig {
    pub bind: SocketAddr,
    pub public: SocketAddr,
    /// The ICE-TCP port (`media-server@tcp-port`), on the same addresses.
    pub tcp_port: Option<u16>,
}

/// The media settings from `property` (a selector's value), `None` while `media-server@enabled` is not true.
///
/// # Errors
///
/// Why call media cannot start: a setting that does not parse (an empty port is a retired value the boot refuses).
pub(crate) fn media_config_from(property: &dyn Fn(&str) -> String) -> Result<Option<MediaConfig>, String> {
    if !moqui_core::context::conf_env::switch_on(&property("media-server@enabled")) {
        return Ok(None);
    }
    let port = property("media-server@port");
    let port = port.trim();
    let port: u16 = port.parse().map_err(|_| {
        format!(
            "media-server@port \"{port}\" is not a port (set media-server@enabled=\"false\" to keep call media off)"
        )
    })?;
    let host = property("media-server@host");
    let host = if host.trim().is_empty() {
        "127.0.0.1".to_string()
    } else {
        host.trim().to_string()
    };
    let bind = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| format!("media-server@host {host}: {e}"))?
        .next()
        .ok_or_else(|| format!("media-server@host {host} has no address"))?;
    let public = property("media-server@public-address");
    let public = public.trim();
    let public = if public.is_empty() {
        None
    } else if let Ok(addr) = public.parse::<SocketAddr>() {
        Some(addr)
    } else {
        let ip: std::net::IpAddr = public
            .parse()
            .map_err(|_| format!("media-server@public-address {public} is not an address"))?;
        Some(SocketAddr::new(ip, port))
    };
    let tcp = property("media-server@tcp-port");
    let tcp = tcp.trim();
    let tcp_port = if tcp.is_empty() {
        None
    } else {
        Some(
            tcp.parse::<u16>()
                .map_err(|_| format!("media-server@tcp-port {tcp} is not a port"))?,
        )
    };
    Ok(Some(MediaConfig {
        bind,
        public: public.unwrap_or(bind),
        tcp_port,
    }))
}

/// The startup report's names for the media node and its TURN server.
pub(crate) const LISTENER: &str = "Call media";
pub(crate) const TURN_LISTENER: &str = "TURN";

/// The ports the media node and its TURN server will bind by the merged `conf`, for the port check before the framework
/// is built: the media port (UDP), ICE-TCP, and TURN's UDP and TCP, TLS and TLS-on-443 ports. None while call media is
/// off or a setting does not parse ([`start`] reports that).
pub(crate) fn listen_targets(conf: &moqui_lib::node::MNode) -> Vec<crate::port_check::Target> {
    use crate::port_check::{Proto, Target};
    let setting = |selector: &str| moqui_core::context::conf_env::conf_attribute(conf, selector);
    let Ok(Some(config)) = media_config_from(&setting) else {
        return Vec::new();
    };
    let host = config.bind.ip();
    let mut targets = vec![Target::optional(
        LISTENER,
        "media-server@port",
        host,
        config.bind.port(),
        Proto::Udp,
    )];
    if let Some(port) = config.tcp_port {
        targets.push(Target::optional(
            LISTENER,
            "media-server@tcp-port",
            host,
            port,
            Proto::Tcp,
        ));
    }
    // the secret is not a port: a generated one is still CHANGEME in the merged conf here
    let turn_setting = |selector: &str| {
        if selector == turn::SECRET {
            "port check".to_string()
        } else {
            setting(selector)
        }
    };
    if let Ok(Some((turn, _))) = turn::settings(&turn_setting, config.bind, config.public) {
        if let Some(port) = turn.port {
            targets.push(Target::optional(
                TURN_LISTENER,
                "media-server/turn-server@port",
                turn.bind,
                port,
                Proto::Udp,
            ));
            targets.push(Target::optional(
                TURN_LISTENER,
                "media-server/turn-server@port",
                turn.bind,
                port,
                Proto::Tcp,
            ));
        }
        if let Some(port) = turn.tls_port {
            targets.push(Target::optional(
                TURN_LISTENER,
                "media-server/turn-server@tls-port",
                turn.bind,
                port,
                Proto::Tcp,
            ));
        }
        if let Some(ip) = turn.tls443 {
            targets.push(Target::optional(
                TURN_LISTENER,
                "media-server/turn-server@tls443-host",
                ip,
                443,
                Proto::Tcp,
            ));
        }
    }
    targets
}

impl MediaNode {
    /// Take over the node of `factory` that runs for `config`, opening ICE-TCP if it is set and not open (a pass after a
    /// start whose ICE-TCP port did not bind, plans/archive/Runtime-Config.md RC11-c), its calls going on; or, with none running,
    /// bind the media socket for `config` and start the driver, ICE-TCP while its port is set and the registration. An
    /// ICE-TCP port that does not open is named in [`MediaNode::tcp_failed`] and the UDP media goes on. The node is what
    /// [`running`] answers from now on. A dedicated edge node registers no row, and a node that takes links advertises
    /// it in its link Hello.
    ///
    /// # Errors
    ///
    /// A node of other settings runs, which must stop first (the driver's channel is the process's one); the media socket
    /// did not bind (with the port check's text), or the driver's thread did not start.
    pub(crate) fn start(factory: &Arc<ExecutionContextFactory>, config: &MediaConfig) -> Result<MediaNode, String> {
        if let Some(now) = running(factory) {
            if !now.shared.takes_over(config) {
                return Err(format!(
                    "call media runs already, on {} with other settings, and stops before it starts again",
                    now.bound
                ));
            }
            let tcp_failed = now.shared.open_missing();
            return Ok(MediaNode::holding(now.shared, tcp_failed, false));
        }
        let target = crate::port_check::Target::optional(
            LISTENER,
            "media-server@port",
            config.bind.ip(),
            config.bind.port(),
            crate::port_check::Proto::Udp,
        );
        let socket = UdpSocket::bind(config.bind).map_err(|err| crate::port_check::explain(&target, &err))?;
        let bound = socket.local_addr().unwrap_or(config.bind);
        let public = if config.public.port() == 0 {
            SocketAddr::new(config.public.ip(), bound.port())
        } else {
            config.public
        };
        let generation = next_generation();
        let (tx, rx) = sync_channel(COMMAND_QUEUE);
        // what earlier runs left in the recording spool, at the process's first start only: a recorder of a node stopped
        // while the server runs may still be storing its last segment from there
        static SWEPT: AtomicBool = AtomicBool::new(false);
        if !SWEPT.swap(true, Ordering::AcqRel) {
            recorder::sweep(factory.runtime_dir());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let own = own_node(factory);
        let revoke: driver::Revoke = {
            let factory = Arc::downgrade(factory);
            Box::new(move |leg: &str| {
                if let Some(factory) = factory.upgrade() {
                    revoke_turn(&factory, leg);
                }
            })
        };
        let voices = socket
            .try_clone()
            .map_err(|err| format!("its socket was not shared: {err}"))?;
        let dropped = place_voices::Dropped::of(factory);
        let voices = Arc::new(PlaceVoices::new(voices, public, teller(factory), dropped));
        let driver = {
            let factory = Arc::clone(factory);
            let voices = Arc::clone(&voices);
            let stop = Arc::clone(&stop);
            let own = own.clone();
            std::thread::Builder::new()
                .name("moqui-rtc-media".to_string())
                .spawn(move || driver::run(&factory, socket, own, rx, Some(revoke), voices, &stop))
        };
        let driver = match driver {
            Ok(handle) => handle,
            Err(err) => return Err(format!("its thread did not start: {err}")),
        };
        // an edge node registers no row: its local node keeps it from the link, which advertises it (E7). An all-in-one
        // node (E12) does both: its own calls' row, and the advert for its paired node's
        let settings = moqui_core::edge::settings(factory);
        let advertised = settings.takes_links().then(|| {
            let advert = moqui_core::edge::media::MediaAdvert {
                media_address: public.to_string(),
                turn_urls: turn_urls(factory),
                started_ms: moqui_core::user::now_millis(),
            };
            let started = advert.started_ms;
            moqui_core::edge::media::set_advert(factory, Some(advert));
            started
        });
        let shared = Arc::new(Shared {
            generation,
            factory: Arc::downgrade(factory),
            config: config.clone(),
            bound,
            public,
            stop: Arc::clone(&stop),
            draining: AtomicBool::new(false),
            nudge: Nudge::default(),
            told_turn: Mutex::new(None),
            advertised,
            registers: !settings.edge_node(),
            commands: tx.clone(),
            streams: Arc::new(Mutex::new(std::collections::HashMap::new())),
            voices,
            tcp: Mutex::new(None),
            runs: AtomicUsize::new(0),
            threads: Mutex::new(Some(Threads {
                driver,
                register: None,
                tcp: None,
            })),
        });
        // ICE-TCP, when its port is set, told to the driver before any frame can come (the channel is not yet the
        // process's, and the node not yet registered): one that does not open is named, and the UDP media goes on
        let tcp_failed = shared.open_missing();
        *lock(media()) = Some((generation, tx));
        if !settings.edge_node() {
            let (on_thread, factory_of) = (Arc::clone(&shared), Arc::clone(factory));
            let register = std::thread::Builder::new()
                .name("moqui-rtc-register".to_string())
                .spawn(move || register_loop(&factory_of, &own, public, &on_thread))
                .ok();
            // no run holds the node yet, so nothing has stopped it and taken its threads
            if let Some(threads) = lock(&shared.threads).as_mut() {
                threads.register = register;
            }
        }
        *lock(&factory.extension(|_| MediaSlot::default()).0) = Some(MediaNow {
            generation,
            bound,
            public,
            shared: Arc::clone(&shared),
        });
        Ok(MediaNode::holding(shared, tcp_failed, true))
    }
}

/// The node's registration: at once with TURN's URLs (once TURN's entry has told them, within [`FIRST_REGISTER_WAIT`]),
/// again every [`REGISTER_EVERY`] and whenever it is nudged (TURN's URLs changed, it began to drain), and last its row's
/// removal as it stops.
fn register_loop(factory: &Arc<ExecutionContextFactory>, own: &str, public: SocketAddr, shared: &Shared) {
    let mut seen = shared.nudge.count();
    if lock(&shared.told_turn).is_none() {
        seen = shared.nudge.wait(seen, FIRST_REGISTER_WAIT);
    }
    while !shared.stop.load(Ordering::Acquire) {
        let draining = shared.draining.load(Ordering::Acquire);
        register(factory, own, public, &turn_urls(factory).join(","), draining, false);
        seen = shared.nudge.wait(seen, REGISTER_EVERY);
    }
    register(factory, own, public, "", true, true);
}

fn register(
    factory: &Arc<ExecutionContextFactory>,
    own: &str,
    public: SocketAddr,
    turn_urls: &str,
    draining: bool,
    stopping: bool,
) {
    let parameters = std::collections::BTreeMap::from([
        ("instanceId".to_string(), Value::string(own)),
        ("mediaAddress".to_string(), Value::string(public.to_string())),
        ("turnUrls".to_string(), Value::string(turn_urls)),
        ("draining".to_string(), Value::Bool(draining)),
        ("stopping".to_string(), Value::Bool(stopping)),
    ]);
    let ran = factory.service_pools().call(move || {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        moqui_core::service::sync(REGISTER_SERVICE, &parameters).map(|_| ())
    });
    if let Err(err) = ran {
        tracing::warn!("call media node not registered: {}", err.message());
    }
}

/// Runs a call service as internal work on a request worker, without waiting for it: the media events the driver
/// reports (a leg's media connected). A paired node's room (E12) runs it as that node's, so the service goes down its
/// link (`moqui_core::edge::owner`); the server's own as on a normal node.
pub(crate) fn note(
    factory: &Arc<ExecutionContextFactory>,
    room: &str,
    service: &'static str,
    parameters: Vec<(&'static str, Value)>,
) {
    let owner = Arc::clone(factory);
    let room_owner = moqui_core::edge::media::room_owner(room);
    let parameters: std::collections::BTreeMap<String, Value> =
        parameters.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let submitted = factory.request_pool().try_submit(owner, move || {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        moqui_core::edge::owner::with(room_owner, || {
            moqui_core::edge::delegate::sync_for_owner(service, &parameters).map(|_| ())
        })
    });
    if let Err(err) = submitted {
        tracing::debug!("call media event not noted: {}", err.message());
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
