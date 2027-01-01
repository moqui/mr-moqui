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

//! The media driver thread: the one owner of the media socket and the [`Sfu`]. Each turn it takes the waiting commands,
//! injects the frames of injected legs that are due ([`super::media`]), sends what the SFU has to send, and waits on
//! the socket until the SFU's next timeout or the next injected frame (at most [`MAX_WAIT`], so a command never waits
//! long). A frame's reply, and the SFU's offers and events for a leg, go to the socket that leg's
//! last frame came from ([`Route`]): on this node straight to the socket, on another by `rtc-signal`.
//!
//! Cascading (W7): a leg that joins here for a call whose media node is another (this node is a leg node) links the
//! room to that node (the origin); the SFUs' relay messages go between the two by `rtc-signal` (kind `relay`). What
//! this node tells a room's legs of the room itself (a `participant`, a relayed `mute`, a notice, a caption) goes to
//! the room's other nodes too (kind `roomFrame`), and the origin passes a leg node's on to the other leg nodes. A link
//! that is lost puts the leg node's legs on the reconnect path (`mediaLost`); one the origin refused sends them back to
//! the call's node (`note#MediaEvent` `relayRefused`) the same way; one the origin closed (the call ended) ends them.
//! Each node keeps which legs of a room are connected, from the `participant` frames, and tells a leg that joins; a
//! leg node asks the origin too (`participantQuery`), as a leg connected there before the room was linked. As a link goes
//! down, the legs heard of over it are no longer connected here.
//!
//! What a leg last said of itself is kept with the room for the life of the call ([`Said`]): its `mute`, and its raised
//! hand with its place in the order the hands went up (`handOrder`), which the call's media node alone gives, so that
//! every page has the same. A leg that joins later is told both of each leg connected, and everyone again of one that
//! comes back. A leg node sends its legs' hands to the call's node and tells nobody before that node has answered.
//!
//! The direct path (plans/archive/Comms-Messaging.md §8.3 item 15): a leg bound for it has a route here and no SFU peer; its
//! `peer` frames go to the room's other direct leg only ([`peer_frame`]), and the room's frames (`mute`, notices) reach it
//! as any leg's do. Its first `join` with an offer, when the call moves to the media server, makes its SFU peer.
//!
//! The voices of places (`place_voices.rs`) have a thread and an engine of their own, and here only the socket: a datagram
//! that is theirs, or none of the calls', is handed on ([`PlaceVoices`]).

use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::notify::{TopicMessage, RTC_SIGNAL};
use moqui_lib::object::Value;
use moqui_rtc::{
    is_of_link, Layer, LegKey, Proto, RelayMessage, RelayRole, Sfu, SfuConfig, SfuError, SfuEvent, SfuOutput, Source,
};
use serde_json::{json, Value as Json};

use super::media::Media;
use super::place_voices::{OfCalls, PlaceVoices};
use super::tcp::{self, Frame, Streams};
use super::{Command, NoticeKind};

/// Revokes a leg's TURN credential (the embedded TURN server, when there is one).
pub(super) type Revoke = Box<dyn Fn(&str) + Send>;

/// The longest the driver waits on the socket before it looks at its commands again.
const MAX_WAIT: Duration = Duration::from_millis(5);
/// The largest datagram read.
const DATAGRAM: usize = 2_048;
/// The commands, and the datagrams of ICE-TCP connections, taken in one turn at most: each turn then runs the media,
/// sends what is due and takes the UDP datagrams that came, at most [`UDP_A_TURN`].
const COMMANDS_A_TURN: usize = 64;
const TCP_A_TURN: usize = 4;
/// Many, so that those of a leg that floods, which the SFU drops at once ([`SfuConfig::leg_packets_per_second`]), are out of
/// the socket's buffer before it is full and the others' are lost there.
const UDP_A_TURN: usize = 64;
/// SDP larger than this is refused.
const MAX_SDP: usize = 64 * 1024;
/// The `mute`, `hand`, `reaction` and `unpublish` frames a leg may send at once, and how many a second it gets back
/// (SEC-COM-08): each goes to every other leg of the call.
const RELAY_BURST: f64 = 20.0;
const RELAY_PER_SECOND: f64 = 5.0;
/// The longest reaction (an emoji, with its joiners and modifiers) relayed, in bytes.
const MAX_REACTION: usize = 64;
/// A direct leg's `peer` frames at once, and how many a second it gets back.
const PEER_BURST: f64 = 60.0;
const PEER_PER_SECOND: f64 = 20.0;
/// The longest ICE candidate line relayed, in bytes.
const MAX_CANDIDATE: usize = 1_024;

/// Where a leg's signaling socket is: its node and its socket id there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Route {
    pub node: String,
    pub socket_id: u64,
}

struct LegRoute {
    host: bool,
    guest: bool,
    member_screen: bool,
    generation: u64,
    route: Route,
    /// The leg's frames relayed to the others ([`relayed_frame`]).
    relayed: RelayBucket,
    /// A leg on the direct path (plans/archive/Comms-Messaging.md §8.3 item 15): its media goes to the other page peer to peer,
    /// so it has no SFU peer here, and its `peer` frames ([`peer_frame`]) go to the other direct leg of the room.
    direct: bool,
    peer: RelayBucket,
    /// The direct leg's first `connected` was noted (`note#MediaEvent`); later ones of this generation are not.
    noted: bool,
}

/// A leg's relayed frames: [`RELAY_BURST`] at once, refilled at [`RELAY_PER_SECOND`].
pub(super) struct RelayBucket {
    tokens: f64,
    at: Instant,
    burst: f64,
    per_second: f64,
}

impl RelayBucket {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            tokens: RELAY_BURST,
            at: now,
            burst: RELAY_BURST,
            per_second: RELAY_PER_SECOND,
        }
    }

    /// A direct leg's `peer` frames: its offer, answer and ICE candidates come in a burst as the call connects or
    /// restarts ICE.
    pub(super) fn for_peer(now: Instant) -> Self {
        Self {
            tokens: PEER_BURST,
            at: now,
            burst: PEER_BURST,
            per_second: PEER_PER_SECOND,
        }
    }

    /// Whether one more frame may be relayed now.
    pub(super) fn take(&mut self, now: Instant) -> bool {
        let refill = now.saturating_duration_since(self.at).as_secs_f64() * self.per_second;
        self.tokens = (self.tokens + refill).min(self.burst);
        self.at = now;
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

/// What the legs of a room last said of themselves, kept until each leaves the call. A leg node (W7) keeps of another
/// node's leg only what it said while that leg is connected: it hears nothing of it while its link is down, and is told
/// again with the leg.
#[derive(Default)]
struct Said {
    /// Each leg's last `mute`, as it was relayed.
    mutes: BTreeMap<String, Json>,
    /// The raised hands, each with its number.
    hands: BTreeMap<String, u64>,
    /// The hands raised in the call so far: the next one's number is one more, and none is given twice.
    raised: u64,
}

impl Said {
    /// The number of the hand `leg` raises: its own while it is up, else the next.
    fn raise(&mut self, leg: &str) -> u64 {
        if let Some(order) = self.hands.get(leg) {
            return *order;
        }
        self.raised += 1;
        self.hands.insert(leg.to_string(), self.raised);
        self.raised
    }

    /// Keep what a relayed `mute` or `hand` frame says of the leg it is `from`; any other frame says nothing here.
    fn keep(&mut self, frame: &Json) {
        let Some(leg) = frame["from"].as_str() else {
            return;
        };
        match frame["rtc"].as_str() {
            Some("mute") => {
                self.mutes.insert(leg.to_string(), frame.clone());
            }
            Some("hand") => match frame["handOrder"].as_u64().filter(|_| frame["raised"] == true) {
                Some(order) => {
                    self.hands.insert(leg.to_string(), order);
                    self.raised = self.raised.max(order);
                }
                None => {
                    self.hands.remove(leg);
                }
            },
            _ => {}
        }
    }

    /// The frames that tell of `leg`: its `mute`, and its hand while it is up.
    fn of(&self, leg: &str) -> Vec<Json> {
        let hand = self.hands.get(leg).map(|order| hand_frame(leg, Some(*order)));
        self.mutes.get(leg).cloned().into_iter().chain(hand).collect()
    }
}

struct Driver<'a> {
    factory: &'a Arc<ExecutionContextFactory>,
    own: String,
    sfu: Sfu,
    routes: HashMap<LegKey, LegRoute>,
    /// The ICE-TCP address browsers are told, and the connections' streams.
    tcp: Option<(SocketAddr, Streams, Receiver<Frame>)>,
    revoke: Option<Revoke>,
    /// The consumers' taps and the injected legs.
    media: Media,
    /// The frames each leg gets when it joins: the rooms' recording and captions notices.
    notices: RoomNotices,
    /// The legs of each room whose media is connected, here (`None`) and on the room's other nodes as their `participant`
    /// frames told, with the node whose link told it: a leg that joins later is told of each.
    connected: HashMap<String, BTreeMap<String, Option<String>>>,
    /// What the legs of each room said of themselves: who is muted, whose hand is up.
    said: HashMap<String, Said>,
    stages: HashMap<String, Json>,
    follows: HashMap<String, Json>,
    /// The rooms whose host let guests watch the Assist presenter.
    presenter_guests: std::collections::HashSet<String>,
    ink: HashMap<String, super::ink::Ink>,
    /// The call's media node of each room this node is a leg node of (W7).
    origins: HashMap<String, String>,
    /// The most legs of one paired node's calls at once (`edge@call-legs-per-pairing`, E16); 0 for no cap.
    pairing_legs: usize,
    voices: Arc<PlaceVoices>,
    /// The addresses that are the calls' own, which no line is given.
    of_calls: OfCalls,
}

