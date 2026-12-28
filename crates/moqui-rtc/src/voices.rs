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

//! The voices of people in a place (docs/interfaces/WebRTC.md, Voices in a place): each page has one line, a peer connection
//! with its microphone and [`VOICE_SLOTS`] voices to hear, and is sent of those it may hear the nearest who talk. It is no
//! room of the calls' [`crate::Sfu`], and has nothing that could take a voice out or put one in: no tap, no injected source,
//! no relay, and no video.
//!
//! Who hears whom is not decided here. The caller tells the whole of it again and again ([`VoiceState`]), and a voice goes on
//! only while both sides are told yes: the listener `hears` the speaker and the speaker `lets` the listener. A line that is
//! not in the state is closed, after [`SILENT_AFTER`] without a state nobody hears anybody, and after [`CLOSED_AFTER`] all
//! lines are closed.
//!
//! The page makes the only offer: one line to send on and [`VOICE_SLOTS`] to receive on. Who is on which of those changes
//! with no word of SDP, and the page is told ([`VoicesEvent::Slots`]) before the first sound of another speaker.
//!
//! As the rest of the crate it has no socket, thread or clock: datagrams go in ([`Voices::handle_receive`]), the time after
//! them ([`Voices::handle_timeout`]), and then what is to be sent and told comes out ([`Voices::poll_output`]).

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use str0m::change::SdpOffer;
use str0m::ice::StunMessage;
use str0m::media::{Direction, Frequency, MediaData, MediaKind, MediaTime, Mid};
use str0m::net::{Receive, TcpType};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

use crate::allowance::Allowance;
use crate::sfu::{browser_sdp, mdns_candidate, sdp_candidates, Proto, Transmit};

/// The voices one page is sent at once.
pub const VOICE_SLOTS: usize = 8;
/// The longest SDP of a page, and its longest candidate, in bytes.
pub const MAX_VOICE_SDP: usize = 64 * 1024;
pub const MAX_VOICE_CANDIDATE: usize = 1_024;
/// The candidates taken of a page, in its SDP and after. None is needed: a page's own checks say where it is.
const MAX_CANDIDATES: usize = 256;
/// The datagrams of one line taken in a second: a voice is fifty, and as many again of everything else.
const PACKETS_A_SECOND: u32 = 150;
/// The longest frame passed on. Opus as browsers send a voice has 80 bytes.
const FRAME_BYTES: usize = 400;
/// Without a state for this long nobody hears anybody, and after the second all lines are closed.
const SILENT_AFTER: Duration = Duration::from_secs(3);
const CLOSED_AFTER: Duration = Duration::from_secs(10);
/// Who was this loud (in dBov) within this time talks, and may have a slot.
const TALKS_ABOVE: i8 = -50;
const TALKS_FOR: Duration = Duration::from_secs(1);
/// How long a slot is quiet between two speakers, so that the page knows whose voice it plays.
const QUIET: Duration = Duration::from_millis(200);
/// An address is the line's whose check came from it first, until none came for this long: a page checks each few seconds.
const HELD_FOR: Duration = Duration::from_secs(30);
/// The addresses kept of one line, those it was checked from last.
const ADDRESSES: usize = 8;
/// The checks of one line from addresses that are not its own, past which it is closed: the connection keeps each of them.
const MAX_STRANGE: usize = 512;

/// Whose an address is that a line was checked from.
enum Learned {
    /// The line's, now if not before.
    Own,
    /// Another's.
    Anothers,
    /// One address too many for the line.
    TooMany,
}

/// Samples of a frame of 20 ms.
const FRAME_SAMPLES: u64 = 960;
/// How long a line waits for a packet that is late, as the calls do ([`crate::SfuConfig::audio_reorder_wait`]).
const REORDER_WAIT: Duration = Duration::from_millis(120);
/// The passes of one drive: what is passed on makes the listeners' lines have work, and those have none for others.
const MAX_PASSES: usize = 8;

/// All of who hears whom: what is not in it is not so.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoiceState {
    /// Greater than that of the state before; an older one is not taken.
    pub n: u64,
    pub lines: Vec<VoiceLine>,
}

/// One page's line in a [`VoiceState`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoiceLine {
    pub line: Arc<str>,
    /// What the others' pages call who is at it, for their slots.
    pub id: u32,
    /// Their microphone is on.
    pub speaks: bool,
    /// The lines they may hear, the nearest first.
    pub hears: Vec<Arc<str>>,
    /// The lines that may hear them.
    pub lets: Vec<Arc<str>>,
}

