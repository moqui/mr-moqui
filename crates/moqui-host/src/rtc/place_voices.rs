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
//! The thread of the voices of places ([`moqui_rtc::Voices`], docs/interfaces/WebRTC.md, Voices in a place). It runs beside the
//! driver of the calls (`driver.rs`), from the first line to the last, and sends on a clone of the calls' UDP socket. The
//! driver gives it the datagrams that are its own ([`PlaceVoices::knows`], [`PlaceVoices::datagram`]), and no work, nor a
//! failure, of this thread is one of the calls'.
//!
//! What it does is told it by the rooms of the notification socket (`notws/room/voice.rs`): the whole of who hears whom,
//! again and again ([`PlaceVoices::set`]), which is never refused, and the pages' own frames ([`PlaceVoices::frame`]).
//! Nothing of a line, a place or a user is written to a log here, at any level.

use std::collections::{HashMap, VecDeque};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::sync::{lock, wait_timeout};
use moqui_rtc::{checked_name, is_check, Proto, VoiceState, Voices, VoicesEvent, VoicesKnown, VoicesOutput};
use serde_json::{json, Value as Json};

use super::tcp::{self, Streams};

/// The pages' frames that wait, past which one is refused with `rate`.
const FRAMES: usize = 512;
/// The datagrams that wait, past which one is dropped, and how many more of those a connection stands on (STUN and DTLS).
const DATAGRAMS: usize = 2_048;
const CONNECTING: usize = 512;
/// A voice that waited longer is dropped: a crowd costs words, and nobody's connection.
const LATE: Duration = Duration::from_millis(60);
/// The datagrams taken before what they made is sent and a new state is looked for.
const A_TURN: usize = 64;
/// The longest wait, whatever the engine asks for.
const MAX_WAIT: Duration = Duration::from_millis(500);
/// An address is a call's for so long after a leg's check came from it, and so many of them are kept.
const CALLS_FOR: Duration = Duration::from_secs(30);
const CALLS_MOST: usize = 16_384;

/// Who hears whom, and the notification socket of each line's page.
#[derive(Clone, Debug, Default)]
pub(crate) struct State {
    pub(crate) voices: VoiceState,
    pub(crate) sockets: HashMap<Arc<str>, u64>,
}

/// A page's word on its connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Frame {
    Begin(String),
    Restart(String),
    Candidate(String),
    /// Fail as no input should make it.
    #[cfg(test)]
    Panic,
}

/// What the thread says.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Told {
    /// A frame for the page at a notification socket.
    Page { socket: u64, frame: Json },
    /// For the rooms: the line's connection is up, or the line is closed.
    Line { line: Arc<str>, is_up: bool },
}

/// The addresses that legs of calls checked from, kept by the driver: none of them becomes a line's, so nobody takes what comes
/// from there by a check of their own line that is said to come from it.
#[derive(Default)]
pub(super) struct OfCalls {
    checked: HashMap<SocketAddr, Instant>,
    swept: Option<Instant>,
}

impl OfCalls {
    /// The calls took a datagram from there.
    pub(super) fn took(&mut self, source: SocketAddr, data: &[u8], now: Instant) {
        if !is_check(data) {
            return;
        }
        if let Some(checked) = self.checked.get_mut(&source) {
            *checked = now;
            return;
        }
        let is_lately = |at: Instant| now.saturating_duration_since(at) < Duration::from_secs(1);
        if self.checked.len() >= CALLS_MOST && !self.swept.is_some_and(is_lately) {
            self.swept = Some(now);
            self.checked
                .retain(|_, checked| now.saturating_duration_since(*checked) < CALLS_FOR);
        }
        // those there stay, whoever makes up how many more
        if self.checked.len() < CALLS_MOST {
            self.checked.insert(source, now);
        }
    }

    pub(super) fn has(&self, source: SocketAddr, now: Instant) -> bool {
        let checked = self.checked.get(&source);
        checked.is_some_and(|checked| now.saturating_duration_since(*checked) < CALLS_FOR)
    }
}

/// Passes on what the thread says; false for a frame that no socket took.
pub(super) type Tell = Box<dyn Fn(Told) -> bool + Send + Sync>;