/// The default of `edge@call-legs-per-pairing`: the legs at once of one local node's calls on an edge node's media node.
const PAIRING_LEGS: usize = 200;

/// `edge@call-legs-per-pairing`: a number, else [`PAIRING_LEGS`]; 0 takes no cap.
fn pairing_legs() -> usize {
    let text = moqui_core::context::conf_env::setting("edge@call-legs-per-pairing");
    match text.trim() {
        "" => PAIRING_LEGS,
        text => text.parse().unwrap_or_else(|_| {
            tracing::error!("edge@call-legs-per-pairing {text} is not a number; {PAIRING_LEGS} holds");
            PAIRING_LEGS
        }),
    }
}

/// The SFU's work counters ([`moqui_rtc::SfuStats`]) as the driver last copied them, for the telemetry gauges
/// `moqui.rtc.sfu.*` (plans/archive/High-Level-Review.md HL-008): datagrams received, accepted and over a leg's allowance, accept checks, drives, drive
/// passes and peer polls, each a running total. The driver owns the SFU, so it copies them at most once a second.
#[derive(Default)]
struct SfuGauges([std::sync::atomic::AtomicU64; 7]);

/// The gauge names, in the order of [`SfuGauges`].
const SFU_GAUGES: [&str; 7] = [
    "moqui.rtc.sfu.received",
    "moqui.rtc.sfu.accepted",
    "moqui.rtc.sfu.over_allowance",
    "moqui.rtc.sfu.accept_checks",
    "moqui.rtc.sfu.drives",
    "moqui.rtc.sfu.drive_passes",
    "moqui.rtc.sfu.peer_polls",
];

/// The factory's [`SfuGauges`], registered on its telemetry once: a media node started again while the server runs
/// (plans/archive/Runtime-Config.md RC8) copies into the same counters rather than register gauges again.
struct SfuGaugesOf(Arc<SfuGauges>);

impl SfuGauges {
    /// The factory's gauges reading these counters, on its telemetry, registered the first time.
    fn register(factory: &ExecutionContextFactory) -> Arc<Self> {
        let slot = factory.extension(|factory| {
            let gauges = Arc::new(Self::default());
            let telemetry = moqui_core::telemetry::for_factory(factory);
            for (index, name) in SFU_GAUGES.iter().enumerate() {
                let weak = Arc::downgrade(&gauges);
                telemetry.observe_gauge(name, move || {
                    let gauges = weak.upgrade()?;
                    Some(gauges.0[index].load(Ordering::Relaxed) as f64)
                });
            }
            SfuGaugesOf(gauges)
        });
        Arc::clone(&slot.0)
    }

    fn copy(&self, stats: &moqui_rtc::SfuStats) {
        let values = [
            stats.received,
            stats.accepted,
            stats.over_allowance,
            stats.accept_checks,
            stats.drives,
            stats.drive_passes,
            stats.peer_polls,
        ];
        for (gauge, value) in self.0.iter().zip(values) {
            gauge.store(value, Ordering::Relaxed);
        }
    }
}

/// The driver's loop until `stop` or [`Command::Stop`]. ICE-TCP comes as a command ([`Command::Tcp`]), as its port
/// opens, which may be after the start.
pub(super) fn run(
    factory: &Arc<ExecutionContextFactory>,
    socket: UdpSocket,
    own: String,
    commands: Receiver<Command>,
    revoke: Option<Revoke>,
    voices: Arc<PlaceVoices>,
    stop: &AtomicBool,
) {
    let public = voices.public;
    let mut config = SfuConfig {
        udp_candidates: vec![public],
        ..SfuConfig::default()
    };
    let packets = moqui_core::context::conf_env::setting("media-server@leg-packets-per-second");
    match packets.trim().parse() {
        Ok(packets) => config.leg_packets_per_second = packets,
        Err(_) => tracing::warn!(
            "media-server@leg-packets-per-second \"{packets}\" is not a number: {} are taken",
            config.leg_packets_per_second
        ),
    }
    let mut driver = Driver {
        factory,
        own,
        sfu: Sfu::new(config),
        routes: HashMap::new(),
        tcp: None,
        revoke,
        media: Media::default(),
        notices: RoomNotices::default(),
        connected: HashMap::new(),
        said: HashMap::new(),
        stages: HashMap::new(),
        follows: HashMap::new(),
        presenter_guests: std::collections::HashSet::new(),
        ink: HashMap::new(),
        origins: HashMap::new(),
        pairing_legs: pairing_legs(),
        voices,
        of_calls: OfCalls::default(),
    };
    let mut buf = vec![0u8; DATAGRAM];
    let gauges = SfuGauges::register(factory);
    let mut copied = Instant::now();
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        if copied.elapsed() >= Duration::from_secs(1) {
            gauges.copy(&driver.sfu.stats());
            copied = Instant::now();
        }
        let turn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // a bounded part of what waits, so that media goes on whatever comes in
            let mut more = true;
            for _ in 0..COMMANDS_A_TURN {
                let Ok(command) = commands.try_recv() else {
                    more = false;
                    break;
                };
                if matches!(command, Command::Stop) {
                    return false;
                }
                driver.command(command);
            }
            more |= driver.tcp_frames();
            driver.media.turn(&mut driver.sfu, Instant::now());
            let next = driver.flush(&socket);
            let next = driver.media.next_due().map_or(next, |due| due.min(next));
            let wait = next
                .saturating_duration_since(Instant::now())
                .clamp(Duration::from_millis(1), MAX_WAIT);
            // with more waiting, only a UDP datagram already here is taken
            if more {
                let _ = socket.set_nonblocking(true);
            } else {
                let _ = socket.set_read_timeout(Some(wait));
            }
            // the first is waited for, the rest are those already here
            for _ in 0..UDP_A_TURN {
                let received = socket.recv_from(&mut buf);
                if !more {
                    more = socket.set_nonblocking(true).is_ok();
                }
                match received {
                    Ok((n, source)) => driver.udp_datagram(source, public, &buf[..n]),
                    Err(e) => {
                        if !matches!(
                            e.kind(),
                            ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                        ) {
                            tracing::debug!("call media socket read failed: {e}");
                        }
                        break;
                    }
                }
                if !more {
                    break;
                }
            }
            let _ = socket.set_nonblocking(false);
            let now = Instant::now();
            if now >= next {
                driver.sfu.handle_timeout(now);
            }
            true
        }));
        match turn {
            Ok(true) => {}
            Ok(false) => break,
            Err(_) => tracing::error!("call media driver turn panicked; going on"),
        }
    }
    // the gauges outlive this driver (one set a factory): they read nothing while no media node runs
    gauges.copy(&moqui_rtc::SfuStats::default());
    tracing::info!("Call media stopped");
}