/// What the caller passes on to the page of the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoicesEvent {
    Connected {
        line: Arc<str>,
    },
    /// The line is closed: its connection failed, or no state came.
    Lost {
        line: Arc<str>,
    },
    /// Whose voice each of the page's receiving lines has now, 0 for nobody.
    Slots {
        line: Arc<str>,
        slots: [u32; VOICE_SLOTS],
    },
}

#[derive(Debug)]
pub enum VoicesOutput {
    Transmit(Transmit),
    Event(VoicesEvent),
    /// Nothing more until this time or the next input; none while there is no line.
    Timeout(Option<Instant>),
}

/// Why something of a page was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoicesError {
    BadSdp,
    /// The offer is not one line to send a voice on and [`VOICE_SLOTS`] to receive one.
    NotVoice,
    TooLarge,
    /// There is no such line, or it had its first offer.
    Unknown,
}

impl VoicesError {
    /// The code the page is told.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::BadSdp => "badSdp",
            Self::NotVoice => "notVoice",
            Self::TooLarge => "tooLarge",
            Self::Unknown => "unknown",
        }
    }
}

/// Which datagrams are the lines' ([`Voices::take_known`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoicesKnown {
    /// The addresses their sound and handshakes come from.
    pub addresses: HashSet<(Proto, SocketAddr)>,
    /// The names of their ICE sessions, which a check carries ([`checked_name`]).
    pub names: HashSet<String>,
}

/// Whether a datagram is one of STUN, by its first byte (RFC 7983): a check of a connection, and none of its sound.
#[must_use]
pub fn is_check(data: &[u8]) -> bool {
    data.first().is_some_and(|first| *first < 4)
}

/// The name of the ICE session at this end that a check is for. It says nothing of who sent it.
#[must_use]
pub fn checked_name(data: &[u8]) -> Option<String> {
    let check = StunMessage::parse(data).ok()?;
    check.split_username().map(|(own, _)| own.to_string())
}

/// A line's number here, as its name is long and secret.
type Key = u64;

/// The frames of microphones that are to be passed on.
type Heard = VecDeque<(Key, Box<MediaData>)>;

/// One of a page's receiving lines.
struct Slot {
    mid: Mid,
    speaker: Option<Key>,
    /// The next frame is the speaker's first here.
    is_new: bool,
    /// Nothing is sent before.
    quiet: Option<Instant>,
    /// The last time stamp sent, when, and whose it was.
    last: Option<(u64, Instant, Key)>,
    /// What is added to the speaker's time stamps: each page counts from a number of its own, and the receiver sees one
    /// stream.
    offset: u64,
}

impl Slot {
    fn give(&mut self, speaker: Key, now: Instant) {
        self.speaker = Some(speaker);
        self.is_new = true;
        self.quiet = self
            .last
            .filter(|(_, at, whose)| *whose != speaker && now.saturating_duration_since(*at) < TALKS_FOR)
            .map(|_| now + QUIET);
    }

    /// The time stamp to send for the speaker's `time`: another speaker's go on from the last one's, by the time that went by.
    fn time_of(&mut self, speaker: Key, time: u64, now: Instant) -> u64 {
        if self.is_new {
            self.offset = self.last.map_or(0, |(last, at, _)| {
                let gone = now.saturating_duration_since(at).as_micros() * 48 / 1_000;
                let gone = u64::try_from(gone).unwrap_or(u64::MAX).max(FRAME_SAMPLES);
                last.wrapping_add(gone).wrapping_sub(time)
            });
            self.is_new = false;
        }
        let time = time.wrapping_add(self.offset);
        self.last = Some((time, now, speaker));
        time
    }
}

/// A line's connection, from its first offer.
struct Peer {
    rtc: Rtc,
    /// The lines of its offer, in their order: the microphone's, then the slots'.
    mids: Vec<Mid>,
    slots: Vec<Slot>,
    told: [u32; VOICE_SLOTS],
    connected: bool,
    allowance: Allowance,
    candidates: usize,
    /// The checks from addresses that were not the line's.
    strange: usize,
    /// The name of its ICE session at this end.
    name: String,
    deadline: Instant,
}

/// The line an address is of, and when its last check came from there.
struct Holder {
    key: Key,
    checked: Instant,
}