/// A datagram on its way from the driver.
enum Datagram {
    /// From where, whether that is no call's, and what.
    Udp(SocketAddr, bool, Vec<u8>),
    Tcp(tcp::Frame),
}

impl Datagram {
    fn data(&self) -> &[u8] {
        match self {
            Self::Udp(_, _, data) => data,
            Self::Tcp(frame) => &frame.data,
        }
    }

    /// It is let go; one of a connection that a line had taken counts for nothing against that.
    fn drop_it(self, is_known: bool) {
        if let Self::Tcp(frame) = self {
            frame.done(is_known);
        }
    }
}

/// The first byte of sound, and of nothing a connection stands on (RFC 7983).
fn is_sound(data: &[u8]) -> bool {
    data.first().is_some_and(|first| *first >= 64)
}

#[derive(Default)]
struct Queue {
    /// The newest state, in place of one not taken yet.
    state: Option<State>,
    /// The number of the last state.
    n: u64,
    frames: VecDeque<(Arc<str>, Frame)>,
    datagrams: VecDeque<(Datagram, Instant)>,
    /// The thread runs, or is on its way to.
    runs: bool,
    /// The media node stops: it does not start again.
    stopped: bool,
    thread: Option<JoinHandle<()>>,
}

/// What the thread takes in one turn.
#[derive(Default)]
struct Work {
    state: Option<State>,
    frames: VecDeque<(Arc<str>, Frame)>,
}

pub(crate) struct PlaceVoices {
    /// None once it is stopped: whoever still holds this does not hold the media port.
    socket: Mutex<Option<UdpSocket>>,
    /// The address browsers are told.
    pub(super) public: SocketAddr,
    /// The ICE-TCP address and the connections' writing halves, once its port opened.
    tcp: Mutex<Option<(SocketAddr, Streams)>>,
    tell: Tell,
    queue: Mutex<Queue>,
    wake: Condvar,
    /// As [`Queue::runs`], for the driver at each datagram.
    runs: AtomicBool,
    /// What the lines' datagrams are known by, as the engine told it last.
    known: Mutex<VoicesKnown>,
    /// The datagrams dropped, in and out.
    dropped: Arc<AtomicU64>,
}

/// The factory's running total of what was dropped, on its telemetry once: `moqui.rtc.voices.dropped`. There is no number of
/// lines, places or packets: beside the sign-ins it would say who talked.
pub(super) struct Dropped(pub(super) Arc<AtomicU64>);

impl Dropped {
    pub(super) fn of(factory: &ExecutionContextFactory) -> Arc<AtomicU64> {
        let slot = factory.extension(|factory| {
            let count = Arc::new(AtomicU64::new(0));
            let read = Arc::downgrade(&count);
            moqui_core::telemetry::for_factory(factory).observe_gauge("moqui.rtc.voices.dropped", move || {
                Some(read.upgrade()?.load(Ordering::Relaxed) as f64)
            });
            Self(count)
        });
        Arc::clone(&slot.0)
    }
}

impl PlaceVoices {
    /// The voices of a media node, with a clone of its socket and the address browsers are told.
    pub(super) fn new(socket: UdpSocket, public: SocketAddr, tell: Tell, dropped: Arc<AtomicU64>) -> Self {
        Self {
            socket: Mutex::new(Some(socket)),
            public,
            tcp: Mutex::default(),
            tell,
            queue: Mutex::default(),
            wake: Condvar::new(),
            runs: AtomicBool::new(false),
            known: Mutex::default(),
            dropped,
        }
    }

    /// ICE-TCP opened: the lines that begin from now on are offered `addr`.
    pub(super) fn set_tcp(&self, addr: SocketAddr, streams: Streams) {
        *lock(&self.tcp) = Some((addr, streams));
    }