impl Driver<'_> {
    fn udp_datagram(&mut self, source: SocketAddr, public: SocketAddr, data: &[u8]) {
        let now = Instant::now();
        // of a link to another media node, wherever it comes from: never a leg's nor a voice's
        if is_of_link(data) {
            self.sfu.handle_receive(now, Proto::Udp, source, public, data);
            return;
        }
        let is_voice = self.voices.knows(Proto::Udp, source, data);
        if is_voice || !self.sfu.handle_receive(now, Proto::Udp, source, public, data) {
            self.voices.datagram(source, !self.of_calls.has(source, now), data);
        } else {
            self.of_calls.took(source, data, now);
        }
    }

    /// Hands the SFU the next [`TCP_A_TURN`] datagrams of the ICE-TCP connections: whether more may wait.
    fn tcp_frames(&mut self) -> bool {
        for _ in 0..TCP_A_TURN {
            let Some((addr, _, frames)) = &self.tcp else {
                return false;
            };
            let (addr, Ok(frame)) = (*addr, frames.try_recv()) else {
                return false;
            };
            let is_voice = self.voices.knows(Proto::Tcp, frame.conn.from, &frame.data);
            if is_voice
                || !self
                    .sfu
                    .handle_receive(Instant::now(), Proto::Tcp, frame.conn.from, addr, &frame.data)
            {
                self.voices.tcp_datagram(frame);
            } else {
                frame.done(true);
            }
        }
        true
    }

    /// Sends the SFU's datagrams and handles its events; the time of its next timeout.
    fn flush(&mut self, socket: &UdpSocket) -> Instant {
        loop {
            match self.sfu.poll_output() {
                SfuOutput::Transmit(t) => {
                    if t.proto == Proto::Tcp {
                        if let Some((_, streams, _)) = &self.tcp {
                            tcp::send(streams, t.destination, &t.contents);
                        }
                    } else if let Err(e) = socket.send_to(&t.contents, t.destination) {
                        tracing::debug!("call media send to {} failed: {e}", t.destination);
                    }
                }
                SfuOutput::Event(e) => self.event(e),
                SfuOutput::Timeout(t) => return t,
            }
        }
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Frame {
                route,
                room,
                leg,
                generation,
                origin,
                frame,
            } => self.frame(route, &room, &leg, generation, &origin, &frame),
            Command::Relay { room, from, message } => {
                if let Err(e) = self.sfu.handle_relay(Instant::now(), &room, &from, *message) {
                    tracing::debug!("call {room}: relay message from {from} not taken: {e}");
                }
            }
            Command::Link { room, origin } => {
                if !origin.is_empty() && origin != self.own {
                    match self.sfu.link(Instant::now(), &room, &origin) {
                        Ok(()) => {
                            self.origins.insert(room.clone(), origin.clone());
                        }
                        Err(e) => tracing::warn!("call {room}: not linked to its media node {origin}: {e}"),
                    }
                }
            }
            Command::RoomFrame {
                room,
                from,
                except,
                frame,
                notice,
            } => {
                if self.sfu.room_ended(&room) {
                    // on its way as the call ended: nothing of the room is kept again
                    return;
                }
                if frame["rtc"] == "participantQuery" {
                    // a leg node's leg joined: the legs connected here and on the other leg nodes
                    let connected: Vec<&String> =
                        self.connected.get(&room).into_iter().flat_map(BTreeMap::keys).collect();
                    let said: Vec<Json> = connected.iter().flat_map(|leg| self.said_of(&room, leg)).collect();
                    let answer = json!({"rtc":"participantState","leg":frame["leg"],"connected":connected,"said":said});
                    self.send_node(&from, room_frame_body(&self.own, &from, &room, None, &answer, None));
                    return;
                }
                if frame["rtc"] == "participantState" {
                    let leg = frame["leg"].as_str().unwrap_or_default();
                    let legs = frame["connected"].as_array().into_iter().flatten();
                    let connected = self.connected.entry(room.clone()).or_default();
                    for other in legs.filter_map(Json::as_str) {
                        // the answer has this node's own legs too
                        connected.entry(other.to_string()).or_insert_with(|| Some(from.clone()));
                    }
                    // of its own legs this node knows the last word, which may be on its way to the one that answers
                    let own = |one: &Json| {
                        one["from"]
                            .as_str()
                            .is_some_and(|leg| connected.get(leg) == Some(&None))
                    };
                    let said = self.said.entry(room.clone()).or_default();
                    for one in frame["said"].as_array().into_iter().flatten().filter(|one| !own(one)) {
                        said.keep(one);
                    }
                    let key = LegKey::new(&room, leg);
                    if let Some(generation) = self.routes.get(&key).map(|r| r.generation) {
                        self.connected_to(&key, generation);
                    }
                    return;
                }
                if frame["rtc"] == "followQuery" {
                    if let Some(latest) = self.follows.get(&room) {
                        let answer = json!({"rtc":"followState","leg":frame["leg"],"latest":latest});
                        self.send_node(&from, room_frame_body(&self.own, &from, &room, None, &answer, None));
                    }
                    return;
                }
                if frame["rtc"] == "followState" {
                    let latest = &frame["latest"];
                    let stage = self.stages.get(&room).map_or(&Json::Null, |s| &s["stage"]);
                    if !super::follows_frames(stage)
                        || stage["followEpoch"] != latest["followEpoch"]
                        || stage["callLegId"] != latest["from"]
                    {
                        return;
                    }
                    let key = LegKey::new(&room, frame["leg"].as_str().unwrap_or(""));
                    if self
                        .follows
                        .get(&room)
                        .is_none_or(|old| follow_order(old) < follow_order(latest))
                    {
                        self.follows.insert(room.clone(), latest.clone());
                    }
                    if let Some(route) = self.routes.get(&key).filter(|r| r.member_screen) {
                        self.to_leg(&key, route.generation, self.follows[&room].clone());
                    }
                    return;
                }
                if frame["rtc"] == "follow" {
                    let current = self.stages.get(&room).map_or(&Json::Null, |f| &f["stage"]);
                    if !super::follows_frames(current)
                        || current["callLegId"] != frame["from"]
                        || current["followEpoch"] != frame["followEpoch"]
                    {
                        return;
                    }
                    if self
                        .follows
                        .get(&room)
                        .is_some_and(|old| follow_order(old) >= follow_order(&frame))
                    {
                        return;
                    }
                    self.follows.insert(room.clone(), frame.clone());
                }
                if frame["rtc"] == "ink" {
                    let stage = self.stages.get(&room).map_or(&Json::Null, |f| &f["stage"]);
                    if stage["kind"] != "screen" || stage["inkEpoch"] != frame["inkEpoch"] {
                        return;
                    }
                    let leg = frame["from"].as_str().unwrap_or_default();
                    if frame["action"] != "snapshot"
                        && self
                            .ink
                            .entry(room.clone())
                            .or_default()
                            .apply(Instant::now(), stage, true, leg, &frame)
                            .is_err()
                    {
                        return;
                    }
                }
                if frame["rtc"] == "assistPicture" {
                    // of a leg connected on the node that sends it, and for nobody else in the call
                    let leg = frame["from"].as_str().unwrap_or_default();
                    let node = self.connected.get(&room).and_then(|legs| legs.get(leg));
                    if node.is_some_and(|node| node.as_ref() == Some(&from)) && !self.origins.contains_key(&room) {
                        assist_picture(&room, leg, &frame);
                    }
                    return;
                }
                if frame["rtc"] == "hand" {
                    // a leg node's leg, to the call's node: numbered and told to all; from the call's node: told here
                    let leg = frame["from"].as_str().unwrap_or_default().to_string();
                    if self.origins.contains_key(&room) {
                        self.tell_hand(&room, &leg, frame, Some(&from));
                    } else {
                        self.number_hand(&room, &leg, frame["raised"] == true);
                    }
                    return;
                }
                if frame["rtc"] == "mute" {
                    self.said.entry(room.clone()).or_default().keep(&frame);
                }
                if let Some((kind, keep)) = notice {
                    self.notices.set(&room, kind, keep.then(|| frame.clone()));
                }
                self.note_participant(&room, &frame, Some(&from));
                self.spread(&room, except.as_deref(), frame, notice, Some(&from));
            }
            Command::Tcp { addr, streams, frames } => {
                self.sfu.set_tcp_candidates(vec![addr]);
                self.voices.set_tcp(addr, Arc::clone(&streams));
                self.tcp = Some((addr, streams, frames));
            }
            Command::CloseLeg { room, leg } => {
                if let Some(revoke) = &self.revoke {
                    revoke(&moqui_core::edge::media::turn_leg(&room, &leg));
                }
                let key = LegKey::new(&room, &leg);
                if let Some(generation) = self.sfu.generation(&key) {
                    let _ = self.sfu.leave(Instant::now(), &key, generation);
                }
                self.media.leg_closed(&mut self.sfu, Instant::now(), &room, &leg);
                if let Some(r) = self.routes.remove(&key) {
                    self.reply(
                        &r.route,
                        &room,
                        json!({"rtc": "ended", "callLegId": leg, "reason": "left"}),
                    );
                }
                // left the call, not only without its connection: what it said of itself goes with it
                let gone = json!({"rtc": "participant", "callLegId": leg, "connected": false, "left": true});
                self.note_participant(&room, &gone, None);
                self.spread(&room, None, gone, None, None);
            }
            Command::Keyframes { room } => self.sfu.request_keyframes(Instant::now(), &room),
            Command::CloseRoom { room } => {
                self.sfu.close_room(Instant::now(), &room);
                self.media.room_closed(&room);
                self.notices.room_closed(&room);
                self.connected.remove(&room);
                self.said.remove(&room);
                self.stages.remove(&room);
                self.presenter_guests.remove(&room);
                self.follows.remove(&room);
                self.ink.remove(&room);
                self.origins.remove(&room);
                super::watch::closed(&room);
                let legs: Vec<LegKey> = self
                    .routes
                    .keys()
                    .filter(|k| &*k.room == room.as_str())
                    .cloned()
                    .collect();
                for key in legs {
                    if let Some(revoke) = &self.revoke {
                        revoke(&moqui_core::edge::media::turn_leg(&room, &key.leg));
                    }
                    if let Some(r) = self.routes.remove(&key) {
                        self.reply(
                            &r.route,
                            &room,
                            json!({"rtc": "ended", "callLegId": &*key.leg, "reason": "ended"}),
                        );
                    }
                }
            }
            Command::Media(command) => self.media.command(&mut self.sfu, Instant::now(), command),
            Command::Stage { room, frame } => {
                self.stage(&room, &frame);
            }
            Command::ToRoom { room, frame } => self.spread(&room, None, frame, None, None),
            Command::PresenterGuests { room, guests } => {
                if guests {
                    self.presenter_guests.insert(room.clone());
                } else {
                    self.presenter_guests.remove(&room);
                }
                self.present_stage(&room);
            }
            Command::RoomNotice {
                room,
                kind,
                frame,
                keep,
            } => {
                // every leg now; kept, each leg that joins later too (a notice not kept takes its kind's down)
                self.notices.set(&room, kind, keep.then(|| frame.clone()));
                self.spread(&room, None, frame, Some((kind, keep)), None);
            }
            Command::Stop => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn frame(&mut self, route: Route, room: &str, leg: &str, generation: u64, origin: &str, frame: &Json) {
        let key = LegKey::new(room, leg);
        let op = frame.get("rtc").and_then(Json::as_str).unwrap_or_default();
        let id = frame.get("id").cloned().unwrap_or(Json::Null);
        let now = Instant::now();
        let sdp = || {
            frame
                .get("sdp")
                .and_then(Json::as_str)
                .filter(|s| s.len() <= MAX_SDP)
                .unwrap_or_default()
        };
        let result: Result<Option<Json>, SfuError> = match op {
            "join" if self.over_pairing_cap(&key) => Err(SfuError::Rtc(
                "the edge node has the most call legs of this local node at once".to_string(),
            )),
            // the direct path: the socket bound the leg for it (bind#Connection with direct), so its route is kept for
            // the pages' signaling and the room's frames, with no SFU peer; a peer it had (an older generation) goes
            "join" if frame.get("direct").and_then(Json::as_bool) == Some(true) => {
                // as the SFU's join: an older or the same generation is refused, a newer one replaces
                let held = self
                    .sfu
                    .generation(&key)
                    .max(self.routes.get(&key).map(|r| r.generation));
                if !newer_generation(held, generation) {
                    Err(SfuError::StaleGeneration)
                } else {
                    if let Some(old) = self.sfu.generation(&key) {
                        let _ = self.sfu.leave(now, &key, old);
                    }
                    self.routes.insert(
                        key.clone(),
                        LegRoute {
                            member_screen: frame["boundMemberScreen"] == true,
                            guest: frame["boundGuest"] == true,
                            host: frame["boundHost"].as_bool().unwrap_or(false),
                            generation,
                            route: route.clone(),
                            relayed: RelayBucket::new(now),
                            direct: true,
                            peer: RelayBucket::for_peer(now),
                            noted: false,
                        },
                    );
                    Ok(Some(
                        json!({"rtc": "joined", "callLegId": leg, "generation": generation, "direct": true}),
                    ))
                }
            }
            "peer" => self.peer(&route, room, leg, generation, frame, now).map(|()| None),
            "join" => self
                .sfu
                .join_as(now, &key, generation, sdp(), frame["boundScreenOf"].as_str())
                .and_then(|answer| {
                    // a leg here of a call whose media is on another node: this node is a leg node, linked to that one
                    if !origin.is_empty() && origin != self.own {
                        if let Err(e) = self.sfu.link(now, room, origin) {
                            let _ = self.sfu.leave(now, &key, generation);
                            return Err(e);
                        }
                        self.origins.insert(room.to_string(), origin.to_string());
                    }
                    Ok(answer)
                })
                .map(|answer| {
                    self.routes.insert(
                        key.clone(),
                        LegRoute {
                            member_screen: frame["boundMemberScreen"] == true,
                            guest: frame["boundGuest"] == true,
                            host: frame["boundHost"].as_bool().unwrap_or(false),
                            generation,
                            route: route.clone(),
                            relayed: RelayBucket::new(now),
                            direct: false,
                            peer: RelayBucket::for_peer(now),
                            noted: false,
                        },
                    );
                    Some(json!({"rtc": "joined", "callLegId": leg, "generation": generation, "sdp": answer}))
                }),
            "offer" => self
                .sfu
                .handle_offer(now, &key, generation, sdp())
                .map(|answer| Some(json!({"rtc": "answer", "callLegId": leg, "sdp": answer}))),
            "answer" => {
                let offer_id = frame.get("offerId").and_then(Json::as_u64).unwrap_or(0);
                self.sfu
                    .handle_answer(now, &key, generation, offer_id, sdp())
                    .map(|()| None)
            }
            "candidate" => {
                let candidate = frame.get("candidate").and_then(Json::as_str).unwrap_or_default();
                if candidate.is_empty() {
                    Ok(None)
                } else {
                    self.sfu.add_candidate(&key, generation, candidate).map(|()| None)
                }
            }
            "publish" => {
                let mid = frame.get("mid").and_then(Json::as_str).unwrap_or_default();
                match frame.get("source").and_then(Json::as_str).and_then(Source::parse) {
                    Some(source) if !mid.is_empty() => {
                        self.sfu.set_source(&key, generation, mid, source).map(|()| None)
                    }
                    _ => Err(SfuError::BadSdp("publish needs a mid and a source".to_string())),
                }
            }
            "subscribe" => {
                let publisher = frame.get("publisher").and_then(Json::as_str).unwrap_or_default();
                let layer = frame.get("layer").and_then(Json::as_str).and_then(Layer::parse);
                self.sfu
                    .subscribe(now, &key, generation, publisher, layer)
                    .map(|()| None)
            }
            "leave" => {
                let direct = self
                    .routes
                    .remove(&key)
                    .is_some_and(|r| r.direct && r.generation == generation);
                match self.sfu.leave(now, &key, generation) {
                    Err(SfuError::UnknownLeg) if direct => Ok(None),
                    left => left.map(|()| None),
                }
            }
            "follow" => {
                let Some(sender) = self
                    .routes
                    .get_mut(&key)
                    .filter(|r| r.generation == generation && r.member_screen)
                else {
                    return self.reply(&route, room, follow_refusal(&id, "notAllowed"));
                };
                let stage = self.stages.get(room).map_or(&Json::Null, |f| &f["stage"]);
                if !super::follows_frames(stage) {
                    return self.reply(&route, room, follow_refusal(&id, "stageUnavailable"));
                }
                if !sender.peer.take(now) {
                    return self.reply(&route, room, follow_refusal(&id, "followRate"));
                }
                if frame["action"] == "catchUp" {
                    self.follow_catchup(&key, generation);
                } else if frame["action"] == "navigate" && stage["callLegId"] == leg {
                    let mut relay = frame.clone();
                    if let Some(fields) = relay.as_object_mut() {
                        fields.remove("id");
                    }
                    relay["generation"] = json!(generation);
                    if self
                        .follows
                        .get(room)
                        .is_some_and(|old| follow_order(old) >= follow_order(&relay))
                    {
                        return;
                    }
                    relay["from"] = json!(leg);
                    relay["followEpoch"] = stage["followEpoch"].clone();
                    self.follows.insert(room.to_string(), relay.clone());
                    self.spread(room, Some(leg), relay, None, None);
                } else {
                    return self.reply(&route, room, follow_refusal(&id, "notAllowed"));
                }
                Ok(None)
            }
            "ink" => {
                let Some(leg_route) = self.routes.get_mut(&key).filter(|r| r.generation == generation) else {
                    return self.reply(&route, room, json!({"rtc":"error","id":id,"code":"notJoined"}));
                };
                let stage = self.stages.get(room).map_or(&Json::Null, |f| &f["stage"]);
                if !(stage["kind"] == "screen" || stage["kind"] == "browser") || !leg_route.peer.take(now) {
                    return self.reply(&route, room, json!({"rtc":"error","id":id,"code":"stageUnavailable"}));
                }
                if frame["action"] == "snapshot" {
                    // a snapshot replaces the share with a board, so only one who may draw on it asks, and the
                    // presenter's page asks its user unless the presenter asked
                    if leg_route.guest
                        || stage["inkEmbedded"] != true
                        || !super::ink::may_draw(stage, leg_route.host, leg)
                    {
                        return self.reply(&route, room, json!({"rtc":"error","id":id,"code":"notAllowed"}));
                    }
                    self.spread(
                        room,
                        None,
                        json!({"rtc":"ink","action":"snapshot","from":leg,"inkEpoch":stage["inkEpoch"]}),
                        None,
                        None,
                    );
                    return;
                }
                match self
                    .ink
                    .entry(room.to_string())
                    .or_default()
                    .apply(now, stage, leg_route.host, leg, frame)
                {
                    Ok(mut relay) => {
                        relay["inkEpoch"] = stage["inkEpoch"].clone();
                        self.spread(room, None, relay, None, None);
                    }
                    Err(code) => return self.reply(&route, room, json!({"rtc":"error","id":id,"code":code})),
                }
                Ok(None)
            }
            // a picture Assist asked this leg's page for; one nobody asked for is dropped there
            "assistPicture" => {
                let is_leg = self.leg_generation(&key) == Some(generation);
                if is_leg && self.routes.get_mut(&key).is_some_and(|r| r.relayed.take(now)) {
                    if let Some(origin) = self.origins.get(room) {
                        // the call's media node, where Assist is, knows what it asked for
                        let relay = json!({"rtc": op, "from": leg, "what": frame["what"], "jpeg": frame["jpeg"]});
                        self.send_node(origin, room_frame_body(&self.own, origin, room, None, &relay, None));
                    } else {
                        assist_picture(room, leg, frame);
                    }
                }
                return;
            }
            "mute" | "hand" | "reaction" | "unpublish" => match self.leg_generation(&key) {
                Some(g) if g == generation => {
                    if self.routes.get_mut(&key).is_some_and(|r| !r.relayed.take(now)) {
                        let refused = json!({"rtc": "error", "id": id, "callLegId": leg, "code": "rateLimited",
                            "message": "too many frames for the others in the call: wait a moment"});
                        return self.reply(&route, room, refused);
                    }
                    let relay = relayed_frame(op, leg, frame);
                    match (relay, op, self.origins.get(room)) {
                        // the call's media node numbers it, and tells this node's legs too
                        (Some(relay), "hand", Some(origin)) => {
                            self.send_node(origin, room_frame_body(&self.own, origin, room, None, &relay, None));
                        }
                        (Some(relay), "hand", None) => self.number_hand(room, leg, relay["raised"] == true),
                        (Some(relay), ..) => {
                            if op == "mute" {
                                self.said.entry(room.to_string()).or_default().keep(&relay);
                            }
                            self.spread(room, Some(leg), relay, None, None);
                        }
                        (None, ..) => {}
                    }
                    Ok(None)
                }
                Some(_) => Err(SfuError::StaleGeneration),
                None => Err(SfuError::UnknownLeg),
            },
            _ => Err(SfuError::BadSdp(format!("unknown rtc frame {op}"))),
        };
        if let Some(r) = self.routes.get_mut(&key) {
            if r.generation == generation {
                r.route = route.clone();
            }
        }
        let joined = op == "join" && result.is_ok();
        match result {
            Ok(Some(reply)) => self.reply(&route, room, with_id(reply, &id)),
            Ok(None) if !id.is_null() => self.reply(&route, room, json!({"rtc": "ack", "id": id, "callLegId": leg})),
            Ok(None) => {}
            Err(e) => self.reply(
                &route,
                room,
                json!({"rtc": "error", "id": id, "callLegId": leg, "code": e.code(), "message": e.to_string()}),
            ),
        }
        // a leg that joins gets the room's notices (recording, captions) right after its answer, before any media:
        // late joiners and guests too
        if joined {
            // before any stage: a guest that joins first still gets a follow stage's screen later
            self.sfu.set_guest_video_recipient(&key, frame["boundGuest"] == true);
            // a newer stage of the join goes to the whole room, this leg with it
            let sent = frame.get("boundStage").is_some_and(|stage| self.stage(room, stage));
            // Joining can create or replace the SFU room after the stage and its grant arrived.
            self.present_stage(room);
            if let Some(stage) = self.stages.get(room) {
                if !sent {
                    self.to_leg(&key, generation, stage.clone());
                }
            }
            for track in self.sfu.published_tracks(&key) {
                self.reply(
                    &route,
                    room,
                    json!({"rtc":"track","to":leg,"callLegId":track.leg,
                    "mid":track.mid,"kind":track.kind,"source":track.source,"open":true}),
                );
            }
            if frame["boundMemberScreen"] == true {
                self.follow_catchup(&key, generation);
            }
            if let Some(ink) = self.ink.get_mut(room) {
                let visible = ink.visible(now);
                for mut stroke in visible {
                    if let Some(stage) = self.stages.get(room) {
                        stroke["inkEpoch"] = stage["stage"]["inkEpoch"].clone();
                    }
                    self.to_leg(&key, generation, stroke);
                }
            }
            for notice in self.notices.of(room) {
                self.to_leg(&key, generation, notice);
            }
            // the legs already connected: those this node knows, and on a leg node those the call's media node knows
            // (a leg that connected before this node linked the room was told only to the nodes it had then)
            self.connected_to(&key, generation);
            // a page that comes back hears that its own hand is still up
            if self.said.get(room).is_some_and(|said| said.hands.contains_key(leg)) {
                self.tell_own_hand(&key);
            }
            if let Some(origin) = self.origins.get(room) {
                let frame = json!({"rtc":"participantQuery","leg":leg});
                self.send_node(origin, room_frame_body(&self.own, origin, room, None, &frame, None));
            }
        }
    }

    /// The hand of `leg` goes up or down, on the call's media node: it gets its number, and everyone is told.
    fn number_hand(&mut self, room: &str, leg: &str, raised: bool) {
        let said = self.said.entry(room.to_string()).or_default();
        let order = raised.then(|| said.raise(leg));
        self.tell_hand(room, leg, hand_frame(leg, order), None);
    }

    /// A hand with its number, kept and told to the room's legs, to those of its other nodes (but `from`), and to its own
    /// page with no `from`, as that page's own state.
    fn tell_hand(&mut self, room: &str, leg: &str, frame: Json, from: Option<&str>) {
        self.said.entry(room.to_string()).or_default().keep(&frame);
        self.tell_own_hand(&LegKey::new(room, leg));
        self.spread(room, Some(leg), frame, None, from);
    }

    /// The page of the leg `key`, when it is here, hears of its own hand: its number, or that it is down.
    fn tell_own_hand(&self, key: &LegKey) {
        let Some(route) = self.routes.get(key) else { return };
        let order = self.said.get(&*key.room).and_then(|said| said.hands.get(&*key.leg));
        let mut frame = hand_frame(&key.leg, order.copied());
        if let Some(o) = frame.as_object_mut() {
            o.remove("from");
        }
        self.to_leg(key, route.generation, frame);
    }

    /// The frames that tell of `leg` in `room` ([`Said::of`]).
    fn said_of(&self, room: &str, leg: &str) -> Vec<Json> {
        self.said.get(room).map(|said| said.of(leg)).unwrap_or_default()
    }

    /// The `participant` frame of each other leg of the room connected now, to the leg `key`, each followed by what that
    /// leg said of itself; and of the other leg of a call on the direct path, which no `participant` tells of, only that.
    fn connected_to(&self, key: &LegKey, generation: u64) {
        let Some(route) = self.routes.get(key).filter(|r| r.generation == generation) else {
            return;
        };
        for other in self.connected.get(&*key.room).into_iter().flat_map(BTreeMap::keys) {
            if other.as_str() != &*key.leg {
                let frame = json!({"rtc": "participant", "callLegId": other, "connected": true, "to": &*key.leg});
                self.reply(&route.route, &key.room, frame);
                self.said_to(key, route, other);
            }
        }
        let direct = |other: &LegKey, r: &LegRoute| r.direct && other.room == key.room && other.leg != key.leg;
        for (other, _) in self.routes.iter().filter(|(other, r)| route.direct && direct(other, r)) {
            self.said_to(key, route, &other.leg);
        }
    }

    /// What `other` said of itself, to the leg `key` at `route`.
    fn said_to(&self, key: &LegKey, route: &LegRoute, other: &str) {
        for mut frame in self.said_of(&key.room, other) {
            // `callLegId` names the leg it is of, as in a relayed frame
            frame["to"] = json!(&*key.leg);
            self.reply(&route.route, &key.room, frame);
        }
    }

    /// A `participant` frame's leg is connected, or no longer, in the room's [`Self::connected`]: a leg of this node, or
    /// one the node `from` told of.
    fn note_participant(&mut self, room: &str, frame: &Json, from: Option<&str>) {
        if frame["rtc"] != "participant" {
            return;
        }
        let Some(leg) = frame["callLegId"].as_str() else {
            return;
        };
        let mut forget = frame["left"] == true;
        if frame["connected"] == true {
            self.connected
                .entry(room.to_string())
                .or_default()
                .insert(leg.to_string(), from.map(str::to_string));
        } else {
            if let Some(legs) = self.connected.get_mut(room) {
                legs.remove(leg);
                if legs.is_empty() {
                    self.connected.remove(room);
                }
            }
            forget |= from.is_some() && self.origins.contains_key(room);
        }
        if forget {
            self.forget_said(room, leg);
        }
    }

    fn forget_said(&mut self, room: &str, leg: &str) {
        if let Some(said) = self.said.get_mut(room) {
            said.mutes.remove(leg);
            said.hands.remove(leg);
        }
    }

    /// The room's link to `node` is gone: the legs that node told of are no longer connected here, which the legs here
    /// and on the room's other nodes are told. Not `node` itself, which may have linked again and knows its own. A leg node
    /// forgets what they said too: a hand that goes down meanwhile is not told here.
    fn forget_legs_of(&mut self, room: &str, node: &str) {
        let Some(legs) = self.connected.get_mut(room) else {
            return;
        };
        let gone: Vec<String> = legs
            .extract_if(.., |_, from| from.as_deref() == Some(node))
            .map(|(leg, _)| leg)
            .collect();
        if legs.is_empty() {
            self.connected.remove(room);
        }
        let leg_node = self.origins.get(room).is_some_and(|origin| origin == node);
        for leg in gone {
            if leg_node {
                self.forget_said(room, &leg);
            }
            let frame = json!({"rtc": "participant", "callLegId": leg, "connected": false});
            self.spread(room, None, frame, None, Some(node));
        }
    }

    /// Tells the call's media node of the legs connected here, as this leg node's link to it is up: a new link in the
    /// place of one still held there has it forget them ([`Self::forget_legs_of`]).
    fn tell_origin_connected(&self, room: &str, node: &str) {
        if self.origins.get(room).is_none_or(|origin| origin != node) {
            return;
        }
        let own = self.connected.get(room).into_iter().flatten();
        for (leg, _) in own.filter(|(_, from)| from.is_none()) {
            let frame = json!({"rtc": "participant", "callLegId": leg, "connected": true});
            self.send_node(node, room_frame_body(&self.own, node, room, Some(leg), &frame, None));
        }
    }

    fn follow_catchup(&self, key: &LegKey, generation: u64) {
        let room = key.room.as_ref();
        if self.stages.get(room).is_none_or(|s| s["stage"]["kind"] != "follow") {
            return;
        }
        if let Some(latest) = self.follows.get(room) {
            self.to_leg(key, generation, latest.clone());
        } else if let Some(origin) = self.origins.get(room) {
            let frame = json!({"rtc":"followQuery","leg":key.leg.as_ref()});
            self.send_node(origin, room_frame_body(&self.own, origin, room, None, &frame, None));
        }
    }

    /// The kept stage of `room` on its SFU room: whose screen is presented, and who gets it. The Assist presenter's
    /// video reaches guests only when its host let them watch (plans/archive/Assist-Presenter.md §2.10).
    fn present_stage(&mut self, room: &str) {
        let Some(frame) = self.stages.get(room) else {
            return;
        };
        let kind = &frame["stage"]["kind"];
        self.sfu.set_presentation(room, screen_leg(frame), *kind == "follow");
        let shared = frame["stage"]["callLegId"].as_str().filter(|_| *kind == "screen");
        super::watch::screen(room, shared);
        let members_only = *kind == "browser" && !self.presenter_guests.contains(room);
        self.sfu.set_members_screen_only(room, members_only);
    }

    /// A stage of the call services: kept and sent to the room's legs when it is newer than the one here (true).
    fn stage(&mut self, room: &str, frame: &Json) -> bool {
        let Some(revision) = frame["revision"].as_u64().filter(|n| *n > 0) else {
            return false;
        };
        if self
            .stages
            .get(room)
            .and_then(|f| f["revision"].as_u64())
            .is_some_and(|current| current >= revision)
        {
            return false;
        }
        if self.stages.get(room).is_none_or(|previous| {
            previous["stage"]["inkEpoch"] != frame["stage"]["inkEpoch"]
                || previous["stage"]["kind"] != frame["stage"]["kind"]
                || previous["stage"]["callLegId"] != frame["stage"]["callLegId"]
        }) || frame["stage"]["inkMode"] == "off"
        {
            self.ink.remove(room);
        }
        if self
            .stages
            .get(room)
            .is_none_or(|old| old["stage"]["followEpoch"] != frame["stage"]["followEpoch"])
            || !super::follows_frames(&frame["stage"])
        {
            self.follows.remove(room);
        }
        self.stages.insert(room.to_string(), frame.clone());
        self.present_stage(room);
        // The service sends to each participating media node after commit.
        self.to_room(room, None, frame.clone());
        true
    }

    /// The generation of a leg here: its SFU peer's, or a direct leg's route's.
    fn leg_generation(&self, key: &LegKey) -> Option<u64> {
        self.sfu
            .generation(key)
            .or_else(|| self.routes.get(key).filter(|r| r.direct).map(|r| r.generation))
    }

    /// A direct leg's `peer` frame (its offer, answer, an ICE candidate, ...) to the other direct leg of the room it
    /// names (`to`), and to no one else: both bound for the direct path, the sender at its current generation. A leg
    /// that is not on the direct path, or not here yet, gets nothing; the sender learns of it from the other's `hello`.
    fn peer(
        &mut self,
        route: &Route,
        room: &str,
        leg: &str,
        generation: u64,
        frame: &Json,
        now: Instant,
    ) -> Result<(), SfuError> {
        let key = LegKey::new(room, leg);
        let Some(own) = self.routes.get_mut(&key).filter(|r| r.direct) else {
            return Err(SfuError::UnknownLeg);
        };
        if own.generation != generation {
            return Err(SfuError::StaleGeneration);
        }
        if !own.peer.take(now) {
            let refused = json!({"rtc": "error", "callLegId": leg, "code": "rateLimited",
                "message": "too many frames for the other person: wait a moment"});
            self.reply(route, room, refused);
            return Ok(());
        }
        let to = frame.get("to").and_then(Json::as_str).unwrap_or_default();
        let to_key = LegKey::new(room, to);
        let other = match self.routes.get(&to_key) {
            Some(other) if other.direct && to != leg => other,
            // the other page is on the media server: this one is told to follow, as by the other's `relay`
            Some(_) if to != leg => {
                self.reply(
                    route,
                    room,
                    json!({"rtc": "peer", "kind": "relay", "from": to, "callLegId": leg}),
                );
                return Ok(());
            }
            _ => return Ok(()),
        };
        let Some(relayed) = peer_frame(leg, frame) else {
            return Err(SfuError::BadSdp(
                "a peer frame names its kind, with an offer, answer or candidate that fits".to_string(),
            ));
        };
        let other_generation = other.generation;
        let first_connected = relayed.get("kind").and_then(Json::as_str) == Some("connected")
            && self
                .routes
                .get_mut(&key)
                .is_some_and(|own| !std::mem::replace(&mut own.noted, true));
        if first_connected {
            // the two pages' own connection is up: the leg is in the call's media, as an SFU peer's Connected says
            super::note(
                self.factory,
                room,
                "org.moqui.call.CallServices.note#MediaEvent",
                vec![
                    ("callLegId", Value::string(leg)),
                    ("generation", Value::I64(i64::try_from(generation).unwrap_or(0))),
                    ("event", Value::string("connected")),
                ],
            );
        }
        self.to_leg(&to_key, other_generation, relayed);
        Ok(())
    }

    /// Whether a new leg `key` of a paired node's room (E12 keys) would pass that node's cap of legs at once (E16):
    /// one local node's calls do not take every leg the media node has. A leg already here (a rejoin) is not new.
    fn over_pairing_cap(&self, key: &LegKey) -> bool {
        let Some(node) = moqui_core::edge::media::split_room(&key.room).0 else {
            return false;
        };
        if self.pairing_legs == 0 || self.routes.contains_key(key) {
            return false;
        }
        let held = self
            .routes
            .keys()
            .filter(|other| moqui_core::edge::media::split_room(&other.room).0 == Some(node))
            .count();
        if held >= self.pairing_legs {
            tracing::warn!(
                "Call media: local node {node} has {held} legs here, its most (edge@call-legs-per-pairing); a new one \
                 is refused"
            );
            return true;
        }
        false
    }

    fn event(&mut self, event: SfuEvent) {
        match event {
            SfuEvent::Offer {
                key,
                generation,
                offer_id,
                sdp,
            } => {
                self.to_leg(
                    &key,
                    generation,
                    json!({"rtc": "offer", "offerId": offer_id, "sdp": sdp}),
                );
            }
            SfuEvent::Connected { key, generation } => {
                self.to_leg(&key, generation, json!({"rtc": "connected"}));
                let connected = json!({"rtc": "participant", "callLegId": &*key.leg, "connected": true});
                self.note_participant(&key.room, &connected, None);
                self.spread(&key.room, Some(&key.leg), connected, None, None);
                // the pages forgot it while its connection was gone: they are told again what it had said
                for frame in self.said_of(&key.room, &key.leg) {
                    self.spread(&key.room, Some(&key.leg), frame, None, None);
                }
                super::note(
                    self.factory,
                    &key.room,
                    "org.moqui.call.CallServices.note#MediaEvent",
                    vec![
                        ("callLegId", Value::string(&*key.leg)),
                        ("generation", Value::I64(i64::try_from(generation).unwrap_or(0))),
                        ("event", Value::string("connected")),
                    ],
                );
            }
            SfuEvent::Disconnected { key, generation } => {
                let current = self.routes.get(&key).is_some_and(|r| r.generation == generation);
                if current {
                    self.to_leg(&key, generation, json!({"rtc": "mediaLost"}));
                    let lost = json!({"rtc": "participant", "callLegId": &*key.leg, "connected": false});
                    self.note_participant(&key.room, &lost, None);
                    self.spread(&key.room, Some(&key.leg), lost, None, None);
                }
            }
            SfuEvent::Track {
                key,
                mid,
                kind,
                source,
                open,
            } => {
                let kind = match kind {
                    moqui_rtc::tap::Kind::Audio => "audio",
                    moqui_rtc::tap::Kind::Video => "video",
                };
                self.to_room(
                    &key.room,
                    None,
                    json!({"rtc": "track", "callLegId": &*key.leg, "mid": mid, "kind": kind, "source": source.as_str(), "open": open}),
                );
            }
            SfuEvent::Layer { key, publisher, layer } => {
                let generation = self.routes.get(&key).map_or(0, |r| r.generation);
                self.to_leg(
                    &key,
                    generation,
                    json!({"rtc": "layer", "publisher": &*publisher, "layer": layer.map(Layer::as_str)}),
                );
            }
            SfuEvent::ActiveSpeaker { room, leg } => {
                super::watch::speaker(&room, &leg);
                self.to_room(&room, None, json!({"rtc": "activeSpeaker", "speaker": &*leg}));
            }
            SfuEvent::Relay { room, node, message } => self.send_relay(&room, &node, &message),
            SfuEvent::RelayUp { room, node } => {
                tracing::debug!("call {room}: relay link to {node} connected");
                self.tell_origin_connected(&room, &node);
            }
            SfuEvent::RelayDown { room, node, reason } => self.relay_down(&room, &node, &reason),
            SfuEvent::Estimate { key, kbps } => {
                let generation = self.routes.get(&key).map_or(0, |r| r.generation);
                self.to_leg(&key, generation, json!({"rtc": "quality", "kbps": kbps}));
            }
        }
    }

    /// A message of the SFU for the node at the other end of a room's relay link.
    fn send_relay(&self, room: &str, node: &str, message: &RelayMessage) {
        let message = match serde_json::to_value(message) {
            Ok(message) => message,
            Err(e) => return tracing::warn!("call {room}: relay message not written: {e}"),
        };
        self.send_node(node, relay_body(&self.own, node, room, message));
    }

    /// A room's link ended. For a leg node: lost, its legs reconnect (and link again), and a room with phone legs here
    /// links again at once; refused or unreachable (it never connected), they go back to the call's node as they
    /// reconnect; closed by the origin (the call ended), they end. On either side the legs heard of over the link are no
    /// longer connected; nothing else is done for the others.
    fn relay_down(&mut self, room: &str, node: &str, reason: &str) {
        let leg_node = self.origins.get(room).is_some_and(|origin| origin == node);
        tracing::info!("call {room}: relay link to {node} ended: {reason}");
        if leg_node && reason == "ended" {
            return self.command(Command::CloseRoom { room: room.to_string() });
        }
        self.forget_legs_of(room, node);
        if !leg_node {
            return;
        }
        let pinned = reason.starts_with("refused") || reason == "unreachable";
        if reason != "lost" && !pinned {
            return;
        }
        let legs: Vec<(LegKey, u64)> = self
            .routes
            .iter()
            .filter(|(k, _)| &*k.room == room)
            .map(|(k, r)| (k.clone(), r.generation))
            .collect();
        for (key, generation) in legs {
            if pinned {
                super::note(
                    self.factory,
                    &key.room,
                    "org.moqui.call.CallServices.note#MediaEvent",
                    vec![
                        ("callLegId", Value::string(&*key.leg)),
                        ("generation", Value::I64(i64::try_from(generation).unwrap_or(0))),
                        ("event", Value::string("relayRefused")),
                    ],
                );
            }
            // the leg's peer goes: its socket hears mediaLost and joins again, with a new generation
            if self.sfu.generation(&key) == Some(generation) {
                let _ = self.sfu.leave(Instant::now(), &key, generation);
            }
        }
        // what is left here has no socket to reconnect: a phone's (SIP) leg, whose media stays on this node
        if self.sfu.legs(room).is_empty() {
            return;
        }
        if pinned {
            tracing::error!(
                "call {room}: the phone legs here are cut off from the call's media node {node} (link {reason})"
            );
        } else if let Err(e) = self.sfu.link(Instant::now(), room, node) {
            tracing::error!("call {room}: the phone legs here are not linked again to {node}: {e}");
        }
    }

    /// To every leg of the room, here and on the room's other nodes (W7), but `except`; not back to `from`. A notice goes
    /// with its kind, so the other nodes keep it for their legs that join later.
    fn spread(
        &self,
        room: &str,
        except: Option<&str>,
        frame: Json,
        notice: Option<(super::NoticeKind, bool)>,
        from: Option<&str>,
    ) {
        for (node, role, _) in self.sfu.relays(room) {
            // a leg node's frame goes on from the origin to the other leg nodes; a leg node sends only to its origin
            if from == Some(&*node) || (from.is_some() && role != RelayRole::Origin) {
                continue;
            }
            self.send_node(&node, room_frame_body(&self.own, &node, room, except, &frame, notice));
        }
        self.to_room(room, except, frame);
    }

    fn to_leg(&self, key: &LegKey, generation: u64, frame: Json) {
        let Some(r) = self.routes.get(key).filter(|r| r.generation == generation) else {
            return;
        };
        let mut frame = frame;
        if let Some(o) = frame.as_object_mut() {
            o.insert("callLegId".to_string(), Json::String(key.leg.to_string()));
        }
        self.reply(&r.route, &key.room, frame);
    }

    /// To every leg of the room, but `except`.
    fn to_room(&self, room: &str, except: Option<&str>, frame: Json) {
        for (key, r) in &self.routes {
            if frame["rtc"] == "follow" && !r.member_screen {
                continue;
            }
            // the sharer's page alone is asked for a picture of its share
            if frame["rtc"] == "assistLook" && frame["action"] == "ask" && frame["leg"].as_str() != Some(&key.leg) {
                continue;
            }
            if frame["rtc"] == "assistWatch" && frame["leg"].as_str() != Some(&key.leg) {
                continue;
            }
            if frame["rtc"] == "ink"
                && frame["action"] == "snapshot"
                && self
                    .stages
                    .get(room)
                    .is_none_or(|s| s["stage"]["callLegId"].as_str() != Some(&key.leg))
            {
                continue;
            }
            if &*key.room == room && except != Some(&*key.leg) {
                let mut f = frame.clone();
                if let Some(o) = f.as_object_mut() {
                    o.entry("callLegId".to_string())
                        .or_insert_with(|| Json::String(key.leg.to_string()));
                    o.insert("to".to_string(), Json::String(key.leg.to_string()));
                }
                self.reply(&r.route, room, f);
            }
        }
    }

    /// To the socket at `route`, naming the call by its id alone: a paired node's room is keyed by node too (E12), and
    /// its node checks the reply's topic against its own call id (`notws/rtc.rs` `deliver_edge_reply`).
    fn reply(&self, route: &Route, room: &str, frame: Json) {
        let call = call_of(room);
        let mut frame = frame;
        if let Some(o) = frame.as_object_mut() {
            o.insert("topic".to_string(), Json::String(format!("rtc:{call}")));
            o.insert("callSessionId".to_string(), Json::String(call.to_string()));
        }
        if route.node == self.own {
            #[cfg(test)]
            tests::sent(route.socket_id, &frame);
            crate::notws::rtc::note_stage(route.socket_id, &frame);
            crate::notws::push_to_socket(route.socket_id, frame.to_string());
            return;
        }
        self.send_node(
            &route.node,
            json!({"target": route.node, "kind": "reply", "socketId": route.socket_id, "frame": frame}),
        );
    }

    /// A message to another node on `rtc-signal`, to that node only.
    fn send_node(&self, node: &str, body: Json) {
        #[cfg(test)]
        tests::sent_node(node, &body);
        let Some(facade) = self.factory.entity() else { return };
        let message = TopicMessage {
            origin_id: moqui_core::notify::origin_id().to_string(),
            message_id: moqui_core::entity::uuid_v4().unwrap_or_default(),
            body,
        };
        if let Err(err) = moqui_core::cluster::send_to(&facade, node, RTC_SIGNAL, &message) {
            tracing::debug!("call signaling to {node} not sent: {}", err.message());
        }
    }
}