struct Line {
    name: Arc<str>,
    id: u32,
    speaks: bool,
    /// The lines it may hear, each with how many are nearer.
    hears: HashMap<Key, usize>,
    /// The lines its voice goes to while its microphone is on: both sides say so.
    to: Vec<Key>,
    /// When it was last heard talking.
    loud: Option<Instant>,
    /// It had its first offer.
    begun: bool,
    peer: Option<Peer>,
}

impl Line {
    fn talks(&self, now: Instant) -> bool {
        self.loud
            .is_some_and(|at| now.saturating_duration_since(at) < TALKS_FOR)
    }
}

/// The lines of a server's places.
#[derive(Default)]
pub struct Voices {
    udp: Vec<SocketAddr>,
    tcp: Vec<SocketAddr>,
    lines: HashMap<Key, Line>,
    names: HashMap<Arc<str>, Key>,
    last_key: Key,
    n: u64,
    told: Option<Instant>,
    by_addr: HashMap<(Proto, SocketAddr), Holder>,
    swept: Option<Instant>,
    /// What the lines are known by is another than was told ([`Voices::take_known`]).
    known_changed: bool,
    deadlines: BTreeSet<(Instant, Key)>,
    /// Those with something to do.
    pending: BTreeSet<Key>,
    out: VecDeque<VoicesOutput>,
}

impl Voices {
    /// With the UDP addresses pages send to.
    #[must_use]
    pub fn new(udp: Vec<SocketAddr>) -> Self {
        Self { udp, ..Self::default() }
    }

    /// The ICE-TCP addresses, for the lines that begin after this.
    pub fn set_tcp_candidates(&mut self, tcp: Vec<SocketAddr>) {
        self.tcp = tcp;
    }

    /// No line is there.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Take who hears whom from now on. False for a state that is older than the last.
    pub fn set(&mut self, now: Instant, state: &VoiceState) -> bool {
        if state.n <= self.n {
            return false;
        }
        self.n = state.n;
        self.told = Some(now);
        let named: HashSet<&Arc<str>> = state.lines.iter().map(|line| &line.line).collect();
        let gone: Vec<Key> = self
            .names
            .iter()
            .filter(|(name, _)| !named.contains(name))
            .map(|(_, key)| *key)
            .collect();
        for key in gone {
            self.remove(key);
        }
        for line in &state.lines {
            let key = self.key_of(&line.line);
            if let Some(known) = self.lines.get_mut(&key) {
                known.id = line.id;
                known.speaks = line.speaks;
            }
        }
        for line in &state.lines {
            let hears = line.hears.iter().enumerate();
            let hears = hears
                .filter_map(|(at, name)| Some((*self.names.get(name)?, at)))
                .collect();
            if let Some(known) = self.names.get(&line.line).and_then(|key| self.lines.get_mut(key)) {
                known.hears = hears;
            }
        }
        for line in &state.lines {
            let Some(key) = self.names.get(&line.line).copied() else {
                continue;
            };
            let hear_it = |other: &Key| {
                self.lines
                    .get(other)
                    .is_some_and(|other| other.hears.contains_key(&key))
            };
            let lets = line.lets.iter().filter_map(|name| self.names.get(name).copied());
            let to: Vec<Key> = lets
                .filter(|other| line.speaks && *other != key && hear_it(other))
                .collect();
            if let Some(known) = self.lines.get_mut(&key) {
                known.to = to;
                if !known.speaks {
                    known.loud = None;
                }
            }
        }
        self.settle();
        true
    }

    fn key_of(&mut self, name: &Arc<str>) -> Key {
        if let Some(key) = self.names.get(name) {
            return *key;
        }
        self.last_key += 1;
        self.names.insert(Arc::clone(name), self.last_key);
        let line = Line {
            name: Arc::clone(name),
            id: 0,
            speaks: false,
            hears: HashMap::new(),
            to: Vec::new(),
            loud: None,
            begun: false,
            peer: None,
        };
        self.lines.insert(self.last_key, line);
        self.last_key
    }

    /// Take from each slot who may not be heard on it any more, and tell the pages.
    fn settle(&mut self) {
        let mut free: Vec<(Key, usize)> = Vec::new();
        for (key, line) in &self.lines {
            for (at, slot) in line.peer.iter().flat_map(|peer| peer.slots.iter().enumerate()) {
                let Some(speaker) = slot.speaker else { continue };
                if self.lines.get(&speaker).is_none_or(|speaker| !speaker.to.contains(key)) {
                    free.push((*key, at));
                }
            }
        }
        for (key, at) in free {
            if let Some(peer) = self.lines.get_mut(&key).and_then(|line| line.peer.as_mut()) {
                peer.slots[at].speaker = None;
            }
        }
        let keys: Vec<Key> = self.lines.keys().copied().collect();
        for key in keys {
            self.tell_slots(key);
        }
    }