    /// Take who hears whom from now on, in place of a state that waits. The first one with a line starts the thread.
    pub(crate) fn set(self: &Arc<Self>, state: State) {
        let mut queue = lock(&self.queue);
        // two who tell may come in another order than they decided
        if queue.stopped || queue.n >= state.voices.n {
            return;
        }
        queue.n = state.voices.n;
        if !queue.runs {
            if state.voices.lines.is_empty() {
                return;
            }
            let voices = Arc::clone(self);
            let thread = std::thread::Builder::new().name("moqui-rtc-voices".to_string());
            match thread.spawn(move || voices.run()) {
                // the one before it has ended
                Ok(thread) => queue.thread = Some(thread),
                Err(_) => {
                    tracing::error!("the voices of a place failed: noThread");
                    return;
                }
            }
            queue.runs = true;
            self.runs.store(true, Ordering::Release);
        }
        queue.state = Some(state);
        self.wake.notify_one();
    }

    /// Take a page's word on its line; refused, with the code it is told, when too many wait.
    pub(crate) fn frame(&self, line: &Arc<str>, frame: Frame) -> Result<(), &'static str> {
        let mut queue = lock(&self.queue);
        if !queue.runs {
            return Err("unknown");
        }
        if queue.frames.len() >= FRAMES {
            return Err("rate");
        }
        queue.frames.push_back((Arc::clone(line), frame));
        self.wake.notify_one();
        Ok(())
    }

    /// Whether the datagram is a line's, without asking the calls: a check by the connection it names, wherever it comes from,
    /// and anything else by where it comes from.
    pub(super) fn knows(&self, proto: Proto, source: SocketAddr, data: &[u8]) -> bool {
        if !self.runs.load(Ordering::Acquire) {
            return false;
        }
        if is_check(data) {
            return checked_name(data).is_some_and(|name| lock(&self.known).names.contains(&name));
        }
        lock(&self.known).addresses.contains(&(proto, source))
    }

    /// A UDP datagram that is a line's, or none of the calls'; `is_free` when the address it came from is no call's.
    pub(super) fn datagram(&self, source: SocketAddr, is_free: bool, data: &[u8]) {
        if self.runs.load(Ordering::Acquire) {
            self.put(Datagram::Udp(source, is_free, data.to_vec()));
        }
    }

    /// One of an ICE-TCP connection.
    pub(super) fn tcp_datagram(&self, frame: tcp::Frame) {
        if self.runs.load(Ordering::Acquire) {
            self.put(Datagram::Tcp(frame));
        } else {
            frame.done(false);
        }
    }

    fn put(&self, datagram: Datagram) {
        let most = if is_sound(datagram.data()) {
            DATAGRAMS
        } else {
            DATAGRAMS + CONNECTING
        };
        let mut queue = lock(&self.queue);
        if queue.datagrams.len() >= most {
            drop(queue);
            self.count_dropped();
            let is_known = matches!(&datagram, Datagram::Tcp(frame)
                if lock(&self.known).addresses.contains(&(Proto::Tcp, frame.conn.from)));
            datagram.drop_it(is_known);
            return;
        }
        let waits = !queue.datagrams.is_empty();
        queue.datagrams.push_back((datagram, Instant::now()));
        if !waits {
            self.wake.notify_one();
        }
    }

    fn count_dropped(&self) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
    }

    /// Take datagrams of `known`, a line's address, and have no thread that would work them.
    #[cfg(test)]
    pub(super) fn stand_still_for_test(&self, known: SocketAddr) {
        self.runs.store(true, Ordering::Release);
        lock(&self.known).addresses.insert((Proto::Udp, known));
    }

    /// The datagrams that wait, and those dropped.
    #[cfg(test)]
    pub(super) fn counts_for_test(&self) -> (usize, u64) {
        (lock(&self.queue).datagrams.len(), self.dropped.load(Ordering::Relaxed))
    }

    /// Begin to stop: nobody hears anybody any more.
    pub(super) fn close(&self) {
        lock(&self.queue).stopped = true;
        self.wake.notify_one();
    }

    /// Stop, wait for the thread, and let the media port go.
    pub(super) fn stop(&self) {
        self.close();
        let thread = lock(&self.queue).thread.take();
        // the thread itself may be the last that holds the factory, and so stop the node
        let thread = thread.filter(|thread| thread.thread().id() != std::thread::current().id());
        if thread.is_some_and(|thread| thread.join().is_err()) {
            tracing::error!("the voices of a place failed: atStop");
        }
        *lock(&self.socket) = None;
    }

    // ---- the thread ----

    fn run(&self) {
        let mut turns = Turns::new(self.public);
        while let Some(work) = self.wait(&mut turns) {
            let turned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.turn(&mut turns, work)));
            if turned.is_err() {
                tracing::error!("the voices of a place failed: panic");
                let sockets = std::mem::take(&mut turns.sockets);
                turns.batch.drain(..).for_each(|(datagram, _)| datagram.drop_it(true));
                turns = Turns::new(self.public);
                *lock(&self.known) = VoicesKnown::default();
                for (line, socket) in sockets {
                    self.lost(&line, socket);
                }
            }
        }
        // those left when the media node stops
        for (line, socket) in turns.sockets {
            self.lost(&line, socket);
        }
    }

    /// Wait for something to do. None ends the thread: the media node stops, or no line is left.
    fn wait(&self, turns: &mut Turns) -> Option<Work> {
        let mut queue = lock(&self.queue);
        loop {
            let is_over = queue.stopped || (queue.state.is_none() && turns.voices.is_empty());
            if is_over {
                queue.runs = false;
                self.runs.store(false, Ordering::Release);
                queue.frames.clear();
                // before another thread learns any
                *lock(&self.known) = VoicesKnown::default();
                let left: Vec<_> = queue.datagrams.drain(..).chain(turns.batch.drain(..)).collect();
                drop(queue);
                left.into_iter().for_each(|(datagram, _)| datagram.drop_it(false));
                return None;
            }
            let left = turns.next.map_or(MAX_WAIT, |next| {
                next.saturating_duration_since(Instant::now()).min(MAX_WAIT)
            });
            let waits = queue.state.is_some() || !queue.frames.is_empty() || !queue.datagrams.is_empty();
            if waits || !turns.batch.is_empty() || left.is_zero() {
                turns.batch.append(&mut queue.datagrams);
                return Some(Work {
                    state: queue.state.take(),
                    frames: std::mem::take(&mut queue.frames),
                });
            }
            queue = wait_timeout(&self.wake, queue, left).0;
        }
    }

    fn turn(&self, turns: &mut Turns, work: Work) {
        if let Some(state) = work.state {
            if let Some((addr, _)) = &*lock(&self.tcp) {
                turns.voices.set_tcp_candidates(vec![*addr]);
            }
            if turns.voices.set(Instant::now(), &state.voices) {
                turns.sockets = state.sockets;
            }
        }
        for (line, frame) in work.frames {
            self.answer(turns, &line, frame);
        }
        for _ in 0..A_TURN {
            let Some((datagram, at)) = turns.batch.pop_front() else {
                break;
            };
            self.take(turns, datagram, at);
        }
        turns.voices.handle_timeout(Instant::now());
        self.flush(turns);
        if let Some(known) = turns.voices.take_known() {
            *lock(&self.known) = known;
        }
    }

    fn answer(&self, turns: &mut Turns, line: &Arc<str>, frame: Frame) {
        let answer = match frame {
            Frame::Begin(sdp) => turns.voices.begin(Instant::now(), line, &sdp).map(Some),
            Frame::Restart(sdp) => turns.voices.restart(line, &sdp).map(Some),
            Frame::Candidate(candidate) => turns.voices.candidate(line, &candidate).map(|()| None),
            #[cfg(test)]
            Frame::Panic => panic!("as the test has it"),
        };
        let Some(socket) = turns.sockets.get(line).copied() else {
            return;
        };
        let mut frame = json!({ "room": "voice", "line": &**line });
        match answer {
            Ok(Some(sdp)) => frame["answer"] = json!(sdp),
            Ok(None) => return,
            Err(err) => frame["error"] = json!(err.code()),
        }
        let _ = (self.tell)(Told::Page { socket, frame });
    }

    fn take(&self, turns: &mut Turns, datagram: Datagram, at: Instant) {
        if is_sound(datagram.data()) && at.elapsed() > LATE {
            self.count_dropped();
            datagram.drop_it(true);
            return;
        }
        let now = Instant::now();
        let voices = &mut turns.voices;
        let is_taken = match &datagram {
            Datagram::Udp(source, is_free, data) => {
                voices.handle_receive(now, Proto::Udp, *source, self.public, data, *is_free)
            }
            // nobody sends on a connection of another's
            Datagram::Tcp(frame) => {
                let to = lock(&self.tcp).as_ref().map(|(addr, _)| *addr);
                to.is_some_and(|to| voices.handle_receive(now, Proto::Tcp, frame.conn.from, to, &frame.data, true))
            }
        };
        if let Datagram::Tcp(frame) = datagram {
            frame.done(is_taken);
        }
    }

    /// Send and tell what the engine has.
    fn flush(&self, turns: &mut Turns) {
        loop {
            match turns.voices.poll_output() {
                VoicesOutput::Transmit(t) if t.proto == Proto::Tcp => {
                    if let Some((_, streams)) = &*lock(&self.tcp) {
                        tcp::send(streams, t.destination, &t.contents);
                    }
                }
                VoicesOutput::Transmit(t) => {
                    let socket = lock(&self.socket);
                    let sent = socket
                        .as_ref()
                        .map(|socket| send_now(socket, t.destination, &t.contents));
                    if sent.is_some_and(|sent| sent.is_err()) {
                        self.count_dropped();
                    }
                }
                VoicesOutput::Event(VoicesEvent::Connected { line }) => {
                    if let Some(socket) = turns.sockets.get(&line).copied() {
                        let frame = json!({ "room": "voice", "line": &*line, "is": "connected" });
                        let _ = (self.tell)(Told::Page { socket, frame });
                        let _ = (self.tell)(Told::Line { line, is_up: true });
                    }
                }
                VoicesOutput::Event(VoicesEvent::Lost { line }) => {
                    if let Some(socket) = turns.sockets.remove(&line) {
                        self.lost(&line, socket);
                    }
                }
                VoicesOutput::Event(VoicesEvent::Slots { line, slots }) => {
                    let Some(socket) = turns.sockets.get(&line).copied() else {
                        continue;
                    };
                    let frame = json!({ "room": "voice", "line": &*line, "slots": slots });
                    if !(self.tell)(Told::Page { socket, frame }) {
                        // a page that does not know whose voice it plays is to play none
                        turns.voices.close(&line);
                        turns.sockets.remove(&line);
                        self.lost(&line, socket);
                    }
                }
                VoicesOutput::Timeout(at) => {
                    turns.next = at;
                    return;
                }
            }
        }
    }

    fn lost(&self, line: &Arc<str>, socket: u64) {
        let frame = json!({ "room": "voice", "line": &**line, "is": "lost" });
        let _ = (self.tell)(Told::Page { socket, frame });
        let _ = (self.tell)(Told::Line {
            line: Arc::clone(line),
            is_up: false,
        });
    }
}

/// What the thread keeps from turn to turn.
struct Turns {
    voices: Voices,
    sockets: HashMap<Arc<str>, u64>,
    batch: VecDeque<(Datagram, Instant)>,
    next: Option<Instant>,
}

impl Turns {
    fn new(public: SocketAddr) -> Self {
        Self {
            voices: Voices::new(vec![public]),
            sockets: HashMap::new(),
            batch: VecDeque::new(),
            next: None,
        }
    }
}

/// Send a datagram without waiting for room: the socket is the calls' too, and whether it waits is theirs to set.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn send_now(socket: &UdpSocket, to: SocketAddr, data: &[u8]) -> std::io::Result<usize> {
    socket2::SockRef::from(socket).send_to_with_flags(data, &to.into(), libc::MSG_DONTWAIT)
}

/// Elsewhere there is no flag for one send (macOS takes `MSG_DONTWAIT` for reads alone), and a UDP buffer that is full is an
/// error at once.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn send_now(socket: &UdpSocket, to: SocketAddr, data: &[u8]) -> std::io::Result<usize> {
    socket.send_to(data, to)
}

#[cfg(test)]
#[path = "place_voices_tests.rs"]
mod tests;