/// The notices of each room, one of each [`NoticeKind`], for the legs that join later.
#[derive(Default)]
pub(super) struct RoomNotices {
    rooms: HashMap<String, BTreeMap<NoticeKind, Json>>,
}

impl RoomNotices {
    /// The room's notice of this kind, or with `None` none.
    pub(super) fn set(&mut self, room: &str, kind: NoticeKind, frame: Option<Json>) {
        match frame {
            Some(frame) => {
                self.rooms.entry(room.to_string()).or_default().insert(kind, frame);
            }
            None => {
                if let Some(kinds) = self.rooms.get_mut(room) {
                    kinds.remove(&kind);
                    if kinds.is_empty() {
                        self.rooms.remove(room);
                    }
                }
            }
        }
    }

    /// The room's current notices, in kind order.
    pub(super) fn of(&self, room: &str) -> Vec<Json> {
        self.rooms
            .get(room)
            .map(|kinds| kinds.values().cloned().collect())
            .unwrap_or_default()
    }

    pub(super) fn room_closed(&mut self, room: &str) {
        self.rooms.remove(room);
    }
}

/// A `relay` message to the media node `node` of the room `room`. Between two media nodes (cluster members) the room
/// goes whole, as the room key: a paired node's room is keyed by node (E12), and its bare call id would name the
/// server's own call of that id. Only a browser's socket and the link's reply get the bare id ([`Driver::reply`]).
pub(super) fn relay_body(own: &str, node: &str, room: &str, message: Json) -> Json {
    json!({"target": node, "kind": "relay", "from": own, "callSessionId": room, "message": message})
}