    fn tell_slots(&mut self, key: Key) {
        let Some(peer) = self.lines.get(&key).and_then(|line| line.peer.as_ref()) else {
            return;
        };
        let mut slots = [0; VOICE_SLOTS];
        for (told, slot) in slots.iter_mut().zip(&peer.slots) {
            let speaker = slot.speaker.and_then(|speaker| self.lines.get(&speaker));
            *told = speaker.map_or(0, |speaker| speaker.id);
        }
        let Some(line) = self.lines.get_mut(&key) else { return };
        let Some(peer) = line.peer.as_mut().filter(|peer| peer.told != slots) else {
            return;
        };
        peer.told = slots;
        self.out.push_back(VoicesOutput::Event(VoicesEvent::Slots {
            line: Arc::clone(&line.name),
            slots,
        }));
    }

    fn remove(&mut self, key: Key) {
        let Some(line) = self.lines.remove(&key) else { return };
        self.names.remove(&line.name);
        self.pending.remove(&key);
        self.by_addr.retain(|_, holder| holder.key != key);
        self.known_changed = true;
        if let Some(peer) = line.peer {
            self.deadlines.remove(&(peer.deadline, key));
        }
        for other in self.lines.values_mut() {
            other.to.retain(|to| *to != key);
        }
    }

    /// Close a line at once; its page is told nothing.
    pub fn close(&mut self, line: &str) {
        if let Some(key) = self.names.get(line).copied() {
            self.remove(key);
            self.settle();
        }
    }

    /// The first offer of a line, which has one alone: the answer.
    ///
    /// # Errors
    ///
    /// The offer is not one for voices, or the line is not of the last state or has begun.
    pub fn begin(&mut self, now: Instant, line: &str, offer: &str) -> Result<String, VoicesError> {
        let mids = lines_of(offer)?;
        let key = *self.names.get(line).ok_or(VoicesError::Unknown)?;
        let known = self.lines.get_mut(&key).filter(|line| !line.begun);
        let known = known.ok_or(VoicesError::Unknown)?;
        let offer = browser_sdp(offer);
        let candidates = sdp_candidates(&offer);
        if candidates > MAX_CANDIDATES {
            return Err(VoicesError::BadSdp);
        }
        let offer = SdpOffer::from_sdp_string(&offer).map_err(|_| VoicesError::BadSdp)?;
        // from here on it costs a certificate
        known.begun = true;
        let mut rtc = Rtc::builder()
            .set_ice_lite(true)
            .clear_codecs()
            .enable_opus(true, false)
            .set_reordering_timeout_audio(Some(REORDER_WAIT))
            .build(now);
        for addr in &self.udp {
            rtc.add_local_candidate(Candidate::host(*addr, "udp").map_err(|_| VoicesError::BadSdp)?);
        }
        for addr in &self.tcp {
            let candidate = Candidate::builder().tcp().host(*addr).tcptype(TcpType::Passive);
            rtc.add_local_candidate(candidate.build().map_err(|_| VoicesError::BadSdp)?);
        }
        let answer = rtc.sdp_api().accept_offer(offer).map_err(|_| VoicesError::BadSdp)?;
        if !is_as_offered(&rtc, &mids) {
            return Err(VoicesError::NotVoice);
        }
        let slot = |mid: &Mid| Slot {
            mid: *mid,
            speaker: None,
            is_new: false,
            quiet: None,
            last: None,
            offset: 0,
        };
        let name = ice_name(&mut rtc);
        known.peer = Some(Peer {
            rtc,
            slots: mids[1..].iter().map(slot).collect(),
            mids,
            told: [0; VOICE_SLOTS],
            connected: false,
            allowance: Allowance::default(),
            candidates,
            strange: 0,
            name,
            deadline: now,
        });
        self.known_changed = true;
        self.pending.insert(key);
        Ok(answer.to_sdp_string())
    }