/// A `roomFrame` message to the media node `node` of the room `room`, keyed whole as [`relay_body`].
pub(super) fn room_frame_body(
    own: &str,
    node: &str,
    room: &str,
    except: Option<&str>,
    frame: &Json,
    notice: Option<(super::NoticeKind, bool)>,
) -> Json {
    json!({"target": node, "kind": "roomFrame", "from": own, "callSessionId": room,
        "except": except, "frame": frame, "notice": notice.map(|(k, _)| k.as_str()),
        "keep": notice.is_some_and(|(_, keep)| keep)})
}

/// A page's picture of what Assist watches, to [`super::watch`], which drops one nobody asked for.
fn assist_picture(room: &str, leg: &str, frame: &Json) {
    use base64::Engine as _;
    let text = |name: &str| frame[name].as_str().unwrap_or_default();
    if let Ok(jpeg) = base64::engine::general_purpose::STANDARD.decode(text("jpeg")) {
        super::watch::picture(room, leg, text("what"), jpeg);
    }
}

/// What of a leg's `mute`, `hand`, `reaction` or `unpublish` frame goes to the call's other legs (SEC-COM-08): only the
/// fields that frame has, short, with `from` and `callLegId` the sender. None for any other frame.
pub(super) fn relayed_frame(op: &str, leg: &str, frame: &Json) -> Option<Json> {
    let flag = |name: &str| frame.get(name).and_then(Json::as_bool).unwrap_or(false);
    let short = |name: &str, max: usize| {
        frame
            .get(name)
            .and_then(Json::as_str)
            .filter(|text| text.len() <= max)
            .unwrap_or_default()
            .to_string()
    };
    let mut relay = match op {
        "mute" => json!({"audioMuted": flag("audioMuted"), "cameraOff": flag("cameraOff")}),
        "hand" => json!({"raised": flag("raised")}),
        "reaction" => json!({"emoji": short("emoji", MAX_REACTION)}),
        "unpublish" => json!({"mid": short("mid", 64), "source": short("source", 32)}),
        _ => return None,
    };
    let o = relay.as_object_mut()?;
    o.insert("rtc".to_string(), Json::String(op.to_string()));
    o.insert("from".to_string(), Json::String(leg.to_string()));
    o.insert("callLegId".to_string(), Json::String(leg.to_string()));
    Some(relay)
}