    /// A later offer of the same lines, with new ICE credentials: the answer.
    ///
    /// # Errors
    ///
    /// The offer is not of the lines the page began with, or the line has no connection.
    pub fn restart(&mut self, line: &str, offer: &str) -> Result<String, VoicesError> {
        let mids = lines_of(offer)?;
        let key = *self.names.get(line).ok_or(VoicesError::Unknown)?;
        let peer = self.lines.get_mut(&key).and_then(|line| line.peer.as_mut());
        let peer = peer.ok_or(VoicesError::Unknown)?;
        if peer.mids != mids {
            return Err(VoicesError::NotVoice);
        }
        let offer = browser_sdp(offer);
        peer.candidates += sdp_candidates(&offer);
        if peer.candidates > MAX_CANDIDATES {
            return Err(VoicesError::BadSdp);
        }
        let offer = SdpOffer::from_sdp_string(&offer).map_err(|_| VoicesError::BadSdp)?;
        let answer = peer.rtc.sdp_api().accept_offer(offer);
        peer.name = ice_name(&mut peer.rtc);
        self.known_changed = true;
        self.pending.insert(key);
        let answer = answer.map_err(|_| VoicesError::BadSdp)?;
        if !is_as_offered(&peer.rtc, &mids) {
            self.lose(key);
            return Err(VoicesError::NotVoice);
        }
        Ok(answer.to_sdp_string())
    }

    /// A candidate of the page (`candidate:...`).
    ///
    /// # Errors
    ///
    /// It is none, or the line has no connection.
    pub fn candidate(&mut self, line: &str, candidate: &str) -> Result<(), VoicesError> {
        if candidate.len() > MAX_VOICE_CANDIDATE {
            return Err(VoicesError::TooLarge);
        }
        let key = *self.names.get(line).ok_or(VoicesError::Unknown)?;
        let peer = self.lines.get_mut(&key).and_then(|line| line.peer.as_mut());
        let peer = peer.ok_or(VoicesError::Unknown)?;
        let text = candidate.strip_prefix("a=").unwrap_or(candidate);
        if mdns_candidate(text) || peer.candidates >= MAX_CANDIDATES {
            return Ok(());
        }
        let candidate = Candidate::from_sdp_string(text).map_err(|_| VoicesError::BadSdp)?;
        peer.candidates += 1;
        peer.rtc.add_remote_candidate(candidate);
        self.pending.insert(key);
        Ok(())
    }

    /// A datagram came. False when no line takes it. An address that is not `is_free` is somebody else's: what comes from it is
    /// taken as it is, and it becomes no line's.
    pub fn handle_receive(
        &mut self,
        now: Instant,
        proto: Proto,
        source: SocketAddr,
        destination: SocketAddr,
        contents: &[u8],
        is_free: bool,
    ) -> bool {
        let (is_check, name) = (is_check(contents), checked_name(contents));
        let from = (proto, source);
        let Ok(contents) = contents.try_into() else {
            return false;
        };
        let input = Input::Receive(
            now,
            Receive {
                proto: proto.protocol(),
                source,
                destination,
                contents,
            },
        );
        let takes = |line: &Line| line.peer.as_ref().is_some_and(|peer| peer.rtc.accepts(&input));
        let known = self.by_addr.get(&from).map(|holder| holder.key);
        let known = known.filter(|key| !is_check && self.lines.get(key).is_some_and(takes));
        // a check says itself whose it is, wherever it came from
        let is_named = |line: &Line| !is_check || line.peer.as_ref().map(|peer| &peer.name) == name.as_ref();
        let key = known.or_else(|| {
            let mut lines = self.lines.iter();
            lines
                .find(|(_, line)| is_named(line) && takes(line))
                .map(|(key, _)| *key)
        });
        let Some(key) = key else {
            // not for a check of nobody's, which anybody can send
            if !is_check && self.by_addr.remove(&from).is_some() {
                self.known_changed = true;
            }
            return false;
        };
        let Some(peer) = self.lines.get_mut(&key).and_then(|line| line.peer.as_mut()) else {
            return false;
        };
        if !peer.allowance.take(PACKETS_A_SECOND, now) {
            return true;
        }
        let learned = if is_check {
            self.learn(from, key, now, is_free)
        } else {
            Learned::Own
        };
        let peer = self.lines.get_mut(&key).and_then(|line| line.peer.as_mut());
        let is_taken = match learned {
            Learned::Own => peer.is_some_and(|peer| peer.rtc.handle_input(input).is_ok()),
            // its ICE session is not told of an address that is somebody else's: it would send the line's media there
            Learned::Anothers => return true,
            Learned::TooMany => false,
        };
        if is_taken {
            self.pending.insert(key);
        } else {
            self.lose(key);
        }
        true
    }