/// The frame of the hand of `leg`: up with its number, or down.
fn hand_frame(leg: &str, order: Option<u64>) -> Json {
    let mut frame = json!({"rtc": "hand", "from": leg, "callLegId": leg, "raised": order.is_some()});
    if let Some(order) = order {
        frame["handOrder"] = json!(order);
    }
    frame
}

/// Whether a join with `generation` may replace what a leg holds here (its SFU peer's or its route's generation), as
/// [`Sfu::join`] rules: only a newer one.
pub(super) fn newer_generation(held: Option<u64>, generation: u64) -> bool {
    held.is_none_or(|g| g < generation)
}

/// What of a direct leg's `peer` frame goes to the other page (plans/archive/Comms-Messaging.md §8.3 item 15): its kind, with the
/// SDP of an offer or answer and the line of a candidate, short, and `from` the sender. None for an unknown kind or one
/// whose SDP or candidate is missing or too long.
///
/// The kinds: `hello` (here, on the direct path) and `ready` (the answer to one), `offer`, `answer` and `candidate`
/// (the two pages' own negotiation and ICE), `connected` (their connection is up) and `relay` (this page moves the call
/// to the media server; the other follows).
pub(super) fn peer_frame(leg: &str, frame: &Json) -> Option<Json> {
    let kind = frame.get("kind").and_then(Json::as_str)?;
    let text = |name: &str, max: usize| {
        frame
            .get(name)
            .and_then(Json::as_str)
            .filter(|s| !s.is_empty() && s.len() <= max)
            .map(str::to_string)
    };
    let mut relay = match kind {
        "hello" | "ready" | "connected" | "relay" => json!({}),
        "offer" | "answer" => json!({"sdp": text("sdp", MAX_SDP)?}),
        "candidate" => json!({
            "candidate": text("candidate", MAX_CANDIDATE)?,
            "sdpMid": text("sdpMid", 32),
            "sdpMLineIndex": frame.get("sdpMLineIndex").and_then(Json::as_u64).filter(|i| *i < 64),
        }),
        _ => return None,
    };
    let o = relay.as_object_mut()?;
    o.insert("rtc".to_string(), Json::String("peer".to_string()));
    o.insert("kind".to_string(), Json::String(kind.to_string()));
    o.insert("from".to_string(), Json::String(leg.to_string()));
    Some(relay)
}

/// The call id of a room: a paired node's room is keyed by node and call (E12).
fn call_of(room: &str) -> &str {
    moqui_core::edge::media::split_room(room).1
}

/// A refused follow frame (`follow`): the page drops it quietly.
fn follow_refusal(id: &Json, code: &str) -> Json {
    json!({"rtc":"error","id":id,"code":code,"follow":true})
}

fn follow_order(frame: &Json) -> (u64, u64) {
    (
        frame["generation"].as_u64().unwrap_or(0),
        frame["sequence"].as_u64().unwrap_or(0),
    )
}

fn screen_leg(frame: &Json) -> Option<&str> {
    let stage = frame.get("stage")?;
    (stage["kind"] == "screen" || stage["kind"] == "follow" || stage["kind"] == "browser")
        .then(|| stage["callLegId"].as_str())
        .flatten()
}

fn with_id(mut frame: Json, id: &Json) -> Json {
    if !id.is_null() {
        if let Some(o) = frame.as_object_mut() {
            o.insert("id".to_string(), id.clone());
        }
    }
    frame
}

#[cfg(test)]
#[path = "driver_tests.rs"]
mod tests;