    /// A check of the line came from this address, which is the line's from now on, unless it is another's: who sends a check of
    /// their own from somebody's address takes nothing of what comes from there.
    fn learn(&mut self, from: (Proto, SocketAddr), key: Key, now: Instant, is_free: bool) -> Learned {
        let is_held = match self.by_addr.get_mut(&from) {
            Some(holder) if holder.key == key => {
                holder.checked = now;
                return Learned::Own;
            }
            Some(holder) => now.saturating_duration_since(holder.checked) < HELD_FOR,
            None => false,
        };
        if let Some(peer) = self.lines.get_mut(&key).and_then(|line| line.peer.as_mut()) {
            peer.strange += 1;
            if peer.strange > MAX_STRANGE {
                return Learned::TooMany;
            }
        }
        if is_held || !is_free {
            return Learned::Anothers;
        }
        let of_line = self.by_addr.iter().filter(|(_, holder)| holder.key == key);
        let of_line: Vec<_> = of_line.map(|(from, holder)| (holder.checked, *from)).collect();
        if of_line.len() >= ADDRESSES {
            if let Some((_, oldest)) = of_line.into_iter().min_by_key(|(checked, _)| *checked) {
                self.by_addr.remove(&oldest);
            }
        }
        self.by_addr.insert(from, Holder { key, checked: now });
        self.known_changed = true;
        Learned::Own
    }

    /// What the lines' datagrams are known by, when that is another than at the last call.
    pub fn take_known(&mut self) -> Option<VoicesKnown> {
        std::mem::take(&mut self.known_changed).then(|| VoicesKnown {
            addresses: self.by_addr.keys().copied().collect(),
            names: self
                .lines
                .values()
                .filter_map(|line| Some(line.peer.as_ref()?.name.clone()))
                .collect(),
        })
    }

    /// Let go of the addresses that no check came from for long.
    fn sweep(&mut self, now: Instant) {
        let is_lately = |at: Instant| now.saturating_duration_since(at) < Duration::from_secs(1);
        if self.swept.is_some_and(is_lately) {
            return;
        }
        self.swept = Some(now);
        let before = self.by_addr.len();
        self.by_addr
            .retain(|_, holder| now.saturating_duration_since(holder.checked) < HELD_FOR);
        self.known_changed |= self.by_addr.len() != before;
    }

    /// Do what is to be done by `now`: after the datagrams that came, and at the time of the last
    /// [`VoicesOutput::Timeout`].
    pub fn handle_timeout(&mut self, now: Instant) {
        self.sweep(now);
        let since = self.told.map(|told| now.saturating_duration_since(told));
        if since.is_some_and(|since| since >= CLOSED_AFTER) {
            let all: Vec<Key> = self.lines.keys().copied().collect();
            for key in all {
                self.lose(key);
            }
        }
        while let Some(&(due, key)) = self.deadlines.first() {
            if due > now {
                break;
            }
            self.deadlines.pop_first();
            self.pending.insert(key);
        }
        for _ in 0..MAX_PASSES {
            if self.pending.is_empty() {
                break;
            }
            let mut heard = Heard::new();
            for key in std::mem::take(&mut self.pending) {
                if !self.poll(key, now, &mut heard) {
                    self.lose(key);
                }
            }
            while let Some((speaker, data)) = heard.pop_front() {
                self.pass_on(now, speaker, &data, &mut heard);
            }
        }
    }

    /// Take what the line's connection has to say. False when it is gone.
    fn poll(&mut self, key: Key, now: Instant, heard: &mut Heard) -> bool {
        let Some(line) = self.lines.get_mut(&key) else {
            return true;
        };
        let Some(peer) = line.peer.as_mut() else { return true };
        if peer.rtc.handle_input(Input::Timeout(now)).is_err() {
            return false;
        }
        loop {
            match peer.rtc.poll_output() {
                Ok(Output::Timeout(at)) => {
                    self.deadlines.remove(&(peer.deadline, key));
                    peer.deadline = at;
                    self.deadlines.insert((at, key));
                    return peer.rtc.is_alive();
                }
                Ok(Output::Transmit(t)) => self.out.push_back(VoicesOutput::Transmit(Transmit {
                    proto: Proto::from_protocol(t.proto),
                    source: t.source,
                    destination: t.destination,
                    contents: t.contents.into(),
                })),
                Ok(Output::Event(Event::Connected)) => {
                    peer.connected = true;
                    self.out.push_back(VoicesOutput::Event(VoicesEvent::Connected {
                        line: Arc::clone(&line.name),
                    }));
                }
                Ok(Output::Event(Event::IceConnectionStateChange(IceConnectionState::Disconnected))) => return false,
                Ok(Output::Event(Event::MediaData(data))) if data.mid == peer.mids[0] => {
                    heard.push_back((key, Box::new(data)));
                }
                Ok(Output::Event(_)) => {}
                Err(_) => return false,
            }
        }
    }

    /// Close a line whose connection is gone, and tell.
    fn lose(&mut self, key: Key) {
        let Some(line) = self.lines.get(&key).map(|line| Arc::clone(&line.name)) else {
            return;
        };
        self.remove(key);
        self.settle();
        self.out.push_back(VoicesOutput::Event(VoicesEvent::Lost { line }));
    }

    /// Pass on a frame of a line's microphone to whom it may go.
    fn pass_on(&mut self, now: Instant, speaker: Key, data: &MediaData, heard: &mut Heard) {
        let is_told = self
            .told
            .is_some_and(|told| now.saturating_duration_since(told) < SILENT_AFTER);
        let Some(line) = self.lines.get_mut(&speaker) else {
            return;
        };
        if !is_told || data.data.len() > FRAME_BYTES {
            return;
        }
        // a browser says how loud each frame is; of one that does not every frame is taken for a word
        if data.ext_vals.audio_level.is_none_or(|level| level > TALKS_ABOVE) {
            line.loud = Some(now);
        }
        let to = std::mem::take(&mut line.to);
        for listener in &to {
            self.send_to(now, speaker, *listener, data, heard);
        }
        if let Some(line) = self.lines.get_mut(&speaker) {
            line.to = to;
        }
    }

    fn send_to(&mut self, now: Instant, speaker: Key, listener: Key, data: &MediaData, heard: &mut Heard) {
        let Some((at, is_given)) = self.slot_for(now, speaker, listener) else {
            return;
        };
        if is_given {
            // what was written for the slot's last speaker goes out before the page is told of another
            if self.pending.contains(&listener) && !self.poll(listener, now, heard) {
                self.lose(listener);
                return;
            }
            if let Some(peer) = self.lines.get_mut(&listener).and_then(|line| line.peer.as_mut()) {
                peer.slots[at].give(speaker, now);
            }
            self.tell_slots(listener);
        }
        let Some(peer) = self.lines.get_mut(&listener).and_then(|line| line.peer.as_mut()) else {
            return;
        };
        let slot = &mut peer.slots[at];
        if slot.quiet.is_some_and(|until| now < until) {
            return;
        }
        slot.quiet = None;
        let is_new = slot.is_new;
        let time = data.time.rebase(Frequency::FORTY_EIGHT_KHZ).numer();
        let time = slot.time_of(speaker, time, now);
        let Some(writer) = peer.rtc.writer(slot.mid) else {
            return;
        };
        let Some(pt) = writer.match_params(data.params) else {
            return;
        };
        let writer = match data.ext_vals.audio_level {
            Some(level) => writer.audio_level(level, data.ext_vals.voice_activity.unwrap_or_default()),
            None => writer,
        };
        let written = writer
            .start_of_talkspurt(is_new || data.audio_start_of_talk_spurt)
            .write(
                pt,
                now,
                MediaTime::new(time, Frequency::FORTY_EIGHT_KHZ),
                Arc::clone(&data.data),
            );
        if written.is_ok() {
            self.pending.insert(listener);
        }
    }

    /// The slot of `speaker` at `listener`, and whether it is to be given them now. Those have one who talk, the nearest
    /// first; one who has it keeps it until another needs it: then who was silent longest goes, or else the farthest.
    fn slot_for(&self, now: Instant, speaker: Key, listener: Key) -> Option<(usize, bool)> {
        let line = self.lines.get(&listener)?;
        let peer = line.peer.as_ref().filter(|peer| peer.connected)?;
        if let Some(at) = peer.slots.iter().position(|slot| slot.speaker == Some(speaker)) {
            return Some((at, false));
        }
        if !self.lines.get(&speaker)?.talks(now) {
            return None;
        }
        // of those free the one that was so longest, which need not be quiet first
        let free = peer.slots.iter().enumerate().filter(|(_, slot)| slot.speaker.is_none());
        let free = free.min_by_key(|(_, slot)| slot.last.map(|(_, at, _)| at));
        if let Some((at, _)) = free {
            return Some((at, true));
        }
        let rank = |key: Key| line.hears.get(&key).copied().unwrap_or(usize::MAX);
        let held = peer.slots.iter().enumerate().filter_map(|(at, slot)| {
            let key = slot.speaker?;
            let speaker = self.lines.get(&key)?;
            Some((at, speaker.talks(now), speaker.loud, rank(key)))
        });
        let held: Vec<_> = held.collect();
        let silent = held.iter().filter(|(_, talks, ..)| !talks);
        let silent = silent.min_by_key(|(_, _, loud, rank)| (*loud, std::cmp::Reverse(*rank)));
        let farthest = || held.iter().max_by_key(|(.., rank)| *rank);
        let (at, talks, _, held_rank) = silent.or_else(farthest)?;
        (!talks || rank(speaker) < *held_rank).then_some((*at, true))
    }

    /// What is to be sent or told next, or the time of the next [`Voices::handle_timeout`].
    pub fn poll_output(&mut self) -> VoicesOutput {
        if let Some(out) = self.out.pop_front() {
            return out;
        }
        if self.lines.is_empty() {
            return VoicesOutput::Timeout(None);
        }
        let next = self.deadlines.first().map(|(at, _)| *at);
        let lapse = self.told.map(|told| told + CLOSED_AFTER);
        VoicesOutput::Timeout(next.into_iter().chain(lapse).min())
    }
}

/// The name of the ICE session at this end.
pub(crate) fn ice_name(rtc: &mut Rtc) -> String {
    rtc.direct_api().local_ice_credentials().ufrag
}

/// Whether the connection has each line as the page may have offered it.
fn is_as_offered(rtc: &Rtc, mids: &[Mid]) -> bool {
    mids.iter().enumerate().all(|(at, mid)| {
        let direction = if at == 0 {
            Direction::RecvOnly
        } else {
            Direction::SendOnly
        };
        rtc.media(*mid)
            .is_some_and(|media| media.kind() == MediaKind::Audio && media.direction() == direction)
    })
}

/// The media lines of an offer for voices, in their order, before anything else of it is read: one of audio that is
/// `sendonly` and [`VOICE_SLOTS`] that are `recvonly`, each saying so once.
fn lines_of(sdp: &str) -> Result<Vec<Mid>, VoicesError> {
    if sdp.len() > MAX_VOICE_SDP {
        return Err(VoicesError::TooLarge);
    }
    let mut lines: Vec<(Option<Mid>, Option<&str>)> = Vec::new();
    for line in sdp.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.contains('\r') {
            return Err(VoicesError::BadSdp);
        }
        if let Some(media) = line.strip_prefix("m=") {
            if lines.len() > VOICE_SLOTS || !media.starts_with("audio ") {
                return Err(VoicesError::NotVoice);
            }
            lines.push((None, None));
        }
        let Some(attribute) = line.strip_prefix("a=") else {
            continue;
        };
        if matches!(attribute, "sendrecv" | "sendonly" | "recvonly" | "inactive") {
            match lines.last_mut() {
                Some((_, direction @ None)) => *direction = Some(attribute),
                _ => return Err(VoicesError::NotVoice),
            }
        } else if let Some(mid) = attribute.strip_prefix("mid:") {
            match lines.last_mut() {
                Some((known @ None, _)) if !mid.is_empty() && mid.len() <= 16 => *known = Some(Mid::from(mid)),
                _ => return Err(VoicesError::BadSdp),
            }
        }
    }
    let is_voice = |(at, (_, direction)): (usize, &(Option<Mid>, Option<&str>))| {
        *direction == Some(if at == 0 { "sendonly" } else { "recvonly" })
    };
    if lines.len() != VOICE_SLOTS + 1 || !lines.iter().enumerate().all(is_voice) {
        return Err(VoicesError::NotVoice);
    }
    let mids: Vec<Mid> = lines.into_iter().filter_map(|(mid, _)| mid).collect();
    let apart: HashSet<&Mid> = mids.iter().collect();
    if apart.len() == VOICE_SLOTS + 1 {
        Ok(mids)
    } else {
        Err(VoicesError::BadSdp)
    }
}
